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
//! - Papers: Crossref REST (metadata only: title, year, journal, DOI; abstracts
//!   are not passed on) and arXiv (asks for at most one request every 3 s);
//!   DOAJ for open-access articles (2 requests/s).
//! - GitLab.com (anonymous project search, 429 + Retry-After honoured), Hugging
//!   Face Hub (models, datasets; licences stay on the model card), npm registry
//!   search and PyPI's JSON API (one package by exact name).
//! - Open Library (books; cache, no bulk), AlQuran Cloud (Quran text is shown
//!   exactly; translations are credited by name), Frankfurter (ECB rates; no
//!   key, no quotas; IQD is not among the ECB currencies).
//!
//! Checked and left out: Microsoft Learn's search endpoint (not a documented
//! public API; its terms forbid redistributing content), Semantic Scholar (no
//! repackaging; CC BY-NC data), Nager.Date (non-profit use only), OpenStreetMap
//! Nominatim (needs a switchable provider and a cap over all users), Codeberg
//! search (throttled for programs), Gutendex (asks heavy users to self-host; was
//! down), and crates.io, NuGet, Hacker News (Algolia), Internet Archive, PubMed
//! E-utilities, Dorar and the World Bank API, whose terms could not be read.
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
    Gitlab,
    HuggingFace,
    Packages,
    Books,
    OpenAccess,
    Quran,
    Currency,
}

