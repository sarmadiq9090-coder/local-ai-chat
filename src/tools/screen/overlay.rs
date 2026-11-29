//! The «⏹ إيقاف» stop window: a small topmost tool window at the top centre of
//! the primary screen while a screen task holds a grant, on its own thread with
//! its own message loop. Its button and the global hotkey Ctrl+Alt+S
//! (`RegisterHotKey`) call [`super::stop_all`]. It never takes the focus
//! (`WS_EX_NOACTIVATE`), and as a window of Lemon's process the screen tools
//! refuse to click it.

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DeleteObject, FW_BOLD,
    HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, HMENU, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSCREEN,
    SM_CYSCREEN, SendMessageW, TranslateMessage, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY,
    WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const HOTKEY_ID: i32 = 0x4C53; // "LS"
const BUTTON_ID: usize = 1;

#[derive(Default)]
struct State {
    /// The window (as an integer: HWND is not `Send`).
    hwnd: Option<isize>,
    /// A thread is creating or running the window.
    running: bool,
    /// What the screen tools want now.
    want: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    hwnd: None,
    running: false,
    want: false,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

fn close(h: isize) {
    // SAFETY: posting to a window that may be gone just fails.
    let _ = unsafe { PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Shows (`true`) or closes the stop window.
pub fn set(show: bool) {
    let mut st = state();
    st.want = show;
    if show && !st.running {
        st.running = true;
        if std::thread::Builder::new()
            .name("lemon-screen-stop".into())
            .spawn(run)
            .is_err()
        {
            st.running = false;
        }
    } else if !show && let Some(h) = st.hwnd {
        close(h);
    }
}

/// The stop window is open.
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_open() -> bool {
    state().hwnd.is_some()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if wp.0 & 0xFFFF == BUTTON_ID => {
            super::stop_all();
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_ID => {
            super::stop_all();
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: our own window, on its thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: our own hotkey and thread.
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: the default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn run() {
    if let Some(font) = create() {
        // SAFETY: the standard message loop of this thread's window.
        unsafe {
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let _ = DeleteObject(font.into());
        }
    } else {
        let mut st = state();
        st.running = false;
        st.want = false;
        return;
    }
    let mut st = state();
    st.hwnd = None;
    st.running = false;
    if st.want {
        // Asked again while this one was closing.
        st.running = true;
        drop(st);
        run();
    }
}

/// Creates the window on this thread (`None` when that failed); returns its font.
fn create() -> Option<HFONT> {
    // SAFETY: Win32 window creation on this thread; strings are static.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(None).ok()?;
        let class = w!("LemonScreenStop");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc); // 0 when already registered: fine
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let h = (sh / 16).clamp(48, 120);
        let w = h * 5;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Lemon"),
            WS_POPUP | WS_VISIBLE | WS_BORDER,
            (sw - w) / 2,
            8,
            w,
            h,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .ok()?;
        let button = CreateWindowExW(
            Default::default(),
            w!("BUTTON"),
            w!("⏹ إيقاف  (Ctrl+Alt+S)"),
            WS_CHILD
                | WS_VISIBLE
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
            0,
            0,
            w - 2,
            h - 2,
            Some(hwnd),
            Some(HMENU(BUTTON_ID as *mut _)),
            Some(inst.into()),
            None,
        )
        .ok();
        let font = CreateFontW(
            -(h * 2 / 5),
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(w!("Segoe UI").as_ptr()),
        );
        if let Some(b) = button {
            SendMessageW(
                b,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        let _ = RegisterHotKey(
            Some(hwnd),
            HOTKEY_ID,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(b'S'),
        );
        let mut st = state();
        st.hwnd = Some(hwnd.0 as isize);
        if !st.want {
            close(hwnd.0 as isize);
        }
        Some(font)
    }
}
