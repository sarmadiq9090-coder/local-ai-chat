//! Native window (tao) hosting the UI in a WebView2 webview (wry).

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

use crate::config::Paths;
use crate::single_instance::WINDOW_TITLE;

const WEBVIEW2_MISSING: &str = "يحتاج Lemon إلى مكوّن Microsoft Edge WebView2 Runtime وهو غير مثبّت على هذا الجهاز.
ثبّته مجانًا من موقع Microsoft: https://go.microsoft.com/fwlink/p/?LinkId=2124703 ثم افتح Lemon من جديد.

Lemon needs the Microsoft Edge WebView2 Runtime, which is not installed on this PC.
Install it free from Microsoft: https://go.microsoft.com/fwlink/p/?LinkId=2124703 then open Lemon again.";

/// Sent to the window thread from the server thread.
enum AppEvent {
    /// Quit (the updater; not in the Store build).
    #[cfg(not(feature = "store"))]
    Quit,
    /// Online mode panes (`crate::online`).
    Online(crate::online::Cmd),
}

pub fn run(url: &str, paths: &Paths) -> anyhow::Result<()> {
    // Windows 10 can lack the WebView2 Runtime (Windows 11 always has it): say what to install
    // instead of failing with a bare error.
    if let Err(e) = wry::webview_version() {
        crate::single_instance::show_error(WEBVIEW2_MISSING);
        anyhow::bail!("WebView2 Runtime not available: {e}");
    }
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    #[cfg(not(feature = "store"))]
    {
        let proxy = std::sync::Mutex::new(event_loop.create_proxy());
        crate::update::set_exit_handler(move || {
            let _ = proxy.lock().map(|p| p.send_event(AppEvent::Quit));
        });
    }
    let proxy = std::sync::Mutex::new(event_loop.create_proxy());
    crate::online::set_handler(move |cmd| {
        let _ = proxy.lock().map(|p| p.send_event(AppEvent::Online(cmd)));
    });
    let builder = WindowBuilder::new();
    // Big (taskbar / Alt+Tab) icon too: tao only sets the small one by default.
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::WindowBuilderExtWindows;
        builder.with_taskbar_icon(app_icon_sized(256))
    };
    let window = builder
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(1200.0, 820.0))
        .with_min_inner_size(LogicalSize::new(420.0, 500.0))
        .with_window_icon(app_icon())
        .build(&event_loop)?;

    // Keep the WebView2 profile out of the exe folder.
    let mut context = WebContext::new(Some(paths.webview_dir.clone()));
    let app_url = url.to_string();

    let _webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_background_color((31, 30, 29, 255))
        // External links open in the default browser instead of inside the app.
        .with_navigation_handler(move |target| {
            if is_app_url(&app_url, &target) {
                return true;
            }
            open_external(&target);
            false
        })
        .with_new_window_req_handler(|target, _| {
            open_external(&target);
            wry::NewWindowResponse::Deny
        })
        .build(&window)?;
    #[cfg(windows)]
    allow_microphone(&_webview, url);
    let mut online =
        crate::online::host::Host::new(paths.webview_dir.with_file_name("webview-online"));

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            #[cfg(not(feature = "store"))]
            Event::UserEvent(AppEvent::Quit) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(AppEvent::Online(cmd)) => online.handle(cmd, &window),
            _ => {}
        }
    });
}

/// The icon embedded by `build.rs` (winresource uses resource id 1).
#[cfg(windows)]
fn app_icon() -> Option<tao::window::Icon> {
    use tao::platform::windows::IconExtWindows;
    tao::window::Icon::from_resource(1, None).ok()
}

/// The embedded icon at a specific size (Windows picks or scales the best entry).
#[cfg(windows)]
fn app_icon_sized(px: u32) -> Option<tao::window::Icon> {
    use tao::platform::windows::IconExtWindows;
    tao::window::Icon::from_resource(1, Some(tao::dpi::PhysicalSize::new(px, px))).ok()
}

#[cfg(not(windows))]
fn app_icon() -> Option<tao::window::Icon> {
    None
}

/// `target` has exactly the app's origin (scheme + host + port). A prefix
/// check would accept `http://127.0.0.1:5123@evil.com/` or
/// `http://127.0.0.1:51234/` for an app on port 5123.
/// Voice chat (`ui/features/voice`): grant the microphone to Lemon's own page without
/// WebView2's prompt (the random port makes a new origin, so it would ask on every start).
/// Every other permission, and every other origin (e.g. the sandboxed preview frame),
/// keeps WebView2's default. Not used for the online panes (`online/host.rs`).
#[cfg(windows)]
fn allow_microphone(view: &wry::WebView, app_url: &str) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
        COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::PermissionRequestedEventHandler;
    use windows_core::PWSTR;
    use wry::WebViewExtWindows;

    let app_url = app_url.to_string();
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
        let mut uri = PWSTR::null();
        // SAFETY: valid out pointers; the URI string is freed by take_pwstr.
        let uri = unsafe {
            args.PermissionKind(&mut kind)?;
            args.Uri(&mut uri)?;
            webview2_com::take_pwstr(uri)
        };
        if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE && is_app_url(&app_url, &uri) {
            unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)? };
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: called on the window thread that owns the webview.
    if let Err(e) = unsafe { view.webview().add_PermissionRequested(&handler, &mut token) } {
        eprintln!("window: microphone permission handler not set: {e}");
    }
}

