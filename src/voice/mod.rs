//! Voice chat, speech-to-text half: whisper.cpp's `whisper-server` as a sidecar.
//! (Read-aloud: the local Arabic voice in [`tts`], else the UI's Web Speech
//! `speechSynthesis` with Windows voices.)
//!
//! - The server is `<exe dir>\engine\whisper\whisper-server.exe` (pinned in
//!   `engine/WHISPER_PIN.toml`, fetched at BUILD time by `tools/fetch_whisper.py`);
//!   never downloaded at run time. Debug builds may point elsewhere with
//!   `LEMON_WHISPER_DIR` and another model with `LEMON_WHISPER_MODEL`.
//! - The model is one of the catalog's speech entries ([`Kind::Speech`]: turbo,
//!   medium, small), downloaded from «الموديلات» into the models folder like any
//!   other model. Which one: the `voice_model` setting, or "auto" = [`auto_tier`]
//!   by hardware; when that one is not downloaded, the best one that is.
//! - GPU (Vulkan) only with our own build (`ggml-vulkan.dll` in the engine folder,
//!   `engine/WHISPER_PIN.toml` [builds.vulkan-x64]) AND a discrete card with enough
//!   FREE memory for the model right now ([`pick_gpu`], read with the chat engine's
//!   `llama-server --list-devices`, so a loaded chat model counts); else the CPU
//!   (`-ng`). The chat model is never stopped for speech. A GPU start that fails is
//!   retried once on the CPU. Half the logical cores (at most 8).
//! - Bound to 127.0.0.1 on a random port, in its own kill-on-close Job Object,
//!   started on the first transcription and stopped after [`IDLE`] without one
//!   (or restarted when the model changes). whisper-server has no API key option.
//! - Streaming: the UI cuts the utterance at short pauses and sends each piece as
//!   it is spoken, with the text so far as `prompt` and the first piece's language.
//! - Language: auto-detect. With a hint (the UI language), a result in any
//!   language other than Arabic or English is decoded again in the hint language
//!   (short Arabic phrases are sometimes detected as Persian or Urdu).

pub mod tts;

use std::path::PathBuf;
use std::sync::{LazyLock, Once};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::config::Paths;
use crate::engine::catalog::{self, CATALOG, CatalogEntry, Kind};
use crate::engine::devices::{self, Device};
use crate::engine::job::Job;

/// whisper.cpp build pinned in `engine/WHISPER_PIN.toml` (keep in step).
pub const PINNED_BUILD: &str = "b5907";
pub const SERVER_EXE: &str = "whisper-server.exe";
/// Debug builds only: use this folder instead of `<exe dir>\engine\whisper`.
pub const DIR_ENV: &str = "LEMON_WHISPER_DIR";
/// Debug builds only: use this model file (e.g. a small `ggml-base.bin` for tests).
pub const MODEL_ENV: &str = "LEMON_WHISPER_MODEL";
/// Stop the server after this long without a transcription (frees ~1 GB of RAM).
const IDLE: Duration = Duration::from_secs(5 * 60);
const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest utterance accepted: 2 minutes of 16 kHz mono 16-bit audio.
pub const MAX_SECONDS: u64 = 120;
pub const MAX_WAV_BYTES: usize = (16_000 * 2 * MAX_SECONDS) as usize + 4096;
/// Windows `STATUS_DLL_NOT_FOUND`: the Visual C++ runtime is missing.
const DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;

#[derive(Debug)]
pub enum VoiceError {
    EngineMissing,
    ModelMissing,
    RuntimeMissing,
    BadAudio(String),
    Failed(String),
}

impl VoiceError {
    pub fn code(&self) -> &'static str {
        match self {
            VoiceError::EngineMissing => "voice_engine_missing",
            VoiceError::ModelMissing => "voice_model_missing",
            VoiceError::RuntimeMissing => "voice_runtime_missing",
            VoiceError::BadAudio(_) => "voice_bad_audio",
            VoiceError::Failed(_) => "voice_failed",
        }
    }
}

impl std::fmt::Display for VoiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VoiceError::EngineMissing => write!(f, "the speech engine is not installed"),
            VoiceError::ModelMissing => write!(f, "the speech model is not downloaded"),
            VoiceError::RuntimeMissing => write!(
                f,
                "the speech engine needs the Microsoft Visual C++ Redistributable"
            ),
            VoiceError::BadAudio(m) => write!(f, "bad audio: {m}"),
            VoiceError::Failed(m) => write!(f, "speech recognition failed: {m}"),
        }
    }
}

