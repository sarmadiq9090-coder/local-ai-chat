//! Voice chat, speech-to-text half: whisper.cpp's `whisper-server` as a sidecar.
//! (Read-aloud is the UI's job: Web Speech `speechSynthesis` with Windows voices.)
//!
//! - The server is `<exe dir>\engine\whisper\whisper-server.exe` (pinned in
//!   `engine/WHISPER_PIN.toml`, fetched at BUILD time by `tools/fetch_whisper.py`);
//!   never downloaded at run time. Debug builds may point elsewhere with
//!   `LEMON_WHISPER_DIR` and another model with `LEMON_WHISPER_MODEL`.
//! - The model is the catalog's speech entry ([`Kind::Speech`]), downloaded from
//!   «الموديلات» into the models folder like any other model.
//! - CPU only (`-ng`; the GPU belongs to the chat model), half the logical cores
//!   (at most 8). Bound to 127.0.0.1 on a random port, in its own kill-on-close
//!   Job Object, started on the first transcription and stopped after
//!   [`IDLE`] without one. whisper-server has no API key option.
//! - Language: auto-detect. With a hint (the UI language), a result in any
//!   language other than Arabic or English is decoded again in the hint language
//!   (short Arabic phrases are sometimes detected as Persian or Urdu).

use std::path::PathBuf;
use std::sync::{LazyLock, Once};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::config::Paths;
use crate::engine::catalog::{CATALOG, CatalogEntry, Kind};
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
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("engine").join("whisper")))
        .unwrap_or_default()
}

/// The catalog's speech-to-text model.
pub fn speech_entry() -> &'static CatalogEntry {
    CATALOG
        .iter()
        .find(|e| e.kind == Kind::Speech)
        .expect("catalog has a speech model")
}

/// The downloaded speech model, if complete (a `.part` doesn't count).
pub fn model_path(paths: &Paths) -> Option<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(p) = std::env::var_os(MODEL_ENV).filter(|v| !v.is_empty())
    {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let e = speech_entry();
    let p = paths.models_dir.join(e.model.file);
    std::fs::metadata(&p)
        .is_ok_and(|m| m.len() == e.model.size)
        .then_some(p)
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
pub struct Status {
    /// whisper-server is in the build layout.
    pub engine: bool,
    /// The speech model is downloaded.
    pub model: bool,
    pub model_id: &'static str,
    pub model_size: u64,
    pub running: bool,
    /// whisper.cpp build Lemon expects ([`PINNED_BUILD`]).
    pub build: &'static str,
}

pub async fn status(paths: &Paths) -> Status {
    let e = speech_entry();
    let running = SERVER.lock().await.as_mut().is_some_and(Server::alive);
    Status {
        engine: engine_dir().join(SERVER_EXE).is_file(),
        model: model_path(paths).is_some(),
        model_id: e.id,
        model_size: e.model.size,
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

async fn start(paths: &Paths, http: &reqwest::Client) -> Result<Server, VoiceError> {
    let dir = engine_dir();
    let exe = dir.join(SERVER_EXE);
    if !exe.is_file() {
        return Err(VoiceError::EngineMissing);
    }
    let model = model_path(paths).ok_or(VoiceError::ModelMissing)?;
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
        .args(["-t", &threads().to_string(), "-ng", "-l", "auto", "-sns"])
        .current_dir(&dir)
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
) -> Result<Transcript, VoiceError> {
    let audio_ctx = audio_ctx.to_string();
    let boundary = format!("lemon{}", uuid::Uuid::new_v4().simple());
    let body = multipart(
        &boundary,
        &[
            ("response_format", "verbose_json"),
            ("language", language),
            ("temperature", "0.0"),
            ("audio_ctx", &audio_ctx),
        ],
        wav,
    );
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
        text: v["text"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        language: v["language"].as_str().unwrap_or("").to_string(),
    })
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

pub async fn transcribe(
    paths: &Paths,
    http: &reqwest::Client,
    wav: &[u8],
    hint: Option<&str>,
) -> Result<Transcript, VoiceError> {
    let info = check_wav(wav).map_err(VoiceError::BadAudio)?;
    let ac = audio_ctx(info.seconds_x10);
    let mut guard = SERVER.lock().await;
    if !guard.as_mut().is_some_and(Server::alive) {
        *guard = None;
        *guard = Some(start(paths, http).await?);
    }
    let server = guard.as_mut().expect("started above");
    let port = server.port;
    let mut t = infer(http, port, wav, "auto", ac).await;
    if let (Ok(first), Some(code)) = (&t, hint)
        && needs_retry(&first.language, Some(code))
    {
        t = infer(http, port, wav, code, ac).await;
    }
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

    #[test]
    fn speech_model_is_pinned() {
        let e = speech_entry();
        assert_eq!(e.model.file, "ggml-large-v3-turbo-q5_0.bin");
        assert_eq!(
            e.url(e.model.file),
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin"
        );
    }
}
