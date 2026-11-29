//! User settings and on-disk locations.

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

const APP_DIR: &str = "LocalAiChat";
/// Env var that overrides every data location (see `Paths::resolve`).
pub const DATA_DIR_ENV: &str = "LOCALAI_DATA_DIR";

/// Filesystem locations used by the app.
#[derive(Clone, Debug)]
pub struct Paths {
    /// `%APPDATA%\LocalAiChat`
    pub data_dir: PathBuf,
    /// `%APPDATA%\LocalAiChat\conversations`
    pub conversations_dir: PathBuf,
    /// `%APPDATA%\LocalAiChat\assistants`
    pub assistants_dir: PathBuf,
    /// `%APPDATA%\LocalAiChat\settings.json`
    pub settings_file: PathBuf,
    /// `%LOCALAPPDATA%\LocalAiChat\webview` (WebView2 cache/profile)
    pub webview_dir: PathBuf,
    /// `Documents\LocalAiChat` (exports)
    pub export_dir: PathBuf,
    /// `%LOCALAPPDATA%\LocalAiChat\models` (downloaded GGUF models; created on first download)
    pub models_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> anyhow::Result<Self> {
        // `LOCALAI_DATA_DIR` keeps everything (data, WebView2 profile, exports) in one
        // folder: for tests, screenshots and portable use.
        if let Some(root) = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
            let root = PathBuf::from(root);
            return Self::build(root.clone(), root.join("local"), root.join("exports"));
        }
        let data_dir = dirs::data_dir().context("no APPDATA dir")?.join(APP_DIR);
        let local_dir = dirs::data_local_dir()
            .context("no LOCALAPPDATA dir")?
            .join(APP_DIR);
        let docs = dirs::document_dir().unwrap_or_else(|| data_dir.clone());
        Self::build(data_dir, local_dir, docs.join(APP_DIR))
    }

    fn build(data_dir: PathBuf, local_dir: PathBuf, export_dir: PathBuf) -> anyhow::Result<Self> {
        let paths = Self {
            conversations_dir: data_dir.join("conversations"),
            assistants_dir: data_dir.join("assistants"),
            settings_file: data_dir.join("settings.json"),
            webview_dir: local_dir.join("webview"),
            models_dir: local_dir.join("models"),
            export_dir,
            data_dir,
        };
        std::fs::create_dir_all(&paths.conversations_dir)?;
        std::fs::create_dir_all(&paths.assistants_dir)?;
        std::fs::create_dir_all(&paths.webview_dir)?;
        Ok(paths)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
    /// «ليموني»: dark base, lemon-lime accent (ui/core/base.css `data-palette`).
    Lemon,
    /// «أزرق ليلي»: dark navy.
    Navy,
    /// «أخضر هادئ»: light sage.
    Sage,
    /// «تباين عالٍ»: black/white/yellow, text at 7:1 or more (WCAG AAA).
    Contrast,
}

