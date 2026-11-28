//! Minimal chat client for the assistants' background work (document digests,
//! query rewriting) over the [`Engine`](crate::engine::Engine) trait (bundled
//! llama-server or Ollama), streamed so a cancel (or a closed client) can stop
//! generation between tokens.
//!
//! Thinking is always off here (`think: false`, accepted by every model) and
//! any `<think>…</think>` block a model still emits is removed.

use std::time::Duration;

use anyhow::bail;
use futures_util::StreamExt;
use serde_json::json;

use super::embed::Backend;
use crate::engine::ChatEvent;

/// The chat model isn't installed in Ollama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatModelMissing(pub String);

impl std::fmt::Display for ChatModelMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "chat model '{}' is not installed", self.0)
    }
}

impl std::error::Error for ChatModelMissing {}

/// Generation was cancelled by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// One non-thinking chat completion.
#[derive(Clone, Debug)]
pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub user: &'a str,
    pub num_ctx: u32,
    pub num_predict: i32,
    pub temperature: f32,
    /// Whole-request timeout.
    pub timeout: Duration,
}

/// How often `cancelled()` is polled while waiting for the next token.
const CANCEL_POLL: Duration = Duration::from_millis(300);

/// Run `req` and return the reply text (trimmed, without `<think>` blocks).
/// `cancelled()` is polled while streaming; when it turns true the stream is
/// dropped (the engine stops generating) and `Err(Cancelled)` returned.
pub async fn chat(
    be: &Backend,
    req: &ChatRequest<'_>,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> anyhow::Result<String> {
    match tokio::time::timeout(req.timeout, run(be, req, cancelled)).await {
        Ok(r) => r,
        Err(_) => bail!("chat timed out after {} s", req.timeout.as_secs()),
    }
}

async fn run(
    be: &Backend,
    req: &ChatRequest<'_>,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> anyhow::Result<String> {
    let mut messages = Vec::new();
    if !req.system.is_empty() {
        messages.push(json!({ "role": "system", "content": req.system }));
    }
    messages.push(json!({ "role": "user", "content": req.user }));
    let call = crate::engine::ChatRequest {
        model: req.model.to_string(),
        messages,
        temperature: Some(req.temperature),
        max_tokens: u32::try_from(req.num_predict).ok().filter(|&n| n > 0),
        num_ctx: Some(req.num_ctx),
        tools: None,
        think: Some(false),
    };
    let mut stream =
        be.0.chat_stream(call)
            .await
            .map_err(|e| missing_or(e, req.model))?;
    let mut out = String::new();
    loop {
        let ev = tokio::select! {
            ev = stream.next() => ev,
            _ = tokio::time::sleep(CANCEL_POLL) => {
                if cancelled() {
                    return Err(Cancelled.into());
                }
                continue;
            }
        };
        if cancelled() {
            return Err(Cancelled.into());
        }
        match ev {
            Some(ev) => match ev.map_err(|e| missing_or(e, req.model))? {
                ChatEvent::Content { text } => out.push_str(&text),
                ChatEvent::Done { .. } => break,
                _ => {}
            },
            None => break,
        }
    }
    Ok(clean_reply(&out))
}

/// A "model not found" engine error becomes [`ChatModelMissing`].
fn missing_or(e: anyhow::Error, model: &str) -> anyhow::Error {
    let m = format!("{e:#}").to_lowercase();
    if m.contains("model") && m.contains("not found") && !m.contains("engine not found") {
        ChatModelMissing(model.to_string()).into()
    } else {
        e
    }
}

/// Remove `<think>…</think>` blocks (an unterminated one up to the end) and
/// surrounding whitespace.
pub fn clean_reply(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn think_blocks_are_removed() {
        assert_eq!(clean_reply("<think>hmm</think>\n\nAnswer"), "Answer");
        assert_eq!(clean_reply("A <think>x</think>B"), "A B");
        assert_eq!(clean_reply("Answer<think>unfinished"), "Answer");
        assert_eq!(clean_reply("  plain  "), "plain");
    }
}
