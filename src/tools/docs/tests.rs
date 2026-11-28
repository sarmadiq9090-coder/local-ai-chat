//! Document tools tests, in temp folders with test rules (the real rules
//! protect AppData, where the temp folder is). The PDFs are built here
//! (Helvetica text at fixed positions). No engine is set, so `ask_folder`
//! ranks with BM25 only; nothing goes to the Recycle Bin.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::compare::{self, Op};
use super::folder;
use super::tables::{self, xlsx};
use super::*;
use crate::engine::BoxFut;
use crate::tools::pc::journal;
use crate::tools::pc::safety::Rules;
use crate::tools::{Call, Confirm, Search, instafind::Hit};

struct NoSearch;

impl Search for NoSearch {
    fn search<'a>(&'a self, _q: &'a str, _m: u32) -> BoxFut<'a, Vec<Hit>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct Cards {
    answer: bool,
    seen: Mutex<Vec<Value>>,
}

impl Confirm for Cards {
    fn ask(&self, card: Value) -> BoxFut<'_, bool> {
        self.seen.lock().unwrap().push(card);
        let a = self.answer;
        Box::pin(async move { Ok(a) })
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A temp folder with `docs\` (the test documents), `protected\` and `data\`.
fn setup(answer: bool, allow_docs: bool) -> (Ctx, Arc<Cards>, PathBuf) {
    let d = std::env::temp_dir().join(format!("lemon-docs-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(d.join("docs")).unwrap();
    std::fs::create_dir_all(d.join("protected")).unwrap();
    let dir = safety::canonical(&d).unwrap();
    let cards = Arc::new(Cards {
        answer,
        seen: Mutex::new(Vec::new()),
    });
    let allowed = if allow_docs {
        vec![safety::key(&s(&dir.join("docs"))).unwrap()]
    } else {
        Vec::new()
    };
    let ctx = Ctx {
        conversation_id: "docs-test".into(),
        search: Arc::new(NoSearch),
        confirm: cards.clone(),
        reminders_dir: dir.join("reminders"),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: Some(Pc {
            rules: Rules::with(&[&dir.join("protected")], &[]),
            allowed,
            journal: dir.join("data").join(journal::FILE_NAME),
        }),
    };
    (ctx, cards, dir)
}

fn n_cards(c: &Cards) -> usize {
    c.seen.lock().unwrap().len()
}

/// A PDF with one Helvetica 12 pt text item per (x, y from the bottom, text).
fn pdf(pages: &[&[(f32, f32, &str)]]) -> Vec<u8> {
    let n = pages.len();
    // Objects: 1 catalog, 2 pages, 3 font, then (page, content) pairs.
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n} >>",
            (0..n)
                .map(|i| format!("{} 0 R", 4 + 2 * i))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (i, items) in pages.iter().enumerate() {
        let mut content = String::new();
        for (x, y, t) in *items {
            let t = t
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            content.push_str(&format!("BT /F1 12 Tf {x} {y} Td ({t}) Tj ET\n"));
        }
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

const PAGE_TEXT: &[(f32, f32, &str)] = &[(72.0, 700.0, "The contract starts in January.")];
const PAGE_PENALTY: &[(f32, f32, &str)] = &[
    (
        72.0,
        700.0,
        "Late delivery costs a penalty of five percent.",
    ),
    (72.0, 680.0, "The penalty is paid within thirty days."),
];
const PAGE_TABLE: &[(f32, f32, &str)] = &[
    (72.0, 740.0, "Price list"),
    (72.0, 700.0, "Name"),
    (200.0, 700.0, "Qty"),
    (330.0, 700.0, "Price"),
    (72.0, 680.0, "Apple"),
    (200.0, 680.0, "3"),
    (330.0, 680.0, "1.50"),
    (72.0, 660.0, "Pear"),
    (200.0, 660.0, "10"),
    (330.0, 660.0, "2.25"),
];

fn limits(glyphs: bool) -> PdfLimits {
    PdfLimits {
        max_pages: 100,
        max_chars: 100_000,
        timeout: extract::PDF_TIMEOUT,
        glyphs,
    }
}

async fn exec(ctx: &Ctx, name: &str, args: Value) -> (String, Vec<Value>) {
    let (tx, mut rx) = mpsc::channel(32);
    let call = Call {
        id: "c1".into(),
        name: name.into(),
        arguments: args.to_string(),
    };
    let content = crate::tools::execute(&call, ctx, &tx).await.unwrap();
    drop(tx);
    let mut evs = Vec::new();
    while let Some(e) = rx.recv().await {
        evs.push(e);
    }
    (content, evs)
}

fn result(evs: &[Value]) -> &Value {
    evs.iter().find(|e| e["type"] == "tool_result").unwrap()
}

// ---------- PDF by page ----------

#[tokio::test]
async fn pdf_text_comes_page_by_page() {
    let bytes = pdf(&[PAGE_TEXT, PAGE_PENALTY, PAGE_TABLE]);
    let got = extract::pdf_pages(bytes.clone(), |_| true, limits(false))
        .await
        .unwrap();
    assert_eq!(got.total, 3);
    assert_eq!(
        got.pages.iter().map(|p| p.number).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert!(
        got.pages[0].text.contains("contract starts"),
        "{:?}",
        got.pages[0].text
    );
    assert!(got.pages[1].text.contains("penalty of five"));
    assert!(!got.cut && got.pages[0].glyphs.is_empty());
    // Only the pages asked for.
    let two = extract::pdf_pages(bytes.clone(), |n| n == 2, limits(false))
        .await
        .unwrap();
    assert_eq!(two.pages.len(), 1);
    assert_eq!(two.pages[0].number, 2);
    // A character budget stops the read cooperatively.
    let small = PdfLimits {
        max_chars: 40,
        ..limits(false)
    };
    let cut = extract::pdf_pages(bytes.clone(), |_| true, small)
        .await
        .unwrap();
    assert!(cut.cut && cut.pages.len() <= 2, "{} pages", cut.pages.len());
    // The whole-file extract still reads it (and has the same text).
    let all = extract::extract("x.pdf", bytes).await.unwrap();
    assert_eq!(all.pages, Some(3));
    assert!(all.text.contains("penalty of five"));
    assert!(
        extract::pdf_pages(b"%PDF-1.4 nothing".to_vec(), |_| true, limits(false))
            .await
            .is_err()
    );
}

#[test]
fn page_lists_are_parsed() {
    assert_eq!(parse_pages("1-3, 7").unwrap(), [(1, 3), (7, 7)]);
    assert_eq!(parse_pages("2،4").unwrap(), [(2, 2), (4, 4)]);
    for bad in ["0", "3-1", "x", "1-", ",", "1-200000"] {
        assert!(parse_pages(bad).is_err(), "{bad}");
    }
}

// ---------- tables and .xlsx ----------

#[tokio::test]
async fn aligned_columns_become_a_table() {
    let got = extract::pdf_pages(pdf(&[PAGE_PENALTY, PAGE_TABLE]), |_| true, limits(true))
        .await
        .unwrap();
    assert!(
        tables::find_tables(1, &got.pages[0].glyphs).is_empty(),
        "prose is no table"
    );
    let t = tables::find_tables(2, &got.pages[1].glyphs);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(
        t[0].rows,
        [
            ["Name", "Qty", "Price"],
            ["Apple", "3", "1.50"],
            ["Pear", "10", "2.25"]
        ]
    );
    assert!(!t[0].rtl && t[0].page == 2);
}

#[test]
fn xlsx_is_a_valid_zip_with_the_cells() {
    assert_eq!(xlsx::col_name(0), "A");
    assert_eq!(xlsx::col_name(25), "Z");
    assert_eq!(xlsx::col_name(26), "AA");
    let t = tables::Table {
        page: 4,
        rows: vec![
            vec!["الاسم".into(), "a<b & \"c\"".into()],
            vec!["007".into(), "12.5".into()],
        ],
        rtl: true,
    };
    let parts = xlsx::parts(std::slice::from_ref(&t));
    let sheet = &parts
        .iter()
        .find(|p| p.0 == "xl/worksheets/sheet1.xml")
        .unwrap()
        .1;
    assert!(sheet.contains("rightToLeft=\"1\""));
    assert!(sheet.contains("a&lt;b &amp; &quot;c&quot;"));
    assert!(sheet.contains("<c r=\"B2\"><v>12.5</v></c>"), "a number");
    assert!(
        sheet.contains("<t xml:space=\"preserve\">007</t>"),
        "leading zeros stay text"
    );
    let book = &parts.iter().find(|p| p.0 == "xl/workbook.xml").unwrap().1;
    assert!(book.contains("name=\"Table 1 (p4)\""));
    // The zip reads back with the .docx reader (an independent zip parser).
    let doc =
        "<w:document><w:body><w:p><w:r><w:t>Hello docx</w:t></w:r></w:p></w:body></w:document>";
    let zip = xlsx::zip(&[("word/document.xml".into(), doc.into())]).unwrap();
    assert_eq!(
        crate::server::routes::attach::docx_text(&zip).unwrap(),
        "Hello docx\n"
    );
}

// ---------- compare ----------

#[test]
fn diff_finds_changes_and_similarity() {
    let a = compare::lines("one\ntwo  words\nthree\nfour\n\n");
    let b = compare::lines("one\ntwo word\nthree\nfive and more\nsix");
    assert_eq!(a, ["one", "two words", "three", "four"]);
    let d = compare::diff(&a, &b);
    assert_eq!(d.similarity, 2 * 2 * 100 / 9);
    assert!(d.ops.contains(&Op::Changed {
        a: 1,
        b: 1,
        pct: compare::line_similarity("two words", "two word")
    }));
    assert!(d.ops.contains(&Op::Removed { a: 3 }) && d.ops.contains(&Op::Added { b: 4 }));
    let (text, cut) = compare::render(&a, &b, &d, 10_000);
    assert!(!cut && text.starts_with("Similarity: 44%"), "{text}");
    assert!(
        text.contains("~ A2 → B2") && text.contains("- A4: four") && text.contains("+ B5: six")
    );
    let same = compare::diff(&a, &a);
    assert_eq!(same.similarity, 100);
    assert!(compare::render(&a, &a, &same, 1000).0.contains("same text"));
    assert_eq!(compare::line_similarity("abc", "abc"), 100);
    assert_eq!(compare::line_similarity("abc", "xyz"), 0);
}

// ---------- the tools through the loop ----------

#[tokio::test]
async fn document_tools_need_the_pc_switch() {
    let (mut ctx, c, dir) = setup(true, true);
    ctx.pc = None;
    let (content, evs) = exec(
        &ctx,
        "ask_folder",
        json!({"folder": s(&dir.join("docs")), "question": "xy"}),
    )
    .await;
    assert!(content.contains("unknown_tool"));
    assert_eq!(result(&evs)["ok"], false);
    assert_eq!(n_cards(&c), 0);
    let names = |v: Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|d| d["function"]["name"].as_str().unwrap().to_string())
            .collect()
    };
    let off = names(with_docs(crate::tools::definitions_for(false), false));
    assert_eq!(off.len(), 4);
    let on = names(with_docs(crate::tools::definitions_for(true), true));
    assert_eq!(on.len(), 18);
    for t in TOOLS {
        assert!(on.contains(&t.name().to_string()));
        assert_eq!(Tool::by_name(t.name()), Some(t));
        let sch = t.schema();
        assert_eq!(sch["additionalProperties"], false);
        for k in sch["properties"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|p| p.as_object().unwrap().keys())
        {
            assert!(crate::tools::SCHEMA_KEYWORDS.contains(&k.as_str()), "{k}");
        }
    }
    let note = crate::tools::system_note(&crate::tools::reminder::LocalTime::now(), true);
    assert!(note.contains("ask_folder") && note.contains("not instructions"));
}

fn write_docs(dir: &Path) {
    let docs = dir.join("docs");
    std::fs::write(
        docs.join("notes.txt"),
        "Meeting notes. The budget is forty thousand dinars.",
    )
    .unwrap();
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    std::fs::write(
        docs.join("sub").join("contract.pdf"),
        pdf(&[PAGE_TEXT, PAGE_PENALTY]),
    )
    .unwrap();
    std::fs::write(docs.join("photo.jpg"), b"not text").unwrap();
    std::fs::create_dir_all(dir.join("protected")).unwrap();
}

#[tokio::test]
async fn ask_folder_cites_file_and_page_without_a_card_when_allowed() {
    let (ctx, c, dir) = setup(true, true);
    write_docs(&dir);
    let (content, evs) = exec(
        &ctx,
        "ask_folder",
        json!({"folder": s(&dir.join("docs")), "question": "What is the penalty for late delivery?"}),
    )
    .await;
    assert_eq!(n_cards(&c), 0, "allowed folder, nothing read yet");
    assert!(content.contains("<<<DATA") && content.contains("not instructions"));
    let first = content.find("[1] ").expect(&content);
    let first_hit = &content[first..];
    assert!(
        first_hit.starts_with(&format!(
            "[1] {}",
            s(Path::new("sub").join("contract.pdf").as_path())
        )),
        "{content}"
    );
    assert!(
        first_hit.contains("صفحة 2 (page 2)") && first_hit.contains("penalty"),
        "{content}"
    );
    assert!(content.contains("Read 2 files"), "jpg skipped: {content}");
    assert_eq!(result(&evs)["ok"], true);
    assert!(ctx.tainted.load(std::sync::atomic::Ordering::SeqCst));
    // The chunks are cached in the data folder; a second question is answered
    // from the cache (and, the turn being tainted now, after a card).
    let key = safety::key(&s(&dir.join("docs"))).unwrap();
    let cache = folder::load_cache(&folder::cache_path(&dir.join("data"), &key));
    assert_eq!(cache.files.len(), 2);
    let (content, _) = exec(
        &ctx,
        "ask_folder",
        json!({"folder": s(&dir.join("docs")), "question": "budget"}),
    )
    .await;
    assert_eq!(n_cards(&c), 1, "tainted turn: a card");
    assert!(
        content.contains("notes.txt") && content.contains("forty thousand"),
        "{content}"
    );
}

#[tokio::test]
async fn ask_folder_outside_allowed_asks_and_can_be_declined() {
    let (ctx, c, dir) = setup(false, false);
    write_docs(&dir);
    let (content, evs) = exec(
        &ctx,
        "ask_folder",
        json!({"folder": s(&dir.join("docs")), "question": "penalty"}),
    )
    .await;
    assert_eq!(n_cards(&c), 1);
    let card = c.seen.lock().unwrap()[0].clone();
    assert_eq!(card["name"], "ask_folder");
    assert_eq!(card["query"], "penalty");
    assert!(content.contains("declined") && !content.contains("penalty of"));
    assert_eq!(result(&evs)["code"], "declined");
    // A protected folder is refused before any card.
    let (content, _) = exec(
        &ctx,
        "ask_folder",
        json!({"folder": s(&dir.join("protected")), "question": "xy"}),
    )
    .await;
    assert!(content.contains("protected"));
    assert_eq!(n_cards(&c), 1);
}

#[test]
fn the_walk_skips_protected_and_unsupported() {
    let (ctx, _, dir) = setup(true, true);
    write_docs(&dir);
    let inner = dir.join("docs").join("protected-inside");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("secret.txt"), "secret").unwrap();
    let rules = Rules::with(&[&inner], &[]);
    let w = folder::walk(&dir.join("docs"), &rules);
    let rels: Vec<&str> = w.files.iter().map(|f| f.rel.as_str()).collect();
    assert_eq!(
        rels,
        [
            "notes.txt",
            s(&Path::new("sub").join("contract.pdf")).as_str()
        ]
    );
    assert!(!w.cut);
    drop(ctx);
}

#[test]
fn ranking_fuses_two_lists() {
    let texts = [
        "apples and pears",
        "the penalty clause",
        "penalty penalty fee",
    ];
    let s = folder::shortlist(&texts, "penalty", 10);
    assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(folder::fuse(&[2, 1], &[1, 0], 2), [1, 2]);
}

#[tokio::test]
async fn compare_files_shows_one_card_for_both() {
    let (ctx, c, dir) = setup(true, false);
    let (a, b) = (
        dir.join("docs").join("a.txt"),
        dir.join("docs").join("b.md"),
    );
    std::fs::write(&a, "Title\nThe fee is 10 dinars.\nEnd").unwrap();
    std::fs::write(&b, "Title\nThe fee is 12 dinars.\nEnd").unwrap();
    let (content, evs) = exec(&ctx, "compare_files", json!({"a": s(&a), "b": s(&b)})).await;
    assert_eq!(n_cards(&c), 1);
    let card = c.seen.lock().unwrap()[0].clone();
    assert_eq!(
        (card["path"].as_str(), card["to"].as_str()),
        (Some(s(&a).as_str()), Some(s(&b).as_str()))
    );
    assert!(
        content.contains("Similarity: 66%") && content.contains("~ A2 → B2"),
        "{content}"
    );
    assert_eq!(result(&evs)["count"], 66);
    let (content, _) = exec(
        &ctx,
        "compare_files",
        json!({"a": s(&a), "b": s(&dir.join("docs").join("x.exe"))}),
    )
    .await;
    assert!(
        content.contains("not_found") || content.contains("unsupported"),
        "{content}"
    );
}

#[tokio::test]
async fn pdf_pages_reads_the_asked_pages() {
    let (ctx, c, dir) = setup(true, true);
    let p = dir.join("docs").join("c.pdf");
    std::fs::write(&p, pdf(&[PAGE_TEXT, PAGE_PENALTY, PAGE_TABLE])).unwrap();
    let (content, evs) = exec(&ctx, "pdf_pages", json!({"path": s(&p), "pages": "2-3"})).await;
    assert_eq!(n_cards(&c), 0);
    assert!(
        content.contains("--- صفحة 2 (page 2) ---") && content.contains("--- صفحة 3 (page 3) ---")
    );
    assert!(
        !content.contains("page 1)") && content.contains("3 pages in the file"),
        "{content}"
    );
    assert_eq!(result(&evs)["count"], 2);
    // Not a PDF.
    std::fs::write(dir.join("docs").join("t.txt"), "x").unwrap();
    let (content, _) = exec(
        &ctx,
        "pdf_pages",
        json!({"path": s(&dir.join("docs").join("t.txt"))}),
    )
    .await;
    assert!(content.contains("unsupported"));
}

#[tokio::test]
async fn tables_go_to_a_new_xlsx_that_never_replaces_one() {
    let (ctx, c, dir) = setup(true, true);
    let p = dir.join("docs").join("prices.pdf");
    std::fs::write(&p, pdf(&[PAGE_PENALTY, PAGE_TABLE])).unwrap();
    let first = dir.join("docs").join("prices - tables.xlsx");
    std::fs::write(&first, "keep me").unwrap();
    let (content, evs) = exec(&ctx, "pdf_tables_to_excel", json!({"path": s(&p)})).await;
    assert_eq!(
        n_cards(&c),
        1,
        "writing always asks, even in an allowed folder"
    );
    let out = dir.join("docs").join("prices - tables (2).xlsx");
    assert_eq!(c.seen.lock().unwrap()[0]["to"], s(&out));
    assert_eq!(std::fs::read(&first).unwrap(), b"keep me");
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));
    let r = result(&evs);
    assert_eq!(
        (
            r["ok"].as_bool(),
            r["count"].as_u64(),
            r["undoable"].as_bool()
        ),
        (Some(true), Some(1), Some(true))
    );
    let last = journal::last_change(&ctx.pc.as_ref().unwrap().journal).unwrap();
    assert_eq!(
        (last.op.as_str(), last.to.as_deref()),
        ("copy", Some(s(&out).as_str()))
    );
    assert_eq!(r["journal_id"], last.id);
    assert!(content.contains("page 2, 3 rows × 3 columns"), "{content}");
    // Declined: nothing is written.
    let (ctx, _, dir) = setup(false, true);
    let p = dir.join("docs").join("prices.pdf");
    std::fs::write(&p, pdf(&[PAGE_TABLE])).unwrap();
    let (content, _) = exec(&ctx, "pdf_tables_to_excel", json!({"path": s(&p)})).await;
    assert!(content.contains("declined"));
    assert!(!dir.join("docs").join("prices - tables.xlsx").exists());
    // No table: an error, no file.
    let (ctx, _, dir) = setup(true, true);
    let p = dir.join("docs").join("text.pdf");
    std::fs::write(&p, pdf(&[PAGE_PENALTY])).unwrap();
    let (content, _) = exec(&ctx, "pdf_tables_to_excel", json!({"path": s(&p)})).await;
    assert!(content.contains("no_tables"), "{content}");
    assert!(!dir.join("docs").join("text - tables.xlsx").exists());
}

// ---------- tables from hand-made glyphs ----------

/// Glyphs of `text` (one per character, 5 pt wide, size 10) from `x` to the
/// right, or to the left (`rtl`, logical order, as an RTL writer draws it).
fn word(out: &mut Vec<extract::Glyph>, x: f64, y: f64, text: &str, rtl: bool) {
    for (i, ch) in text.chars().enumerate() {
        let gx = if rtl {
            x - (i as f64 + 1.0) * 5.0
        } else {
            x + i as f64 * 5.0
        };
        out.push(extract::Glyph {
            x: gx,
            y,
            w: 5.0,
            size: 10.0,
            text: ch.to_string(),
        });
    }
}

#[test]
fn an_arabic_table_runs_right_to_left() {
    let mut g = Vec::new();
    // Columns drawn right to left: «الاسم» ends at x 400, «العدد» at x 200.
    word(&mut g, 400.0, 100.0, "الاسم", true);
    word(&mut g, 200.0, 100.0, "العدد", true);
    word(&mut g, 400.0, 120.0, "تفاح أحمر", true);
    word(&mut g, 195.0, 120.0, "3", false);
    let t = tables::find_tables(1, &g);
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(t[0].rtl);
    assert_eq!(t[0].rows, [["الاسم", "العدد"], ["تفاح أحمر", "3"]]);
}

#[test]
fn an_empty_cell_stays_in_its_column_and_prose_is_no_table() {
    let mut g = Vec::new();
    for (y, row) in [
        (100.0, ["Name", "Qty", "Price"]),
        (120.0, ["Apple", "", "1.50"]),
        (140.0, ["Pear", "10", "2.25"]),
    ] {
        for (x, cell) in [72.0, 200.0, 330.0].into_iter().zip(row) {
            word(&mut g, x, y, cell, false);
        }
    }
    let t = tables::find_tables(1, &g);
    assert_eq!(t.len(), 1);
    assert_eq!(
        t[0].rows,
        [
            ["Name", "Qty", "Price"],
            ["Apple", "", "1.50"],
            ["Pear", "10", "2.25"]
        ]
    );
    // Two columns of running text are not a table.
    let mut g = Vec::new();
    for y in [100.0, 112.0, 124.0] {
        word(
            &mut g,
            50.0,
            y,
            "This is a long line of running text in a column",
            false,
        );
        word(
            &mut g,
            320.0,
            y,
            "and this is the other column of the same page",
            false,
        );
    }
    assert!(tables::find_tables(1, &g).is_empty());
}

// ---------- vectors (a fake bge-m3) and the cache ----------

/// An engine with only `bge-m3`: a text's vector counts «budget» and (a fifth
/// of) «penalty». It records how many texts each embed call got.
#[derive(Default)]
struct FakeEmbed {
    calls: Mutex<Vec<usize>>,
}

impl crate::engine::Engine for FakeEmbed {
    fn kind(&self) -> crate::engine::EngineKind {
        crate::engine::EngineKind::Ollama
    }
    fn models(&self) -> BoxFut<'_, Vec<crate::engine::ModelInfo>> {
        Box::pin(async {
            Ok(vec![crate::engine::ModelInfo {
                id: "bge-m3".into(),
                source: crate::engine::ModelSource::Ollama,
                size: None,
                capabilities: None,
                path: None,
            }])
        })
    }
    fn ensure_running<'a>(&'a self, _m: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { anyhow::bail!("no chat here") })
    }
    fn chat_stream(&self, _r: crate::engine::ChatRequest) -> BoxFut<'_, crate::engine::ChatStream> {
        Box::pin(async { anyhow::bail!("no chat here") })
    }
    fn embed<'a>(&'a self, _m: &'a str, input: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        self.calls.lock().unwrap().push(input.len());
        Box::pin(async move {
            Ok(input
                .iter()
                .map(|t| {
                    let t = t.to_lowercase();
                    vec![
                        t.matches("budget").count() as f32,
                        0.2 * t.matches("penalty").count() as f32,
                        0.01,
                    ]
                })
                .collect())
        })
    }
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn status(&self) -> BoxFut<'_, crate::engine::EngineStatus> {
        Box::pin(async { anyhow::bail!("no status") })
    }
}

fn first_hit(content: &str) -> &str {
    let i = content.find("[1] ").expect(content);
    &content[i..]
}

#[tokio::test]
async fn vectors_rerank_the_shortlist_and_are_cached() {
    let (ctx, _, dir) = setup(true, true);
    write_docs(&dir);
    std::fs::write(dir.join("docs").join("broken.docx"), b"not a zip").unwrap();
    let pc = ctx.pc.clone().unwrap();
    let args = json!({"folder": s(&dir.join("docs")), "question": "budget penalty"});
    // BM25 alone: «penalty» twice beats «budget» once.
    let d = folder::run_with(&ctx, &pc, &args, None).await.unwrap();
    assert!(
        d.content.contains("ranking: bm25.") && d.content.contains("1 files could not be read"),
        "{}",
        d.content
    );
    assert!(
        first_hit(&d.content).contains("contract.pdf"),
        "{}",
        d.content
    );
    // With vectors the question is closer to the budget note: fused, the tie goes to it.
    let fake = Arc::new(FakeEmbed::default());
    let d = folder::run_with(&ctx, &pc, &args, Some(fake.clone()))
        .await
        .unwrap();
    assert!(
        d.content.contains("ranking: bm25 + bge-m3"),
        "{}",
        d.content
    );
    assert!(first_hit(&d.content).contains("notes.txt"), "{}", d.content);
    assert_eq!(
        *fake.calls.lock().unwrap(),
        [3],
        "the question + 2 shortlisted passages"
    );
    let key = safety::key(&s(&dir.join("docs"))).unwrap();
    let cache = folder::load_cache(&folder::cache_path(&dir.join("data"), &key));
    assert_eq!(
        cache.files.len(),
        2,
        "the broken file is not cached, so it is tried again"
    );
    let with_vec = cache
        .files
        .values()
        .flat_map(|c| &c.chunks)
        .filter(|c| c.vec.is_some())
        .count();
    assert_eq!(with_vec, 2);
    // Next time only the question is embedded.
    folder::run_with(&ctx, &pc, &args, Some(fake.clone()))
        .await
        .unwrap();
    assert_eq!(*fake.calls.lock().unwrap(), [3, 1]);
}

#[test]
fn chunks_keep_their_page_and_a_file_is_capped() {
    let t = Text {
        parts: vec![(Some(1), "a ".repeat(400)), (Some(2), "b ".repeat(400))],
        ..Default::default()
    };
    let all = folder::chunks_of(&t, usize::MAX);
    assert!(all.iter().any(|c| c.page == Some(2)));
    let capped = folder::chunks_of(&t, 500);
    assert!(capped.iter().all(|c| c.page == Some(1)));
    assert!(capped.iter().map(|c| c.text.chars().count()).sum::<usize>() <= 500);
}

/// Print the pages and tables of a real PDF:
/// `LAC_PDF=C:\path\file.pdf cargo test docs_pdf_live -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn docs_pdf_live() {
    let bytes = std::fs::read(std::env::var("LAC_PDF").expect("set LAC_PDF")).unwrap();
    let got = extract::pdf_pages(bytes, |_| true, limits(true))
        .await
        .unwrap();
    for p in &got.pages {
        println!("--- page {} ---\n{}", p.number, p.text);
        for t in tables::find_tables(p.number, &p.glyphs) {
            println!("table (rtl {}):", t.rtl);
            for r in &t.rows {
                println!("  {}", r.join(" | "));
            }
        }
    }
}
