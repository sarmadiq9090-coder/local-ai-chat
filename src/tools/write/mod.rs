//! «الكتابة» (writing tools, with the PC tools «التحكم بالملفات»): the model may
//! save what the user asked for as an Office file, or translate a file.
//!
//! - `create_docx(title, markdown, path?)`, `create_xlsx(sheets, title?, path?)`,
//!   `create_pptx(slides, title?, path?)`: built from fixed templates
//!   ([`ooxml`]); the model gives only text, rows or slides. Arabic is laid out
//!   right to left.
//! - `translate_file(path, to)`: a .txt, .md or .docx translated to Arabic or
//!   English by the chat model into `<name>.<to>.<ext>` next to it ([`translate`]).
//!
//! Every file is new: a card first (always), never an overwrite (create-new),
//! written to `path` (checked by the PC tools' [`safety::resolve`]) or to
//! `Documents\Lemon\Writing` ([`default_dir`]; not `Documents\LocalAiChat`,
//! which the PC tools protect as Lemon's export folder). Each file is recorded
//! in the PC tools' journal as a `copy` (its undo moves the new file to the
//! Recycle Bin), so «تراجع» and `undo_last` work. Opening it is `open_path`'s job.

pub mod ooxml;
pub mod translate;
pub mod zip;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::pc::{Pc, journal, safety};
use super::{Ctx, Done, Tool, ToolError, ask_user};
use crate::engine::Engine;
use ooxml::{Cell, Sheet, Slide};

pub const TOOLS: [Tool; 4] = [
    Tool::CreateDocx,
    Tool::CreateXlsx,
    Tool::CreatePptx,
    Tool::TranslateFile,
];

/// Added to the tools' system note when the writing tools are offered.
pub const NOTE: &str = "With create_docx, create_xlsx and create_pptx you can save what the user \
     asked for as a Word, Excel or PowerPoint file, and translate_file translates a .txt, .md or \
     .docx file into Arabic or English as a new file. Use them only when the user asks for a \
     file; the user approves each file on a card. For a Word document, first write the whole \
     document as your normal reply (Markdown), then call create_docx with a short `title` and \
     `from_reply`: true; never put a long text in the tool arguments. To open the new file, \
     call open_path.";

/// The turn's model, for `translate_file`.
pub struct Llm {
    pub engine: Arc<dyn Engine>,
    pub model: String,
}

pub const MAX_MARKDOWN: u64 = 100_000;
pub const MAX_SHEETS: usize = 20;
pub const MAX_ROWS: usize = 5000;
pub const MAX_COLS: usize = 100;
pub const MAX_CELLS: usize = 100_000;
pub const MAX_CELL_CHARS: usize = 32_767;
pub const MAX_SLIDES: usize = 60;
pub const MAX_BULLETS: usize = 12;
pub const MAX_BULLET_CHARS: usize = 500;
/// Largest file `translate_file` reads.
pub const MAX_SOURCE_BYTES: u64 = 20 * 1024 * 1024;

pub fn description(t: Tool) -> &'static str {
    match t {
        Tool::CreateDocx => {
            "Save a Word document (.docx) (إنشاء ملف وورد). Preferred: write the document as \
             your normal reply first, then call this with `from_reply`: true (your reply is \
             saved: the text you wrote just before this call, else your previous message). \
             `markdown` (only for a short body) is the body in Markdown: # headings, \
             paragraphs, - lists, 1. lists, **bold**, *italic*, tables with |. \
             Without `path` it is saved in Documents\\Lemon\\Writing. Never replaces a file. \
             The user is asked first."
        }
        Tool::CreateXlsx => {
            "Save an Excel workbook (.xlsx) (إنشاء ملف إكسل). `sheets` is a list of \
             {\"name\": text, \"rows\": [[cell, ...], ...]}; the first row is the header; a cell \
             is text, a number, true/false or null. Without `path` it is saved in \
             Documents\\Lemon\\Writing. Never replaces a file. The user is asked first."
        }
        Tool::CreatePptx => {
            "Save a PowerPoint presentation (.pptx) (إنشاء عرض تقديمي). `slides` is a list of \
             {\"title\": text, \"bullets\": [text, ...]} (at most 12 bullets each). Without \
             `path` it is saved in Documents\\Lemon\\Writing. Never replaces a file. The user is \
             asked first."
        }
        Tool::TranslateFile => {
            "Translate a whole .txt, .md or .docx file into Arabic (`to`: \"ar\") or English \
             (\"en\") as a new file next to it, e.g. report.ar.docx (ترجمة ملف). Formatting is \
             kept. It can take minutes for a long file. The user is asked first."
        }
        _ => "",
    }
}

