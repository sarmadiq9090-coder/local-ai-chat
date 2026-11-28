//! The neutral local-engine API (Lemon 3.0): status, models, catalog, pull,
//! delete, chat and unload for the bundled llama-server or the user's Ollama,
//! and (portable build only) the first-run download of the engine itself.
//! The backend is the request's `engine` field/query, else the `engine`
//! setting. See `docs/API.md`.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::{
    Json, Router,
    body::Body,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::engine::catalog::{self, CATALOG, STORE_MODE};
use crate::engine::download::{self, DlError};
use crate::engine::{ChatRequest, EngineKind, ModelSource, devices};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    let r = Router::new();
    // The Store package ships the engine: no download route there.
    #[cfg(not(feature = "store"))]
    let r = r.route("/engine/install", post(install_engine));
    r.route("/engine/status", get(status))
        .route("/engine/models", get(models))
        .route("/engine/catalog", get(catalog_list))
        .route("/engine/pull", post(pull))
        .route("/engine/delete", delete(remove))
        .route("/engine/chat", post(chat))
        .route("/engine/unload", post(unload))
        .route("/engine/warmup", post(warmup))
}

#[derive(Deserialize, Default)]
struct Pick {
    engine: Option<EngineKind>,
}

/// The requested backend, else the `engine` setting.
async fn pick(s: &AppState, asked: Option<EngineKind>) -> EngineKind {
    if let Some(k) = asked {
        return k;
    }
    match s.settings.read().await.engine.as_str() {
        "ollama" => EngineKind::Ollama,
        _ => EngineKind::Llama,
    }
}

/// Engine error → `{"error", "code"}` code for the UI.
fn error_code(e: &anyhow::Error) -> &'static str {
    let m = format!("{e:#}");
    if m.contains("engine not found") {
        "engine_missing"
    } else if m.contains("Ollama is not reachable") {
        "ollama_unreachable"
    } else if m.contains("model not found") || m.contains("not a model file name") {
        "model_not_found"
    } else if m.contains("did not start")
        || m.contains("exited during start")
        || m.contains("did not answer")
    {
        "engine_start"
    } else {
        "engine_error"
    }
}

fn api_error(e: anyhow::Error) -> ApiError {
    let code = error_code(&e);
    let status = match code {
        "ollama_unreachable" => StatusCode::BAD_GATEWAY,
        "model_not_found" => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, format!("{e:#}")).with_code(code)
}

fn ndjson(rx: mpsc::Receiver<Value>) -> Response {
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let v = rx.recv().await?;
        let mut line = serde_json::to_vec(&v).unwrap_or_default();
        line.push(b'\n');
        Some((Ok::<_, std::io::Error>(line), rx))
    });
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

// ---------- status ----------

async fn status(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let engine = pick(&s, None).await;
    let llama = s
        .engines
        .get(EngineKind::Llama)
        .status()
        .await
        .map_err(api_error)?;
    let ollama = s
        .engines
        .get(EngineKind::Ollama)
        .status()
        .await
        .map_err(api_error)?;
    Ok(Json(json!({
        "engine": engine,
        "store_mode": STORE_MODE,
        "llama": llama,
        "ollama": ollama,
        "devices": s.engines.llama.devices().await,
        "ram": devices::ram(),
        "engine_download": engine_download(&s, llama.available),
    })))
}

/// `{size, partial, busy}` while the engine can be downloaded (portable
/// build, no engine yet), else null.
#[cfg(not(feature = "store"))]
fn engine_download(s: &AppState, available: bool) -> Value {
    use crate::engine::install;
    let Ok(pin) = install::current() else {
        return Value::Null;
    };
    if available {
        return Value::Null;
    }
    let part = download::part_path(&install_work_dir(s).join(pin.zip_name()));
    json!({
        "size": pin.size,
        "partial": std::fs::metadata(part).map_or(0, |m| m.len()),
        "busy": INSTALLING.load(std::sync::atomic::Ordering::SeqCst),
    })
}

