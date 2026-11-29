//! «التحكم بالملفات» (PC tools, Lemon 3.1; setting `kiwi_pc_tools`, inside the
//! Kiwi tools switch): the model may look at and change the user's files when the
//! user asks, as Kiwi tools.
//!
//! - Look (no card, unless a file's text is already in the turn, see
//!   [`super::Ctx::tainted`]): `list_folder`, `find_files`.
//! - Change (always a card, whatever the model says): `open_path`,
//!   `create_folder`, `copy_path`, `move_path`, `rename_path`, `delete_path`
//!   (Recycle Bin only), `launch_app` (a fixed list, [`APPS`]; the PC tools
//!   never run a shell: commands run only through `run_powershell`/`run_code`
//!   in [`super::code`], behind their own switch and cards), `undo_last`.
//! - `read_file` (in [`super::readfile`]) may then read any allowed path: with
//!   no card inside the folders the user allowed, with a card elsewhere.
//!
//! Paths go through [`safety::resolve`]; every change is written to the
//! [`journal`] after it succeeded, so `undo_last` (and the UI's undo button,
//! `POST /tools/undo`) can reverse it.

pub mod journal;
pub mod safety;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Ctx, Done, Tool, ToolError, ask_user, wrap_data};
use safety::{Rules, Target};

/// What the PC tools of one turn may use (`None` on [`Ctx`] = the switch is off).
#[derive(Clone, Debug)]
pub struct Pc {
    pub rules: Rules,
    /// Folders the user allowed for reading without a card ([`safety::key`]s).
    pub allowed: Vec<String>,
    pub journal: PathBuf,
}

impl Pc {
    /// `key` is inside one of the allowed folders.
    pub fn in_allowed(&self, key: &str) -> bool {
        self.allowed.iter().any(|f| safety::within(key, f))
    }
}

/// A folder the user may allow: an existing local folder, not a drive root,
/// not protected. Returns its canonical path.
pub fn allowable_folder(raw: &str, rules: &Rules) -> Result<PathBuf, ToolError> {
    let t = safety::resolve(raw, rules)?;
    if safety::is_drive_root(&t.shown()) || rules.holds_protected(&t.key) {
        return Err(ToolError::new(
            "fixed_folder",
            "a whole drive, or a folder that holds app or system data, cannot be allowed",
        ));
    }
    t.existing_plain()?;
    if !t.is_dir() {
        return Err(ToolError::new("not_folder", "this is a file, not a folder"));
    }
    Ok(t.path)
}

pub const MAX_LIST: usize = 500;
pub const MAX_FOUND: usize = 30;
const MAX_VISIT: usize = 20_000;
const MAX_DEPTH: usize = 8;
const FIND_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// `launch_app` names → what is opened. Exact names only; nothing the model
/// writes is passed on.
pub const APPS: &[(&str, &str)] = &[
    ("calculator", "%SYSTEM%\\calc.exe"),
    ("notepad", "%SYSTEM%\\notepad.exe"),
    ("paint", "%SYSTEM%\\mspaint.exe"),
    ("explorer", "%WINDOWS%\\explorer.exe"),
    ("task_manager", "%SYSTEM%\\Taskmgr.exe"),
    ("settings", "ms-settings:"),
    ("settings_display", "ms-settings:display"),
    ("settings_sound", "ms-settings:sound"),
    ("settings_bluetooth", "ms-settings:bluetooth"),
    ("settings_network", "ms-settings:network"),
    ("settings_wifi", "ms-settings:network-wifi"),
    ("settings_battery", "ms-settings:batterysaver"),
    ("settings_update", "ms-settings:windowsupdate"),
    ("settings_apps", "ms-settings:appsfeatures"),
    ("settings_language", "ms-settings:regionlanguage"),
    ("settings_date_time", "ms-settings:dateandtime"),
    ("settings_privacy", "ms-settings:privacy"),
];

