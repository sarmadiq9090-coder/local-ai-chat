//! Web tests: the exfiltration rule (cards), links fetch_url may open, the
//! address checks, robots.txt, HTML text, the router, and every source's
//! parser on a saved response (`fixtures/`, fetched once with UA [`UA`]).
//!
//! The live checks (one real request per source) are `#[ignore]`d:
//! `cargo test tools::web::tests::live -- --ignored --nocapture --test-threads 1`

use serde_json::json;

use super::fetch::{api_route, check_url, is_public, robots_allows, robots_rules};
use super::research::{Passage, rank};
use super::sources::{self, Kind, Query, Source, parse};
use super::*;
use crate::tools::memory::tests::{ctx, temp};

fn fx(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/tools/web/fixtures")
        .join(name);
    std::fs::read_to_string(p).unwrap()
}

fn cfg(data_dir: PathBuf, off: &[&str]) -> WebCfg {
    WebCfg {
        ext: Ext {
            data_dir,
            memory_on: true,
            web_on: true,
        },
        sources_off: off.iter().map(|s| s.to_string()).collect(),
    }
}

// ---------- the exfiltration rule ----------

#[test]
fn card_rule() {
    assert!(!needs_card(false, false));
    assert!(needs_card(true, false), "file text in the turn");
    assert!(needs_card(false, true), "memory in the prompt");
    assert!(needs_card(true, true));
}

