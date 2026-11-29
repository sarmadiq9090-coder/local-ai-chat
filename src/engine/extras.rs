//! The optional engines next to llama.cpp: speech-to-text (`engine\whisper\`,
//! `crate::voice`), image generation (`engine\sd\`, `crate::imagegen`) and the
//! read-aloud ONNX Runtime (`engine\tts\`, `crate::voice::tts`).
//!
//! The Store package ships them. The GitHub release carries only the exe (and the
//! updater swaps only the exe), so the portable build fetches an engine the first
//! time its feature needs it, inside that feature's model download
//! (`POST /downloads`, [`super::downloads`]): same rules as llama's first-run
//! install ([`super::install`]): the pin is embedded at build time, every URL must
//! be that project's release asset, size + SHA-256 are checked, only the flat
//! names in `ship` are extracted (staging folder, then moved in with the marker
//! file last). It lands in `<exe dir>\engine\<name>\` when the exe folder is
//! writable, else in `<local data>\engine\<name>\`; [`dir`] looks in both.

use std::path::PathBuf;

use super::catalog::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    Whisper,
    Sd,
    Tts,
}

impl Extra {
    pub const ALL: [Extra; 3] = [Extra::Whisper, Extra::Sd, Extra::Tts];

    /// The folder under `engine\`.
    pub fn sub(self) -> &'static str {
        match self {
            Extra::Whisper => "whisper",
            Extra::Sd => "sd",
            Extra::Tts => "tts",
        }
    }

    /// The file whose presence means the engine is installed (moved in last).
    pub fn marker(self) -> &'static str {
        match self {
            Extra::Whisper => crate::voice::SERVER_EXE,
            Extra::Sd => crate::imagegen::CLI_EXE,
            Extra::Tts => crate::voice::tts::ORT_DLL,
        }
    }

    /// The engine a catalog model of `kind` runs on.
    pub fn for_kind(kind: Kind) -> Option<Extra> {
        match kind {
            Kind::Speech => Some(Extra::Whisper),
            Kind::Image => Some(Extra::Sd),
            Kind::Tts => Some(Extra::Tts),
            // Asr/Ocr run in llama-server, which every build has.
            Kind::Chat | Kind::Embed | Kind::Asr | Kind::Ocr => None,
        }
    }
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
        .unwrap_or_default()
}

/// `%LOCALAPPDATA%\LocalAiChat` (the models folder's parent), as llama's fallback.
fn local_dir() -> Option<PathBuf> {
    crate::config::Paths::resolve()
        .ok()?
        .models_dir
        .parent()
        .map(PathBuf::from)
}

/// Where engine `e` is: `<exe dir>\engine\<sub>` (shipped, or installed there), else
/// `<local>\engine\<sub>` when a download put it there, else the exe one (missing).
pub fn dir(e: Extra) -> PathBuf {
    let exe = exe_dir().join("engine").join(e.sub());
    if exe.join(e.marker()).is_file() {
        return exe;
    }
    local_dir()
        .map(|l| l.join("engine").join(e.sub()))
        .filter(|d| d.join(e.marker()).is_file())
        .unwrap_or(exe)
}

/// Bytes to download for engine `e`: None when it is there, has no pin for this
/// arch (image generation on arm64), or this is the Store build (it ships them).
pub fn download_size(e: Extra) -> Option<u64> {
    #[cfg(not(feature = "store"))]
    {
        if dir(e).join(e.marker()).is_file() {
            return None;
        }
        runtime::pin(e).map(|p| p.size)
    }
    #[cfg(feature = "store")]
    {
        let _ = e;
        None
    }
}

#[cfg(not(feature = "store"))]
pub use runtime::target;

#[cfg(not(feature = "store"))]
mod runtime {
    use std::path::Path;
    use std::sync::LazyLock;

    use super::super::downloads::{Target, Unpack};
    use super::super::install::{self, ArchPin};
    use super::*;
    use crate::config::Paths;

    pub const WHISPER_PIN: &str = include_str!("../../engine/WHISPER_PIN.toml");
    pub const SD_PIN: &str = include_str!("../../engine/SD_PIN.toml");
    pub const TTS_PIN: &str = include_str!("../../engine/TTS_PIN.toml");

    pub fn pin_text(e: Extra) -> &'static str {
        match e {
            Extra::Whisper => WHISPER_PIN,
            Extra::Sd => SD_PIN,
            Extra::Tts => TTS_PIN,
        }
    }

    /// Every pinned URL of `e` must be a release asset of its project.
    pub fn url_prefix(e: Extra) -> &'static str {
        match e {
            Extra::Whisper => "https://github.com/ggml-org/whisper.cpp/releases/download/",
            Extra::Sd => "https://github.com/leejet/stable-diffusion.cpp/releases/download/",
            Extra::Tts => "https://github.com/k2-fsa/sherpa-onnx/releases/download/",
        }
    }

    pub fn arch() -> &'static str {
        if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        }
    }

    /// The pins of this exe's arch, parsed once (in [`Extra::ALL`] order).
    static PINS: LazyLock<Vec<Option<ArchPin>>> = LazyLock::new(|| {
        Extra::ALL
            .iter()
            .map(|&e| {
                let pin = install::parse_pin_for(pin_text(e), url_prefix(e), e.marker())
                    .inspect_err(|err| eprintln!("engine pin {}: {err:#}", e.sub()))
                    .ok()?;
                pin.arch
                    .into_iter()
                    .find(|(n, _)| n == arch())
                    .map(|(_, p)| p)
            })
            .collect()
    });

    pub fn pin(e: Extra) -> Option<&'static ArchPin> {
        PINS[Extra::ALL.iter().position(|x| *x == e)?].as_ref()
    }

    /// Where a download of `e` installs: `<exe dir>\engine\<sub>` when the exe
    /// folder is writable, else `<local>\engine\<sub>` (as llama, [`install::target_dir`]).
    pub fn install_dir(e: Extra, exe_dir: &Path, local: &Path) -> std::path::PathBuf {
        install::target_dir(exe_dir, local).join(e.sub())
    }

    /// The download job file for engine `e`, or None when it is installed or not pinned.
    pub fn target(e: Extra, paths: &Paths) -> Option<Target> {
        let p = pin(e)?;
        if dir(e).join(e.marker()).is_file() {
            return None;
        }
        let local = paths
            .models_dir
            .parent()
            .map_or_else(|| paths.data_dir.clone(), Path::to_path_buf);
        Some(Target {
            dest: local.join("engine-download").join(p.zip_name()),
            url: p.url.clone(),
            size: p.size,
            sha256: &p.sha256,
            unpack: Some(Unpack {
                dir: install_dir(e, &exe_dir(), &local),
                prefix: p.dir.clone(),
                ship: p.ship.clone(),
                last: p.last.clone(),
            }),
        })
    }
}