fn path_prop() -> Value {
    json!({ "type": "string", "minLength": 5, "maxLength": 1024,
            "description": "Optional full path of the new file (with its extension)" })
}

pub fn schema(t: Tool) -> Value {
    let title = json!({ "type": "string", "minLength": 1, "maxLength": 200,
                        "description": "The file's title (also its name)" });
    match t {
        Tool::CreateDocx => json!({
            "type": "object",
            "properties": {
                "title": title,
                "markdown": { "type": "string", "minLength": 1, "maxLength": MAX_MARKDOWN,
                              "description": "The document body in Markdown (short texts only)" },
                "from_reply": { "type": "boolean",
                                "description": "true: save your reply as the document instead of `markdown`" },
                "path": path_prop()
            },
            "required": ["title"],
            "additionalProperties": false
        }),
        // Arrays are checked here (`validate` has no `items`): see `sheets` and `slides`.
        Tool::CreateXlsx => json!({
            "type": "object",
            "properties": {
                "sheets": { "type": "array",
                            "description": "[{\"name\": \"Sheet1\", \"rows\": [[\"Name\", \"Total\"], [\"A\", 3]]}]" },
                "title": title,
                "path": path_prop()
            },
            "required": ["sheets"],
            "additionalProperties": false
        }),
        Tool::CreatePptx => json!({
            "type": "object",
            "properties": {
                "slides": { "type": "array",
                            "description": "[{\"title\": \"...\", \"bullets\": [\"...\", \"...\"]}]" },
                "title": title,
                "path": path_prop()
            },
            "required": ["slides"],
            "additionalProperties": false
        }),
        Tool::TranslateFile => json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "minLength": 5, "maxLength": 1024,
                          "description": "Full path of the .txt, .md or .docx file" },
                "to": { "type": "string", "enum": ["ar", "en"] }
            },
            "required": ["path", "to"],
            "additionalProperties": false
        }),
        _ => {
            json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
        }
    }
}

fn arg<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError::new("bad_arguments", msg)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ToolError::new("tool_error", e.to_string()))?
}

/// XML entities of text content (`&amp;` `&lt;` … and `&#…;`).
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let ch = rest.find(';').filter(|&j| j <= 10).and_then(|semi| {
            let ent = &rest[1..semi];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => ent
                    .strip_prefix("#x")
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, semi))
        });
        match ch {
            Some((c, semi)) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------- where the file goes ----------

/// `Documents\Lemon\Writing`: next to the reminders folder (`Documents\Lemon\Reminders`).
pub fn default_dir(ctx: &Ctx) -> PathBuf {
    ctx.reminders_dir
        .parent()
        .map_or_else(|| ctx.reminders_dir.clone(), Path::to_path_buf)
        .join("Writing")
}

/// A file-name part from the title: letters (Arabic too) and digits, `-` between words.
pub fn slug(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let s: String = words.join("-").chars().take(60).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "document".into() } else { s }
}

/// `dir\<stem>.<ext>`, or `<stem>-2.<ext>`, `-3`… the first one that does not exist.
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    (1u32..10_000)
        .map(|n| {
            dir.join(if n == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{n}.{ext}")
            })
        })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or_else(|| dir.join(format!("{stem}-{}.{ext}", uuid::Uuid::new_v4().simple())))
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
}

