//! The online panes: one WebView2 child of Lemon's window per site, created on
//! first use, kept (hidden) until Lemon closes or the user clears the data.
//! Runs on the window thread only (`window.rs` hands it every [`Cmd`]).
//!
//! Why child webviews in the same window (wry `build_as_child`) and not a second
//! top-level window: the tab bar, the notices and the clear-data button stay in
//! Lemon's own UI right above the site, there is one window to move, close and
//! Alt+Tab to, and closing Lemon closes the sites. Lemon's UI sends the pane
//! rectangle whenever its layout changes.
//!
//! Each pane is a plain browser: only the site's URL, a navigation filter and a
//! new-window filter are set (the unit test in `tests.rs` keeps it that way).
//! Downloads keep WebView2's own prompt and land in the user's Downloads folder.
//! SmartScreen stays on for these panes (wry turns it off by default).
//! Every pane has its own profile folder (`profiles.rs`), and frames inside a page may load
//! only the hosts `frame_allowed` lists.

use std::path::PathBuf;

use tao::window::Window;
use webview2_com::NavigationStartingEventHandler;
use windows_core::PWSTR;
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

use super::profiles::{
    new_profile_name, read_current, remove_old_profiles, site_dir, write_current,
};
use super::{Cmd, EventKind, Nav, Rect, Site, decide, embedded, frame_allowed, notify};

/// wry's default list minus `msSmartScreenProtection`.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";

/// One site's pane. The context (its profile folder) lives as long as the pane.
struct Pane {
    id: &'static str,
    view: WebView,
    _context: WebContext,
}

pub struct Host {
    root: PathBuf,
    /// The generation folder in use (`profiles.rs`).
    profile: String,
    panes: Vec<Pane>,
}

impl Host {
    /// `root`: `<local data>\webview-online`. Generations discarded earlier (or the old
    /// one-profile layout) are deleted now.
    pub fn new(root: PathBuf) -> Self {
        let profile = read_current(&root).unwrap_or_else(new_profile_name);
        remove_old_profiles(&root, &profile);
        Self {
            root,
            profile,
            panes: Vec::new(),
        }
    }

    pub fn handle(&mut self, cmd: Cmd, window: &Window) {
        match cmd {
            Cmd::Show { site, rect } => self.show(site, rect, window),
            Cmd::Bounds(rect) => {
                if let Some(b) = bounds(rect) {
                    for p in &self.panes {
                        let _ = p.view.set_bounds(b);
                    }
                }
            }
            Cmd::Home(site) => {
                if let Some(p) = self.panes.iter().find(|p| p.id == site.id) {
                    let _ = p.view.load_url(site.home);
                }
            }
            Cmd::Hide => {
                for p in &self.panes {
                    let _ = p.view.set_visible(false);
                }
            }
            Cmd::Clear => self.clear(),
        }
    }

    fn show(&mut self, site: &'static Site, rect: Rect, window: &Window) {
        let Some(b) = bounds(rect) else { return };
        if !embedded(site) {
            return;
        }
        for p in &self.panes {
            if p.id != site.id {
                let _ = p.view.set_visible(false);
            }
        }
        if let Some(p) = self.panes.iter().find(|p| p.id == site.id) {
            let _ = p.view.set_bounds(b);
            let _ = p.view.set_visible(true);
            return;
        }
        // The generation is recorded (atomically) before the first pane writes into it.
        let dir = site_dir(&self.root, &self.profile, site.id);
        if std::fs::create_dir_all(&dir).is_err()
            || (read_current(&self.root).as_deref() != Some(self.profile.as_str())
                && write_current(&self.root, &self.profile).is_err())
        {
            return;
        }
        let mut context = WebContext::new(Some(dir));
        let built = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(site.home)
            .with_bounds(b)
            .with_visible(true)
            .with_devtools(cfg!(debug_assertions))
            .with_additional_browser_args(BROWSER_ARGS)
            .with_navigation_handler(move |url| match decide(site, &url) {
                Nav::Allow => true,
                Nav::Google => {
                    notify(EventKind::Google, Some(site.id));
                    // Queued: the pane can't be told to navigate from inside its own handler.
                    super::send(Cmd::Home(site));
                    false
                }
                Nav::External => {
                    crate::window::open_external(&url);
                    false
                }
                Nav::Block => false,
            })
            // Pop-ups never open inside Lemon.
            .with_new_window_req_handler(move |url, _| {
                match decide(site, &url) {
                    Nav::Google => notify(EventKind::Google, Some(site.id)),
                    Nav::Allow | Nav::External => crate::window::open_external(&url),
                    Nav::Block => {}
                }
                NewWindowResponse::Deny
            })
            .build_as_child(window);
        if let Ok(view) = built {
            restrict_frames(&view, site);
            self.panes.push(Pane {
                id: site.id,
                view,
                _context: context,
            });
        }
    }

    /// Close every pane and switch to a new, empty generation of profile folders at once,
    /// so a pane opened again is signed out. The new generation is recorded first, atomically:
    /// if that fails nothing is cleared and the UI is told. The old folders are deleted as
    /// soon as the WebView2 processes let go (retried here for a while, and at the next
    /// start); the UI is told honestly when that is still pending.
    fn clear(&mut self) {
        let next = new_profile_name();
        if write_current(&self.root, &next).is_err() {
            notify(EventKind::ClearFailed, None);
            return;
        }
        // Every service has its own profile: wipe each, then close them all.
        for p in &self.panes {
            let _ = p.view.clear_all_browsing_data();
        }
        self.panes.clear();
        self.profile = next;
        if remove_old_profiles(&self.root, &self.profile) == 0 {
            notify(EventKind::Cleared, None);
            return;
        }
        notify(EventKind::ClearedPending, None);
        let (root, keep) = (self.root.clone(), self.profile.clone());
        std::thread::spawn(move || {
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if remove_old_profiles(&root, &keep) == 0 {
                    break;
                }
            }
        });
    }
}

/// Frame policy: a frame inside an allowed page may navigate only to hosts that
/// `frame_allowed` lists (the site, its sign-in providers, captcha and bot checks).
/// Anything else is cancelled, so an allowed page cannot render an unlisted site inside Lemon.
fn restrict_frames(view: &WebView, site: &'static Site) {
    let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let uri = {
            let mut uri = PWSTR::null();
            unsafe { args.Uri(&mut uri)? };
            webview2_com::take_pwstr(uri)
        };
        if !frame_allowed(site, &uri) {
            unsafe { args.SetCancel(true)? };
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: called on the window thread that owns the webview.
    let _ = unsafe {
        view.webview()
            .add_FrameNavigationStarting(&handler, &mut token)
    };
}

fn bounds(rect: Rect) -> Option<wry::Rect> {
    let (x, y, w, h) = rect.physical()?;
    Some(wry::Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: PhysicalSize::new(w, h).into(),
    })
}
