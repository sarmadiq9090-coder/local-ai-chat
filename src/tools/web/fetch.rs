//! «افتح الرابط» (`fetch_url`): reads one page the user gave or a search
//! returned. Not a crawler: one page per call, links inside it are never opened.
//!
//! - Wikipedia/Wiktionary, GitHub (repo → README, blob → raw file) and Stack
//!   Overflow question links are read through their official APIs.
//! - Any other link: http(s) on the default port only, no user:password, the
//!   host must resolve to public addresses only (no localhost, private, link-local,
//!   CGNAT or other special ranges) and the connection is pinned to the checked
//!   address (no DNS rebinding). robots.txt is honoured (RFC 9309). No cookies,
//!   no scripts, at most 3 redirects (each checked again), 2 MB, text types only.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use reqwest::Url;

use super::sources::{self, Kind, Source};
use super::{UA, api_get, html_to_text, net_err, read_body, take_slot};
use crate::tools::ToolError;

/// A page read for the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
}

fn bad(msg: &str) -> ToolError {
    ToolError::new("not_allowed", msg)
}

/// A public unicast address (not loopback, private, link-local, CGNAT,
/// documentation, benchmarking, multicast, reserved or unspecified).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_broadcast()
                || v.is_documentation()
                || v.is_unspecified()
                || v.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..20).contains(&o[1]))
                || o[0] >= 240)
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_public(IpAddr::V4(m));
            }
            let s = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64
                || s[0] == 0x2002) // 6to4 can wrap any IPv4
        }
    }
}

/// The URL if its form is allowed (scheme, port, no credentials, a host).
pub fn check_url(raw: &str) -> Result<Url, ToolError> {
    let u = Url::parse(raw.trim()).map_err(|_| bad("not a valid link"))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(bad("only http and https links can be opened"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(bad("links with a user name or password are not opened"));
    }
    if u.port().is_some() {
        return Err(bad("only the standard web ports are used"));
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
        || host.ends_with(".home.arpa")
    {
        return Err(bad("links to this PC or the local network are not opened"));
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !is_public(ip)
    {
        return Err(bad("links to this PC or the local network are not opened"));
    }
    Ok(u)
}

async fn resolve_public(u: &Url) -> Result<SocketAddr, ToolError> {
    let host = u
        .host_str()
        .unwrap_or("")
        .trim_matches(['[', ']'])
        .to_string();
    let port = u.port_or_known_default().unwrap_or(443);
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let addrs: Vec<SocketAddr> = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| ToolError::new("web_error", "the name lookup timed out"))?
    .map_err(|_| ToolError::new("web_error", "this site's name was not found"))?
    .collect();
    if addrs.is_empty() || !addrs.iter().all(|a| is_public(a.ip())) {
        return Err(bad(
            "this site points to the local network; it is not opened",
        ));
    }
    Ok(addrs[0])
}

/// One GET pinned to the checked address; `(status, location, content type, body)`.
async fn pinned_get(u: &Url) -> Result<(u16, Option<String>, String, String), ToolError> {
    let addr = resolve_public(u).await?;
    let host = u.host_str().unwrap_or("").to_string();
    take_slot(&host, Duration::from_millis(1000)).await?;
    let client = reqwest::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve(&host, addr)
        .build()
        .map_err(net_err)?;
    let resp = client
        .get(u.clone())
        .header(
            reqwest::header::ACCEPT,
            "text/html,text/plain;q=0.9,*/*;q=0.1",
        )
        .send()
        .await
        .map_err(net_err)?;
    let status = resp.status().as_u16();
    let h = resp.headers();
    let location = h
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let ctype = h
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(n) = resp.content_length()
        && n > super::MAX_BODY as u64
    {
        return Err(ToolError::new("too_large", "the page is larger than 2 MB"));
    }
    let body = if (200..300).contains(&status) || status == 404 || status >= 500 {
        read_body(resp).await?
    } else {
        String::new()
    };
    Ok((status, location, ctype, body))
}

// ---------- robots.txt ----------

/// Origin → its rules for Lemon (None = everything disallowed).
#[allow(clippy::type_complexity)]
static ROBOTS: LazyLock<Mutex<HashMap<String, Option<Vec<(bool, String)>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The rules (allow?, path prefix) of robots.txt that apply to user agent
/// "lemon": its own group if there is one, else the `*` group.
#[allow(clippy::type_complexity)]
pub fn robots_rules(txt: &str) -> Vec<(bool, String)> {
    let mut groups: Vec<(Vec<String>, Vec<(bool, String)>)> = Vec::new();
    let mut in_agents = false;
    for line in txt.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        match k.as_str() {
            "user-agent" => {
                if !in_agents {
                    groups.push((Vec::new(), Vec::new()));
                }
                in_agents = true;
                if let Some(g) = groups.last_mut() {
                    g.0.push(v.to_ascii_lowercase());
                }
            }
            "allow" | "disallow" => {
                in_agents = false;
                if let Some(g) = groups.last_mut()
                    && !(k == "disallow" && v.is_empty())
                {
                    g.1.push((k == "allow", v));
                }
            }
            _ => {}
        }
    }
    let pick = |name: &str| {
        groups
            .iter()
            .filter(|g| g.0.iter().any(|a| a == name))
            .flat_map(|g| g.1.clone())
            .collect::<Vec<_>>()
    };
    let own = pick("lemon");
    if groups.iter().any(|g| g.0.iter().any(|a| a == "lemon")) {
        own
    } else {
        pick("*")
    }
}

fn robots_match(pattern: &str, path: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pat.split('*').collect();
    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if let Some(f) = path[pos..].find(part) {
            pos += f + part.len();
        } else {
            return false;
        }
    }
    !anchored || pos == path.len() || pat.ends_with('*')
}

