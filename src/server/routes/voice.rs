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
use crate::voice::{self, Status, Transcript, VoiceError};

pub fn router() -> Router<AppState> {
    Router::new().route("/voice/status", get(status)).route(
        "/voice/transcribe",
        post(transcribe).layer(DefaultBodyLimit::max(voice::MAX_WAV_BYTES)),
    )
}

async fn status(State(s): State<AppState>) -> Json<Status> {
    Json(voice::status(&s.paths).await)
}

#[derive(Deserialize)]
struct Hint {
    /// UI language ("ar" | "en"): the fallback when auto-detect picks a third language.
    lang: Option<String>,
}

async fn transcribe(
    State(s): State<AppState>,
    Query(q): Query<Hint>,
    body: Bytes,
) -> ApiResult<Json<Transcript>> {
    let http = s.ollama.http().clone();
    voice::transcribe(&s.paths, &http, &body, q.lang.as_deref())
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