/// What `launch_app` opens for `name`, or `None` when it is not on the list.
pub fn app_target(name: &str) -> Option<PathBuf> {
    let (_, t) = APPS.iter().find(|(n, _)| *n == name)?;
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    Some(if let Some(rest) = t.strip_prefix("%SYSTEM%\\") {
        windows.join("System32").join(rest)
    } else if let Some(rest) = t.strip_prefix("%WINDOWS%\\") {
        windows.join(rest)
    } else {
        PathBuf::from(t)
    })
}

pub fn description(t: Tool) -> &'static str {
    match t {
        Tool::ListFolder => {
            "List a folder on this PC (عرض محتويات مجلد): names, type, size and date, at most \
             500 entries. `path` is a full path such as C:\\Users\\name\\Documents."
        }
        Tool::FindFiles => {
            "Find files and folders by name inside one folder and its subfolders (بحث بالاسم داخل \
             مجلد). `folder` defaults to the user's home folder. Prefer search_files (InstaFind) \
             for a search of the whole PC."
        }
        Tool::OpenPath => {
            "Open a file with its default app, or a folder in Explorer (فتح ملف أو مجلد). \
             Programs and scripts are not opened. The user is asked first."
        }
        Tool::CreateFolder => {
            "Create a new folder (إنشاء مجلد). `path` is the full path of the new folder; its \
             parent must exist. The user is asked first."
        }
        Tool::CopyPath => {
            "Copy a file or folder into another folder (نسخ). Never replaces anything that \
             exists. The user is asked first."
        }
        Tool::MovePath => {
            "Move a file or folder into another folder (نقل). Never replaces anything that \
             exists. The user is asked first."
        }
        Tool::RenamePath => {
            "Rename a file or folder (إعادة تسمية). `new_name` is the new name only, not a path. \
             The user is asked first."
        }
        Tool::DeletePath => {
            "Move a file or folder to the Recycle Bin (حذف إلى سلة المحذوفات); nothing is deleted \
             for good. The user is asked first."
        }
        Tool::LaunchApp => {
            "Open a Windows app or a Settings page from a fixed list (تشغيل تطبيق أو صفحة \
             إعدادات). The user is asked first."
        }
        Tool::UndoLast => {
            "Undo the last change the PC tools made (تراجع عن آخر تغيير): a move or rename goes \
             back, a copy or a new folder goes to the Recycle Bin. The user is asked first."
        }
        _ => "",
    }
}

fn path_prop(what: &str) -> Value {
    json!({ "type": "string", "minLength": 2, "maxLength": 1024, "description": what })
}

pub fn schema(t: Tool) -> Value {
    let one = |what: &str| {
        json!({
            "type": "object",
            "properties": { "path": path_prop(what) },
            "required": ["path"],
            "additionalProperties": false
        })
    };
    match t {
        Tool::ListFolder => one("Full path of the folder"),
        Tool::OpenPath => one("Full path of the file or folder"),
        Tool::CreateFolder => one("Full path of the new folder"),
        Tool::DeletePath => one("Full path of the file or folder"),
        Tool::FindFiles => json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "minLength": 1, "maxLength": 100,
                           "description": "Words in the name (all must match)" },
                "folder": path_prop("Full path of the folder to search (default: home folder)")
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        Tool::CopyPath | Tool::MovePath => json!({
            "type": "object",
            "properties": {
                "path": path_prop("Full path of the file or folder"),
                "to_folder": path_prop("Full path of the folder it goes into")
            },
            "required": ["path", "to_folder"],
            "additionalProperties": false
        }),
        Tool::RenamePath => json!({
            "type": "object",
            "properties": {
                "path": path_prop("Full path of the file or folder"),
                "new_name": { "type": "string", "minLength": 1, "maxLength": 200,
                              "description": "The new name only, e.g. report-2026.pdf" }
            },
            "required": ["path", "new_name"],
            "additionalProperties": false
        }),
        Tool::LaunchApp => json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "enum": APPS.iter().map(|(n, _)| *n).collect::<Vec<_>>() }
            },
            "required": ["name"],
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

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ToolError::new("tool_error", e.to_string()))?
}

