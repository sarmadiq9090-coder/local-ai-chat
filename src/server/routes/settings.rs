//! User settings: read and save. See `docs/API.md`.

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde_json::Value;

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/settings", get(get_settings).put(put_settings))
}

/// The settings, plus `"language_unsaved": true` while no language is stored yet
/// (first run: `language` is the Windows display language) and `num_ctx_auto_value`.
async fn get_settings(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let current = s.settings.read().await.clone();
    let mut body = serde_json::to_value(&current)?;
    if current.language_unsaved {
        body["language_unsaved"] = Value::Bool(true);
    }
    // What «تلقائي» picks on this PC, also while a manual value is set (not stored).
    let (ram, vram) = hardware(&s);
    body["num_ctx_auto_value"] = crate::config::auto_num_ctx(ram, vram, current.kiwi_tools).into();
    Ok(Json(body))
}

/// (RAM bytes, largest discrete GPU's VRAM in MiB) for «تلقائي». The GPU comes from the
/// cached hardware probe; until it has run (it starts with the server) it counts as none.
pub(crate) fn hardware(s: &AppState) -> (u64, u64) {
    let vram = s.system.get().map_or(0, |info| {
        info.gpus
            .iter()
            .filter(|g| !crate::engine::catalog::is_integrated(&g.name))
            .filter_map(|g| g.vram_gb)
            .map(|gb| (gb * 1024.0) as u64)
            .max()
            .unwrap_or(0)
    });
    (crate::config::machine_ram_bytes(), vram)
}

/// Accepts a full or partial settings object: given fields replace the current
/// values, missing ones are kept. Answers like GET (without `language_unsaved`).
async fn put_settings(
    State(s): State<AppState>,
    Json(patch): Json<Value>,
) -> ApiResult<Json<Value>> {
    if !patch.is_object() {
        return Err(ApiError::bad_request("settings must be a JSON object"));
    }
    // Only a request that sets the URL is checked, so a bad stored URL never
    // blocks unrelated saves (e.g. picking a model).
    let sets_url = patch.get("ollama_url").is_some();
    // A client that sets `num_ctx` without `num_ctx_auto` (older API use) means that
    // exact value, so «تلقائي» goes off instead of replacing it.
    let mut patch = patch;
    if patch.get("num_ctx").is_some() && patch.get("num_ctx_auto").is_none() {
        patch["num_ctx_auto"] = Value::Bool(false);
    }
    // Hold the lock across merge + save + assign so disk and memory never disagree
    // and concurrent partial updates don't lose each other's fields.
    let mut current = s.settings.write().await;
    let new = current
        .merged(patch)
        .map_err(|e| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    if sets_url {
        new.validate()
            .map_err(|m| ApiError::bad_request(m).with_code("invalid_ollama_url"))?;
    }
    let (ram, vram) = hardware(&s);
    let new = new.sanitized().with_auto_ctx(ram, vram);
    new.save(&s.paths.settings_file)?;
    *current = new.clone();
    let mut body = serde_json::to_value(&new)?;
    body["num_ctx_auto_value"] = crate::config::auto_num_ctx(ram, vram, new.kiwi_tools).into();
    Ok(Json(body))
}
