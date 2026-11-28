//! Optional image generation (`crate::imagegen`): status, model download/delete,
//! generate, and the made images. See `docs/API.md`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::engine::EngineKind;
use crate::engine::download::{self, DlError};
use crate::error::{ApiError, ApiResult};
use crate::imagegen::{self, ImageError, Status};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imagegen/status", get(status))
        .route("/imagegen/pull", post(pull))
        .route("/imagegen/model", delete(remove))
        .route("/imagegen/generate", post(generate))
        .route("/imagegen/images/{name}", get(image))
}

async fn status(State(s): State<AppState>) -> Json<Status> {
    Json(imagegen::status(&s).await)
}

fn api_err(e: ImageError) -> ApiError {
    let status = match e.code {
        "empty_prompt" | "unsafe_minors" | "unsafe_real_person" | "unsafe_model" => {
            StatusCode::BAD_REQUEST
        }
        "imagegen_busy" => StatusCode::CONFLICT,
        "imagegen_failed" | "translate_failed" => StatusCode::BAD_GATEWAY,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    ApiError::new(status, e.message).with_code(e.code)
}

// ---------- model download ----------

static PULLING: AtomicBool = AtomicBool::new(false);

struct PullGuard;

impl Drop for PullGuard {
    fn drop(&mut self) {
        PULLING.store(false, Ordering::SeqCst);
    }
}

/// NDJSON progress like `/engine/pull` (over all files of the model for this PC, one after
/// the other); closing the response stops the download.
async fn pull(State(s): State<AppState>) -> ApiResult<Response> {
    if PULLING.swap(true, Ordering::SeqCst) {
        return Err(ApiError::new(StatusCode::CONFLICT, "already downloading").with_code("busy"));
    }
    let guard = PullGuard;
    let (gate, _) = imagegen::hardware(&s).await;
    let model = imagegen::model_for(gate.mode);
    let (tx, rx) = mpsc::channel::<Value>(64);
    let http = s.ollama.http().clone();
    let paths = s.paths.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let total = model.size();
        let mut before = 0; // bytes of the files already done
        for (_, e) in model.files() {
            let size = e.model.size;
            if imagegen::complete(&paths, e).is_some() {
                before += size;
                continue;
            }
            let dest = imagegen::local_path(&paths, e);
            let mut last = Instant::now() - Duration::from_secs(1);
            let progress = |done: u64| {
                if done == size {
                    let _ = tx.try_send(json!({ "status": "verifying" }));
                } else if last.elapsed() >= Duration::from_millis(250) {
                    last = Instant::now();
                    let _ = tx.try_send(json!({ "status": "downloading", "completed": before + done, "total": total }));
                }
            };
            let url = e.url(e.model.file);
            match download::fetch(&http, &url, &dest, size, e.model.sha256, progress, tx.closed()).await {
                Ok(()) => before += size,
                Err(DlError::Canceled) => return,
                Err(err) => {
                    eprintln!("imagegen download: {err}");
                    let _ = tx
                        .send(json!({ "error": err.to_string(), "code": err.code() }))
                        .await;
                    return;
                }
            }
        }
        let _ = tx.send(json!({ "status": "success" })).await;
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

async fn remove(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    if imagegen::busy() {
        return Err(api_err(ImageError {
            code: "imagegen_busy",
            message: "an image is being made".into(),
        }));
    }
    // Every image model's files (and `.part`s).
    for m in imagegen::MODELS {
        for (_, e) in m.files() {
            let dest = imagegen::local_path(&s.paths, e);
            for p in [download::part_path(&dest), dest] {
                match std::fs::remove_file(&p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------- generate ----------

#[derive(Deserialize)]
struct GenBody {
    /// The description (Arabic or English).
    prompt: String,
    /// "square" | "portrait" | "landscape" (default square).
    size: Option<String>,
    /// Clamped to the model's range (default: the model's own).
    steps: Option<u32>,
    /// Chat model that translates an Arabic description (the selected chat model).
    model: Option<String>,
}

/// One image; answers when it is made (seconds on a GPU, up to minutes on the CPU).
/// Closing the request stops it.
async fn generate(State(s): State<AppState>, Json(b): Json<GenBody>) -> ApiResult<Json<Value>> {
    let kind = match s.settings.read().await.engine.as_str() {
        "ollama" => EngineKind::Ollama,
        _ => EngineKind::Llama,
    };
    let engine = s.engines.get(kind);
    // Translate (needs the chat model) before generate() unloads it.
    let prompt = imagegen::english_prompt(engine.as_ref(), b.model.as_deref().unwrap_or(""), &b.prompt)
        .await
        .map_err(api_err)?;
    let img = imagegen::generate(&prompt, b.size.as_deref(), b.steps)
        .await
        .map_err(api_err)?;
    Ok(Json(json!(img)))
}

// ---------- images ----------

async fn image(Path(name): Path<String>) -> ApiResult<Response> {
    if !imagegen::is_image_name(&name) {
        return Err(ApiError::not_found("no such image"));
    }
    let bytes = tokio::fs::read(imagegen::images_dir().join(&name))
        .await
        .map_err(|_| ApiError::not_found("no such image"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response())
}