fn is_tainted(ctx: &Ctx) -> bool {
    ctx.tainted.load(std::sync::atomic::Ordering::SeqCst)
}

/// Runs one PC tool (arguments already validated by the schema).
pub async fn run(tool: Tool, ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    match tool {
        Tool::ListFolder => list_folder(ctx, pc, args).await,
        Tool::FindFiles => find_files(ctx, pc, args).await,
        Tool::OpenPath => open_path(ctx, pc, args).await,
        Tool::CreateFolder => create_folder(ctx, pc, args).await,
        Tool::CopyPath | Tool::MovePath => copy_or_move(tool, ctx, pc, args).await,
        Tool::RenamePath => rename_path(ctx, pc, args).await,
        Tool::DeletePath => delete_path(ctx, pc, args).await,
        Tool::LaunchApp => launch_app(ctx, args).await,
        Tool::UndoLast => undo_last(ctx, pc).await,
        _ => Err(ToolError::new("unknown_tool", "not a PC tool")),
    }
}

fn resolve_in(raw: String, rules: Rules) -> impl FnOnce() -> Result<Target, ToolError> {
    move || safety::resolve(&raw, &rules)
}

fn modified(meta: &std::fs::Metadata) -> String {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| super::reminder::from_unix(d.as_secs() as i64).iso())
        .unwrap_or_default()
}

/// One listing line: `name | folder|file | size | modified`.
fn entry_line(name: &str, meta: &std::fs::Metadata) -> String {
    if meta.is_dir() {
        format!("{name} | folder | modified {}", modified(meta))
    } else {
        format!(
            "{name} | file | {} bytes | modified {}",
            meta.len(),
            modified(meta)
        )
    }
}

/// The folder's entries (no hidden or system ones), sorted folders first, at most [`MAX_LIST`].
pub fn list(dir: &Path) -> Result<(Vec<String>, usize), ToolError> {
    let rd = std::fs::read_dir(dir)
        .map_err(|e| ToolError::new("read_error", format!("cannot list the folder: {e}")))?;
    let mut items: Vec<(bool, String, String)> = Vec::new();
    let mut total = 0usize;
    for entry in rd.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if safety::hidden_or_system(&meta) {
            continue;
        }
        total += 1;
        if items.len() < MAX_LIST {
            let name = entry.file_name().to_string_lossy().into_owned();
            let line = entry_line(&name, &meta);
            items.push((!meta.is_dir(), name.to_lowercase(), line));
        }
    }
    items.sort();
    Ok((items.into_iter().map(|(_, _, l)| l).collect(), total))
}

async fn list_folder(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let t = blocking(resolve_in(arg(args, "path").into(), pc.rules.clone())).await?;
    t.existing_plain()?;
    if !t.is_dir() {
        return Err(ToolError::new(
            "not_folder",
            "this is a file; use read_file for its text",
        ));
    }
    if is_tainted(ctx) && !pc.in_allowed(&t.key) {
        ask_user(
            ctx,
            json!({ "name": "list_folder", "path": t.shown() }),
            "the user did not allow listing this folder after a file was read",
        )
        .await?;
    }
    let dir = t.path.clone();
    let (lines, total) = blocking(move || list(&dir)).await?;
    let mut body = if lines.is_empty() {
        "(empty folder)".to_string()
    } else {
        lines.join("\n")
    };
    if total > lines.len() {
        body.push_str(&format!("\n[… {} more not shown]", total - lines.len()));
    }
    Ok(Done {
        content: wrap_data(
            &format!("محتويات المجلد {}", t.shown()),
            &format!("Contents of the folder {}", t.shown()),
            &body,
        ),
        ui: json!({ "path": t.shown(), "count": total, "truncated": total > lines.len() }),
    })
}