// ---------- where things are ----------

pub fn engine_dir() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(dir) = std::env::var_os(DIR_ENV).filter(|v| !v.is_empty())
    {
        return PathBuf::from(dir);
    }
    // `<exe dir>\engine\whisper`, or where the portable build downloaded it.
    crate::engine::extras::dir(crate::engine::extras::Extra::Whisper)
}

/// Speech tiers in the catalog, best (and slowest on a CPU) first.
pub const TURBO: &str = "whisper-large-v3-turbo";
pub const MEDIUM: &str = "whisper-medium";
pub const SMALL: &str = "whisper-small";
/// Physical cores from which a CPU gets the medium model instead of small.
const STRONG_CPU_CORES: usize = 8;
/// Smallest discrete card (total MiB) that gets the turbo tier.
const GPU_TIER_MIB: u64 = 2048;

/// The catalog's speech-to-text models, best first.
pub fn speech_entries() -> impl Iterator<Item = &'static CatalogEntry> {
    CATALOG.iter().filter(|e| e.kind == Kind::Speech)
}

fn speech_by_id(id: &str) -> Option<&'static CatalogEntry> {
    speech_entries().find(|e| e.id == id)
}

/// A valid `voice_model` setting: "auto" or a speech catalog id.
pub fn is_model_setting(v: &str) -> bool {
    v == "auto" || speech_by_id(v).is_some()
}

/// `e` downloaded and complete (a `.part` doesn't count).
pub fn entry_path(paths: &Paths, e: &CatalogEntry) -> Option<PathBuf> {
    let p = paths.models_dir.join(e.model.file);
    std::fs::metadata(&p)
        .is_ok_and(|m| m.len() == e.model.size)
        .then_some(p)
}

/// The model for this hardware (pure): a usable GPU -> turbo (best Arabic);
/// a CPU with [`STRONG_CPU_CORES`] physical cores or more -> medium; else small.
///
/// Measured on an i9-10900 (10 cores, 8 threads, static CPU build, warm), English
/// SAPI speech: 4.1 s -> turbo 7.3 s, medium 3.9 s, small 0.9 s; 14.6 s -> turbo
/// 16 s, medium 7.8 s, small 1.9 s. Turbo is slower than real time on that CPU,
/// so streaming cannot hide it (about 10 s left after the user stops); medium keeps up.
pub fn auto_tier(gpu: bool, physical_cores: usize) -> &'static str {
    if gpu {
        TURBO
    } else if physical_cores >= STRONG_CPU_CORES {
        MEDIUM
    } else {
        SMALL
    }
}

/// (wanted, used) model ids (pure): the setting, or `auto` when it is "auto" or
/// unknown; used = wanted when downloaded, else the best downloaded one.
pub fn choose(
    setting: &str,
    auto: &'static str,
    installed: &[&'static str],
) -> (&'static str, Option<&'static str>) {
    let wanted = speech_by_id(setting).map_or(auto, |e| e.id);
    let used = if installed.contains(&wanted) {
        Some(wanted)
    } else {
        speech_entries()
            .map(|e| e.id)
            .find(|id| installed.contains(id))
    };
    (wanted, used)
}

/// A discrete card worth the turbo tier (by total memory; pure).
pub fn gpu_capable(devices: &[Device]) -> bool {
    devices.iter().any(|d| {
        d.id.starts_with("Vulkan")
            && !catalog::is_integrated(&d.name)
            && d.total_mib >= GPU_TIER_MIB
    })
}

/// MiB of free VRAM the model needs: its file plus 1 GiB for the encoder/decoder
/// buffers (turbo about 1.5 GB).
pub fn need_mib(e: &CatalogEntry) -> u64 {
    e.model.size.div_ceil(1024 * 1024) + 1024
}

/// whisper's `-dev` index (the N of `VulkanN`: whisper counts GPU devices in ggml's
/// order, the same Vulkan order llama.cpp prints) of the discrete card with the most
/// free memory, if it has `need` MiB free (pure).
pub fn pick_gpu(devices: &[Device], need: u64) -> Option<u32> {
    devices
        .iter()
        .filter(|d| !catalog::is_integrated(&d.name) && d.free_mib >= need)
        .filter_map(|d| {
            Some((
                d.id.strip_prefix("Vulkan")?.parse::<u32>().ok()?,
                d.free_mib,
            ))
        })
        .max_by_key(|&(_, free)| free)
        .map(|(i, _)| i)
}

/// Physical CPU cores (`GetLogicalProcessorInformationEx`), or half the logical ones.
pub fn physical_cores() -> usize {
    static CORES: LazyLock<usize> = LazyLock::new(|| {
        count_cores().unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1))
        })
    });
    *CORES
}