#[cfg(feature = "store")]
fn engine_download(_: &AppState, _: bool) -> Value {
    Value::Null
}

// ---------- engine download (portable build) ----------

#[cfg(not(feature = "store"))]
static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `%LOCALAPPDATA%\LocalAiChat` (the models folder's parent).
#[cfg(not(feature = "store"))]
fn local_dir(s: &AppState) -> std::path::PathBuf {
    s.paths
        .models_dir
        .parent()
        .map_or_else(|| s.paths.data_dir.clone(), std::path::Path::to_path_buf)
}

/// Where the zip waits (and resumes) while it downloads.
#[cfg(not(feature = "store"))]
fn install_work_dir(s: &AppState) -> std::path::PathBuf {
    local_dir(s).join("engine-download")
}

/// NDJSON progress: `{"status":"downloading",completed,total}`, `verifying`,
/// `extracting`, then `{"status":"success"}` or `{"error","code"}`. Closing
/// the response pauses (the partial zip is kept for a resume). On success
/// the bundled engine becomes the active backend.
#[cfg(not(feature = "store"))]
async fn install_engine(State(s): State<AppState>) -> ApiResult<Response> {
    use std::sync::atomic::Ordering;

    use crate::engine::install::{self, Stage};

    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            INSTALLING.store(false, Ordering::SeqCst);
        }
    }

    let pin = install::current()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err(ApiError::new(StatusCode::CONFLICT, "already downloading").with_code("busy"));
    }
    let done = Done;
    let (tx, rx) = mpsc::channel::<Value>(64);
    tokio::spawn(async move {
        let _done = done;
        if !s.engines.llama.server_exe().is_file() {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(std::path::Path::to_path_buf))
                .unwrap_or_default();
            let target = install::target_dir(&exe_dir, &local_dir(&s));
            let mut last = Instant::now() - Duration::from_secs(1);
            let progress = |st: Stage| {
                let line = match st {
                    Stage::Downloading { done, total } => {
                        if last.elapsed() < Duration::from_millis(250) {
                            return;
                        }
                        last = Instant::now();
                        json!({ "status": "downloading", "completed": done, "total": total })
                    }
                    Stage::Verifying => json!({ "status": "verifying" }),
                    Stage::Extracting => json!({ "status": "extracting" }),
                };
                let _ = tx.try_send(line);
            };
            let http = s.ollama.http().clone();
            let work = install_work_dir(&s);
            let r = install::install(&http, &pin, &pin.url, &work, &target, progress, tx.closed())
                .await;
            match r {
                Ok(()) => s.engines.llama.set_engine_dir(target),
                Err(DlError::Canceled) => return,
                Err(e) => {
                    eprintln!("engine download: {e}");
                    let _ = tx
                        .send(json!({ "error": e.to_string(), "code": e.code() }))
                        .await;
                    return;
                }
            }
        }
        // Switch to the bundled engine (it was Ollama while the engine was missing).
        {
            let mut cur = s.settings.write().await;
            let mut new = cur.clone();
            new.engine = "llama".into();
            new.engine_unsaved = false;
            if let Err(e) = new.save(&s.paths.settings_file) {
                eprintln!("engine download: settings not saved: {e:#}");
            }
            *cur = new;
        }
        let _ = tx.send(json!({ "status": "success" })).await;
    });
    Ok(ndjson(rx))
}

// ---------- models ----------