/// Names under `root` that contain every word of `query` (case folded), walking
/// at most [`MAX_DEPTH`] levels, [`MAX_VISIT`] entries and [`FIND_TIME`]; links,
/// hidden, system and protected folders are skipped.
pub fn find(root: &Path, query: &str, rules: &Rules) -> (Vec<String>, bool) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let start = std::time::Instant::now();
    let mut found = Vec::new();
    let mut visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut cut = false;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited > MAX_VISIT || start.elapsed() > FIND_TIME || found.len() >= MAX_FOUND {
                cut = true;
                break;
            }
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if safety::hidden_or_system(&meta) || safety::is_link(&meta) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if words.iter().all(|w| name.contains(w.as_str())) {
                found.push(format!(
                    "{}{}",
                    entry.path().display(),
                    if meta.is_dir() { " [folder]" } else { "" }
                ));
            }
            if meta.is_dir() && depth + 1 < MAX_DEPTH {
                let protected = safety::key(&entry.path().to_string_lossy())
                    .is_none_or(|k| rules.protected(&k));
                if !protected {
                    stack.push((entry.path(), depth + 1));
                }
            }
        }
        if cut {
            break;
        }
    }
    (found, cut)
}

async fn find_files(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let query = arg(args, "query").to_string();
    let folder = match arg(args, "folder") {
        "" => dirs::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .ok_or_else(|| ToolError::new("not_found", "no home folder"))?,
        f => f.to_string(),
    };
    let t = blocking(resolve_in(folder, pc.rules.clone())).await?;
    t.existing_plain()?;
    if !t.is_dir() {
        return Err(ToolError::new("not_folder", "`folder` must be a folder"));
    }
    if is_tainted(ctx) && !pc.in_allowed(&t.key) {
        ask_user(
            ctx,
            json!({ "name": "find_files", "query": query, "path": t.shown() }),
            "the user did not allow another search after a file was read",
        )
        .await?;
    }
    let (root, q, rules) = (t.path.clone(), query.clone(), pc.rules.clone());
    let (found, cut) = blocking(move || Ok(find(&root, &q, &rules))).await?;
    let mut body = if found.is_empty() {
        "(nothing found)".to_string()
    } else {
        found.join("\n")
    };
    if cut {
        body.push_str("\n[the search stopped at its limit; search a smaller folder for more]");
    }
    Ok(Done {
        content: wrap_data("نتائج بحث عن ملفات", "File search results", &body),
        ui: json!({ "query": query, "path": t.shown(), "count": found.len() }),
    })
}

async fn open_path(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let t = blocking(resolve_in(arg(args, "path").into(), pc.rules.clone())).await?;
    t.existing_plain()?;
    if !t.is_dir() && safety::is_runnable(&t.path) {
        return Err(ToolError::new(
            "runnable",
            "programs, scripts and shortcuts are not opened by Lemon; the user can open them in Explorer",
        ));
    }
    ask_user(
        ctx,
        json!({ "name": "open_path", "path": t.shown(), "is_dir": t.is_dir() }),
        "the user did not want to open it",
    )
    .await?;
    let p = t.path.clone();
    blocking(move || {
        safety::shell_open(p.as_os_str()).map_err(|e| ToolError::new("open_error", e.to_string()))
    })
    .await?;
    Ok(Done {
        content: json!({ "opened": t.shown() }).to_string(),
        ui: json!({ "path": t.shown() }),
    })
}

/// Writes the journal line: its id, or a warning (the change itself stays).
fn journal(pc: &Pc, op: &str, path: &Path, to: Option<&Path>) -> Result<String, String> {
    journal::record(&pc.journal, op, path, to)
        .map(|e| e.id)
        .map_err(|e| format!("the change was made, but it could not be saved for undo: {e}"))
}