/// Longest matching rule wins; on a tie, allow.
pub fn robots_allows(rules: &[(bool, String)], path: &str) -> bool {
    let mut best: Option<(usize, bool)> = None;
    for (allow, pat) in rules {
        if robots_match(pat, path) {
            let n = pat.len();
            match best {
                Some((m, a)) if m > n || (m == n && a) => {}
                _ => best = Some((n, *allow)),
            }
        }
    }
    best.is_none_or(|(_, a)| a)
}

async fn robots_ok(u: &Url) -> Result<bool, ToolError> {
    let origin = format!("{}://{}", u.scheme(), u.host_str().unwrap_or(""));
    let path = match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_string(),
    };
    let cached = ROBOTS.lock().unwrap().get(&origin).cloned();
    let rules = match cached {
        Some(r) => r,
        None => {
            let robots =
                Url::parse(&format!("{origin}/robots.txt")).map_err(|_| bad("bad link"))?;
            let r = match pinned_get(&robots).await {
                Ok((s, _, _, body)) if (200..300).contains(&s) => Some(robots_rules(&body)),
                Ok((s, ..)) if (300..500).contains(&s) => Some(Vec::new()), // none: all allowed
                Ok(_) | Err(_) => None, // unreachable or 5xx: treat as disallowed
            };
            let mut m = ROBOTS.lock().unwrap();
            if m.len() > 200 {
                m.clear();
            }
            m.insert(origin, r.clone());
            r
        }
    };
    Ok(rules.is_some_and(|r| robots_allows(&r, &path)))
}

// ---------- known sites through their APIs ----------

