//! Ollama: health check, launching `ollama serve`, and the "use my Ollama"
//! [`Engine`] backend.
//!
//! Chat uses Ollama's native `/api/chat` (NDJSON), because its OpenAI-style
//! `/v1/chat/completions` has no per-request context length (`num_ctx`) and
//! would silently cut long chats to the model's default (often 4096).
//! Embeddings use `/v1/embeddings`; models come from `/api/tags` (sizes and
//! capabilities); pull and delete are Ollama's own `/api/pull` and `/api/delete`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::RwLock;

use super::{
    BoxFut, ChatEvent, ChatRequest, ChatStream, Engine, EngineKind, EngineStatus, ModelInfo,
    ModelSource,
};
use crate::config::Settings;

#[derive(Clone)]
pub struct Ollama {
    http: reqwest::Client,
}

impl Ollama {
    pub fn new() -> Self {
        // No overall timeout: chat and pull responses stream for a long time.
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("http client");
        Self { http }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Returns the Ollama version, or `None` if it is not reachable.
    pub async fn version(&self, base_url: &str) -> Option<String> {
        #[derive(Deserialize)]
        struct V {
            version: String,
        }
        let resp = self
            .http
            .get(format!("{base_url}/api/version"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        resp.json::<V>().await.ok().map(|v| v.version)
    }

    /// Start a background `ollama serve` (if installed) and wait until it answers.
    ///
    /// Only for a local URL (127.0.0.1 / localhost / ::1): a remote Ollama can't be
    /// started from here, so that just reports whether it answers. The wait after
    /// spawning is capped at [`START_WAIT`].
    pub async fn start(&self, base_url: &str) -> bool {
        if self.version(base_url).await.is_some() {
            return true;
        }
        if !is_local_url(base_url) {
            return false;
        }
        let Some(exe) = find_ollama_exe() else {
            return false;
        };
        if spawn_detached(&exe, &["serve"]).is_err() {
            return false;
        }
        let deadline = tokio::time::Instant::now() + START_WAIT;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            if let Ok(Some(_)) = tokio::time::timeout(left, self.version(base_url)).await {
                return true;
            }
        }
    }
}

/// The user's Ollama as an [`Engine`]. The URL is `Settings::ollama_url`.
pub struct OllamaEngine {
    ollama: Ollama,
    settings: Arc<RwLock<Settings>>,
}

impl OllamaEngine {
    pub fn new(ollama: Ollama, settings: Arc<RwLock<Settings>>) -> Arc<Self> {
        Arc::new(Self { ollama, settings })
    }

    async fn url(&self) -> String {
        self.settings.read().await.ollama_url.clone()
    }

    async fn get_json(&self, path: &str) -> anyhow::Result<Value> {
        let resp = self
            .ollama
            .http()
            .get(format!("{}{path}", self.url().await))
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .context("Ollama is not reachable")?;
        if !resp.status().is_success() {
            anyhow::bail!("Ollama: {}", super::error_text(resp).await);
        }
        Ok(resp.json().await?)
    }
}

impl Engine for OllamaEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Ollama
    }

    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async move {
            let v = self.get_json("/api/tags").await?;
            let mut out: Vec<ModelInfo> = v
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(ModelInfo {
                        id: m.get("name")?.as_str()?.to_string(),
                        source: ModelSource::Ollama,
                        size: m.get("size").and_then(Value::as_u64),
                        capabilities: m
                            .get("capabilities")
                            .and_then(Value::as_array)
                            .map(|c| {
                                c.iter()
                                    .filter_map(|x| x.as_str().map(String::from))
                                    .collect()
                            })
                            .filter(|c: &Vec<String>| !c.is_empty()),
                        path: None,
                    })
                })
                .collect();
            out.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(out)
        })
    }

    /// Starts `ollama serve` when needed; Ollama loads the model on first use.
    fn ensure_running<'a>(&'a self, _model: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async move {
            anyhow::ensure!(
                self.ollama.start(&self.url().await).await,
                "Ollama is not reachable"
            );
            Ok(())
        })
    }

    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream> {
        Box::pin(async move {
            self.ensure_running(&req.model).await?;
            let num_ctx = match req.num_ctx {
                Some(n) => n,
                None => self.settings.read().await.num_ctx,
            };
            let mut options = json!({ "num_ctx": num_ctx });
            if let Some(t) = req.temperature {
                options["temperature"] = json!(t);
            }
            if let Some(n) = req.max_tokens {
                options["num_predict"] = json!(n);
            }
            let mut body = json!({
                "model": req.model,
                "messages": to_ollama_messages(req.messages),
                "stream": true,
                "options": options,
            });
            if let Some(tools) = req.tools {
                body["tools"] = tools;
            }
            if let Some(think) = req.think {
                body["think"] = json!(think);
            }
            let resp = self
                .ollama
                .http()
                .post(format!("{}/api/chat", self.url().await))
                .json(&body)
                .send()
                .await
                .context("Ollama is not reachable")?;
            if !resp.status().is_success() {
                anyhow::bail!("Ollama: {}", super::error_text(resp).await);
            }
            Ok(ndjson_events(resp))
        })
    }

    fn embed<'a>(&'a self, model: &'a str, input: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            if input.is_empty() {
                return Ok(Vec::new());
            }
            self.ensure_running(model).await?;
            let n = input.len();
            let resp = self
                .ollama
                .http()
                .post(format!("{}/v1/embeddings", self.url().await))
                .json(&json!({ "model": model, "input": input }))
                .send()
                .await
                .context("Ollama is not reachable")?;
            if !resp.status().is_success() {
                anyhow::bail!("Ollama: {}", super::error_text(resp).await);
            }
            super::parse_embeddings(&resp.json::<Value>().await?, n)
        })
    }

    /// Ollama's own API: every loaded model (`/api/ps`) with `keep_alive: 0`.
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async move {
            let url = self.url().await;
            let ps = self.get_json("/api/ps").await?;
            let names = ps
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| m.get("name").and_then(Value::as_str));
            for name in names {
                self.ollama
                    .http()
                    .post(format!("{url}/api/generate"))
                    .timeout(Duration::from_secs(30))
                    .json(&json!({ "model": name, "keep_alive": 0 }))
                    .send()
                    .await
                    .context("Ollama is not reachable")?;
            }
            Ok(())
        })
    }

    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async move {
            let version = self.ollama.version(&self.url().await).await;
            let loaded = match version {
                Some(_) => self.get_json("/api/ps").await.ok(),
                None => None,
            };
            let model = loaded
                .as_ref()
                .and_then(|v| v.pointer("/models/0/name"))
                .and_then(Value::as_str)
                .map(String::from);
            Ok(EngineStatus {
                kind: Some(EngineKind::Ollama),
                available: version.is_some(),
                running: model.is_some(),
                model,
                version,
                ..Default::default()
            })
        })
    }
}