/// User-editable settings. Missing fields fall back to defaults, so older
/// settings files keep working when new fields are added.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub ollama_url: String,
    pub system_prompt: String,
    pub temperature: f32,
    /// Context length («ذاكرة المحادثة»). While `num_ctx_auto` is on it holds the
    /// value picked for this PC ([`auto_num_ctx`]), re-picked on every load and save.
    pub num_ctx: u32,
    /// «تلقائي»: pick `num_ctx` from the PC's RAM (default on). A settings file from
    /// before this field counts as auto unless it holds a `num_ctx` other than the old
    /// default 8192 (a value the user chose); a PUT with `num_ctx` alone turns it off.
    pub num_ctx_auto: bool,
    pub theme: Theme,
    pub default_model: Option<String>,
    pub think: bool,
    /// UI language: "ar" or "en". Unknown values become "ar". With no saved
    /// choice (first run) it follows the Windows display language (`Settings::load`).
    pub language: String,
    /// Digits in the Arabic UI: "latn" (123, default) or "arab" (Arabic-Indic ١٢٣).
    /// Unknown values become "latn". The English UI always uses 123.
    pub digits: String,
    /// Check GitHub for a newer release on start and every 6 h (default on).
    pub auto_update: bool,
    /// Stop the local engine after this many minutes without a request, to free
    /// RAM/VRAM (default 10; 0 = never).
    pub idle_unload_minutes: u32,
    /// Local backend: "llama" (the bundled engine, default) or "ollama" (the
    /// user's Ollama). Unknown values become "llama". A 2.x settings file with a
    /// chosen model but no `engine` field is an Ollama user: "ollama" (`load`).
    pub engine: String,
    /// Top-level mode: "local" (on this device, default) or "online" (web tabs).
    pub mode: String,
    /// The first-run screen was shown and closed.
    pub firstrun_done: bool,
    /// «أدوات كيوي»: let the model call the Kiwi tools (file search with InstaFind,
    /// read a found file, amount in words, create a reminder). On by default since 3.x
    /// (owner feedback): every action that changes something still asks on a card.
    pub kiwi_tools: bool,
    /// InstaFind's `bahth.exe`, picked once by the user (used when the Store alias
    /// `instafind.exe` is missing). Empty = not picked; any other file name is cleared.
    pub instafind_path: String,
    /// «التحكم بالملفات»: with `kiwi_tools`, also the PC tools (list, open, copy,
    /// move, rename, delete to the Recycle Bin, launch an app; `tools::pc`) and the
    /// document and writing tools. On by default (looking needs no card, every change
    /// does), except on a fresh install on a PC under 14 GiB of RAM (`first_run`).
    pub kiwi_pc_tools: bool,
    /// Folders `read_file` may read without a card (added with the card's "allow
    /// this folder" or `POST /tools/folders`). At most 20; protected ones are dropped.
    pub kiwi_allowed_folders: Vec<String>,
    /// «التحكم بالشاشة (تجريبي)»: with `kiwi_tools`, also the screen tools (screenshot,
    /// click, type, keys, scroll; `tools::screen`). Off by default.
    pub kiwi_screen_tools: bool,
    /// «ذاكرة ليمون»: facts about the user in memory.json go into the system prompt and the
    /// model may propose `remember`/`forget` (each on a card). On by default, empty (`tools::memory`).
    pub memory_enabled: bool,
    /// «البحث في الإنترنت»: the `web_search`/`fetch_url`/`research` tools (free official APIs
    /// only, `tools::web`). Off by default: it sends the query over the internet.
    pub web_search: bool,
    /// Web sources the user unticked (names from `tools::web::sources`); empty = all on.
    pub web_sources_off: Vec<String>,
    /// Voice chat's speech-to-text model: "auto" (by hardware, `voice::auto_tier`,
    /// default) or a speech catalog id. Unknown values become "auto".
    pub voice_model: String,
    /// «إرسال تلقائي في المحادثة الصوتية»: voice chat sends the recognised text by itself
    /// (after a short chance to cancel). Off by default: the text waits in the composer.
    pub voice_auto_send: bool,
    /// «البرمجة»: with the PC tools, also the coding tools (code_search, apply_patch,
    /// run_powershell, run_code; `tools::code`). Off by default.
    pub kiwi_code_tools: bool,
    /// «تنفيذ بدون سؤال»: run_powershell and run_code skip the card while nothing
    /// untrusted is in the conversation (`tools::code::needs_card`). Off by default.
    pub kiwi_code_no_ask: bool,
    /// Not stored: true while settings.json holds no `language` (the first-run
    /// default is in use). GET /settings reports it so the UI can keep the language
    /// an existing user already had; any save stores `language` and clears it.
    #[serde(skip)]
    pub language_unsaved: bool,
    /// Not stored: true while settings.json holds no `engine` (nothing chosen
    /// yet; see [`Settings::without_bundled_engine`]).
    #[serde(skip)]
    pub engine_unsaved: bool,
}

/// Default system prompts per UI language. A prompt still equal to one of these
/// follows the language when it changes; a custom prompt is never touched.
pub const DEFAULT_PROMPT_AR: &str = "أنت مساعد ذكي ومفيد. أجب دائمًا بنفس لغة المستخدم؛ إذا كتب بالعربية فأجب بعربية فصحى واضحة. ضع أي كود داخل كتل ``` مع اسم اللغة.";
pub const DEFAULT_PROMPT_EN: &str = "You are a helpful, smart assistant. Always reply in the user's language; if they write in English, answer in clear, natural English. Put any code inside ``` blocks with the language name.";

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama_url: "http://127.0.0.1:11434".into(),
            system_prompt: DEFAULT_PROMPT_AR.into(),
            temperature: 0.7,
            num_ctx: 8192,
            num_ctx_auto: true,
            theme: Theme::Dark,
            default_model: None,
            think: false,
            language: "ar".into(),
            digits: "latn".into(),
            auto_update: true,
            idle_unload_minutes: 10,
            engine: "llama".into(),
            mode: "local".into(),
            firstrun_done: false,
            kiwi_tools: true,
            instafind_path: String::new(),
            kiwi_pc_tools: true,
            kiwi_allowed_folders: Vec::new(),
            kiwi_screen_tools: false,
            memory_enabled: true,
            web_search: false,
            web_sources_off: Vec::new(),
            voice_model: "auto".into(),
            voice_auto_send: false,
            kiwi_code_tools: false,
            kiwi_code_no_ask: false,
            language_unsaved: false,
            engine_unsaved: false,
        }
    }
}

