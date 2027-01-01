//! Voice chat: speech-to-text with the bundled whisper.cpp (`crate::voice`) and the
//! local Arabic read-aloud voice (`crate::voice::tts`). See `docs/API.md`.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::voice::tts::{self, TtsError};
use crate::voice::{self, Hardware, Request, Status, Transcript, VoiceError};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/voice/status", get(status))
        .route(
            "/voice/transcribe",
            post(transcribe).layer(DefaultBodyLimit::max(voice::MAX_WAV_BYTES)),
        )
        .route("/voice/speak", post(speak))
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

#[derive(serde::Serialize)]
struct FullStatus {
    #[serde(flatten)]
    stt: Status,
    /// The local read-aloud voice: only when a copy is already downloaded AND its engine is
    /// there, i.e. it works now (the MMS voice is withdrawn and no longer offered,
    /// `crate::voice::tts`); else null, and the UI reads Arabic with a Windows voice. A
    /// copy without its engine is not offered for repair: that would need a download.
    tts: Option<tts::Status>,
}

async fn status(State(s): State<AppState>) -> Json<FullStatus> {
    let hw = hardware(&s).await;
    Json(FullStatus {
        stt: voice::status(&s.paths, &hw.setting, &hw.devices, &hw.llama_exe).await,
        tts: Some(tts::status(&s.paths)).filter(|t| t.model && t.engine),
    })
}

#[derive(Deserialize)]
struct SpeakBody {
    text: String,
    /// "ar" (the only language of the local voice; default).
    lang: Option<String>,
}

/// `{text, lang}` -> `audio/wav` (16 kHz mono 16-bit).
async fn speak(
    State(s): State<AppState>,
    Json(b): Json<SpeakBody>,
) -> ApiResult<impl IntoResponse> {
    if b.lang.as_deref().is_some_and(|l| l != "ar") {
        return Err(
            ApiError::bad_request("the local voice reads Arabic only").with_code("tts_lang")
        );
    }
    let wav = tts::speak(&s.paths, &b.text).await.map_err(|e| {
        let status = match e {
            TtsError::Empty => StatusCode::BAD_REQUEST,
            TtsError::Failed(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        ApiError::new(status, e.to_string()).with_code(e.code())
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        wav,
    ))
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
