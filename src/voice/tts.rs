//! Read-aloud, text-to-speech half: Meta's MMS Arabic voice (VITS) with ONNX Runtime,
//! on the CPU, inside Lemon (no sidecar: the voice is small and fast, and ONNX Runtime
//! takes the text as numbers, so no command line or code page is involved).
//!
//! - ONNX Runtime is `<exe dir>\engine\tts\onnxruntime.dll` (pinned in
//!   `engine/TTS_PIN.toml`, fetched at BUILD time by `tools/fetch_tts.py`), loaded
//!   by full path on the first use; never downloaded at run time. Debug builds may
//!   point elsewhere with `LEMON_TTS_DIR` and at another model with `LEMON_TTS_MODEL`.
//! - The voice is [`VOICE`] ([`MODEL_ID`]), Meta's MMS Arabic voice, licensed
//!   CC-BY-NC-4.0. Lemon 3.1-3.3 offered it in the catalog; it is withdrawn now
//!   (non-commercial licence; council verdict 2026-11-28 "Windows voices first, MMS
//!   no"), so it is no longer offered or downloaded and read-aloud uses the Windows
//!   voices. A copy the user already downloaded keeps working while its engine is
//!   there: `/voice/status` lists the voice only then. It reads plain Arabic letters (no diacritics,
//!   no phonemizer); digits become Arabic words first (tafqit); everything else
//!   (Latin letters, symbols) is skipped. English stays with the Windows voices.
//! - The session stays loaded for [`IDLE`] after the last use (about 150 MB of RAM).

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;

use crate::config::Paths;
use crate::engine::catalog::{CatalogEntry, CatalogFile, Kind, Text};

/// ONNX Runtime version in `engine/TTS_PIN.toml` (keep in step).
pub const PINNED_ORT: &str = "1.28.2";
pub const ORT_DLL: &str = "onnxruntime.dll";
pub const MODEL_ID: &str = "mms-tts-ara";
/// Debug builds only: use this folder instead of `<exe dir>\engine\tts`.
pub const DIR_ENV: &str = "LEMON_TTS_DIR";
/// Debug builds only: use this model file.
pub const MODEL_ENV: &str = "LEMON_TTS_MODEL";
/// The voice's sample rate.
pub const RATE: u32 = 16_000;
/// Longest text accepted by one request (the UI sends a sentence or two at a time).
pub const MAX_CHARS: usize = 4000;
/// Longest piece given to the model at once (its attention grows with the square).
const PIECE_CHARS: usize = 300;
/// Quiet between pieces.
const GAP_MS: u32 = 250;
/// Quiet before the first piece.
const LEAD_MS: u32 = 200;
const IDLE: Duration = Duration::from_secs(5 * 60);

#[derive(Debug)]
pub enum TtsError {
    EngineMissing,
    ModelMissing,
    /// Nothing the voice can read (no Arabic letters or digits).
    Empty,
    Failed(String),
}

impl TtsError {
    pub fn code(&self) -> &'static str {
        match self {
            TtsError::EngineMissing => "tts_engine_missing",
            TtsError::ModelMissing => "tts_model_missing",
            TtsError::Empty => "tts_empty",
            TtsError::Failed(_) => "tts_failed",
        }
    }
}

impl std::fmt::Display for TtsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TtsError::EngineMissing => write!(f, "the read-aloud engine is not installed"),
            TtsError::ModelMissing => write!(f, "the Arabic voice is not downloaded"),
            TtsError::Empty => write!(f, "nothing to read in Arabic"),
            TtsError::Failed(m) => write!(f, "read-aloud failed: {m}"),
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
    // `<exe dir>\engine\tts`, or where the portable build downloaded it.
    crate::engine::extras::dir(crate::engine::extras::Extra::Tts)
}

/// The withdrawn MMS voice (see the module docs): not in `catalog::CATALOG`, so it is never
/// listed or downloaded; kept to find and check a copy that is already on disk. ONNX
/// export by Xenova (Transformers.js) of facebook/mms-tts-ara, from the repo's `onnx/`.
pub const VOICE: CatalogEntry = CatalogEntry {
    id: MODEL_ID,
    name: "Arabic voice (MMS)",
    kind: Kind::Tts,
    repo: "Xenova/mms-tts-ara",
    revision: "e9dd80f91dcc6fb96b590806bb15421ec6d381c4",
    model: CatalogFile {
        file: "model.onnx",
        size: 114_259_574,
        sha256: "2013fb0953a5689568b2abc1c2596ec1711c938d5ddbeabc73e2a41fc8efa08e",
    },
    mmproj: None,
    params: "36M",
    moe: false,
    thinking: false,
    ctx: 0,
    starter: false,
    tools: false,
    arabic: "ok",
    licence: "CC-BY-NC-4.0",
    licence_url: "https://creativecommons.org/licenses/by-nc/4.0/",
    desc: Text {
        ar: "صوت عربي لقراءة الردود بصوت عالٍ (يعمل على المعالج، بلا إنترنت). لا يصلح للمحادثة.",
        en: "An Arabic voice that reads replies aloud (runs on the CPU, offline). Not for chat.",
    },
};