/// The context length «تلقائي» picks for a PC with `ram_bytes` of RAM and a discrete
/// GPU with `gpu_vram_mib` (0 = none or unknown), on the catalog's RAM tiers
/// (`engine::catalog::recommend`): under 14 GiB 8192 (the old default for everyone),
/// under 28 GiB 16384, else 32768 (the 26B model's tier context in WP5). Without a
/// discrete GPU at most 16384: WP5 measured 50 s to the first word for an 8k-token
/// prompt on the CPU (Gemma 4 E2B), so a 32k history would be far too slow there.
/// Unknown RAM (0) gives 8192.
///
/// With the Kiwi tools on (`tools`) never less than 16384 unless the PC is small
/// ([`is_small_pc`]): the tool definitions alone take about 3,500 tokens of the prompt.
pub fn auto_num_ctx(ram_bytes: u64, gpu_vram_mib: u64, tools: bool) -> u32 {
    let by_ram = match ram_bytes {
        r if is_small_pc(r) => 8192,
        r if r < 28 * GIB => 16384,
        _ => 32768,
    };
    let ctx = if gpu_vram_mib == 0 {
        by_ram.min(16384)
    } else {
        by_ram
    };
    if tools && !is_small_pc(ram_bytes) {
        ctx.max(16384)
    } else {
        ctx
    }
}

const GIB: u64 = 1024 * 1024 * 1024;

/// Under 14 GiB of RAM (or unknown, 0): «تلقائي» picks 8192 there, too small for the
/// PC tools' definitions, so a fresh install starts with `kiwi_pc_tools` off.
pub fn is_small_pc(ram_bytes: u64) -> bool {
    ram_bytes < 14 * GIB
}

/// Total RAM of this PC in bytes (0 when unknown).
pub fn machine_ram_bytes() -> u64 {
    (crate::system::total_ram_gb() * 1024.0 * 1024.0 * 1024.0) as u64
}

/// "ar" when the Windows display (UI) language is Arabic, otherwise "en".
/// Decides the language only while the user has not saved one (first run).
pub fn system_ui_language() -> &'static str {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // SAFETY: no arguments, no pointers; returns the user's UI LANGID.
        language_for_langid(unsafe { GetUserDefaultUILanguage() })
    }
    #[cfg(not(windows))]
    {
        // Dev builds on Linux/macOS: the usual locale variables.
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty())
            .unwrap_or_default();
        language_for_locale(&locale)
    }
}

/// LANGID → UI language: the primary language (low 10 bits) LANG_ARABIC (0x01)
/// covers every Arabic region (ar-SA 0x0401, ar-EG 0x0C01, ar-IQ 0x0801, …).
#[cfg_attr(not(windows), allow(dead_code))]
fn language_for_langid(langid: u16) -> &'static str {
    if langid & 0x3ff == 0x01 { "ar" } else { "en" }
}

/// POSIX locale ("ar_IQ.UTF-8", "en_US", "C") → UI language.
#[cfg_attr(windows, allow(dead_code))]
fn language_for_locale(locale: &str) -> &'static str {
    let lang = locale.split(['_', '-', '.', '@']).next().unwrap_or("");
    if lang.eq_ignore_ascii_case("ar") {
        "ar"
    } else {
        "en"
    }
}

impl Settings {
    /// Defaults for a user who has not chosen a language yet: the UI language
    /// (and the built-in prompt) follow the Windows display language.
    pub fn first_run() -> Self {
        Self::first_run_for(system_ui_language(), machine_ram_bytes())
    }

    /// `first_run_in` for a PC with `ram_bytes` of RAM: on a small PC ([`is_small_pc`])
    /// «التحكم بالملفات» starts off. Only defaults: a saved `kiwi_pc_tools` always wins.
    fn first_run_for(language: &str, ram_bytes: u64) -> Self {
        Self {
            kiwi_pc_tools: !is_small_pc(ram_bytes),
            ..Self::first_run_in(language)
        }
    }

    fn first_run_in(language: &str) -> Self {
        Self {
            language: language.into(),
            language_unsaved: true,
            engine_unsaved: true,
            ..Self::default()
        }
        .sanitized()
    }

    /// Missing file → `first_run()` defaults (so is a file without a
    /// `language` field: a saved choice always wins). A file that isn't a JSON object is renamed to
    /// `settings.json.corrupt-<unix ms>` and defaults are used. In an object,
    /// only the fields that fail (wrong type, unknown enum value, invalid
    /// `ollama_url`) fall back to their defaults; the original file is copied
    /// to a `.corrupt-<unix ms>` backup first, so nothing is silently lost.
    pub fn load(path: &Path) -> Self {
        // The GPU is not known yet (the probe is slow): the server re-picks once it is.
        Self::load_with(path, Self::first_run()).with_auto_ctx(machine_ram_bytes(), 0)
    }

