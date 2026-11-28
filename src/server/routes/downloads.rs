//! Background model downloads (`crate::engine::downloads`): start, list, cancel.
//! Any catalog id works: chat, embedding and speech models and the read-aloud
//! voice (`Kind::Tts`, fetched from its repo's `onnx/` folder by `CatalogEntry::url`)
//! go to the models folder, the image model to `imagegen::models_dir`. See `docs/API.md`.

use axum::{Json, Router, extract::State, routing::get, routing::post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::catalog::{self, CATALOG, IMAGE_CATALOG, Kind};
use crate::engine::downloads::{After, MANAGER, Target};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/downloads", get(list).post(start))
        .route("/downloads/cancel", post(cancel))
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

async fn list() -> Json<Value> {
    Json(json!({ "jobs": MANAGER.list() }))
}

async fn start(State(s): State<AppState>, Json(b): Json<Id>) -> ApiResult<Json<Value>> {
    let e = CATALOG
        .iter()
        .chain(IMAGE_CATALOG)
        .find(|e| e.id == b.id)
        .ok_or_else(|| ApiError::not_found("not in the catalog"))?;
    let dir = if e.kind == Kind::Image {
        crate::imagegen::models_dir(&s.paths)
    } else {
        s.paths.models_dir.clone()
    };
    let target = |name: String, f: catalog::CatalogFile| Target {
        dest: dir.join(name),
        url: e.url(f.file),
        size: f.size,
        sha256: f.sha256,
    };
    let mut targets = vec![target(e.model.file.to_string(), e.model)];
    let mut after: Option<After> = None;
    if let Some(m) = e.mmproj {
        targets.push(target(e.mmproj_name(), m));
        // A running model only picks up its new vision file when it starts again.
        let llama = s.engines.llama.clone();
        after = Some(Box::pin(async move { llama.release(e.model.file).await }));
    }
    let job = MANAGER.start(s.ollama.http(), e.id, e.name, targets, after);
    Ok(Json(json!({ "job": job })))
}

async fn cancel(Json(b): Json<Id>) -> Json<Value> {
    Json(json!({ "ok": MANAGER.cancel(&b.id) }))
}
