//! The web sources: free, official, keyless public APIs only. Each one gives
//! request URLs ([`requests`]) and a parser of its JSON/XML ([`parse`]); the
//! parsers are pure and tested on saved responses (`fixtures/`).
//!
//! Terms checked for each (all allow free, keyless, low-volume use by an app that
//! names itself in the User-Agent and caches):
//! - Wikipedia / Wiktionary / Wikidata (MediaWiki Action API): Wikimedia's API
//!   etiquette asks for a descriptive User-Agent, serial requests and caching.
//! - GitHub REST API without a token: 10 search requests/min, 60 other/h per IP;
//!   no code search (it needs auth). README via `/repos/{o}/{r}/readme`, files
//!   via raw.githubusercontent.com.
//! - Stack Exchange API 2.3 without a key: 300 requests/day per IP, gzip bodies;
//!   content is CC BY-SA, so answers carry the author and the licence.
//! - OpenAlex (no key; shared free daily budget per IP) and arXiv (asks for at
//!   most one request every 3 s).
//!
//! Not allowed here, by design: scraping Google/Bing/DuckDuckGo (or any search
//! engine's result pages), paid APIs, and API keys of any kind.

use reqwest::Url;
use serde_json::Value;

use super::{cap_chars, html_to_text};

/// A web source the user can switch off (setting `web_sources_off`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Wikipedia,
    Wiktionary,
    Wikidata,
    Github,
    StackOverflow,
    Scholar,
}

impl Source {
    pub const ALL: [Source; 6] = [
        Source::Wikipedia,
        Source::Wiktionary,
        Source::Wikidata,
        Source::Github,
        Source::StackOverflow,
        Source::Scholar,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Source::Wikipedia => "wikipedia",
            Source::Wiktionary => "wiktionary",
            Source::Wikidata => "wikidata",
            Source::Github => "github",
            Source::StackOverflow => "stackoverflow",
            Source::Scholar => "scholar",
        }
    }

    pub fn by_name(name: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The settings group (UI checkboxes).
    pub fn group(self) -> &'static str {
        match self {
            Source::Wikipedia | Source::Wiktionary | Source::Wikidata => "knowledge",
            Source::Github | Source::StackOverflow => "code",
            Source::Scholar => "science",
        }
    }

    /// Mostly English content: searched with `query_en` when the model gave one.
    pub fn english_heavy(self) -> bool {
        matches!(self, Source::Github | Source::StackOverflow | Source::Scholar)
    }
}

/// Every host a source talks to (nothing else is contacted for searches).
pub const API_HOSTS: &[&str] = &[
    "ar.wikipedia.org",
    "en.wikipedia.org",
    "ar.wiktionary.org",
    "en.wiktionary.org",
    "www.wikidata.org",
    "api.github.com",
    "raw.githubusercontent.com",
    "api.stackexchange.com",
    "api.openalex.org",
    "export.arxiv.org",
];

/// Stack Exchange sites the model may pick (`site`).
pub const SE_SITES: &[&str] = &[
    "stackoverflow",
    "superuser",
    "serverfault",
    "askubuntu",
    "unix",
    "math",
    "softwareengineering",
    "arabic",
];

/// What one search asks.
#[derive(Clone, Debug, Default)]
pub struct Query {
    pub text: String,
    /// English wording for English-heavy sources (written by the model).
    pub text_en: Option<String>,
    /// "ar" or "en": which Wikipedia/Wiktionary.
    pub lang: String,
    /// Stack Exchange site (default stackoverflow).
    pub site: Option<String>,
}

impl Query {
    fn for_source(&self, s: Source) -> &str {
        match (&self.text_en, s.english_heavy()) {
            (Some(en), true) if !en.trim().is_empty() => en,
            _ => &self.text,
        }
    }
}

