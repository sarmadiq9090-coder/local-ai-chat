//! Ollama: health check, launching `ollama serve`, and the "use my Ollama"
//! [`Engine`] backend over Ollama's OpenAI-compatible API (`/v1/*`).
//! (Moved from `src/ollama.rs`; the UI's `/api/ollama/*` proxy still uses
//! [`Ollama`] until WP3.)

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::RwLock;

use super::{
    BoxFut, ChatRequest, ChatStream, Engine, EngineKind, EngineStatus, ModelInfo, ModelSource,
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
            let v = self.get_json("/v1/models").await?;
            let mut out: Vec<ModelInfo> = v
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| m.get("id").and_then(Value::as_str))
                .map(|id| ModelInfo {
                    id: id.to_string(),
                    source: ModelSource::Ollama,
                    size: None,
                    path: None,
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
            let mut body = json!({
                "model": req.model,
                "messages": req.messages,
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            if let Some(t) = req.temperature {
                body["temperature"] = json!(t);
            }
            if let Some(n) = req.max_tokens {
                body["max_tokens"] = json!(n);
            }
            if let Some(tools) = req.tools {
                body["tools"] = tools;
            }
            if req.think == Some(false) {
                body["reasoning_effort"] = json!("none");
            }
            let resp = self
                .ollama
                .http()
                .post(format!("{}/v1/chat/completions", self.url().await))
                .json(&body)
                .send()
                .await
                .context("Ollama is not reachable")?;
            if !resp.status().is_success() {
                anyhow::bail!("Ollama: {}", super::error_text(resp).await);
            }
            Ok(super::sse::chat_events(resp, ()))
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
    use super::is_local_url;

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
