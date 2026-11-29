//! `research(question, question_en?, depth?)`: deep research in rounds.
//!
//! One round: ask the routed sources (then the unused ones), read the best
//! unread results (API for known sites, else `fetch_url`'s checked fetch),
//! split them into passages, rank them with BM25 (`assistants::bm25`) and
//! mark the passages that another source agrees with. A round has a cap of
//! [`MAX_REQUESTS`] requests and [`MAX_SECS`] seconds.
//!
//! Rounds are steps, not a wall: every round returns an evidence pack and keeps
//! its state (queries done, links read, unread results, unused sources, and the
//! sources that are cooling down after a rate limit, with their pending queries
//! and the time they are free again). Only the user's «🔎 أكمل البحث» or
//! «🔁 ارجع إلى …» button ([`approve`], `POST /api/app/web/research/continue`)
//! allows the next round; the model alone cannot start one. The state is kept
//! in memory until Lemon closes.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::sources::{self, Hit, Query, Source};
use super::{WebCfg, allow_links, api_get, cap_chars, fetch, link_key, mark_tainted, query_of};
use crate::assistants::bm25;
use crate::tools::{Ctx, Done, Tool, ToolError, ask_user, wrap_data};

/// Sources later rounds add to the routed ones.
const RESEARCH_MORE: [Source; 7] = [
    Source::Wikipedia,
    Source::Scholar,
    Source::OpenAccess,
    Source::StackOverflow,
    Source::Github,
    Source::Wikidata,
    Source::Books,
];

pub const MAX_REQUESTS: usize = 25;
pub const MAX_SECS: u64 = 90;
/// Passages in one evidence pack.
const PACK_PASSAGES: usize = 8;
/// Passages kept across rounds.
const KEEP_PASSAGES: usize = 120;
const PASSAGE_CHARS: usize = 600;

#[derive(Clone, Debug)]
pub struct Passage {
    pub url: String,
    pub title: String,
    pub source: &'static str,
    pub text: String,
}

/// A source that hit its rate limit: free again at `until` (unix seconds).
#[derive(Clone, Debug)]
pub struct Cooled {
    pub source: Source,
    pub until: u64,
    pub pending: Vec<String>,
}

/// What the next round may do (set by the user's button).
#[derive(Clone, Debug, PartialEq)]
pub enum Approval {
    Continue,
    Retry(Source),
}

#[derive(Clone, Debug)]
pub struct State {
    pub id: String,
    pub conversation: String,
    pub query: Query,
    pub depth: usize,
    pub round: u32,
    pub queries_done: Vec<(Source, String)>,
    pub read: HashSet<String>,
    pub unread: Vec<Hit>,
    pub unused: Vec<Source>,
    pub cooled: Vec<Cooled>,
    pub passages: Vec<Passage>,
    pub approved: Option<Approval>,
}

/// Conversations that already ran a research round in the current turn.
static RAN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// A new turn may run one research round again (called by `web::note_turn`).
pub fn new_turn(conversation: &str) {
    RAN.lock().unwrap().remove(conversation);
}

static STATES: LazyLock<Mutex<HashMap<String, State>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_STATES: usize = 50;

/// The user's button: allow one more round of research `id` (all sources, or
/// only `retry`'s pending queries). Returns when `retry` is free again (unix s).
pub fn approve(id: &str, retry: Option<&str>) -> Result<Option<u64>, ToolError> {
    let mut all = STATES.lock().unwrap();
    let st = all
        .get_mut(id)
        .ok_or_else(|| ToolError::new("not_found", "this research is no longer open"))?;
    match retry
        .map(|r| Source::by_name(r).ok_or_else(|| ToolError::new("bad_source", "unknown source")))
    {
        Some(src) => {
            let src = src?;
            let c =
                st.cooled.iter().find(|c| c.source == src).ok_or_else(|| {
                    ToolError::new("not_found", "nothing is waiting for this source")
                })?;
            let until = c.until;
            st.approved = Some(Approval::Retry(src));
            Ok(Some(until))
        }
        None => {
            st.approved = Some(Approval::Continue);
            Ok(None)
        }
    }
}