#[cfg(all(test, not(feature = "store")))]
mod tests {
    use super::runtime::*;
    use super::*;
    use crate::engine::install::parse_pin_for;

    #[test]
    fn the_three_pins_parse() {
        let w = parse_pin_for(
            WHISPER_PIN,
            url_prefix(Extra::Whisper),
            Extra::Whisper.marker(),
        )
        .unwrap();
        assert_eq!(w.build, crate::voice::PINNED_BUILD);
        // Our own CI build ([builds.vulkan-x64], size 0) is skipped, not merged into arm64.
        let names: Vec<&str> = w.arch.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["x64", "arm64"]);
        let x = &w.arch[0].1;
        assert_eq!((x.size, x.dir.as_str()), (9_168_428, "Release/"));
        assert_eq!(w.arch[1].1.ship.last().unwrap(), "libomp140.aarch64.dll");
        assert!(!x.ship.iter().any(|f| f == "ggml-vulkan.dll"));

        let s = parse_pin_for(SD_PIN, url_prefix(Extra::Sd), Extra::Sd.marker()).unwrap();
        assert_eq!(s.build, crate::imagegen::PINNED_BUILD);
        assert_eq!(s.arch.len(), 1, "x64 only");
        assert_eq!(
            (s.arch[0].1.size, s.arch[0].1.dir.as_str()),
            (30_234_176, "")
        );
        assert!(!s.arch[0].1.ship.iter().any(|f| f == "sd-server.exe"));

        let t = parse_pin_for(TTS_PIN, url_prefix(Extra::Tts), Extra::Tts.marker()).unwrap();
        assert_eq!(t.build, "2.0.3");
        assert!(TTS_PIN.contains(&format!(
            "onnxruntime = \"{}\"",
            crate::voice::tts::PINNED_ORT
        )));
        let x = &t.arch[0].1;
        assert_eq!(x.zip_name(), "sherpa-onnx-native-lib-win-x64-2.0.3.jar");
        assert_eq!(
            (x.size, x.dir.as_str()),
            (8_427_962, "sherpa-onnx/native/win-x64/")
        );
        assert_eq!(x.ship, ["onnxruntime.dll"]);
        assert_eq!(t.arch[1].1.dir, "sherpa-onnx/native/win-arm64/");

        for e in Extra::ALL {
            let p = pin(e).expect("x64 has every engine");
            assert_eq!(p.last, e.marker());
            assert!(p.ship.iter().any(|f| f == e.marker()));
        }
    }

    #[test]
    fn a_pin_with_another_projects_url_or_a_bad_dir_is_refused() {
        // The whisper pin under the sd prefix, a TTS dir with `..`, a missing marker.
        assert!(
            parse_pin_for(WHISPER_PIN, url_prefix(Extra::Sd), Extra::Whisper.marker()).is_err()
        );
        let bad = TTS_PIN.replace("sherpa-onnx/native/win-x64/", "../win-x64/");
        assert!(parse_pin_for(&bad, url_prefix(Extra::Tts), Extra::Tts.marker()).is_err());
        let bad = TTS_PIN.replace("sherpa-onnx/native/win-x64/", "sherpa-onnx/native/win-x64");
        assert!(parse_pin_for(&bad, url_prefix(Extra::Tts), Extra::Tts.marker()).is_err());
        assert!(parse_pin_for(SD_PIN, url_prefix(Extra::Sd), "sd-server.exe").is_err());
    }

    #[test]
    fn installs_next_to_the_exe_or_in_local_data() {
        let root = std::env::temp_dir().join(format!("lemon-extra-{}", uuid::Uuid::new_v4()));
        let (exe_dir, local) = (root.join("portable"), root.join("local"));
        assert_eq!(
            install_dir(Extra::Whisper, &exe_dir, &local),
            exe_dir.join("engine").join("whisper")
        );
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("file"), b"").unwrap();
        let locked = root.join("file").join("app");
        assert_eq!(
            install_dir(Extra::Tts, &locked, &local),
            local.join("engine").join("tts")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn kinds_map_to_engines() {
        assert_eq!(Extra::for_kind(Kind::Speech), Some(Extra::Whisper));
        assert_eq!(Extra::for_kind(Kind::Image), Some(Extra::Sd));
        assert_eq!(Extra::for_kind(Kind::Tts), Some(Extra::Tts));
        assert_eq!(Extra::for_kind(Kind::Chat), None);
        assert_eq!(Extra::for_kind(Kind::Asr), None);
    }
}