/// How to read a response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    MediaWikiSearch,
    MediaWikiPage,
    Wikidata,
    GithubRepos,
    GithubIssues,
    StackSearch,
    StackAnswers,
    OpenAlex,
    Arxiv,
    /// Plain text (README, raw file).
    Text,
}

/// One GET to make.
#[derive(Clone, Debug)]
pub struct Req {
    pub url: Url,
    pub accept: Option<&'static str>,
    pub kind: Kind,
    pub source: Source,
}

/// One result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub text: String,
    /// Short facts: stars, score, year, licence…
    pub meta: String,
    pub source: &'static str,
}

/// Characters of one result's text.
pub const HIT_CHARS: usize = 400;

fn url(base: &str, pairs: &[(&str, &str)]) -> Url {
    let mut u = Url::parse(base).expect("a fixed base URL");
    u.query_pairs_mut().extend_pairs(pairs);
    u
}

fn wiki_host(kind: &str, lang: &str) -> String {
    let lang = if lang == "ar" { "ar" } else { "en" };
    format!("https://{lang}.{kind}.org/w/api.php")
}

const GH_JSON: &str = "application/vnd.github+json";
pub const GH_RAW: &str = "application/vnd.github.raw+json";

/// The search requests of `s` for `q`.
pub fn requests(s: Source, q: &Query) -> Vec<Req> {
    let text = q.for_source(s);
    let req = |url, accept, kind| Req {
        url,
        accept,
        kind,
        source: s,
    };
    match s {
        Source::Wikipedia => vec![req(
            url(
                &wiki_host("wikipedia", &q.lang),
                &[
                    ("action", "query"),
                    ("generator", "search"),
                    ("gsrsearch", text),
                    ("gsrlimit", "5"),
                    ("prop", "extracts|info"),
                    ("exintro", "1"),
                    ("explaintext", "1"),
                    ("exsentences", "3"),
                    ("exlimit", "5"),
                    ("inprop", "url"),
                    ("redirects", "1"),
                    ("format", "json"),
                    ("formatversion", "2"),
                ],
            ),
            None,
            Kind::MediaWikiSearch,
        )],
        Source::Wiktionary => vec![req(page_url("wiktionary", &q.lang, &word_of(text)), None, Kind::MediaWikiPage)],
        Source::Wikidata => vec![req(
            url(
                "https://www.wikidata.org/w/api.php",
                &[
                    ("action", "wbsearchentities"),
                    ("search", text),
                    ("language", if q.lang == "ar" { "ar" } else { "en" }),
                    ("uselang", if q.lang == "ar" { "ar" } else { "en" }),
                    ("limit", "5"),
                    ("format", "json"),
                ],
            ),
            None,
            Kind::Wikidata,
        )],
        Source::Github => vec![
            req(
                url(
                    "https://api.github.com/search/repositories",
                    &[("q", text), ("per_page", "4")],
                ),
                Some(GH_JSON),
                Kind::GithubRepos,
            ),
            req(
                url(
                    "https://api.github.com/search/issues",
                    &[("q", text), ("per_page", "3")],
                ),
                Some(GH_JSON),
                Kind::GithubIssues,
            ),
        ],
        Source::StackOverflow => vec![req(
            url(
                "https://api.stackexchange.com/2.3/search/advanced",
                &[
                    ("order", "desc"),
                    ("sort", "relevance"),
                    ("q", text),
                    ("site", se_site(q.site.as_deref())),
                    ("pagesize", "5"),
                ],
            ),
            None,
            Kind::StackSearch,
        )],
        Source::Scholar => {
            let words: Vec<String> = text
                .split_whitespace()
                .take(8)
                .map(|w| format!("all:{}", w.replace([':', '"', '(', ')'], "")))
                .collect();
            vec![
                req(
                    url(
                        "https://api.openalex.org/works",
                        &[
                            ("search", text),
                            ("per_page", "4"),
                            (
                                "select",
                                "id,display_name,publication_year,doi,cited_by_count",
                            ),
                        ],
                    ),
                    None,
                    Kind::OpenAlex,
                ),
                req(
                    url(
                        "https://export.arxiv.org/api/query",
                        &[
                            ("search_query", &words.join(" AND ")),
                            ("max_results", "3"),
                        ],
                    ),
                    None,
                    Kind::Arxiv,
                ),
            ]
        }
    }
}