impl Source {
    pub const ALL: [Source; 13] = [
        Source::Wikipedia,
        Source::Wiktionary,
        Source::Wikidata,
        Source::Books,
        Source::Github,
        Source::StackOverflow,
        Source::Gitlab,
        Source::HuggingFace,
        Source::Packages,
        Source::Scholar,
        Source::OpenAccess,
        Source::Quran,
        Source::Currency,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Source::Wikipedia => "wikipedia",
            Source::Wiktionary => "wiktionary",
            Source::Wikidata => "wikidata",
            Source::Github => "github",
            Source::StackOverflow => "stackoverflow",
            Source::Scholar => "scholar",
            Source::Gitlab => "gitlab",
            Source::HuggingFace => "huggingface",
            Source::Packages => "packages",
            Source::Books => "books",
            Source::OpenAccess => "openaccess",
            Source::Quran => "quran",
            Source::Currency => "currency",
        }
    }

    pub fn by_name(name: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The settings group (UI checkboxes).
    pub fn group(self) -> &'static str {
        match self {
            Source::Wikipedia | Source::Wiktionary | Source::Wikidata | Source::Books => {
                "knowledge"
            }
            Source::Github
            | Source::StackOverflow
            | Source::Gitlab
            | Source::HuggingFace
            | Source::Packages => "code",
            Source::Scholar | Source::OpenAccess => "science",
            Source::Quran => "arabic",
            Source::Currency => "data",
        }
    }

    /// Mostly English content: searched with `query_en` when the model gave one.
    pub fn english_heavy(self) -> bool {
        !matches!(
            self,
            Source::Wikipedia | Source::Wiktionary | Source::Wikidata | Source::Quran
        )
    }

    /// The host whose rate limit decides when this source is free again.
    pub fn main_host(self) -> &'static str {
        match self {
            Source::Wikipedia => "en.wikipedia.org",
            Source::Wiktionary => "en.wiktionary.org",
            Source::Wikidata => "www.wikidata.org",
            Source::Github => "api.github.com",
            Source::StackOverflow => "api.stackexchange.com",
            Source::Scholar => "api.crossref.org",
            Source::Gitlab => "gitlab.com",
            Source::HuggingFace => "huggingface.co",
            Source::Packages => "registry.npmjs.org",
            Source::Books => "openlibrary.org",
            Source::OpenAccess => "doaj.org",
            Source::Quran => "api.alquran.cloud",
            Source::Currency => "api.frankfurter.dev",
        }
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
    "api.crossref.org",
    "export.arxiv.org",
    "gitlab.com",
    "huggingface.co",
    "registry.npmjs.org",
    "pypi.org",
    "openlibrary.org",
    "doaj.org",
    "api.alquran.cloud",
    "api.frankfurter.dev",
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
    Crossref,
    Arxiv,
    GitlabProjects,
    HfModels,
    HfDatasets,
    Npm,
    Pypi,
    OpenLibrary,
    Doaj,
    QuranSearch,
    QuranAyah,
    Rates,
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
        Source::Wiktionary => vec![req(
            page_url("wiktionary", &q.lang, &word_of(text)),
            None,
            Kind::MediaWikiPage,
        )],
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
                        "https://api.crossref.org/works",
                        &[
                            ("query", text),
                            ("rows", "4"),
                            (
                                "select",
                                "DOI,title,issued,container-title,is-referenced-by-count",
                            ),
                        ],
                    ),
                    None,
                    Kind::Crossref,
                ),
                req(
                    url(
                        "https://export.arxiv.org/api/query",
                        &[("search_query", &words.join(" AND ")), ("max_results", "3")],
                    ),
                    None,
                    Kind::Arxiv,
                ),
            ]
        }
        Source::Gitlab => vec![req(
            url(
                "https://gitlab.com/api/v4/projects",
                &[
                    ("search", text),
                    ("per_page", "4"),
                    ("order_by", "star_count"),
                    ("sort", "desc"),
                ],
            ),
            None,
            Kind::GitlabProjects,
        )],
        Source::HuggingFace => vec![
            req(
                url(
                    "https://huggingface.co/api/models",
                    &[
                        ("search", text),
                        ("limit", "4"),
                        ("sort", "downloads"),
                        ("direction", "-1"),
                    ],
                ),
                None,
                Kind::HfModels,
            ),
            req(
                url(
                    "https://huggingface.co/api/datasets",
                    &[
                        ("search", text),
                        ("limit", "3"),
                        ("sort", "downloads"),
                        ("direction", "-1"),
                    ],
                ),
                None,
                Kind::HfDatasets,
            ),
        ],
        Source::Packages => {
            let mut v = vec![req(
                url(
                    "https://registry.npmjs.org/-/v1/search",
                    &[("text", text), ("size", "4")],
                ),
                None,
                Kind::Npm,
            )];
            if let Some(name) = package_name(text) {
                let mut u = Url::parse("https://pypi.org/pypi/").expect("fixed");
                u.path_segments_mut()
                    .expect("base")
                    .pop_if_empty()
                    .push(&name)
                    .push("json");
                v.push(req(u, None, Kind::Pypi));
            }
            v
        }
        Source::Books => vec![req(
            url(
                "https://openlibrary.org/search.json",
                &[
                    ("q", text),
                    ("limit", "4"),
                    ("fields", "key,title,author_name,first_publish_year"),
                ],
            ),
            None,
            Kind::OpenLibrary,
        )],
        Source::OpenAccess => {
            let clean: String = text
                .chars()
                .map(|c| {
                    if "\\/:\"()[]{}^~*?!&|+-".contains(c) {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            let mut u = Url::parse("https://doaj.org/api/search/articles/").expect("fixed");
            u.path_segments_mut()
                .expect("base")
                .pop_if_empty()
                .push(clean.trim());
            u.query_pairs_mut().append_pair("pageSize", "3");
            vec![req(u, None, Kind::Doaj)]
        }
        Source::Quran => {
            let mut u = Url::parse("https://api.alquran.cloud/v1/").expect("fixed");
            let kind = match verse_ref(text) {
                Some(r) => {
                    u.path_segments_mut()
                        .expect("base")
                        .pop_if_empty()
                        .push("ayah")
                        .push(&r)
                        .push("editions")
                        .push("quran-simple,en.sahih");
                    Kind::QuranAyah
                }
                None => {
                    u.path_segments_mut()
                        .expect("base")
                        .pop_if_empty()
                        .push("search")
                        .push(&quran_keyword(text))
                        .push("all")
                        .push("quran-simple");
                    Kind::QuranSearch
                }
            };
            vec![req(u, None, kind)]
        }
        Source::Currency => {
            let codes = currency_codes(text);
            let base = codes.first().copied().unwrap_or("USD");
            let mut pairs = vec![("base", base.to_string())];
            if codes.len() > 1 {
                pairs.push(("symbols", codes[1..].join(",")));
            }
            let mut u = Url::parse("https://api.frankfurter.dev/v1/latest").expect("fixed");
            u.query_pairs_mut()
                .extend_pairs(pairs.iter().map(|(k, v)| (*k, v.as_str())));
            vec![req(u, None, Kind::Rates)]
        }
    }
}

/// A likely PyPI package name in the query («pip install X», or the first
/// ASCII word that is not a generic one).
pub fn package_name(text: &str) -> Option<String> {
    const GENERIC: &[&str] = &[
        "pip", "install", "python", "package", "library", "npm", "pypi", "the", "a", "for", "how",
        "to", "error", "module", "import",
    ];
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
        })
        .collect();
    let after_install = words
        .iter()
        .position(|w| w == "install")
        .and_then(|i| words.get(i + 1));
    after_install
        .or_else(|| {
            words
                .iter()
                .find(|w| !GENERIC.contains(&w.as_str()) && !w.is_empty())
        })
        .filter(|w| {
            !w.is_empty()
                && w.len() <= 60
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
        .cloned()
}

/// "2:255" (surah:ayah) in the query, if any.
pub fn verse_ref(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == ':'))
        .find_map(|w| {
            let (s, a) = w.split_once(':')?;
            let (s, a) = (s.parse::<u32>().ok()?, a.parse::<u32>().ok()?);
            ((1..=114).contains(&s) && (1..=286).contains(&a)).then(|| format!("{s}:{a}"))
        })
}