/// Where a new file will go: the model's `path` (a full path with `.ext`, in a
/// folder that exists, nothing there yet) or a free name in [`default_dir`].
pub fn plan(pc: &Pc, dir: &Path, raw: &str, title: &str, ext: &str) -> Result<PathBuf, ToolError> {
    if raw.is_empty() {
        let k = safety::key(&dir.to_string_lossy())
            .ok_or_else(|| ToolError::new("bad_path", "the default folder is not a plain path"))?;
        if pc.rules.protected(&k) {
            return Err(ToolError::new(
                "protected",
                "the default folder is protected; give a full `path`",
            ));
        }
        let stem = slug(title);
        let stem = if safety::valid_name(&format!("{stem}.{ext}")) {
            stem
        } else {
            "document".into()
        };
        return Ok(free_name(dir, &stem, ext));
    }
    if !has_ext(Path::new(raw), ext) {
        return Err(bad(format!("path: must end with .{ext}")));
    }
    let t = safety::resolve(raw, &pc.rules)?;
    t.missing()?;
    let name = t.path.file_name().unwrap_or_default().to_string_lossy();
    if !safety::valid_name(&name) {
        return Err(ToolError::new(
            "bad_name",
            "the file name has characters Windows does not allow",
        ));
    }
    Ok(t.path)
}

/// Writes `bytes` to `path` (create-new; its folder is created when it is the
/// default folder) after checking it again, and records it in the journal as a
/// `copy` of `from`.
pub fn save(pc: &Pc, path: &Path, bytes: &[u8], from: Option<&Path>) -> Result<Done, ToolError> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| ToolError::new("write_error", format!("cannot create the folder: {e}")))?;
    }
    let t = safety::resolve(&path.to_string_lossy(), &pc.rules)?;
    t.missing()?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&t.path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => ToolError::new(
                "exists",
                format!("{} already exists; Lemon never replaces it", t.shown()),
            ),
            _ => ToolError::new("write_error", format!("cannot write the file: {e}")),
        })?;
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&t.path);
        return Err(ToolError::new(
            "write_error",
            format!("cannot write the file: {e}"),
        ));
    }
    let recorded = journal::record(&pc.journal, "copy", from.unwrap_or(&t.path), Some(&t.path));
    let mut content = json!({
        "created": t.shown(),
        "undo": if recorded.is_ok() {
            "the user can undo this (undo_last, or the undo button): the file goes to the Recycle Bin"
        } else {
            "this file cannot be undone by Lemon"
        },
        "open": "to open it, call open_path with this path",
    });
    let mut ui = json!({ "path": t.shown(), "undoable": recorded.is_ok() });
    match recorded {
        Ok(e) => ui["journal_id"] = json!(e.id),
        Err(e) => {
            content["warning"] = json!(format!(
                "the file was saved, but not recorded for undo: {e}"
            ))
        }
    }
    Ok(Done {
        content: content.to_string(),
        ui,
    })
}

// ---------- arguments ----------

fn text_ok(s: &str, max: usize, what: &str) -> Result<String, ToolError> {
    if s.chars().count() > max {
        return Err(bad(format!("{what}: too long (at most {max} characters)")));
    }
    Ok(s.to_string())
}

/// A cell: text (plain numbers such as "12.5" become numbers; "0770…" stays text),
/// a number, true/false or empty.
pub fn cell(v: &Value) -> Result<Cell, ToolError> {
    Ok(match v {
        Value::Null => Cell::Empty,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) => Cell::Number(
            n.as_f64()
                .filter(|f| f.is_finite())
                .ok_or_else(|| bad("rows: a number is out of range"))?,
        ),
        Value::String(s) => {
            let s = text_ok(s, MAX_CELL_CHARS, "rows: a cell")?;
            let t = s.trim();
            let digits = t.trim_start_matches('-');
            let plain = !digits.is_empty()
                && digits.len() <= 15
                && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
                && digits.matches('.').count() <= 1
                && !digits.starts_with('.')
                && !digits.ends_with('.')
                && !(digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0."));
            match t.parse::<f64>() {
                Ok(f) if plain && f.is_finite() => Cell::Number(f),
                _ if s.is_empty() => Cell::Empty,
                _ => Cell::Text(s),
            }
        }
        _ => {
            return Err(bad(
                "rows: a cell must be text, a number, true/false or null",
            ));
        }
    })
}