impl OllamaEngine {
    /// `POST /api/pull` (streamed NDJSON `{status, total?, completed?}` lines).
    pub async fn pull(&self, model: &str) -> anyhow::Result<reqwest::Response> {
        let url = self.url().await;
        anyhow::ensure!(self.ollama.start(&url).await, "Ollama is not reachable");
        let resp = self
            .ollama
            .http()
            .post(format!("{url}/api/pull"))
            .json(&json!({ "model": model, "stream": true }))
            .send()
            .await
            .context("Ollama is not reachable")?;
        if !resp.status().is_success() {
            anyhow::bail!("Ollama: {}", super::error_text(resp).await);
        }
        Ok(resp)
    }

    /// `DELETE /api/delete`.
    pub async fn delete(&self, model: &str) -> anyhow::Result<()> {
        let resp = self
            .ollama
            .http()
            .delete(format!("{}/api/delete", self.url().await))
            .timeout(Duration::from_secs(30))
            .json(&json!({ "model": model }))
            .send()
            .await
            .context("Ollama is not reachable")?;
        if !resp.status().is_success() {
            anyhow::bail!("Ollama: {}", super::error_text(resp).await);
        }
        Ok(())
    }
}

/// One `/api/chat` NDJSON line → events. Returns true when the stream is over
/// (done or an error).
fn ollama_line(v: &Value, out: &mut Vec<anyhow::Result<ChatEvent>>, calls_seen: &mut u64) -> bool {
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        out.push(Err(anyhow::anyhow!("Ollama: {e}")));
        return true;
    }
    let msg = v.get("message");
    let text = |k: &str| {
        msg.and_then(|m| m.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    if let Some(text) = text("thinking") {
        out.push(Ok(ChatEvent::Reasoning { text }));
    }
    if let Some(text) = text("content") {
        out.push(Ok(ChatEvent::Content { text }));
    }
    if let Some(calls) = msg
        .and_then(|m| m.get("tool_calls"))
        .filter(|c| !c.is_null())
    {
        // Whole calls without a top-level `index`: number them across the
        // stream so calls sent in separate lines are not merged.
        let mut calls = calls.clone();
        if let Value::Array(list) = &mut calls {
            for c in list.iter_mut().filter(|c| c.is_object()) {
                c["index"] = json!(*calls_seen);
                *calls_seen += 1;
            }
        }
        out.push(Ok(ChatEvent::ToolCalls { calls }));
    }
    if v.get("done").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    let usage = match (n("prompt_eval_count"), n("eval_count")) {
        (None, None) => None,
        (p, c) => Some(json!({
            "prompt_tokens": p.unwrap_or(0),
            "completion_tokens": c.unwrap_or(0),
        })),
    };
    let timings = match (n("eval_count"), n("eval_duration")) {
        (Some(c), Some(d)) if d > 0 => Some(json!({
            "predicted_n": c,
            "predicted_ms": d as f64 / 1e6,
            "predicted_per_second": c as f64 / (d as f64 / 1e9),
        })),
        _ => None,
    };
    out.push(Ok(ChatEvent::Done {
        finish_reason: v
            .get("done_reason")
            .and_then(Value::as_str)
            .map(String::from),
        usage,
        timings,
    }));
    true
}

/// OpenAI-style history → Ollama's `/api/chat` shape: tool-call `arguments`
/// are objects (a JSON string is refused), and a tool result names its tool
/// (`tool_name`, looked up by `tool_call_id`).
fn to_ollama_messages(mut msgs: Vec<Value>) -> Vec<Value> {
    let mut names: Vec<(String, String)> = Vec::new();
    for m in &mut msgs {
        // OpenAI content parts (text + `data:` image URLs) → `content` text + base64 `images`.
        if let Some(parts) = m.get("content").and_then(Value::as_array).cloned() {
            let mut text = String::new();
            let mut images = Vec::new();
            for p in &parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") => text.push_str(p["text"].as_str().unwrap_or("")),
                    Some("image_url") => {
                        let url = p["image_url"]["url"].as_str().unwrap_or("");
                        if let Some((_, b64)) = url.split_once(";base64,") {
                            images.push(json!(b64));
                        }
                    }
                    _ => {}
                }
            }
            m["content"] = json!(text);
            if !images.is_empty() {
                m["images"] = json!(images);
            }
        }
        if let Some(calls) = m.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for c in calls {
                let id = c
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let Some(f) = c.get_mut("function") else {
                    continue;
                };
                if let Some(name) = f.get("name").and_then(Value::as_str) {
                    names.push((id, name.to_string()));
                }
                if let Some(Value::String(s)) = f.get("arguments") {
                    let obj = serde_json::from_str::<Value>(s)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                    f["arguments"] = obj;
                }
            }
        } else if m.get("role").and_then(Value::as_str) == Some("tool")
            && m.get("tool_name").is_none()
        {
            let id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
            if let Some((_, name)) = names.iter().rev().find(|(i, _)| i == id) {
                m["tool_name"] = json!(name);
            }
        }
    }
    msgs
}

