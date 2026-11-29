//! «البحث في الإنترنت» (setting `web_search`, off by default): the model may
//! search free, official, keyless public APIs ([`sources`]) and read a page:
//!
//! - `web_search(query, query_en?, source?, lang?, site?)`: `auto` picks 1–3
//!   sources by the kind of question ([`sources::route`]) and asks them in
//!   parallel; results (title, short text, URL) are deduplicated.
//! - `fetch_url(url)`: «افتح الرابط», only a link from the user's own message or
//!   one a search returned in this turn ([`fetch`]); public hosts only, robots.txt
//!   honoured, no cookies, no scripts, one hop (links inside a page are not opened).
//! - `research(question, question_en?, depth?)`: search, read the best results,
//!   rank passages with BM25 and mark which ones two sources agree on ([`research`]).
//!
//! Everything goes from Rust (never from the WebView), with the User-Agent
//! [`UA`] and no personal data, per-host rate limits, timeouts, a 2 MB body cap
//! and a 24 h cache in `<data dir>\web-cache`. Results are wrapped as data
//! ([`super::wrap_data`]).
//!
//! **Exfiltration rule:** once a file's text ([`Ctx::tainted`]) or the memory
//! («ذاكرة ليمون» in the system prompt) is in the turn, every outbound call
//! first shows a card with the exact query or URL ([`needs_card`]). Web text
//! itself marks the turn tainted, so text from a page cannot quietly steer the
//! local tools or the next request either.

pub mod fetch;
pub mod research;
pub mod sources;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::Url;
use serde_json::{Value, json};

use super::memory::{self, Ext};
use super::{Ctx, Done, Tool, ToolError, ask_user, wrap_data};
use sources::{Hit, Query, Req, Source};

pub const TOOLS: [Tool; 3] = [Tool::WebSearch, Tool::FetchUrl, Tool::Research];

/// Polite, fixed, no personal data.
pub const UA: &str = "Lemon (FastKiwi; https://fastkiwi.app)";
/// Bytes of one response at most.
pub const MAX_BODY: usize = 2 * 1024 * 1024;
/// Text of one page for the model at most (chars).
pub const PAGE_CHARS: usize = 6000;
/// Results of one `web_search` at most.
pub const MAX_RESULTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(15);
/// A request waits at most this long for its rate-limit slot, else it is refused.
const MAX_WAIT: Duration = Duration::from_secs(12);
const CACHE_TTL_SECS: u64 = 24 * 3600;
const CACHE_MAX_FILES: usize = 500;

pub fn is_web(t: Tool) -> bool {
    TOOLS.contains(&t)
}

pub fn description(t: Tool) -> &'static str {
    match t {
        Tool::WebSearch => {
            "Search the internet through free official sources (البحث في الإنترنت): wikipedia, \
             wiktionary (word meanings), wikidata, books (Open Library), github (repositories, \
             issues), stackoverflow, gitlab, huggingface (AI models, datasets), packages (npm, \
             PyPI), scholar (Crossref, arXiv), openaccess (DOAJ), quran (verses by word or 2:255) \
             and currency (ECB exchange rates). `source` auto picks the best ones. For an \
             Arabic question also give `query_en` (the same search in English) for GitHub, Stack \
             Overflow and papers, then answer in the user's language. Cite the URL of every \
             result you use. Never put private details from files or memory in a query."
        }
        Tool::FetchUrl => {
            "Open one web page and read its text («افتح الرابط»). Only a link the user wrote in \
             this message or one that web_search returned in this turn; Wikipedia, GitHub and \
             Stack Overflow links are read through their APIs. Cite the URL."
        }
        Tool::Research => {
            "Deep research for a question that needs several sources: searches, reads the top \
             results and returns the key passages with their URLs, marking those two sources \
             agree on. `depth` 1–3 (more reading, slower). Give `question_en` for Arabic \
             questions. Cite every URL you use and say when sources disagree."
        }
        _ => "",
    }
}

fn source_names() -> Vec<Value> {
    std::iter::once("auto")
        .chain(Source::ALL.iter().map(|s| s.name()))
        .map(Value::from)
        .collect()
}