/// The `sheets` argument, checked and named.
pub fn sheets(v: &Value) -> Result<Vec<Sheet>, ToolError> {
    let list = v.as_array().ok_or_else(|| bad("sheets: expected a list"))?;
    if list.is_empty() || list.len() > MAX_SHEETS {
        return Err(bad(format!("sheets: 1 to {MAX_SHEETS} sheets")));
    }
    let mut cells = 0usize;
    let mut out = Vec::new();
    let mut names = Vec::new();
    for s in list {
        let obj = s
            .as_object()
            .ok_or_else(|| bad("sheets: each sheet is {\"name\", \"rows\"}"))?;
        if let Some(k) = obj.keys().find(|k| *k != "name" && *k != "rows") {
            return Err(bad(format!("sheets: unknown field `{k}`")));
        }
        let name = match obj.get("name") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(n)) => text_ok(n, 100, "sheets: name")?,
            Some(_) => return Err(bad("sheets: name must be text")),
        };
        let rows = obj
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("sheets: `rows` must be a list of rows"))?;
        if rows.len() > MAX_ROWS {
            return Err(bad(format!("rows: at most {MAX_ROWS} rows per sheet")));
        }
        let mut parsed = Vec::with_capacity(rows.len());
        for r in rows {
            let r = r
                .as_array()
                .ok_or_else(|| bad("rows: each row must be a list of cells"))?;
            if r.len() > MAX_COLS {
                return Err(bad(format!("rows: at most {MAX_COLS} cells per row")));
            }
            cells += r.len();
            if cells > MAX_CELLS {
                return Err(bad(format!("rows: at most {MAX_CELLS} cells in all")));
            }
            parsed.push(r.iter().map(cell).collect::<Result<Vec<_>, _>>()?);
        }
        names.push(name);
        out.push(Sheet {
            name: String::new(),
            rows: parsed,
        });
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    for (s, n) in out.iter_mut().zip(ooxml::sheet_names(&refs)) {
        s.name = n;
    }
    Ok(out)
}

/// The `slides` argument, checked.
pub fn slides(v: &Value) -> Result<Vec<Slide>, ToolError> {
    let list = v.as_array().ok_or_else(|| bad("slides: expected a list"))?;
    if list.is_empty() || list.len() > MAX_SLIDES {
        return Err(bad(format!("slides: 1 to {MAX_SLIDES} slides")));
    }
    list.iter()
        .map(|s| {
            let obj = s
                .as_object()
                .ok_or_else(|| bad("slides: each slide is {\"title\", \"bullets\"}"))?;
            if let Some(k) = obj.keys().find(|k| *k != "title" && *k != "bullets") {
                return Err(bad(format!("slides: unknown field `{k}`")));
            }
            let title = match obj.get("title") {
                Some(Value::String(t)) => text_ok(t.trim(), 200, "slides: title")?,
                None | Some(Value::Null) => String::new(),
                Some(_) => return Err(bad("slides: title must be text")),
            };
            let bullets = match obj.get("bullets") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(b)) => {
                    if b.len() > MAX_BULLETS {
                        return Err(bad(format!(
                            "slides: at most {MAX_BULLETS} bullets per slide"
                        )));
                    }
                    b.iter()
                        .map(|x| {
                            x.as_str()
                                .ok_or_else(|| bad("slides: each bullet must be text"))
                                .and_then(|t| {
                                    text_ok(t.trim(), MAX_BULLET_CHARS, "slides: a bullet")
                                })
                        })
                        .collect::<Result<Vec<_>, _>>()?
                }
                Some(_) => return Err(bad("slides: bullets must be a list of text")),
            };
            if title.is_empty() && bullets.is_empty() {
                return Err(bad("slides: a slide needs a title or bullets"));
            }
            Ok(Slide { title, bullets })
        })
        .collect()
}

// ---------- from_reply ----------

/// One line shorter than this, written before a `create_docx` call, is taken
/// as a preface ("I'll save it now…"), not the document.
pub const MIN_REPLY_CHARS: usize = 200;

