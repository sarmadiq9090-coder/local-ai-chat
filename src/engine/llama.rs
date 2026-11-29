//! The bundled llama.cpp `llama-server`, run as a sidecar process.
//!
//! - The server is always `<exe dir>\engine\llama-server.exe` (pinned build,
//!   `engine/PIN.toml`); the path never comes from settings. Debug builds may
//!   point elsewhere with `LEMON_ENGINE_DIR` for development.
//! - It binds 127.0.0.1 on a random port and requires a fresh random API key
//!   (32 bytes) that Lemon sends on every request. `--rpc` is never passed and
//!   the shipped files leave out the RPC backend. `LLAMA_*` environment
//!   variables (which llama-server reads as arguments, e.g. `LLAMA_ARG_TOOLS`)
//!   are removed from the child's environment.
//! - Every child is put in a kill-on-close Job Object ([`super::job`]), so it
//!   dies with Lemon.
//! - Flash attention with a q8_0 KV cache is tried first; if the server fails
//!   and its log says flash attention is unsupported, it is retried with
//!   `--flash-attn off` and an f16 cache, and that is remembered per device
//!   set (`engine.json` in the data folder).
//! - Without a discrete GPU (integrated GPUs don't count, [`super::catalog::is_integrated`])
//!   the server runs on the CPU (`--device none -ngl 0`, f16 KV cache) with
//!   llama.cpp's default thread count (the physical cores): WP5 measured that
//!   faster than offloading to an integrated GPU or using 4 threads.
//! - Up to 3 starts per request (the first plus 2 restarts), each probing
//!   `/health` for at most 60 s (10 min while it answers 503, i.e. still loading
//!   a large model from a cold disk); then the error (with the log tail) goes to the
//!   caller.
//! - After `idle_unload_minutes` without a request (setting, default 10,
//!   0 = never) both instances are stopped to free RAM and VRAM.
//! - Embeddings use a second instance (`--embeddings --pooling cls`, for
//!   bge-m3) started on demand.
//! - There is one chat instance. A request for another model (say a digest job
//!   while the user chats) waits until every running stream on the current
//!   one has ended, then switches; an active stream is never cut.
//! - The engine folder is `<exe dir>\engine`, or the copy that the portable
//!   build downloads on first run (`super::install`) into `<data>\engine`
//!   when the exe folder is read-only; [`LlamaEngine::set_engine_dir`]
//!   switches to it without a restart.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Once, Weak};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, OwnedRwLockReadGuard, RwLock};

use super::devices::{self, Device};
use super::job::Job;
use super::{
    BoxFut, ChatRequest, ChatStream, Engine, EngineKind, EngineStatus, ModelInfo, ModelSource,
};
use crate::config::{Paths, Settings};

/// llama.cpp build pinned in `engine/PIN.toml` (keep in step).
pub const PINNED_BUILD: &str = "b12823";
pub const SERVER_EXE: &str = "llama-server.exe";
/// Debug builds only: use this engine folder instead of `<exe dir>\engine`.
pub const ENGINE_DIR_ENV: &str = "LEMON_ENGINE_DIR";

/// Longest wait for `/health` to answer 200 after a spawn.
const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest wait while the server answers 503 (still loading the model): a cold first
/// load of Qwen3.6 35B-A3B (22 GB) took 228 s on 2026-11-29.
const LOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Starts per request: the first one plus 2 restarts.
const MAX_STARTS: usize = 3;
/// Log lines kept in memory (for errors and the FA check) and the size at
/// which `engine.log` is emptied on the next start.
const LOG_TAIL: usize = 200;
const LOG_LINE_MAX: usize = 1000;
const LOG_FILE_MAX: u64 = 1024 * 1024;
/// Context of the embedding instance (bge-m3 takes up to 8192 tokens); one
/// input must fit into a physical batch.
const EMBED_CTX: u32 = 8192;
const EMBED_BATCH: u32 = 2048;

/// Where the engine and its models live.
#[derive(Clone, Debug)]
pub struct LlamaConfig {
    pub engine_dir: PathBuf,
    /// Searched in order for `<id>.gguf`.
    pub model_dirs: Vec<(ModelSource, PathBuf)>,
    /// Remembered per-device facts (FA fallback).
    pub state_file: PathBuf,
    /// Child stdout/stderr, truncated.
    pub log_file: PathBuf,
}

impl LlamaConfig {
    pub fn for_app(paths: &Paths) -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let mut engine_dir = exe_dir.join("engine");
        // A portable install whose own folder was read-only got the engine here.
        let downloaded = paths
            .models_dir
            .parent()
            .map(|local| local.join("engine"))
            .filter(|d| d.join(SERVER_EXE).is_file());
        if let Some(d) = downloaded.filter(|_| !engine_dir.join(SERVER_EXE).is_file()) {
            engine_dir = d;
        }
        if cfg!(debug_assertions)
            && let Some(dir) = std::env::var_os(ENGINE_DIR_ENV).filter(|v| !v.is_empty())
        {
            engine_dir = PathBuf::from(dir);
        }
        Self {
            engine_dir,
            model_dirs: vec![
                (ModelSource::Starter, exe_dir.join("models").join("starter")),
                (ModelSource::User, paths.models_dir.clone()),
            ],
            state_file: paths.data_dir.join("engine.json"),
            log_file: paths.data_dir.join("engine.log"),
        }
    }

    pub fn server_exe(&self) -> PathBuf {
        self.engine_dir.join(SERVER_EXE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Chat,
    Embed,
}

/// Inputs for one `llama-server` command line.
pub(crate) struct ArgSpec<'a> {
    pub model: &'a Path,
    pub port: u16,
    pub api_key: &'a str,
    pub ctx: u32,
    pub flash_attn: bool,
    pub role: Role,
    /// MoE models on small cards: keep the experts of the first N layers on the CPU.
    pub n_cpu_moe: Option<u32>,
    /// Vision projector (chat only).
    pub mmproj: Option<&'a Path>,
    /// No discrete GPU: run on the CPU (see [`server_args`]).
    pub cpu_only: bool,
    /// Enough RAM to read the whole model into memory (`--load-mode none`, no mmap).
    pub load_all: bool,
}

/// Chat batch size on a GPU (`-b`/`-ub`): measured on Gemma 4 26B-A4B, RTX 2070 8 GB,
/// 4k-token prompt: 161 → 195-215 prompt tok/s (2026-11-28; generation unchanged).
const GPU_BATCH: &str = "2048";
/// Read the model fully into RAM when total RAM ≥ model size + this much (GiB).
const LOAD_ALL_SPARE_GIB: f64 = 8.0;

/// Whether to load a model of `model_bytes` fully into RAM on a PC with `ram_gib`. Pure.
pub(crate) fn should_load_all(model_bytes: u64, ram_gib: f64) -> bool {
    ram_gib > 0.0 && ram_gib >= model_bytes as f64 / (1u64 << 30) as f64 + LOAD_ALL_SPARE_GIB
}

/// Prompt cache limit of the chat server in MiB (`--cache-ram`).
const CACHE_RAM_MIB: &str = "1024";

