//! Writing tools tests: the Office files are valid zips with the expected parts
//! and right-to-left flags for Arabic, arguments are checked, files are never
//! replaced, the journal undo removes a new file, and `translate_file` with a
//! fake model. Everything happens in temp folders (test rules); the undo test
//! puts one tiny test file in the Recycle Bin.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

use super::ooxml::{self, Cell};
use super::translate::{self, Piece};
use super::*;
use crate::engine::{
    BoxFut, ChatEvent, ChatRequest, ChatStream, EngineKind, EngineStatus, ModelInfo,
};
use crate::tools::instafind::Hit;
use crate::tools::pc::safety::Rules;
use crate::tools::{Confirm, Search, validate};

fn parts(bytes: &[u8]) -> Vec<(String, String)> {
    zip::read(bytes)
        .unwrap()
        .into_iter()
        .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
        .collect()
}

fn part<'a>(p: &'a [(String, String)], name: &str) -> &'a str {
    &p.iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("missing part {name}"))
        .1
}

/// Every part is well-formed enough: one root, tags balanced (a light check).
fn balanced(xml: &str) -> bool {
    let mut stack: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let gt = rest[lt..].find('>').unwrap() + lt;
        let tag = &rest[lt + 1..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
            continue;
        }
        let name = tag.split([' ', '\t', '\n']).next().unwrap();
        if let Some(close) = name.strip_prefix('/') {
            if stack.pop().as_deref() != Some(close) {
                return false;
            }
        } else {
            stack.push(name.to_string());
        }
    }
    stack.is_empty()
}

fn all_balanced(p: &[(String, String)]) {
    for (n, x) in p {
        assert!(balanced(x), "{n} is not balanced:\n{x}");
    }
}

// ---------- files ----------

#[test]
fn zip_round_trip() {
    let files = vec![
        ("a.xml".to_string(), b"<a/>".to_vec()),
        ("dir/ب.txt".to_string(), "عربي".repeat(100).into_bytes()),
    ];
    let z = zip::write(&files).unwrap();
    assert_eq!(zip::read(&z).unwrap(), files);
    assert!(zip::read(b"not a zip").is_err());
}