/// The reply `create_docx` saves with `from_reply`: this round's text when it
/// looks like a document (or there is nothing older), else the last earlier
/// assistant message with text. `None` if neither has text.
pub fn reply_source(round_text: &str, history: &[Value]) -> Option<String> {
    let now = round_text.trim();
    let earlier = history
        .iter()
        .rev()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .filter_map(|m| m.get("content").and_then(Value::as_str))
        .map(str::trim)
        .find(|c| !c.is_empty());
    // A preface is one short line; a short text with several lines is a document.
    let preface = !now.contains('\n') && now.chars().count() < MIN_REPLY_CHARS;
    match earlier {
        Some(e) if preface => Some(e.to_string()),
        _ if !now.is_empty() => Some(without_preface(now).to_string()),
        _ => None,
    }
}

/// `doc` without a one-line preface ("I'll write it, then save it…") that comes
/// before its first heading in the same reply. Pure.
pub fn without_preface(doc: &str) -> &str {
    let doc = doc.trim_start();
    match doc.split_once("\n\n") {
        Some((first, rest))
            if !first.trim_start().starts_with('#')
                && !first.trim().contains('\n')
                && first.trim().chars().count() < MIN_REPLY_CHARS
                && rest.trim_start().starts_with('#') =>
        {
            rest.trim_start()
        }
        _ => doc,
    }
}

/// `call` with the reply put in as `markdown` when it is `create_docx` with
/// `from_reply: true` (and no `markdown` of its own). Other calls are unchanged.
pub fn with_reply(call: &super::Call, reply: Option<&str>) -> super::Call {
    let mut out = call.clone();
    if call.name != Tool::CreateDocx.name() {
        return out;
    }
    let Ok(Value::Object(mut args)) = serde_json::from_str::<Value>(call.arguments.trim()) else {
        return out;
    };
    let has_md = args
        .get("markdown")
        .and_then(Value::as_str)
        .is_some_and(|m| !m.trim().is_empty());
    if args.get("from_reply") == Some(&json!(true))
        && !has_md
        && let Some(r) = reply
    {
        args.insert("markdown".into(), json!(r));
        out.arguments = Value::Object(args).to_string();
    }
    out
}

/// `md` without its first line when that line is a heading equal to `title`
/// (the Word file already starts with the title). Pure.
pub fn without_title_heading<'a>(title: &str, md: &'a str) -> &'a str {
    let body = md.trim_start();
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    let heading = first.trim_start_matches('#');
    let same = first.starts_with('#')
        && heading.starts_with([' ', '\t'])
        && heading.trim().trim_end_matches('#').trim() == title.trim();
    if same && !title.trim().is_empty() {
        rest
    } else {
        md
    }
}

// ---------- the tools ----------

pub async fn run(
    tool: Tool,
    ctx: &Ctx,
    pc: &Pc,
    llm: Option<&Llm>,
    args: &Value,
) -> Result<Done, ToolError> {
    match tool {
        Tool::CreateDocx | Tool::CreateXlsx | Tool::CreatePptx => create(tool, ctx, pc, args).await,
        Tool::TranslateFile => match llm {
            Some(llm) => translate_file(ctx, pc, llm, args).await,
            None => Err(ToolError::new(
                "unknown_tool",
                "translate_file needs the chat model",
            )),
        },
        _ => Err(ToolError::new("unknown_tool", "not a writing tool")),
    }
}