pub fn entry() -> &'static CatalogEntry {
    &VOICE
}

/// The downloaded voice (or the debug override).
pub fn model_path(paths: &Paths) -> Option<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(p) = std::env::var_os(MODEL_ENV).filter(|v| !v.is_empty())
    {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    super::entry_path(paths, entry())
}

#[derive(Serialize)]
pub struct Status {
    /// onnxruntime.dll is in the build layout (or was downloaded).
    pub engine: bool,
    /// Bytes to download for the engine (portable build, engine missing), else null.
    pub engine_download: Option<u64>,
    /// The voice is downloaded.
    pub model: bool,
    pub model_id: &'static str,
    pub model_size: u64,
    /// The ONNX Runtime version Lemon expects ([`PINNED_ORT`]).
    pub build: &'static str,
}

pub fn status(paths: &Paths) -> Status {
    let e = entry();
    Status {
        engine: engine_dir().join(ORT_DLL).is_file(),
        engine_download: crate::engine::extras::download_size(crate::engine::extras::Extra::Tts),
        model: model_path(paths).is_some(),
        model_id: e.id,
        model_size: e.model.size,
        build: PINNED_ORT,
    }
}

// ---------- text ----------

/// The model's letters and their ids (`vocab.json` of facebook/mms-tts-ara). Id 0
/// (alef) is also the blank put between letters.
const VOCAB: &[(char, i64)] = &[
    (' ', 25),
    ('_', 37),
    ('ء', 26),
    ('آ', 27),
    ('أ', 20),
    ('ؤ', 35),
    ('إ', 4),
    ('ئ', 38),
    ('ا', 0),
    ('ب', 28),
    ('ة', 7),
    ('ت', 12),
    ('ث', 19),
    ('ج', 13),
    ('ح', 23),
    ('خ', 11),
    ('د', 16),
    ('ذ', 6),
    ('ر', 9),
    ('ز', 34),
    ('س', 8),
    ('ش', 32),
    ('ص', 18),
    ('ض', 22),
    ('ط', 10),
    ('ظ', 14),
    ('ع', 3),
    ('غ', 5),
    ('ف', 36),
    ('ق', 33),
    ('ك', 2),
    ('ل', 31),
    ('م', 30),
    ('ن', 1),
    ('ه', 24),
    ('و', 29),
    ('ى', 21),
    ('ي', 15),
    ('–', 17),
];

fn letter_id(c: char) -> Option<i64> {
    VOCAB.iter().find(|&&(v, _)| v == c).map(|&(_, id)| id)
}

/// A digit (ASCII, Arabic-Indic or Persian) as 0-9.
fn digit(c: char) -> Option<u32> {
    match c {
        '0'..='9' => c.to_digit(10),
        '٠'..='٩' => Some(c as u32 - '٠' as u32),
        '۰'..='۹' => Some(c as u32 - '۰' as u32),
        _ => None,
    }
}

/// Numbers as Arabic words (tafqit), Persian letter forms as Arabic ones, and
/// anything the voice can't read as a space (pure).
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if digit(c).is_some() {
            let mut num = String::new();
            num.push(char::from_digit(digit(c).unwrap_or(0), 10).unwrap_or('0'));
            while let Some(d) = chars.peek().and_then(|&n| digit(n)) {
                num.push(char::from_digit(d, 10).unwrap_or('0'));
                chars.next();
            }
            let words =
                tafqit::tafqit(&num, "none", &tafqit::Opts::default()).unwrap_or_else(|_| {
                    num.chars()
                        .filter_map(digit_word)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            out.push(' ');
            out.push_str(&words);
            out.push(' ');
            continue;
        }
        let c = match c {
            'ی' | 'ې' | 'ۍ' => 'ي',
            'ک' => 'ك',
            'ہ' | 'ە' | 'ۀ' => 'ه',
            'ٱ' => 'ا',
            other => other,
        };
        // Diacritics (tashkeel, U+064B..U+065F, U+0670) and tatweel: dropped, not a space.
        if matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}') {
            continue;
        }
        out.push(if letter_id(c).is_some() && c != '_' && c != '–' {
            c
        } else {
            ' '
        });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn digit_word(d: char) -> Option<&'static str> {
    const W: [&str; 10] = [
        "صفر",
        "واحد",
        "اثنان",
        "ثلاثة",
        "أربعة",
        "خمسة",
        "ستة",
        "سبعة",
        "ثمانية",
        "تسعة",
    ];
    d.to_digit(10).map(|i| W[i as usize])
}