#[cfg(windows)]
fn count_cores() -> Option<usize> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, RelationProcessorCore,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };
    let mut len = 0u32;
    // SAFETY: a null buffer with length 0 only asks for the needed size.
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len)
    };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)]; // 8-byte aligned
    // SAFETY: `buf` holds at least `len` bytes, suitably aligned for the records.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            buf.as_mut_ptr()
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>(),
            &mut len,
        )
    };
    if ok == 0 {
        return None;
    }
    let bytes = buf.as_ptr().cast::<u8>();
    let (mut at, mut cores) = (0usize, 0usize);
    while at + 8 <= len as usize {
        // SAFETY: every record starts with Relationship (u32) and Size (u32), inside `len`.
        let size = unsafe { bytes.add(at + 4).cast::<u32>().read_unaligned() } as usize;
        if size == 0 {
            break;
        }
        cores += 1;
        at += size;
    }
    (cores > 0).then_some(cores)
}

#[cfg(not(windows))]
fn count_cores() -> Option<usize> {
    None
}

/// What the hardware and the setting decide (see [`plan`]).
pub struct Plan {
    /// The tier "auto" picks here.
    pub recommended: &'static str,
    /// The setting's model, or `recommended`.
    pub wanted: &'static CatalogEntry,
    /// The model to run (`wanted` if downloaded, else the best downloaded one).
    pub used: Option<(&'static CatalogEntry, PathBuf)>,
    /// The engine has the Vulkan backend and a discrete card is big enough.
    pub gpu: bool,
}

/// `devices`: llama.cpp's list (only the total memory matters here; may be cached).
pub fn plan(paths: &Paths, setting: &str, devices: &[Device]) -> Plan {
    let gpu = has_vulkan() && gpu_capable(devices);
    let recommended = auto_tier(gpu, physical_cores());
    let installed: Vec<&'static str> = speech_entries()
        .filter(|e| entry_path(paths, e).is_some())
        .map(|e| e.id)
        .collect();
    let (wanted, used) = choose(setting, recommended, &installed);
    let wanted = speech_by_id(wanted).expect("a speech id");
    let mut used = used
        .and_then(speech_by_id)
        .and_then(|e| Some((e, entry_path(paths, e)?)));
    if cfg!(debug_assertions)
        && let Some(p) = std::env::var_os(MODEL_ENV).filter(|v| !v.is_empty())
    {
        used = Some(PathBuf::from(p))
            .filter(|p| p.is_file())
            .map(|p| (wanted, p));
    }
    Plan {
        recommended,
        wanted,
        used,
        gpu,
    }
}

/// The engine folder has our Vulkan build.
pub fn has_vulkan() -> bool {
    engine_dir().join("ggml-vulkan.dll").is_file()
}

// ---------- WAV ----------

#[derive(Debug, PartialEq, Eq)]
pub struct WavInfo {
    pub rate: u32,
    pub channels: u16,
    pub seconds_x10: u64,
}

/// Accept only what the UI sends (and whisper reads without ffmpeg): RIFF/WAVE,
/// 16-bit PCM, 1-2 channels, 8-48 kHz, 0.2 s to [`MAX_SECONDS`].
pub fn check_wav(b: &[u8]) -> Result<WavInfo, String> {
    let u16le = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32le = |i: usize| {
        b.get(i..i + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let mut at = 12;
    let mut fmt = None;
    while let (Some(id), Some(len)) = (b.get(at..at + 4), u32le(at + 4)) {
        let body = at + 8;
        let len = len as usize;
        match id {
            b"fmt " => {
                let (Some(tag), Some(ch), Some(rate), Some(bits)) = (
                    u16le(body),
                    u16le(body + 2),
                    u32le(body + 4),
                    u16le(body + 14),
                ) else {
                    return Err("short fmt chunk".into());
                };
                if tag != 1 || bits != 16 {
                    return Err("only 16-bit PCM is supported".into());
                }
                if !(1..=2).contains(&ch) || !(8_000..=48_000).contains(&rate) {
                    return Err(format!("{ch} channels at {rate} Hz is not supported"));
                }
                fmt = Some((rate, ch));
            }
            b"data" => {
                let (rate, channels) = fmt.ok_or("data before fmt")?;
                let have = len.min(b.len().saturating_sub(body)) as u64;
                let per_sec = u64::from(rate) * u64::from(channels) * 2;
                let seconds_x10 = have * 10 / per_sec;
                if seconds_x10 < 2 {
                    return Err("too short".into());
                }
                if seconds_x10 > MAX_SECONDS * 10 {
                    return Err(format!("longer than {MAX_SECONDS} s"));
                }
                return Ok(WavInfo {
                    rate,
                    channels,
                    seconds_x10,
                });
            }
            _ => {}
        }
        at = body + len + (len & 1);
    }
    Err("no audio data".into())
}

// ---------- the sidecar ----------

struct Server {
    child: Child,
    port: u16,
    last: Instant,
    model: PathBuf,
    /// `-dev` index when on the GPU.
    gpu: Option<u32>,
}

impl Server {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Held for a whole transcription (whisper-server decodes one request at a time anyway).
static SERVER: LazyLock<Mutex<Option<Server>>> = LazyLock::new(|| Mutex::new(None));
static JOB: LazyLock<Option<Job>> = LazyLock::new(|| {
    Job::new()
        .inspect_err(|e| eprintln!("voice: no job object ({e}); relying on kill-on-drop"))
        .ok()
});
static WATCHER: Once = Once::new();

#[derive(Serialize)]
pub struct SpeechModel {
    pub id: &'static str,
    pub name: &'static str,
    pub size: u64,
    /// Our Arabic rating ("ok" | "weak"), as in the catalog.
    pub arabic: &'static str,
    pub installed: bool,
}

#[derive(Serialize)]
pub struct Status {
    /// whisper-server is in the build layout.
    pub engine: bool,
    /// Bytes to download for the engine (portable build, engine missing), else null.
    pub engine_download: Option<u64>,
    /// A speech model is downloaded (the one in `model_id`).
    pub model: bool,
    /// The model in use, or (none downloaded) the one to download.
    pub model_id: &'static str,
    pub model_size: u64,
    /// What "auto" picks on this PC ([`auto_tier`]).
    pub recommended: &'static str,
    /// The `voice_model` setting ("auto" or an id).
    pub setting: String,
    /// The GPU (Vulkan) can be used: our build plus a big enough discrete card.
    pub gpu: bool,
    /// The running server is on the GPU.
    pub on_gpu: bool,
    pub models: Vec<SpeechModel>,
    pub running: bool,
    /// whisper.cpp build Lemon expects ([`PINNED_BUILD`]).
    pub build: &'static str,
}

pub async fn status(paths: &Paths, setting: &str, devices: &[Device]) -> Status {
    let p = plan(paths, setting, devices);
    let (running, on_gpu) = {
        let mut g = SERVER.lock().await;
        match g.as_mut() {
            Some(s) => (s.alive(), s.alive() && s.gpu.is_some()),
            None => (false, false),
        }
    };
    let e = p.used.as_ref().map_or(p.wanted, |(e, _)| e);
    Status {
        engine: engine_dir().join(SERVER_EXE).is_file(),
        engine_download: crate::engine::extras::download_size(
            crate::engine::extras::Extra::Whisper,
        ),
        model: p.used.is_some(),
        model_id: e.id,
        model_size: e.model.size,
        recommended: p.recommended,
        setting: setting.to_string(),
        gpu: p.gpu,
        on_gpu,
        models: speech_entries()
            .map(|e| SpeechModel {
                id: e.id,
                name: e.name,
                size: e.model.size,
                arabic: e.arabic,
                installed: entry_path(paths, e).is_some(),
            })
            .collect(),
        running,
        build: PINNED_BUILD,
    }
}

/// Stop the server (idle, or before its model file is deleted).
pub async fn stop() {
    if let Some(mut s) = SERVER.lock().await.take() {
        let _ = s.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.child.wait()).await;
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8))
}

async fn start(
    paths: &Paths,
    http: &reqwest::Client,
    model: PathBuf,
    gpu: Option<u32>,
) -> Result<Server, VoiceError> {
    let dir = engine_dir();
    let exe = dir.join(SERVER_EXE);
    if !exe.is_file() {
        return Err(VoiceError::EngineMissing);
    }
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map_err(|e| VoiceError::Failed(e.to_string()))?
        .port();
    let log = std::fs::File::create(paths.data_dir.join("voice.log")).ok();
    let out = |f: &Option<std::fs::File>| {
        f.as_ref()
            .and_then(|f| f.try_clone().ok())
            .map_or_else(std::process::Stdio::null, Into::into)
    };
    let mut cmd = Command::new(&exe);
    cmd.arg("-m")
        .arg(&model)
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["-t", &threads().to_string(), "-l", "auto", "-sns"]);
    match gpu {
        Some(dev) => cmd.args(["-dev", &dev.to_string()]),
        None => cmd.arg("-ng"),
    };
    cmd.current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(out(&log))
        .stderr(out(&log))
        .kill_on_drop(true);
    crate::engine::llama::harden(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| VoiceError::Failed(format!("spawn {}: {e}", exe.display())))?;
    #[cfg(windows)]
    if let (Some(job), Some(h)) = (JOB.as_ref(), child.raw_handle())
        && let Err(e) = job.assign(h)
    {
        eprintln!("voice: job assign failed: {e}");
    }
    let deadline = Instant::now() + READY_TIMEOUT;
    let url = format!("http://127.0.0.1:{port}/health");
    loop {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(if st.code() == Some(DLL_NOT_FOUND) {
                VoiceError::RuntimeMissing
            } else {
                VoiceError::Failed(format!("the speech engine exited ({st}); see voice.log"))
            });
        }
        let ok = http
            .get(&url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
        if ok {
            break;
        }
        if Instant::now() > deadline {
            let _ = child.start_kill();
            return Err(VoiceError::Failed("the speech engine did not start".into()));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    WATCHER.call_once(|| {
        tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let idle = SERVER
                    .lock()
                    .await
                    .as_ref()
                    .is_some_and(|s| s.last.elapsed() > IDLE);
                if idle {
                    stop().await;
                }
            }
        });
    });
    Ok(Server {
        child,
        port,
        last: Instant::now(),
        model,
        gpu,
    })
}

