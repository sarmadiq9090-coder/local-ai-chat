//! Local engine status and unload (Lemon 3.0, WP1). WP3 adds models, catalog,
//! pull, delete and chat here. See `docs/API.md`.

use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use serde_json::{Value, json};

use crate::engine::{EngineKind, devices};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/engine/status", get(status))
        .route("/engine/unload", post(unload))
}

async fn status(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let llama = s
        .engines
        .get(EngineKind::Llama)
        .status()
        .await
        .map_err(internal)?;
    let ollama = s
        .engines
        .get(EngineKind::Ollama)
        .status()
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "llama": llama,
        "ollama": ollama,
        "devices": s.engines.llama.devices().await,
        "ram": devices::ram(),
    })))
}

/// Stops the bundled engine (frees RAM/VRAM); the next request starts it again.
async fn unload(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    s.engines
        .get(EngineKind::Llama)
        .unload()
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "ok": true })))
}

fn internal(e: anyhow::Error) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        format!("{e:#}"),
    )
}