fn changed(what: Value, recorded: Result<String, String>, ui: Value) -> Done {
    let mut content = what;
    content["undo"] = json!(if recorded.is_ok() {
        "the user can undo this change (undo_last, or the undo button)"
    } else {
        "this change cannot be undone by Lemon"
    });
    let mut ui = ui;
    ui["undoable"] = json!(recorded.is_ok());
    match recorded {
        // The UI's undo button undoes this entry only (`POST /tools/undo {id}`).
        Ok(id) => ui["journal_id"] = json!(id),
        Err(w) => content["warning"] = json!(w),
    }
    Done {
        content: content.to_string(),
        ui,
    }
}

async fn create_folder(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let t = blocking(resolve_in(arg(args, "path").into(), pc.rules.clone())).await?;
    t.missing()?;
    let name = t
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !safety::valid_name(&name) {
        return Err(ToolError::new(
            "bad_name",
            "the folder name has characters Windows does not allow",
        ));
    }
    ask_user(
        ctx,
        json!({ "name": "create_folder", "path": t.shown() }),
        "the user did not want this folder",
    )
    .await?;
    let p = t.path.clone();
    blocking(move || {
        std::fs::create_dir(&p)
            .map_err(|e| ToolError::new("write_error", format!("cannot create the folder: {e}")))
    })
    .await?;
    let w = journal(pc, "create_folder", &t.path, None);
    Ok(changed(
        json!({ "created": t.shown() }),
        w,
        json!({ "path": t.shown() }),
    ))
}

async fn copy_or_move(tool: Tool, ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let is_move = tool == Tool::MovePath;
    let (raw, to_raw, rules) = (
        arg(args, "path").to_string(),
        arg(args, "to_folder").to_string(),
        pc.rules.clone(),
    );
    let (src, dest) = blocking(move || {
        let src = safety::resolve(&raw, &rules)?;
        src.existing_plain()?;
        if is_move {
            src.movable(&rules)?;
        }
        let folder = safety::resolve(&to_raw, &rules)?;
        folder.existing_plain()?;
        if !folder.is_dir() {
            return Err(ToolError::new("not_folder", "`to_folder` must be a folder"));
        }
        if safety::within(&folder.key, &src.key) {
            return Err(ToolError::new(
                "bad_path",
                "a folder cannot go inside itself",
            ));
        }
        let name = src.path.file_name().unwrap_or_default();
        let dest = safety::resolve(&folder.path.join(name).to_string_lossy(), &rules)?;
        dest.missing()?;
        Ok((src, dest))
    })
    .await?;
    let name = tool.name();
    ask_user(
        ctx,
        json!({ "name": name, "path": src.shown(), "to": dest.shown(), "is_dir": src.is_dir() }),
        if is_move {
            "the user did not want this move"
        } else {
            "the user did not want this copy"
        },
    )
    .await?;
    let (from, to) = (src.path.clone(), dest.path.clone());
    blocking(move || {
        if is_move {
            safety::move_no_replace(&from, &to)
                .map_err(|e| ToolError::new("move_error", format!("cannot move: {e}")))
        } else {
            safety::copy_tree(&from, &to)
        }
    })
    .await?;
    let op = if is_move { "move" } else { "copy" };
    let w = journal(pc, op, &src.path, Some(&dest.path));
    Ok(changed(
        json!({ "done": op, "from": src.shown(), "to": dest.shown() }),
        w,
        json!({ "path": src.shown(), "to": dest.shown() }),
    ))
}

