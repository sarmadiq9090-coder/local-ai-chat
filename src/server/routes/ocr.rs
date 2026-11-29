//! Reading text from an image with the catalog's OCR helper (Nuqta Arabic OCR 4B,
//! `catalog::Kind::Ocr`): the composer's «+» menu → «اقرأ النص من صورة بدقة». See `docs/API.md`.
//!
//! The helper runs in the bundled engine's chat instance, so it follows the chat rules: it
//! waits until running replies end, then swaps the GPU model out (one GPU job at a time),
//! and the chat model loads again with the next message (about 29 s + 12 s on an RTX 2070).
//! Prompt and settings are the 2026-11-29 comparison's (2.5 % CER on hard scans).

use axum::{Json, Router, extract::DefaultBodyLimit, extract::State, routing::post};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::catalog::{self, CatalogEntry};
use crate::engine::{ChatEvent, ChatRequest, Engine};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

/// Catalog id of the OCR helper.
pub const OCR_ID: &str = "nuqta-ocr-4b";
/// Largest request body (a data-URL JPEG of a page is well under this).
const MAX_BODY: usize = 16 * 1024 * 1024;
/// The comparison's prompt: all Arabic text as written, line by line, no comments; table
/// rows one per line with cells separated by a space.
const PROMPT: &str = "استخرج كل النص العربي الموجود في الصورة كما هو، سطراً بسطر، دون أي شرح أو إضافة. اكتب صفوف الجداول كل صف في سطر وافصل الخلايا بمسافة.";

pub fn router() -> Router<AppState> {
    Router::new().route("/ocr", post(ocr).layer(DefaultBodyLimit::max(MAX_BODY)))
}

#[derive(Deserialize)]
struct OcrBody {
    /// `data:image/(jpeg|png|webp);base64,...`
    image: String,
}

fn helper() -> &'static CatalogEntry {
    catalog::by_id(OCR_ID).expect("the OCR helper is in the catalog")
}

/// A data URL of an image type the engine reads (pure).
fn valid_image(url: &str) -> bool {
    ["jpeg", "png", "webp"]
        .iter()
        .any(|t| url.starts_with(&format!("data:image/{t};base64,")))
        && url.len() > 32
}

async fn ocr(State(s): State<AppState>, Json(b): Json<OcrBody>) -> ApiResult<Json<Value>> {
    if !valid_image(&b.image) {
        return Err(
            ApiError::bad_request("send a JPEG, PNG or WebP data URL").with_code("bad_image")
        );
    }
    let e = helper();
    if crate::voice::entry_path(&s.paths, e).is_none() {
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "the text-reading model is not downloaded",
        )
        .with_code("ocr_model_missing"));
    }
    if crate::imagegen::busy() {
        return Err(
            ApiError::new(axum::http::StatusCode::CONFLICT, "an image is being made")
                .with_code("imagegen_busy"),
        );
    }
    // One GPU job at a time: a model held by Ollama is let go first.
    let ollama = s.settings.read().await.engine == "ollama";
    if ollama {
        let _ = s.engines.ollama.unload().await;
    }
    let req = ChatRequest {
        model: e.model.file.to_string(),
        messages: vec![json!({ "role": "user", "content": [
            { "type": "image_url", "image_url": { "url": b.image } },
            { "type": "text", "text": PROMPT },
        ] })],
        temperature: Some(0.0),
        max_tokens: Some(4096),
        num_ctx: Some(e.ctx),
        tools: None,
        think: Some(false),
    };
    let failed = |err: anyhow::Error| {
        ApiError::new(axum::http::StatusCode::BAD_GATEWAY, format!("{err:#}"))
            .with_code("ocr_failed")
    };
    let mut stream = s.engines.llama.chat_stream(req).await.map_err(failed)?;
    let mut out = String::new();
    while let Some(ev) = stream.next().await {
        match ev.map_err(failed)? {
            ChatEvent::Content { text } => out.push_str(&text),
            ChatEvent::Done { .. } => break,
            _ => {}
        }
    }
    drop(stream);
    // With Ollama as the chat engine nothing would swap the helper out: free the GPU now.
    if ollama {
        s.engines.llama.release(e.model.file).await;
    }
    // The model may start with an empty `<think></think>` block.
    let text = crate::assistants::llm::clean_reply(&out);
    Ok(Json(json!({ "text": text, "model": e.id })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_and_inputs() {
        let e = helper();
        assert_eq!(e.kind, catalog::Kind::Ocr);
        assert!(e.mmproj.is_some());
        assert!(valid_image(
            "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD"
        ));
        assert!(valid_image(
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB"
        ));
        assert!(!valid_image("data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP"));
        assert!(!valid_image("https://example.com/a.jpg"));
        assert!(!valid_image("data:image/jpeg;base64,"));
    }
}
