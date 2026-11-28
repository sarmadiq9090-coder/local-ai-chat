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

use std::path::{Path, PathBuf};

use tao::window::Window;
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use super::{Cmd, EventKind, Nav, Rect, Site, decide, embedded, notify};

/// wry's default list minus `msSmartScreenProtection`.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";
/// Names the profile folder in use inside `webview-online\`.
const CURRENT_FILE: &str = "current";

pub struct Host {
    root: PathBuf,
    profile: String,
    context: Option<WebContext>,
    panes: Vec<(&'static str, WebView)>,
}

impl Host {
    /// `root`: `<local data>\webview-online`. Profiles discarded earlier are deleted now.
    pub fn new(root: PathBuf) -> Self {
        let profile = std::fs::read_to_string(root.join(CURRENT_FILE))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| valid_profile_name(s))
            .unwrap_or_else(new_profile_name);
        let host = Self {
            root,
            profile,
            context: None,
            panes: Vec::new(),
        };
        remove_old_profiles(&host.root, &host.profile);
        host
    }

    pub fn handle(&mut self, cmd: Cmd, window: &Window) {
        match cmd {
            Cmd::Show { site, rect } => self.show(site, rect, window),
            Cmd::Bounds(rect) => {
                if let Some(b) = bounds(rect) {
                    for (_, p) in &self.panes {
                        let _ = p.set_bounds(b);
                    }
                }
            }
            Cmd::Home(site) => {
                if let Some((_, p)) = self.panes.iter().find(|(id, _)| *id == site.id) {
                    let _ = p.load_url(site.home);
                }
            }
            Cmd::Hide => {
                for (_, p) in &self.panes {
                    let _ = p.set_visible(false);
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
        for (id, p) in &self.panes {
            if *id != site.id {
                let _ = p.set_visible(false);
            }
        }
        if let Some((_, p)) = self.panes.iter().find(|(id, _)| *id == site.id) {
            let _ = p.set_bounds(b);
            let _ = p.set_visible(true);
            return;
        }
        let dir = self.root.join(&self.profile);
        if std::fs::create_dir_all(&dir).is_err()
            || std::fs::write(self.root.join(CURRENT_FILE), &self.profile).is_err()
        {
            return;
        }
        let context = self
            .context
            .get_or_insert_with(|| WebContext::new(Some(dir)));
        let built = WebViewBuilder::new_with_web_context(context)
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
        if let Ok(p) = built {
            self.panes.push((site.id, p));
        }
    }

    /// Close every pane and switch to a fresh, empty profile folder at once, so a
    /// pane opened again is signed out. The old folder is deleted as soon as the
    /// WebView2 processes let go of it, or at the next start.
    fn clear(&mut self) {
        if let Some((_, p)) = self.panes.first() {
            let _ = p.clear_all_browsing_data();
        }
        self.panes.clear();
        self.context = None;
        let old = std::mem::replace(&mut self.profile, new_profile_name());
        let _ = std::fs::create_dir_all(&self.root);
        let _ = std::fs::write(self.root.join(CURRENT_FILE), &self.profile);
        let old_dir = self.root.join(old);
        std::thread::spawn(move || {
            for _ in 0..60 {
                if !old_dir.exists() || std::fs::remove_dir_all(&old_dir).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
        notify(EventKind::Cleared, None);
    }
}

fn bounds(rect: Rect) -> Option<wry::Rect> {
    let (x, y, w, h) = rect.physical()?;
    Some(wry::Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: PhysicalSize::new(w, h).into(),
    })
}

fn new_profile_name() -> String {
    format!("p{}", uuid::Uuid::new_v4().simple())
}

/// Only names this module makes (`p` + 32 hex), so `current` can't point elsewhere.
fn valid_profile_name(s: &str) -> bool {
    s.len() == 33 && s.starts_with('p') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Delete every profile folder except `keep` (left over from "clear data").
fn remove_old_profiles(root: &Path, keep: &str) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name != keep && valid_profile_name(&name) && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names() {
        let n = new_profile_name();
        assert!(valid_profile_name(&n), "{n}");
        assert!(!valid_profile_name("../../x"));
        assert!(!valid_profile_name("webview"));
        assert!(!valid_profile_name(&format!("p{}", "g".repeat(32))));
    }

    #[test]
    fn old_profiles_are_removed_and_others_kept() {
        let root = std::env::temp_dir().join(format!("lemon-online-{}", new_profile_name()));
        let keep = new_profile_name();
        let old = new_profile_name();
        for d in [&keep, &old, &"other".to_string()] {
            std::fs::create_dir_all(root.join(d).join("Default")).unwrap();
        }
        remove_old_profiles(&root, &keep);
        assert!(root.join(&keep).exists());
        assert!(!root.join(&old).exists());
        assert!(root.join("other").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