async fn rename_path(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let new_name = args
        .get("new_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !safety::valid_name(&new_name) {
        return Err(ToolError::new(
            "bad_name",
            "new_name must be a plain name (no \\ / : * ? \" < > |, not CON, NUL…), not a path",
        ));
    }
    let (raw, rules) = (arg(args, "path").to_string(), pc.rules.clone());
    let nn = new_name.clone();
    let (src, dest) = blocking(move || {
        let src = safety::resolve(&raw, &rules)?;
        src.existing_plain()?.movable(&rules)?;
        let parent = src.path.parent().unwrap_or(Path::new(""));
        let dest = safety::resolve(&parent.join(&nn).to_string_lossy(), &rules)?;
        dest.missing()?;
        Ok((src, dest))
    })
    .await?;
    ask_user(
        ctx,
        json!({ "name": "rename_path", "path": src.shown(), "to": dest.shown(), "new_name": new_name }),
        "the user did not want this rename",
    )
    .await?;
    let (from, to) = (src.path.clone(), dest.path.clone());
    blocking(move || {
        safety::move_no_replace(&from, &to)
            .map_err(|e| ToolError::new("move_error", format!("cannot rename: {e}")))
    })
    .await?;
    let w = journal(pc, "rename", &src.path, Some(&dest.path));
    Ok(changed(
        json!({ "renamed": src.shown(), "to": dest.shown() }),
        w,
        json!({ "path": src.shown(), "to": dest.shown() }),
    ))
}

async fn delete_path(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let (raw, rules) = (arg(args, "path").to_string(), pc.rules.clone());
    let t = blocking(move || {
        let t = safety::resolve(&raw, &rules)?;
        t.existing_plain()?.movable(&rules)?;
        if !safety::on_fixed_drive(&t.path) {
            return Err(ToolError::new(
                "no_recycle_bin",
                "this drive has no Recycle Bin (a USB stick or memory card); Lemon does not delete there",
            ));
        }
        Ok(t)
    })
    .await?;
    ask_user(
        ctx,
        json!({ "name": "delete_path", "path": t.shown(), "is_dir": t.is_dir() }),
        "the user did not want this deleted",
    )
    .await?;
    let p = t.path.clone();
    blocking(move || {
        safety::recycle(&p).map_err(|e| {
            ToolError::new(
                "delete_error",
                format!("cannot move it to the Recycle Bin: {e}"),
            )
        })
    })
    .await?;
    let _ = journal(pc, "delete", &t.path, None);
    Ok(Done {
        content: json!({
            "recycled": t.shown(),
            "undo": "it is in the Recycle Bin; the user can restore it from there",
        })
        .to_string(),
        ui: json!({ "path": t.shown() }),
    })
}

async fn launch_app(ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    let name = arg(args, "name").to_string();
    let target = app_target(&name)
        .ok_or_else(|| ToolError::new("bad_arguments", "name: not on the list of apps"))?;
    ask_user(
        ctx,
        json!({ "name": "launch_app", "app": name }),
        "the user did not want this app opened",
    )
    .await?;
    blocking(move || {
        safety::shell_open(target.as_os_str())
            .map_err(|e| ToolError::new("open_error", e.to_string()))
    })
    .await?;
    Ok(Done {
        content: json!({ "opened": name }).to_string(),
        ui: json!({ "app": name }),
    })
}

async fn undo_last(ctx: &Ctx, pc: &Pc) -> Result<Done, ToolError> {
    let file = pc.journal.clone();
    let last = blocking(move || Ok(journal::last_change(&file)))
        .await?
        .ok_or_else(|| ToolError::new("nothing_to_undo", "there is no change to undo"))?;
    ask_user(
        ctx,
        json!({ "name": "undo_last", "op": last.op, "path": last.path, "to": last.to }),
        "the user did not want this undone",
    )
    .await?;
    let (file, rules) = (pc.journal.clone(), pc.rules.clone());
    let done = blocking(move || journal::undo(&file, &rules, &last)).await?;
    let note = if done.recycle_bin {
        "that change was a delete: tell the user to restore it from the Recycle Bin (سلة المحذوفات)"
    } else {
        "the change was undone"
    };
    Ok(Done {
        content: json!({ "undone": done.op, "path": done.path, "to": done.to, "note": note })
            .to_string(),
        ui: json!({ "op": done.op, "path": done.path, "to": done.to, "recycle_bin": done.recycle_bin }),
    })
}

#[cfg(test)]
mod tests;
