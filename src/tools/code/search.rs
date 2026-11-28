//! `code_search`: names or text in the files of one folder (a small, literal,
//! case-insensitive grep). Links, hidden, system and protected folders are
//! skipped, and the usual build/dependency folders ([`SKIP_DIRS`]); files over
//! [`MAX_FILE`] or with a NUL byte (binary) are not read. Limits: [`MAX_DEPTH`]
//! levels, [`MAX_VISIT`] entries, [`TIME`], and `max` hits.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::tools::pc::safety::{self, Rules};

pub const MAX_DEPTH: usize = 12;
pub const MAX_VISIT: usize = 30_000;
pub const MAX_FILE: u64 = 1024 * 1024;
pub const TIME: Duration = Duration::from_secs(5);
/// A hit line is cut to this many characters.
pub const LINE_CHARS: usize = 200;

pub const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".next",
    "dist",
    "build",
    "obj",
];

#[derive(Debug, Default)]
pub struct Found {
    pub hits: Vec<String>,
    pub files: usize,
    /// A limit stopped the walk.
    pub cut: bool,
}

/// Every file and folder name (`names`) or text line containing `query`
/// (case folded) under `root`.
pub fn search(root: &Path, query: &str, names: bool, max: usize, rules: &Rules) -> Found {
    let q = query.to_lowercase();
    let start = Instant::now();
    let mut f = Found::default();
    let mut visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    'walk: while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            visited += 1;
            if visited > MAX_VISIT || start.elapsed() > TIME || f.hits.len() >= max {
                f.cut = true;
                break 'walk;
            }
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if safety::hidden_or_system(&meta) || safety::is_link(&meta) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if meta.is_dir() {
                if names && name.to_lowercase().contains(&q) {
                    f.hits.push(format!("{} [folder]", path.display()));
                }
                let skip = SKIP_DIRS.contains(&name.to_lowercase().as_str())
                    || safety::key(&path.to_string_lossy()).is_none_or(|k| rules.protected(&k));
                if !skip && depth + 1 < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if names {
                if name.to_lowercase().contains(&q) {
                    f.hits.push(path.display().to_string());
                }
                continue;
            }
            if meta.len() > MAX_FILE {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes[..bytes.len().min(8000)].contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let mut in_file = false;
            for (n, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&q) {
                    if !in_file {
                        in_file = true;
                        f.files += 1;
                    }
                    let shown = super::proc::cap(line.trim(), LINE_CHARS);
                    f.hits
                        .push(format!("{}:{}: {}", path.display(), n + 1, shown));
                    if f.hits.len() >= max {
                        f.cut = true;
                        break 'walk;
                    }
                }
            }
        }
    }
    if names {
        f.files = f.hits.len();
    }
    f
}
