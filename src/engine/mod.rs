//! Local inference engines behind one trait (Lemon 3.0).
//!
//! Two backends speak the same OpenAI-style API (`/v1/chat/completions`,
//! `/v1/embeddings`, `/v1/models`):
//! - [`llama::LlamaEngine`]: the bundled, pinned llama.cpp `llama-server`
//!   (`engine/PIN.toml`), run as a sidecar from `<exe dir>\engine\`.
//! - [`ollama::OllamaEngine`]: the user's own Ollama ("use my Ollama").
//!
//! Callers pick a backend with [`Engines::get`]; the UI reaches both through
//! the neutral `/api/app/engine/*` routes (`server/routes/engine.rs`). Models
//! for the bundled engine come from the pinned [`catalog`] and are fetched by
//! [`download`].
//!
//! Prompt caching: llama-server reuses the longest common prefix of the
//! previous request in its slot (`cache_prompt: true`, always sent). Callers
//! should therefore put the stable part first (system prompt, fixed documents)
//! and the changing part last (retrieved passages, history, the question).

// The assistants port (WP4) is the main caller of `embed`; until it lands
// some of this API is only exercised by the tests.
#![allow(dead_code)]

pub mod catalog;
pub mod devices;
pub mod download;
pub mod downloads;
pub mod extras;
// The portable build fetches the pinned engine on first run; the Store package ships it.
#[cfg(not(feature = "store"))]
pub mod install;
pub mod job;
pub mod llama;
pub mod ollama;
mod sse;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A boxed, `Send` future returning `anyhow::Result<T>` (keeps [`Engine`] object-safe).
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;
/// Streamed chat output, ending with one [`ChatEvent::Done`].
pub type ChatStream = BoxStream<'static, anyhow::Result<ChatEvent>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    /// Bundled llama.cpp `llama-server`.
    Llama,
    /// The user's Ollama.
    Ollama,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelSource {
    /// Shipped read-only next to the exe (`<exe dir>\models\starter\`).
    Starter,
    /// Downloaded by the user (`%LOCALAPPDATA%\LocalAiChat\models\`).
    User,
    /// Listed by Ollama.
    Ollama,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelInfo {
    /// What callers pass back as `model`: the GGUF file name for llama,
    /// the Ollama tag for Ollama.
    pub id: String,
    pub source: ModelSource,
    pub size: Option<u64>,
    /// Ollama's `capabilities` ("completion", "thinking", "embedding", …), when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

/// One chat completion. `messages` are OpenAI-style message objects (kept as
/// JSON so tool calls and image parts pass through unchanged).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Value>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    /// Context length for this request (default: the `num_ctx` setting).
    pub num_ctx: Option<u32>,
    /// OpenAI `tools` array (WP8), passed through as is.
    pub tools: Option<Value>,
    /// `Some(false)` asks a thinking model to answer directly.
    pub think: Option<bool>,
}

/// One piece of a streamed answer. Serialises as `{"type": "content", ...}`
/// so a route can forward it as NDJSON unchanged.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    Content {
        text: String,
    },
    Reasoning {
        text: String,
    },
    /// Raw `delta.tool_calls` fragments (OpenAI streaming format).
    ToolCalls {
        calls: Value,
    },
    Done {
        finish_reason: Option<String>,
        /// OpenAI `usage` (token counts), when the server sent it.
        usage: Option<Value>,
        /// llama-server `timings` (prompt/predicted ms and tokens/s).
        timings: Option<Value>,
    },
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct EngineStatus {
    pub kind: Option<EngineKind>,
    /// The backend can be used (engine files present / Ollama answers).
    pub available: bool,
    /// A model is loaded right now.
    pub running: bool,
    pub model: Option<String>,
    pub embed_model: Option<String>,
    /// llama only: whether the running chat instance uses flash attention.
    pub flash_attn: Option<bool>,
    /// Pinned llama.cpp build, or the Ollama version.
    pub version: Option<String>,
    pub last_error: Option<String>,
}

/// A local inference backend.
pub trait Engine: Send + Sync {
    fn kind(&self) -> EngineKind;
    /// Models this backend can run.
    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>>;
    /// Make sure `model` is loaded and the server answers (starts or restarts it).
    fn ensure_running<'a>(&'a self, model: &'a str) -> BoxFut<'a, ()>;
    /// Stream one chat completion (loads the model first if needed).
    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream>;
    /// One embedding per input, in input order.
    fn embed<'a>(&'a self, model: &'a str, input: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>>;
    /// Free the model memory now.
    fn unload(&self) -> BoxFut<'_, ()>;
    fn status(&self) -> BoxFut<'_, EngineStatus>;
}

/// Both backends; shared on `AppState`.
#[derive(Clone)]
pub struct Engines {
    pub llama: Arc<llama::LlamaEngine>,
    pub ollama: Arc<ollama::OllamaEngine>,
}

impl Engines {
    pub fn get(&self, kind: EngineKind) -> Arc<dyn Engine> {
        match kind {
            EngineKind::Llama => self.llama.clone(),
            EngineKind::Ollama => self.ollama.clone(),
        }
    }
}

