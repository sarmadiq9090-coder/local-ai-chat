//! `search_files`: InstaFind's command line (`src/cli.rs` in the InstaFind repo),
//! `instafind.exe -s <query> -n <max> --json`, run with an argument vector,
//! never through a shell. InstaFind writes to redirected pipes even when its
//! parent (Lemon) has no console (`cli.rs` `Writer::pair`).
//!
//! Which exe: (a) the Store alias `%LOCALAPPDATA%\Microsoft\WindowsApps\instafind.exe`;
//! (b) a `bahth.exe` the user picked once in Settings (`instafind_path`). When
//! the alias exists but cannot be started (for example from a packaged app),
//! (b) is tried. With neither, the tool answers `instafind_missing` and the UI
//! shows the Store link [`STORE_URL`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, Done, Search, ToolError, wrap_data};
use crate::engine::BoxFut;

/// InstaFind's Store page (accepted by `more_from::is_store_uri`, so the window opens it).
pub const STORE_URL: &str = "ms-windows-store://pdp/?productid=9MTK4KMFQ657";
/// A search that takes longer is stopped.
const TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_MAX: u32 = 10;

/// One result of `--json` (InstaFind `cli.rs` `write_hits`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Hit {
    pub path: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: String,
    #[serde(default)]
    pub is_dir: bool,
}

/// `path`'s file name is InstaFind's exe (`bahth.exe`, or the alias name); empty is allowed.
pub fn is_instafind_exe(path: &str) -> bool {
    let path = path.trim();
    path.is_empty()
        || Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| {
                n.eq_ignore_ascii_case("bahth.exe") || n.eq_ignore_ascii_case("instafind.exe")
            })
}

/// The Store alias, when installed. Aliases are reparse points that
/// `metadata` cannot follow, so `symlink_metadata` is used.
pub fn store_alias() -> Option<PathBuf> {
    let alias = dirs::data_local_dir()?.join(r"Microsoft\WindowsApps\instafind.exe");
    std::fs::symlink_metadata(&alias).is_ok().then_some(alias)
}

/// The user-picked exe from Settings, when it still exists.
pub fn picked_exe(setting: &str) -> Option<PathBuf> {
    let s = setting.trim();
    (!s.is_empty() && is_instafind_exe(s) && Path::new(s).is_file()).then(|| PathBuf::from(s))
}

/// The exes to try, in order: the alias, then the picked one.
pub fn candidates(setting: &str) -> Vec<PathBuf> {
    store_alias()
        .into_iter()
        .chain(picked_exe(setting))
        .collect()
}

/// Parse `--json` output (`[]` when nothing matched).
pub fn parse_output(stdout: &[u8]) -> Result<Vec<Hit>, ToolError> {
    let text = String::from_utf8_lossy(stdout);
    let text = text.trim().trim_start_matches('\u{feff}');
    serde_json::from_str(text).map_err(|e| {
        ToolError::new(
            "instafind_error",
            format!("unexpected InstaFind output: {e}"),
        )
    })
}

/// The argument vector for one search (no shell, so no quoting is needed).
pub fn args(query: &str, max: u32) -> Vec<String> {
    vec![
        "-s".into(),
        query.into(),
        "-n".into(),
        max.to_string(),
        "--json".into(),
    ]
}

async fn run_exe(exe: &Path, query: &str, max: u32) -> Result<Vec<Hit>, std::io::Error> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(args(query, max))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(TIMEOUT, cmd.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "InstaFind timed out"))??;
    match out.status.code() {
        // 0 = results, 1 = none (InstaFind cli.rs exit codes).
        Some(0) | Some(1) => {
            parse_output(&out.stdout).map_err(|e| std::io::Error::other(e.message))
        }
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = crate::engine::truncate(err.trim(), 400);
            Err(std::io::Error::other(format!("InstaFind: {err}")))
        }
    }
}

/// [`Search`] with InstaFind's CLI.
pub struct InstaFind {
    /// The `instafind_path` setting.
    pub picked: String,
}

impl Search for InstaFind {
    fn search<'a>(&'a self, query: &'a str, max: u32) -> BoxFut<'a, Vec<Hit>> {
        Box::pin(async move {
            let exes = candidates(&self.picked);
            anyhow::ensure!(!exes.is_empty(), MISSING);
            let mut last = None;
            for exe in exes {
                match run_exe(&exe, query, max).await {
                    Ok(hits) => return Ok(hits),
                    // Not startable (e.g. an alias from a packaged app): try the next one.
                    Err(e) if e.kind() != std::io::ErrorKind::Other => last = Some(e),
                    Err(e) => return Err(e.into()),
                }
            }
            Err(last.map_or_else(|| anyhow::anyhow!(MISSING), Into::into))
        })
    }
}

const MISSING: &str = "InstaFind is not installed";

/// Run `search_files` (arguments already validated).
pub async fn run(ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    let query = args["query"].as_str().unwrap_or_default().trim();
    let max = args
        .get("max")
        .and_then(Value::as_f64)
        .map_or(DEFAULT_MAX, |m| m as u32)
        .clamp(1, 20);
    let hits = ctx.search.search(query, max).await.map_err(|e| {
        let m = format!("{e:#}");
        if m.contains(MISSING) {
            ToolError::new(
                "instafind_missing",
                format!("{MISSING}. Tell the user to install InstaFind from the Microsoft Store ({STORE_URL}) or to choose bahth.exe in Settings ▸ Kiwi tools."),
            )
        } else {
            ToolError::new("instafind_error", m)
        }
    })?;
    super::remember_found(
        &ctx.conversation_id,
        hits.iter().filter(|h| !h.is_dir).map(|h| h.path.as_str()),
    );
    let list = if hits.is_empty() {
        "(no files found)".to_string()
    } else {
        hits.iter()
            .map(|h| {
                let kind = if h.is_dir { " [folder]" } else { "" };
                let size = h.size.map(|s| format!(" | {s} bytes")).unwrap_or_default();
                format!("{}{kind}{size} | modified {}", h.path, h.modified)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok(Done {
        content: wrap_data("نتائج بحث عن ملفات", "File search results", &list),
        ui: json!({
            "query": query,
            "count": hits.len(),
            "paths": hits.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(),
        }),
    })
}
