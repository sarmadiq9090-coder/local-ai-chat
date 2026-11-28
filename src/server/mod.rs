//! Local HTTP server: embedded UI + JSON API.
//!
//! Routes:
//! - `/api/app/*`    app endpoints, one file per feature in `routes/` (merged in `routes/mod.rs`);
//!   models and chat for both local backends are under `/api/app/engine/*`
//! - everything else: embedded static UI files (see `assets`)

mod assets;
mod guard;
pub(crate) mod routes;

use std::sync::{Arc, mpsc};

use axum::{Router, extract::DefaultBodyLimit, middleware};
use tokio::sync::{OnceCell, RwLock};

use crate::assistants::AssistantStore;
use crate::config::{Paths, Settings};
use crate::engine::ollama::{Ollama, OllamaEngine};
use crate::engine::{Engines, llama::LlamaConfig, llama::LlamaEngine};
use crate::storage::ConversationStore;
use crate::system::SystemInfo;

/// Shared state available to every handler.
#[derive(Clone)]
pub struct AppState {
    pub paths: Paths,
    pub settings: Arc<RwLock<Settings>>,
    pub store: ConversationStore,
    pub ollama: Ollama,
    /// Hardware summary, probed once on first use.
    pub system: Arc<OnceCell<SystemInfo>>,
    /// Custom assistants + knowledge bases (RAG).
    pub assistants: AssistantStore,
    /// Local inference engines (bundled llama-server, or the user's Ollama).
    pub engines: Engines,
}

impl AppState {
    pub async fn ollama_url(&self) -> String {
        self.settings.read().await.ollama_url.clone()
    }

    /// The engine assistants embed and chat with: the `engine` setting
    /// (bundled llama-server unless it is `"ollama"`).
    pub async fn assistant_backend(&self) -> crate::assistants::Backend {
        let kind = match self.settings.read().await.engine.as_str() {
            "ollama" => crate::engine::EngineKind::Ollama,
            _ => crate::engine::EngineKind::Llama,
        };
        crate::assistants::Backend(self.engines.get(kind))
    }

    /// Hardware summary; the (slow, blocking) probe runs only once.
    pub async fn system_info(&self) -> SystemInfo {
        self.system
            .get_or_init(|| async {
                tokio::task::spawn_blocking(crate::system::probe)
                    .await
                    .unwrap_or_default()
            })
            .await
            .clone()
    }
}

/// Run the server on `port` (0 = any free port); the bound port is sent on `port_tx`.
pub async fn run(paths: Paths, port: u16, port_tx: mpsc::Sender<u16>) -> anyhow::Result<()> {
    let ollama = Ollama::new();
    let llama_cfg = LlamaConfig::for_app(&paths);
    let settings = Settings::load(&paths.settings_file)
        .without_bundled_engine(llama_cfg.server_exe().is_file());
    let settings = Arc::new(RwLock::new(settings));
    let engines = Engines {
        llama: LlamaEngine::new(llama_cfg, settings.clone(), ollama.http().clone()),
        ollama: OllamaEngine::new(ollama.clone(), settings.clone()),
    };
    let state = AppState {
        settings,
        store: ConversationStore::new(&paths.conversations_dir),
        assistants: AssistantStore::new(paths.assistants_dir.clone()),
        engines,
        ollama,
        system: Arc::new(OnceCell::new()),
        paths,
    };
    crate::tools::memory::bind(state.settings.clone(), state.paths.data_dir.clone());
    crate::imagegen::init(&state);

    // Ollama users: start Ollama in the background so it is usually ready by the
    // time the UI asks. The bundled engine starts on the first chat instead.
    if state.settings.read().await.engine == "ollama" {
        let state = state.clone();
        tokio::spawn(async move {
            let url = state.ollama_url().await;
            state.ollama.start(&url).await;
        });
    }
    // Warm the hardware probe so the model manager opens instantly.
    {
        let state = state.clone();
        tokio::spawn(async move {
            state.system_info().await;
            // «تلقائي» context: re-pick now that the GPU is known (not saved).
            let (ram, vram) = routes::settings::hardware(&state);
            let mut st = state.settings.write().await;
            *st = st.clone().with_auto_ctx(ram, vram);
            drop(st);
            // GPUs as the engine sees them (first-run screen, catalog tiers).
            state.engines.llama.devices().await;
        });
    }

    // Port 0 = let Windows pick a free port; bound to loopback only.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();

    let app = Router::new()
        .nest(
            "/api/app",
            // Extractor rejections (bad JSON, 413…) → `{"error"}` (see error.rs).
            routes::router().layer(middleware::from_fn(crate::error::json_errors)),
        )
        .fallback(assets::serve)
        // Chats resend attachments with the whole history; the 2 MB default is too small.
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        // Reject requests from other websites / DNS rebinding (see guard.rs).
        .layer(middleware::from_fn_with_state(
            guard::BoundPort(port),
            guard::check,
        ))
        .with_state(state);

    port_tx.send(port)?;
    axum::serve(listener, app).await?;
    Ok(())
}
