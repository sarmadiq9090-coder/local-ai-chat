//! «المستندات» (document tools, with the PC tools' switch «التحكم بالملفات»):
//!
//! - `ask_folder(folder, question)`: the best passages for a question from the
//!   txt/md/csv/pdf/docx files of a whole folder, with file name and PDF page
//!   ([`folder`]).
//! - `compare_files(a, b)`: a line diff of two documents with a similarity %
//!   ([`compare`]).
//! - `pdf_pages(path, pages?)`: a PDF's text page by page, for «صفحة N».
//! - `pdf_tables_to_excel(path, out_folder?)`: simple aligned-column tables of a
//!   text PDF into a new .xlsx ([`tables`]); never overwrites, undoable.
//!
//! Reading follows `read_file`'s rules: every path goes through
//! [`safety::resolve`]; no card inside the folders the user allowed while no
//! file's text is in the turn yet ([`Ctx::tainted`]), a card otherwise. Writing
//! always asks. Results are wrapped as data ([`wrap_data`]).

pub mod compare;
pub mod folder;
pub mod tables;

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::pc::{self, Pc, safety};
use super::readfile::{FileId, file_id, read_capped};
use super::{Ctx, Done, Tool, ToolError, ask_user, wrap_data};
use crate::assistants::extract::{self, PdfLimits};
use crate::engine::Engine;

pub const TOOLS: [Tool; 4] = [
    Tool::AskFolder,
    Tool::CompareFiles,
    Tool::PdfPages,
    Tool::PdfTablesToExcel,
];

/// File types the document tools read.
pub const EXTS: &[&str] = &["txt", "md", "csv", "pdf", "docx"];
/// One file at most (a PDF may be large).
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Text the model gets from one call at most.
pub const MAX_OUT_CHARS: usize = 30_000;
/// `pdf_pages` reads at most this many pages per call.
pub const MAX_PDF_PAGES: usize = 200;

pub fn is_docs(t: Tool) -> bool {
    TOOLS.contains(&t)
}

pub fn description(t: Tool) -> &'static str {
    match t {
        Tool::AskFolder => {
            "Answer a question from the documents of a whole folder (سؤال عن مجلد كامل): reads its \
             txt, md, csv, pdf and docx files (subfolders too) and returns the best passages with \
             the file name and, for PDFs, the page. Cite them, e.g. «العقد.pdf، صفحة 3»."
        }
        Tool::CompareFiles => {
            "Compare two documents (مقارنة ملفين: txt, md, csv, pdf, docx): a line-by-line diff \
             with a similarity percentage, for explaining what changed."
        }
        Tool::PdfPages => {
            "Read a PDF page by page (نص PDF صفحة صفحة) so a summary can cite «صفحة N». `pages` \
             is optional, e.g. \"1-3,7\"."
        }
        Tool::PdfTablesToExcel => {
            "Find simple tables (aligned columns) in a text PDF and save them as a new Excel file \
             (.xlsx), one sheet per table (جداول PDF إلى Excel). It is saved next to the PDF \
             unless `out_folder` is given; nothing is replaced. The user is asked first."
        }
        _ => "",
    }
}

fn path_prop(what: &str) -> Value {
    json!({ "type": "string", "minLength": 2, "maxLength": 1024, "description": what })
}