/// `multipart/form-data` body for `/inference` (reqwest is built without multipart).
fn multipart(boundary: &str, fields: &[(&str, &str)], wav: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(wav.len() + 512);
    for (k, v) in fields {
        b.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(wav);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

#[derive(Debug, Serialize)]
pub struct Transcript {
    pub text: String,
    /// whisper's language name ("arabic", "english", ...).
    pub language: String,
}

async fn infer(
    http: &reqwest::Client,
    port: u16,
    wav: &[u8],
    language: &str,
    audio_ctx: u64,
    prompt: &str,
) -> Result<Transcript, VoiceError> {
    let audio_ctx = audio_ctx.to_string();
    let boundary = format!("lemon{}", uuid::Uuid::new_v4().simple());
    let mut fields = vec![
        ("response_format", "verbose_json"),
        ("language", language),
        ("temperature", "0.0"),
        ("audio_ctx", audio_ctx.as_str()),
    ];
    if !prompt.is_empty() {
        fields.push(("prompt", prompt));
    }
    let body = multipart(&boundary, &fields, wav);
    let resp = http
        .post(format!("http://127.0.0.1:{port}/inference"))
        .header(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| VoiceError::Failed(e.to_string()))?;
    let status = resp.status();
    let v: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| VoiceError::Failed(format!("HTTP {status}: {e}")))?;
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        return Err(VoiceError::Failed(err.to_string()));
    }
    Ok(Transcript {
        // One line per segment: join them for the composer.
        text: collapse_repeats(
            &v["text"]
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        language: v["language"].as_str().unwrap_or("").to_string(),
    })
}

/// Drop a sentence that repeats the one before it. whisper (turbo above all) sometimes
/// loops at the end of the audio: "... at 9. Please remind me ... at 9. Please ...".
fn collapse_repeats(text: &str) -> String {
    let key = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let mut out: Vec<&str> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        // A sentence ends at . ! ? ؟ followed by a space or the end ("3.14" is not an end).
        let mut it = rest.char_indices().peekable();
        let mut end = rest.len();
        while let Some((i, c)) = it.next() {
            let next_space = it.peek().is_none_or(|&(_, n)| n.is_whitespace());
            if matches!(c, '.' | '!' | '?' | '؟') && next_space {
                end = i + c.len_utf8();
                break;
            }
        }
        let (s, r) = rest.split_at(end);
        rest = r;
        let s = s.trim();
        if s.is_empty() {
            continue;
        }
        let k = key(s);
        if k.is_empty() || out.last().is_none_or(|p| key(p) != k) {
            out.push(s);
        }
    }
    out.join(" ")
}