/// Model input for normalized text: the letters' ids with a blank (0) between them
/// and at both ends, as the model's tokenizer does (`add_blank`; pure).
pub fn token_ids(normalized: &str) -> Vec<i64> {
    let mut ids = vec![0];
    for c in normalized.chars() {
        if let Some(id) = letter_id(c) {
            ids.push(id);
            ids.push(0);
        }
    }
    ids
}

/// Sentences of at most [`PIECE_CHARS`] characters: cut after . ! ? ؟ ، ؛ : and line
/// breaks, and a long sentence at a space (pure).
pub fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        let s = cur.trim();
        if !s.is_empty() {
            out.push(s.to_string());
        }
        cur.clear();
    };
    for c in text.chars() {
        cur.push(c);
        if matches!(
            c,
            '.' | '!' | '?' | '؟' | '،' | '؛' | ':' | '\n' | ',' | ';'
        ) || (cur.chars().count() >= PIECE_CHARS && c.is_whitespace())
        {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

// ---------- the model ----------

struct Loaded {
    session: Session,
    model: PathBuf,
    last: Instant,
}

static LOADED: LazyLock<Mutex<Option<Loaded>>> = LazyLock::new(|| Mutex::new(None));
/// ONNX Runtime is loaded once per process; the environment lives as long.
static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
static WATCHER: Once = Once::new();

fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8))
}

fn runtime() -> Result<&'static ort::environment::Environment, TtsError> {
    let dll = engine_dir().join(ORT_DLL);
    if ENV.get().is_none() && !dll.is_file() {
        return Err(TtsError::EngineMissing);
    }
    ENV.get_or_init(|| {
        ort::init_from(&dll)
            .map_err(|e| e.to_string())?
            .with_name("lemon-tts")
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| TtsError::Failed(format!("ONNX Runtime: {e}")))
}

fn load(env: &ort::environment::Environment, model: &PathBuf) -> Result<Session, TtsError> {
    let fail = |e: String| TtsError::Failed(format!("load {}: {e}", model.display()));
    Session::builder(env)
        .map_err(|e| fail(e.to_string()))?
        .with_intra_threads(threads())
        .map_err(|e| fail(e.to_string()))?
        .commit_from_file(model)
        .map_err(|e| fail(e.to_string()))
}

fn infer(session: &mut Session, ids: Vec<i64>) -> Result<Vec<f32>, TtsError> {
    let fail = |e: ort::Error| TtsError::Failed(e.to_string());
    let n = ids.len();
    let input = Tensor::from_array(([1usize, n], ids)).map_err(fail)?;
    let mask = Tensor::from_array(([1usize, n], vec![1i64; n])).map_err(fail)?;
    let out = session
        .run(ort::inputs!["input_ids" => input, "attention_mask" => mask])
        .map_err(fail)?;
    let (_, wave) = out["waveform"].try_extract_tensor::<f32>().map_err(fail)?;
    Ok(wave.to_vec())
}

/// 16-bit PCM mono WAV.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

fn synthesize(model: PathBuf, text: String) -> Result<Vec<u8>, TtsError> {
    let parts: Vec<Vec<i64>> = pieces(&text)
        .iter()
        .map(|p| normalize(p))
        .filter(|p| !p.is_empty())
        .map(|p| token_ids(&p))
        .collect();
    if parts.is_empty() {
        return Err(TtsError::Empty);
    }
    let env = runtime()?;
    let mut guard = LOADED.lock().unwrap_or_else(|p| p.into_inner());
    if guard.as_ref().is_some_and(|l| l.model != model) {
        *guard = None;
    }
    if guard.is_none() {
        *guard = Some(Loaded {
            session: load(env, &model)?,
            model,
            last: Instant::now(),
        });
    }
    let loaded = guard.as_mut().expect("loaded above");
    let gap = vec![0f32; (RATE * GAP_MS / 1000) as usize];
    // A little quiet first: players (and whisper) clip the first syllable otherwise.
    let mut samples = vec![0f32; (RATE * LEAD_MS / 1000) as usize];
    for (i, ids) in parts.into_iter().enumerate() {
        if i > 0 {
            samples.extend_from_slice(&gap);
        }
        samples.extend_from_slice(trim_silence(&infer(&mut loaded.session, ids)?));
    }
    loaded.last = Instant::now();
    Ok(wav(&samples, RATE))
}