/// The API request for a link of a known site, if any.
pub fn api_route(u: &Url) -> Option<(Url, Option<&'static str>, Kind, Source)> {
    let host = u.host_str()?.to_ascii_lowercase();
    let segs: Vec<String> = u
        .path_segments()?
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect();
    let wiki = |kind: &str, lang: &str| {
        (segs.len() == 2 && segs[0] == "wiki")
            .then(|| sources::page_url(kind, lang, &segs[1].replace('_', " ")))
    };
    match host.as_str() {
        "ar.wikipedia.org" | "ar.m.wikipedia.org" => {
            wiki("wikipedia", "ar").map(|x| (x, None, Kind::MediaWikiPage, Source::Wikipedia))
        }
        "en.wikipedia.org" | "en.m.wikipedia.org" => {
            wiki("wikipedia", "en").map(|x| (x, None, Kind::MediaWikiPage, Source::Wikipedia))
        }
        "ar.wiktionary.org" => {
            wiki("wiktionary", "ar").map(|x| (x, None, Kind::MediaWikiPage, Source::Wiktionary))
        }
        "en.wiktionary.org" => {
            wiki("wiktionary", "en").map(|x| (x, None, Kind::MediaWikiPage, Source::Wiktionary))
        }
        "github.com" | "www.github.com" => {
            let ok = |s: &str| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            };
            if segs.len() == 2 && ok(&segs[0]) && ok(&segs[1]) {
                let api = Url::parse(&format!(
                    "https://api.github.com/repos/{}/{}/readme",
                    segs[0], segs[1]
                ))
                .ok()?;
                Some((api, Some(sources::GH_RAW), Kind::Text, Source::Github))
            } else if segs.len() >= 5 && segs[2] == "blob" && ok(&segs[0]) && ok(&segs[1]) {
                let rest = u.path().splitn(5, '/').nth(4)?; // ref/path…, still encoded
                let raw = Url::parse(&format!(
                    "https://raw.githubusercontent.com/{}/{}/{}",
                    segs[0], segs[1], rest
                ))
                .ok()?;
                Some((raw, None, Kind::Text, Source::Github))
            } else {
                None
            }
        }
        "raw.githubusercontent.com" => Some((u.clone(), None, Kind::Text, Source::Github)),
        h if (h == "stackoverflow.com"
            || h == "superuser.com"
            || h == "serverfault.com"
            || h == "askubuntu.com")
            && segs.len() >= 2
            && segs[0] == "questions"
            && segs[1].chars().all(|c| c.is_ascii_digit()) =>
        {
            let site = h.trim_end_matches(".com");
            Some((
                sources::answers_url(&segs[1], site),
                None,
                Kind::StackAnswers,
                Source::StackOverflow,
            ))
        }
        _ => None,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads `raw` (already allowed by the caller): API for known sites, else the
/// checked generic fetch.
pub async fn read(data_dir: &std::path::Path, raw: &str) -> Result<Page, ToolError> {
    let u = check_url(raw)?;
    if let Some((api, accept, kind, source)) = api_route(&u) {
        let body = api_get(data_dir, &api, accept).await?;
        if kind == Kind::Text {
            return Ok(Page {
                url: u.to_string(),
                title: u.path().trim_matches('/').to_string(),
                text: body,
            });
        }
        let hits = sources::parse(kind, source, &body);
        if hits.is_empty() {
            return Err(ToolError::new("not_found", "the page has no text"));
        }
        let title = if kind == Kind::StackAnswers {
            "Stack Overflow answers (CC BY-SA)".to_string()
        } else {
            hits[0].title.clone()
        };
        let text = hits
            .iter()
            .map(|h| format!("{} — {} ({})\n{}", h.title, h.url, h.meta, h.text))
            .collect::<Vec<_>>()
            .join("\n\n");
        let text = if kind == Kind::StackAnswers {
            text
        } else {
            hits[0].text.clone()
        };
        return Ok(Page {
            url: u.to_string(),
            title,
            text,
        });
    }
    let mut cur = u;
    for _ in 0..=3 {
        let key = super::cache_key(cur.as_str(), Some("page"));
        if let Some(body) = super::cache_get(data_dir, &key) {
            let (title, text) = html_to_text(&body);
            return Ok(Page {
                url: cur.to_string(),
                title,
                text,
            });
        }
        if !robots_ok(&cur).await? {
            return Err(ToolError::new(
                "robots",
                "this site asks programs not to read this page (robots.txt)",
            ));
        }
        let (status, location, ctype, body) = pinned_get(&cur).await?;
        if (300..400).contains(&status) {
            let next = location
                .and_then(|l| cur.join(&l).ok())
                .ok_or_else(|| ToolError::new("web_error", "a redirect without a target"))?;
            cur = check_url(next.as_str())?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(ToolError::new(
                "web_error",
                format!("the site answered {status}"),
            ));
        }
        let texty = ctype.is_empty()
            || ctype.starts_with("text/")
            || ctype.contains("html")
            || ctype.contains("json")
            || ctype.contains("xml");
        if !texty {
            return Err(ToolError::new("not_text", "this link is not a text page"));
        }
        super::cache_put(data_dir, &key, &body);
        let (title, text) = if ctype.contains("html") || body.trim_start().starts_with('<') {
            html_to_text(&body)
        } else {
            (String::new(), body)
        };
        return Ok(Page {
            url: cur.to_string(),
            title,
            text,
        });
    }
    Err(ToolError::new("web_error", "too many redirects"))
}