/// Takes the approved state of `conversation` (by `id`, or the only approved one).
fn take_approved(conversation: &str, id: Option<&str>) -> Result<(State, Approval), ToolError> {
    let mut all = STATES.lock().unwrap();
    let st = all
        .values_mut()
        .find(|s| s.conversation == conversation && id.is_none_or(|i| i == s.id) && s.approved.is_some())
        .ok_or_else(|| {
            ToolError::new(
                "needs_user",
                "only the user's «أكمل البحث» button continues a research; tell the user they can press it",
            )
        })?;
    let a = st.approved.take().expect("checked");
    Ok((st.clone(), a))
}

fn store(st: State) {
    let mut all = STATES.lock().unwrap();
    if all.len() >= MAX_STATES && !all.contains_key(&st.id) {
        all.clear();
    }
    all.insert(st.id.clone(), st);
}

fn host_of(s: Source) -> &'static str {
    s.main_host()
}

fn unix_now() -> u64 {
    super::unix_now()
}

/// Splits `text` into passages of about [`PASSAGE_CHARS`].
fn split(text: &str) -> Vec<String> {
    crate::assistants::chunk::chunk_with(text, PASSAGE_CHARS, 80)
}

/// The significant words of a text (for agreement between sources).
fn keywords(text: &str) -> HashSet<String> {
    bm25::tokens(text)
        .into_iter()
        .filter(|w| w.chars().count() >= 4 || w.chars().any(|c| c.is_ascii_digit()))
        .collect()
}

/// The best passages for `query` (BM25 over question and question_en), each
/// with the other sources' URLs that share at least 35% of its keywords.
pub fn rank(passages: &[Passage], query: &Query, n: usize) -> Vec<(usize, Vec<String>)> {
    if passages.is_empty() {
        return Vec::new();
    }
    let index = bm25::Bm25::new(passages.iter().map(|p| p.text.as_str()));
    let q = format!(
        "{} {}",
        query.text,
        query.text_en.clone().unwrap_or_default()
    );
    let scores = index.score(&bm25::query_terms(&q)).bm25;
    let mut order: Vec<usize> = (0..passages.len()).filter(|&i| scores[i] > 0.0).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let host = |u: &str| {
        reqwest::Url::parse(u)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default()
    };
    let kw: Vec<HashSet<String>> = passages.iter().map(|p| keywords(&p.text)).collect();
    let mut out = Vec::new();
    let mut seen_urls = HashSet::new();
    for i in order {
        if out.len() >= n {
            break;
        }
        // At most two passages per page, so one page does not fill the pack.
        if seen_urls
            .iter()
            .filter(|u: &&String| **u == passages[i].url)
            .count()
            >= 2
        {
            continue;
        }
        let mut agree: Vec<String> = Vec::new();
        for (j, p) in passages.iter().enumerate() {
            if host(&p.url) == host(&passages[i].url) || kw[i].is_empty() {
                continue;
            }
            let shared = kw[i].intersection(&kw[j]).count() as f32;
            if shared / (kw[i].len().min(kw[j].len().max(1)) as f32) >= 0.35
                && !agree.contains(&p.url)
            {
                agree.push(p.url.clone());
            }
        }
        agree.truncate(3);
        seen_urls.insert(passages[i].url.clone());
        out.push((i, agree));
    }
    out
}

