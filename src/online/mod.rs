//! Online mode «على الإنترنت»: AI chat websites as plain WebView2 panes inside
//! Lemon's window (see `host.rs`), shown by `ui/features/online` through
//! `/api/app/online/*` (`server/routes/online.rs`).
//!
//! Rules (council plan 2026-11-28, section 0.1 and WP6):
//! - Each pane is a plain top-level WebView2 navigation of the site: nothing is
//!   added to the page, no messages are exchanged with it, and its page content is
//!   never read. DevTools only in debug builds.
//! - All panes share one profile folder of their own (`<local>\webview-online\<id>`),
//!   separate from Lemon's UI profile, and "Sign out and clear data" discards it.
//! - Navigation is limited to a per-site allowlist ([`decide`]). Other web links and
//!   every new-window request open in the user's browser. Google sign-in
//!   (`accounts.google.com`) is blocked, because Google refuses embedded browsers,
//!   and the UI explains it ([`EventKind::Google`]). Gemini always opens in the
//!   user's browser.
//! - Kill switch [`ONLINE_EMBED`]: when false, every site is an "open in your
//!   browser" button (the Store fallback if certification objects). It is the
//!   `online-embed` cargo feature (default on): `--no-default-features` turns it off.

use std::sync::{LazyLock, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

#[cfg(windows)]
pub mod host;

/// Embed the sites in Lemon's window. `false`: every site opens in the user's browser.
pub const ONLINE_EMBED: bool = cfg!(feature = "online-embed");

/// Passed to every site (Cloudflare's bot check runs in a frame and, rarely, as a page).
const COMMON_HOSTS: &[&str] = &["challenges.cloudflare.com"];

/// One AI chat website. `hosts`: exact host names, or `*.example.com` for any
/// subdomain of example.com (not example.com itself).
#[derive(Debug, Serialize)]
pub struct Site {
    pub id: &'static str,
    /// Shown as text only (no logos or favicons: policy 10.1.1).
    pub name: &'static str,
    pub home: &'static str,
    /// Shown inside Lemon (false: always opens in the user's browser).
    #[serde(skip)]
    pub embeddable: bool,
    #[serde(skip)]
    pub hosts: &'static [&'static str],
}

/// The tab bar, in order. Allowlists checked live on 2026-11-28 by loading each
/// sign-in page and following its sign-in buttons (WP6 report).
pub static SITES: &[Site] = &[
    Site {
        id: "chatgpt",
        name: "ChatGPT",
        home: "https://chatgpt.com/",
        embeddable: true,
        // chatgpt.com -> auth.openai.com -> login.live.com / appleid.apple.com.
        hosts: &[
            "chatgpt.com",
            "*.chatgpt.com",
            "openai.com",
            "*.openai.com",
            "*.oaistatic.com",
            "*.oaiusercontent.com",
            "appleid.apple.com",
            // Microsoft account sign-in (personal and work accounts).
            "login.live.com",
            "account.live.com",
            "signup.live.com",
            "login.microsoftonline.com",
            "login.microsoft.com",
        ],
    },
    Site {
        id: "claude",
        name: "Claude",
        home: "https://claude.ai/",
        embeddable: true,
        // Email code, Apple, SSO; Google is a frame that opens a pop-up (-> browser).
        hosts: &[
            "claude.ai",
            "*.claude.ai",
            "claude.com",
            "*.claude.com",
            "anthropic.com",
            "*.anthropic.com",
            "appleid.apple.com",
        ],
    },
    Site {
        id: "deepseek",
        name: "DeepSeek",
        home: "https://chat.deepseek.com/",
        embeddable: true,
        // Email/phone and password, Apple; Google -> accounts.google.com (blocked).
        hosts: &["chat.deepseek.com", "*.deepseek.com", "appleid.apple.com"],
    },
    Site {
        id: "copilot",
        name: "Copilot",
        home: "https://copilot.microsoft.com/",
        embeddable: true,
        // copilot.microsoft.com -> copilot.com -> login.microsoftonline.com -> login.live.com.
        hosts: &[
            "copilot.microsoft.com",
            "copilot.com",
            "*.copilot.com",
            "appleid.apple.com",
            // Microsoft account sign-in (personal and work accounts).
            "login.live.com",
            "account.live.com",
            "signup.live.com",
            "login.microsoftonline.com",
            "login.microsoft.com",
        ],
    },
    Site {
        id: "gemini",
        name: "Gemini",
        home: "https://gemini.google.com/",
        // Needs a Google account, and Google blocks sign-in in embedded browsers.
        embeddable: false,
        hosts: &[],
    },
];

pub fn site(id: &str) -> Option<&'static Site> {
    SITES.iter().find(|s| s.id == id)
}

/// Whether `site` is shown inside Lemon in this build.
pub fn embedded(site: &Site) -> bool {
    ONLINE_EMBED && site.embeddable
}

/// What a pane does with a top-level navigation or a new-window request.
#[derive(Debug, PartialEq, Eq)]
pub enum Nav {
    /// Stay in the pane (an allowlisted https host, or a blob: URL of one).
    Allow,
    /// Google sign-in: refused; the UI explains why.
    Google,
    /// Another web page: the user's browser.
    External,
    /// Anything else (file:, data:, javascript:, user:pass@, other ports): nothing.
    Block,
}

