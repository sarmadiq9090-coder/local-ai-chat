//! `read_file`: reads one file the user can see in a confirmation card
//! («يقرأ Lemon هذا الملف: …»). Only a path that `search_files` returned in this
//! conversation, or that the user picked, is accepted ([`super::may_read`]).
//! Text comes from `assistants::extract` (the formats the knowledge base reads),
//! read-only, at most [`MAX_BYTES`] of file and [`MAX_CHARS`] of text.

use serde_json::{Value, json};

use super::{Ctx, Done, ToolError, wrap_data};
use crate::assistants::extract;

pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_CHARS: usize = 30_000;

/// The checks before the card is shown: allowed, a file, small enough, a known type.
pub fn precheck(conversation: &str, path: &str) -> Result<std::fs::Metadata, ToolError> {
    if !super::may_read(conversation, path) {
        return Err(ToolError::new(
            "not_allowed",
            "only a file that search_files returned in this conversation, or that the user \
             picked, can be read; search for it first",
        ));
    }
    let meta = std::fs::metadata(path)
        .map_err(|e| ToolError::new("read_error", format!("cannot open the file: {e}")))?;
    if !meta.is_file() {
        return Err(ToolError::new("read_error", "this is a folder, not a file"));
    }
    if meta.len() > MAX_BYTES {
        return Err(ToolError::new(
            "too_large",
            format!("the file is larger than {} MB", MAX_BYTES / (1024 * 1024)),
        ));
    }
    if !extract::is_supported(path) {
        return Err(ToolError::new(
            "unsupported",
            "Lemon cannot read this file type (it reads txt, md, pdf, csv, json and other text files)",
        ));
    }
    Ok(meta)
}

/// `text` cut to `max` characters; true when it was cut.
pub fn cap(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

pub async fn run(ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    let path = args["path"].as_str().unwrap_or_default().trim().to_string();
    precheck(&ctx.conversation_id, &path)?;
    let ok = ctx
        .confirm
        .ask(json!({ "name": "read_file", "path": path }))
        .await
        .unwrap_or(false);
    if !ok {
        return Err(ToolError::new(
            "declined",
            "the user did not allow reading this file",
        ));
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| ToolError::new("read_error", format!("cannot read the file: {e}")))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ToolError::new(
            "too_large",
            "the file grew past the size limit",
        ));
    }
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let got = extract::extract(&name, bytes)
        .await
        .map_err(|e| ToolError::new("read_error", format!("{e:#}")))?;
    let (text, truncated) = cap(&got.text, MAX_CHARS);
    let mut body = text.to_string();
    if truncated {
        body.push_str(&format!("\n[… cut after {MAX_CHARS} characters]"));
    }
    Ok(Done {
        content: wrap_data("نص من ملف", "Text from a file", &body),
        ui: json!({
            "path": path,
            "chars": got.text.chars().count(),
            "truncated": truncated,
            "warning": got.warning,
        }),
    })
}