pub fn schema(t: Tool) -> Value {
    match t {
        Tool::AskFolder => json!({
            "type": "object",
            "properties": {
                "folder": path_prop("Full path of the folder"),
                "question": { "type": "string", "minLength": 2, "maxLength": 500,
                              "description": "The user's question, in their words" }
            },
            "required": ["folder", "question"],
            "additionalProperties": false
        }),
        Tool::CompareFiles => json!({
            "type": "object",
            "properties": {
                "a": path_prop("Full path of the first (older) file"),
                "b": path_prop("Full path of the second (newer) file")
            },
            "required": ["a", "b"],
            "additionalProperties": false
        }),
        Tool::PdfPages => json!({
            "type": "object",
            "properties": {
                "path": path_prop("Full path of the PDF"),
                "pages": { "type": "string", "minLength": 1, "maxLength": 100,
                           "description": "Pages to read, e.g. \"1-3,7\" (default: all)" }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        Tool::PdfTablesToExcel => json!({
            "type": "object",
            "properties": {
                "path": path_prop("Full path of the PDF"),
                "out_folder": path_prop("Folder for the .xlsx (default: the PDF's folder)")
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        _ => {
            json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
        }
    }
}

/// The OpenAI `tools` array `defs` with the document tools appended when `on`.
pub fn with_docs(defs: Value, on: bool) -> Value {
    let Value::Array(mut list) = defs else {
        return defs;
    };
    if on {
        list.extend(TOOLS.iter().map(|t| {
            json!({
                "type": "function",
                "function": { "name": t.name(), "description": t.description(), "parameters": t.schema() }
            })
        }));
    }
    Value::Array(list)
}

/// Runs one document tool (arguments already validated by the schema).
pub async fn run(tool: Tool, ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    let Some(pc) = &ctx.pc else {
        return Err(ToolError::new("unknown_tool", "the PC tools are off"));
    };
    match tool {
        Tool::AskFolder => folder::run(ctx, pc, args).await,
        Tool::CompareFiles => compare::run(ctx, pc, args).await,
        Tool::PdfPages => pdf_pages(ctx, pc, args).await,
        Tool::PdfTablesToExcel => tables::run(ctx, pc, args).await,
        _ => Err(ToolError::new("unknown_tool", "not a document tool")),
    }
}

// ---------- the engine, for bge-m3 vectors ----------

static ENGINE: Mutex<Option<Arc<dyn Engine>>> = Mutex::new(None);

/// The engine `ask_folder` may embed with (set by the tools chat route).
pub fn use_engine(e: Arc<dyn Engine>) {
    *ENGINE.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
}

fn engine() -> Option<Arc<dyn Engine>> {
    ENGINE.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

// ---------- shared helpers ----------

pub(crate) fn arg<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ToolError::new("tool_error", e.to_string()))?
}

/// Lowercased extension.
pub fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn supported(p: &Path) -> bool {
    EXTS.contains(&ext_of(p).as_str())
}

/// A file checked and opened before the card; the same handle is read after it.
pub struct OpenFile {
    pub target: safety::Target,
    file: std::fs::File,
    id: FileId,
}

impl OpenFile {
    pub fn shown(&self) -> String {
        self.target.shown()
    }

    pub fn name(&self) -> String {
        self.target
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The bytes, if it is still the same file (blocking).
    pub fn read(self) -> Result<Vec<u8>, ToolError> {
        let io =
            |e: std::io::Error| ToolError::new("read_error", format!("cannot read the file: {e}"));
        if file_id(&self.file).map_err(io)? != self.id {
            return Err(ToolError::new("read_error", "the file changed"));
        }
        let bytes = read_capped(self.file, MAX_FILE_BYTES + 1).map_err(io)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(ToolError::new(
                "too_large",
                "the file grew past the size limit",
            ));
        }
        Ok(bytes)
    }
}

/// Checks `raw` like the PC tools do (not protected, hidden, system or a link),
/// and that it is a file of [`EXTS`] within [`MAX_FILE_BYTES`]. Blocking.
pub fn open_file(raw: &str, rules: &safety::Rules, exts: &[&str]) -> Result<OpenFile, ToolError> {
    let target = safety::resolve(raw, rules)?;
    target.existing_plain()?;
    if target.is_dir() {
        return Err(ToolError::new("not_file", "this is a folder, not a file"));
    }
    if !exts.contains(&ext_of(&target.path).as_str()) {
        return Err(ToolError::new(
            "unsupported",
            format!("this tool reads only {} files", exts.join(", ")),
        ));
    }
    let io = |e: std::io::Error| ToolError::new("read_error", format!("cannot open the file: {e}"));
    let file = std::fs::File::open(&target.path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > MAX_FILE_BYTES {
        return Err(ToolError::new(
            "too_large",
            format!(
                "the file is larger than {} MB",
                MAX_FILE_BYTES / (1024 * 1024)
            ),
        ));
    }
    let id = file_id(&file).map_err(io)?;
    Ok(OpenFile { target, file, id })
}

/// No card only when every key is in an allowed folder and no file's text is in
/// the turn yet (as `read_file`).
pub fn needs_card(ctx: &Ctx, pc: &Pc, keys: &[&str]) -> bool {
    ctx.tainted.load(std::sync::atomic::Ordering::SeqCst) || !keys.iter().all(|k| pc.in_allowed(k))
}

/// The folder the card may offer to allow (the file's own folder), if allowable.
pub fn offer_folder(pc: &Pc, p: &Path) -> Option<String> {
    let dir = if p.is_dir() { p } else { p.parent()? };
    pc::allowable_folder(&dir.to_string_lossy(), &pc.rules)
        .ok()
        .map(|d| d.to_string_lossy().into_owned())
}

pub fn mark_tainted(ctx: &Ctx) {
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// A document's text: (page, text) parts (one part, page `None`, for non-PDFs).
#[derive(Debug, Default)]
pub struct Text {
    pub parts: Vec<(Option<u32>, String)>,
    pub cut: bool,
    /// A PDF's read was stopped by its deadline.
    pub timed_out: bool,
}

/// Text of a txt/md/csv/pdf/docx file. PDFs are read within `limits`.
pub async fn file_text(name: &str, bytes: Vec<u8>, limits: PdfLimits) -> Result<Text, ToolError> {
    let err = |e: anyhow::Error| ToolError::new("read_error", format!("{e:#}"));
    match ext_of(Path::new(name)).as_str() {
        "pdf" => {
            let got = extract::pdf_pages(bytes, |_| true, limits)
                .await
                .map_err(err)?;
            Ok(Text {
                parts: got
                    .pages
                    .into_iter()
                    .map(|p| (Some(p.number), p.text))
                    .collect(),
                cut: got.cut,
                timed_out: got.timed_out,
            })
        }
        "docx" => {
            let raw = blocking(move || {
                crate::server::routes::attach::docx_text(&bytes)
                    .map_err(|e| ToolError::new("read_error", e))
            })
            .await?;
            Ok(Text {
                parts: vec![(None, extract::normalize(&raw))],
                ..Default::default()
            })
        }
        _ => {
            let got = extract::extract(name, bytes).await.map_err(err)?;
            Ok(Text {
                parts: vec![(None, got.text)],
                ..Default::default()
            })
        }
    }
}

/// `text` cut to `max` characters; true when it was cut.
pub fn cap(text: &str, max: usize) -> (&str, bool) {
    super::readfile::cap(text, max)
}

// ---------- pdf_pages ----------

/// `"1-3, 7"` → page ranges (1-based, inclusive).
pub fn parse_pages(s: &str) -> Result<Vec<(u32, u32)>, ToolError> {
    let bad = || {
        ToolError::new(
            "bad_arguments",
            "pages: use page numbers and ranges such as \"1-3,7\"",
        )
    };
    let mut out = Vec::new();
    for part in s.split([',', '،']).map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (part, part),
        };
        let (a, b): (u32, u32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
        if a == 0 || b < a || b > 100_000 {
            return Err(bad());
        }
        out.push((a, b));
    }
    if out.is_empty() || out.len() > 50 {
        return Err(bad());
    }
    Ok(out)
}

async fn pdf_pages(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let ranges = match arg(args, "pages") {
        "" => None,
        s => Some(parse_pages(s)?),
    };
    let (raw, rules) = (arg(args, "path").to_string(), pc.rules.clone());
    let f = blocking(move || open_file(&raw, &rules, &["pdf"])).await?;
    if needs_card(ctx, pc, &[&f.target.key]) {
        ask_user(
            ctx,
            json!({ "name": "pdf_pages", "path": f.shown(), "folder": offer_folder(pc, &f.target.path) }),
            "the user did not allow reading this file",
        )
        .await?;
    }
    let (shown, name) = (f.shown(), f.name());
    let bytes = blocking(move || f.read()).await?;
    let want = move |n: u32| {
        ranges
            .as_ref()
            .is_none_or(|r| r.iter().any(|&(a, b)| (a..=b).contains(&n)))
    };
    let limits = PdfLimits {
        max_pages: MAX_PDF_PAGES,
        max_chars: MAX_OUT_CHARS * 4,
        timeout: extract::PDF_TIMEOUT,
        glyphs: false,
    };
    let got = extract::pdf_pages(bytes, want, limits)
        .await
        .map_err(|e| ToolError::new("read_error", format!("{e:#}")))?;
    mark_tainted(ctx);
    let mut body = format!("File: {name} ({} pages in the file)\n", got.total);
    let mut shown_pages = 0usize;
    let mut cut = got.cut;
    for p in &got.pages {
        let block = format!(
            "\n--- صفحة {n} (page {n}) ---\n{}\n",
            if p.text.is_empty() {
                "(no text on this page)"
            } else {
                &p.text
            },
            n = p.number
        );
        if body.chars().count() + block.chars().count() > MAX_OUT_CHARS {
            cut = true;
            break;
        }
        body.push_str(&block);
        shown_pages += 1;
    }
    if got.pages.is_empty() {
        body.push_str("\n(none of the asked pages are in this PDF)\n");
    }
    if cut {
        let next = got
            .pages
            .get(shown_pages)
            .map_or(String::new(), |p| format!(" from page {}", p.number));
        body.push_str(&format!(
            "\n[cut at a limit; ask again with `pages`{next} for the rest]"
        ));
    }
    if got.warning == Some(extract::WARN_SCANNED_PDF) {
        body.push_str("\n[little or no text: this PDF is probably scanned images (no OCR here)]");
    }
    Ok(Done {
        content: wrap_data("نص ملف PDF صفحة صفحة", "Text of a PDF, page by page", &body),
        ui: json!({ "path": shown, "count": shown_pages, "truncated": cut, "warning": got.warning }),
    })
}

#[cfg(test)]
mod tests;