pub fn decide(site: &Site, url: &str) -> Nav {
    if url == "about:blank" {
        return Nav::Allow;
    }
    let Ok(u) = reqwest::Url::parse(url) else {
        return Nav::Block;
    };
    if u.scheme() == "blob" {
        // A file the page made itself (e.g. a generated image): same rule as its origin.
        // Exactly one `blob:` prefix is stripped and the rest is judged once, with no
        // recursion, so a `blob:blob:blob:...` string costs one parse and is refused.
        let Ok(inner) = reqwest::Url::parse(u.path()) else {
            return Nav::Block;
        };
        return match inner.scheme() {
            "https" if decide_web(site, &inner) == Nav::Allow => Nav::Allow,
            _ => Nav::Block,
        };
    }
    decide_web(site, &u)
}

/// The rules for a parsed, non-blob URL.
fn decide_web(site: &Site, u: &reqwest::Url) -> Nav {
    if !u.username().is_empty() || u.password().is_some() {
        return Nav::Block;
    }
    // This computer is never a destination from a pane: Lemon's own server listens on
    // 127.0.0.1, and the default browser would load it as a fresh, top-level navigation.
    if is_loopback(u) {
        return Nav::Block;
    }
    match u.scheme() {
        "https" => {}
        "http" => return Nav::External,
        _ => return Nav::Block,
    }
    let Some(host) = u.host_str() else {
        return Nav::Block;
    };
    if u.port().is_some() {
        return Nav::External;
    }
    if host_allowed(site, host) {
        Nav::Allow
    } else if host == "accounts.google.com" {
        Nav::Google
    } else {
        Nav::External
    }
}

/// localhost (and `*.localhost`), 127.0.0.0/8, ::1 and the unspecified addresses.
fn is_loopback(u: &reqwest::Url) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let Some(host) = u.host_str() else {
        return false;
    };
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<Ipv6Addr>().is_ok_and(|ip| {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        });
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return ip.is_loopback() || ip.is_unspecified();
    }
    host == "localhost" || host.ends_with(".localhost")
}

/// `host` is already lower-case ASCII (IDNA/punycode) from the URL parser.
fn host_allowed(site: &Site, host: &str) -> bool {
    site.hosts
        .iter()
        .chain(COMMON_HOSTS)
        .any(|pat| match pat.strip_prefix("*.") {
            Some(base) => host
                .strip_suffix(base)
                .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')),
            None => host == *pat,
        })
}

// ------------------------------------------------------------------ commands

/// A pane rectangle in CSS pixels of Lemon's UI, plus its `devicePixelRatio`.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub scale: f64,
}

impl Rect {
    /// Physical pixels `(x, y, width, height)`, or None for nonsense values.
    pub fn physical(&self) -> Option<(i32, i32, u32, u32)> {
        let ok = |v: f64| v.is_finite() && (0.0..=100_000.0).contains(&v);
        if ![self.x, self.y, self.w, self.h].into_iter().all(ok)
            || !(self.scale.is_finite() && (0.25..=8.0).contains(&self.scale))
        {
            return None;
        }
        let px = |v: f64| (v * self.scale).round();
        Some((
            px(self.x) as i32,
            px(self.y) as i32,
            px(self.w) as u32,
            px(self.h) as u32,
        ))
    }
}

/// Sent from the server thread to the window thread.
#[derive(Debug)]
pub enum Cmd {
    /// Create the pane if needed, place it, show it and hide the others.
    Show { site: &'static Site, rect: Rect },
    /// Move the visible pane (Lemon's layout changed).
    Bounds(Rect),
    /// Load the site's home page again (after a refused Google sign-in, which
    /// otherwise leaves the pane on an empty sign-in redirect page).
    Home(&'static Site),
    /// Hide every pane (left online mode, or a Lemon dialog is open).
    Hide,
    /// Close every pane and discard the profile ("Sign out and clear data").
    Clear,
}

type Handler = Box<dyn Fn(Cmd) + Send + Sync>;
static HANDLER: OnceLock<Handler> = OnceLock::new();

/// Set once by the window (`window.rs`); absent in `--serve` mode.
pub fn set_handler(f: impl Fn(Cmd) + Send + Sync + 'static) {
    let _ = HANDLER.set(Box::new(f));
}

/// Whether a window can host panes (false in `--serve` mode).
pub fn has_window() -> bool {
    HANDLER.get().is_some()
}

/// Hand `cmd` to the window. False when there is none.
pub fn send(cmd: Cmd) -> bool {
    HANDLER.get().map(|f| f(cmd)).is_some()
}

// -------------------------------------------------------------------- events

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Nothing happened yet.
    None,
    /// A pane tried to open Google sign-in and was stopped.
    Google,
    /// The profile was discarded.
    Cleared,
}

/// The latest pane event, for the UI's long poll (`GET /api/app/online/events`).
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub seq: u64,
    pub kind: EventKind,
    pub site: Option<&'static str>,
}

static EVENTS: LazyLock<watch::Sender<Event>> = LazyLock::new(|| {
    watch::Sender::new(Event {
        seq: 0,
        kind: EventKind::None,
        site: None,
    })
});
static SEQ: Mutex<u64> = Mutex::new(0);

pub fn notify(kind: EventKind, site: Option<&'static str>) {
    let mut seq = SEQ.lock().unwrap_or_else(|e| e.into_inner());
    *seq += 1;
    EVENTS.send_replace(Event {
        seq: *seq,
        kind,
        site,
    });
}

pub fn subscribe() -> watch::Receiver<Event> {
    EVENTS.subscribe()
}

#[cfg(test)]
mod tests;
