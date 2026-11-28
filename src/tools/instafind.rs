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
/// The most stdout / stderr read from the CLI; more kills the child.
const MAX_STDOUT: usize = 1024 * 1024;
const MAX_STDERR: usize = 16 * 1024;
/// Field limits for one hit (characters).
const MAX_PATH_CHARS: usize = 1024;
const MAX_NAME_CHARS: usize = 260;
const MAX_MODIFIED_CHARS: usize = 64;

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
    let p = Path::new(s);
    // Absolute, local, an existing file named like InstaFind: exactly this path is launched.
    (!s.is_empty() && is_instafind_exe(s) && p.is_absolute() && !super::is_remote(s) && p.is_file())
        .then(|| PathBuf::from(s))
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

/// At most `max` hits, each with sane field lengths. A hit whose path is too
/// long or holds control characters is dropped (it could not be a real file and
/// would corrupt the list the model reads); name and date are cut.
pub fn sanitize_hits(hits: Vec<Hit>, max: u32) -> Vec<Hit> {
    let cut = |s: String, n: usize| -> String {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        s.chars().take(n).collect()
    };
    hits.into_iter()
        .filter(|h| {
            !h.path.is_empty()
                && h.path.chars().count() <= MAX_PATH_CHARS
                && !h.path.chars().any(char::is_control)
        })
        .take(max as usize)
        .map(|mut h| {
            h.name = cut(h.name, MAX_NAME_CHARS);
            h.modified = cut(h.modified, MAX_MODIFIED_CHARS);
            h
        })
        .collect()
}

/// Reads `r` up to `cap` bytes; true when there was more.
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(
    r: R,
    cap: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    r.take(cap as u64 + 1).read_to_end(&mut buf).await?;
    let over = buf.len() > cap;
    buf.truncate(cap);
    Ok((buf, over))
}

/// Runs `cmd`, draining stdout and stderr with byte caps; the child is killed
/// when either overflows (or on timeout, via `kill_on_drop`). Returns the exit
/// code, stdout and stderr.
pub async fn collect(
    mut cmd: tokio::process::Command,
    out_cap: usize,
    err_cap: usize,
    timeout: Duration,
) -> std::io::Result<(Option<i32>, Vec<u8>, Vec<u8>)> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let (so, se) = (
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let work = async {
        let mut so = std::pin::pin!(read_capped(so, out_cap));
        let mut se = std::pin::pin!(read_capped(se, err_cap));
        let (mut out, mut err) = (None, None);
        while out.is_none() || err.is_none() {
            let over = tokio::select! {
                r = &mut so, if out.is_none() => { let (b, o) = r?; out = Some(b); o }
                r = &mut se, if err.is_none() => { let (b, o) = r?; err = Some(b); o }
            };
            if over {
                let _ = child.kill().await;
                return Err(std::io::Error::other("InstaFind wrote too much output"));
            }
        }
        let status = child.wait().await?;
        Ok((
            status.code(),
            out.unwrap_or_default(),
            err.unwrap_or_default(),
        ))
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "InstaFind timed out"))?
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
    cmd.args(args(query, max));
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let (code, stdout, stderr) = collect(cmd, MAX_STDOUT, MAX_STDERR, TIMEOUT).await?;
    match code {
        // 0 = results, 1 = none (InstaFind cli.rs exit codes).
        Some(0) | Some(1) => parse_output(&stdout)
            .map(|h| sanitize_hits(h, max))
            .map_err(|e| std::io::Error::other(e.message)),
        _ => {
            let err = String::from_utf8_lossy(&stderr);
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
            let picked = self.picked.clone();
            let exes = tokio::task::spawn_blocking(move || candidates(&picked)).await?;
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
    if ctx.tainted.load(std::sync::atomic::Ordering::SeqCst) {
        super::ask_user(
            ctx,
            json!({ "name": "search_files", "query": query }),
            "the user did not allow another search after a file was read",
        )
        .await?;
    }
    let hits = ctx.search.search(query, max).await.map_err(|e| {
        let m = format!("{e:#}");
        if m.contains(MISSING) {
            ToolError::new(
                "instafind_missing",
                // The UI's tool card shows the Store button (STORE_URL); the model only says
                // so, without links or file names it would copy raw into its reply.
                format!(
                    "{MISSING}. Tell the user, in their language, that file search needs the free \
                     InstaFind app (in Arabic: «بحث سريع») and that the card under this answer \
                     has the button to get it. Don't write any link, address or file name."
                ),
            )
        } else {
            ToolError::new("instafind_error", m)
        }
    })?;
    let hits = sanitize_hits(hits, max);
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
