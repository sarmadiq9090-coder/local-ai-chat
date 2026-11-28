use super::*;

fn s(id: &str) -> &'static Site {
    site(id).expect("site")
}

#[test]
fn allowlisted_hosts_stay_in_the_pane() {
    let gpt = s("chatgpt");
    for url in [
        "https://chatgpt.com/",
        "https://chatgpt.com/c/123?x=1#y",
        "https://auth.openai.com/log-in",
        "https://login.live.com/oauth20_authorize.srf?x=1",
        "https://appleid.apple.com/auth/authorize",
        "https://challenges.cloudflare.com/cdn-cgi/x",
        "https://CHATGPT.com/",
        "blob:https://chatgpt.com/5b1c-uuid",
        "about:blank",
    ] {
        assert_eq!(decide(gpt, url), Nav::Allow, "{url}");
    }
    assert_eq!(decide(s("claude"), "https://claude.ai/new"), Nav::Allow);
    assert_eq!(
        decide(s("deepseek"), "https://chat.deepseek.com/sign_in"),
        Nav::Allow
    );
    assert_eq!(
        decide(s("copilot"), "https://copilot.com/landingv2"),
        Nav::Allow
    );
    assert_eq!(
        decide(
            s("copilot"),
            "https://login.microsoftonline.com/common/oauth2"
        ),
        Nav::Allow
    );
}

#[test]
fn tricky_hosts_never_match() {
    let gpt = s("chatgpt");
    for url in [
        "https://chatgpt.com.evil.io/",
        "https://evilchatgpt.com/",
        "https://chatgpt.co/",
        "https://xn--chatgt-0ve.com/", // a punycode lookalike
        "https://сhatgpt.com/",        // Cyrillic "с": becomes xn--...
        "https://chatgpt.com./",       // trailing dot
        "https://oaistatic.com.evil.io/",
        "https://claude.ai/", // another site's host
    ] {
        // External, or Block when the parser rejects it: never Allow.
        assert_ne!(decide(gpt, url), Nav::Allow, "{url}");
    }
    assert_eq!(decide(gpt, "https://chatgpt.com.evil.io/"), Nav::External);
    // `*.x` means subdomains only.
    assert_eq!(decide(gpt, "https://oaistatic.com/"), Nav::External);
    assert_ne!(decide(gpt, "https://.oaistatic.com/"), Nav::Allow);
}

#[test]
fn credentials_ports_and_odd_schemes_are_refused() {
    let gpt = s("chatgpt");
    assert_eq!(decide(gpt, "https://user@chatgpt.com/"), Nav::Block);
    assert_eq!(decide(gpt, "https://chatgpt.com@evil.io/"), Nav::Block);
    assert_eq!(decide(gpt, "https://u:p@chatgpt.com/"), Nav::Block);
    assert_eq!(decide(gpt, "https://chatgpt.com:8443/"), Nav::External);
    assert_eq!(decide(gpt, "http://chatgpt.com/"), Nav::External);
    // This computer is never a destination (Lemon's own server is on 127.0.0.1).
    for url in [
        "https://127.0.0.1:5123/api/app/status",
        "http://127.0.0.1:5123/api/app/update/check?local=1",
        "http://localhost:5123/",
        "https://localhost/",
        "http://app.localhost/",
        "http://[::1]:5123/",
        "http://[::ffff:127.0.0.1]/",
        "http://127.1/",
        "http://0x7f.0.0.1/",
        "http://2130706433/",
        "http://0.0.0.0/",
        "blob:https://localhost/uuid",
    ] {
        assert_eq!(decide(gpt, url), Nav::Block, "{url}");
    }
    for url in [
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "data:text/html,<b>x</b>",
        "ms-settings:",
        "blob:https://evil.io/uuid",
        "blob:http://chatgpt.com/uuid",
        "blob:blob:https://chatgpt.com/uuid",
        "not a url",
    ] {
        assert_eq!(decide(gpt, url), Nav::Block, "{url}");
    }
}

#[test]
fn google_sign_in_is_caught_everywhere() {
    for site in SITES {
        assert_eq!(
            decide(site, "https://accounts.google.com/o/oauth2/v2/auth?x=1"),
            Nav::Google,
            "{}",
            site.id
        );
        // Other Google pages simply open in the browser.
        assert_eq!(decide(site, "https://www.google.com/"), Nav::External);
    }
}

#[test]
fn gemini_and_the_kill_switch_open_in_the_browser() {
    let gemini = s("gemini");
    assert!(!embedded(gemini));
    assert_eq!(decide(gemini, "https://gemini.google.com/"), Nav::External);
    for site in SITES.iter().filter(|s| s.id != "gemini") {
        assert_eq!(embedded(site), ONLINE_EMBED, "{}", site.id);
        assert_eq!(decide(site, site.home), Nav::Allow, "{}", site.id);
    }
}

