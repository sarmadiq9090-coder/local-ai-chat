//! The real Windows desktop for the screen tools: GDI capture + WIC (scale and
//! JPEG, no extra crate), `SendInput`/`SetCursorPos`, and the checks "is this
//! Lemon's window" (by process id, and by title for the dev browser tab) and
//! "is the focused field a password" (UI Automation, plus the classic
//! `ES_PASSWORD` edit style). Every call runs with the thread's DPI awareness
//! set to Per-Monitor V2, so all points are physical pixels (also under
//! `--serve`, where tao has not made the process DPI aware).

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STREAM_SEEK_END,
    STREAM_SEEK_SET,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SM_CXSCREEN, SM_CYSCREEN,
    SetCursorPos, WindowFromPoint,
};
use windows::core::BOOL;

use super::{Button, Desktop, Field, Scale, Shot, keys};

/// Per-Monitor-V2 DPI awareness for this thread while it lives.
struct Dpi(DPI_AWARENESS_CONTEXT);

impl Dpi {
    fn per_monitor() -> Dpi {
        // SAFETY: plain call; returns the previous context (null on failure).
        Dpi(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for Dpi {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: restores the context returned above.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` outlives the call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn title_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Lemon's window title, or a browser tab showing Lemon's UI (dev `--serve`).
pub fn lemon_title(t: &str) -> bool {
    let t = t.trim();
    t == "Lemon" || t.starts_with("Lemon - ") || t.starts_with("Lemon — ") || t.starts_with("ليمون")
}

fn is_lemon_root(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: plain calls on a window handle (a stale handle just fails).
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let root = if root.0.is_null() { hwnd } else { root };
    // SAFETY: plain call.
    pid_of(root) == unsafe { GetCurrentProcessId() } || lemon_title(&title_of(root))
}

struct Hit {
    pt: POINT,
    pid: u32,
    found: bool,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, l: LPARAM) -> BOOL {
    // SAFETY: `l` is the `&mut Hit` passed to EnumWindows below, alive for the call.
    let hit = unsafe { &mut *(l.0 as *mut Hit) };
    // SAFETY: plain calls on a window handle given by EnumWindows.
    if unsafe { IsWindowVisible(hwnd) }.as_bool() && pid_of(hwnd) == hit.pid {
        let mut r = RECT::default();
        // SAFETY: `r` outlives the call.
        if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok()
            && hit.pt.x >= r.left
            && hit.pt.x < r.right
            && hit.pt.y >= r.top
            && hit.pt.y < r.bottom
        {
            hit.found = true;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    // SAFETY: the slice is valid; cbsize is the size of one INPUT.
    let n = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if n as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows blocked the input (an app running as administrator may be in front)".into())
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn vk_flags(vk: u16) -> KEYBD_EVENT_FLAGS {
    if keys::is_extended(vk) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    }
}

fn com() {
    // SAFETY: initialises COM for this (blocking-pool) thread; a second call or
    // another apartment already set is fine (the error is ignored on purpose).
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn hr(e: windows::core::Error) -> String {
    format!("{e}")
}

/// Captures the primary screen and encodes it as JPEG scaled to `max_side`.
fn capture(max_side: u32) -> Result<Shot, String> {
    // SAFETY: plain calls.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    if w <= 0 || h <= 0 {
        return Err("no screen".into());
    }
    let mut bgra = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: the DCs and bitmap are created, used and released here; `bgra`
    // holds w*h*4 bytes, what GetDIBits writes for a top-down 32-bit DIB.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err("GetDC failed".into());
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let blit = BitBlt(mem, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY | CAPTUREBLT);
        SelectObject(mem, old);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let lines = GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        blit.map_err(hr)?;
        if lines != h {
            return Err("GetDIBits failed".into());
        }
    }
    // GDI leaves the alpha byte 0; make it opaque.
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    let scale = Scale::fit(w as u32, h as u32, max_side);
    let jpeg = encode(&bgra, scale).map_err(hr)?;
    Ok(Shot { jpeg, scale })
}

fn encode(bgra: &[u8], s: Scale) -> windows::core::Result<Vec<u8>> {
    com();
    // SAFETY: WIC COM calls with valid arguments; every buffer outlives its call.
    unsafe {
        let f: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = f.CreateBitmapFromMemory(
            s.screen_w,
            s.screen_h,
            &GUID_WICPixelFormat32bppBGRA,
            s.screen_w * 4,
            bgra,
        )?;
        let scaler = f.CreateBitmapScaler()?;
        scaler.Initialize(
            &bitmap,
            s.shot_w,
            s.shot_h,
            WICBitmapInterpolationModeHighQualityCubic,
        )?;
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(
            &scaler,
            &GUID_WICPixelFormat24bppBGR,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut props = None;
        enc.CreateNewFrame(&mut frame, &mut props)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(props.as_ref())?;
        frame.SetSize(s.shot_w, s.shot_h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WriteSource(&conv, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()?;
        let mut size = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; size as usize];
        let mut read = 0u32;
        stream
            .Read(out.as_mut_ptr().cast(), size as u32, Some(&mut read))
            .ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

/// The focused element: UI Automation's `IsPassword` and name, or the classic
/// edit control's `ES_PASSWORD` style when UI Automation fails.
fn focused() -> Option<Field> {
    com();
    // SAFETY: COM calls on objects created here.
    let uia = unsafe {
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .and_then(|a| a.GetFocusedElement())
            .and_then(|e| {
                let pw = e.CurrentIsPassword()?.as_bool();
                let name = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                Ok(Field {
                    is_password: pw,
                    name,
                })
            })
    };
    if let Ok(f) = uia {
        return Some(f);
    }
    // SAFETY: plain calls; `gui` and `class` outlive them.
    unsafe {
        let fg = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(fg, None);
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut gui).ok()?;
        let mut class = [0u16; 64];
        let n = GetClassNameW(gui.hwndFocus, &mut class);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        let style = GetWindowLongW(gui.hwndFocus, GWL_STYLE) as u32;
        Some(Field {
            is_password: class.eq_ignore_ascii_case("edit") && style & 0x20 != 0, // ES_PASSWORD
            name: String::new(),
        })
    }
}

/// The Windows desktop.
pub struct Win;

impl Desktop for Win {
    fn capture(&self, max_side: u32) -> Result<Shot, String> {
        let _dpi = Dpi::per_monitor();
        capture(max_side)
    }

    fn is_lemon_at(&self, x: i32, y: i32) -> bool {
        let _dpi = Dpi::per_monitor();
        let pt = POINT { x, y };
        // SAFETY: plain call.
        if is_lemon_root(unsafe { WindowFromPoint(pt) }) {
            return true;
        }
        let mut hit = Hit {
            pt,
            // SAFETY: plain call.
            pid: unsafe { GetCurrentProcessId() },
            found: false,
        };
        // SAFETY: `hit` lives until EnumWindows returns; the callback only uses it then.
        let _ = unsafe { EnumWindows(Some(enum_cb), LPARAM(&mut hit as *mut Hit as isize)) };
        hit.found
    }

    fn foreground_is_lemon(&self) -> bool {
        // SAFETY: plain call.
        is_lemon_root(unsafe { GetForegroundWindow() })
    }

    fn focused_field(&self) -> Option<Field> {
        focused()
    }

    fn cursor(&self) -> Option<(i32, i32)> {
        let _dpi = Dpi::per_monitor();
        let mut p = POINT::default();
        // SAFETY: `p` outlives the call.
        unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        let _dpi = Dpi::per_monitor();
        // SAFETY: plain call.
        unsafe { SetCursorPos(x, y) }.map_err(hr)
    }

    fn click(&self, button: Button, double: bool) -> Result<(), String> {
        let (down, up) = match button {
            Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        };
        let one = [mouse(down, 0), mouse(up, 0)];
        send(&one)?;
        if double {
            send(&one)?;
        }
        Ok(())
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<(), String> {
        let mut v = Vec::new();
        if dy != 0 {
            v.push(mouse(MOUSEEVENTF_WHEEL, -dy * 120));
        }
        if dx != 0 {
            v.push(mouse(MOUSEEVENTF_HWHEEL, dx * 120));
        }
        send(&v)
    }

    fn combo(&self, c: &keys::Combo) -> Result<(), String> {
        // Downs, then ups in reverse order, in one SendInput: nothing stays held.
        let mut v: Vec<INPUT> = c
            .mods
            .iter()
            .map(|m| key(m.vk(), 0, vk_flags(m.vk())))
            .collect();
        if let Some((vk, _)) = &c.key {
            v.push(key(*vk, 0, vk_flags(*vk)));
            v.push(key(*vk, 0, vk_flags(*vk) | KEYEVENTF_KEYUP));
        }
        v.extend(
            c.mods
                .iter()
                .rev()
                .map(|m| key(m.vk(), 0, vk_flags(m.vk()) | KEYEVENTF_KEYUP)),
        );
        send(&v)
    }

    fn type_char(&self, ch: char) -> Result<(), String> {
        let v: Vec<INPUT> = match ch {
            '\r' => return Ok(()),
            '\n' => vec![
                key(0x0D, 0, KEYBD_EVENT_FLAGS(0)),
                key(0x0D, 0, KEYEVENTF_KEYUP),
            ],
            '\t' => vec![
                key(0x09, 0, KEYBD_EVENT_FLAGS(0)),
                key(0x09, 0, KEYEVENTF_KEYUP),
            ],
            c => {
                let mut buf = [0u16; 2];
                c.encode_utf16(&mut buf)
                    .iter()
                    .flat_map(|&u| {
                        [
                            key(0, u, KEYEVENTF_UNICODE),
                            key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                        ]
                    })
                    .collect()
            }
        };
        send(&v)?;
        std::thread::sleep(std::time::Duration::from_millis(4));
        Ok(())
    }

    fn overlay(&self, show: bool) {
        super::overlay::set(show);
    }
}