    /// While `num_ctx_auto` is on, `num_ctx` = [`auto_num_ctx`] for this hardware.
    pub fn with_auto_ctx(mut self, ram_bytes: u64, gpu_vram_mib: u64) -> Self {
        if self.num_ctx_auto {
            self.num_ctx = auto_num_ctx(ram_bytes, gpu_vram_mib, self.kiwi_tools);
        }
        self
    }

    /// `load` with the given defaults (tests pass a fixed first-run language).
    fn load_with(path: &Path, defaults: Self) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return defaults;
        };
        let obj = match serde_json::from_slice::<serde_json::Value>(strip_bom(&bytes)) {
            Ok(serde_json::Value::Object(obj)) => obj,
            Ok(_) | Err(_) => {
                let backup = corrupt_backup_path(path);
                match std::fs::rename(path, &backup) {
                    Ok(()) => eprintln!(
                        "settings: {} is corrupt; moved to {}, using defaults",
                        path.display(),
                        backup.display()
                    ),
                    Err(re) => eprintln!(
                        "settings: {} is corrupt; backup failed ({re}), using defaults",
                        path.display()
                    ),
                }
                return defaults;
            }
        };
        let language_unsaved = !obj.contains_key("language");
        // Before «تلقائي»: a stored context other than the old default was the user's choice.
        let ctx_auto = (!obj.contains_key("num_ctx_auto"))
            .then(|| obj.get("num_ctx").is_none_or(|v| v.as_u64() == Some(8192)));
        // Before 3.0 every model came from Ollama: keep such users on it.
        let obj_has_engine = obj.contains_key("engine");
        let ollama_user = !obj_has_engine
            && obj
                .get("default_model")
                .is_some_and(|m| m.as_str().is_some_and(|s| !s.is_empty()));
        let (mut settings, dropped) = defaults.merged_lenient(obj);
        settings.language_unsaved = language_unsaved;
        settings.engine_unsaved = !obj_has_engine;
        if let Some(auto) = ctx_auto {
            settings.num_ctx_auto = auto;
        }
        if ollama_user {
            settings.engine = "ollama".into();
        }
        if !dropped.is_empty() {
            let backup = corrupt_backup_path(path);
            let _ = std::fs::copy(path, &backup);
            eprintln!(
                "settings: invalid field(s) {dropped:?} reset to defaults; original kept as {}",
                backup.display()
            );
        }
        // Same ranges as a save: an old or hand-edited file may hold e.g.
        // `num_ctx: 0` or a trailing `/` on `ollama_url`.
        settings.sanitized()
    }

    /// `self` with every valid field of `obj` applied; returns the names of the
    /// fields that were ignored because they don't fit (wrong type, bad URL).
    fn merged_lenient(
        &self,
        obj: serde_json::Map<String, serde_json::Value>,
    ) -> (Self, Vec<String>) {
        let mut out = self.clone();
        let mut dropped = Vec::new();
        for (key, value) in obj {
            let mut one = serde_json::Map::new();
            one.insert(key.clone(), value);
            match out.merged(serde_json::Value::Object(one)) {
                Ok(next) if key != "ollama_url" || next.validate().is_ok() => out = next,
                _ => dropped.push(key),
            }
        }
        (out, dropped)
    }

    /// `self` with the top-level fields of `patch` (a JSON object) applied:
    /// fields missing from `patch` keep their current value. Unknown fields are
    /// ignored; a wrongly typed field is an error.
    pub fn merged(&self, patch: serde_json::Value) -> anyhow::Result<Self> {
        let serde_json::Value::Object(patch) = patch else {
            anyhow::bail!("settings must be a JSON object");
        };
        let mut base = serde_json::to_value(self)?;
        if let Some(obj) = base.as_object_mut() {
            obj.extend(patch);
        }
        Ok(serde_json::from_value(base)?)
    }

    /// The portable exe updated in place from 2.x (or copied alone) has no
    /// `engine\` folder: while no backend was ever chosen, use Ollama then
    /// instead of a bundled engine that cannot start. Not saved by itself.
    pub fn without_bundled_engine(mut self, engine_present: bool) -> Self {
        if self.engine_unsaved && !engine_present {
            self.engine = "ollama".into();
        }
        self
    }

    /// `ollama_url` (empty = default) must be an absolute http(s) URL with a host.
    pub fn validate(&self) -> Result<(), &'static str> {
        let url = self.ollama_url.trim();
        if url.is_empty() {
            return Ok(());
        }
        match reqwest::Url::parse(url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => Ok(()),
            _ => Err("ollama_url must be an absolute http(s) URL, e.g. http://127.0.0.1:11434"),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Clamp values into sane ranges.
    pub fn sanitized(mut self) -> Self {
        self.temperature = self.temperature.clamp(0.0, 2.0);
        self.num_ctx = self.num_ctx.clamp(512, 131_072);
        self.idle_unload_minutes = self.idle_unload_minutes.min(24 * 60);
        self.ollama_url = self.ollama_url.trim().trim_end_matches('/').to_string();
        if self.ollama_url.is_empty() {
            self.ollama_url = Settings::default().ollama_url;
        }
        if self.language != "en" {
            self.language = "ar".into();
        }
        if self.digits != "arab" {
            self.digits = "latn".into();
        }
        if self.engine != "ollama" {
            self.engine = "llama".into();
        }
        if self.mode != "online" {
            self.mode = "local".into();
        }
        if !crate::tools::instafind::is_instafind_exe(&self.instafind_path) {
            self.instafind_path.clear();
        }
        let mut seen = std::collections::HashSet::new();
        let rules = crate::tools::pc::safety::Rules::system(&[]);
        self.kiwi_allowed_folders.retain(|f| {
            !crate::tools::is_remote(f)
                && crate::tools::pc::safety::key(f).is_some_and(|k| {
                    !crate::tools::pc::safety::is_drive_root(&k)
                        && !rules.protected(&k)
                        && seen.insert(k)
                })
        });
        self.kiwi_allowed_folders.truncate(20);
        let mut seen_src = std::collections::HashSet::new();
        self.web_sources_off.retain(|n| {
            crate::tools::web::sources::Source::by_name(n).is_some() && seen_src.insert(n.clone())
        });
        if !crate::voice::is_model_setting(&self.voice_model) {
            self.voice_model = "auto".into();
        }
        // Keep the built-in prompt in the UI language; never touch a custom one.
        let (own, other) = if self.language == "en" {
            (DEFAULT_PROMPT_EN, DEFAULT_PROMPT_AR)
        } else {
            (DEFAULT_PROMPT_AR, DEFAULT_PROMPT_EN)
        };
        if self.system_prompt.trim() == other {
            self.system_prompt = own.into();
        }
        self
    }
}

