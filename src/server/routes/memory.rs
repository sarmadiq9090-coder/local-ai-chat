//! «ذاكرة ليمون»: the «ذاكرتي» page (list, add, edit, delete, «امسح الكل») and
//! the system prompt block the UI adds. See `src/tools/memory/` and `docs/API.md`.

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{delete, get},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::tools::{ToolError, memory};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/memory", get(list).post(add).delete(clear))
        .route("/memory/prompt", get(prompt))
        .route("/memory/{id}", delete(remove).put(edit))
}

fn err(e: ToolError) -> ApiError {
    if e.code == "not_found" {
        ApiError::not_found(e.message).with_code(e.code)
    } else {
        ApiError::bad_request(e.message).with_code(e.code)
    }
}

async fn list(State(s): State<AppState>) -> Json<Value> {
    let enabled = s.settings.read().await.memory_enabled;
    Json(json!({ "enabled": enabled, "facts": memory::list(&s.paths.data_dir) }))
}

#[derive(Deserialize)]
struct TextBody {
    text: String,
}

async fn add(State(s): State<AppState>, Json(b): Json<TextBody>) -> ApiResult<Json<memory::Fact>> {
    Ok(Json(
        memory::add(&s.paths.data_dir, &b.text, None).map_err(err)?,
    ))
}

async fn edit(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<TextBody>,
) -> ApiResult<Json<memory::Fact>> {
    Ok(Json(
        memory::edit(&s.paths.data_dir, &id, &b.text).map_err(err)?,
    ))
}

async fn remove(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let f = memory::remove(&s.paths.data_dir, &id).map_err(err)?;
    Ok(Json(json!({ "ok": true, "removed": f })))
}

async fn clear(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let n = memory::clear(&s.paths.data_dir).map_err(err)?;
    Ok(Json(json!({ "ok": true, "removed": n })))
}

/// The block for the system prompt; empty when the memory is off or empty.
async fn prompt(State(s): State<AppState>) -> Json<Value> {
    let on = s.settings.read().await.memory_enabled;
    let block = if on {
        memory::prompt_block(&memory::list(&s.paths.data_dir))
    } else {
        String::new()
    };
    Json(json!({ "block": block }))
}