pub async fn run(
    ctx: &Ctx,
    c: &WebCfg,
    args: &Value,
    card_needed: bool,
) -> Result<Done, ToolError> {
    {
        let mut ran = RAN.lock().unwrap();
        if ran.len() > 500 {
            ran.clear();
        }
        if !ran.insert(ctx.conversation_id.clone()) {
            return Err(ToolError::new(
                "needs_user",
                "one research round per message; the user can press «أكمل البحث» for another",
            ));
        }
    }
    let id_arg = args.get("research_id").and_then(Value::as_str);
    let resumed = if id_arg.is_some()
        || STATES
            .lock()
            .unwrap()
            .values()
            .any(|s| s.conversation == ctx.conversation_id && s.approved.is_some())
    {
        Some(take_approved(&ctx.conversation_id, id_arg)?)
    } else {
        None
    };
    let (mut st, approval) = match resumed {
        Some((st, a)) => (st, a),
        None => {
            let query = query_of(args, "question", "question_en");
            let on = |s: &Source| !c.sources_off.iter().any(|o| o == s.name());
            let routed = sources::route(&query.text);
            let mut unused: Vec<Source> = routed.iter().copied().filter(on).collect();
            // Later rounds widen to the general sources (not Quran, rates or packages).
            unused.extend(
                RESEARCH_MORE
                    .into_iter()
                    .filter(|s| on(s) && !routed.contains(s)),
            );
            let depth = args
                .get("depth")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 3) as usize;
            (
                State {
                    id: uuid::Uuid::new_v4().simple().to_string()[..10].to_string(),
                    conversation: ctx.conversation_id.clone(),
                    query,
                    depth,
                    round: 0,
                    queries_done: Vec::new(),
                    read: HashSet::new(),
                    unread: Vec::new(),
                    unused,
                    cooled: Vec::new(),
                    passages: Vec::new(),
                    approved: None,
                },
                Approval::Continue,
            )
        }
    };
    if card_needed {
        let card = json!({
            "name": Tool::Research.name(),
            "query": st.query.text,
            "query_en": st.query.text_en,
            "sources": st.unused.iter().map(|s| s.name()).collect::<Vec<_>>(),
            "max_requests": MAX_REQUESTS,
        });
        ask_user(ctx, card, "the user did not allow this research").await?;
    }
    st.round += 1;
    let started = Instant::now();
    let deadline = Duration::from_secs(MAX_SECS);
    let mut requests = 0usize;
    let mut read_now: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // 1. Searches: the retried source's pending queries, or the next sources.
    let mut todo: Vec<(Source, String)> = Vec::new();
    match &approval {
        Approval::Retry(src) => {
            if let Some(i) = st.cooled.iter().position(|c| c.source == *src) {
                let cool = st.cooled.remove(i);
                todo.extend(cool.pending.into_iter().map(|q| (cool.source, q)));
            }
        }
        Approval::Continue => {
            let n = if st.round == 1 {
                2
            } else {
                1 + st.depth.min(2)
            };
            let cooled: HashSet<Source> = st.cooled.iter().map(|c| c.source).collect();
            let next: Vec<Source> = st
                .unused
                .iter()
                .copied()
                .filter(|s| !cooled.contains(s))
                .take(n)
                .collect();
            st.unused.retain(|s| !next.contains(s));
            let text = st.query.text.clone();
            todo.extend(next.into_iter().map(|s| (s, text.clone())));
        }
    }
    let mut new_hits: Vec<Hit> = Vec::new();
    for (src, q) in todo {
        let mut query = st.query.clone();
        query.text = q.clone();
        let reqs = sources::requests(src, &query);
        if requests + reqs.len() > MAX_REQUESTS || started.elapsed() > deadline {
            st.unused.insert(0, src);
            break;
        }
        requests += reqs.len();
        let mut limited = false;
        for r in reqs {
            match api_get(&c.ext.data_dir, &r.url, r.accept).await {
                Ok(body) => new_hits.extend(sources::parse(r.kind, r.source, &body)),
                Err(e) if e.code == "rate_limited" => limited = true,
                Err(e) => notes.push(format!("{}: {}", src.name(), e.message)),
            }
        }
        if limited {
            let until = super::cooling_until(host_of(src))
                .await
                .unwrap_or(unix_now() + 60);
            match st.cooled.iter_mut().find(|c| c.source == src) {
                Some(c) => {
                    c.until = until;
                    if !c.pending.contains(&q) {
                        c.pending.push(q.clone());
                    }
                }
                None => st.cooled.push(Cooled {
                    source: src,
                    until,
                    pending: vec![q.clone()],
                }),
            }
        } else {
            st.queries_done.push((src, q));
        }
    }
    let known: HashSet<String> = st
        .unread
        .iter()
        .map(|h| h.url.clone())
        .chain(st.read.iter().cloned())
        .collect();
    for h in new_hits {
        if !known.contains(&h.url) && !st.unread.iter().any(|u| u.url == h.url) {
            st.passages.push(Passage {
                url: h.url.clone(),
                title: h.title.clone(),
                source: h.source,
                text: format!("{} — {}", h.title, h.text),
            });
            st.unread.push(h);
        }
    }
    allow_links(&st.conversation, st.unread.iter().map(|h| h.url.as_str()));

    // 2. Read the best unread results.
    let reads = [3, 5, 8][st.depth - 1];
    let picked: Vec<Hit> = {
        let tmp: Vec<Passage> = st
            .unread
            .iter()
            .map(|h| Passage {
                url: h.url.clone(),
                title: h.title.clone(),
                source: h.source,
                text: format!("{} {}", h.title, h.text),
            })
            .collect();
        let mut order: Vec<usize> = rank(&tmp, &st.query, reads)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        for i in 0..st.unread.len() {
            if order.len() >= reads {
                break;
            }
            if !order.contains(&i) {
                order.push(i);
            }
        }
        order.into_iter().map(|i| st.unread[i].clone()).collect()
    };
    for h in picked {
        if requests >= MAX_REQUESTS || started.elapsed() > deadline {
            notes.push("round limit reached".into());
            break;
        }
        requests += 1;
        st.unread.retain(|u| u.url != h.url);
        st.read
            .insert(link_key(&h.url).unwrap_or_else(|| h.url.clone()));
        match fetch::read(&c.ext.data_dir, &h.url).await {
            Ok(page) => {
                read_now.push(h.url.clone());
                let (text, _) = cap_chars(&page.text, 20_000);
                for p in split(&text) {
                    st.passages.push(Passage {
                        url: h.url.clone(),
                        title: h.title.clone(),
                        source: h.source,
                        text: p,
                    });
                }
            }
            Err(e) => notes.push(format!("{}: {}", h.url, e.message)),
        }
    }
    if st.passages.len() > KEEP_PASSAGES {
        let drop = st.passages.len() - KEEP_PASSAGES;
        st.passages.drain(..drop);
    }
    mark_tainted(ctx);

    // 3. The evidence pack.
    let top = rank(&st.passages, &st.query, PACK_PASSAGES);
    let pack = top
        .iter()
        .enumerate()
        .map(|(n, (i, agree))| {
            let p = &st.passages[*i];
            let agree = if agree.is_empty() {
                "one source only".to_string()
            } else {
                format!("agrees: {}", agree.join(", "))
            };
            format!(
                "[{}] {} — {} ({}; {agree})\n{}",
                n + 1,
                p.title,
                p.url,
                p.source,
                cap_chars(&p.text, PASSAGE_CHARS).0
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let cooled_ui: Vec<Value> = st
        .cooled
        .iter()
        .map(|c| json!({ "source": c.source.name(), "until": c.until, "pending": c.pending.len() }))
        .collect();
    let can_continue = !st.unread.is_empty() || !st.unused.is_empty();
    let sources_read: Vec<&str> = {
        let mut v: Vec<&str> = st.queries_done.iter().map(|(s, _)| s.name()).collect();
        v.dedup();
        v
    };
    let cooling_note = if st.cooled.is_empty() {
        String::new()
    } else {
        format!(
            " Cooling down (rate limit): {}.",
            st.cooled
                .iter()
                .map(|c| c.source.name())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let content = format!(
        "Research round {} ({} requests, {} pages read). Cite the URLs; say which points only one \
         source supports and where sources disagree. The user can press «أكمل البحث» for another \
         round; never call research again on your own.{cooling_note}\n{}",
        st.round,
        requests,
        read_now.len(),
        wrap_data(
            "أدلة من الإنترنت",
            "web evidence",
            if pack.is_empty() {
                "No evidence found."
            } else {
                &pack
            }
        )
    );
    let ui = json!({
        "research_id": st.id,
        "query": st.query.text,
        "round": st.round,
        "requests": requests,
        "read": read_now,
        "sources_read": sources_read,
        "cooled": cooled_ui,
        "can_continue": can_continue,
        "results": top.iter().map(|(i, agree)| { let p = &st.passages[*i]; json!({ "title": p.title, "url": p.url, "source": p.source, "agree": agree.len() }) }).collect::<Vec<_>>(),
        "notes": notes.iter().take(5).collect::<Vec<_>>(),
    });
    store(st);
    Ok(Done { content, ui })
}