#[test]
fn docx_has_its_parts_and_arabic_is_right_to_left() {
    let md = "# مقدمة\n\nهذا **نص** مهم & <مختصر>.\n\n- بند أول\n- second item\n\n1. واحد\n\n\
              | الاسم | العدد |\n|---|---|\n| أحمد | 3 |\n\n```\nlet x = 1;\n```\n\nEnglish paragraph.";
    let p = parts(&ooxml::docx("تقرير", md).unwrap());
    all_balanced(&p);
    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "docProps/core.xml",
        "word/_rels/document.xml.rels",
        "word/document.xml",
        "word/styles.xml",
    ] {
        part(&p, name);
    }
    let doc = part(&p, "word/document.xml");
    assert!(doc.contains(r#"<w:pStyle w:val="Title"/><w:bidi/>"#));
    assert!(doc.contains(r#"<w:pStyle w:val="Heading1"/><w:bidi/>"#));
    assert!(doc.contains("<w:rtl/>"));
    assert!(doc.contains("<w:b/><w:bCs/><w:rtl/>"));
    assert!(doc.contains("&amp; &lt;مختصر&gt;"));
    assert!(doc.contains("<w:bidiVisual/>"));
    assert!(doc.contains("<w:tbl>"));
    // English paragraphs and code stay left to right.
    assert!(
        doc.contains(r#"<w:p><w:r><w:t xml:space="preserve">English paragraph.</w:t></w:r></w:p>"#)
    );
    assert!(doc.contains(r#"<w:pStyle w:val="Code"/></w:pPr>"#));
    let styles = part(&p, "word/styles.xml");
    assert!(styles.contains(r#"w:cs="Arial""#) && styles.contains(r#"w:bidi="ar-SA""#));
    assert!(part(&p, "[Content_Types].xml").contains("wordprocessingml.document.main+xml"));
    assert!(part(&p, "docProps/core.xml").contains("<dc:title>تقرير</dc:title>"));
}

#[test]
fn markdown_blocks_and_inline_marks() {
    let b = ooxml::blocks("## عنوان\nسطر\nتابع\n\n* a\n3. b\n> قول");
    assert!(matches!(&b[0], ooxml::Block::Heading(2, _)));
    assert!(matches!(&b[1], ooxml::Block::Para(s) if s[0].text == "سطر تابع"));
    assert!(matches!(&b[2], ooxml::Block::Item(m, _) if m == "•"));
    assert!(matches!(&b[3], ooxml::Block::Item(m, _) if m == "3."));
    assert!(matches!(&b[4], ooxml::Block::Quote(_)));
    let s = ooxml::inline("a **b** *c* `d` file_name 5 * 3");
    assert_eq!(
        s.iter()
            .map(|x| (x.text.as_str(), x.bold, x.italic, x.code))
            .collect::<Vec<_>>(),
        [
            ("a ", false, false, false),
            ("b", true, false, false),
            (" ", false, false, false),
            ("c", false, true, false),
            (" ", false, false, false),
            ("d", false, false, true),
            (" file_name 5 * 3", false, false, false),
        ]
    );
}

#[test]
fn control_characters_are_dropped_from_xml() {
    assert_eq!(ooxml::esc("a\u{1}b\u{7}\t\"<"), "ab\t&quot;&lt;");
}

#[test]
fn xlsx_has_its_parts_and_an_arabic_sheet_is_right_to_left() {
    let sheets = sheets(&json!([
        {"name": "المبيعات", "rows": [["المنتج", "العدد"], ["تفاح", 3], ["موز", "12.5"], ["هاتف", "07701234567"], [true, null]]},
        {"name": "Data/2026?", "rows": [["a", 1]]},
        {"name": "data2026", "rows": []}
    ]))
    .unwrap();
    assert_eq!(sheets[1].name, "Data2026");
    assert_eq!(sheets[2].name, "data2026 (2)");
    assert_eq!(sheets[0].rows[2][1], Cell::Number(12.5));
    assert_eq!(sheets[0].rows[3][1], Cell::Text("07701234567".into()));
    let p = parts(&ooxml::xlsx("Report", &sheets).unwrap());
    all_balanced(&p);
    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/sheet2.xml",
        "xl/worksheets/sheet3.xml",
    ] {
        part(&p, name);
    }
    let s1 = part(&p, "xl/worksheets/sheet1.xml");
    assert!(s1.contains(r#"rightToLeft="1""#));
    assert!(s1.contains(r#"<c r="B2"><v>3</v></c>"#));
    assert!(s1.contains(r#"<c r="A1" t="inlineStr" s="1">"#));
    assert!(s1.contains(r#"<c r="A5" t="b"><v>1</v></c>"#));
    assert!(!part(&p, "xl/worksheets/sheet2.xml").contains("rightToLeft"));
    assert!(
        part(&p, "xl/workbook.xml").contains(r#"<sheet name="المبيعات" sheetId="1" r:id="rId1"/>"#)
    );
    assert!(part(&p, "xl/_rels/workbook.xml.rels").contains(r#"Id="rId4""#));
    assert!(part(&p, "xl/styles.xml").contains(r#"<name val="Arial"/>"#));
    assert_eq!(ooxml::col_name(0), "A");
    assert_eq!(ooxml::col_name(27), "AB");
    assert_eq!(ooxml::col_name(701), "ZZ");
}

#[test]
fn bad_sheets_and_slides_are_refused() {
    assert!(sheets(&json!([])).is_err());
    assert!(sheets(&json!([{"name": "a"}])).is_err());
    assert!(sheets(&json!([{"name": "a", "rows": [1]}])).is_err());
    assert!(sheets(&json!([{"name": "a", "rows": [[{"x": 1}]]}])).is_err());
    assert!(sheets(&json!([{"name": "a", "rows": [], "extra": 1}])).is_err());
    let wide: Vec<Value> = (0..=MAX_COLS).map(|i| json!(i)).collect();
    assert!(sheets(&json!([{"name": "a", "rows": [wide]}])).is_err());
    assert!(slides(&json!([])).is_err());
    assert!(slides(&json!([{}])).is_err());
    assert!(slides(&json!([{"title": "t", "bullets": "x"}])).is_err());
    let many: Vec<&str> = vec!["b"; MAX_BULLETS + 1];
    assert!(slides(&json!([{"title": "t", "bullets": many}])).is_err());
    assert!(slides(&json!([{"title": "t", "bullets": ["a", "b"]}])).is_ok());
}

#[test]
fn pptx_has_its_parts_and_arabic_paragraphs_are_right_to_left() {
    let sl = slides(&json!([
        {"title": "خطة العمل", "bullets": ["الهدف الأول", "Second goal"]},
        {"title": "Summary"}
    ]))
    .unwrap();
    let p = parts(&ooxml::pptx("خطة", &sl).unwrap());
    all_balanced(&p);
    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "ppt/presentation.xml",
        "ppt/_rels/presentation.xml.rels",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        "ppt/theme/theme1.xml",
        "ppt/slides/slide1.xml",
        "ppt/slides/_rels/slide1.xml.rels",
        "ppt/slides/slide2.xml",
        "ppt/presProps.xml",
    ] {
        part(&p, name);
    }
    let s1 = part(&p, "ppt/slides/slide1.xml");
    assert!(s1.contains(r#"<a:pPr rtl="1" algn="r">"#));
    assert!(s1.contains(r#"<a:buChar char="•"/>"#));
    assert!(s1.contains(r#"<a:cs typeface="Arial"/>"#));
    assert!(s1.contains(r#"<a:pPr algn="l" marL="342900""#));
    assert!(!part(&p, "ppt/slides/slide2.xml").contains("rtl=\"1\""));
    let pres = part(&p, "ppt/presentation.xml");
    assert!(pres.contains(r#"rtl="1""#) && pres.contains(r#"<p:sldId id="257" r:id="rId3"/>"#));
    let rels = part(&p, "ppt/_rels/presentation.xml.rels");
    for id in ["rId1", "rId2", "rId3", "rId4", "rId5", "rId6", "rId7"] {
        assert!(rels.contains(&format!(r#"Id="{id}""#)), "{id}");
    }
}

#[test]
fn schemas_use_only_checked_keywords() {
    for t in Tool::WRITE {
        let s = t.schema();
        assert_eq!(s["additionalProperties"], false);
        // validate() debug-asserts on keywords it does not check.
        let _ = validate(&s, &json!({}));
        let _ = validate(
            &s,
            &json!({"path": "C:\\a.docx", "title": "t", "markdown": "m",
                                     "sheets": [], "slides": [], "to": "ar"}),
        );
        assert!(!t.description().is_empty());
        assert_eq!(Tool::by_name(t.name()), Some(t));
        assert!(t.is_write() && !t.is_pc());
    }
    let names: Vec<String> = crate::tools::turn_definitions(true)
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["function"]["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names.len(), 18);
    assert!(names.contains(&"create_docx".to_string()));
    assert_eq!(
        crate::tools::turn_definitions(false)
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

// ---------- the tools in a temp folder ----------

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

fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("lemon-write-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    crate::tools::pc::safety::canonical(&d).unwrap()
}

fn setup(answer: bool) -> (Ctx, Arc<Cards>, PathBuf) {
    let dir = temp_dir();
    let prot = dir.join("protected");
    std::fs::create_dir(&prot).unwrap();
    let cards = Arc::new(Cards {
        answer,
        seen: Mutex::new(Vec::new()),
    });
    let ctx = Ctx {
        conversation_id: "write-test".into(),
        search: Arc::new(NoSearch),
        confirm: cards.clone(),
        reminders_dir: dir.join("Lemon").join("Reminders"),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: Some(Pc {
            rules: Rules::with(&[&prot], &[]),
            allowed: Vec::new(),
            journal: dir.join("journal").join(journal::FILE_NAME),
        }),
    };
    (ctx, cards, dir)
}

async fn call(ctx: &Ctx, tool: Tool, args: Value, llm: Option<&Llm>) -> Result<Done, ToolError> {
    validate(&tool.schema(), &args).map_err(|m| ToolError::new("bad_arguments", m))?;
    run(tool, ctx, ctx.pc.as_ref().unwrap(), llm, &args).await
}

trait Fails {
    fn fails(self) -> ToolError;
}

impl Fails for Result<Done, ToolError> {
    fn fails(self) -> ToolError {
        match self {
            Err(e) => e,
            Ok(d) => panic!("expected an error, got {}", d.content),
        }
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[tokio::test]
async fn create_docx_saves_in_the_default_folder_and_never_overwrites() {
    let (ctx, cards, dir) = setup(true);
    let nul = call(
        &ctx,
        Tool::CreateDocx,
        json!({"title": "nul", "markdown": "x"}),
        None,
    )
    .await
    .unwrap();
    assert!(nul.ui["path"].as_str().unwrap().ends_with("document.docx"));
    cards.seen.lock().unwrap().clear();
    let args = json!({"title": "رسالة رسمية", "markdown": "السلام عليكم"});
    let a = call(&ctx, Tool::CreateDocx, args.clone(), None)
        .await
        .unwrap();
    let b = call(&ctx, Tool::CreateDocx, args, None).await.unwrap();
    let writing = dir.join("Lemon").join("Writing");
    let first = writing.join("رسالة-رسمية.docx");
    let second = writing.join("رسالة-رسمية-2.docx");
    assert_eq!(a.ui["path"], s(&first));
    assert_eq!(b.ui["path"], s(&second));
    assert!(first.is_file() && second.is_file());
    assert!(zip::read(&std::fs::read(&first).unwrap()).is_ok());
    let seen = cards.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0]["name"], "create_docx");
    assert_eq!(seen[0]["path"], s(&first));
    assert!(a.content.contains("open_path"));
}

#[tokio::test]
async fn a_given_path_must_be_new_with_the_right_extension_and_not_protected() {
    let (ctx, cards, dir) = setup(true);
    let taken = dir.join("taken.xlsx");
    std::fs::write(&taken, b"keep me").unwrap();
    let sheets = json!([{"name": "S", "rows": [["a"]]}]);
    let e = call(
        &ctx,
        Tool::CreateXlsx,
        json!({"sheets": sheets, "path": s(&taken)}),
        None,
    )
    .await
    .fails();
    assert_eq!(e.code, "exists");
    assert_eq!(std::fs::read(&taken).unwrap(), b"keep me");
    let e = call(
        &ctx,
        Tool::CreateXlsx,
        json!({"sheets": sheets, "path": s(&dir.join("x.docx"))}),
        None,
    )
    .await
    .fails();
    assert_eq!(e.code, "bad_arguments");
    let e = call(
        &ctx,
        Tool::CreateXlsx,
        json!({"sheets": sheets, "path": s(&dir.join("protected").join("x.xlsx"))}),
        None,
    )
    .await
    .fails();
    assert_eq!(e.code, "protected");
    assert_eq!(
        cards.seen.lock().unwrap().len(),
        0,
        "no card for a refused call"
    );
    let ok = call(
        &ctx,
        Tool::CreateXlsx,
        json!({"sheets": sheets, "path": s(&dir.join("new.xlsx"))}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(ok.ui["path"], s(&dir.join("new.xlsx")));
}

#[tokio::test]
async fn a_declined_card_writes_nothing() {
    let (ctx, cards, dir) = setup(false);
    let e = call(
        &ctx,
        Tool::CreatePptx,
        json!({"slides": [{"title": "t"}]}),
        None,
    )
    .await
    .fails();
    assert_eq!(e.code, "declined");
    assert_eq!(cards.seen.lock().unwrap().len(), 1);
    assert!(!dir.join("Lemon").join("Writing").exists());
}

#[tokio::test]
async fn undo_moves_the_new_file_to_the_recycle_bin() {
    let (ctx, _, _) = setup(true);
    let pc = ctx.pc.as_ref().unwrap();
    let d = call(
        &ctx,
        Tool::CreatePptx,
        json!({"slides": [{"title": "Undo me", "bullets": ["x"]}]}),
        None,
    )
    .await
    .unwrap();
    let path = PathBuf::from(d.ui["path"].as_str().unwrap());
    let last = journal::last_change(&pc.journal).unwrap();
    assert_eq!(d.ui["journal_id"], last.id);
    assert_eq!(
        (last.op.as_str(), last.to.as_deref()),
        ("copy", Some(s(&path).as_str()))
    );
    journal::undo(&pc.journal, &pc.rules, &last).unwrap();
    assert!(!path.exists());
}

// ---------- translate_file ----------

/// A fake model: "hello" → "مرحبا", "world" → "العالم" in the user message.
struct Fake {
    seen: Mutex<Vec<ChatRequest>>,
}

impl Engine for Fake {
    fn kind(&self) -> EngineKind {
        EngineKind::Llama
    }
    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn ensure_running<'a>(&'a self, _model: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream> {
        let user = req.messages[1]["content"].as_str().unwrap().to_string();
        self.seen.lock().unwrap().push(req);
        let out = user.replace("hello", "مرحبا").replace("world", "العالم");
        let evs = vec![
            Ok(ChatEvent::Content { text: out }),
            Ok(ChatEvent::Done {
                finish_reason: None,
                usage: None,
                timings: None,
            }),
        ];
        Box::pin(async move { Ok(stream::iter(evs).boxed()) })
    }
    fn embed<'a>(&'a self, _m: &'a str, _i: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async { Ok(EngineStatus::default()) })
    }
}

fn fake() -> (Llm, Arc<Fake>) {
    let f = Arc::new(Fake {
        seen: Mutex::new(Vec::new()),
    });
    (
        Llm {
            engine: f.clone(),
            model: "m".into(),
        },
        f,
    )
}

#[test]
fn text_pieces_keep_code_and_join_back() {
    let src = "# hello\n\nworld\n\n```\nhello code\n```\nafter\n";
    let p = translate::pieces(src);
    let joined: String = p
        .iter()
        .map(|x| match x {
            Piece::Keep(s) | Piece::Translate(s) => s.as_str(),
        })
        .collect();
    assert_eq!(joined, src);
    assert!(p.contains(&Piece::Keep("```\nhello code\n```\n".into())));
    let long = "word ".repeat(1000);
    assert!(translate::pieces(&long).len() == 1);
    let paras = format!(
        "{}\n\n{}\n\n{}",
        "a".repeat(900),
        "b".repeat(900),
        "c".repeat(900)
    );
    assert!(
        translate::pieces(&paras)
            .iter()
            .filter(|x| matches!(x, Piece::Translate(_)))
            .count()
            >= 2
    );
}

#[test]
fn replies_are_cleaned_and_batches_split() {
    assert_eq!(
        translate::clean_reply("<think>x</think>\n مرحبا ", "hello"),
        "مرحبا"
    );
    assert_eq!(translate::clean_reply("```", "hello"), "```");
    assert_eq!(
        translate::clean_reply("```markdown\nمرحبا\n```", "hello"),
        "مرحبا"
    );
    assert_eq!(
        translate::split_batch("ok:\n[[1]] أ\n\n[[2]] ب [[x]]", 2),
        Some(vec!["أ".to_string(), "ب [[x]]".to_string()])
    );
    assert_eq!(translate::split_batch("[[1]] أ", 2), None);
}

#[test]
fn docx_paragraph_runs_are_replaced_in_the_first_run() {
    let xml = r#"<w:body><w:p><w:pPr/><w:r><w:rPr><w:b/></w:rPr><w:t>hel</w:t></w:r><w:r><w:t xml:space="preserve">lo &amp;</w:t></w:r></w:p><w:p><w:r><w:t>2026</w:t></w:r></w:p><w:p/></w:body>"#;
    let p = translate::paragraphs(xml);
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].text, "hello &");
    let out = translate::apply(xml, &p, &[Some("مرحبا & <".into()), None]);
    assert_eq!(
        out,
        r#"<w:body><w:p><w:pPr/><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">مرحبا &amp; &lt;</w:t></w:r><w:r><w:t xml:space="preserve"></w:t></w:r></w:p><w:p><w:r><w:t>2026</w:t></w:r></w:p><w:p/></w:body>"#
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn translate_md_writes_a_new_file_next_to_it() {
    let (ctx, cards, dir) = setup(true);
    let (llm, f) = fake();
    let src = dir.join("notes.md");
    std::fs::write(&src, "\u{feff}# hello\n\nworld\n\n```\nhello\n```\n").unwrap();
    let d = call(
        &ctx,
        Tool::TranslateFile,
        json!({"path": s(&src), "to": "ar"}),
        Some(&llm),
    )
    .await
    .unwrap();
    let out = dir.join("notes.ar.md");
    assert_eq!(d.ui["path"], s(&out));
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "# مرحبا\n\nالعالم\n\n```\nhello\n```\n"
    );
    assert_eq!(cards.seen.lock().unwrap()[0]["to"], s(&out));
    let seen = f.seen.lock().unwrap();
    assert!(seen.iter().all(|r| r.tools.is_none()));
    assert!(
        seen[0].messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("Arabic")
    );
    // The model gets no text of the file back in the tool result.
    assert!(!d.content.contains("العالم"));
    drop(seen);
    // Again: a new name, the first translation is kept.
    let d2 = call(
        &ctx,
        Tool::TranslateFile,
        json!({"path": s(&src), "to": "ar"}),
        Some(&llm),
    )
    .await
    .unwrap();
    assert_eq!(d2.ui["path"], s(&dir.join("notes.ar-2.md")));
}

#[tokio::test]
async fn translate_docx_keeps_the_other_parts() {
    let (ctx, _, dir) = setup(true);
    let (llm, _) = fake();
    let src = dir.join("letter.docx");
    let docx = ooxml::docx("hello", "hello world\n\nworld").unwrap();
    std::fs::write(&src, &docx).unwrap();
    let d = call(
        &ctx,
        Tool::TranslateFile,
        json!({"path": s(&src), "to": "ar"}),
        Some(&llm),
    )
    .await
    .unwrap();
    let out = PathBuf::from(d.ui["path"].as_str().unwrap());
    assert_eq!(out, dir.join("letter.ar.docx"));
    let before = parts(&docx);
    let after = parts(&std::fs::read(&out).unwrap());
    all_balanced(&after);
    assert_eq!(before.len(), after.len());
    assert_eq!(
        part(&before, "word/styles.xml"),
        part(&after, "word/styles.xml")
    );
    let doc = part(&after, "word/document.xml");
    assert!(doc.contains("مرحبا العالم") && !doc.contains("hello"));
}

#[tokio::test]
async fn translate_refuses_other_types_and_needs_the_model() {
    let (ctx, cards, dir) = setup(true);
    let (llm, _) = fake();
    let pdf = dir.join("a.pdf");
    std::fs::write(&pdf, b"%PDF").unwrap();
    let e = call(
        &ctx,
        Tool::TranslateFile,
        json!({"path": s(&pdf), "to": "en"}),
        Some(&llm),
    )
    .await
    .fails();
    assert_eq!(e.code, "unsupported");
    let txt = dir.join("a.txt");
    std::fs::write(&txt, b"hello").unwrap();
    let e = call(
        &ctx,
        Tool::TranslateFile,
        json!({"path": s(&txt), "to": "en"}),
        None,
    )
    .await
    .fails();
    assert_eq!(e.code, "unknown_tool");
    assert_eq!(cards.seen.lock().unwrap().len(), 0);
}

/// Writes one sample of each file to `LEMON_WRITE_SAMPLES` (a folder) to open
/// by hand: `cargo test write_samples -- --ignored`.
#[test]
#[ignore]
fn write_samples() {
    let Some(dir) = std::env::var_os("LEMON_WRITE_SAMPLES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let md = "# مقدمة\n\nهذا **نص** مهم مع *English words* داخله.\n\n- بند أول\n- بند ثاني\n\n\
              | الاسم | العدد |\n|---|---|\n| أحمد | 3 |\n\n## English section\n\nPlain text.";
    std::fs::write(
        dir.join("sample.docx"),
        ooxml::docx("تقرير تجريبي", md).unwrap(),
    )
    .unwrap();
    let sh = sheets(
        &json!([{"name": "المبيعات", "rows": [["المنتج", "العدد"], ["تفاح", 3]]},
                            {"name": "Data", "rows": [["a", 1.5], [true, null]]}]),
    )
    .unwrap();
    std::fs::write(dir.join("sample.xlsx"), ooxml::xlsx("Sample", &sh).unwrap()).unwrap();
    let sl = slides(
        &json!([{"title": "خطة العمل", "bullets": ["الهدف الأول", "Second goal"]},
                            {"title": "Summary", "bullets": ["One"]}]),
    )
    .unwrap();
    std::fs::write(dir.join("sample.pptx"), ooxml::pptx("خطة", &sl).unwrap()).unwrap();
}

// ---------- from_reply ----------

#[test]
fn reply_source_prefers_a_document_written_this_round() {
    let long = "# تقرير\n\n".to_string() + &"سطر من التقرير. ".repeat(20);
    let history = vec![
        json!({"role": "user", "content": "اكتب تقريراً"}),
        json!({"role": "assistant", "content": "  النسخة السابقة  "}),
        json!({"role": "user", "content": "احفظه كملف وورد"}),
    ];
    // Same round: a long text before the call is the document.
    assert_eq!(reply_source(&long, &history).as_deref(), Some(long.trim()));
    // A short preface: the previous reply is the document.
    assert_eq!(
        reply_source("سأحفظه الآن.", &history).as_deref(),
        Some("النسخة السابقة")
    );
    assert_eq!(
        reply_source("", &history).as_deref(),
        Some("النسخة السابقة")
    );
    // Nothing earlier: the short text is all there is.
    assert_eq!(
        reply_source("نص قصير", &history[..1]).as_deref(),
        Some("نص قصير")
    );
    assert_eq!(reply_source("  ", &history[..1]), None);
}

#[test]
fn reply_source_drops_a_preface_before_the_document() {
    // Gemma 4 (live test 2026-11-29): a preface line, then the document, in one round.
    let doc = "# تقرير الليمون\n\n".to_string() + &"الليمون غني بفيتامين C. ".repeat(20);
    let round = format!("بالتأكيد، سأكتب التقرير أولاً ثم أحفظه لك.\n\n{doc}");
    assert_eq!(reply_source(&round, &[]).as_deref(), Some(doc.trim()));
    // A first paragraph that is not followed by a heading is part of the document.
    let letter = format!("عزيزي أحمد،\n\n{}", "شكراً لك. ".repeat(30));
    assert_eq!(reply_source(&letter, &[]).as_deref(), Some(letter.trim()));
}

#[test]
fn with_reply_fills_markdown_only_for_create_docx_from_reply() {
    let c = |name: &str, args: Value| crate::tools::Call {
        id: "1".into(),
        name: name.into(),
        arguments: args.to_string(),
    };
    let r = with_reply(
        &c("create_docx", json!({"title": "t", "from_reply": true})),
        Some("# نص"),
    );
    let args: Value = serde_json::from_str(&r.arguments).unwrap();
    assert_eq!(args["markdown"], "# نص");
    // Its own markdown wins; other tools and from_reply false are untouched.
    let own = c(
        "create_docx",
        json!({"title": "t", "from_reply": true, "markdown": "m"}),
    );
    assert_eq!(with_reply(&own, Some("x")), own);
    let off = c("create_docx", json!({"title": "t", "from_reply": false}));
    assert_eq!(with_reply(&off, Some("x")), off);
    let other = c("create_xlsx", json!({"from_reply": true}));
    assert_eq!(with_reply(&other, Some("x")), other);
    let none = c("create_docx", json!({"title": "t", "from_reply": true}));
    assert_eq!(with_reply(&none, None), none);
}

#[tokio::test]
async fn create_docx_from_reply_saves_the_reply_and_explains_when_there_is_none() {
    let (ctx, _cards, dir) = setup(true);
    let call0 = crate::tools::Call {
        id: "1".into(),
        name: "create_docx".into(),
        arguments: json!({"title": "ملاحظات", "from_reply": true}).to_string(),
    };
    let reply = reply_source(
        "",
        &[json!({"role": "assistant", "content": "# ملاحظات\n\n- `ملاحظات.txt`"})],
    );
    let filled = with_reply(&call0, reply.as_deref());
    let args: Value = serde_json::from_str(&filled.arguments).unwrap();
    let done = call(&ctx, Tool::CreateDocx, args, None).await.unwrap();
    let path = PathBuf::from(done.ui["path"].as_str().unwrap());
    let bytes = std::fs::read(&path).unwrap();
    let doc = String::from_utf8_lossy(&bytes);
    assert!(bytes.starts_with(b"PK"));
    assert!(doc.contains("word/document.xml"));
    // No reply anywhere: a clear error, no file, no card.
    let empty: Value = serde_json::from_str(&with_reply(&call0, None).arguments).unwrap();
    let e = call(&ctx, Tool::CreateDocx, empty, None).await.fails();
    assert_eq!(e.code, "bad_arguments");
    assert!(e.message.contains("from_reply"), "{}", e.message);
    let _ = std::fs::remove_dir_all(dir);
}

/// Answers each chat with the next scripted round.
struct Rounds(
    Mutex<std::collections::VecDeque<Vec<ChatEvent>>>,
    Mutex<Vec<ChatRequest>>,
);

impl Engine for Rounds {
    fn kind(&self) -> EngineKind {
        EngineKind::Llama
    }
    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn ensure_running<'a>(&'a self, _model: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream> {
        self.1.lock().unwrap().push(req);
        let evs = self.0.lock().unwrap().pop_front().unwrap_or_default();
        Box::pin(async move { Ok(stream::iter(evs.into_iter().map(Ok)).boxed()) })
    }
    fn embed<'a>(&'a self, _m: &'a str, _i: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async { Ok(EngineStatus::default()) })
    }
}

/// A whole turn: the model writes the document as its reply, then calls
/// create_docx with from_reply; the file holds the reply and the history keeps
/// only the short arguments.
#[tokio::test]
async fn a_turn_with_from_reply_saves_the_written_reply() {
    let (ctx, _cards, dir) = setup(true);
    let doc = format!(
        "# خطة العمل\n\n{}\n\n- `ملاحظات.txt`",
        "بند مهم في الخطة. ".repeat(15)
    );
    let done = || ChatEvent::Done {
        finish_reason: None,
        usage: None,
        timings: None,
    };
    let engine = Arc::new(Rounds(
        Mutex::new(
            vec![
                vec![
                    ChatEvent::Content { text: doc.clone() },
                    ChatEvent::ToolCalls {
                        calls: json!([{"index": 0, "id": "c1", "type": "function", "function": {
                            "name": "create_docx",
                            "arguments": "{\"title\":\"خطة العمل\",\"from_reply\":true}"}}]),
                    },
                    done(),
                ],
                vec![
                    ChatEvent::Content {
                        text: "حُفظ.".into(),
                    },
                    done(),
                ],
            ]
            .into(),
        ),
        Mutex::new(Vec::new()),
    ));
    let req = ChatRequest {
        model: "m.gguf".into(),
        messages: vec![json!({"role": "user", "content": "اكتب خطة واحفظها ملف وورد"})],
        ..Default::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    crate::tools::run_turn(engine.clone(), req, &ctx, &tx)
        .await
        .unwrap();
    drop(tx);
    let mut evs = Vec::new();
    while let Some(v) = rx.recv().await {
        evs.push(v);
    }
    let result = evs.iter().find(|e| e["type"] == "tool_result").unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let path = PathBuf::from(result["path"].as_str().unwrap());
    let parts = super::zip::read(&std::fs::read(&path).unwrap()).unwrap();
    let xml = parts
        .iter()
        .find(|(n, _)| n == "word/document.xml")
        .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
        .unwrap();
    assert!(
        xml.contains("بند مهم في الخطة."),
        "the reply is in the file"
    );
    assert!(xml.contains("ملاحظات.txt"));
    // The title is not repeated as a heading under the Title paragraph.
    assert_eq!(xml.matches("خطة العمل").count(), 1, "{xml}");
    let seen = engine.1.lock().unwrap();
    let args = seen[1]
        .messages
        .iter()
        .find(|m| m["role"] == "assistant")
        .unwrap()["tool_calls"][0]["function"]["arguments"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!args.contains("markdown"), "{args}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_short_text_with_several_lines_is_a_document_not_a_preface() {
    let history = vec![json!({"role": "assistant", "content": "رد قديم لا علاقة له"})];
    let letter = "السيد المدير،\nأرجو الموافقة على إجازة.\nمع الشكر";
    assert_eq!(reply_source(letter, &history).as_deref(), Some(letter));
    assert_eq!(
        reply_source("سأحفظه الآن.", &history).as_deref(),
        Some("رد قديم لا علاقة له")
    );
}

#[test]
fn the_title_heading_is_not_repeated() {
    assert_eq!(without_title_heading("خطة", "# خطة\n\nنص"), "\nنص");
    assert_eq!(without_title_heading("خطة", "## خطة ##\nنص"), "نص");
    assert_eq!(without_title_heading("خطة", "# أخرى\nنص"), "# أخرى\nنص");
    assert_eq!(without_title_heading("", "# \nنص"), "# \nنص");
    assert_eq!(without_title_heading("#tag", "#tag\nنص"), "#tag\nنص");
}