pub(crate) fn server_args(s: &ArgSpec) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    let mut push = |items: &[&str]| a.extend(items.iter().map(OsString::from));
    let port = s.port.to_string();
    let ctx = s.ctx.to_string();
    push(&[
        "--host",
        "127.0.0.1",
        "--port",
        &port,
        "--api-key",
        s.api_key,
    ]);
    // Without a discrete GPU, `-ngl auto` would offload to an integrated GPU, which
    // WP5 measured 2-3x slower than the CPU (UHD 630: 7 vs 15 tok/s on Gemma 4 E2B).
    // On the CPU an f16 KV cache processes prompts 45-75 % faster than q8_0.
    let ngl = if s.cpu_only { "0" } else { "auto" };
    push(&["--no-webui", "-c", &ctx, "-ngl", ngl, "--parallel", "1"]);
    if s.cpu_only {
        push(&["--device", "none"]);
    }
    let fa = if s.flash_attn { "on" } else { "off" };
    match s.role {
        Role::Chat => {
            // Quantised V cache needs flash attention: f16 without it (and on the CPU).
            let kv = if s.flash_attn && !s.cpu_only {
                "q8_0"
            } else {
                "f16"
            };
            push(&["--jinja", "--flash-attn", fa]);
            push(&["--cache-type-k", kv, "--cache-type-v", kv]);
            // The server keeps old prompts' caches in RAM, up to 8 GiB by default; for
            // Qwen3.5 that took the 4B to 12 GB of RAM in WP5. 1 GiB keeps the speed.
            push(&["--cache-ram", CACHE_RAM_MIB]);
            // Measured (see GPU_BATCH): bigger batches and no mmap read prompts 20-30 % faster
            // and use ~3 GB less RAM; `--fit` still places the layers.
            if !s.cpu_only {
                push(&["-b", GPU_BATCH, "-ub", GPU_BATCH]);
            }
            if s.load_all {
                push(&["--load-mode", "none"]);
            }
            if let Some(n) = s.n_cpu_moe {
                push(&["--n-cpu-moe", &n.to_string()]);
            }
            if let Some(p) = s.mmproj {
                a.push("--mmproj".into());
                a.push(p.as_os_str().to_owned());
            }
        }
        Role::Embed => {
            let batch = EMBED_BATCH.to_string();
            push(&["--embeddings", "--pooling", "cls", "--flash-attn", fa]);
            push(&["-b", &batch, "-ub", &batch]);
        }
    }
    a.push("-m".into());
    a.push(s.model.as_os_str().to_owned());
    a
}

/// The server failed in a way that a retry without flash attention may fix.
pub(crate) fn needs_fa_fallback(fa_on: bool, log: &[String]) -> bool {
    fa_on
        && log.iter().any(|line| {
            let l = line.to_ascii_lowercase();
            let about_fa = l.contains("flash_attn")
                || l.contains("flash attention")
                || l.contains("flash-attn");
            about_fa
                && [
                    "not supported",
                    "unsupported",
                    "missing support",
                    "not compatible",
                    "requires",
                    "failed",
                ]
                .iter()
                .any(|w| l.contains(w))
        })
}

/// Remove what could turn the child into something else: llama-server reads
/// `LLAMA_ARG_*` (and `LLAMA_API_KEY`, `LLAMA_CACHE`…) as arguments. Also no
/// console window.
pub(crate) fn harden(cmd: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .is_some_and(|k| k.to_ascii_uppercase().starts_with("LLAMA_"))
        {
            cmd.env_remove(&key);
        }
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// 32 random bytes as hex.
fn random_key() -> anyhow::Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("random key: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn free_port() -> anyhow::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port())
}

/// A model id is a bare `.gguf` file name, never a path.
fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains(['/', '\\', ':'])
        && !id.contains("..")
        && id.to_ascii_lowercase().ends_with(".gguf")
}

type LogTail = Arc<StdMutex<VecDeque<String>>>;

struct Instance {
    /// None only for the scripted servers of the tests.
    child: Option<Child>,
    port: u16,
    key: String,
    model: PathBuf,
    ctx: u32,
    flash_attn: bool,
}

impl Instance {
    fn alive(&mut self) -> bool {
        match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => true,
        }
    }
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    async fn stop(mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), c.wait()).await;
        }
    }
}

/// Requests in flight and the time of the last one (for idle unload).
struct Activity {
    active: AtomicUsize,
    last: StdMutex<Instant>,
}

impl Activity {
    fn touch(&self) {
        *self.last.lock().unwrap() = Instant::now();
    }
}

/// Held while a request (including its stream) is running.
struct Busy(Arc<Activity>);