/// Returns true when the stream is over (done or error).
fn decode_line(
    line: &[u8],
    out: &mut Vec<anyhow::Result<ChatEvent>>,
    calls_seen: &mut u64,
) -> bool {
    let line = String::from_utf8_lossy(line);
    let line = line.trim();
    if line.is_empty() {
        return false;
    }
    match serde_json::from_str::<Value>(line) {
        Ok(v) => ollama_line(&v, out, calls_seen),
        Err(e) => {
            out.push(Err(anyhow::anyhow!("Ollama stream: bad line ({e})")));
            true
        }
    }
}

/// Decode an `/api/chat` NDJSON stream; it ends with exactly one `Done` (or an error).
pub(crate) fn ndjson_events(resp: reqwest::Response) -> ChatStream {
    use futures_util::StreamExt;
    use std::collections::VecDeque;
    type Body = futures_util::stream::BoxStream<'static, reqwest::Result<Vec<u8>>>;
    struct St {
        body: Body,
        buf: Vec<u8>,
        queue: VecDeque<anyhow::Result<ChatEvent>>,
        finished: bool,
        calls_seen: u64,
    }
    let st = St {
        body: resp.bytes_stream().map(|r| r.map(|b| b.to_vec())).boxed(),
        buf: Vec::new(),
        queue: VecDeque::new(),
        finished: false,
        calls_seen: 0,
    };
    futures_util::stream::unfold(st, |mut st| async move {
        loop {
            if let Some(ev) = st.queue.pop_front() {
                return Some((ev, st));
            }
            if st.finished {
                return None;
            }
            let mut out = Vec::new();
            match st.body.next().await {
                Some(Ok(bytes)) => {
                    st.buf.extend_from_slice(&bytes);
                    while let Some(nl) = st.buf.iter().position(|&b| b == b'\n') {
                        let line: Vec<u8> = st.buf.drain(..=nl).collect();
                        if decode_line(&line, &mut out, &mut st.calls_seen) {
                            st.finished = true;
                            break;
                        }
                    }
                }
                Some(Err(e)) => {
                    st.finished = true;
                    out.push(Err(anyhow::anyhow!("Ollama stream: {e}")));
                }
                None => {
                    st.finished = true;
                    let line = std::mem::take(&mut st.buf);
                    if !decode_line(&line, &mut out, &mut st.calls_seen) {
                        out.push(Ok(ChatEvent::Done {
                            finish_reason: None,
                            usage: None,
                            timings: None,
                        }));
                    }
                }
            }
            st.queue.extend(out);
        }
    })
    .boxed()
}

