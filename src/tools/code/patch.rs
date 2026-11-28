//! `apply_patch`: a unified diff for one text file, applied by context (the
//! `@@` line numbers are only hints). Line endings (CRLF or LF), a UTF-8 BOM and
//! the final newline are kept as the file had them. A diff whose only hunk adds
//! lines to an empty `-0,0` range creates a new file (create-new, never an
//! overwrite).
//!
//! Before a file is changed its old bytes are copied to
//! `<data dir>\code-backups\<id>-<hash>.bak` (`hash` = SHA-256 of the new content,
//! 16 hex digits), and the change is written to the PC tools' journal as
//! `patch` (path = the file, to = the backup). Undo ([`undo_patch`], called by
//! `pc::journal::undo`) puts the old bytes back, only while the file is still
//! exactly what the patch wrote. A new file is journalled as a `copy` (undo
//! moves it to the Recycle Bin), like the writing tools' files.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::tools::ToolError;
use crate::tools::pc::journal::Entry;
use crate::tools::pc::safety::{self, Rules};

/// Largest file a patch is applied to.
pub const MAX_FILE: u64 = 2 * 1024 * 1024;
pub const BACKUP_DIR: &str = "code-backups";

#[derive(Clone, Debug, PartialEq)]
pub struct Hunk {
    /// The old start line (1-based) from `@@ -a,b`, a hint only.
    pub old_start: usize,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError::new("bad_patch", msg)
}

/// The hunks of a unified diff for one file. Header lines (`diff`, `index`,
/// `---`, `+++`) are skipped; a second file in the diff is an error.
pub fn parse(diff: &str) -> Result<Vec<Hunk>, ToolError> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut files = 0;
    let mut cur: Option<Hunk> = None;
    let mut lines: Vec<&str> = diff
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    if lines.last() == Some(&"") {
        lines.pop(); // the diff's own final newline
    }
    let mut skip = false;
    for (i, &line) in lines.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        // A file header: `--- a/x` followed by `+++ b/x`.
        if line.starts_with("--- ") && lines.get(i + 1).is_some_and(|n| n.starts_with("+++ ")) {
            files += 1;
            if files > 1 {
                return Err(bad(
                    "the diff changes more than one file; send one apply_patch per file",
                ));
            }
            if let Some(h) = cur.take() {
                hunks.push(h);
            }
            skip = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("@@") {
            if let Some(h) = cur.take() {
                hunks.push(h);
            }
            let old_start = rest
                .trim()
                .strip_prefix('-')
                .and_then(|r| r.split([',', ' ']).next())
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(|| bad("a hunk header must look like @@ -12,5 +12,6 @@"))?;
            cur = Some(Hunk {
                old_start,
                old: Vec::new(),
                new: Vec::new(),
            });
            continue;
        }
        let Some(h) = cur.as_mut() else {
            continue; // text before the first hunk (diff --git, index …)
        };
        if line.starts_with('\\') {
            continue; // "\ No newline at end of file"
        }
        match line.chars().next() {
            Some(' ') => {
                h.old.push(line[1..].to_string());
                h.new.push(line[1..].to_string());
            }
            Some('-') => h.old.push(line[1..].to_string()),
            Some('+') => h.new.push(line[1..].to_string()),
            // An empty line inside a hunk: an empty context line (editors strip the space).
            None => {
                h.old.push(String::new());
                h.new.push(String::new());
            }
            _ => {
                return Err(bad(format!(
                    "a hunk line must start with ' ', '-' or '+': {}",
                    crate::tools::code::proc::cap(line, 80)
                )));
            }
        }
    }
    if let Some(h) = cur {
        hunks.push(h);
    }
    if hunks.is_empty() {
        return Err(bad("no hunk found; send a unified diff with @@ lines"));
    }
    if hunks.iter().all(|h| h.old == h.new) {
        return Err(bad("the diff changes nothing"));
    }
    Ok(hunks)
}

/// The text of a file, split for patching.
struct Text {
    bom: bool,
    crlf: bool,
    final_newline: bool,
    lines: Vec<String>,
}

fn split(bytes: &[u8]) -> Result<Text, ToolError> {
    let (bom, body) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    let s = std::str::from_utf8(body).map_err(|_| {
        ToolError::new(
            "not_text",
            "the file is not UTF-8 text; Lemon patches text files only",
        )
    })?;
    let crlf = s.contains("\r\n");
    let final_newline = s.ends_with('\n');
    let core = s.strip_suffix('\n').unwrap_or(s);
    let lines = if s.is_empty() {
        Vec::new()
    } else {
        core.split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect()
    };
    Ok(Text {
        bom,
        crlf,
        final_newline,
        lines,
    })
}

fn join(t: &Text) -> Vec<u8> {
    let nl = if t.crlf { "\r\n" } else { "\n" };
    let mut s = t.lines.join(nl);
    if t.final_newline && !t.lines.is_empty() {
        s.push_str(nl);
    }
    let mut out = Vec::with_capacity(s.len() + 3);
    if t.bom {
        out.extend_from_slice(b"\xEF\xBB\xBF");
    }
    out.extend_from_slice(s.as_bytes());
    out
}