async fn models(State(s): State<AppState>, Query(q): Query<Pick>) -> ApiResult<Json<Value>> {
    let engine = pick(&s, q.engine).await;
    let list = s.engines.get(engine).models().await.map_err(api_error)?;
    let models: Vec<Value> = list
        .into_iter()
        .map(|m| {
            let mut v = serde_json::to_value(&m).unwrap_or_default();
            if let Some(e) = (m.source != ModelSource::Ollama)
                .then(|| catalog::by_file(&m.id))
                .flatten()
            {
                v["catalog_id"] = json!(e.id);
                v["display_name"] = json!(e.name);
                v["licence"] = json!(e.licence);
                v["licence_url"] = json!(e.licence_url);
            }
            v
        })
        .collect();
    Ok(Json(json!({ "engine": engine, "models": models })))
}

// ---------- catalog ----------

async fn catalog_list(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let installed = s
        .engines
        .get(EngineKind::Llama)
        .models()
        .await
        .unwrap_or_default();
    let devices = s.engines.llama.devices().await;
    let ram = devices::ram();
    let vram = catalog::discrete_vram_mib(&devices);
    let gpu = devices
        .iter()
        .filter(|d| !catalog::is_integrated(&d.name) && d.total_mib == vram)
        .map(|d| d.name.clone())
        .next();
    let active = ACTIVE.lock().unwrap().clone();
    let entries: Vec<Value> = CATALOG
        .iter()
        .map(|e| {
            let have = installed
                .iter()
                .find(|m| m.id.eq_ignore_ascii_case(e.model.file));
            let part = download::part_path(&s.paths.models_dir.join(e.model.file));
            let mut v = serde_json::to_value(e).unwrap_or_default();
            v["total_size"] = json!(e.total_size());
            v["installed"] = json!(have.is_some());
            v["source"] = json!(have.map(|m| m.source));
            // voice: the speech models and the read-aloud voice are not .gguf files, so
            // the engine's list never has them.
            if matches!(e.kind, catalog::Kind::Speech | catalog::Kind::Tts)
                && crate::voice::entry_path(&s.paths, e).is_some()
            {
                v["installed"] = json!(true);
                v["source"] = json!(ModelSource::User);
            }
            v["partial"] = json!(std::fs::metadata(part).map_or(0, |m| m.len()));
            v["downloading"] = json!(active.contains(e.id));
            v
        })
        .collect();
    let starter = installed
        .iter()
        .find(|m| m.source == ModelSource::Starter)
        .map(|m| m.id.clone());
    Ok(Json(json!({
        "store_mode": STORE_MODE,
        "entries": entries,
        "recommended": catalog::recommend(ram.map_or(0, |r| r.total_bytes), vram),
        "hardware": { "ram_bytes": ram.map(|r| r.total_bytes), "vram_mib": vram, "gpu": gpu },
        "starter": starter,
    })))
}

// ---------- pull ----------

/// Catalog ids being downloaded right now (one download per entry).
static ACTIVE: LazyLock<Mutex<HashSet<&'static str>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct ActiveGuard(&'static str);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().remove(self.0);
    }
}

#[derive(Deserialize)]
struct PullBody {
    /// Catalog id (bundled engine).
    id: Option<String>,
    engine: Option<EngineKind>,
    /// Ollama model tag (`engine: "ollama"`; not in Store mode).
    model: Option<String>,
}