pub fn se_site(site: Option<&str>) -> &'static str {
    site.and_then(|s| SE_SITES.iter().find(|x| **x == s).copied())
        .unwrap_or("stackoverflow")
}

/// A MediaWiki page's plain text (`kind` = wikipedia or wiktionary).
pub fn page_url(kind: &str, lang: &str, title: &str) -> Url {
    url(
        &wiki_host(kind, lang),
        &[
            ("action", "query"),
            ("prop", "extracts|info"),
            ("explaintext", "1"),
            ("inprop", "url"),
            ("redirects", "1"),
            ("titles", title),
            ("format", "json"),
            ("formatversion", "2"),
        ],
    )
}

/// The top answers of Stack Exchange question `id` (with their bodies).
pub fn answers_url(id: &str, site: &str) -> Url {
    url(
        &format!("https://api.stackexchange.com/2.3/questions/{id}/answers"),
        &[
            ("order", "desc"),
            ("sort", "votes"),
            ("site", se_site(Some(site))),
            ("filter", "withbody"),
            ("pagesize", "3"),
        ],
    )
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn https_url(u: &str) -> Option<String> {
    let u = if let Some(rest) = u.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        u.replacen("http://", "https://", 1)
    };
    u.starts_with("https://").then_some(u)
}

/// Parses a response of `kind` from `source`; a body that does not fit gives no hits.
pub fn parse(kind: Kind, source: Source, body: &str) -> Vec<Hit> {
    let v: Value = if kind == Kind::Arxiv || kind == Kind::Text {
        Value::Null
    } else {
        match serde_json::from_str(body) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        }
    };
    let src = source.name();
    let hit = |title: String, url: Option<String>, text: String, meta: String| -> Option<Hit> {
        Some(Hit {
            title: cap_chars(title.trim(), 200).0,
            url: url?,
            text: cap_chars(text.trim(), HIT_CHARS).0,
            meta,
            source: src,
        })
    };
    let arr = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    match kind {
        Kind::MediaWikiSearch => {
            let mut pages = arr(&v["query"], "pages");
            pages.sort_by_key(|p| p.get("index").and_then(Value::as_i64).unwrap_or(i64::MAX));
            pages
                .iter()
                .filter(|p| p.get("missing").is_none())
                .filter_map(|p| hit(s(p, "title"), https_url(&s(p, "fullurl")), s(p, "extract"), String::new()))
                .collect()
        }
        Kind::MediaWikiPage => arr(&v["query"], "pages")
            .iter()
            .filter(|p| p.get("missing").is_none() && !s(p, "extract").trim().is_empty())
            .filter_map(|p| {
                let (text, _) = cap_chars(s(p, "extract").trim(), super::PAGE_CHARS);
                Some(Hit {
                    title: s(p, "title"),
                    url: https_url(&s(p, "fullurl"))?,
                    text,
                    meta: String::new(),
                    source: src,
                })
            })
            .collect(),
        Kind::Wikidata => arr(&v, "search")
            .iter()
            .filter_map(|e| {
                let label = s(e, "label");
                hit(
                    if label.is_empty() { s(e, "id") } else { label },
                    https_url(&s(e, "url")),
                    s(e, "description"),
                    s(e, "id"),
                )
            })
            .collect(),
        Kind::GithubRepos => arr(&v, "items")
            .iter()
            .filter_map(|r| {
                let stars = r.get("stargazers_count").and_then(Value::as_u64).unwrap_or(0);
                let lang = s(r, "language");
                let meta = if lang.is_empty() {
                    format!("★{stars}")
                } else {
                    format!("★{stars} · {lang}")
                };
                hit(s(r, "full_name"), gh_url(&s(r, "html_url")), s(r, "description"), meta)
            })
            .collect(),
        Kind::GithubIssues => arr(&v, "items")
            .iter()
            .filter_map(|i| {
                let state = s(i, "state");
                hit(s(i, "title"), gh_url(&s(i, "html_url")), s(i, "body"), state)
            })
            .collect(),
        Kind::StackSearch => arr(&v, "items")
            .iter()
            .filter_map(|q| {
                let score = q.get("score").and_then(Value::as_i64).unwrap_or(0);
                let answered = q.get("is_answered").and_then(Value::as_bool).unwrap_or(false);
                let tags: Vec<&str> = q
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|t| t.iter().filter_map(Value::as_str).take(4).collect())
                    .unwrap_or_default();
                let meta = format!(
                    "score {score}{} · {}",
                    if answered { " · answered" } else { "" },
                    s(q, "content_license")
                );
                hit(
                    super::decode_entities(&s(q, "title")),
                    se_url(&s(q, "link")),
                    tags.join(", "),
                    meta,
                )
            })
            .collect(),
        Kind::StackAnswers => arr(&v, "items")
            .iter()
            .filter_map(|a| {
                let score = a.get("score").and_then(Value::as_i64).unwrap_or(0);
                let accepted = a.get("is_accepted").and_then(Value::as_bool).unwrap_or(false);
                let author = s(&a["owner"], "display_name");
                let id = a.get("answer_id").and_then(Value::as_u64)?;
                let qid = a.get("question_id").and_then(Value::as_u64)?;
                let (text, _) = cap_chars(&html_to_text(&s(a, "body")).1, super::PAGE_CHARS / 2);
                Some(Hit {
                    title: format!(
                        "{} {}",
                        if accepted { "✔ answer" } else { "answer" },
                        super::decode_entities(&author)
                    ),
                    url: format!("https://stackoverflow.com/a/{id}"),
                    text,
                    meta: format!(
                        "score {score} · {} · question {qid}",
                        s(a, "content_license")
                    ),
                    source: src,
                })
            })
            .collect(),
        Kind::OpenAlex => arr(&v, "results")
            .iter()
            .filter_map(|w| {
                let year = w.get("publication_year").and_then(Value::as_i64).unwrap_or(0);
                let cited = w.get("cited_by_count").and_then(Value::as_i64).unwrap_or(0);
                let doi = s(w, "doi");
                let link = if doi.starts_with("https://doi.org/") { doi } else { s(w, "id") };
                hit(
                    s(w, "display_name"),
                    https_url(&link),
                    String::new(),
                    format!("{year} · cited {cited} · OpenAlex"),
                )
            })
            .collect(),
        Kind::Arxiv => parse_arxiv(body, src),
        Kind::Text => Vec::new(),
    }
}

