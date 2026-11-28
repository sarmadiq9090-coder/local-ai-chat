//! Voice chat: speech-to-text with the bundled whisper.cpp (`crate::voice`). See `docs/API.md`.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::voice::{self, Hardware, Request, Status, Transcript, VoiceError};

pub fn router() -> Router<AppState> {
    Router::new().route("/voice/status", get(status)).route(
        "/voice/transcribe",
        post(transcribe).layer(DefaultBodyLimit::max(voice::MAX_WAV_BYTES)),
    )
}

/// The setting and the GPUs (llama.cpp's list, cached after the first probe; not
/// probed at all when the speech engine has no GPU backend).
async fn hardware(s: &AppState) -> Hardware {
    let devices = if voice::has_vulkan() {
        s.engines.llama.devices().await
    } else {
        Vec::new()
    };
    Hardware {
        setting: s.settings.read().await.voice_model.clone(),
        devices,
        llama_exe: s.engines.llama.server_exe(),
    }
}

async fn status(State(s): State<AppState>) -> Json<Status> {
    let hw = hardware(&s).await;
    Json(voice::status(&s.paths, &hw.setting, &hw.devices).await)
}

#[derive(Deserialize)]
struct Hint {
    /// UI language ("ar" | "en"): the fallback when auto-detect picks a third language.
    lang: Option<String>,
    /// Streamed segment: decode in this language ("ar" | "en" | "arabic" | "english").
    language: Option<String>,
    /// Streamed segment: the text so far (context for whisper).
    prompt: Option<String>,
}

async fn transcribe(
    State(s): State<AppState>,
    Query(q): Query<Hint>,
    body: Bytes,
) -> ApiResult<Json<Transcript>> {
    let http = s.ollama.http().clone();
    let hw = hardware(&s).await;
    let req = Request {
        hint: q.lang.as_deref(),
        language: q.language.as_deref(),
        prompt: q.prompt.as_deref(),
    };
    voice::transcribe(&s.paths, &http, &hw, &body, req)
        .await
        .map(Json)
        .map_err(|e| {
            let status = match e {
                VoiceError::BadAudio(_) => StatusCode::BAD_REQUEST,
                VoiceError::Failed(_) => StatusCode::BAD_GATEWAY,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            ApiError::new(status, e.to_string()).with_code(e.code())
        })
}