async fn create(tool: Tool, ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let given_title = arg(args, "title").to_string();
    // The bytes are built before the card, so a bad argument fails without asking.
    let (ext, title, bytes, card) = match tool {
        Tool::CreateDocx => {
            let md = args["markdown"].as_str().unwrap_or_default().to_string();
            if md.trim().is_empty() {
                return Err(bad(if args["from_reply"] == json!(true) {
                    "from_reply: there is no reply to save yet; write the document as your \
                     reply first, then call create_docx again"
                } else {
                    "give `from_reply`: true (after writing the document as your reply) or `markdown`"
                }));
            }
            let bytes = ooxml::docx(&given_title, without_title_heading(&given_title, &md));
            let preview: String = md.chars().take(400).collect();
            (
                "docx",
                given_title.clone(),
                bytes,
                json!({ "title": given_title, "preview": preview, "chars": md.chars().count() }),
            )
        }
        Tool::CreateXlsx => {
            let sh = sheets(&args["sheets"])?;
            let title = if given_title.is_empty() {
                sh[0].name.clone()
            } else {
                given_title
            };
            let summary: Vec<Value> = sh
                .iter()
                .map(|s| json!({ "name": s.name, "rows": s.rows.len() }))
                .collect();
            (
                "xlsx",
                title.clone(),
                ooxml::xlsx(&title, &sh),
                json!({ "title": title, "sheets": summary }),
            )
        }
        _ => {
            let sl = slides(&args["slides"])?;
            let title = if given_title.is_empty() {
                sl[0].title.clone()
            } else {
                given_title
            };
            let titles: Vec<&str> = sl.iter().map(|s| s.title.as_str()).collect();
            (
                "pptx",
                title.clone(),
                ooxml::pptx(&title, &sl),
                json!({ "title": title, "slides": titles }),
            )
        }
    };
    let bytes = bytes.map_err(|e| ToolError::new("tool_error", e.to_string()))?;
    let (pcc, dir, raw, t2) = (
        pc.clone(),
        default_dir(ctx),
        arg(args, "path").to_string(),
        title.clone(),
    );
    let path = blocking(move || plan(&pcc, &dir, &raw, &t2, ext)).await?;
    let mut card = card;
    card["name"] = json!(tool.name());
    card["path"] = json!(path);
    ask_user(ctx, card, "the user did not want this file").await?;
    let pcc = pc.clone();
    let mut done = blocking(move || save(&pcc, &path, &bytes, None)).await?;
    done.ui["title"] = json!(title);
    Ok(done)
}

async fn translate_file(ctx: &Ctx, pc: &Pc, llm: &Llm, args: &Value) -> Result<Done, ToolError> {
    let to = arg(args, "to").to_string();
    let (raw, rules, to2) = (arg(args, "path").to_string(), pc.rules.clone(), to.clone());
    let (src, ext, dest) = blocking(move || {
        let t = safety::resolve(&raw, &rules)?;
        t.existing_plain()?;
        if t.is_dir() {
            return Err(ToolError::new("not_file", "this is a folder, not a file"));
        }
        let ext = t
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "txt" | "md" | "docx") {
            return Err(ToolError::new(
                "unsupported",
                "only .txt, .md and .docx files are translated",
            ));
        }
        if t.meta.as_ref().is_some_and(|m| m.len() > MAX_SOURCE_BYTES) {
            return Err(ToolError::new("too_large", "the file is larger than 20 MB"));
        }
        let stem = t
            .path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let dir = t.path.parent().unwrap_or(Path::new("")).to_path_buf();
        let dest = free_name(&dir, &format!("{stem}.{to2}"), &ext);
        Ok((t.path, ext, dest))
    })
    .await?;
    ask_user(
        ctx,
        json!({ "name": "translate_file", "path": src, "to": dest, "lang": to }),
        "the user did not want this file translated",
    )
    .await?;
    let s2 = src.clone();
    let bytes = blocking(move || {
        std::fs::read(&s2)
            .map_err(|e| ToolError::new("read_error", format!("cannot read the file: {e}")))
    })
    .await?;
    let out = if ext == "docx" {
        translate::docx(llm, &to, &bytes).await?
    } else {
        let text = String::from_utf8(bytes)
            .map_err(|_| ToolError::new("unreadable", "the file is not UTF-8 text"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
        let n = text.chars().count();
        if n > translate::MAX_CHARS {
            return Err(translate::too_long(n));
        }
        translate::text(llm, &to, &text).await?.into_bytes()
    };
    let pcc = pc.clone();
    let mut done = blocking(move || save(&pcc, &dest, &out, Some(&src))).await?;
    done.ui["lang"] = json!(to);
    Ok(done)
}

#[cfg(test)]
mod tests;