impl Busy {
    fn new(a: &Arc<Activity>) -> Self {
        a.active.fetch_add(1, Ordering::SeqCst);
        a.touch();
        Busy(a.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.touch();
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct EngineMemory {
    /// Device fingerprints where flash attention failed.
    #[serde(default)]
    fa_off: Vec<String>,
}

/// Tests: start a scripted server (returns its port) instead of llama-server.
#[cfg(test)]
pub(crate) type ScriptedStart = Arc<dyn Fn(&Path) -> u16 + Send + Sync>;

pub struct LlamaEngine {
    cfg: LlamaConfig,
    /// `cfg.engine_dir`, or the folder a first-run download filled.
    engine_dir: StdMutex<PathBuf>,
    settings: Arc<RwLock<Settings>>,
    http: reqwest::Client,
    job: Option<Job>,
    chat: Mutex<Option<Instance>>,
    /// Streams on the chat instance hold a read lease; switching its model
    /// takes the write side, so it waits for them (lock order: gate, then slot).
    chat_gate: Arc<RwLock<()>>,
    embed: Mutex<Option<Instance>>,
    activity: Arc<Activity>,
    last_error: StdMutex<Option<String>>,
    memory: StdMutex<EngineMemory>,
    /// Probed once the engine is present.
    devices: Mutex<Option<Vec<Device>>>,
    idle_override: StdMutex<Option<Duration>>,
    me: Weak<LlamaEngine>,
    watcher: Once,
    #[cfg(test)]
    scripted: StdMutex<Option<ScriptedStart>>,
}

impl LlamaEngine {
    pub fn new(
        cfg: LlamaConfig,
        settings: Arc<RwLock<Settings>>,
        http: reqwest::Client,
    ) -> Arc<Self> {
        let job = Job::new()
            .inspect_err(|e| eprintln!("engine: no job object ({e}); relying on kill-on-drop"))
            .ok();
        let memory = std::fs::read(&cfg.state_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new_cyclic(|me| Self {
            engine_dir: StdMutex::new(cfg.engine_dir.clone()),
            cfg,
            settings,
            http,
            job,
            chat: Mutex::new(None),
            chat_gate: Arc::new(RwLock::new(())),
            embed: Mutex::new(None),
            activity: Arc::new(Activity {
                active: AtomicUsize::new(0),
                last: StdMutex::new(Instant::now()),
            }),
            last_error: StdMutex::new(None),
            memory: StdMutex::new(memory),
            devices: Mutex::new(None),
            idle_override: StdMutex::new(None),
            me: me.clone(),
            watcher: Once::new(),
            #[cfg(test)]
            scripted: StdMutex::new(None),
        })
    }

    pub fn config(&self) -> &LlamaConfig {
        &self.cfg
    }

    /// The engine folder in use.
    pub fn engine_dir(&self) -> PathBuf {
        self.engine_dir.lock().unwrap().clone()
    }

    pub fn server_exe(&self) -> PathBuf {
        self.engine_dir().join(SERVER_EXE)
    }

    /// Use the engine in `dir` from now on (after the first-run download).
    pub fn set_engine_dir(&self, dir: PathBuf) {
        *self.engine_dir.lock().unwrap() = dir;
    }

    /// GPUs as llama.cpp sees them (probed once the engine is present; empty
    /// if the probe fails).
    pub async fn devices(&self) -> Vec<Device> {
        let mut cached = self.devices.lock().await;
        if let Some(d) = cached.as_ref() {
            return d.clone();
        }
        let exe = self.server_exe();
        if !exe.is_file() {
            return Vec::new();
        }
        let list = devices::list_devices(&exe)
            .await
            .inspect_err(|e| eprintln!("engine: --list-devices failed: {e:#}"))
            .unwrap_or_default();
        *cached = Some(list.clone());
        list
    }

    /// Tests: start servers through `f` instead of spawning llama-server.
    #[cfg(test)]
    pub(crate) fn set_scripted(&self, f: ScriptedStart) {
        *self.scripted.lock().unwrap() = Some(f);
    }

    /// Tests: unload after `d` instead of the setting.
    pub(crate) fn set_idle_override(&self, d: Duration) {
        *self.idle_override.lock().unwrap() = Some(d);
    }

    /// PID of the running chat server (tests).
    pub(crate) async fn chat_pid(&self) -> Option<u32> {
        self.chat
            .lock()
            .await
            .as_ref()
            .and_then(|i| i.child.as_ref()?.id())
    }

    fn resolve_model(&self, id: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(valid_model_id(id), "not a model file name: {id}");
        self.cfg
            .model_dirs
            .iter()
            .map(|(_, d)| d.join(id))
            .find(|p| p.is_file())
            .with_context(|| format!("model not found: {id}"))
    }

    async fn idle_timeout(&self) -> Option<Duration> {
        if let Some(d) = *self.idle_override.lock().unwrap() {
            return Some(d);
        }
        match self.settings.read().await.idle_unload_minutes {
            0 => None,
            m => Some(Duration::from_secs(u64::from(m) * 60)),
        }
    }

    fn start_watcher(&self) {
        let me = self.me.clone();
        self.watcher.call_once(|| {
            tokio::spawn(async move {
                loop {
                    let tick = match me.upgrade() {
                        Some(e) if e.idle_override.lock().unwrap().is_some() => 1,
                        Some(_) => 15,
                        None => return,
                    };
                    tokio::time::sleep(Duration::from_secs(tick)).await;
                    let Some(engine) = me.upgrade() else { return };
                    let Some(limit) = engine.idle_timeout().await else {
                        continue;
                    };
                    let idle = engine.activity.active.load(Ordering::SeqCst) == 0
                        && engine.activity.last.lock().unwrap().elapsed() >= limit;
                    if idle {
                        engine.stop_all().await;
                    }
                }
            });
        });
    }

    async fn stop_all(&self) {
        for slot in [&self.chat, &self.embed] {
            if let Some(inst) = slot.lock().await.take() {
                inst.stop().await;
            }
        }
    }

    async fn fingerprint(&self) -> String {
        devices::fingerprint(&self.devices().await)
    }

    fn remember_fa_off(&self, fp: &str) {
        let mut m = self.memory.lock().unwrap();
        if !m.fa_off.iter().any(|f| f == fp) {
            m.fa_off.push(fp.to_string());
            if let Ok(bytes) = serde_json::to_vec_pretty(&*m) {
                let _ = crate::config::write_atomic(&self.cfg.state_file, &bytes);
            }
        }
    }

    /// Make sure `slot` runs `model` with `ctx`; (re)start it if not.
    async fn ensure(
        &self,
        slot: &Mutex<Option<Instance>>,
        role: Role,
        model: &str,
        ctx: u32,
    ) -> anyhow::Result<(String, String)> {
        let path = self.resolve_model(model)?;
        self.start_watcher();
        let mut guard = slot.lock().await;
        // A running server with a larger context serves a smaller request as is
        // (no restart when, e.g., an assistant and a plain chat alternate).
        if let Some(inst) = guard.as_mut()
            && inst.model == path
            && inst.ctx >= ctx
            && inst.alive()
        {
            return Ok((inst.base(), inst.key.clone()));
        }
        if let Some(old) = guard.take() {
            old.stop().await;
        }
        match self.start(role, &path, ctx).await {
            Ok(inst) => {
                *self.last_error.lock().unwrap() = None;
                let out = (inst.base(), inst.key.clone());
                *guard = Some(inst);
                Ok(out)
            }
            Err(e) => {
                *self.last_error.lock().unwrap() = Some(format!("{e:#}"));
                Err(e)
            }
        }
    }

    /// [`Self::ensure`] for the chat instance, plus a lease that keeps it
    /// from being switched to another model until dropped. A switch waits
    /// for every lease (running streams) to end.
    async fn ensure_chat(
        &self,
        model: &str,
        ctx: u32,
    ) -> anyhow::Result<(String, String, OwnedRwLockReadGuard<()>)> {
        let path = self.resolve_model(model)?;
        // Fast path: the running server fits; share it with other streams.
        {
            let lease = self.chat_gate.clone().read_owned().await;
            let mut g = self.chat.lock().await;
            if let Some(i) = g.as_mut()
                && i.model == path
                && i.ctx >= ctx
                && i.alive()
            {
                return Ok((i.base(), i.key.clone(), lease));
            }
        }
        // Switch (or first start): wait until no stream uses the instance.
        let excl = self.chat_gate.clone().write_owned().await;
        let out = self.ensure(&self.chat, Role::Chat, model, ctx).await;
        let lease = excl.downgrade();
        out.map(|(base, key)| (base, key, lease))
    }

    async fn start(&self, role: Role, model: &Path, ctx: u32) -> anyhow::Result<Instance> {
        #[cfg(test)]
        if let Some(f) = self.scripted.lock().unwrap().clone() {
            return Ok(Instance {
                child: None,
                port: f(model),
                key: "scripted".into(),
                model: model.to_path_buf(),
                ctx,
                flash_attn: true,
            });
        }
        let exe = self.server_exe();
        anyhow::ensure!(exe.is_file(), "engine not found: {}", exe.display());
        let fp = self.fingerprint().await;
        let mut fa = !self.memory.lock().unwrap().fa_off.contains(&fp);
        let mut last = anyhow::anyhow!("engine did not start");
        for attempt in 1..=MAX_STARTS {
            match self.spawn_once(&exe, role, model, ctx, fa).await {
                Ok(inst) => return Ok(inst),
                Err((e, log)) => {
                    eprintln!("engine: start {attempt}/{MAX_STARTS} failed: {e:#}");
                    if needs_fa_fallback(fa, &log) {
                        fa = false;
                        self.remember_fa_off(&fp);
                    }
                    let tail: Vec<&str> =
                        log.iter().rev().take(8).rev().map(String::as_str).collect();
                    last = e.context(tail.join("\n"));
                }
            }
        }
        Err(last)
    }

    async fn spawn_once(
        &self,
        exe: &Path,
        role: Role,
        model: &Path,
        ctx: u32,
        flash_attn: bool,
    ) -> Result<Instance, (anyhow::Error, Vec<String>)> {
        let fail = |e: anyhow::Error| (e, Vec::new());
        // A projector downloaded next to the model (`mmproj-<file>`) enables images.
        let mmproj = match (role, model.file_name()) {
            (Role::Chat, Some(name)) => {
                Some(model.with_file_name(super::catalog::mmproj_name(&name.to_string_lossy())))
                    .filter(|p| p.is_file())
            }
            _ => None,
        };
        let port = free_port().map_err(fail)?;
        let key = random_key().map_err(fail)?;
        let cpu_only = super::catalog::discrete_vram_mib(&self.devices().await) == 0;
        let args = server_args(&ArgSpec {
            model,
            port,
            api_key: &key,
            ctx,
            flash_attn,
            role,
            n_cpu_moe: None,
            mmproj: mmproj.as_deref(),
            cpu_only,
            load_all: role == Role::Chat
                && should_load_all(
                    std::fs::metadata(model)
                        .map(|m| m.len())
                        .unwrap_or(u64::MAX / 2),
                    crate::system::total_ram_gb(),
                ),
        });
        let mut cmd = Command::new(exe);
        cmd.args(&args)
            .current_dir(self.engine_dir())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        harden(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| fail(anyhow::anyhow!("spawn {}: {e}", exe.display())))?;
        #[cfg(windows)]
        if let (Some(job), Some(h)) = (&self.job, child.raw_handle())
            && let Err(e) = job.assign(h)
        {
            eprintln!("engine: job assign failed: {e}");
        }
        let tail: LogTail = Arc::new(StdMutex::new(VecDeque::new()));
        let file = self.open_log();
        if let Some(out) = child.stdout.take() {
            tokio::spawn(pump(out, tail.clone(), file.clone(), key.clone()));
        }
        if let Some(err) = child.stderr.take() {
            tokio::spawn(pump(err, tail.clone(), file, key.clone()));
        }
        let mut inst = Instance {
            child: Some(child),
            port,
            key,
            model: model.to_path_buf(),
            ctx,
            flash_attn,
        };
        match self.wait_ready(&mut inst).await {
            Ok(()) => Ok(inst),
            Err(e) => {
                inst.stop().await;
                // Let the pumps drain what the dying process wrote.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let log = tail.lock().unwrap().iter().cloned().collect();
                Err((e, log))
            }
        }
    }

    async fn wait_ready(&self, inst: &mut Instance) -> anyhow::Result<()> {
        let started = Instant::now();
        let url = format!("{}/health", inst.base());
        let mut delay = Duration::from_millis(100);
        // The server answered 503 (`Loading model`): it is alive and reading the file.
        let mut loading = false;
        loop {
            if let Some(Ok(Some(status))) = inst.child.as_mut().map(Child::try_wait) {
                anyhow::bail!("engine exited during start ({status})");
            }
            let status = self
                .http
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .map(|r| r.status());
            match status {
                Ok(s) if s.is_success() => return Ok(()),
                Ok(s) if s == reqwest::StatusCode::SERVICE_UNAVAILABLE => loading = true,
                _ => {}
            }
            let limit = if loading { LOAD_TIMEOUT } else { READY_TIMEOUT };
            anyhow::ensure!(
                started.elapsed() < limit,
                "engine did not answer within {} s",
                limit.as_secs()
            );
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(1));
        }
    }

    /// `engine.log`, emptied first once it grows past [`LOG_FILE_MAX`].
    fn open_log(&self) -> Option<Arc<StdMutex<std::fs::File>>> {
        let path = &self.cfg.log_file;
        let too_big = std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_FILE_MAX);
        std::fs::OpenOptions::new()
            .create(true)
            .append(!too_big)
            .write(true)
            .truncate(too_big)
            .open(path)
            .ok()
            .map(|f| Arc::new(StdMutex::new(f)))
    }

    /// The context for a chat with `model`: the request's, else the setting, never above
    /// the model's own limit ([`super::catalog::max_ctx`]).
    async fn chat_ctx(&self, model: &str, requested: Option<u32>) -> u32 {
        let n = match requested {
            Some(n) => n.clamp(512, 131_072),
            None => self.settings.read().await.num_ctx,
        };
        super::catalog::max_ctx(model).map_or(n, |max| n.min(max))
    }

    /// Load `model` as the chat instance ahead of the first message, so the first answer
    /// doesn't wait for the load. A model switch still waits for running streams.
    pub async fn warm(&self, model: &str) -> anyhow::Result<()> {
        let ctx = self.chat_ctx(model, None).await;
        self.ensure_chat(model, ctx).await.map(|_| ())
    }

    /// Stop the chat/embedding instance that runs `model` (before deleting it).
    pub async fn release(&self, model: &str) {
        for slot in [&self.chat, &self.embed] {
            let mut g = slot.lock().await;
            let runs = g
                .as_ref()
                .and_then(|i| i.model.file_name())
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(model));
            if runs && let Some(inst) = g.take() {
                inst.stop().await;
            }
        }
    }
}

/// Copy a child pipe into the in-memory tail and the log file, line by line
/// (lossy UTF-8, each line capped, the API key masked).
async fn pump<R: AsyncRead + Unpin>(
    r: R,
    tail: LogTail,
    file: Option<Arc<StdMutex<std::fs::File>>>,
    key: String,
) {
    let mut reader = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&buf);
        let line = super::truncate(text.trim_end(), LOG_LINE_MAX).replace(&key, "***");
        if let Some(f) = &file {
            let _ = writeln!(f.lock().unwrap(), "{line}");
        }
        let mut t = tail.lock().unwrap();
        if t.len() == LOG_TAIL {
            t.pop_front();
        }
        t.push_back(line);
    }
}