/// `<file>.corrupt-<unix ms>` next to `path`, never an existing file.
fn corrupt_backup_path(path: &Path) -> PathBuf {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    (0u32..)
        .map(|n| {
            let mut name = path.as_os_str().to_owned();
            name.push(if n == 0 {
                format!(".corrupt-{ms}")
            } else {
                format!(".corrupt-{ms}-{n}")
            });
            PathBuf::from(name)
        })
        .find(|p| !p.exists())
        .expect("a free backup name")
}

/// `bytes` without a leading UTF-8 BOM (Notepad and some editors add one; JSON
/// readers would call the file corrupt).
pub fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Write via a temp file + rename so a crash never leaves a half-written file.
/// Each call uses its own temp name, so concurrent writes never collide.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

#[cfg(test)]
mod language_tests {
    use super::*;

    #[test]
    fn a_bom_is_not_corruption() {
        assert_eq!(strip_bom(b"\xEF\xBB\xBF{}"), b"{}");
        assert_eq!(strip_bom(b"{}"), b"{}");
        let dir = std::env::temp_dir().join(format!("lac-bom-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            b"\xEF\xBB\xBF{\"language\":\"en\",\"theme\":\"light\"}",
        )
        .unwrap();
        let s = Settings::load(&file);
        assert_eq!((s.language.as_str(), s.theme), ("en", Theme::Light));
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "no .corrupt backup");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn language_defaults_and_sanitizes() {
        let s: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(s.language, "ar");
        let s: Settings = serde_json::from_str(r#"{"language":"fr"}"#).unwrap();
        assert_eq!(s.sanitized().language, "ar");
    }

    #[test]
    fn digits_default_to_western() {
        let s: Settings = serde_json::from_str(r#"{"language":"ar"}"#).unwrap();
        assert_eq!(s.digits, "latn");
        let s: Settings = serde_json::from_str(r#"{"digits":"arab"}"#).unwrap();
        assert_eq!(s.sanitized().digits, "arab");
        let s: Settings = serde_json::from_str(r#"{"digits":"roman"}"#).unwrap();
        assert_eq!(s.sanitized().digits, "latn");
    }

    #[test]
    fn first_run_follows_windows_language() {
        assert_eq!(language_for_langid(0x0401), "ar"); // ar-SA
        assert_eq!(language_for_langid(0x0801), "ar"); // ar-IQ
        assert_eq!(language_for_langid(0x0C01), "ar"); // ar-EG
        assert_eq!(language_for_langid(0x0409), "en"); // en-US
        assert_eq!(language_for_langid(0x040C), "en"); // fr-FR
        assert_eq!(language_for_langid(0x0429), "en"); // fa-IR: not Arabic
        assert_eq!(language_for_locale("ar_IQ.UTF-8"), "ar");
        assert_eq!(language_for_locale("en_US.UTF-8"), "en");
        assert_eq!(language_for_locale("C"), "en");
        assert_eq!(language_for_locale(""), "en");

        let en = Settings::first_run_in("en");
        assert_eq!(en.language, "en");
        assert_eq!(en.system_prompt, DEFAULT_PROMPT_EN);
        let ar = Settings::first_run_in("ar");
        assert_eq!(ar.language, "ar");
        assert_eq!(ar.system_prompt, DEFAULT_PROMPT_AR);
    }

    #[test]
    fn saved_language_wins_over_windows_language() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        // No file yet: the first-run language, marked as not saved.
        assert!(Settings::load_with(&file, Settings::first_run_in("en")).language_unsaved);
        assert_eq!(
            Settings::load_with(&file, Settings::first_run_in("en")).language,
            "en"
        );
        // A file without a language field (never chosen): still the first-run language.
        std::fs::write(&file, br#"{"theme":"light"}"#).unwrap();
        let s = Settings::load_with(&file, Settings::first_run_in("en"));
        assert_eq!((s.language.as_str(), s.theme), ("en", Theme::Light));
        assert!(s.language_unsaved);
        // Any save stores the language (the flag is never written).
        let merged = s.merged(serde_json::json!({ "think": true })).unwrap();
        assert!(!merged.language_unsaved);
        merged.save(&file).unwrap();
        assert!(!Settings::load_with(&file, Settings::first_run_in("ar")).language_unsaved);
        // A saved choice wins on any Windows language.
        std::fs::write(&file, br#"{"language":"ar"}"#).unwrap();
        assert_eq!(
            Settings::load_with(&file, Settings::first_run_in("en")).language,
            "ar"
        );
        std::fs::write(&file, br#"{"language":"en"}"#).unwrap();
        assert_eq!(
            Settings::load_with(&file, Settings::first_run_in("ar")).language,
            "en"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn engine_and_mode_defaults() {
        let s = Settings::default().sanitized();
        assert_eq!((s.engine.as_str(), s.mode.as_str()), ("llama", "local"));
        assert!(!s.firstrun_done);
        let s: Settings = serde_json::from_str(r#"{"engine":"x","mode":"y"}"#).unwrap();
        let s = s.sanitized();
        assert_eq!((s.engine.as_str(), s.mode.as_str()), ("llama", "local"));
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        // A 2.x Ollama user (a chosen model, no engine field) stays on Ollama.
        std::fs::write(&file, br#"{"language":"ar","default_model":"qwen3:8b"}"#).unwrap();
        assert_eq!(Settings::load(&file).engine, "ollama");
        std::fs::write(&file, br#"{"language":"ar","default_model":null}"#).unwrap();
        assert_eq!(Settings::load(&file).engine, "llama");
        std::fs::write(&file, br#"{"default_model":"m.gguf","engine":"llama"}"#).unwrap();
        assert_eq!(Settings::load(&file).engine, "llama");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_bundled_engine_means_ollama_until_chosen() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        // First run of a lone exe, and a 2.x file without a chosen model.
        let fresh = Settings::load_with(&file, Settings::first_run_in("ar"));
        assert_eq!(fresh.clone().without_bundled_engine(false).engine, "ollama");
        assert_eq!(fresh.without_bundled_engine(true).engine, "llama");
        std::fs::write(&file, br#"{"language":"ar","default_model":null}"#).unwrap();
        let old = Settings::load(&file);
        assert_eq!(old.clone().without_bundled_engine(false).engine, "ollama");
        assert_eq!(old.without_bundled_engine(true).engine, "llama");
        // A stored choice is kept, engine or not.
        std::fs::write(&file, br#"{"language":"ar","engine":"llama"}"#).unwrap();
        let chosen = Settings::load(&file);
        assert_eq!(chosen.without_bundled_engine(false).engine, "llama");
        // Any save stores the engine, so the flag does not survive a merge.
        let m = Settings::load(&file).merged(serde_json::json!({})).unwrap();
        assert!(!m.engine_unsaved);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn loaded_settings_are_sanitized() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        // Values an older version (or a hand edit) may have stored.
        std::fs::write(
            &file,
            br#"{"language":"ar","num_ctx":0,"temperature":9,"ollama_url":"http://127.0.0.1:11434/","idle_unload_minutes":99999,"engine":"OLLAMA","mode":"x"}"#,
        )
        .unwrap();
        let s = Settings::load(&file);
        assert_eq!(s.num_ctx, 512);
        assert_eq!(s.temperature, 2.0);
        assert_eq!(s.ollama_url, "http://127.0.0.1:11434");
        assert_eq!(s.idle_unload_minutes, 24 * 60);
        assert_eq!((s.engine.as_str(), s.mode.as_str()), ("llama", "local"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_prompt_follows_language_custom_kept() {
        let s = Settings {
            language: "en".into(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.system_prompt, DEFAULT_PROMPT_EN);
        let s = Settings {
            language: "ar".into(),
            ..s
        }
        .sanitized();
        assert_eq!(s.system_prompt, DEFAULT_PROMPT_AR);
        let s = Settings {
            language: "en".into(),
            system_prompt: "custom".into(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.system_prompt, "custom");
    }

    #[test]
    fn partial_merge_keeps_other_fields() {
        let cur = Settings {
            temperature: 1.2,
            theme: Theme::Light,
            default_model: Some("m".into()),
            ..Default::default()
        };
        let s = cur.merged(serde_json::json!({ "think": true })).unwrap();
        assert!(s.think);
        assert_eq!(s.temperature, 1.2);
        assert_eq!(s.theme, Theme::Light);
        assert_eq!(s.default_model.as_deref(), Some("m"));
        // Explicit null clears an optional field; a full body replaces everything.
        let s = cur
            .merged(serde_json::json!({ "default_model": null }))
            .unwrap();
        assert_eq!(s.default_model, None);
        let full = serde_json::to_value(Settings::default()).unwrap();
        let s = cur.merged(full).unwrap();
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::to_value(Settings::default()).unwrap()
        );
        assert!(
            cur.merged(serde_json::json!({ "temperature": "hot" }))
                .is_err()
        );
        assert!(cur.merged(serde_json::json!([1])).is_err());
    }

    #[test]
    fn ollama_url_validation() {
        let with = |u: &str| Settings {
            ollama_url: u.into(),
            ..Default::default()
        };
        assert!(with("http://127.0.0.1:11434").validate().is_ok());
        assert!(with("https://ollama.example.com/").validate().is_ok());
        assert!(with("").validate().is_ok());
        assert!(with("127.0.0.1:11434").validate().is_err());
        assert!(with("ftp://host").validate().is_err());
        assert!(with("http://").validate().is_err());
        assert!(with("not a url").validate().is_err());
    }

    #[test]
    fn one_bad_field_keeps_the_others() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            br#"{"language":"en","temperature":"hot","theme":"auto","ollama_url":"localhost:11434","default_model":"m"}"#,
        )
        .unwrap();
        let s = Settings::load(&file);
        assert_eq!(s.language, "en");
        assert_eq!(s.default_model.as_deref(), Some("m"));
        assert_eq!(s.temperature, Settings::default().temperature);
        assert_eq!(s.theme, Settings::default().theme);
        assert_eq!(s.ollama_url, Settings::default().ollama_url);
        assert!(file.exists(), "original stays in place");
        let backups = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(backups, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn context_auto_by_ram() {
        const GPU: u64 = 8 * 1024; // MiB
        assert_eq!(auto_num_ctx(0, GPU, false), 8192);
        assert_eq!(auto_num_ctx(4 * GIB, GPU, false), 8192);
        assert_eq!(auto_num_ctx(8 * GIB - 300_000_000, GPU, false), 8192);
        assert_eq!(auto_num_ctx(15_900_000_000, GPU, false), 16384);
        assert_eq!(auto_num_ctx(16 * GIB, GPU, false), 16384);
        assert_eq!(auto_num_ctx(32 * GIB - 400_000_000, GPU, false), 32768);
        assert_eq!(auto_num_ctx(64 * GIB, GPU, false), 32768);
        // CPU only: never more than 16384.
        assert_eq!(auto_num_ctx(64 * GIB, 0, false), 16384);
        assert_eq!(auto_num_ctx(16 * GIB, 0, false), 16384);
        assert_eq!(auto_num_ctx(8 * GIB, 0, false), 8192);
        let s = Settings::default();
        assert!(s.num_ctx_auto);
        assert_eq!(s.clone().with_auto_ctx(16 * GIB, GPU).num_ctx, 16384);
        let manual = Settings {
            num_ctx_auto: false,
            num_ctx: 4096,
            ..s
        };
        assert_eq!(manual.with_auto_ctx(64 * GIB, GPU).num_ctx, 4096);
    }

    #[test]
    fn context_auto_with_tools_is_at_least_16k() {
        // Kiwi tools on: never below 16384 from 14 GiB up, on any GPU or none.
        for ram in [14 * GIB, 15_900_000_000, 16 * GIB, 32 * GIB, 64 * GIB] {
            for vram in [0, 4 * 1024, 8 * 1024] {
                assert!(auto_num_ctx(ram, vram, true) >= 16384, "{ram} {vram}");
            }
        }
        // A small (or unknown) PC keeps 8192 either way.
        for ram in [0, 4 * GIB, 8 * GIB, 14 * GIB - 1] {
            assert_eq!(auto_num_ctx(ram, 8 * 1024, true), 8192);
        }
        assert_eq!(auto_num_ctx(64 * GIB, 8 * 1024, true), 32768);
        // `with_auto_ctx` follows the setting.
        let s = Settings::default();
        assert!(s.kiwi_tools);
        assert_eq!(s.clone().with_auto_ctx(16 * GIB, 0).num_ctx, 16384);
        let off = Settings {
            kiwi_tools: false,
            ..s
        };
        assert_eq!(off.with_auto_ctx(16 * GIB, 0).num_ctx, 16384);
    }

    #[test]
    fn small_pc_starts_without_pc_tools() {
        // Fresh install under 14 GiB (or unknown RAM): «التحكم بالملفات» off, the rest as usual.
        for ram in [0, 8 * GIB, 14 * GIB - 1] {
            let s = Settings::first_run_for("ar", ram);
            assert!(s.kiwi_tools && !s.kiwi_pc_tools, "{ram}");
            assert!(s.num_ctx_auto && s.memory_enabled);
        }
        for ram in [14 * GIB, 16 * GIB, 64 * GIB] {
            assert!(Settings::first_run_for("ar", ram).kiwi_pc_tools, "{ram}");
        }
        // A saved choice wins on a small PC: the defaults only fill missing fields.
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let small = || Settings::load_with(&file, Settings::first_run_for("ar", 8 * GIB));
        std::fs::write(&file, br#"{"language":"ar","kiwi_pc_tools":true}"#).unwrap();
        assert!(small().kiwi_pc_tools);
        std::fs::write(&file, br#"{"language":"ar"}"#).unwrap();
        assert!(!small().kiwi_pc_tools);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fresh_install_defaults() {
        let s = Settings::first_run_in("ar");
        assert!(s.num_ctx_auto);
        assert!(s.kiwi_tools && s.kiwi_pc_tools, "safe Kiwi tools on");
        assert!(s.memory_enabled);
        assert_eq!(s.voice_model, "auto");
        // Off until the user turns them on: screen control, coding/PowerShell, no-ask, internet.
        assert!(!s.kiwi_screen_tools && !s.kiwi_code_tools && !s.kiwi_code_no_ask);
        assert!(!s.web_search);
        assert_eq!(s.theme, Theme::Dark);
    }

    #[test]
    fn existing_files_keep_their_values() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let load = || Settings::load_with(&file, Settings::first_run_in("ar"));
        // A full file written by an older version: its switches stay as saved.
        std::fs::write(
            &file,
            br#"{"language":"ar","num_ctx":4096,"theme":"light","kiwi_tools":false,"kiwi_pc_tools":false,"memory_enabled":false,"system_prompt":"custom"}"#,
        )
        .unwrap();
        let s = load();
        assert!(!s.kiwi_tools && !s.kiwi_pc_tools && !s.memory_enabled);
        assert_eq!(
            (s.theme, s.system_prompt.as_str()),
            (Theme::Light, "custom")
        );
        // A context the user chose stays manual and is never re-picked.
        assert!(!s.num_ctx_auto);
        assert_eq!(s.with_auto_ctx(64 << 30, 8192).num_ctx, 4096);
        // The old default 8192 (never chosen) and a missing value become «تلقائي».
        std::fs::write(&file, br#"{"language":"ar","num_ctx":8192}"#).unwrap();
        assert!(load().num_ctx_auto);
        std::fs::write(&file, br#"{"language":"ar"}"#).unwrap();
        assert!(load().num_ctx_auto);
        // Once stored, the flag wins either way.
        std::fs::write(&file, br#"{"num_ctx":8192,"num_ctx_auto":false}"#).unwrap();
        assert!(!load().num_ctx_auto);
        std::fs::write(&file, br#"{"num_ctx":4096,"num_ctx_auto":true}"#).unwrap();
        assert_eq!(load().with_auto_ctx(16 << 30, 8192).num_ctx, 16384);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn named_themes_round_trip() {
        for (name, theme) in [
            ("lemon", Theme::Lemon),
            ("navy", Theme::Navy),
            ("sage", Theme::Sage),
            ("contrast", Theme::Contrast),
            ("system", Theme::System),
        ] {
            let s: Settings = serde_json::from_value(serde_json::json!({ "theme": name })).unwrap();
            assert_eq!(s.theme, theme);
            assert_eq!(serde_json::to_value(s.theme).unwrap(), name);
        }
        // An unknown theme falls back to the default and keeps the other fields.
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, br#"{"language":"en","theme":"purple"}"#).unwrap();
        let s = Settings::load(&file);
        assert_eq!((s.theme, s.language.as_str()), (Theme::Dark, "en"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_settings_are_backed_up() {
        let dir = std::env::temp_dir().join(format!("lac-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, b"{ not json").unwrap();
        let s = Settings::load(&file);
        assert_eq!(s.ollama_url, Settings::default().ollama_url);
        assert!(!file.exists());
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.corrupt-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(backups[0].path()).unwrap(), b"{ not json");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
