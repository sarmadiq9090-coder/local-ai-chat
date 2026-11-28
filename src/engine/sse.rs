//! Decoder for OpenAI-style streamed chat completions (`text/event-stream`),
//! as sent by llama-server and Ollama's `/v1/chat/completions`.

use futures_util::{StreamExt, stream};
use serde_json::Value;

use super::{ChatEvent, ChatStream};

/// Longest SSE line we keep buffering before giving up (a broken server).
const MAX_LINE: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct SseDecoder {
    buf: Vec<u8>,
    finish_reason: Option<String>,
    usage: Option<Value>,
    timings: Option<Value>,
    done: bool,
}

impl SseDecoder {
    /// Feed raw bytes; returns the events completed by them. After `[DONE]`
    /// (or an error) further input is ignored.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<anyhow::Result<ChatEvent>> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        self.buf.extend_from_slice(bytes);
        while let Some(nl) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=nl).collect();
            self.line(&line, &mut out);
            if self.done {
                self.buf.clear();
                return out;
            }
        }
        if self.buf.len() > MAX_LINE {
            self.done = true;
            out.push(Err(anyhow::anyhow!("engine stream: line too long")));
        }
        out
    }

    /// End of input: flush a last unterminated line and emit `Done` once.
    pub(crate) fn finish(&mut self) -> Vec<anyhow::Result<ChatEvent>> {
        let mut out = Vec::new();
        if !self.done && !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.line(&line, &mut out);
        }
        if !self.done {
            out.push(Ok(self.done_event()));
            self.done = true;
        }
        out
    }

    fn done_event(&mut self) -> ChatEvent {
        ChatEvent::Done {
            finish_reason: self.finish_reason.take(),
            usage: self.usage.take(),
            timings: self.timings.take(),
        }
    }

    fn line(&mut self, raw: &[u8], out: &mut Vec<anyhow::Result<ChatEvent>>) {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches(['\r', '\n']);
        // Comments (": ping"), `event:`/`id:` fields and blank separators carry nothing.
        let Some(data) = line.strip_prefix("data:") else {
            return;
        };
        let data = data.trim();
        if data == "[DONE]" {
            out.push(Ok(self.done_event()));
            self.done = true;
            return;
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                self.done = true;
                out.push(Err(anyhow::anyhow!("engine stream: bad JSON ({e})")));
                return;
            }
        };
        if let Some(err) = v.get("error") {
            self.done = true;
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| err.to_string());
            out.push(Err(anyhow::anyhow!("engine: {msg}")));
            return;
        }
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            self.usage = Some(u.clone());
        }
        if let Some(t) = v.get("timings").filter(|t| !t.is_null()) {
            self.timings = Some(t.clone());
        }
        let Some(choice) = v.get("choices").and_then(|c| c.get(0)) else {
            return;
        };
        if let Some(r) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(r.to_string());
        }
        let Some(delta) = choice.get("delta") else {
            return;
        };
        // llama-server: `reasoning_content`; Ollama: `reasoning`.
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta.get(key).and_then(Value::as_str)
                && !text.is_empty()
            {
                out.push(Ok(ChatEvent::Reasoning { text: text.into() }));
            }
        }
        if let Some(text) = delta.get("content").and_then(Value::as_str)
            && !text.is_empty()
        {
            out.push(Ok(ChatEvent::Content { text: text.into() }));
        }
        if let Some(calls) = delta.get("tool_calls").filter(|c| !c.is_null()) {
            out.push(Ok(ChatEvent::ToolCalls {
                calls: calls.clone(),
            }));
        }
    }
}

/// Turn a streaming HTTP response into [`ChatEvent`]s. `guard` is dropped as
/// soon as the last event (`Done` or an error) is handed out, or when the
/// caller drops the stream (it tracks activity and the chat instance lease).
pub(crate) fn chat_events<G: Send + 'static>(resp: reqwest::Response, guard: G) -> ChatStream {
    let bytes = resp.bytes_stream();
    let state = (bytes, SseDecoder::default(), Some(guard));
    stream::unfold(state, |(mut bytes, mut dec, guard)| async move {
        // `None`: the stream has ended.
        guard.as_ref()?;
        loop {
            match bytes.next().await {
                Some(Ok(chunk)) => {
                    let evs = dec.push(&chunk);
                    if !evs.is_empty() {
                        let guard = if dec.done { None } else { guard };
                        return Some((stream::iter(evs), (bytes, dec, guard)));
                    }
                }
                Some(Err(e)) => {
                    let evs = vec![Err(anyhow::anyhow!("engine stream: {e}"))];
                    return Some((stream::iter(evs), (bytes, dec, None)));
                }
                None => {
                    let evs = dec.finish();
                    return Some((stream::iter(evs), (bytes, dec, None)));
                }
            }
        }
    })
    .flatten()
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(evs: Vec<anyhow::Result<ChatEvent>>) -> Vec<ChatEvent> {
        evs.into_iter().map(|e| e.unwrap()).collect()
    }

    #[test]
    fn decodes_llama_stream_split_anywhere() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hm\"}}]}\n\n",
            ": ping\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"مرح\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"با\"}}]}\n\n",
            "data: {\"choices\":[{\"finish_reason\":\"stop\",\"delta\":{}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"completion_tokens\":2},\"timings\":{\"predicted_n\":2}}\n\n",
            "data: [DONE]\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"ignored\"}}]}\n\n",
        );
        let bytes = body.as_bytes();
        // Every split point, including inside multi-byte Arabic characters.
        for cut in 0..bytes.len() {
            let mut d = SseDecoder::default();
            let mut evs = ok(d.push(&bytes[..cut]));
            evs.extend(ok(d.push(&bytes[cut..])));
            evs.extend(ok(d.finish()));
            assert_eq!(
                evs,
                vec![
                    ChatEvent::Reasoning { text: "hm".into() },
                    ChatEvent::Content {
                        text: "مرح".into()
                    },
                    ChatEvent::Content {
                        text: "با".into()
                    },
                    ChatEvent::Done {
                        finish_reason: Some("stop".into()),
                        usage: Some(serde_json::json!({"completion_tokens":2})),
                        timings: Some(serde_json::json!({"predicted_n":2})),
                    },
                ],
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn ollama_reasoning_and_tool_calls() {
        let mut d = SseDecoder::default();
        let evs = ok(d.push(
            b"data: {\"choices\":[{\"delta\":{\"reasoning\":\"r\",\"tool_calls\":[{\"index\":0}]}}]}\n",
        ));
        assert_eq!(
            evs,
            vec![
                ChatEvent::Reasoning { text: "r".into() },
                ChatEvent::ToolCalls {
                    calls: serde_json::json!([{"index":0}])
                },
            ]
        );
        // No [DONE]: end of body still yields one Done.
        assert!(matches!(
            ok(d.finish()).as_slice(),
            [ChatEvent::Done { .. }]
        ));
        assert!(d.finish().is_empty());
    }

    #[test]
    fn error_object_ends_the_stream() {
        let mut d = SseDecoder::default();
        let evs = d.push(b"data: {\"error\":{\"message\":\"context too long\"}}\n");
        assert_eq!(evs.len(), 1);
        assert!(
            evs[0]
                .as_ref()
                .unwrap_err()
                .to_string()
                .contains("context too long")
        );
        assert!(d.finish().is_empty());
        let mut d = SseDecoder::default();
        assert!(d.push(b"data: {nope\n")[0].is_err());
    }
}
