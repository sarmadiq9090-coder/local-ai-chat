//! Kiwi tools (experimental, setting `kiwi_tools`): the chat turn with tools,
//! the confirmation-card answers, the file pickers and the reminders folder.
//! See `src/tools/` and `docs/API.md`.

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::engine::{ChatRequest, EngineKind};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::tools::{self, instafind, pc, reminder};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/tools/status", get(status))
        .route("/tools/chat", post(chat))
        .route("/tools/confirm", post(confirm))
        .route("/tools/pick-file", post(pick_file))
        .route("/tools/pick-instafind", post(pick_instafind))
        .route("/tools/open-reminders", post(open_reminders))
        .route("/tools/folders", post(folders))
        .route("/tools/undo", post(undo))
}

/// The PC tools' rules, with Lemon's own data folders protected.
pub(super) fn pc_rules(s: &AppState) -> pc::safety::Rules {
    pc::safety::Rules::system(&[
        s.paths.data_dir.clone(),
        s.paths.webview_dir.clone(),
        s.paths.models_dir.clone(),
        s.paths.export_dir.clone(),
    ])
}

/// Lemon's folders, exe and processes, which commands may not name (`tools::code::refuse`).
pub(super) fn lemon_markers(s: &AppState) -> Vec<String> {
    tools::code::lemon_markers(&[
        s.paths.data_dir.clone(),
        s.paths.webview_dir.clone(),
        s.paths.models_dir.clone(),
        s.paths.export_dir.clone(),
    ])
}

async fn status(State(s): State<AppState>) -> Json<Value> {
    let st = s.settings.read().await;
    let setting = st.instafind_path.clone();
    drop(st);
    let (alias, picked) = tokio::task::spawn_blocking(move || {
        (instafind::store_alias(), instafind::picked_exe(&setting))
    })
    .await
    .unwrap_or_default();
    let st = s.settings.read().await;
    Json(json!({
        "enabled": st.kiwi_tools,
        "engine_ok": st.engine != "ollama",
        "instafind": {
            "found": alias.is_some() || picked.is_some(),
            "alias": alias,
            "picked": picked,
        },
        "store_url": instafind::STORE_URL,
        "reminders_dir": reminder::reminders_dir(),
        "pc": {
            "enabled": st.kiwi_pc_tools,
            "allowed_folders": st.kiwi_allowed_folders,
            "last_change": pc::journal::last_change(&pc::journal::path_in(&s.paths.data_dir)),
        },
    }))
}

#[derive(Deserialize)]
struct ChatBody {
    conversation_id: String,
    #[serde(flatten)]
    req: ChatRequest,
}