/// Error text from a non-2xx engine response (`{"error":{"message"}}`,
/// `{"error":"..."}` or plain text), capped.
pub(crate) async fn error_text(resp: reqwest::Response) -> String {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| match v.get("error") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(e) => e.get("message").and_then(Value::as_str).map(String::from),
            None => None,
        })
        .unwrap_or(body);
    format!("{status}: {}", truncate(&msg, 500))
}

/// Tool-call arguments as llama-server accepts them back in the history: the
/// model's text when it is a JSON object, else `{}` (a call cut short or badly
/// quoted would make every later request fail with "Failed to parse tool call
/// arguments as JSON").
pub fn safe_tool_args(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw.trim()) {
        Ok(Value::Object(_)) => raw.to_string(),
        _ => "{}".into(),
    }
}

/// [`safe_tool_args`] for every assistant `tool_calls` entry in `messages`.
/// Returns true if one was changed.
pub fn repair_tool_args(messages: &mut [Value]) -> bool {
    let mut changed = false;
    for m in messages {
        let Some(calls) = m.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        for c in calls {
            let Some(f) = c.get_mut("function") else {
                continue;
            };
            let fixed = match f.get("arguments") {
                Some(Value::String(s)) => {
                    let safe = safe_tool_args(s);
                    (safe != *s).then_some(safe)
                }
                Some(Value::Object(_)) | None => None,
                Some(_) => Some("{}".to_string()),
            };
            if let Some(safe) = fixed {
                f["arguments"] = Value::String(safe);
                changed = true;
            }
        }
    }
    changed
}

/// The message llama-server answers (HTTP 500) when a history tool call's
/// arguments are not JSON.
pub fn is_tool_args_error(err: &str) -> bool {
    err.contains("Failed to parse tool call arguments")
}

/// An engine answer meaning the model's chat template cannot take `tools` (llama-server
/// without `--jinja`, or a template it cannot render tools with). Matched loosely on
/// "tool" plus a support/template word; a tool call with bad arguments is not one.
pub fn is_tool_template_error(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    !is_tool_args_error(err)
        && e.contains("tool")
        && ["not support", "unsupported", "jinja", "template"]
            .iter()
            .any(|k| e.contains(k))
}

/// `s` cut to at most `max` bytes on a char boundary.
pub(crate) fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Parse an OpenAI `/v1/embeddings` response into vectors in input order.
pub(crate) fn parse_embeddings(v: &Value, expected: usize) -> anyhow::Result<Vec<Vec<f32>>> {
    let data = v
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("embeddings: no data array"))?;
    let mut out: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
    for (i, item) in data.iter().enumerate() {
        let index = item
            .get("index")
            .and_then(Value::as_u64)
            .map_or(i, |n| n as usize);
        let vec = item
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("embeddings: item {i} has no vector"))?
            .iter()
            .map(|x| x.as_f64().map(|f| f as f32))
            .collect::<Option<Vec<f32>>>()
            .ok_or_else(|| anyhow::anyhow!("embeddings: item {i} is not numeric"))?;
        out.push((index, vec));
    }
    anyhow::ensure!(
        out.len() == expected,
        "embeddings: got {} vectors for {expected} inputs",
        out.len()
    );
    out.sort_by_key(|(i, _)| *i);
    // Exactly one vector per input: a duplicate index means another one is missing.
    if let Some(pos) = out.iter().enumerate().position(|(i, (idx, _))| i != *idx) {
        anyhow::bail!("embeddings: duplicate or missing index (expected {pos})");
    }
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

#[cfg(test)]
mod embeddings_tests {
    use serde_json::json;

    use super::parse_embeddings;

    #[test]
    fn vectors_come_back_in_input_order() {
        let v = json!({"data": [
            {"index": 1, "embedding": [2.0]},
            {"index": 0, "embedding": [1.0]},
        ]});
        assert_eq!(parse_embeddings(&v, 2).unwrap(), [vec![1.0], vec![2.0]]);
        // No index at all: the position is used.
        let v = json!({"data": [{"embedding": [1.0]}, {"embedding": [2.0]}]});
        assert_eq!(parse_embeddings(&v, 2).unwrap(), [vec![1.0], vec![2.0]]);
    }

    #[test]
    fn duplicate_or_missing_indexes_are_rejected() {
        for data in [
            json!([{"index": 0, "embedding": [1.0]}, {"index": 0, "embedding": [2.0]}]),
            json!([{"index": 0, "embedding": [1.0]}, {"index": 2, "embedding": [2.0]}]),
            json!([{"index": 1, "embedding": [1.0]}, {"index": 1, "embedding": [2.0]}]),
            json!([{"embedding": [1.0]}, {"index": 0, "embedding": [2.0]}]),
        ] {
            let e = parse_embeddings(&json!({ "data": data }), 2);
            assert!(e.is_err(), "accepted {data}");
        }
        let short = json!({"data": [{"index": 0, "embedding": [1.0]}]});
        assert!(parse_embeddings(&short, 2).is_err());
    }
}