fn gh_url(u: &str) -> Option<String> {
    u.starts_with("https://github.com/").then(|| u.to_string())
}

fn se_url(u: &str) -> Option<String> {
    let host = Url::parse(u).ok()?.host_str()?.to_string();
    (host.ends_with("stackoverflow.com")
        || host.ends_with("stackexchange.com")
        || ["superuser.com", "serverfault.com", "askubuntu.com"].contains(&host.as_str()))
    .then(|| u.to_string())
}

/// The `<entry>` items of an arXiv Atom feed (title, abs link, summary, year).
fn parse_arxiv(xml: &str, src: &'static str) -> Vec<Hit> {
    let tag = |s: &str, name: &str| -> String {
        let open = format!("<{name}");
        let Some(i) = s.find(&open) else {
            return String::new();
        };
        let Some(gt) = s[i..].find('>') else {
            return String::new();
        };
        let start = i + gt + 1;
        let close = format!("</{name}>");
        s[start..]
            .find(&close)
            .map(|e| super::decode_entities(&s[start..start + e]))
            .unwrap_or_default()
    };
    xml.split("<entry>")
        .skip(1)
        .filter_map(|e| {
            let e = e.split("</entry>").next().unwrap_or("");
            let id = tag(e, "id");
            let url = id.trim().replacen("http://", "https://", 1);
            if !url.starts_with("https://arxiv.org/abs/") {
                return None;
            }
            let title: String = tag(e, "title").split_whitespace().collect::<Vec<_>>().join(" ");
            let summary: String = tag(e, "summary").split_whitespace().collect::<Vec<_>>().join(" ");
            let year: String = tag(e, "published").chars().take(4).collect();
            Some(Hit {
                title: cap_chars(&title, 200).0,
                url,
                text: cap_chars(&summary, HIT_CHARS).0,
                meta: format!("{year} · arXiv"),
                source: src,
            })
        })
        .collect()
}