/// Longest wait for a freshly spawned `ollama serve` to answer.
const START_WAIT: Duration = Duration::from_secs(20);

/// The URL points at this machine (so `ollama serve` here would serve it).
fn is_local_url(url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
    else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn find_ollama_exe() -> Option<PathBuf> {
    let candidates = [
        dirs::data_local_dir().map(|d| d.join(r"Programs\Ollama\ollama.exe")),
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"Ollama\ollama.exe")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.exists())
        .or_else(|| {
            // Fall back to PATH lookup.
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|d| d.join("ollama.exe"))
                    .find(|p| p.exists())
            })
        })
}

/// Spawn a process with no console window that outlives this app.
fn spawn_detached(exe: &PathBuf, args: &[&str]) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    }
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_chat_lines_become_events() {
        let mut out = Vec::new();
        let lines = [
            r#"{"message":{"role":"assistant","content":"","thinking":"hmm"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"Hi"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":5,"eval_count":20,"eval_duration":500000000}"#,
        ];
        let ends: Vec<bool> = lines
            .iter()
            .map(|l| decode_line(l.as_bytes(), &mut out, &mut 0))
            .collect();
        assert_eq!(ends, [false, false, true]);
        let ev: Vec<ChatEvent> = out.into_iter().map(Result::unwrap).collect();
        assert_eq!(ev[0], ChatEvent::Reasoning { text: "hmm".into() });
        assert_eq!(ev[1], ChatEvent::Content { text: "Hi".into() });
        let ChatEvent::Done {
            finish_reason,
            usage,
            timings,
        } = &ev[2]
        else {
            panic!("{ev:?}")
        };
        assert_eq!(finish_reason.as_deref(), Some("stop"));
        assert_eq!(usage.as_ref().unwrap()["completion_tokens"], 20);
        assert_eq!(timings.as_ref().unwrap()["predicted_per_second"], 40.0);
        let mut out = Vec::new();
        assert!(decode_line(
            br#"{"error":"model not found"}"#,
            &mut out,
            &mut 0
        ));
        assert!(out[0].is_err());
    }

    #[test]
    fn tool_calls_in_separate_lines_stay_separate() {
        // Ollama sends whole calls without a top-level `index`, one per line.
        let mut out = Vec::new();
        let mut n = 0;
        for l in [
            r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"search_files","arguments":{"query":"a"}}}]},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"amount_in_words","arguments":{"number":"5"}}}]},"done":false}"#,
        ] {
            decode_line(l.as_bytes(), &mut out, &mut n);
        }
        let mut parts = crate::tools::CallParts::default();
        for ev in out {
            if let Ok(ChatEvent::ToolCalls { calls }) = ev {
                parts.push(&calls);
            }
        }
        let calls = parts.finish();
        let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["search_files", "amount_in_words"]);
    }

    #[test]
    fn tool_history_is_sent_in_ollama_shape() {
        let msgs = vec![
            json!({"role":"user","content":"hi"}),
            json!({"role":"assistant","content":"","tool_calls":[
                {"id":"call_0","type":"function","function":{"name":"amount_in_words","arguments":"{\"number\":\"5\"}"}},
                {"id":"call_1","type":"function","function":{"name":"bad","arguments":"not json"}}
            ]}),
            json!({"role":"tool","tool_call_id":"call_0","content":"خمسة"}),
        ];
        let m = to_ollama_messages(msgs);
        assert_eq!(m[0], json!({"role":"user","content":"hi"}));
        assert_eq!(
            m[1]["tool_calls"][0]["function"]["arguments"],
            json!({"number":"5"})
        );
        assert_eq!(m[1]["tool_calls"][1]["function"]["arguments"], json!({}));
        assert_eq!(m[2]["tool_name"], "amount_in_words");
        assert_eq!(m[2]["content"], "خمسة");
    }

    #[test]
    fn image_parts_become_ollama_images() {
        let msgs = vec![json!({"role":"user","content":[
            {"type":"text","text":"ما هذا؟"},
            {"type":"image_url","image_url":{"url":"data:image/jpeg;base64,QUJD"}}
        ]})];
        let m = to_ollama_messages(msgs);
        assert_eq!(
            m[0],
            json!({"role":"user","content":"ما هذا؟","images":["QUJD"]})
        );
    }

    #[test]
    fn local_urls_only() {
        assert!(is_local_url("http://127.0.0.1:11434"));
        assert!(is_local_url("http://localhost:11434"));
        assert!(is_local_url("http://LOCALHOST"));
        assert!(is_local_url("http://[::1]:11434"));
        assert!(!is_local_url("http://192.168.1.5:11434"));
        assert!(!is_local_url("https://ollama.example.com"));
        assert!(!is_local_url("http://localhost.evil.com"));
        assert!(!is_local_url("not a url"));
    }
}