/// `(request tokens, context size)` from llama-server's "request (8208 tokens) exceeds the
/// available context size (8192 tokens)" error, else `None`.
fn overflow_tokens(err: &str) -> Option<(usize, usize)> {
    if !err.contains("exceeds the available context size") {
        return None;
    }
    let mut nums = err
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok());
    // Skip the HTTP status code if it is in the text.
    let mut first: usize = nums.next()?;
    if first == 400 {
        first = nums.next()?;
    }
    Some((first, nums.next()?))
}

/// Drop the oldest turns so the prompt fits in about 70 % of `have` tokens (the rest is
/// room for the answer). Keeps the leading system messages and the last message; a kept
/// part always starts with a user turn so tool calls never lose their call. `None` when
/// nothing can be dropped.
fn trim_history(msgs: &[Value], need: usize, have: usize) -> Option<Vec<Value>> {
    // An image part counts as a fixed ~1 KB, not its base64 size (images cost a few hundred
    // tokens each, whatever their file size).
    let size = |m: &Value| match m["content"].as_array() {
        Some(parts) => parts
            .iter()
            .map(|p| match p["type"].as_str() {
                Some("image_url") => 1000,
                _ => p.to_string().len(),
            })
            .sum::<usize>()
            .max(1),
        None => m.to_string().len().max(1),
    };
    let total: usize = msgs.iter().map(size).sum();
    let per_byte = need as f64 / total as f64;
    let target = (have as f64 * 0.7) as usize;
    let head = msgs.iter().take_while(|m| m["role"] == "system").count();
    if msgs.len() <= head + 1 {
        return None;
    }
    let mut est = need as f64;
    let mut start = head;
    // Drop at least one turn, then keep going until the estimate fits.
    while start < msgs.len() - 1 && (start == head || est > target as f64) {
        est -= size(&msgs[start]) as f64 * per_byte;
        start += 1;
    }
    // Start the kept tail at a user message.
    while start < msgs.len() - 1 && msgs[start]["role"] != "user" {
        start += 1;
    }
    let mut out: Vec<Value> = msgs[..head].to_vec();
    out.extend_from_slice(&msgs[start..]);
    (out.len() < msgs.len()).then_some(out)
}