/// The voice pads each sentence with its own silence (~1 s); keep only a short
/// edge so sentences join with just `GAP_MS` between them.
fn trim_silence(s: &[f32]) -> &[f32] {
    const LEVEL: f32 = 0.01;
    let pad = (RATE * 40 / 1000) as usize;
    let Some(first) = s.iter().position(|x| x.abs() > LEVEL) else {
        return &[];
    };
    let last = s.iter().rposition(|x| x.abs() > LEVEL).unwrap_or(first);
    &s[first.saturating_sub(pad)..(last + 1 + pad).min(s.len())]
}

/// `text` (Arabic) as a 16 kHz WAV. Loads the voice on the first call.
pub async fn speak(paths: &Paths, text: &str) -> Result<Vec<u8>, TtsError> {
    let model = model_path(paths).ok_or(TtsError::ModelMissing)?;
    let text = text.chars().take(MAX_CHARS).collect::<String>();
    WATCHER.call_once(|| {
        tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let mut g = LOADED.lock().unwrap_or_else(|p| p.into_inner());
                if g.as_ref().is_some_and(|l| l.last.elapsed() > IDLE) {
                    *g = None;
                }
            }
        });
    });
    tokio::task::spawn_blocking(move || synthesize(model, text))
        .await
        .map_err(|e| TtsError::Failed(e.to_string()))?
}

/// Unload the voice (before its file is deleted).
pub fn stop() {
    *LOADED.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_trimmed_to_a_short_edge() {
        let pad = (RATE * 40 / 1000) as usize;
        let mut s = vec![0f32; 16000];
        s.extend([0.5f32; 100]);
        s.extend(vec![0f32; 16000]);
        assert_eq!(trim_silence(&s).len(), 100 + 2 * pad);
        assert!(trim_silence(&[0.0; 50]).is_empty());
    }

    #[test]
    fn text_normalizes() {
        assert_eq!(normalize("مرحبًا، كيف حالك؟"), "مرحبا كيف حالك");
        assert_eq!(normalize("**Python** و`code`"), "و");
        assert_eq!(normalize("لديك 3 خيارات"), "لديك ثلاثة خيارات");
        assert_eq!(
            normalize("عام ٢٠٢٦"),
            format!(
                "عام {}",
                normalize(&tafqit::tafqit("2026", "none", &tafqit::Opts::default()).unwrap())
            )
        );
        assert_eq!(normalize("کتاب ی"), "كتاب ي");
        assert_eq!(normalize("hello"), "");
    }

    #[test]
    fn ids_have_blanks() {
        assert_eq!(token_ids("ب ت"), vec![0, 28, 0, 25, 0, 12, 0]);
        assert_eq!(token_ids(""), vec![0]);
        assert_eq!(VOCAB.len(), 39);
        let mut ids: Vec<i64> = VOCAB.iter().map(|v| v.1).collect();
        ids.sort();
        assert_eq!(ids, (0..39).collect::<Vec<_>>());
    }

    #[test]
    fn text_splits() {
        assert_eq!(pieces("أهلا. كيف حالك؟ بخير"), ["أهلا.", "كيف حالك؟", "بخير"]);
        let long = "كلمة ".repeat(200);
        assert!(
            pieces(&long)
                .iter()
                .all(|p| p.chars().count() <= PIECE_CHARS + 5)
        );
        assert!(pieces("  ").is_empty());
    }

    #[test]
    fn wav_header() {
        let w = wav(&[0.0, 1.0, -1.0], RATE);
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(
            super::super::check_wav(&wav(&vec![0.0; 16_000], RATE))
                .unwrap()
                .seconds_x10,
            10
        );
    }

    /// `engine/TTS_PIN.toml` names this ONNX Runtime and ships only the DLL.
    #[test]
    fn pin_matches() {
        let pin = include_str!("../../engine/TTS_PIN.toml");
        assert!(pin.contains(&format!("onnxruntime = \"{PINNED_ORT}\"")));
        let arches: Vec<&str> = pin.split("[arch.").skip(1).collect();
        assert_eq!(arches.len(), 2);
        for a in arches {
            let url = a.lines().find_map(|l| l.strip_prefix("url = \"")).unwrap();
            assert!(url.starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/"));
            let sha = a
                .lines()
                .find_map(|l| l.strip_prefix("sha256 = \""))
                .unwrap();
            assert_eq!(sha.trim_end_matches('"').len(), 64);
            assert!(a.contains(&format!("ship = [\"{ORT_DLL}\"]")));
        }
        assert_eq!(entry().id, MODEL_ID);
        // Withdrawn: never offered or downloaded again.
        assert!(crate::engine::catalog::by_id(MODEL_ID).is_none());
        assert_eq!(
            VOICE.url(VOICE.model.file),
            "https://huggingface.co/Xenova/mms-tts-ara/resolve/e9dd80f91dcc6fb96b590806bb15421ec6d381c4/onnx/model.onnx"
        );
    }
}
