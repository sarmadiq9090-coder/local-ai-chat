//! Optional image generation (`crate::imagegen`): status, model download/delete,
//! generate, and the made images. See `docs/API.md`.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::EngineKind;
use crate::engine::download;
use crate::error::{ApiError, ApiResult};
use crate::imagegen::{self, ImageError, Status};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imagegen/status", get(status))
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

// The model downloads in the background: `POST /downloads {id}` (routes/downloads.rs).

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
    let prompt =
        imagegen::english_prompt(engine.as_ref(), b.model.as_deref().unwrap_or(""), &b.prompt)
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
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        bytes,
    )
        .into_response())
}
