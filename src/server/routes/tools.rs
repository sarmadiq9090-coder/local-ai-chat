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
use crate::tools::{self, instafind, reminder};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/tools/status", get(status))
        .route("/tools/chat", post(chat))
        .route("/tools/confirm", post(confirm))
        .route("/tools/pick-file", post(pick_file))
        .route("/tools/pick-instafind", post(pick_instafind))
        .route("/tools/open-reminders", post(open_reminders))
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
    let (enabled, engine_setting, picked) = {
        let st = s.settings.read().await;
        (st.kiwi_tools, st.engine.clone(), st.instafind_path.clone())
    };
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
    req.messages = tools::with_system_note(req.messages, &tools::system_note(&now));

    let (tx, rx) = mpsc::channel::<Value>(64);
    let ctx = tools::Ctx {
        conversation_id,
        search: std::sync::Arc::new(instafind::InstaFind { picked }),
        confirm: std::sync::Arc::new(tools::StreamConfirm(tx.clone())),
        reminders_dir: reminder::reminders_dir(),
        now,
        tainted: Default::default(),
    };
    tokio::spawn(async move {
        if !loaded && tx.send(json!({ "type": "loading" })).await.is_err() {
            return;
        }
        let r = tokio::select! {
            _ = tx.closed() => return,
            r = tools::run_turn(engine, req, &ctx, &tx) => r,
        };
        if let Err(e) = r {
            let _ = tx
                .send(json!({ "error": format!("{e:#}"), "code": "engine_error" }))
                .await;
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