/// What a GGUF can do: from its catalog entry, else guessed from the name.
/// "tools" (the chat sends turns through the Kiwi tools route): catalog entries with
/// `tools: true`, and chat files that are not in the catalog (unknown: allowed; the chat
/// falls back to a plain reply once when the engine refuses tools, `tools_unsupported`).
pub(crate) fn capabilities(file: &str) -> Vec<String> {
    use super::catalog::{Kind, by_file};
    let mut caps: Vec<&str> = match by_file(file) {
        Some(e) if e.kind == Kind::Embed => vec!["embedding"],
        Some(e) => {
            let mut c = vec!["completion"];
            if e.thinking {
                c.push("thinking");
            }
            if e.tools {
                c.push("tools");
            }
            c
        }
        None => {
            let n = file.to_ascii_lowercase();
            if ["embed", "bge", "minilm", "nomic", "e5-"]
                .iter()
                .any(|k| n.contains(k))
            {
                vec!["embedding"]
            } else {
                vec!["completion", "tools"]
            }
        }
    };
    caps.dedup();
    caps.iter().map(|c| c.to_string()).collect()
}

impl Engine for LlamaEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Llama
    }

    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async move {
            let mut out = Vec::new();
            for (source, dir) in &self.cfg.model_dirs {
                let Ok(rd) = std::fs::read_dir(dir) else {
                    continue;
                };
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    // Helpers (speech to text, OCR) are not chat models: never listed.
                    let helper = super::catalog::by_file(&name).is_some_and(|e| {
                        matches!(
                            e.kind,
                            super::catalog::Kind::Asr | super::catalog::Kind::Ocr
                        )
                    });
                    let is_model = valid_model_id(&name)
                        && !name.to_ascii_lowercase().starts_with("mmproj")
                        && !helper;
                    let meta = entry.metadata().ok();
                    if is_model && meta.as_ref().is_some_and(|m| m.is_file()) {
                        let mut caps = capabilities(&name);
                        // Its projector next to it (`mmproj-<file>`): the model can see images.
                        if dir.join(super::catalog::mmproj_name(&name)).is_file() {
                            caps.push("vision".into());
                        }
                        out.push(ModelInfo {
                            capabilities: Some(caps),
                            id: name,
                            source: *source,
                            size: meta.map(|m| m.len()),
                            path: Some(entry.path()),
                        });
                    }
                }
            }
            out.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(out)
        })
    }

    fn ensure_running<'a>(&'a self, model: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async move {
            let _busy = Busy::new(&self.activity);
            let ctx = self.chat_ctx(model, None).await;
            self.ensure_chat(model, ctx).await.map(|_| ())
        })
    }

    fn chat_stream(&self, req: ChatRequest) -> BoxFut<'_, ChatStream> {
        Box::pin(async move {
            // Taken first so idle unload cannot stop the server under us.
            let busy = Busy::new(&self.activity);
            let ctx = self.chat_ctx(&req.model, req.num_ctx).await;
            // The lease lives as long as the stream: no switch cuts it.
            let (base, key, lease) = self.ensure_chat(&req.model, ctx).await?;
            let mut body = json!({
                "model": req.model,
                "messages": req.messages,
                "stream": true,
                "stream_options": { "include_usage": true },
                // Reuse the KV cache of the common prefix (stable part first).
                "cache_prompt": true,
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
            // No switch sent (deep thinking off, or a model without one): ask the template to
            // answer directly. Templates without the flag (Gemma 4 E2B in WP5) ignore it.
            body["chat_template_kwargs"] = json!({ "enable_thinking": req.think.unwrap_or(false) });
            // A long chat outgrows the context: drop the oldest turns and try again.
            let mut tries = 0;
            let mut repaired = false;
            loop {
                let resp = self
                    .http
                    .post(format!("{base}/v1/chat/completions"))
                    .bearer_auth(&key)
                    .json(&body)
                    .send()
                    .await
                    .context("engine is not reachable")?;
                if resp.status().is_success() {
                    return Ok(super::sse::chat_events(resp, (busy, lease)));
                }
                let err = super::error_text(resp).await;
                // A tool call in the history whose arguments are not JSON (cut short, or
                // saved by an older version): replace them with `{}` and try once more.
                if super::is_tool_args_error(&err) {
                    let fixed = !repaired
                        && body["messages"]
                            .as_array_mut()
                            .is_some_and(|m| super::repair_tool_args(m));
                    if fixed {
                        repaired = true;
                        continue;
                    }
                    // The UI maps the `tool_args_invalid` marker to its own message.
                    anyhow::bail!("tool_args_invalid: {err}");
                }
                // The model's chat template cannot take tools: the UI answers once without them.
                if body.get("tools").is_some() && super::is_tool_template_error(&err) {
                    anyhow::bail!("tools_unsupported: {err}");
                }
                let fit = overflow_tokens(&err).and_then(|(need, have)| {
                    let msgs = body["messages"].as_array()?;
                    trim_history(msgs, need, have)
                });
                match fit {
                    Some(msgs) if tries < 4 => {
                        body["messages"] = Value::Array(msgs);
                        tries += 1;
                    }
                    // The UI maps the `context_too_long` marker to its own message.
                    _ if overflow_tokens(&err).is_some() => anyhow::bail!(
                        "context_too_long: the message is too long for the context length ({ctx} tokens)"
                    ),
                    _ => anyhow::bail!("engine: {err}"),
                }
            }
        })
    }

    fn embed<'a>(&'a self, model: &'a str, input: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            let _busy = Busy::new(&self.activity);
            if input.is_empty() {
                return Ok(Vec::new());
            }
            let (base, key) = self
                .ensure(&self.embed, Role::Embed, model, EMBED_CTX)
                .await?;
            let n = input.len();
            let resp = self
                .http
                .post(format!("{base}/v1/embeddings"))
                .bearer_auth(&key)
                .json(&json!({ "model": model, "input": input }))
                .send()
                .await
                .context("engine is not reachable")?;
            if !resp.status().is_success() {
                anyhow::bail!("engine: {}", super::error_text(resp).await);
            }
            super::parse_embeddings(&resp.json::<Value>().await?, n)
        })
    }

    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async move {
            self.stop_all().await;
            Ok(())
        })
    }

    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async move {
            let name = |i: &Instance| {
                i.model
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            };
            // A slot that is locked is being (re)started, which can take
            // minutes: report it as not running instead of waiting.
            let (running, model, fa) = match self.chat.try_lock().ok().as_deref_mut() {
                Some(Some(i)) => match i.alive() {
                    true => (true, name(i), Some(i.flash_attn)),
                    false => (false, None, None),
                },
                _ => (false, None, None),
            };
            let embed_model = match self.embed.try_lock().ok().as_deref_mut() {
                Some(Some(i)) => i.alive().then(|| name(i)).flatten(),
                _ => None,
            };
            Ok(EngineStatus {
                kind: Some(EngineKind::Llama),
                available: self.server_exe().is_file(),
                running,
                model,
                embed_model,
                flash_attn: fa,
                version: Some(PINNED_BUILD.into()),
                last_error: self.last_error.lock().unwrap().clone(),
            })
        })
    }
}