#[test]
fn rect_to_physical_pixels() {
    let r = Rect {
        x: 260.0,
        y: 48.5,
        w: 900.0,
        h: 700.0,
        scale: 1.25,
    };
    assert_eq!(r.physical(), Some((325, 61, 1125, 875)));
    let bad = |x: f64, scale: f64| Rect {
        x,
        y: 0.0,
        w: 1.0,
        h: 1.0,
        scale,
    };
    assert_eq!(bad(f64::NAN, 1.0).physical(), None);
    assert_eq!(bad(-5.0, 1.0).physical(), None);
    assert_eq!(bad(1e9, 1.0).physical(), None);
    assert_eq!(bad(0.0, 0.0).physical(), None);
}

/// The panes are plain browsers: the builder in `host.rs` must never add a page
/// script, a message channel, a custom scheme or a changed user agent.
#[test]
fn panes_get_no_scripts_no_ipc_and_no_user_agent() {
    let src = include_str!("host.rs");
    for forbidden in [
        "with_initialization_script",
        "with_ipc_handler",
        "with_custom_protocol",
        "with_asynchronous_custom_protocol",
        "with_user_agent",
        "with_devtools(true)",
        "evaluate_script",
        "with_drag_drop_handler",
        "with_html",
    ] {
        assert!(!src.contains(forbidden), "host.rs uses {forbidden}");
    }
    assert!(src.contains("with_devtools(cfg!(debug_assertions))"));
}

#[test]
fn events_count_up() {
    let rx = subscribe();
    let before = rx.borrow().seq;
    notify(EventKind::Google, Some("chatgpt"));
    let e = subscribe().borrow().clone();
    assert!(e.seq > before);
    assert_eq!(e.kind, EventKind::Google);
}

/// A reviewer's input: one parse per prefix would recurse once for each `blob:`.
#[test]
fn nested_blob_prefixes_do_not_recurse() {
    let url = format!("{}https://chatgpt.com/x", "blob:".repeat(3000));
    // A tiny stack: a recursive `decide` would overflow it long before depth 3000.
    let r = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || decide(s("chatgpt"), &url))
        .unwrap()
        .join()
        .expect("decide overflowed the stack");
    assert_eq!(r, Nav::Block);
    assert_eq!(
        decide(s("chatgpt"), "blob:blob:https://chatgpt.com/x"),
        Nav::Block
    );
    assert_eq!(
        decide(s("chatgpt"), "blob:https://chatgpt.com/x"),
        Nav::Allow
    );
}

#[test]
fn frames_may_only_load_known_hosts() {
    let gpt = s("chatgpt");
    for url in [
        "about:blank",
        "about:srcdoc",
        "https://chatgpt.com/frame",
        "https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/b/turnstile",
        "https://login.live.com/oauth20_authorize.srf",
        "https://appleid.apple.com/auth/authorize",
        "https://idmsa.apple.com/appleauth/auth/authorize/signin",
        "https://newassets.hcaptcha.com/captcha/v1/x/static/hcaptcha.html",
        "https://client-api.arkoselabs.com/v2/x/api.js",
        "https://www.google.com/recaptcha/api2/anchor",
        "https://accounts.google.com/gsi/button",
        "blob:https://chatgpt.com/uuid",
    ] {
        assert!(frame_allowed(gpt, url), "{url}");
    }
    for url in [
        "https://example.org/",
        "https://www.google.com/",
        "https://www.google.com/search?q=recaptcha/",
        "https://evil.io/challenges.cloudflare.com",
        "https://challenges.cloudflare.com.evil.io/",
        "https://hcaptcha.com.evil.io/",
        "http://chatgpt.com/",
        "https://chatgpt.com:8443/",
        "https://user@chatgpt.com/",
        "https://127.0.0.1:5123/",
        "data:text/html,<b>x</b>",
        "javascript:alert(1)",
        "file:///C:/x",
        "blob:https://example.org/uuid",
        "not a url",
    ] {
        assert!(!frame_allowed(gpt, url), "{url}");
    }
    // Each site's frames follow that site's own hosts.
    assert!(!frame_allowed(s("claude"), "https://login.live.com/"));
    assert!(frame_allowed(s("claude"), "https://claude.ai/x"));
    assert!(frame_allowed(s("copilot"), "https://login.live.com/"));
}

/// The frame policy and the per-service profile must stay wired into every pane (the handler
/// itself needs a live WebView2, which a unit test cannot start).
#[test]
fn every_pane_gets_the_frame_policy_and_its_own_profile() {
    let src = include_str!("host.rs");
    assert!(src.contains("add_FrameNavigationStarting"));
    assert!(src.contains("frame_allowed("));
    assert!(src.contains("site_dir("), "one profile folder per site");
    assert!(
        !src.contains("context: Option<WebContext>"),
        "a shared context again"
    );
}
