//! Background model downloads (`crate::engine::downloads`): start, list, cancel.
//! Any catalog id works: chat, embedding and speech models and the read-aloud
//! voice (`Kind::Tts`, fetched from its repo's `onnx/` folder by `CatalogEntry::url`)
//! go to the models folder, the image model to `imagegen::models_dir`
//! (its main id queues every file of that model, e.g. Z-Image's three). See `docs/API.md`.
//! Portable build: a speech, voice or image model whose engine is missing
//! (`crate::engine::extras`) gets that engine's zip as the job's first file.

use axum::{Json, Router, extract::State, routing::get, routing::post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::catalog::{self, CATALOG, CatalogEntry, IMAGE_CATALOG, Kind};
use crate::engine::downloads::{After, MANAGER, Target};
use crate::error::{ApiError, ApiResult};
use crate::imagegen;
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
    if e.kind == Kind::Image {
        // The image model's main entry brings all its files (Z-Image: model, text encoder,
        // VAE), one after the other; complete ones are skipped. Each lands flat in
        // `imagegen::models_dir` (`imagegen::local_path`, also for a repo sub-folder).
        let model = imagegen::MODELS.iter().find(|m| m.entry().id == e.id);
        let files: Vec<&CatalogEntry> = match model {
            Some(m) => m.files().map(|(_, f)| f).collect(),
            None => vec![e],
        };
        let mut targets: Vec<Target> = files
            .into_iter()
            .map(|f| Target {
                dest: imagegen::local_path(&s.paths, f),
                url: f.url(f.model.file),
                size: f.model.size,
                sha256: f.model.sha256,
                unpack: None,
            })
            .collect();
        with_engine(&s, e, &mut targets);
        let job = MANAGER.start(s.ollama.http(), e.id, e.name, targets, None);
        return Ok(Json(json!({ "job": job })));
    }
    let dir = s.paths.models_dir.clone();
    let target = |name: String, f: catalog::CatalogFile| Target {
        dest: dir.join(name),
        url: e.url(f.file),
        size: f.size,
        sha256: f.sha256,
        unpack: None,
    };
    let mut targets = vec![target(e.model.file.to_string(), e.model)];
    with_engine(&s, e, &mut targets);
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

/// Put the missing engine of `e`'s feature first in the job (portable build only).
fn with_engine(s: &AppState, e: &CatalogEntry, targets: &mut Vec<Target>) {
    #[cfg(not(feature = "store"))]
    if let Some(t) = crate::engine::extras::Extra::for_kind(e.kind)
        .and_then(|x| crate::engine::extras::target(x, &s.paths))
    {
        targets.insert(0, t);
    }
    #[cfg(feature = "store")]
    let _ = (s, e, targets);
}

async fn cancel(Json(b): Json<Id>) -> Json<Value> {
    Json(json!({ "ok": MANAGER.cancel(&b.id) }))
}