/// Encoder frames for an utterance (whisper pads every input to 30 s = 1500 frames, 50 per
/// second): the speech plus 2.5 s, in steps of 64. On the CPU this makes a short utterance
/// several times faster (measured: 4.7 s of speech, turbo, 4 threads: 30 s -> 13 s).
fn audio_ctx(seconds_x10: u64) -> u64 {
    (seconds_x10 * 5 + 128)
        .div_ceil(64)
        .saturating_mul(64)
        .min(1500)
}

/// Language codes the UI may pass as a hint, with whisper's names.
fn hint_name(code: &str) -> Option<&'static str> {
    match code {
        "ar" => Some("arabic"),
        "en" => Some("english"),
        _ => None,
    }
}

/// Decode again in the hint language when auto-detect picked a third language.
fn needs_retry(detected: &str, hint: Option<&str>) -> bool {
    hint.and_then(hint_name).is_some() && !["arabic", "english", ""].contains(&detected)
}

/// A forced language: "ar"/"en" or whisper's "arabic"/"english" -> the code.
fn forced_language(v: &str) -> Option<&'static str> {
    match v {
        "ar" | "arabic" => Some("ar"),
        "en" | "english" => Some("en"),
        _ => None,
    }
}

/// Longest `prompt` kept (whisper uses at most ~224 prompt tokens anyway).
const MAX_PROMPT_CHARS: usize = 400;