async fn pull(State(s): State<AppState>, Json(b): Json<PullBody>) -> ApiResult<Response> {
    if let Some(id) = b.id {
        return pull_catalog(s, &id);
    }
    let model = b
        .model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .ok_or_else(|| ApiError::bad_request("give a catalog `id` or an Ollama `model`"))?;
    if pick(&s, b.engine).await != EngineKind::Ollama {
        return Err(ApiError::bad_request(
            "the bundled engine downloads catalog models only",
        ));
    }
    if STORE_MODE {
        return Err(
            ApiError::bad_request("only catalog models can be downloaded").with_code("store_mode"),
        );
    }
    let resp = s.engines.ollama.pull(&model).await.map_err(api_error)?;
    // Ollama's own NDJSON progress, streamed through; closing it stops the pull.
    let stream = resp
        .bytes_stream()
        .map(|r| r.map_err(std::io::Error::other));
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

fn pull_catalog(s: AppState, id: &str) -> ApiResult<Response> {
    let entry = catalog::by_id(id).ok_or_else(|| ApiError::not_found("not in the catalog"))?;
    if !ACTIVE.lock().unwrap().insert(entry.id) {
        return Err(ApiError::new(StatusCode::CONFLICT, "already downloading").with_code("busy"));
    }
    let guard = ActiveGuard(entry.id);
    let (tx, rx) = mpsc::channel::<Value>(64);
    let http = s.ollama.http().clone();
    tokio::spawn(async move {
        let _guard = guard;
        let total = entry.total_size();
        let mmproj = entry.mmproj.map(|m| (entry.mmproj_name(), m));
        let files = std::iter::once((entry.model.file.to_string(), entry.model)).chain(mmproj);
        let mut before = 0u64;
        for (name, f) in files {
            let dest = s.paths.models_dir.join(&name);
            if std::fs::metadata(&dest).is_ok_and(|m| m.len() == f.size) {
                before += f.size;
                continue;
            }
            let mut last = Instant::now() - Duration::from_secs(1);
            let progress = |done: u64| {
                if done == f.size {
                    let _ = tx.try_send(json!({ "status": "verifying" }));
                } else if last.elapsed() >= Duration::from_millis(250) {
                    last = Instant::now();
                    let _ = tx.try_send(json!({
                        "status": "downloading", "completed": before + done, "total": total,
                    }));
                }
            };
            let url = entry.url(f.file);
            let r =
                download::fetch(&http, &url, &dest, f.size, f.sha256, progress, tx.closed()).await;
            match r {
                Ok(()) => before += f.size,
                Err(DlError::Canceled) => return,
                Err(e) => {
                    eprintln!("download {}: {e}", entry.id);
                    let _ = tx
                        .send(json!({ "error": e.to_string(), "code": e.code() }))
                        .await;
                    return;
                }
            }
        }
        let _ = tx
            .send(json!({ "status": "success", "model": entry.model.file }))
            .await;
    });
    Ok(ndjson(rx))
}

// ---------- delete ----------

#[derive(Deserialize)]
struct DeleteBody {
    engine: Option<EngineKind>,
    model: String,
}

async fn remove(State(s): State<AppState>, Json(b): Json<DeleteBody>) -> ApiResult<Json<Value>> {
    if pick(&s, b.engine).await == EngineKind::Ollama {
        s.engines.ollama.delete(&b.model).await.map_err(api_error)?;
        return Ok(Json(json!({ "ok": true })));
    }
    let model = b.model.as_str();
    let valid = !model.is_empty()
        && !model.contains(['/', '\\', ':'])
        && !model.contains("..")
        && (model.to_ascii_lowercase().ends_with(".gguf")
            || catalog::by_file(model)
                .is_some_and(|e| matches!(e.kind, catalog::Kind::Speech | catalog::Kind::Tts)));
    if !valid {
        return Err(ApiError::bad_request("not a model file name"));
    }
    let path = s.paths.models_dir.join(model);
    if !path.is_file() {
        let shipped = s
            .engines
            .llama
            .config()
            .model_dirs
            .iter()
            .any(|(src, d)| *src == ModelSource::Starter && d.join(model).is_file());
        return Err(if shipped {
            ApiError::bad_request("the starter model is part of Lemon and can't be deleted")
                .with_code("read_only")
        } else {
            ApiError::not_found("model not found").with_code("model_not_found")
        });
    }
    s.engines.llama.release(model).await;
    if catalog::by_file(model).is_some_and(|e| e.kind == catalog::Kind::Speech) {
        crate::voice::stop().await; // the speech server holds its model file open
    }
    if catalog::by_file(model).is_some_and(|e| e.kind == catalog::Kind::Tts) {
        crate::voice::tts::stop(); // the loaded voice holds its file
    }
    std::fs::remove_file(&path)?;
    for extra in [
        s.paths.models_dir.join(catalog::mmproj_name(model)),
        download::part_path(&path),
    ] {
        let _ = std::fs::remove_file(extra);
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------- chat ----------

#[derive(Deserialize)]
struct ChatBody {
    engine: Option<EngineKind>,
    #[serde(flatten)]
    req: ChatRequest,
}

/// NDJSON `ChatEvent` lines; first `{"type":"loading"}` when the model has to
/// be loaded; a failure is an `{"error","code"}` line. Closing the response
/// stops the generation.
async fn chat(State(s): State<AppState>, Json(b): Json<ChatBody>) -> ApiResult<Response> {
    imagegen_guard()?;
    let kind = pick(&s, b.engine).await;
    let engine = s.engines.get(kind);
    let req = b.req;
    if req.model.trim().is_empty() {
        return Err(ApiError::bad_request("no model"));
    }
    if kind == EngineKind::Llama {
        let known = engine.models().await.unwrap_or_default();
        if !known.iter().any(|m| m.id == req.model) {
            return Err(
                ApiError::not_found(format!("model not found: {}", req.model))
                    .with_code("model_not_found"),
            );
        }
    }
    let loaded = engine
        .status()
        .await
        .is_ok_and(|st| st.running && st.model.as_deref() == Some(req.model.as_str()));
    let (tx, rx) = mpsc::channel::<Value>(64);
    tokio::spawn(async move {
        // Background tasks wait between steps while this reply runs.
        let _busy = crate::tasks::chat_busy();
        if !loaded && tx.send(json!({ "type": "loading" })).await.is_err() {
            return;
        }
        let mut stream = tokio::select! {
            _ = tx.closed() => return,
            r = engine.chat_stream(req) => match r {
                Ok(st) => st,
                Err(e) => {
                    let _ = tx.send(json!({ "error": format!("{e:#}"), "code": error_code(&e) })).await;
                    return;
                }
            },
        };
        loop {
            let ev = tokio::select! {
                _ = tx.closed() => return,
                ev = stream.next() => ev,
            };
            let line = match ev {
                Some(Ok(ev)) => serde_json::to_value(&ev).unwrap_or_default(),
                Some(Err(e)) => json!({ "error": format!("{e:#}"), "code": error_code(&e) }),
                None => return,
            };
            let stop = line.get("error").is_some();
            if tx.send(line).await.is_err() || stop {
                return;
            }
        }
    });
    Ok(ndjson(rx))
}

// ---------- unload ----------

/// Frees the model memory now (the next request loads it again).
async fn unload(State(s): State<AppState>, Query(q): Query<Pick>) -> ApiResult<Json<Value>> {
    let kind = q.engine.unwrap_or(EngineKind::Llama);
    s.engines.get(kind).unload().await.map_err(api_error)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct Warm {
    model: String,
}

/// Built-in engine only: start loading `model` in the background and answer at once.
/// No-op when Ollama is the engine (it loads on the first request itself).
async fn warmup(State(s): State<AppState>, Json(w): Json<Warm>) -> Json<Value> {
    if pick(&s, None).await == EngineKind::Llama && !crate::imagegen::busy() {
        let llama = s.engines.llama.clone();
        tokio::spawn(async move {
            if let Err(e) = llama.warm(&w.model).await {
                eprintln!("warm-up of {} failed: {e:#}", w.model);
            }
        });
    }
    Json(json!({ "ok": true }))
}

/// imagegen: no chat model may load while an image is being made (one GPU job at a time).
pub(crate) fn imagegen_guard() -> ApiResult<()> {
    if crate::imagegen::busy() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "an image is being made; the chat continues when it is done",
        )
        .with_code("imagegen_busy"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This router on a local port with a fresh state in a temp folder (no
    /// engine, Ollama pointed at a closed port). Returns the base URL.
    async fn serve() -> (String, std::path::PathBuf) {
        use std::sync::Arc;

        use crate::config::{Paths, Settings};
        use crate::engine::Engines;
        use crate::engine::llama::{LlamaConfig, LlamaEngine};
        use crate::engine::ollama::{Ollama, OllamaEngine};

        let dir = std::env::temp_dir().join(format!("lemon-rt-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            conversations_dir: dir.join("conversations"),
            assistants_dir: dir.join("assistants"),
            settings_file: dir.join("settings.json"),
            webview_dir: dir.join("local").join("webview"),
            models_dir: dir.join("local").join("models"),
            export_dir: dir.join("exports"),
            data_dir: dir.clone(),
        };
        let settings = Arc::new(tokio::sync::RwLock::new(Settings {
            ollama_url: "http://127.0.0.1:9".into(),
            ..Settings::default()
        }));
        let ollama = Ollama::new();
        let cfg = LlamaConfig {
            engine_dir: dir.join("engine"),
            model_dirs: vec![(ModelSource::User, paths.models_dir.clone())],
            state_file: dir.join("engine.json"),
            log_file: dir.join("engine.log"),
        };
        let state = AppState {
            store: crate::storage::ConversationStore::new(&paths.conversations_dir),
            assistants: crate::assistants::AssistantStore::new(paths.assistants_dir.clone()),
            engines: Engines {
                llama: LlamaEngine::new(cfg, settings.clone(), ollama.http().clone()),
                ollama: OllamaEngine::new(ollama.clone(), settings.clone()),
            },
            settings,
            ollama,
            system: Arc::new(tokio::sync::OnceCell::new()),
            paths,
        };
        let app = router().with_state(state);
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (base, dir)
    }

    /// The portable build offers the engine download while the engine is
    /// missing; the Store build has neither the offer nor the route.
    #[tokio::test]
    async fn engine_download_only_outside_the_store_build() {
        let (base, dir) = serve().await;
        let http = reqwest::Client::new();
        let st: Value = http
            .get(format!("{base}/engine/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        #[cfg(not(feature = "store"))]
        {
            let pin = crate::engine::install::current().unwrap();
            assert_eq!(st["engine_download"]["size"], json!(pin.size), "{st}");
            assert_eq!(st["engine_download"]["partial"], json!(0));
            assert_eq!(st["llama"]["available"], json!(false));
        }
        #[cfg(feature = "store")]
        {
            assert!(st["engine_download"].is_null(), "{st}");
            let r = http
                .post(format!("{base}/engine/install"))
                .send()
                .await
                .unwrap();
            assert!(
                matches!(r.status().as_u16(), 404 | 405),
                "store build answered {}",
                r.status()
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn error_codes() {
        let c = |m: &str| error_code(&anyhow::anyhow!(m.to_string()));
        assert_eq!(
            c(r"engine not found: C:\x\llama-server.exe"),
            "engine_missing"
        );
        assert_eq!(c("Ollama is not reachable"), "ollama_unreachable");
        assert_eq!(c("model not found: x.gguf"), "model_not_found");
        assert_eq!(
            c("engine exited during start (exit code: 1)"),
            "engine_start"
        );
        assert_eq!(c("engine: 500: boom"), "engine_error");
    }

    #[test]
    fn chat_body_flattens_the_request() {
        let b: ChatBody = serde_json::from_value(json!({
            "engine": "ollama", "model": "m", "messages": [{"role": "user", "content": "hi"}],
            "num_ctx": 16384, "think": false,
        }))
        .unwrap();
        assert_eq!(b.engine, Some(EngineKind::Ollama));
        assert_eq!(b.req.num_ctx, Some(16384));
        assert_eq!(b.req.messages.len(), 1);
        let b: ChatBody = serde_json::from_value(json!({ "model": "m", "messages": [] })).unwrap();
        assert!(b.engine.is_none() && b.req.temperature.is_none());
    }
}
