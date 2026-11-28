//! The action journal: one JSON line per change the PC tools made
//! (`<data dir>\tools-journal.jsonl`), written after the change succeeded, and
//! "undo last change" ([`undo`]). An undo appends `{"op":"undo","of":<id>}`;
//! the file is never rewritten. Over [`MAX_BYTES`] it is renamed to
//! `tools-journal.old.jsonl` (the older copy is replaced) and a new one starts.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::safety::{self, Rules};
use crate::tools::ToolError;

pub const FILE_NAME: &str = "tools-journal.jsonl";
pub const MAX_BYTES: u64 = 1024 * 1024;

/// One journal line. `op`: create_folder, copy, move, rename, delete, undo.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    /// Unix seconds.
    pub ts: u64,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// For `undo`: the id of the undone entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
}

/// One writer at a time (two turns may change files at once).
static LOCK: Mutex<()> = Mutex::new(());

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_line(file: &Path, e: &Entry) -> std::io::Result<()> {
    if std::fs::metadata(file).is_ok_and(|m| m.len() > MAX_BYTES) {
        let old = file.with_file_name("tools-journal.old.jsonl");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(file, &old)?;
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut line = serde_json::to_vec(e)?;
    line.push(b'\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?
        .write_all(&line)
}

/// Records a change that was made.
pub fn record(file: &Path, op: &str, path: &Path, to: Option<&Path>) -> std::io::Result<Entry> {
    let _g = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let e = Entry {
        id: uuid::Uuid::new_v4().simple().to_string(),
        ts: now(),
        op: op.into(),
        path: Some(path.to_string_lossy().into_owned()),
        to: to.map(|t| t.to_string_lossy().into_owned()),
        of: None,
    };
    write_line(file, &e)?;
    Ok(e)
}

/// All lines that parse (a broken line is skipped).
pub fn entries(file: &Path) -> Vec<Entry> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The newest change that was not undone yet.
pub fn last_change(file: &Path) -> Option<Entry> {
    let all = entries(file);
    let undone: std::collections::HashSet<&str> =
        all.iter().filter_map(|e| e.of.as_deref()).collect();
    all.iter()
        .rev()
        .find(|e| e.op != "undo" && !undone.contains(e.id.as_str()))
        .cloned()
}

/// What [`undo`] did, for the model and the UI.
#[derive(Debug, Serialize)]
pub struct Undone {
    pub op: String,
    pub path: Option<String>,
    pub to: Option<String>,
    /// The change was a delete: the item is in the Recycle Bin, the user restores it there.
    pub recycle_bin: bool,
}

fn need<'a>(v: &'a Option<String>) -> Result<&'a str, ToolError> {
    v.as_deref()
        .ok_or_else(|| ToolError::new("journal_error", "the journal line is incomplete"))
}

/// Undoes `e` (from [`last_change`]): a move or rename goes back (never over an
/// existing item), a copy or a new folder goes to the Recycle Bin, a delete is
/// left to the user (restore it from the Recycle Bin). Every path is checked
/// with [`safety::resolve`] again. The undo is recorded only when it worked.
pub fn undo(file: &Path, rules: &Rules, e: &Entry) -> Result<Undone, ToolError> {
    let io =
        |what: &str, err: std::io::Error| ToolError::new("undo_error", format!("{what}: {err}"));
    match e.op.as_str() {
        "move" | "rename" => {
            let now_at = safety::resolve(need(&e.to)?, rules)?;
            now_at.existing_plain()?.movable(rules)?;
            let back = safety::resolve(need(&e.path)?, rules)?;
            back.missing()?;
            safety::move_no_replace(&now_at.path, &back.path)
                .map_err(|x| io("cannot move it back", x))?;
        }
        "copy" | "create_folder" => {
            let made = if e.op == "copy" { &e.to } else { &e.path };
            let t = safety::resolve(need(made)?, rules)?;
            t.existing_plain()?.movable(rules)?;
            safety::recycle(&t.path).map_err(|x| io("cannot move it to the Recycle Bin", x))?;
        }
        "delete" => {}
        // apply_patch (tools::code::patch): the backup goes back over the file.
        "patch" => crate::tools::code::patch::undo_patch(file, rules, e)?,
        other => {
            return Err(ToolError::new(
                "journal_error",
                format!("unknown change `{other}`"),
            ));
        }
    }
    let _g = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    write_line(
        file,
        &Entry {
            id: uuid::Uuid::new_v4().simple().to_string(),
            ts: now(),
            op: "undo".into(),
            path: None,
            to: None,
            of: Some(e.id.clone()),
        },
    )
    .map_err(|x| {
        io(
            "the change was undone, but the journal could not be written",
            x,
        )
    })?;
    Ok(Undone {
        op: e.op.clone(),
        path: e.path.clone(),
        to: e.to.clone(),
        recycle_bin: e.op == "delete",
    })
}

/// `<data dir>\tools-journal.jsonl`.
pub fn path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}