/// The word(s) to search the Quran for (the question words dropped).
pub fn quran_keyword(text: &str) -> String {
    const DROP: &[&str] = &[
        "آية",
        "اية",
        "آيات",
        "ايات",
        "عن",
        "في",
        "القرآن",
        "القران",
        "قرآن",
        "سورة",
        "ما",
        "هي",
        "ابحث",
        "اذكر",
        "التي",
        "فيها",
        "كلمة",
        "تذكر",
        "الكريم",
    ];
    let w: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "؟?،,.«»\"".contains(c))
        .filter(|w| !w.is_empty() && !DROP.contains(w))
        .collect();
    w.into_iter().take(3).collect::<Vec<_>>().join(" ")
}

/// ECB currencies Frankfurter knows (IQD, SAR, AED… are not among them).
const ECB: &[&str] = &[
    "AUD", "BGN", "BRL", "CAD", "CHF", "CNY", "CZK", "DKK", "EUR", "GBP", "HKD", "HUF", "IDR",
    "ILS", "INR", "ISK", "JPY", "KRW", "MXN", "MYR", "NOK", "NZD", "PHP", "PLN", "RON", "SEK",
    "SGD", "THB", "TRY", "USD", "ZAR",
];

/// Currency codes in the query, in order (Arabic names too).
pub fn currency_codes(text: &str) -> Vec<&'static str> {
    const NAMES: &[(&str, &str)] = &[
        ("دولار", "USD"),
        ("يورو", "EUR"),
        ("استرليني", "GBP"),
        ("إسترليني", "GBP"),
        ("ين", "JPY"),
        ("ليرة", "TRY"),
        ("يوان", "CNY"),
        ("روبية", "INR"),
        ("فرنك", "CHF"),
        ("راند", "ZAR"),
    ];
    let mut out: Vec<&'static str> = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        let up = w.to_ascii_uppercase();
        let code = ECB.iter().find(|c| **c == up).copied().or_else(|| {
            // «الدولار»، «باليورو»، «والين»…
            let bare = ["بال", "وال", "لل", "ال", "ب", "و"]
                .iter()
                .find_map(|p| {
                    w.strip_prefix(p)
                        .filter(|r| NAMES.iter().any(|(n, _)| n == r))
                })
                .unwrap_or(w);
            NAMES.iter().find(|(n, _)| *n == bare).map(|(_, c)| *c)
        });
        if let Some(c) = code
            && !out.contains(&c)
        {
            out.push(c);
        }
    }
    out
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
    let arr = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    match kind {
        Kind::MediaWikiSearch => {
            let mut pages = arr(&v["query"], "pages");
            pages.sort_by_key(|p| p.get("index").and_then(Value::as_i64).unwrap_or(i64::MAX));
            pages
                .iter()
                .filter(|p| p.get("missing").is_none())
                .filter_map(|p| {
                    hit(
                        s(p, "title"),
                        https_url(&s(p, "fullurl")),
                        s(p, "extract"),
                        String::new(),
                    )
                })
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
                let stars = r
                    .get("stargazers_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let lang = s(r, "language");
                let meta = if lang.is_empty() {
                    format!("★{stars}")
                } else {
                    format!("★{stars} · {lang}")
                };
                hit(
                    s(r, "full_name"),
                    gh_url(&s(r, "html_url")),
                    s(r, "description"),
                    meta,
                )
            })
            .collect(),
        Kind::GithubIssues => arr(&v, "items")
            .iter()
            .filter_map(|i| {
                let state = s(i, "state");
                hit(
                    s(i, "title"),
                    gh_url(&s(i, "html_url")),
                    s(i, "body"),
                    state,
                )
            })
            .collect(),
        Kind::StackSearch => arr(&v, "items")
            .iter()
            .filter_map(|q| {
                let score = q.get("score").and_then(Value::as_i64).unwrap_or(0);
                let answered = q
                    .get("is_answered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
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
                let accepted = a
                    .get("is_accepted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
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
        Kind::Crossref => arr(&v["message"], "items")
            .iter()
            .filter_map(|w| {
                let first = |k: &str| {
                    w.get(k)
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                let year = w["issued"]["date-parts"][0][0].as_i64().unwrap_or(0);
                let cited = w
                    .get("is-referenced-by-count")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let doi = s(w, "DOI");
                hit(
                    first("title"),
                    (!doi.is_empty()).then(|| format!("https://doi.org/{doi}")),
                    first("container-title"),
                    format!("{year} · cited {cited} · Crossref"),
                )
            })
            .collect(),
        Kind::Arxiv => parse_arxiv(body, src),
        Kind::GitlabProjects => v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let stars = p.get("star_count").and_then(Value::as_u64).unwrap_or(0);
                let u = s(p, "web_url");
                hit(
                    s(p, "path_with_namespace"),
                    u.starts_with("https://gitlab.com/").then_some(u),
                    s(p, "description"),
                    format!("★{stars} · GitLab"),
                )
            })
            .collect(),
        Kind::HfModels | Kind::HfDatasets => v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = s(m, "id");
                if id.is_empty() || id.contains("..") {
                    return None;
                }
                let downloads = m.get("downloads").and_then(Value::as_u64).unwrap_or(0);
                let license = m
                    .get("tags")
                    .and_then(Value::as_array)
                    .and_then(|t| {
                        t.iter()
                            .filter_map(Value::as_str)
                            .find_map(|x| x.strip_prefix("license:"))
                    })
                    .unwrap_or("see card")
                    .to_string();
                let (path, text) = if kind == Kind::HfModels {
                    (id.clone(), s(m, "pipeline_tag"))
                } else {
                    (
                        format!("datasets/{id}"),
                        s(m, "description")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" "),
                    )
                };
                hit(
                    id,
                    Some(format!("https://huggingface.co/{path}")),
                    text,
                    format!("{downloads} downloads · licence {license}"),
                )
            })
            .collect(),
        Kind::Npm => arr(&v, "objects")
            .iter()
            .filter_map(|o| {
                let p = &o["package"];
                let name = s(p, "name");
                hit(
                    name.clone(),
                    Some(format!("https://www.npmjs.com/package/{name}")),
                    s(p, "description"),
                    format!("npm {}", s(p, "version")),
                )
            })
            .collect(),
        Kind::Pypi => {
            let i = &v["info"];
            let u = s(i, "package_url");
            hit(
                s(i, "name"),
                u.starts_with("https://pypi.org/").then_some(u),
                s(i, "summary"),
                format!("PyPI {} · {}", s(i, "version"), s(i, "license")),
            )
            .into_iter()
            .collect()
        }
        Kind::OpenLibrary => arr(&v, "docs")
            .iter()
            .filter_map(|d| {
                let key = s(d, "key");
                let authors: Vec<&str> = d
                    .get("author_name")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).take(3).collect())
                    .unwrap_or_default();
                let year = d
                    .get("first_publish_year")
                    .and_then(Value::as_i64)
                    .map(|y| y.to_string())
                    .unwrap_or_default();
                hit(
                    s(d, "title"),
                    key.starts_with("/works/")
                        .then(|| format!("https://openlibrary.org{key}")),
                    authors.join(", "),
                    format!("{year} · Open Library"),
                )
            })
            .collect(),
        Kind::Doaj => arr(&v, "results")
            .iter()
            .filter_map(|r| {
                let b = &r["bibjson"];
                let link = b
                    .get("link")
                    .and_then(Value::as_array)
                    .and_then(|l| l.iter().find(|x| s(x, "type") == "fulltext"))
                    .map(|x| s(x, "url"))
                    .unwrap_or_default();
                let doi = b
                    .get("identifier")
                    .and_then(Value::as_array)
                    .and_then(|l| l.iter().find(|x| s(x, "type").eq_ignore_ascii_case("doi")))
                    .map(|x| s(x, "id"))
                    .unwrap_or_default();
                let url = if doi.is_empty() {
                    https_url(&link)
                } else {
                    Some(format!("https://doi.org/{doi}"))
                };
                hit(
                    s(b, "title"),
                    url,
                    s(&b["journal"], "title"),
                    format!("{} · DOAJ (open access)", s(b, "year")),
                )
            })
            .collect(),
        Kind::QuranSearch | Kind::QuranAyah => {
            let list = if kind == Kind::QuranSearch {
                arr(&v["data"], "matches")
            } else {
                v["data"].as_array().cloned().unwrap_or_default()
            };
            let mut out: Vec<Hit> = Vec::new();
            for a in list
                .iter()
                .take(if kind == Kind::QuranSearch { 6 } else { 4 })
            {
                let surah = a["surah"]["number"].as_u64().unwrap_or(0);
                let ayah = a.get("numberInSurah").and_then(Value::as_u64).unwrap_or(0);
                let url = format!("https://quran.com/{surah}/{ayah}");
                let edition = s(&a["edition"], "englishName");
                let text = s(a, "text");
                // One hit per verse: a translation joins its Arabic text.
                if let Some(h) = out.iter_mut().find(|h| h.url == url) {
                    h.text.push_str(&format!("\n[{edition}] {text}"));
                    continue;
                }
                out.push(Hit {
                    title: format!("{} {surah}:{ayah}", s(&a["surah"], "name")),
                    url,
                    text,
                    meta: format!("{edition} · AlQuran Cloud"),
                    source: src,
                });
            }
            out
        }
        Kind::Rates => {
            let base = s(&v, "base");
            let rates = v.get("rates").and_then(Value::as_object);
            match (base.is_empty(), rates) {
                (false, Some(r)) => vec![Hit {
                    title: format!(
                        "{} {base}",
                        v.get("amount").and_then(Value::as_f64).unwrap_or(1.0)
                    ),
                    url: "https://frankfurter.dev/".into(),
                    text: r
                        .iter()
                        .map(|(k, x)| format!("{k} {x}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    meta: format!("ECB reference rates · {}", s(&v, "date")),
                    source: src,
                }],
                _ => Vec::new(),
            }
        }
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
            let title: String = tag(e, "title")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let summary: String = tag(e, "summary")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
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
    "error",
    "exception",
    "traceback",
    "stack trace",
    "compile",
    "undefined",
    "null pointer",
    "segfault",
    "npm",
    "pip",
    "cargo",
    "python",
    "javascript",
    "typescript",
    "rust",
    "java",
    "c++",
    "c#",
    "golang",
    "sql",
    "regex",
    "api",
    "library",
    "github",
    "git",
    "docker",
    "function",
    "bug",
    "خطأ برمجي",
    "برمجة",
    "كود",
    "مكتبة",
    "دالة",
];
const WORD_WORDS: &[&str] = &[
    "meaning of",
    "define",
    "definition",
    "synonym",
    "etymology",
    "معنى",
    "مرادف",
    "جمع كلمة",
    "مفرد",
    "اشتقاق",
    "ما معنى",
];
const SCIENCE_WORDS: &[&str] = &[
    "paper",
    "study",
    "studies",
    "research",
    "journal",
    "doi",
    "arxiv",
    "peer-reviewed",
    "دراسة",
    "ورقة علمية",
    "بحث علمي",
    "أبحاث",
    "ابحاث",
    "مجلة علمية",
];

/// `q` lowercased with every character that is not a letter, digit, `+` or `#`
/// turned into a space and padded, so [`has_any`] matches whole words only.
fn words_of(q: &str) -> String {
    let w: String = q
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '+' || c == '#' {
                c
            } else {
                ' '
            }
        })
        .collect();
    format!(" {} ", w.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn has_any(q: &str, words: &[&str]) -> bool {
    words.iter().any(|w| q.contains(&format!(" {w} ")))
}

const QURAN_WORDS: &[&str] = &[
    "آية",
    "اية",
    "آيات",
    "ايات",
    "سورة",
    "القرآن",
    "القران",
    "قرآن",
    "quran",
    "surah",
    "ayah",
];
const CURRENCY_WORDS: &[&str] = &[
    "exchange rate",
    "currency",
    "سعر صرف",
    "سعر الصرف",
    "صرف",
    "عملة",
    "العملات",
];
const PACKAGE_WORDS: &[&str] = &["package", "npm", "pypi", "pip install", "حزمة"];
const MODEL_WORDS: &[&str] = &[
    "huggingface",
    "hugging face",
    "dataset",
    "datasets",
    "gguf",
    "checkpoint",
    "موديل",
    "بيانات تدريب",
];
const BOOK_WORDS: &[&str] = &["book", "books", "novel", "author", "كتاب", "رواية", "مؤلف"];

/// `source: auto`: 1–3 sources for the kind of question.
pub fn route(query: &str) -> Vec<Source> {
    use Source::*;
    let q = words_of(query);
    let code_like = has_any(&q, CODE_WORDS)
        || query.contains("::")
        || query.contains("()")
        || query.contains("=>")
        || query.contains('`');
    if has_any(&q, QURAN_WORDS) || (verse_ref(query).is_some() && lang_of(query) == "ar") {
        vec![Quran]
    } else if has_any(&q, CURRENCY_WORDS) || currency_codes(query).len() >= 2 {
        vec![Currency, Wikipedia]
    } else if has_any(&q, MODEL_WORDS) {
        vec![HuggingFace, Github]
    } else if has_any(&q, PACKAGE_WORDS) {
        vec![Packages, Github, StackOverflow]
    } else if code_like {
        vec![StackOverflow, Github]
    } else if has_any(&q, WORD_WORDS) {
        vec![Wiktionary, Wikipedia]
    } else if has_any(&q, SCIENCE_WORDS) {
        vec![Scholar, OpenAccess, Wikipedia]
    } else if has_any(&q, BOOK_WORDS) {
        vec![Books, Wikipedia]
    } else {
        vec![Wikipedia, Wikidata]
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
    let mut q = query
        .trim()
        .trim_end_matches(['?', '؟', '.', '!'])
        .to_string();
    for p in [
        "ما معنى كلمة",
        "ما معنى",
        "معنى كلمة",
        "معنى",
        "meaning of the word",
        "meaning of",
        "define",
        "definition of",
        "what does",
    ] {
        let lower = q.to_lowercase();
        if let Some(i) = lower.find(p) {
            q = lower[i + p.len()..].to_string();
            break;
        }
    }
    let q = q
        .trim()
        .trim_end_matches(" mean")
        .trim()
        .trim_matches(['«', '»', '"', '\'']);
    q.split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}