#[cfg(test)]
mod unit {
    use super::*;
    use crate::engine::ChatEvent;

    #[test]
    fn load_all_needs_model_plus_spare_ram() {
        let gib = 1u64 << 30;
        assert!(should_load_all(17 * gib, 64.0));
        assert!(!should_load_all(17 * gib, 24.0));
        assert!(!should_load_all(2 * gib, 0.0)); // RAM unknown
        let mut a = server_args(&ArgSpec {
            model: Path::new("m.gguf"),
            port: 1,
            api_key: "k",
            ctx: 8192,
            flash_attn: true,
            role: Role::Chat,
            n_cpu_moe: None,
            mmproj: None,
            cpu_only: false,
            load_all: true,
        });
        let s: Vec<String> = a
            .drain(..)
            .map(|o| o.to_string_lossy().into_owned())
            .collect();
        assert!(
            s.windows(2).any(|w| w == ["-ub", "2048"])
                && s.windows(2).any(|w| w == ["--load-mode", "none"])
        );
    }

    #[test]
    fn overflow_error_is_parsed() {
        let e = "400 Bad Request: request (8208 tokens) exceeds the available context size (8192 tokens), try increasing it";
        assert_eq!(overflow_tokens(e), Some((8208, 8192)));
        assert_eq!(
            overflow_tokens(
                "request (9000 tokens) exceeds the available context size (4096 tokens)"
            ),
            Some((9000, 4096))
        );
        assert_eq!(overflow_tokens("400 Bad Request: something else"), None);
    }

    #[test]
    fn trim_keeps_system_last_and_starts_at_user() {
        let m = |r: &str, c: &str| json!({ "role": r, "content": c });
        let long = "x".repeat(1000);
        let msgs = vec![
            m("system", "sys"),
            m("user", &long),
            m("assistant", &long),
            m("user", &long),
            json!({ "role": "assistant", "content": null, "tool_calls": [] }),
            m("tool", &long),
            m("assistant", &long),
            m("user", "last question"),
        ];
        let out = trim_history(&msgs, 8208, 8192).unwrap();
        assert_eq!(out[0]["role"], "system");
        assert_eq!(out.last().unwrap()["content"], "last question");
        assert!(out.len() < msgs.len());
        assert_eq!(out[1]["role"], "user");
        // Far over budget: everything but system + last goes.
        let out = trim_history(&msgs, 100_000, 8192).unwrap();
        assert_eq!(out.len(), 2);
        // Nothing to drop.
        assert!(trim_history(&[m("system", "s"), m("user", "q")], 9000, 8192).is_none());
    }