/// NDJSON like `/engine/chat`, plus the tool events (see `tools::run_turn`)
/// and `{"type":"tool_confirm","confirm_id",...}` cards to answer with
/// `/tools/confirm`. Closing the response stops the turn.
async fn chat(State(s): State<AppState>, Json(b): Json<ChatBody>) -> ApiResult<Response> {
    super::engine::imagegen_guard()?;
    let (enabled, engine_setting, picked, pc_on, allowed) = {
        let st = s.settings.read().await;
        (
            st.kiwi_tools,
            st.engine.clone(),
            st.instafind_path.clone(),
            st.kiwi_pc_tools,
            st.kiwi_allowed_folders.clone(),
        )
    };
    let screen_on = cfg!(windows) && s.settings.read().await.kiwi_screen_tools;
    let (code_on, code_no_ask) = {
        let st = s.settings.read().await;
        (pc_on && st.kiwi_code_tools, st.kiwi_code_no_ask)
    };
    super::tasks::ensure(&s);
    if !enabled {
        return Err(
            ApiError::new(StatusCode::FORBIDDEN, "Kiwi tools are off").with_code("tools_off")
        );
    }
    if engine_setting == "ollama" {
        return Err(
            ApiError::bad_request("Kiwi tools need the built-in engine").with_code("tools_engine")
        );
    }
    let conversation_id = b.conversation_id.trim().to_string();
    if conversation_id.is_empty() || conversation_id.len() > 100 {
        return Err(ApiError::bad_request("bad conversation_id"));
    }
    let mut req = b.req;
    if req.model.trim().is_empty() {
        return Err(ApiError::bad_request("no model"));
    }
    let engine = s.engines.get(EngineKind::Llama);
    tools::docs::use_engine(engine.clone());
    let known = engine.models().await.unwrap_or_default();
    if !known.iter().any(|m| m.id == req.model) {
        return Err(
            ApiError::not_found(format!("model not found: {}", req.model))
                .with_code("model_not_found"),
        );
    }
    let loaded = engine
        .status()
        .await
        .is_ok_and(|st| st.running && st.model.as_deref() == Some(req.model.as_str()));
    let now = reminder::LocalTime::now();
    let mut note = tools::system_note(&now, pc_on);
    if screen_on {
        note.push(' ');
        note.push_str(tools::screen::SYSTEM_NOTE);
    }
    if code_on {
        note.push(' ');
        note.push_str(tools::code::NOTE);
    }
    // Before the note is merged in: untrusted text from earlier turns (see tools::code).
    let history_tainted = tools::code::history_tainted(&req.messages);
    req.messages = tools::with_system_note(req.messages, &note);
    // Screen control for this turn; it ends when the turn's task ends (guard dropped).
    #[cfg(windows)]
    let screen_guard = screen_on.then(|| {
        let vision = known.iter().any(|m| {
            m.id == req.model
                && m.capabilities
                    .as_ref()
                    .is_some_and(|c| c.iter().any(|c| c == "vision"))
        });
        tools::screen::begin(
            &conversation_id,
            vision,
            tools::screen::windows_desktop(),
            &s.paths.data_dir,
        )
    });
    let pc = if pc_on {
        let rules = pc_rules(&s);
        let journal = pc::journal::path_in(&s.paths.data_dir);
        Some(
            tokio::task::spawn_blocking(move || {
                // Canonical keys; a folder that is gone or now protected is skipped.
                let allowed = allowed
                    .iter()
                    .filter_map(|f| pc::allowable_folder(f, &rules).ok())
                    .filter_map(|p| pc::safety::key(&p.to_string_lossy()))
                    .collect();
                pc::Pc {
                    rules,
                    allowed,
                    journal,
                }
            })
            .await
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?,
        )
    } else {
        None
    };

    // The coding tools for this turn; they end with the turn's task (guard dropped).
    let code_guard = code_on.then(|| {
        tools::code::begin(
            &conversation_id,
            tools::code::Session {
                bypass: code_no_ask,
                history_tainted,
                data_dir: s.paths.data_dir.clone(),
                lemon: lemon_markers(&s),
                seen_data: Default::default(),
            },
        )
    });
    let (tx, rx) = mpsc::channel::<Value>(64);
    let ctx = tools::Ctx {
        conversation_id,
        search: std::sync::Arc::new(instafind::InstaFind { picked }),
        confirm: std::sync::Arc::new(tools::StreamConfirm(tx.clone())),
        reminders_dir: reminder::reminders_dir(),
        now,
        tainted: Default::default(),
        pc,
    };
    tokio::spawn(async move {
        #[cfg(windows)]
        let _screen = screen_guard;
        let _code = code_guard;
        // Background tasks wait between steps while this reply runs.
        let _busy = crate::tasks::chat_busy();
        if !loaded && tx.send(json!({ "type": "loading" })).await.is_err() {
            return;
        }
        let r = tokio::select! {
            _ = tx.closed() => return,
            r = tools::run_turn(engine, req, &ctx, &tx) => r,
        };
        if let Err(e) = r {
            let error = format!("{e:#}");
            // The model's template cannot take tools (an HTTP error marked by the engine, or
            // an error inside the stream): the UI answers once without them.
            let code = if error.contains("tools_unsupported")
                || crate::engine::is_tool_template_error(&error)
            {
                "tools_unsupported"
            } else {
                "engine_error"
            };
            let _ = tx.send(json!({ "error": error, "code": code })).await;
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let v = rx.recv().await?;
        let mut line = serde_json::to_vec(&v).unwrap_or_default();
        line.push(b'\n');
        Some((Ok::<_, std::io::Error>(line), rx))
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

#[derive(Deserialize)]
struct ConfirmBody {
    confirm_id: String,
    ok: bool,
}

async fn confirm(Json(b): Json<ConfirmBody>) -> ApiResult<Json<Value>> {
    if !tools::answer(&b.confirm_id, b.ok) {
        return Err(ApiError::not_found("no such card").with_code("no_card"));
    }
    Ok(Json(json!({ "ok": true })))
}

/// Opens a native dialog on its own thread; `None` = cancelled.
async fn dialog(title: String, filter: Vec<(String, String)>) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let f: Vec<(&str, &str)> = filter
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        tools::pick_file(&title, &f)
    })
    .await
    .ok()
    .flatten()
}

#[derive(Deserialize, Default)]
struct PickBody {
    /// Dialog title and filter label in the UI language.
    #[serde(default)]
    title: String,
    #[serde(default)]
    label: String,
}

/// The user picks a file Lemon may read (`read_file`); the path is returned.
async fn pick_file(State(s): State<AppState>, Json(b): Json<PickBody>) -> ApiResult<Json<Value>> {
    if !s.settings.read().await.kiwi_tools {
        return Err(
            ApiError::new(StatusCode::FORBIDDEN, "Kiwi tools are off").with_code("tools_off")
        );
    }
    let patterns = "*.txt;*.md;*.pdf;*.csv;*.json;*.xml;*.html;*.log;*.ini;*.yml;*.yaml";
    let path = dialog(b.title, vec![(b.label, patterns.into())]).await;
    if let Some(p) = &path {
        tools::remember_picked(p);
    }
    Ok(Json(json!({ "path": path })))
}

/// The user picks InstaFind's `bahth.exe`; it is saved as `instafind_path`.
async fn pick_instafind(
    State(s): State<AppState>,
    Json(b): Json<PickBody>,
) -> ApiResult<Json<Value>> {
    let Some(path) = dialog(b.title, vec![(b.label, "bahth.exe;instafind.exe".into())]).await
    else {
        return Ok(Json(json!({ "path": null })));
    };
    if instafind::picked_exe(&path).is_none() {
        return Err(ApiError::bad_request("choose bahth.exe").with_code("not_instafind"));
    }
    let mut st = s.settings.write().await;
    let mut next = st.clone();
    next.instafind_path = path.clone();
    let next = next.sanitized();
    next.save(&s.paths.settings_file)?;
    *st = next;
    Ok(Json(json!({ "path": path })))
}

/// Opens `Documents\Lemon\Reminders` in Explorer (created if missing).
async fn open_reminders() -> ApiResult<Json<Value>> {
    let dir = reminder::reminders_dir();
    std::fs::create_dir_all(&dir)?;
    let ok = std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .is_ok();
    Ok(Json(json!({ "ok": ok, "path": dir })))
}

fn pc_off(st: &crate::config::Settings) -> Option<ApiError> {
    (!st.kiwi_tools || !st.kiwi_pc_tools).then(|| {
        ApiError::new(StatusCode::FORBIDDEN, "the PC tools are off").with_code("pc_tools_off")
    })
}

fn tool_err(e: tools::ToolError) -> ApiError {
    ApiError::bad_request(e.message).with_code(e.code)
}

#[derive(Deserialize)]
struct FoldersBody {
    #[serde(default)]
    add: Option<String>,
    #[serde(default)]
    remove: Option<String>,
}

/// Adds (the user clicked «اسمح بهذا المجلد») or removes an allowed folder.
async fn folders(State(s): State<AppState>, Json(b): Json<FoldersBody>) -> ApiResult<Json<Value>> {
    let rules = pc_rules(&s);
    let add = match b.add {
        Some(raw) => Some(
            tokio::task::spawn_blocking(move || pc::allowable_folder(&raw, &rules))
                .await
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
                .map_err(tool_err)?,
        ),
        None => None,
    };
    let mut st = s.settings.write().await;
    if let Some(e) = pc_off(&st) {
        return Err(e);
    }
    let mut next = st.clone();
    if let Some(r) = b.remove.as_deref().and_then(pc::safety::key) {
        next.kiwi_allowed_folders
            .retain(|f| pc::safety::key(f).as_deref() != Some(r.as_str()));
    }
    if let Some(p) = add {
        next.kiwi_allowed_folders
            .push(p.to_string_lossy().into_owned());
    }
    let next = next.sanitized();
    next.save(&s.paths.settings_file)?;
    let list = next.kiwi_allowed_folders.clone();
    *st = next;
    Ok(Json(json!({ "allowed_folders": list })))
}

#[derive(Deserialize, Default)]
struct UndoBody {
    /// The journal entry of the clicked result: undone only while it is the last change.
    #[serde(default)]
    id: Option<String>,
}

/// The UI's «تراجع» buttons (the user's click is the confirmation).
async fn undo(State(s): State<AppState>, b: Option<Json<UndoBody>>) -> ApiResult<Json<Value>> {
    if let Some(e) = pc_off(&*s.settings.read().await) {
        return Err(e);
    }
    let want = b.and_then(|Json(b)| b.id);
    let file = pc::journal::path_in(&s.paths.data_dir);
    let rules = pc_rules(&s);
    let done = tokio::task::spawn_blocking(move || {
        let last = pc::journal::last_change(&file).ok_or_else(|| {
            tools::ToolError::new("nothing_to_undo", "there is no change to undo")
        })?;
        if want.as_ref().is_some_and(|id| *id != last.id) {
            return Err(tools::ToolError::new(
                "not_last",
                "this change was already undone, or a later change must be undone first",
            ));
        }
        pc::journal::undo(&file, &rules, &last)
    })
    .await
    .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(tool_err)?;
    Ok(Json(json!({ "ok": true, "undone": done })))
}