#[tokio::test]
async fn a_tainted_turn_shows_the_exact_query_before_anything_leaves() {
    let d = temp();
    let (ctx, cards) = ctx(false);
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
    let args = json!({ "query": "عقد الإيجار الخاص بي", "query_en": "my lease contract", "source": "github" });
    let e = run_with(Tool::WebSearch, &ctx, &cfg(d.clone(), &[]), &args)
        .await
        .err()
        .unwrap();
    assert_eq!(e.code, "declined");
    let card = &cards.seen.lock().unwrap()[0];
    assert_eq!(card["name"], "web_search");
    assert_eq!(card["query"], "عقد الإيجار الخاص بي");
    assert_eq!(card["query_en"], "my lease contract");
    assert_eq!(card["hosts"], json!(["api.github.com"]));
    assert!(!d.join("web-cache").exists(), "nothing was requested");
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn memory_in_the_prompt_also_needs_a_card() {
    let d = temp();
    crate::tools::memory::add(&d, "The user lives in Basra.", None).unwrap();
    let (ctx, cards) = ctx(false);
    let e = run_with(
        Tool::WebSearch,
        &ctx,
        &cfg(d.clone(), &[]),
        &json!({ "query": "Basra weather" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(cards.seen.lock().unwrap().len(), 1);
    // Memory off: not in the prompt, so it does not count.
    let mut c = cfg(d.clone(), &[]);
    c.ext.memory_on = false;
    assert!(!needs_card(false, c.ext.memory_visible()));
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn a_switched_off_source_is_not_used() {
    let d = temp();
    let (ctx, cards) = ctx(true);
    let e = run_with(
        Tool::WebSearch,
        &ctx,
        &cfg(d.clone(), &["github"]),
        &json!({ "query": "x", "source": "github" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "source_off");
    assert!(cards.seen.lock().unwrap().is_empty());
    assert_eq!(
        pick_sources(
            "auto",
            "rust borrow checker error",
            &["stackoverflow".into()]
        ),
        [Source::Github]
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn fetch_url_opens_only_given_links_and_asks_when_tainted() {
    let d = temp();
    let (ctx, cards) = ctx(false);
    let c = cfg(d.clone(), &[]);
    note_turn(
        "mem-test",
        &[json!({ "role": "user", "content": "اقرأ https://example.com/a?b=1 من فضلك." })],
    );
    let e = run_with(
        Tool::FetchUrl,
        &ctx,
        &c,
        &json!({ "url": "https://evil.example/x" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "not_allowed");
    assert!(cards.seen.lock().unwrap().is_empty());
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
    let e = run_with(
        Tool::FetchUrl,
        &ctx,
        &c,
        &json!({ "url": "https://example.com/a?b=1" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    assert_eq!(
        cards.seen.lock().unwrap()[0]["url"],
        "https://example.com/a?b=1"
    );
    // A new turn forgets the old links.
    note_turn(
        "mem-test",
        &[json!({ "role": "user", "content": "thanks" })],
    );
    assert!(!link_allowed("mem-test", "https://example.com/a?b=1"));
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn research_rounds_need_the_users_button() {
    let d = temp();
    let (ctx, _) = ctx(true);
    let c = cfg(d.clone(), &[]);
    let e = run_with(
        Tool::Research,
        &ctx,
        &c,
        &json!({ "question": "x y z", "research_id": "nope" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "needs_user");
    assert_eq!(
        research::approve("nope", None).unwrap_err().code,
        "not_found"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn links_in_text() {
    assert_eq!(
        links_in("see https://a.example/x, and (http://b.example/y). «https://c.example/ز؟»"),
        [
            "https://a.example/x",
            "http://b.example/y",
            "https://c.example/%D8%B2"
        ]
    );
    assert!(links_in("file:///C:/x ftp://a javascript:alert(1)").is_empty());
}

// ---------- addresses, robots, html ----------

#[test]
fn only_public_web_addresses() {
    for bad in [
        "http://localhost/",
        "http://127.0.0.1/",
        "http://10.0.0.5/",
        "http://192.168.1.1/",
        "http://172.16.0.1/",
        "http://169.254.169.254/latest",
        "http://100.64.0.1/",
        "http://[::1]/",
        "http://[fe80::1]/",
        "http://[fd00::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://0.0.0.0/",
        "file:///C:/Windows/win.ini",
        "ftp://example.com/",
        "https://example.com:8443/",
        "https://user:pw@example.com/",
        "http://printer.local/",
        "javascript:alert(1)",
    ] {
        assert!(check_url(bad).is_err(), "should refuse {bad}");
    }
    assert!(check_url("https://example.com/page?q=1").is_ok());
    assert!(is_public("8.8.8.8".parse().unwrap()));
    assert!(is_public("2606:4700::1111".parse().unwrap()));
}

#[test]
fn robots_txt_rules() {
    let txt = "User-agent: *\nDisallow: /private\nAllow: /private/ok\nDisallow: /*.pdf$\n\nUser-agent: other\nDisallow: /";
    let r = robots_rules(txt);
    assert!(robots_allows(&r, "/"));
    assert!(!robots_allows(&r, "/private/x"));
    assert!(robots_allows(&r, "/private/ok/1"));
    assert!(!robots_allows(&r, "/a/b.pdf"));
    assert!(robots_allows(&r, "/a/b.pdf?x"));
    let own = robots_rules("User-agent: Lemon\nDisallow: /\n\nUser-agent: *\nAllow: /");
    assert!(!robots_allows(&own, "/anything"));
    assert!(robots_allows(
        &robots_rules("User-agent: *\nDisallow:\n"),
        "/x"
    ));
}

#[test]
fn html_becomes_readable_text() {
    let html = "<html><head><title>T &amp; U</title><script>evil()</script></head><body>\
                <nav>menu</nav><h1>Head</h1><p>One&nbsp;two &#1604;&#x064A;</p><!-- c --><style>x{}</style>\
                <div>Three <b>four</b></div><form>pw</form></body></html>";
    let (title, text) = html_to_text(html);
    assert_eq!(title, "T & U");
    assert_eq!(text, "Head\nOne two لي\nThree four");
    assert_eq!(
        decode_entities("a &lt;b&gt; &unknown; &#39;c&#39;"),
        "a <b> &unknown; 'c'"
    );
    assert_eq!(
        cap_chars("one two three", 8),
        ("one two…".to_string(), true)
    );
}

#[test]
fn known_sites_go_through_their_apis() {
    let r = |u: &str| {
        api_route(&reqwest::Url::parse(u).unwrap()).map(|(url, _, kind, _)| (url.to_string(), kind))
    };
    let (u, k) = r("https://github.com/ggml-org/llama.cpp").unwrap();
    assert_eq!(
        (u.as_str(), k),
        (
            "https://api.github.com/repos/ggml-org/llama.cpp/readme",
            Kind::Text
        )
    );
    let (u, _) = r("https://github.com/o/r/blob/main/docs/a%20b.md").unwrap();
    assert_eq!(
        u,
        "https://raw.githubusercontent.com/o/r/main/docs/a%20b.md"
    );
    let (u, k) = r("https://stackoverflow.com/questions/32443697/fighting").unwrap();
    assert!(
        u.starts_with("https://api.stackexchange.com/2.3/questions/32443697/answers?")
            && k == Kind::StackAnswers
    );
    let (u, k) = r("https://ar.wikipedia.org/wiki/%D8%A8%D8%BA%D8%AF%D8%A7%D8%AF").unwrap();
    assert!(u.contains("titles=%D8%A8%D8%BA%D8%AF%D8%A7%D8%AF") && k == Kind::MediaWikiPage);
    assert!(r("https://example.com/wiki/x").is_none());
}

// ---------- routing ----------

#[test]
fn auto_picks_sources_by_kind_of_question() {
    use Source::*;
    assert_eq!(
        sources::route("TypeError: undefined is not a function"),
        [StackOverflow, Github]
    );
    assert_eq!(sources::route("ما معنى كلمة سراب"), [Wiktionary, Wikipedia]);
    assert_eq!(
        sources::route("دراسة عن التعرف على الكلام العربي"),
        [Scholar, OpenAccess, Wikipedia]
    );
    assert_eq!(sources::route("عاصمة العراق"), [Wikipedia, Wikidata]);
    // Whole words only: "capital" is not "api", "trust" is not "rust".
    assert_eq!(
        sources::route("What is the capital of France?"),
        [Wikipedia, Wikidata]
    );
    assert_eq!(
        sources::route("Can I trust the Gitlin report"),
        [Wikipedia, Wikidata]
    );
    assert_eq!(
        sources::route("pip install fails on python 3.13"),
        [Packages, Github, StackOverflow]
    );
    assert_eq!(sources::route("c++ templates"), [StackOverflow, Github]);
    assert_eq!(sources::route("آيات عن الصبر"), [Quran]);
    assert_eq!(sources::route("سعر صرف الدولار"), [Currency, Wikipedia]);
    assert_eq!(
        sources::route("best gguf for arabic"),
        [HuggingFace, Github]
    );
    assert_eq!(
        sources::route("npm package for markdown"),
        [Packages, Github, StackOverflow]
    );
    assert_eq!(sources::route("رواية عن بغداد"), [Books, Wikipedia]);
    assert_eq!(sources::word_of("ما معنى كلمة «سراب»؟"), "سراب");
    assert_eq!(
        sources::word_of("what does serendipity mean"),
        "serendipity"
    );
    assert_eq!(sources::lang_of("بغداد"), "ar");
    // English-heavy sources get query_en.
    let q = Query {
        text: "خطأ في بايثون".into(),
        text_en: Some("python error".into()),
        lang: "ar".into(),
        site: None,
    };
    let gh = &sources::requests(Github, &q)[0];
    assert!(gh.url.as_str().contains("q=python+error"));
    let wp = &sources::requests(Wikipedia, &q)[0];
    assert!(wp.url.host_str() == Some("ar.wikipedia.org") && !wp.url.as_str().contains("python"));
    for s in Source::ALL {
        for r in sources::requests(s, &q) {
            assert!(
                sources::API_HOSTS.contains(&r.url.host_str().unwrap()),
                "{}",
                r.url
            );
        }
    }
}

// ---------- parsers on saved responses ----------

#[test]
fn wikipedia_search_and_page() {
    let h = parse(
        Kind::MediaWikiSearch,
        Source::Wikipedia,
        &fx("search_ar.json"),
    );
    assert_eq!(h[0].title, "بغداد");
    assert_eq!(
        h[0].url,
        "https://ar.wikipedia.org/wiki/%D8%A8%D8%BA%D8%AF%D8%A7%D8%AF"
    );
    assert!(h[0].text.contains("8.5"));
    let idx: Vec<&str> = h.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(idx.len(), 3);
    assert!(
        h.iter()
            .all(|x| x.text.chars().count() <= sources::HIT_CHARS + 1)
    );

    let p = parse(Kind::MediaWikiPage, Source::Wikipedia, &fx("page_en.json"));
    assert_eq!(p[0].title, "Lemon");
    assert_eq!(p[0].url, "https://en.wikipedia.org/wiki/Lemon");
    assert!(p[0].text.contains("== Description =="));
    assert!(p[0].text.chars().count() <= PAGE_CHARS + 1);
}

#[test]
fn wiktionary_and_wikidata() {
    let w = parse(
        Kind::MediaWikiPage,
        Source::Wiktionary,
        &fx("wiktionary_en.json"),
    );
    assert_eq!(w[0].title, "lemon");
    assert!(w[0].text.contains("Etymology"));
    assert!(
        parse(
            Kind::MediaWikiPage,
            Source::Wiktionary,
            &fx("wiktionary_ar.json")
        )
        .is_empty(),
        "missing page"
    );
    let d = parse(Kind::Wikidata, Source::Wikidata, &fx("wikidata.json"));
    assert_eq!(
        (d[0].title.as_str(), d[0].url.as_str()),
        ("Baghdad", "https://www.wikidata.org/wiki/Q1530")
    );
    assert_eq!(d[0].text, "capital city of Iraq");
}

#[test]
fn github_repos_and_issues() {
    let r = parse(Kind::GithubRepos, Source::Github, &fx("github_repos.json"));
    assert_eq!(r[0].title, "ggml-org/llama.cpp");
    assert_eq!(r[0].url, "https://github.com/ggml-org/llama.cpp");
    assert!(r[0].meta.starts_with('★'));
    let i = parse(
        Kind::GithubIssues,
        Source::Github,
        &fx("github_issues.json"),
    );
    assert!(!i.is_empty() && i.iter().all(|x| x.url.starts_with("https://github.com/")));
}

#[test]
fn stack_exchange_search_and_answers() {
    let q = parse(
        Kind::StackSearch,
        Source::StackOverflow,
        &fx("se_search.json"),
    );
    assert_eq!(q[0].title, "Fighting with the Rust borrow checker");
    assert!(
        q[0].url
            .starts_with("https://stackoverflow.com/questions/32443697")
    );
    assert!(q[0].meta.contains("CC BY-SA"));
    let a = parse(
        Kind::StackAnswers,
        Source::StackOverflow,
        &fx("se_answers.json"),
    );
    assert!(a[0].title.contains("Veedrac") && a[0].title.contains('✔'));
    assert_eq!(a[0].url, "https://stackoverflow.com/a/32444195");
    assert!(a[0].text.contains("BufReader<&'a File>"), "{}", a[0].text);
    assert!(!a[0].text.contains("<code>"));
}

#[test]
fn scholarly_crossref_arxiv_and_doaj() {
    let o = parse(Kind::Crossref, Source::Scholar, &fx("crossref.json"));
    assert_eq!(
        o[0].title,
        "Arabic Dialectical Speech Recognition in Mobile Communication Services"
    );
    assert_eq!(o[0].url, "https://doi.org/10.5772/6368");
    assert!(o[0].meta.starts_with("2008"));
    let x = parse(Kind::Arxiv, Source::Scholar, &fx("arxiv.xml"));
    assert_eq!(x.len(), 2);
    assert!(
        x.iter()
            .all(|h| h.url.starts_with("https://arxiv.org/abs/") && !h.title.is_empty())
    );
    assert!(parse(Kind::Crossref, Source::Scholar, "not json").is_empty());
    let d = parse(Kind::Doaj, Source::OpenAccess, &fx("doaj.json"));
    assert_eq!(d.len(), 2);
    assert!(
        d.iter()
            .all(|h| h.url.starts_with("https://") && h.meta.contains("DOAJ"))
    );
}

#[test]
fn code_hosts_models_and_packages() {
    let g = parse(Kind::GitlabProjects, Source::Gitlab, &fx("gitlab.json"));
    assert_eq!(
        (g[0].title.as_str(), g[0].url.as_str()),
        ("inkscape/inkscape", "https://gitlab.com/inkscape/inkscape")
    );
    let m = parse(Kind::HfModels, Source::HuggingFace, &fx("hf_models.json"));
    assert_eq!(
        m[0].url,
        "https://huggingface.co/argmaxinc/whisperkit-coreml"
    );
    assert!(m[0].meta.contains("licence mit"));
    let d = parse(
        Kind::HfDatasets,
        Source::HuggingFace,
        &fx("hf_datasets.json"),
    );
    assert_eq!(
        d[0].url,
        "https://huggingface.co/datasets/MohamedRashad/arabic-books"
    );
    let n = parse(Kind::Npm, Source::Packages, &fx("npm.json"));
    assert_eq!(
        (n[0].title.as_str(), n[0].url.as_str()),
        ("markdown", "https://www.npmjs.com/package/markdown")
    );
    assert!(
        n.iter().all(|h| !h.text.contains('@')),
        "no maintainer e-mails"
    );
    let p = parse(Kind::Pypi, Source::Packages, &fx("pypi.json"));
    assert_eq!(
        (p[0].title.as_str(), p[0].url.as_str()),
        ("requests", "https://pypi.org/project/requests/")
    );
    assert_eq!(
        sources::package_name("pip install numpy fails"),
        Some("numpy".into())
    );
    assert_eq!(
        sources::package_name("python requests library"),
        Some("requests".into())
    );
    let q = Query {
        text: "pip install numpy".into(),
        lang: "en".into(),
        ..Default::default()
    };
    assert_eq!(
        sources::requests(Source::Packages, &q)[1].url.as_str(),
        "https://pypi.org/pypi/numpy/json"
    );
}

#[test]
fn books_quran_and_rates() {
    let b = parse(Kind::OpenLibrary, Source::Books, &fx("openlibrary.json"));
    assert_eq!(b[0].url, "https://openlibrary.org/works/OL18712569W");
    let s = parse(Kind::QuranSearch, Source::Quran, &fx("quran_search.json"));
    assert_eq!(s[0].url, "https://quran.com/2/45");
    assert!(
        !s[0].text.is_empty() && !s[0].text.ends_with('…'),
        "the whole verse"
    );
    let a = parse(Kind::QuranAyah, Source::Quran, &fx("quran_ayah.json"));
    assert_eq!(a.len(), 1, "Arabic and translation in one hit");
    assert!(
        a[0].text
            .contains("\n[Saheeh International] Allah - there is no deity except Him")
    );
    assert_eq!(sources::verse_ref("آية الكرسي 2:255"), Some("2:255".into()));
    assert_eq!(sources::verse_ref("2:999"), None);
    assert_eq!(sources::quran_keyword("آيات عن الصبر"), "الصبر");
    let r = parse(Kind::Rates, Source::Currency, &fx("frankfurter.json"));
    assert!(r[0].text.contains("EUR 0.91266") && r[0].meta.contains("2026-11-27"));
    assert_eq!(
        sources::currency_codes("كم سعر الدولار باليورو"),
        ["USD", "EUR"]
    );
    assert_eq!(sources::currency_codes("usd to gbp"), ["USD", "GBP"]);
    let q = Query {
        text: "usd to gbp".into(),
        lang: "en".into(),
        ..Default::default()
    };
    assert_eq!(
        sources::requests(Source::Currency, &q)[0].url.as_str(),
        "https://api.frankfurter.dev/v1/latest?base=USD&symbols=GBP"
    );
}
// ---------- research ranking ----------

#[test]
fn research_ranks_passages_and_marks_agreement() {
    let p = |url: &str, text: &str| Passage {
        url: url.into(),
        title: "t".into(),
        source: "x",
        text: text.into(),
    };
    let passages = vec![
        p(
            "https://a.example/1",
            "Baghdad is the capital of Iraq with about 8.5 million people living there",
        ),
        p(
            "https://b.example/2",
            "The capital of Iraq is Baghdad; population about 8.5 million people",
        ),
        p("https://c.example/3", "Lemons are yellow citrus fruits"),
    ];
    let q = Query {
        text: "capital of Iraq population".into(),
        ..Default::default()
    };
    let top = rank(&passages, &q, 5);
    assert_eq!(top.len(), 2, "the unrelated passage has no score");
    let other = |u: &str| {
        if u.ends_with("/1") {
            "https://b.example/2"
        } else {
            "https://a.example/1"
        }
    };
    assert_eq!(top[0].1, [other(&passages[top[0].0].url).to_string()]);
    assert!(rank(&[], &q, 5).is_empty());
}

// ---------- live (run once by hand) ----------

async fn live(source: Source, query: &str, lang: &str) {
    let d = temp();
    let q = Query {
        text: query.into(),
        lang: lang.into(),
        ..Default::default()
    };
    let (hits, errors) = search_all(&d, sources::requests(source, &q)).await;
    println!("{}: {} hits, errors {errors:?}", source.name(), hits.len());
    for h in hits.iter().take(3) {
        println!("  {} — {} ({})", h.title, h.url, h.meta);
    }
    assert!(!hits.is_empty(), "{errors:?}");
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
#[ignore]
async fn live_wikipedia() {
    live(Source::Wikipedia, "بغداد", "ar").await;
}

#[tokio::test]
#[ignore]
async fn live_wiktionary() {
    live(Source::Wiktionary, "meaning of lemon", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_wikidata() {
    live(Source::Wikidata, "Baghdad", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_github() {
    live(Source::Github, "llama.cpp", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_stackoverflow() {
    live(Source::StackOverflow, "rust borrow checker", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_scholar() {
    live(Source::Scholar, "arabic speech recognition", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_fetch_url() {
    let d = temp();
    let p = fetch::read(&d, "https://example.com/").await.unwrap();
    println!("fetch_url: {} — {} chars", p.title, p.text.len());
    assert!(p.text.contains("Example Domain") || p.title.contains("Example"));
    let r = fetch::read(&d, "https://github.com/octocat/Hello-World")
        .await
        .unwrap();
    println!("readme: {}", r.text.trim());
    std::fs::remove_dir_all(d).unwrap();
}

#[tokio::test]
async fn one_research_round_per_message() {
    let d = temp();
    let (ctx, _) = ctx(false);
    let mut ctx = ctx;
    ctx.conversation_id = "round-test".into();
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst); // a card, declined: no network
    note_turn("round-test", &[json!({ "role": "user", "content": "q" })]);
    let c = cfg(d.clone(), &[]);
    let e = run_with(
        Tool::Research,
        &ctx,
        &c,
        &json!({ "question": "capital of Iraq" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined");
    let e = run_with(
        Tool::Research,
        &ctx,
        &c,
        &json!({ "question": "Iraq capital city" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "needs_user", "a second round in the same turn");
    note_turn(
        "round-test",
        &[json!({ "role": "user", "content": "again" })],
    );
    let e = run_with(
        Tool::Research,
        &ctx,
        &c,
        &json!({ "question": "capital of Iraq" }),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(e.code, "declined", "a new message allows one round again");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn every_source_has_ui_strings_and_settings_are_sanitized() {
    let strings = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/features/memory/strings.js"),
    )
    .unwrap();
    for s in Source::ALL {
        for key in [
            format!("web_src_{}:", s.name()),
            format!("web_group_{}:", s.group()),
        ] {
            assert_eq!(strings.matches(&key).count(), 2, "{key} in ar and en");
        }
    }
    let st: crate::config::Settings = serde_json::from_value(
        json!({ "web_sources_off": ["github", "nope", "github", "scholar"] }),
    )
    .unwrap();
    assert_eq!(st.sanitized().web_sources_off, ["github", "scholar"]);
}
#[tokio::test]
#[ignore]
async fn live_gitlab() {
    live(Source::Gitlab, "inkscape", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_huggingface() {
    live(Source::HuggingFace, "whisper", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_packages() {
    live(Source::Packages, "requests", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_books() {
    live(Source::Books, "one thousand and one nights", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_openaccess() {
    live(Source::OpenAccess, "arabic speech recognition", "en").await;
}

#[tokio::test]
#[ignore]
async fn live_quran() {
    live(Source::Quran, "الصبر", "ar").await;
    live(Source::Quran, "2:255", "ar").await;
}

#[tokio::test]
#[ignore]
async fn live_currency() {
    live(Source::Currency, "USD EUR", "en").await;
}