// ---------- choosing sources ----------

/// Words that mark a kind of question (lowercase, Arabic without diacritics).
const CODE_WORDS: &[&str] = &[
    "error", "exception", "traceback", "stack trace", "compile", "undefined", "null pointer",
    "segfault", "npm", "pip", "cargo", "python", "javascript", "typescript", "rust", "java",
    "c++", "c#", "golang", "sql", "regex", "api", "library", "github", "git", "docker",
    "function", "bug", "خطأ برمجي", "برمجة", "كود", "مكتبة", "دالة",
];
const WORD_WORDS: &[&str] = &[
    "meaning of", "define", "definition", "synonym", "etymology", "معنى", "مرادف", "جمع كلمة",
    "مفرد", "اشتقاق", "ما معنى",
];
const SCIENCE_WORDS: &[&str] = &[
    "paper", "study", "studies", "research", "journal", "doi", "arxiv", "peer-reviewed",
    "دراسة", "ورقة علمية", "بحث علمي", "أبحاث", "ابحاث", "مجلة علمية",
];

/// `q` lowercased with every character that is not a letter, digit, `+` or `#`
/// turned into a space and padded, so [`has_any`] matches whole words only.
fn words_of(q: &str) -> String {
    let w: String = q
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '+' || c == '#' { c } else { ' ' })
        .collect();
    format!(" {} ", w.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn has_any(q: &str, words: &[&str]) -> bool {
    words.iter().any(|w| q.contains(&format!(" {w} ")))
}

/// `source: auto`: 1–3 sources for the kind of question.
pub fn route(query: &str) -> Vec<Source> {
    let q = words_of(query);
    let code_like = has_any(&q, CODE_WORDS)
        || query.contains("::")
        || query.contains("()")
        || query.contains("=>")
        || query.contains('`');
    if code_like {
        vec![Source::StackOverflow, Source::Github]
    } else if has_any(&q, WORD_WORDS) {
        vec![Source::Wiktionary, Source::Wikipedia]
    } else if has_any(&q, SCIENCE_WORDS) {
        vec![Source::Scholar, Source::Wikipedia]
    } else {
        vec![Source::Wikipedia, Source::Wikidata]
    }
}

/// "ar" when the text has Arabic letters, else "en".
pub fn lang_of(text: &str) -> &'static str {
    if text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)) {
        "ar"
    } else {
        "en"
    }
}

/// The word to look up for a Wiktionary query («ما معنى كلمة X» → X).
pub fn word_of(query: &str) -> String {
    let mut q = query.trim().trim_end_matches(['?', '؟', '.', '!']).to_string();
    for p in [
        "ما معنى كلمة", "ما معنى", "معنى كلمة", "معنى", "meaning of the word", "meaning of",
        "define", "definition of", "what does",
    ] {
        let lower = q.to_lowercase();
        if let Some(i) = lower.find(p) {
            q = lower[i + p.len()..].to_string();
            break;
        }
    }
    let q = q.trim().trim_end_matches(" mean").trim().trim_matches(['«', '»', '"', '\'']);
    q.split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}