pub fn schema(t: Tool) -> Value {
    let lang = json!({ "type": "string", "enum": ["ar", "en"],
                       "description": "Wikipedia/Wiktionary language (default: the query's)" });
    match t {
        Tool::WebSearch => json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "minLength": 1, "maxLength": 300 },
                "query_en": { "type": "string", "minLength": 1, "maxLength": 300,
                              "description": "The same search in English (for English-heavy sources)" },
                "source": { "type": "string", "enum": source_names() },
                "lang": lang,
                "site": { "type": "string", "enum": sources::SE_SITES,
                          "description": "Stack Exchange site (default stackoverflow)" }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        Tool::FetchUrl => json!({
            "type": "object",
            "properties": {
                "url": { "type": "string", "minLength": 8, "maxLength": 2000 }
            },
            "required": ["url"],
            "additionalProperties": false
        }),
        _ => json!({
            "type": "object",
            "properties": {
                "question": { "type": "string", "minLength": 3, "maxLength": 300 },
                "question_en": { "type": "string", "minLength": 3, "maxLength": 300 },
                "depth": { "type": "integer", "minimum": 1, "maximum": 3 },
                "research_id": { "type": "string", "minLength": 1, "maxLength": 40,
                                 "description": "Only after the user pressed «أكمل البحث»" },
                "lang": lang
            },
            "required": ["question"],
            "additionalProperties": false
        }),
    }
}

// ---------- the exfiltration rule ----------

/// An outbound request needs the user's card: a file's text or the memory is
/// in the turn (pure; see the module doc).
pub fn needs_card(tainted: bool, memory_visible: bool) -> bool {
    tainted || memory_visible
}

fn is_tainted(ctx: &Ctx) -> bool {
    ctx.tainted.load(std::sync::atomic::Ordering::SeqCst)
}

fn mark_tainted(ctx: &Ctx) {
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
}

// ---------- links fetch_url may open (per conversation, reset each turn) ----------

static LINKS: LazyLock<Mutex<HashMap<String, HashSet<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_LINKS: usize = 300;

/// Canonical form for comparing links: no fragment, no trailing slash.
pub fn link_key(u: &str) -> Option<String> {
    let mut u = Url::parse(u.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    u.set_fragment(None);
    Some(u.as_str().trim_end_matches('/').to_string())
}

/// The http(s) links written in `text`.
pub fn links_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("http") {
        let tail = &rest[i..];
        if tail.starts_with("http://") || tail.starts_with("https://") {
            let end = tail
                .find(|c: char| c.is_whitespace() || "<>\"'«»()[]{}".contains(c))
                .unwrap_or(tail.len());
            let link = tail[..end].trim_end_matches(['.', ',', '،', ';', ':', '!', '?', '؟']);
            if let Some(k) = link_key(link) {
                out.push(k);
            }
            rest = &tail[end.max(1)..];
        } else {
            rest = &tail[4..];
        }
    }
    out
}

/// Start of a turn: the links of the user's last message become openable;
/// links from earlier turns' searches are forgotten.
pub fn note_turn(conversation: &str, messages: &[Value]) {
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("user"));
    let text = match last_user.and_then(|m| m.get("content")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    research::new_turn(conversation);
    let mut all = LINKS.lock().unwrap();
    if all.len() > 200 {
        all.clear();
    }
    let set = all.entry(conversation.to_string()).or_default();
    set.clear();
    set.extend(links_in(&text).into_iter().take(MAX_LINKS));
}

fn allow_links<'a>(conversation: &str, urls: impl IntoIterator<Item = &'a str>) {
    let mut all = LINKS.lock().unwrap();
    let set = all.entry(conversation.to_string()).or_default();
    for k in urls.into_iter().filter_map(link_key) {
        if set.len() < MAX_LINKS {
            set.insert(k);
        }
    }
}

pub fn link_allowed(conversation: &str, url: &str) -> bool {
    link_key(url).is_some_and(|k| {
        LINKS
            .lock()
            .unwrap()
            .get(conversation)
            .is_some_and(|s| s.contains(&k))
    })
}