/// The last [`MAX_PROMPT_CHARS`] characters of the text so far, on one line.
fn clip_prompt(p: &str) -> String {
    let one: String = p
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let n = one.chars().count();
    let tail: String = one
        .chars()
        .skip(n.saturating_sub(MAX_PROMPT_CHARS))
        .collect();
    tail.trim().to_string()
}

/// One request: the UI language hint, and for a streamed segment the text so far
/// (`prompt`) and the language the first segment found.
#[derive(Default)]
pub struct Request<'a> {
    pub hint: Option<&'a str>,
    pub language: Option<&'a str>,
    pub prompt: Option<&'a str>,
}

/// What the server side needs besides the audio: the setting, llama.cpp's device
/// list (for the tier; may be cached) and the chat engine's exe (fresh free VRAM).
pub struct Hardware {
    pub setting: String,
    pub devices: Vec<Device>,
    pub llama_exe: PathBuf,
}

pub async fn transcribe(
    paths: &Paths,
    http: &reqwest::Client,
    hw: &Hardware,
    wav: &[u8],
    req: Request<'_>,
) -> Result<Transcript, VoiceError> {
    let info = check_wav(wav).map_err(VoiceError::BadAudio)?;
    let ac = audio_ctx(info.seconds_x10);
    let plan = plan(paths, &hw.setting, &hw.devices);
    let (entry, model) = plan.used.ok_or(VoiceError::ModelMissing)?;
    let mut guard = SERVER.lock().await;
    // Gone, or the setting picked another model: start again.
    if guard
        .as_mut()
        .is_some_and(|s| !s.alive() || s.model != model)
        && let Some(mut old) = guard.take()
    {
        let _ = old.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(5), old.child.wait()).await;
    }
    if guard.is_none() {
        // Free VRAM now (a loaded chat model counts): read fresh, never cached.
        let gpu = if plan.gpu {
            let fresh = devices::list_devices(&hw.llama_exe)
                .await
                .unwrap_or_default();
            pick_gpu(&fresh, need_mib(entry))
        } else {
            None
        };
        let s = match start(paths, http, model.clone(), gpu).await {
            Err(e) if gpu.is_some() && matches!(e, VoiceError::Failed(_)) => {
                eprintln!("voice: GPU start failed ({e}); using the CPU");
                start(paths, http, model, None).await?
            }
            r => r?,
        };
        *guard = Some(s);
    }
    let server = guard.as_mut().expect("started above");
    let port = server.port;
    let prompt = clip_prompt(req.prompt.unwrap_or(""));
    let forced = req.language.and_then(forced_language);
    let t = match forced {
        Some(code) => infer(http, port, wav, code, ac, &prompt).await,
        None => {
            let first = infer(http, port, wav, "auto", ac, &prompt).await;
            match (&first, req.hint) {
                (Ok(f), Some(code)) if needs_retry(&f.language, Some(code)) => {
                    infer(http, port, wav, code, ac, &prompt).await
                }
                _ => first,
            }
        }
    };
    server.last = Instant::now();
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit PCM WAV like the UI's encoder writes.
    fn wav(rate: u32, channels: u16, samples: usize) -> Vec<u8> {
        let data = (samples * channels as usize * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        b.resize(b.len() + data as usize, 0);
        b
    }

    #[test]
    fn wav_check() {
        let ok = check_wav(&wav(16_000, 1, 16_000)).unwrap();
        assert_eq!((ok.rate, ok.channels, ok.seconds_x10), (16_000, 1, 10));
        assert_eq!(check_wav(&wav(44_100, 2, 44_100)).unwrap().seconds_x10, 10);
        assert!(check_wav(&wav(16_000, 1, 1000)).is_err(), "too short");
        assert!(
            check_wav(&wav(16_000, 1, 16_000 * 121)).is_err(),
            "too long"
        );
        assert!(check_wav(&wav(96_000, 1, 96_000)).is_err());
        assert!(check_wav(&wav(16_000, 3, 16_000)).is_err());
        let mut float = wav(16_000, 1, 16_000);
        float[20] = 3; // IEEE float
        assert!(check_wav(&float).is_err());
        assert!(check_wav(b"RIFF\0\0\0\0WAVE").is_err());
        assert!(check_wav(b"not audio at all").is_err());
        // An extra chunk before `data` (SAPI writes none, others write LIST) is skipped.
        let mut list = wav(16_000, 1, 16_000);
        let at = 36;
        list.splice(at..at, *b"LIST\x03\0\0\0abc\0");
        assert_eq!(check_wav(&list).unwrap().seconds_x10, 10);
        // The largest accepted body fits the route's limit.
        assert!(wav(16_000, 1, 16_000 * MAX_SECONDS as usize).len() <= MAX_WAV_BYTES);
    }

    #[test]
    fn audio_context() {
        assert_eq!(audio_ctx(2), 192); // 0.2 s
        assert_eq!(audio_ctx(47), 384); // 4.7 s
        assert_eq!(audio_ctx(275), 1500); // 27.5 s and more: the full window
        assert_eq!(audio_ctx(1200), 1500);
    }

    #[test]
    fn language_retry() {
        assert!(!needs_retry("arabic", Some("ar")));
        assert!(!needs_retry("english", Some("ar")));
        assert!(needs_retry("persian", Some("ar")));
        assert!(needs_retry("urdu", Some("en")));
        assert!(!needs_retry("persian", None));
        assert!(!needs_retry("persian", Some("xx")));
    }

    #[test]
    fn multipart_body() {
        let b = multipart("B", &[("language", "auto")], b"RIFF");
        let s = String::from_utf8(b).unwrap();
        assert!(s.starts_with(
            "--B\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nauto\r\n"
        ));
        assert!(s.contains("name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--B--\r\n"));
    }

    /// `engine/WHISPER_PIN.toml` names this build and ships the server on every arch.
    #[test]
    fn pin_matches() {
        let pin = include_str!("../../engine/WHISPER_PIN.toml");
        assert!(pin.contains(&format!("build = \"{PINNED_BUILD}\"")));
        let (pin, ours) = pin.split_once("[builds.").unwrap();
        // Our Vulkan build ships the server and the GPU backend.
        assert!(ours.starts_with("vulkan-x64]"));
        assert!(
            ours.contains(&format!("\"{SERVER_EXE}\"")) && ours.contains("\"ggml-vulkan.dll\"")
        );
        let arches: Vec<&str> = pin.split("[arch.").skip(1).collect();
        assert_eq!(arches.len(), 2);
        for a in arches {
            let url = a.lines().find_map(|l| l.strip_prefix("url = \"")).unwrap();
            assert!(url.starts_with(&format!(
                "https://github.com/ggml-org/whisper.cpp/releases/download/{PINNED_BUILD}/"
            )));
            let sha = a
                .lines()
                .find_map(|l| l.strip_prefix("sha256 = \""))
                .unwrap()
                .trim_end_matches('"');
            assert_eq!(sha.len(), 64);
            assert!(a.contains(&format!("\"{SERVER_EXE}\"")));
            assert!(!a.contains("whisper-cli.exe"));
        }
    }

    fn dev(id: &str, name: &str, total: u64, free: u64) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            total_mib: total,
            free_mib: free,
        }
    }

    #[test]
    fn tiers() {
        assert_eq!(auto_tier(true, 2), TURBO);
        assert_eq!(auto_tier(false, 10), MEDIUM);
        assert_eq!(auto_tier(false, 8), MEDIUM);
        assert_eq!(auto_tier(false, 6), SMALL);
        assert_eq!(auto_tier(false, 1), SMALL);
        for id in [TURBO, MEDIUM, SMALL] {
            assert!(speech_by_id(id).is_some(), "{id} in the catalog");
            assert!(is_model_setting(id));
        }
        assert!(is_model_setting("auto"));
        assert!(!is_model_setting("bge-m3"), "not a speech model");
        assert!(!is_model_setting(""));
        assert!(physical_cores() >= 1);
    }

    #[test]
    fn model_choice() {
        // auto, the tier is downloaded
        assert_eq!(
            choose("auto", MEDIUM, &[MEDIUM, TURBO]),
            (MEDIUM, Some(MEDIUM))
        );
        // auto, only others are downloaded: the best of those
        assert_eq!(
            choose("auto", SMALL, &[MEDIUM, TURBO]),
            (SMALL, Some(TURBO))
        );
        assert_eq!(choose("auto", TURBO, &[SMALL]), (TURBO, Some(SMALL)));
        // the user's choice wins over the tier
        assert_eq!(choose(SMALL, TURBO, &[SMALL, TURBO]), (SMALL, Some(SMALL)));
        // an unknown or non-speech setting is "auto"
        assert_eq!(choose("bge-m3", MEDIUM, &[MEDIUM]), (MEDIUM, Some(MEDIUM)));
        // nothing downloaded: the one to download
        assert_eq!(choose("auto", MEDIUM, &[]), (MEDIUM, None));
    }

    #[test]
    fn gpu_choice() {
        let igpu = dev("Vulkan0", "Intel(R) UHD Graphics 630", 32667, 32667);
        let rtx = dev("Vulkan1", "NVIDIA GeForce RTX 2070", 8220, 7451);
        let turbo = speech_by_id(TURBO).unwrap();
        assert_eq!(need_mib(turbo), 548 + 1024);
        // The discrete card, by its Vulkan index (not the iGPU at 0).
        assert_eq!(
            pick_gpu(&[igpu.clone(), rtx.clone()], need_mib(turbo)),
            Some(1)
        );
        // A chat model fills the card: CPU.
        let full = dev("Vulkan1", "NVIDIA GeForce RTX 2070", 8220, 900);
        assert_eq!(
            pick_gpu(&[igpu.clone(), full.clone()], need_mib(turbo)),
            None
        );
        assert_eq!(
            pick_gpu(&[full], need_mib(speech_by_id(SMALL).unwrap())),
            None
        );
        // The card with the most free memory.
        let amd = dev("Vulkan2", "AMD Radeon RX 7600", 8176, 7900);
        assert_eq!(pick_gpu(&[rtx.clone(), amd], 1500), Some(2));
        // iGPU only: no GPU tier, never picked.
        assert!(!gpu_capable(std::slice::from_ref(&igpu)));
        assert_eq!(pick_gpu(&[igpu], 100), None);
        assert!(gpu_capable(&[rtx]));
        assert!(!gpu_capable(&[dev(
            "Vulkan0",
            "NVIDIA GeForce GT 710",
            1024,
            1000
        )]));
        assert!(!gpu_capable(&[]));
    }

    #[test]
    fn repeats_collapse() {
        let s = "Please call at 9. Please call at 9. please call at 9";
        assert_eq!(collapse_repeats(s), "Please call at 9.");
        assert_eq!(
            collapse_repeats("A trip. Keep it brief. Also a list. Keep it brief."),
            "A trip. Keep it brief. Also a list. Keep it brief.",
            "only back-to-back repeats"
        );
        assert_eq!(
            collapse_repeats("مرحبا. مرحبا. كيف حالك؟"),
            "مرحبا. كيف حالك؟"
        );
        assert_eq!(collapse_repeats("no stop here"), "no stop here");
        assert_eq!(
            collapse_repeats("Pi is 3.14. Pi is 3.14. ok"),
            "Pi is 3.14. ok"
        );
        assert_eq!(collapse_repeats("v1.2 and v1.2"), "v1.2 and v1.2");
        assert_eq!(collapse_repeats(""), "");
    }

    #[test]
    fn segment_request() {
        assert_eq!(forced_language("arabic"), Some("ar"));
        assert_eq!(forced_language("en"), Some("en"));
        assert_eq!(forced_language("persian"), None);
        assert_eq!(clip_prompt("  hello\r\nworld "), "hello  world");
        let long = "ب".repeat(1000);
        assert_eq!(clip_prompt(&long).chars().count(), MAX_PROMPT_CHARS);
        let b = multipart("B", &[("prompt", "ok")], b"");
        assert!(
            String::from_utf8(b)
                .unwrap()
                .contains("name=\"prompt\"\r\n\r\nok\r\n")
        );
    }

    #[test]
    fn speech_model_is_pinned() {
        let e = speech_by_id(TURBO).unwrap();
        assert_eq!(e.model.file, "ggml-large-v3-turbo-q5_0.bin");
        assert_eq!(
            e.url(e.model.file),
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin"
        );
    }
}