/// Where `old` occurs in `lines` at or after `from`, nearest to `hint`: exact
/// first, then ignoring trailing spaces.
fn find(lines: &[String], old: &[String], from: usize, hint: usize) -> Option<usize> {
    if old.is_empty() {
        return Some(hint.clamp(from, lines.len()));
    }
    if old.len() > lines.len() {
        return None;
    }
    let last = lines.len() - old.len();
    if from > last {
        return None;
    }
    let mut order: Vec<usize> = (from..=last).collect();
    order.sort_by_key(|&i| i.abs_diff(hint));
    let exact = |i: usize| lines[i..i + old.len()] == *old;
    let loose = |i: usize| {
        lines[i..i + old.len()]
            .iter()
            .zip(old)
            .all(|(a, b)| a.trim_end() == b.trim_end())
    };
    order
        .iter()
        .copied()
        .find(|&i| exact(i))
        .or_else(|| order.iter().copied().find(|&i| loose(i)))
}

/// `bytes` with `hunks` applied; counts of (added, removed) lines.
pub fn apply(bytes: &[u8], hunks: &[Hunk]) -> Result<(Vec<u8>, usize, usize), ToolError> {
    let mut t = split(bytes)?;
    let (mut added, mut removed) = (0, 0);
    let mut from = 0usize;
    let mut shift: isize = 0;
    for (n, h) in hunks.iter().enumerate() {
        let hint = (h.old_start.saturating_sub(1) as isize + shift).max(0) as usize;
        let at = find(&t.lines, &h.old, from, hint).ok_or_else(|| {
            ToolError::new(
                "patch_mismatch",
                format!(
                    "hunk {} does not match the file (its context and '-' lines must be the file's current text); read the file again and send a new diff",
                    n + 1
                ),
            )
        })?;
        t.lines.splice(at..at + h.old.len(), h.new.iter().cloned());
        from = at + h.new.len();
        shift += h.new.len() as isize - h.old.len() as isize;
        let common = h.old.iter().filter(|l| h.new.contains(l)).count();
        removed += h.old.len() - common;
        added += h.new.len() - common;
    }
    if t.lines.is_empty() {
        t.final_newline = false;
    } else if bytes.is_empty() {
        t.final_newline = true;
    }
    Ok((join(&t), added, removed))
}

/// The diff creates a new file: one hunk `@@ -0,0 …` with only added lines.
pub fn creates_file(hunks: &[Hunk]) -> bool {
    hunks.len() == 1 && hunks[0].old.is_empty() && hunks[0].old_start == 0
}

pub fn short_hash(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The backup folder next to the journal (`<data dir>\code-backups`).
pub fn backup_dir(journal: &Path) -> PathBuf {
    journal.parent().unwrap_or(Path::new(".")).join(BACKUP_DIR)
}

/// Writes `bytes` over `path` through a temp file in the same folder (a failed
/// write leaves the old file as it was).
pub fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(
        ".{name}.lemon-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let r = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = r.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Saves the old bytes; returns the backup's path. `new_bytes` names it.
pub fn backup(journal: &Path, old: &[u8], new_bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let dir = backup_dir(journal);
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!(
        "{}-{}.bak",
        uuid::Uuid::new_v4().simple(),
        short_hash(new_bytes)
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)?;
    f.write_all(old)?;
    f.sync_all()?;
    Ok(p)
}

/// Undo of a `patch` journal entry: the backup goes back over the file, while
/// the file is still what the patch wrote. Called by `pc::journal::undo`.
pub fn undo_patch(journal: &Path, rules: &Rules, e: &Entry) -> Result<(), ToolError> {
    let incomplete = || ToolError::new("journal_error", "the journal line is incomplete");
    let file = safety::resolve(e.path.as_deref().ok_or_else(incomplete)?, rules)?;
    file.existing_plain()?;
    let bak = PathBuf::from(e.to.as_deref().ok_or_else(incomplete)?);
    let dir = backup_dir(journal);
    let in_dir = bak.parent().is_some_and(|p| {
        safety::canonical(p).ok() == safety::canonical(&dir).ok() && safety::canonical(&dir).is_ok()
    });
    let hash = bak
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('-'))
        .map(|(_, h)| h.to_string());
    let (true, Some(hash)) = (in_dir, hash) else {
        return Err(ToolError::new(
            "journal_error",
            "the backup of this change is not Lemon's",
        ));
    };
    let now = std::fs::read(&file.path)
        .map_err(|x| ToolError::new("undo_error", format!("cannot read the file: {x}")))?;
    if short_hash(&now) != hash {
        return Err(ToolError::new(
            "changed_since",
            "the file was changed after the patch; Lemon does not overwrite those changes",
        ));
    }
    let old = std::fs::read(&bak)
        .map_err(|x| ToolError::new("undo_error", format!("the backup is gone: {x}")))?;
    replace(&file.path, &old)
        .map_err(|x| ToolError::new("undo_error", format!("cannot restore the file: {x}")))
}