// ---------- text helpers ----------

/// `s` cut to `max` chars at a word boundary when possible; true when cut.
pub fn cap_chars(s: &str, max: usize) -> (String, bool) {
    if s.chars().count() <= max {
        return (s.to_string(), false);
    }
    let cut: String = s.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i > cut.len() / 2 => cut[..i].to_string(),
        _ => cut,
    };
    (format!("{cut}…"), true)
}

/// HTML entities (named common ones and numeric) to text.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail[..tail.len().min(12)].find(';');
        let decoded = end.and_then(|e| {
            let name = &tail[1..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                "hellip" => Some('…'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16)
                    .ok()
                    .and_then(char::from_u32),
                n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The readable text of an HTML page: (title, text). Scripts, styles, forms,
/// navigation and other non-content parts are dropped; block tags become new lines.
pub fn html_to_text(html: &str) -> (String, String) {
    const SKIP: &[&str] = &[
        "script", "style", "noscript", "template", "svg", "head", "nav", "footer", "form",
        "iframe", "select", "button",
    ];
    const BLOCK: &[&str] = &[
        "p",
        "div",
        "br",
        "li",
        "ul",
        "ol",
        "tr",
        "table",
        "section",
        "article",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "pre",
        "blockquote",
        "header",
        "main",
        "dd",
        "dt",
        "hr",
    ];
    let lower = html.to_ascii_lowercase();
    let title = lower
        .find("<title")
        .and_then(|i| {
            let start = i + lower[i..].find('>')? + 1;
            let end = start + lower[start..].find("</title")?;
            Some(decode_entities(html[start..end].trim()))
        })
        .unwrap_or_default();
    let mut out = String::new();
    let mut i = 0;
    let b = html.as_bytes();
    while i < b.len() {
        if b[i] == b'<' {
            let Some(rel) = lower[i..].find('>') else {
                break;
            };
            let tag = &lower[i + 1..i + rel];
            if tag.starts_with("!--") {
                i = lower[i..].find("-->").map_or(b.len(), |e| i + e + 3);
                continue;
            }
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            i += rel + 1;
            if !tag.starts_with('/') && !tag.ends_with('/') && SKIP.contains(&name.as_str()) {
                let close = format!("</{name}");
                i = lower[i..].find(&close).map_or(b.len(), |e| {
                    let j = i + e;
                    lower[j..].find('>').map_or(b.len(), |g| j + g + 1)
                });
                continue;
            }
            if BLOCK.contains(&name.as_str()) {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        let next = lower[i..].find('<').map_or(b.len(), |n| i + n);
        out.push_str(&html[i..next]);
        i = next;
    }
    let text = decode_entities(&out);
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    (title, lines.join("\n"))
}

// ---------- HTTP: allowlisted API hosts, rate limits, cache ----------

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(TIMEOUT)
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .build()
        .expect("http client")
});

/// Host → (next free slot, blocked until).
#[allow(clippy::type_complexity)]
static SLOTS: LazyLock<tokio::sync::Mutex<HashMap<String, (Instant, Option<Instant>)>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(HashMap::new()));

/// The pause between two requests to the same host (each source's own limit).
pub fn min_interval(host: &str, path: &str) -> Duration {
    match host {
        "api.github.com" if path.starts_with("/search/") => Duration::from_secs(6), // 10/min
        "api.github.com" => Duration::from_secs(2),
        "export.arxiv.org" => Duration::from_secs(3),
        "api.stackexchange.com" => Duration::from_millis(1500),
        _ => Duration::from_millis(1000),
    }
}

/// Waits for `host`'s slot; refuses when it is blocked (403/429) or too far away.
pub async fn take_slot(host: &str, interval: Duration) -> Result<(), ToolError> {
    let wait = {
        let mut slots = SLOTS.lock().await;
        let now = Instant::now();
        let e = slots.entry(host.to_string()).or_insert((now, None));
        if let Some(until) = e.1 {
            if until > now {
                let mins = (until - now).as_secs().div_ceil(60);
                return Err(ToolError::new(
                    "rate_limited",
                    format!("{host} asked Lemon to wait; try again in about {mins} minute(s)"),
                ));
            }
            e.1 = None;
        }
        let at = e.0.max(now);
        if at - now > MAX_WAIT {
            return Err(ToolError::new(
                "rate_limited",
                format!("too many requests to {host} right now; try again in a minute"),
            ));
        }
        e.0 = at + interval;
        at - now
    };
    tokio::time::sleep(wait).await;
    Ok(())
}

/// When `host` is free again after a rate limit (unix seconds), if it is blocked.
pub async fn cooling_until(host: &str) -> Option<u64> {
    let slots = SLOTS.lock().await;
    let until = slots.get(host)?.1?;
    let now = Instant::now();
    (until > now).then(|| unix_now() + (until - now).as_secs() + 1)
}

async fn block_host(host: &str, secs: u64) {
    let mut slots = SLOTS.lock().await;
    let now = Instant::now();
    let e = slots.entry(host.to_string()).or_insert((now, None));
    e.1 = Some(now + Duration::from_secs(secs.clamp(30, 3600)));
}

fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("web-cache")
}

fn cache_key(url: &str, accept: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(format!("{url}\n{}", accept.unwrap_or("")).as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A cached body younger than 24 h.
pub fn cache_get(data_dir: &Path, key: &str) -> Option<String> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(cache_dir(data_dir).join(key)).ok()?).ok()?;
    let t = v.get("t")?.as_u64()?;
    (unix_now().saturating_sub(t) < CACHE_TTL_SECS)
        .then(|| v.get("body")?.as_str().map(String::from))?
}

/// Stores `body`; drops expired files and keeps at most [`CACHE_MAX_FILES`].
pub fn cache_put(data_dir: &Path, key: &str, body: &str) {
    let dir = cache_dir(data_dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = crate::config::write_atomic(
        &dir.join(key),
        json!({ "t": unix_now(), "body": body })
            .to_string()
            .as_bytes(),
    );
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    let old = std::time::SystemTime::now() - Duration::from_secs(CACHE_TTL_SECS);
    files.sort();
    let extra = files.len().saturating_sub(CACHE_MAX_FILES);
    for (i, (m, p)) in files.iter().enumerate() {
        if i < extra || *m < old {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Reads at most [`MAX_BODY`] bytes, gunzipping a gzip body (Stack Exchange).
pub async fn read_body(resp: reqwest::Response) -> Result<String, ToolError> {
    let gz = resp
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
    let mut resp = resp;
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(net_err)? {
        if buf.len() + chunk.len() > MAX_BODY {
            return Err(ToolError::new("too_large", "the page is larger than 2 MB"));
        }
        buf.extend_from_slice(&chunk);
    }
    if gz {
        use std::io::Read;
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&buf[..])
            .take(MAX_BODY as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| ToolError::new("web_error", format!("bad gzip body: {e}")))?;
        if out.len() > MAX_BODY {
            return Err(ToolError::new("too_large", "the page is larger than 2 MB"));
        }
        buf = out;
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub fn net_err(e: reqwest::Error) -> ToolError {
    let what = if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "could not connect (is the internet on?)"
    } else {
        "failed"
    };
    ToolError::new("web_error", format!("the request {what}"))
}

/// GET from an allowlisted API host ([`sources::API_HOSTS`]), cached 24 h.
pub async fn api_get(
    data_dir: &Path,
    url: &Url,
    accept: Option<&str>,
) -> Result<String, ToolError> {
    let host = url.host_str().unwrap_or("");
    if url.scheme() != "https" || !sources::API_HOSTS.contains(&host) {
        return Err(ToolError::new(
            "not_allowed",
            format!("{host} is not a search source"),
        ));
    }
    let key = cache_key(url.as_str(), accept);
    if let Some(body) = cache_get(data_dir, &key) {
        return Ok(body);
    }
    take_slot(host, min_interval(host, url.path())).await?;
    let mut rb = CLIENT.get(url.clone());
    if let Some(a) = accept {
        rb = rb.header(reqwest::header::ACCEPT, a);
    }
    if host == "api.github.com" {
        rb = rb.header("X-GitHub-Api-Version", "2022-11-28");
    }
    if host == "api.stackexchange.com" {
        rb = rb.header(reqwest::header::ACCEPT_ENCODING, "gzip");
    }
    let resp = rb.send().await.map_err(net_err)?;
    let status = resp.status();
    if status.as_u16() == 429 || status.as_u16() == 403 {
        let h = resp.headers();
        let num = |k: &str| {
            h.get(k)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
        };
        let secs = num("retry-after")
            .or_else(|| num("x-ratelimit-reset").map(|t| t.saturating_sub(unix_now())))
            .unwrap_or(60);
        block_host(host, secs).await;
        return Err(ToolError::new(
            "rate_limited",
            format!(
                "{host} limits requests without an account; try again in about {} minute(s)",
                secs.clamp(30, 3600).div_ceil(60)
            ),
        ));
    }
    if status.as_u16() == 404 {
        return Err(ToolError::new("not_found", "the source has no such page"));
    }
    if !status.is_success() {
        return Err(ToolError::new(
            "web_error",
            format!("{host} answered {status}"),
        ));
    }
    let body = read_body(resp).await?;
    cache_put(data_dir, &key, &body);
    Ok(body)
}

// ---------- searching ----------

/// Sources to ask: the requested one (if on), or the auto route minus the
/// ones the user switched off.
pub fn pick_sources(source: &str, query: &str, off: &[String]) -> Vec<Source> {
    let on = |s: &Source| !off.iter().any(|o| o == s.name());
    match Source::by_name(source) {
        Some(s) => [s].into_iter().filter(on).collect(),
        None => {
            let mut v: Vec<Source> = sources::route(query).into_iter().filter(on).collect();
            if v.is_empty() {
                v = Source::ALL.into_iter().filter(on).take(1).collect();
            }
            v
        }
    }
}

/// Results of every request (in parallel), deduplicated by URL; errors are kept
/// only when nothing was found.
pub async fn search_all(data_dir: &Path, reqs: Vec<Req>) -> (Vec<Hit>, Vec<String>) {
    let futs = reqs.into_iter().map(|r| async move {
        let body = api_get(data_dir, &r.url, r.accept).await;
        (r, body)
    });
    let mut hits: Vec<Hit> = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for (r, body) in futures_util::future::join_all(futs).await {
        match body {
            Ok(b) => {
                for h in sources::parse(r.kind, r.source, &b) {
                    if seen.insert(link_key(&h.url).unwrap_or_else(|| h.url.clone())) {
                        hits.push(h);
                    }
                }
            }
            Err(e) => errors.push(format!("{}: {}", r.source.name(), e.message)),
        }
    }
    (hits, errors)
}

fn hits_text(hits: &[Hit]) -> String {
    hits.iter()
        .enumerate()
        .map(|(i, h)| {
            let meta = if h.meta.is_empty() {
                String::new()
            } else {
                format!(" ({})", h.meta)
            };
            format!(
                "{}. [{}] {}{meta}\n{}\n{}",
                i + 1,
                h.source,
                h.title,
                h.url,
                h.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn hits_ui(hits: &[Hit]) -> Value {
    Value::Array(
        hits.iter()
            .map(|h| json!({ "title": h.title, "url": h.url, "source": h.source }))
            .collect(),
    )
}

pub fn query_of(args: &Value, key: &str, key_en: &str) -> Query {
    let text = args
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let lang = args
        .get("lang")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| sources::lang_of(&text).to_string());
    Query {
        text_en: args
            .get(key_en)
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        lang,
        site: args.get("site").and_then(Value::as_str).map(str::to_string),
        text,
    }
}

// ---------- the tools ----------

/// The settings that matter to the web tools.
pub struct WebCfg {
    pub ext: Ext,
    pub sources_off: Vec<String>,
}

async fn cfg() -> Option<WebCfg> {
    let ext = memory::current().await?;
    let sources_off = memory::current_settings().await?.web_sources_off;
    Some(WebCfg { ext, sources_off })
}

pub async fn run(t: Tool, ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    match cfg().await {
        Some(c) if c.ext.web_on => run_with(t, ctx, &c, args).await,
        _ => Err(ToolError::new("unknown_tool", "internet search is off")),
    }
}

/// [`run`] with explicit settings (tests).
pub async fn run_with(t: Tool, ctx: &Ctx, c: &WebCfg, args: &Value) -> Result<Done, ToolError> {
    let card_needed = needs_card(is_tainted(ctx), c.ext.memory_visible());
    match t {
        Tool::WebSearch => {
            let q = query_of(args, "query", "query_en");
            let source = args.get("source").and_then(Value::as_str).unwrap_or("auto");
            let picked = pick_sources(source, &q.text, &c.sources_off);
            if picked.is_empty() {
                return Err(ToolError::new(
                    "source_off",
                    "the user switched this source off",
                ));
            }
            let reqs: Vec<Req> = picked
                .iter()
                .flat_map(|s| sources::requests(*s, &q))
                .collect();
            if card_needed {
                let card = outbound_card(t, &q.text, q.text_en.as_deref(), &picked, &reqs);
                ask_user(ctx, card, "the user did not allow sending this search").await?;
            }
            let (mut hits, errors) = search_all(&c.ext.data_dir, reqs).await;
            hits.truncate(MAX_RESULTS);
            if hits.is_empty() && !errors.is_empty() {
                return Err(ToolError::new("web_error", errors.join("; ")));
            }
            allow_links(&ctx.conversation_id, hits.iter().map(|h| h.url.as_str()));
            mark_tainted(ctx);
            let body = if hits.is_empty() {
                "No results.".to_string()
            } else {
                hits_text(&hits)
            };
            Ok(Done {
                content: format!(
                    "Cite the URL of each result you use.\n{}",
                    wrap_data("نتائج بحث من الإنترنت", "web search results", &body)
                ),
                ui: json!({
                    "query": q.text, "query_en": q.text_en,
                    "sources": picked.iter().map(|s| s.name()).collect::<Vec<_>>(),
                    "count": hits.len(), "results": hits_ui(&hits),
                }),
            })
        }
        Tool::FetchUrl => {
            let raw = args
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !link_allowed(&ctx.conversation_id, &raw) {
                return Err(ToolError::new(
                    "not_allowed",
                    "fetch_url opens only a link the user wrote in this message or one a search \
                     returned in this turn",
                ));
            }
            if card_needed {
                let card = json!({ "name": t.name(), "url": raw });
                ask_user(ctx, card, "the user did not allow opening this link").await?;
            }
            let page = fetch::read(&c.ext.data_dir, &raw).await?;
            mark_tainted(ctx);
            let (text, truncated) = cap_chars(&page.text, PAGE_CHARS);
            Ok(Done {
                content: format!(
                    "Cite {}.\n{}",
                    page.url,
                    wrap_data(
                        "نص صفحة من الإنترنت",
                        "web page text",
                        &format!("{}\n{}\n\n{}", page.title, page.url, text)
                    )
                ),
                ui: json!({ "url": page.url, "title": page.title, "truncated": truncated }),
            })
        }
        _ => research::run(ctx, c, args, card_needed).await,
    }
}

/// The card of an outbound search: the exact texts and every host.
pub fn outbound_card(
    t: Tool,
    query: &str,
    query_en: Option<&str>,
    picked: &[Source],
    reqs: &[Req],
) -> Value {
    let mut hosts: Vec<&str> = reqs.iter().filter_map(|r| r.url.host_str()).collect();
    hosts.dedup();
    json!({
        "name": t.name(),
        "query": query,
        "query_en": query_en,
        "sources": picked.iter().map(|s| s.name()).collect::<Vec<_>>(),
        "hosts": hosts,
    })
}

#[cfg(test)]
mod tests;