    fn strings(a: &[OsString]) -> Vec<String> {
        a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    fn spec(role: Role, flash_attn: bool) -> Vec<String> {
        strings(&server_args(&ArgSpec {
            model: Path::new(r"C:\m\Qwen3.5-4B-Q4_K_M.gguf"),
            port: 43210,
            api_key: "k3y",
            ctx: 8192,
            flash_attn,
            role,
            n_cpu_moe: None,
            mmproj: None,
            cpu_only: false,
            load_all: false,
        }))
    }

    /// The value after `flag`.
    fn val<'a>(a: &'a [String], flag: &str) -> Option<&'a str> {
        a.iter()
            .position(|x| x == flag)
            .and_then(|i| a.get(i + 1))
            .map(String::as_str)
    }

    #[test]
    fn chat_args_are_loopback_keyed_and_quantised() {
        let a = spec(Role::Chat, true);
        assert_eq!(val(&a, "--host"), Some("127.0.0.1"));
        assert_eq!(val(&a, "--port"), Some("43210"));
        assert_eq!(val(&a, "--api-key"), Some("k3y"));
        assert_eq!(val(&a, "-c"), Some("8192"));
        assert_eq!(val(&a, "-ngl"), Some("auto"));
        assert_eq!(val(&a, "--flash-attn"), Some("on"));
        assert_eq!(val(&a, "--cache-type-k"), Some("q8_0"));
        assert_eq!(val(&a, "--cache-type-v"), Some("q8_0"));
        assert_eq!(val(&a, "--cache-ram"), Some("1024"));
        assert_eq!(val(&a, "-m"), Some(r"C:\m\Qwen3.5-4B-Q4_K_M.gguf"));
        assert!(a.contains(&"--no-webui".into()) && a.contains(&"--jinja".into()));
        assert!(!a.contains(&"--n-cpu-moe".into()));
    }

    #[test]
    fn cpu_only_skips_gpus_and_uses_f16_cache() {
        let a = strings(&server_args(&ArgSpec {
            model: Path::new("m.gguf"),
            port: 1,
            api_key: "k",
            ctx: 8192,
            flash_attn: true,
            role: Role::Chat,
            n_cpu_moe: None,
            mmproj: None,
            cpu_only: true,
            load_all: false,
        }));
        assert_eq!(val(&a, "-ngl"), Some("0"));
        assert_eq!(val(&a, "--device"), Some("none"));
        assert_eq!(val(&a, "--flash-attn"), Some("on"));
        assert_eq!(val(&a, "--cache-type-k"), Some("f16"));
        assert_eq!(val(&a, "--cache-type-v"), Some("f16"));
        assert!(!spec(Role::Chat, true).contains(&"--device".into()));
    }

    #[test]
    fn fa_off_uses_f16_cache() {
        let a = spec(Role::Chat, false);
        assert_eq!(val(&a, "--flash-attn"), Some("off"));
        assert_eq!(val(&a, "--cache-type-k"), Some("f16"));
        assert_eq!(val(&a, "--cache-type-v"), Some("f16"));
    }

    #[test]
    fn embed_and_moe_args() {
        let a = spec(Role::Embed, true);
        assert!(a.contains(&"--embeddings".into()));
        assert_eq!(val(&a, "--pooling"), Some("cls"));
        assert_eq!(val(&a, "-ub"), Some("2048"));
        assert!(!a.contains(&"--cache-type-v".into()));
        let a = strings(&server_args(&ArgSpec {
            model: Path::new("m.gguf"),
            port: 1,
            api_key: "k",
            ctx: 32768,
            flash_attn: true,
            role: Role::Chat,
            n_cpu_moe: Some(20),
            mmproj: Some(Path::new(r"C:\m\mmproj-m.gguf")),
            cpu_only: false,
            load_all: false,
        }));
        assert_eq!(val(&a, "--n-cpu-moe"), Some("20"));
        assert_eq!(val(&a, "--mmproj"), Some(r"C:\m\mmproj-m.gguf"));
        assert!(!spec(Role::Chat, true).contains(&"--mmproj".into()));
    }

    #[test]
    fn never_dangerous_flags() {
        for role in [Role::Chat, Role::Embed] {
            for fa in [true, false] {
                let a = spec(role, fa);
                for bad in [
                    "--rpc",
                    "--tools",
                    "--agent",
                    "--connect",
                    "--ui-mcp-proxy",
                    "--webui",
                ] {
                    assert!(!a.iter().any(|x| x == bad), "{bad} in {a:?}");
                }
                assert!(!a.iter().any(|x| x == "0.0.0.0" || x == "::"));
            }
        }
    }

    #[test]
    fn fa_fallback_decision() {
        let log = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let unsupported = log(&[
            "load_tensors: offloaded 25/25 layers to GPU",
            "llama_init_from_model: V cache quantization requires flash_attn",
        ]);
        assert!(needs_fa_fallback(true, &unsupported));
        assert!(needs_fa_fallback(
            true,
            &log(&["Flash Attention is not supported on this device"])
        ));
        // Already off, or a failure that has nothing to do with FA.
        assert!(!needs_fa_fallback(false, &unsupported));
        assert!(!needs_fa_fallback(
            true,
            &log(&[
                "llama_context: flash_attn            = enabled",
                "error: failed to load model 'x.gguf'",
            ])
        ));
        assert!(!needs_fa_fallback(true, &[]));
    }

    #[test]
    fn model_ids_are_file_names() {
        assert!(valid_model_id("Qwen3.5-4B-Q4_K_M.gguf"));
        assert!(valid_model_id("bge-m3.GGUF"));
        for bad in [
            "",
            "x.bin",
            r"..\x.gguf",
            "../x.gguf",
            r"C:\x.gguf",
            "sub/x.gguf",
            "a..gguf",
        ] {
            assert!(!valid_model_id(bad), "{bad}");
        }
    }

    #[test]
    fn capabilities_from_catalog_or_name() {
        assert_eq!(
            capabilities("Qwen3.5-4B-Q4_K_M.gguf"),
            ["completion", "thinking", "tools"]
        );
        // Catalog `tools: false`: plain chat only.
        assert_eq!(capabilities("gemma-4-E4B-it-Q4_K_M.gguf"), ["completion"]);
        assert_eq!(capabilities("bge-m3-Q8_0.gguf"), ["embedding"]);
        assert_eq!(capabilities("bge-m3.gguf"), ["embedding"]);
        // Not in the catalog: tools allowed (fallback on a tools_unsupported error).
        assert_eq!(capabilities("my-model.gguf"), ["completion", "tools"]);
        // Every catalog chat entry: "tools" exactly when its flag says so.
        for e in crate::engine::catalog::CATALOG {
            if e.kind == crate::engine::catalog::Kind::Chat {
                let caps = capabilities(e.model.file);
                assert_eq!(caps.iter().any(|c| c == "tools"), e.tools, "{}", e.id);
            }
        }
    }

    /// A projector next to a model (`mmproj-<file>`) adds "vision"; it is not listed itself.
    #[tokio::test]
    async fn projector_next_to_a_model_means_vision() {
        let dir = std::env::temp_dir().join(format!("lemon-vis-{}", uuid::Uuid::new_v4()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        for f in ["a.gguf", "mmproj-a.gguf", "b.gguf"] {
            std::fs::write(models.join(f), b"x").unwrap();
        }
        let cfg = LlamaConfig {
            engine_dir: dir.join("engine"),
            model_dirs: vec![(ModelSource::User, models)],
            state_file: dir.join("engine.json"),
            log_file: dir.join("engine.log"),
        };
        let e = LlamaEngine::new(
            cfg,
            Arc::new(RwLock::new(Settings::default())),
            reqwest::Client::new(),
        );
        let list = e.models().await.unwrap();
        let caps: Vec<(&str, Vec<String>)> = list
            .iter()
            .map(|m| (m.id.as_str(), m.capabilities.clone().unwrap()))
            .collect();
        assert_eq!(
            caps,
            [
                (
                    "a.gguf",
                    vec!["completion".into(), "tools".into(), "vision".into()]
                ),
                (
                    "b.gguf",
                    vec!["completion".to_string(), "tools".to_string()]
                ),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model load holds the slot for up to 3 × 60 s; status must not wait for it.
    #[tokio::test]
    async fn status_answers_while_a_model_loads() {
        let dir = std::env::temp_dir().join(format!("lemon-st-{}", uuid::Uuid::new_v4()));
        let cfg = LlamaConfig {
            engine_dir: dir.join("engine"),
            model_dirs: vec![(ModelSource::User, dir.join("models"))],
            state_file: dir.join("engine.json"),
            log_file: dir.join("engine.log"),
        };
        let e = LlamaEngine::new(
            cfg,
            Arc::new(RwLock::new(Settings::default())),
            reqwest::Client::new(),
        );
        let _loading = e.chat.lock().await;
        let st = tokio::time::timeout(Duration::from_secs(2), e.status())
            .await
            .expect("status waited for the load")
            .unwrap();
        assert!(!st.running);
        let _embed_loading = e.embed.lock().await;
        tokio::time::timeout(Duration::from_secs(2), e.status())
            .await
            .expect("status waited for the embedding load")
            .unwrap();
    }

    /// A scripted llama-server: each chat streams five "x" pieces, 100 ms apart.
    async fn scripted_server() -> u16 {
        use axum::{Router, body::Body, routing::post};
        use futures_util::StreamExt as _;
        async fn chat() -> axum::response::Response {
            let pieces = futures_util::stream::iter(0..6).then(|i| async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let line = if i < 5 {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}

"
                    .to_string()
                } else {
                    "data: [DONE]

"
                    .to_string()
                };
                Ok::<_, std::io::Error>(line)
            });
            axum::response::Response::new(Body::from_stream(pieces))
        }
        let app = Router::new().route("/v1/chat/completions", post(chat));
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        port
    }

    fn req(model: &str) -> ChatRequest {
        ChatRequest {
            model: model.into(),
            messages: vec![json!({"role": "user", "content": "hi"})],
            ..ChatRequest::default()
        }
    }

    /// BH-6: a request for another model waits for the running stream and
    /// never cuts it.
    #[tokio::test]
    async fn a_model_switch_waits_for_the_running_stream() {
        use futures_util::StreamExt as _;
        use std::sync::atomic::AtomicBool;

        let dir = std::env::temp_dir().join(format!("lemon-sw-{}", uuid::Uuid::new_v4()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        for m in ["a.gguf", "b.gguf"] {
            std::fs::write(models.join(m), b"").unwrap();
        }
        let cfg = LlamaConfig {
            engine_dir: dir.join("engine"),
            model_dirs: vec![(ModelSource::User, models)],
            state_file: dir.join("engine.json"),
            log_file: dir.join("engine.log"),
        };
        let e = LlamaEngine::new(
            cfg,
            Arc::new(RwLock::new(Settings::default())),
            reqwest::Client::new(),
        );
        let port = scripted_server().await;
        let a_done = Arc::new(AtomicBool::new(false));
        let starts: Arc<StdMutex<Vec<(String, bool)>>> = Arc::default();
        {
            let (a_done, starts) = (a_done.clone(), starts.clone());
            e.set_scripted(Arc::new(move |m: &Path| {
                let name = m.file_name().unwrap().to_string_lossy().into_owned();
                starts
                    .lock()
                    .unwrap()
                    .push((name, a_done.load(Ordering::SeqCst)));
                port
            }));
        }

        let mut a = e.chat_stream(req("a.gguf")).await.unwrap();
        assert!(matches!(
            a.next().await,
            Some(Ok(ChatEvent::Content { .. }))
        ));
        // A digest job asks for another model while the user's answer streams.
        let b = tokio::spawn({
            let e = e.clone();
            async move {
                let s = e.chat_stream(req("b.gguf")).await?;
                Ok::<_, anyhow::Error>(s.collect::<Vec<_>>().await)
            }
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!b.is_finished(), "the switch did not wait");
        // The running stream ends normally.
        let mut text = "x".to_string();
        while let Some(ev) = a.next().await {
            match ev.expect("the running stream was cut") {
                ChatEvent::Content { text: t } => text.push_str(&t),
                ChatEvent::Done { .. } => a_done.store(true, Ordering::SeqCst),
                _ => {}
            }
        }
        assert_eq!(text, "xxxxx");
        drop(a);
        let evs = tokio::time::timeout(Duration::from_secs(5), b)
            .await
            .expect("the switch never happened")
            .unwrap()
            .unwrap();
        assert!(evs.iter().all(|e| e.is_ok()), "{evs:?}");
        let started = starts.lock().unwrap().clone();
        assert_eq!(
            started,
            [("a.gguf".to_string(), false), ("b.gguf".to_string(), true)]
        );
        assert_eq!(e.status().await.unwrap().model.as_deref(), Some("b.gguf"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two streams on the running model share it (no restart, no waiting).
    #[tokio::test]
    async fn streams_on_the_same_model_share_the_instance() {
        use futures_util::StreamExt as _;
        let dir = std::env::temp_dir().join(format!("lemon-sh-{}", uuid::Uuid::new_v4()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join("a.gguf"), b"").unwrap();
        let cfg = LlamaConfig {
            engine_dir: dir.join("engine"),
            model_dirs: vec![(ModelSource::User, models)],
            state_file: dir.join("engine.json"),
            log_file: dir.join("engine.log"),
        };
        let e = LlamaEngine::new(
            cfg,
            Arc::new(RwLock::new(Settings::default())),
            reqwest::Client::new(),
        );
        let port = scripted_server().await;
        let n = Arc::new(AtomicUsize::new(0));
        {
            let n = n.clone();
            e.set_scripted(Arc::new(move |_: &Path| {
                n.fetch_add(1, Ordering::SeqCst);
                port
            }));
        }
        let a = e.chat_stream(req("a.gguf")).await.unwrap();
        let b = tokio::time::timeout(Duration::from_secs(1), e.chat_stream(req("a.gguf")))
            .await
            .expect("a second stream on the same model waited")
            .unwrap();
        let (x, y) = tokio::join!(a.collect::<Vec<_>>(), b.collect::<Vec<_>>());
        assert_eq!((x.len(), y.len()), (6, 6));
        assert_eq!(n.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// llama-server answers 500 "Failed to parse tool call arguments as JSON" when a
    /// history tool call's arguments are not JSON: the request is retried once with
    /// those arguments as `{}`; a second refusal is the `tool_args_invalid` marker.
    #[tokio::test]
    async fn bad_tool_args_in_the_history_are_repaired_and_retried_once() {
        use axum::{Json, Router, body::Body, http::StatusCode, routing::post};
        use futures_util::StreamExt as _;
        async fn spawn(always_fail: bool, seen: Arc<StdMutex<Vec<Value>>>) -> u16 {
            let app = Router::new().route(
                "/v1/chat/completions",
                post(move |Json(b): Json<Value>| {
                    let seen = seen.clone();
                    async move {
                        seen.lock().unwrap().push(b.clone());
                        let bad = b["messages"].as_array().unwrap().iter().any(|m| {
                            m["tool_calls"].as_array().is_some_and(|c| {
                                c.iter().any(|c| {
                                    serde_json::from_str::<Value>(
                                        c["function"]["arguments"].as_str().unwrap_or(""),
                                    )
                                    .is_err()
                                })
                            })
                        });
                        if bad || always_fail {
                            return axum::response::Response::builder()
                                .status(StatusCode::INTERNAL_SERVER_ERROR)
                                .body(Body::from(
                                    r#"{"error":{"message":"Failed to parse tool call arguments as JSON: missing closing quote"}}"#,
                                ))
                                .unwrap();
                        }
                        axum::response::Response::new(Body::from(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n",
                        ))
                    }
                }),
            );
            let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let port = l.local_addr().unwrap().port();
            tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
            port
        }
        for always_fail in [false, true] {
            let dir = std::env::temp_dir().join(format!("lemon-ta-{}", uuid::Uuid::new_v4()));
            let models = dir.join("models");
            std::fs::create_dir_all(&models).unwrap();
            std::fs::write(models.join("a.gguf"), b"").unwrap();
            let cfg = LlamaConfig {
                engine_dir: dir.join("engine"),
                model_dirs: vec![(ModelSource::User, models)],
                state_file: dir.join("engine.json"),
                log_file: dir.join("engine.log"),
            };
            let e = LlamaEngine::new(
                cfg,
                Arc::new(RwLock::new(Settings::default())),
                reqwest::Client::new(),
            );
            let seen: Arc<StdMutex<Vec<Value>>> = Arc::default();
            let port = spawn(always_fail, seen.clone()).await;
            e.set_scripted(Arc::new(move |_: &Path| port));
            let mut r = req("a.gguf");
            r.messages.push(json!({"role": "assistant", "content": "", "tool_calls": [
                {"id": "c1", "type": "function",
                 "function": {"name": "create_docx", "arguments": "{\"title\":\"t\",\"markdown\":\"cut"}}]}));
            r.messages
                .push(json!({"role": "tool", "tool_call_id": "c1", "content": "{}"}));
            r.messages.push(json!({"role": "user", "content": "again"}));
            let res = e.chat_stream(r).await;
            let bodies = seen.lock().unwrap().clone();
            assert_eq!(bodies.len(), 2, "one retry");
            assert_eq!(
                bodies[1]["messages"][1]["tool_calls"][0]["function"]["arguments"],
                "{}"
            );
            if always_fail {
                let err = format!("{:#}", res.err().expect("still refused"));
                assert!(err.starts_with("tool_args_invalid:"), "{err}");
            } else {
                let evs: Vec<_> = res.unwrap().collect().await;
                assert!(evs.iter().all(|e| e.is_ok()), "{evs:?}");
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn keys_are_random_hex() {
        let (a, b) = (random_key().unwrap(), random_key().unwrap());
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