fn is_app_url(app_url: &str, target: &str) -> bool {
    match (reqwest::Url::parse(app_url), reqwest::Url::parse(target)) {
        (Ok(app), Ok(t)) => {
            app.origin().is_tuple()
                && app.origin() == t.origin()
                && t.username().is_empty()
                && t.password().is_none()
        }
        _ => false,
    }
}

/// The only `mailto:` link the app opens (the Support section, `ui/features/support`).
/// The only custom scheme is a Microsoft Store page, `ms-windows-store://pdp/?productid=<id>`
/// ("More from FastKiwi", `crate::more_from::is_store_uri`), plus `ms-settings:<page>`
/// ("Open this setting" in «مساعد ويندوز», `assistants::winkb::is_ms_settings_uri`).
const SUPPORT_MAILTO: &str = "mailto:support@fastkiwi.app";

/// The «Report this response» mail (`ui/features/report`): `mailto:support@fastkiwi.app?`
/// `subject=Lemon%20AI%20report&body=<percent-encoded text>`, nothing else. The user sees the
/// text in a dialog first and sends it from their own mail app; Lemon sends nothing.
const REPORT_MAILTO_PREFIX: &str = "mailto:support@fastkiwi.app?";
const REPORT_SUBJECT: &str = "Lemon%20AI%20report";
/// Mail clients and ShellExecute fail on very long links (the UI keeps under 1,900).
const REPORT_MAX_LEN: usize = 2400;

pub(crate) fn is_report_mailto(url: &str) -> bool {
    let Some(query) = url.strip_prefix(REPORT_MAILTO_PREFIX) else {
        return false;
    };
    if url.len() > REPORT_MAX_LEN {
        return false;
    }
    let (mut subject, mut body) = (false, false);
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        // Only what encodeURIComponent leaves or produces: no space, quote, comma, `<`, `^`...
        let b = value.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'%' => {
                    if !(i + 2 < b.len()
                        && b[i + 1].is_ascii_hexdigit()
                        && b[i + 2].is_ascii_hexdigit())
                    {
                        return false;
                    }
                    i += 3;
                    continue;
                }
                c if c.is_ascii_alphanumeric() || b"-_.~!*'()".contains(&c) => {}
                _ => return false,
            }
            i += 1;
        }
        match key {
            "subject" if !subject && value == REPORT_SUBJECT => subject = true,
            "body" if !body => body = true,
            _ => return false,
        }
    }
    subject
}

pub(crate) fn open_external(url: &str) {
    if let Some(url) = external_target(url) {
        shell_open(&url);
    }
}

/// Opens an already validated target with the shell's `open` verb. Never starts a program
/// by name: a bare `explorer` looks in the app's own folder first, so a planted
/// `explorer.exe` next to a portable Lemon would run instead of Windows' one.
#[cfg(windows)]
fn shell_open(target: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (verb, file) = (wide("open"), wide(target));
    // SAFETY: both strings are NUL-terminated and outlive the call; the rest are null.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(not(windows))]
fn shell_open(_target: &str) {}

/// What may leave the app for the default browser / mail client: a parsed
/// http(s) URL with a host and no user name or password, or exactly the support
/// address, or a Store product page. Anything else (file:, javascript:, other
/// mailto: addresses, other custom schemes) is refused. The URL is passed on normalized (spaces and quotes
/// percent-encoded) and with commas as `%2C`, because explorer.exe reads commas in
/// its argument as switch separators (`/select,` `/root,`).
pub(crate) fn external_target(url: &str) -> Option<String> {
    if url == SUPPORT_MAILTO
        || is_report_mailto(url)
        || crate::more_from::is_store_uri(url)
        || crate::assistants::winkb::is_ms_settings_uri(url)
    {
        return Some(url.to_string());
    }
    let u = reqwest::Url::parse(url).ok()?;
    let web = matches!(u.scheme(), "http" | "https") && u.host_str().is_some();
    (web && u.username().is_empty() && u.password().is_none())
        .then(|| u.as_str().replace(',', "%2C"))
}

#[cfg(test)]
mod tests {
    use super::{external_target, is_app_url};

    /// A link must never be opened by starting a program found by name (planted-exe search order).
    #[test]
    fn links_are_opened_through_the_shell_not_a_program_by_name() {
        let src = include_str!("window.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        assert!(!code.contains("Command::new"), "window.rs spawns a program");
        assert!(code.contains("ShellExecuteW"));
    }

    #[test]
    fn only_web_links_and_the_support_address_open_outside() {
        let open = |u: &str| external_target(u);
        assert_eq!(
            open("https://ollama.com/download").as_deref(),
            Some("https://ollama.com/download")
        );
        assert_eq!(
            open("https://fastkiwi.app/ar/support/").as_deref(),
            Some("https://fastkiwi.app/ar/support/")
        );
        assert_eq!(
            open("mailto:support@fastkiwi.app").as_deref(),
            Some("mailto:support@fastkiwi.app")
        );
        // Normalized: spaces and quotes are percent-encoded before reaching the shell.
        assert_eq!(
            open("https://example.com/a b\"c").as_deref(),
            Some("https://example.com/a%20b%22c")
        );
        assert_eq!(
            open("https://x.com/,/select,C:\\Windows\\System32\\calc.exe").as_deref(),
            Some("https://x.com/%2C/select%2CC:/Windows/System32/calc.exe")
        );
        assert_eq!(
            open("ms-windows-store://pdp/?productid=9NGB1F7T7JGN").as_deref(),
            Some("ms-windows-store://pdp/?productid=9NGB1F7T7JGN")
        );
        assert_eq!(
            open("ms-windows-store://pdp/?productid=9NGB1F7T7JGN,/select"),
            None
        );
        assert_eq!(open("ms-windows-store://downloadsandupdates"), None);
        assert_eq!(open("mailto:someone@example.com"), None);
        assert_eq!(open("mailto:support@fastkiwi.app?subject=x"), None);
        assert_eq!(open("file:///C:/Windows/System32/calc.exe"), None);
        assert_eq!(open("javascript:alert(1)"), None);
        assert_eq!(open("ms-settings:"), None);
        assert_eq!(open("https://user:pw@example.com/"), None);
        assert_eq!(open("http://"), None);
        assert_eq!(open("not a url"), None);
    }

    /// `report.js` must turn every line break of the body into CRLF before encoding and measuring
    /// (RFC 6068), which `is_report_mailto` accepts as `%0D%0A`.
    #[test]
    fn report_js_encodes_body_line_breaks_as_crlf() {
        let js = include_str!("../ui/features/report/report.js");
        assert!(js.contains(r#".replace(/\r\n|\r|\n/g, "\r\n")"#));
        assert!(js.contains("encodeURIComponent(body)"));
        assert!(!js.contains("encodeURIComponent(text)"));
    }

    #[test]
    fn report_mail_is_exactly_the_report_shape() {
        use super::is_report_mailto as ok;
        let base = "mailto:support@fastkiwi.app?subject=Lemon%20AI%20report";
        assert!(ok(base));
        assert!(ok(&format!(
            "{base}&body=Hello%0AModel%3A%20x%2C%20y%D8%A7"
        )));
        assert!(ok(&format!("{base}&body=")));
        // RFC 6068: line breaks in the body are CRLF, percent-encoded.
        assert!(ok(&format!("{base}&body=a%0D%0Ab%0D%0A%0D%0Ac")));
        assert_eq!(
            super::external_target(&format!("{base}&body=a%20b")).as_deref(),
            Some(format!("{base}&body=a%20b").as_str())
        );
        // Another address, another subject, extra or repeated keys, cc/bcc tricks.
        assert!(!ok(
            "mailto:someone@example.com?subject=Lemon%20AI%20report"
        ));
        assert!(!ok("mailto:support@fastkiwi.app?subject=Other"));
        assert!(!ok(&format!("{base}&cc=a%40b.c")));
        assert!(!ok(&format!("{base}&body=a&body=b")));
        assert!(!ok(&format!("{base}&subject=Lemon%20AI%20report")));
        assert!(!ok("mailto:support@fastkiwi.app?body=x"));
        // Raw spaces, quotes, commas, a bad escape and an over-long link are refused.
        assert!(!ok(&format!("{base}&body=a b")));
        assert!(!ok(&format!("{base}&body=a\"b")));
        assert!(!ok(&format!("{base}&body=a,b")));
        assert!(!ok(&format!("{base}&body=%zz")));
        assert!(!ok(&format!("{base}&body=%4")));
        assert!(!ok(&format!("{base}&body={}", "a".repeat(2500))));
    }

    #[test]
    fn app_url_requires_exact_origin() {
        let app = "http://127.0.0.1:5123/";
        assert!(is_app_url(app, "http://127.0.0.1:5123/"));
        assert!(is_app_url(app, "http://127.0.0.1:5123"));
        assert!(is_app_url(app, "http://127.0.0.1:5123/index.html?x=1#y"));
        assert!(!is_app_url(app, "http://127.0.0.1:5123@evil.com/"));
        assert!(!is_app_url(app, "http://127.0.0.1:51234/"));
        assert!(!is_app_url(app, "http://127.0.0.1:512/"));
        assert!(!is_app_url(app, "https://127.0.0.1:5123/"));
        assert!(!is_app_url(app, "http://localhost:5123/"));
        assert!(!is_app_url(app, "http://127.0.0.1.evil.com:5123/"));
        assert!(!is_app_url(app, "http://user:pw@127.0.0.1:5123/"));
        assert!(!is_app_url(app, "https://example.com/"));
        assert!(!is_app_url(app, "about:blank"));
        assert!(!is_app_url(app, "not a url"));
    }
}
