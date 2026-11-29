//! First-run download of the pinned llama.cpp engine (portable build only;
//! compiled out under the `store` feature, where the package ships it).
//!
//! The GitHub release carries only the exe, and the 2.x updater swaps only the
//! exe, so portable and updated installs have no `engine\` folder. Lemon then
//! fetches the same zip that `tools/fetch_engine.py` uses at build time:
//! - the pin is `engine/PIN.toml`, embedded at build time ([`PIN_TOML`]);
//!   it is never fetched at run time;
//! - one zip per arch: the Vulkan build, which (per the PIN) also carries every
//!   CPU backend (`ggml-cpu-*.dll`), the no-GPU fallback;
//! - [`download::fetch`] resumes a `.part`, checks free space and verifies the
//!   size and SHA-256 before the zip is used;
//! - only the flat file names listed in `ship` are extracted (an entry with a
//!   path, `..` or a drive is never written), each checked against its CRC-32
//!   and declared size, into a staging folder, then moved into
//!   `<root>\engine\` with `llama-server.exe` last (its presence means done).

use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::download::{self, DlError};
use super::llama::SERVER_EXE;

/// `engine/PIN.toml`, read at build time.
pub const PIN_TOML: &str = include_str!("../../engine/PIN.toml");
/// Every pinned URL must be a llama.cpp release asset.
pub const URL_PREFIX: &str = "https://github.com/ggml-org/llama.cpp/releases/download/";

/// One arch of the pin: the zip and the files Lemon ships from it.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchPin {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub ship: Vec<String>,
    /// Folder of the shipped files inside the zip (`""`: its root; e.g. `Release/`).
    pub dir: String,
    /// The shipped file moved in last: its presence means the folder is complete.
    pub last: String,
}

impl ArchPin {
    /// The zip's file name (last URL segment).
    pub fn zip_name(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or("engine.zip")
    }
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub build: String,
    pub arch: Vec<(String, ArchPin)>,
}

/// What [`install`] is doing (for the progress line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Downloading { done: u64, total: u64 },
    Verifying,
    Extracting,
}

/// A flat file name: no folder, drive, `..` or control characters.
pub fn flat_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\', ':'])
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

/// Parse the subset of TOML that `PIN.toml` uses: `key = "string"`,
/// `key = 123`, `key = [ "a", "b" ]` (may span lines), `[arch.<name>]`
/// tables and `#` comments.
pub fn parse_pin(text: &str) -> anyhow::Result<Pin> {
    parse_pin_for(text, URL_PREFIX, SERVER_EXE)
}

/// [`parse_pin`] for any engine pin (also `engine/WHISPER_PIN.toml`, `SD_PIN.toml`,
/// `TTS_PIN.toml`): every URL must start with `url_prefix` and every arch must ship
/// `last`. `version` stands in for `build`, a top-level `zip_dir` or a per-arch `dir`
/// names the zip folder of the shipped files, and `[builds.*]` tables (our own CI
/// builds) are skipped up to the next `[arch.*]`.
pub fn parse_pin_for(text: &str, url_prefix: &str, last: &str) -> anyhow::Result<Pin> {
    #[derive(Default)]
    struct Raw {
        url: Option<String>,
        size: Option<u64>,
        sha256: Option<String>,
        ship: Option<Vec<String>>,
        dir: Option<String>,
    }
    let mut build = None;
    let mut zip_dir = String::new();
    let mut skipping = false;
    let mut arches: Vec<(String, Raw)> = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((n, raw)) = lines.next() {
        let line = strip_comment(raw).trim().to_string();
        if line.is_empty() {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let sec = sec.trim();
            skipping = sec.starts_with("builds.");
            if skipping {
                continue;
            }
            let name = sec
                .strip_prefix("arch.")
                .ok_or_else(|| anyhow::anyhow!("PIN line {}: unknown table [{sec}]", n + 1))?;
            arches.push((name.to_string(), Raw::default()));
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("PIN line {}: expected key = value", n + 1))?;
        let key = key.trim();
        let mut value = value.trim().to_string();
        if value.starts_with('[') {
            while !array_closed(&value) {
                let (_, more) = lines
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("PIN: unclosed array for {key}"))?;
                value.push(' ');
                value.push_str(strip_comment(more).trim());
            }
        }
        if skipping {
            continue;
        }
        match (arches.last_mut(), key) {
            (None, "build") => build = Some(parse_str(&value)?),
            (None, "version") if build.is_none() => build = Some(parse_str(&value)?),
            (None, "zip_dir") => zip_dir = parse_str(&value)?,
            (None, _) => {}
            (Some((_, a)), "dir") => a.dir = Some(parse_str(&value)?),
            (Some((_, a)), "url") => a.url = Some(parse_str(&value)?),
            (Some((_, a)), "sha256") => a.sha256 = Some(parse_str(&value)?.to_ascii_lowercase()),
            (Some((_, a)), "size") => a.size = Some(value.parse()?),
            (Some((_, a)), "ship") => a.ship = Some(parse_array(&value)?),
            (Some(_), _) => {}
        }
    }
    let mut arch = Vec::new();
    for (name, r) in arches {
        let p = ArchPin {
            url: r.url.ok_or_else(|| anyhow::anyhow!("PIN {name}: no url"))?,
            size: r
                .size
                .ok_or_else(|| anyhow::anyhow!("PIN {name}: no size"))?,
            sha256: r
                .sha256
                .ok_or_else(|| anyhow::anyhow!("PIN {name}: no sha256"))?,
            ship: r
                .ship
                .ok_or_else(|| anyhow::anyhow!("PIN {name}: no ship"))?,
            dir: r.dir.unwrap_or_else(|| zip_dir.clone()),
            last: last.to_string(),
        };
        anyhow::ensure!(
            p.url.starts_with(url_prefix),
            "PIN {name}: unexpected URL {}",
            p.url
        );
        anyhow::ensure!(p.size > 0, "PIN {name}: size 0");
        anyhow::ensure!(
            p.sha256.len() == 64 && p.sha256.chars().all(|c| c.is_ascii_hexdigit()),
            "PIN {name}: bad sha256"
        );
        if let Some(bad) = p.ship.iter().find(|f| !flat_name(f)) {
            anyhow::bail!("PIN {name}: bad ship entry {bad:?}");
        }
        anyhow::ensure!(
            p.dir.is_empty()
                || (p.dir.ends_with('/')
                    && p.dir.split('/').filter(|s| !s.is_empty()).all(flat_name)),
            "PIN {name}: bad dir {:?}",
            p.dir
        );
        anyhow::ensure!(
            p.ship.iter().any(|f| f == last),
            "PIN {name}: {last} is not shipped"
        );
        arch.push((name, p));
    }
    Ok(Pin {
        build: build.ok_or_else(|| anyhow::anyhow!("PIN: no build"))?,
        arch,
    })
}

/// Text before a `#` that is not inside a string.
fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

fn array_closed(v: &str) -> bool {
    let mut in_str = false;
    v.chars().any(|c| {
        if c == '"' {
            in_str = !in_str;
        }
        c == ']' && !in_str
    })
}

fn parse_str(v: &str) -> anyhow::Result<String> {
    let s = v
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| anyhow::anyhow!("PIN: expected a string, got {v}"))?;
    anyhow::ensure!(!s.contains(['"', '\\']), "PIN: unsupported string {v}");
    Ok(s.to_string())
}

fn parse_array(v: &str) -> anyhow::Result<Vec<String>> {
    let inner = v
        .strip_prefix('[')
        .and_then(|s| s.trim_end().strip_suffix(']'))
        .ok_or_else(|| anyhow::anyhow!("PIN: bad array {v}"))?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(parse_str)
        .collect()
}

/// The pin for the arch this exe was built for.
pub fn current() -> anyhow::Result<ArchPin> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    parse_pin(PIN_TOML)?
        .arch
        .into_iter()
        .find(|(n, _)| n == arch)
        .map(|(_, p)| p)
        .ok_or_else(|| anyhow::anyhow!("no engine pinned for {arch}"))
}

/// Can Lemon create files in `dir` (created if missing)?
pub fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".lemon-write-{}", uuid::Uuid::new_v4()));
    let ok = File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Where the engine goes: `<exe dir>\engine` when that folder is writable (a
/// portable install keeps everything in its own folder), else `<data>\engine`.
pub fn target_dir(exe_dir: &Path, data_dir: &Path) -> PathBuf {
    if writable(exe_dir) {
        exe_dir.join("engine")
    } else {
        data_dir.join("engine")
    }
}

/// Download (resuming), verify and extract the engine of `pin` from `url`
/// into `engine_dir`. The zip is kept in `work_dir` while incomplete (for a
/// resume) and removed after a successful install.
pub async fn install(
    http: &reqwest::Client,
    pin: &ArchPin,
    url: &str,
    work_dir: &Path,
    engine_dir: &Path,
    mut progress: impl FnMut(Stage) + Send,
    cancel: impl Future<Output = ()>,
) -> Result<(), DlError> {
    let zip = work_dir.join(pin.zip_name());
    let total = pin.size;
    tokio::pin!(cancel);
    // A first connection to GitHub sometimes fails once (seen in a live test);
    // network errors are retried twice, resuming the partial file.
    let mut attempt = 0;
    loop {
        let r = download::fetch(
            http,
            url,
            &zip,
            pin.size,
            &pin.sha256,
            |done| {
                progress(if done == total {
                    Stage::Verifying
                } else {
                    Stage::Downloading { done, total }
                })
            },
            &mut cancel,
        )
        .await;
        match r {
            Err(DlError::Http(_)) if attempt < 2 => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            r => break r?,
        }
    }
    progress(Stage::Extracting);
    let (zip2, pin2, dir) = (zip.clone(), pin.clone(), engine_dir.to_path_buf());
    tokio::task::spawn_blocking(move || {
        extract_listed_from(&zip2, &pin2.dir, &pin2.ship, &dir, &pin2.last)
    })
        .await
        .map_err(|e| DlError::Io(std::io::Error::other(e)))??;
    let _ = std::fs::remove_file(&zip);
    Ok(())
}

/// One central-directory entry.
struct Entry {
    name: String,
    method: u16,
    crc: u32,
    comp: u64,
    size: u64,
    offset: u64,
}

fn bad(msg: impl Into<String>) -> DlError {
    DlError::Checksum(format!("engine zip: {}", msg.into()))
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// The zip's central directory (no zip64: the pinned zips are far below 4 GB).
fn central_directory(f: &mut File) -> Result<Vec<Entry>, DlError> {
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 65_535);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(&tail, i) == 0x0605_4b50)
        .ok_or_else(|| bad("no end of central directory"))?;
    let count = u16_at(&tail, eocd + 10) as usize;
    let cd_size = u32_at(&tail, eocd + 12) as u64;
    let cd_off = u32_at(&tail, eocd + 16) as u64;
    if cd_off == u32::MAX as u64 || cd_off + cd_size > len {
        return Err(bad("unsupported or broken central directory"));
    }
    f.seek(SeekFrom::Start(cd_off))?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd)?;
    let mut out = Vec::with_capacity(count);
    let mut i = 0;
    for _ in 0..count {
        if i + 46 > cd.len() || u32_at(&cd, i) != 0x0201_4b50 {
            return Err(bad("broken central directory"));
        }
        let (n, e, c) = (
            u16_at(&cd, i + 28) as usize,
            u16_at(&cd, i + 30) as usize,
            u16_at(&cd, i + 32) as usize,
        );
        if i + 46 + n > cd.len() {
            return Err(bad("broken central directory"));
        }
        out.push(Entry {
            name: String::from_utf8_lossy(&cd[i + 46..i + 46 + n]).into_owned(),
            method: u16_at(&cd, i + 10),
            crc: u32_at(&cd, i + 16),
            comp: u32_at(&cd, i + 20) as u64,
            size: u32_at(&cd, i + 24) as u64,
            offset: u32_at(&cd, i + 42) as u64,
        });
        i += 46 + n + e + c;
    }
    Ok(out)
}

/// Write one entry to `dest`, checking its declared size and CRC-32.
fn extract_entry(f: &mut File, e: &Entry, dest: &Path) -> Result<(), DlError> {
    f.seek(SeekFrom::Start(e.offset))?;
    let mut h = [0u8; 30];
    f.read_exact(&mut h)?;
    if u32_at(&h, 0) != 0x0403_4b50 {
        return Err(bad(format!("{}: no local header", e.name)));
    }
    let skip = u16_at(&h, 26) as i64 + u16_at(&h, 28) as i64;
    f.seek(SeekFrom::Current(skip))?;
    let raw = Read::by_ref(f).take(e.comp);
    let mut reader: Box<dyn Read + '_> = match e.method {
        0 => Box::new(raw),
        8 => Box::new(flate2::read::DeflateDecoder::new(raw)),
        m => return Err(bad(format!("{}: compression method {m}", e.name))),
    };
    let mut out = File::create(dest)?;
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut written = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| bad(format!("{}: {err}", e.name)))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > e.size {
            return Err(bad(format!("{}: larger than declared", e.name)));
        }
        crc.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    out.sync_all()?;
    if written != e.size || crc.sum() != e.crc {
        return Err(bad(format!("{}: size or CRC mismatch", e.name)));
    }
    Ok(())
}

/// Extract exactly the files in `ship` (flat names) from `zip` into
/// `engine_dir`. Entries are matched by their full name, so `sub/x.dll` or
/// `../x.dll` never match a shipped `x.dll`. Returns the bytes written.
pub fn extract_listed(zip: &Path, ship: &[String], engine_dir: &Path) -> Result<u64, DlError> {
    extract_listed_from(zip, "", ship, engine_dir, SERVER_EXE)
}

/// [`extract_listed`] of the entries `<dir><name>` (`dir` from the pin: `""` or a
/// folder ending in `/`), written flat; `last` is moved in last.
pub fn extract_listed_from(
    zip: &Path,
    dir: &str,
    ship: &[String],
    engine_dir: &Path,
    last: &str,
) -> Result<u64, DlError> {
    if let Some(b) = ship.iter().find(|f| !flat_name(f)) {
        return Err(bad(format!("refusing entry {b:?}")));
    }
    let mut f = File::open(zip)?;
    let entries = central_directory(&mut f)?;
    let mut picked = Vec::with_capacity(ship.len());
    for name in ship {
        let full = format!("{dir}{name}");
        let e = entries
            .iter()
            .find(|e| e.name == full)
            .ok_or_else(|| bad(format!("{full} is not in the zip")))?;
        picked.push((name, e));
    }
    let need: u64 = picked.iter().map(|(_, e)| e.size).sum();
    let parent = engine_dir
        .parent()
        .ok_or_else(|| DlError::Io(std::io::Error::other("no parent folder")))?;
    std::fs::create_dir_all(parent)?;
    download::check_space(need, download::free_space(parent))?;

    // `engine.extract` for llama's `engine\`, `whisper.extract` for `engine\whisper\`.
    let leaf = engine_dir
        .file_name()
        .map_or_else(|| "engine".into(), |n| n.to_string_lossy().into_owned());
    let staging = parent.join(format!("{leaf}.extract"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let result = (|| {
        for (name, e) in &picked {
            extract_entry(&mut f, e, &staging.join(name))?;
        }
        std::fs::create_dir_all(engine_dir)?;
        // `last` (the server exe) last: its presence means the folder is complete.
        let mut order: Vec<&String> = ship.iter().filter(|n| *n != last).collect();
        order.push(ship.iter().find(|n| *n == last).unwrap_or(&ship[0]));
        for name in order {
            std::fs::rename(staging.join(name), engine_dir.join(name))?;
        }
        Ok(need)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::Ordering;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::engine::download::tests::fixture;

    #[test]
    fn the_embedded_pin_parses() {
        let pin = parse_pin(PIN_TOML).unwrap();
        assert_eq!(pin.build, crate::engine::llama::PINNED_BUILD);
        let names: Vec<&str> = pin.arch.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["x64", "arm64"]);
        let x64 = &pin.arch[0].1;
        assert_eq!(x64.size, 39_353_699);
        assert_eq!(
            x64.sha256,
            "57f0d96e28222142112cd47e49b6c3519b0df692caa837e2f7239456f1781110"
        );
        assert!(x64.url.contains("vulkan-x64.zip"), "{}", x64.url);
        assert_eq!(x64.zip_name(), "llama-b12823-bin-win-vulkan-x64.zip");
        assert_eq!(x64.ship.len(), 24);
        for (_, p) in &pin.arch {
            assert!(p.ship.iter().any(|f| f == "llama-server.exe"));
            assert!(p.ship.iter().any(|f| f == "LICENSE-LLVM-OpenMP"));
            assert!(
                !p.ship
                    .iter()
                    .any(|f| f.contains("rpc") || f.contains("connect"))
            );
        }
        assert!(current().is_ok());
    }

    #[test]
    fn bad_pins_are_refused() {
        let ok = r#"
build = "b1"   # a comment
[arch.x64]
url = "https://github.com/ggml-org/llama.cpp/releases/download/b1/x.zip"
size = 10
sha256 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
ship = [
  "llama-server.exe", # the server
  "ggml.dll",
]
"#;
        let p = parse_pin(ok).unwrap();
        assert_eq!(p.arch[0].1.ship, ["llama-server.exe", "ggml.dll"]);
        assert_eq!(p.arch[0].1.sha256, "a".repeat(64));
        for (from, to) in [
            ("\"ggml.dll\"", "\"../ggml.dll\""),
            ("\"ggml.dll\"", "\"sub/ggml.dll\""),
            ("\"ggml.dll\"", "\"C:ggml.dll\""),
            ("\"llama-server.exe\", # the server", ""),
            ("https://github.com/ggml-org", "https://example.com"),
            ("size = 10", "size = x"),
            ("AAAA", "ZZZZ"),
            ("ship = [", "ship = [\"a\""),
        ] {
            let bad = ok.replacen(from, to, 1);
            assert!(parse_pin(&bad).is_err(), "accepted: {from} -> {to}");
        }
    }

    // ---------- fixture zips ----------

    /// A zip with `files` (name, data); `deflate` compresses them.
    pub(crate) fn make_zip(files: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in files {
            let mut crc = flate2::Crc::new();
            crc.update(data);
            let body = if deflate {
                let mut enc =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            let common = |v: &mut Vec<u8>| {
                v.extend(20u16.to_le_bytes()); // version needed
                v.extend(0u16.to_le_bytes()); // flags
                v.extend(method.to_le_bytes());
                v.extend(0u32.to_le_bytes()); // time + date
                v.extend(crc.sum().to_le_bytes());
                v.extend((body.len() as u32).to_le_bytes());
                v.extend((data.len() as u32).to_le_bytes());
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(0u16.to_le_bytes()); // extra
            };
            out.extend(0x0403_4b50u32.to_le_bytes());
            common(&mut out);
            out.extend(name.as_bytes());
            out.extend(&body);
            cd.extend(0x0201_4b50u32.to_le_bytes());
            cd.extend(20u16.to_le_bytes()); // version made by
            common(&mut cd);
            cd.extend([0u8; 6]); // comment len, disk, internal attrs
            cd.extend(0u32.to_le_bytes()); // external attrs
            cd.extend(offset.to_le_bytes());
            cd.extend(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend(&cd);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(cd_off.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lemon-eng-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sha(d: &[u8]) -> String {
        Sha256::digest(d)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// A pinned engine zip with two shipped files, an unlisted one and two
    /// path-tricks entries.
    fn engine_zip() -> (Vec<u8>, ArchPin) {
        // Pseudo-random bytes: they barely compress, so the zip is big enough to cut.
        let mut x = 0x2545_f491u32;
        let server: Vec<u8> = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let zip = make_zip(
            &[
                ("llama-server.exe", &server),
                ("ggml.dll", b"ggml"),
                ("ggml-rpc.dll", b"never shipped"),
                ("../evil.dll", b"zip slip"),
                ("sub/ggml.dll", b"wrong one"),
            ],
            true,
        );
        let pin = ArchPin {
            url: format!("{URL_PREFIX}b1/engine.zip"),
            size: zip.len() as u64,
            sha256: sha(&zip),
            ship: vec!["llama-server.exe".into(), "ggml.dll".into()],
            dir: String::new(),
            last: SERVER_EXE.into(),
        };
        (zip, pin)
    }

    fn never() -> std::future::Pending<()> {
        std::future::pending()
    }

    #[tokio::test]
    async fn installs_only_the_listed_files() {
        let (zip, pin) = engine_zip();
        let (url, _f) = fixture(zip, 0).await;
        let root = tmp();
        let (work, engine) = (root.join("work"), root.join("app").join("engine"));
        let mut stages = Vec::new();
        install(
            &reqwest::Client::new(),
            &pin,
            &url,
            &work,
            &engine,
            |s| stages.push(s),
            never(),
        )
        .await
        .unwrap();
        let mut got: Vec<String> = std::fs::read_dir(&engine)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        got.sort();
        assert_eq!(got, ["ggml.dll", "llama-server.exe"]);
        assert_eq!(std::fs::read(engine.join("ggml.dll")).unwrap(), b"ggml");
        assert_eq!(
            std::fs::metadata(engine.join("llama-server.exe"))
                .unwrap()
                .len(),
            200_000
        );
        assert!(!root.join("app").join("evil.dll").exists());
        assert!(!root.join("evil.dll").exists());
        assert!(!root.join("app").join("engine.extract").exists());
        assert!(!work.join(pin.zip_name()).exists(), "zip removed");
        assert_eq!(stages.last(), Some(&Stage::Extracting));
        assert!(stages.contains(&Stage::Verifying));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_sha_mismatch_extracts_nothing() {
        let (zip, mut pin) = engine_zip();
        pin.sha256 = sha(b"something else");
        let (url, _f) = fixture(zip, 0).await;
        let root = tmp();
        let (work, engine) = (root.join("work"), root.join("engine"));
        let e = install(
            &reqwest::Client::new(),
            &pin,
            &url,
            &work,
            &engine,
            |_| {},
            never(),
        )
        .await;
        assert!(matches!(e, Err(DlError::Checksum(_))), "{e:?}");
        assert!(!engine.exists());
        assert!(!download::part_path(&work.join(pin.zip_name())).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_interrupted_download_resumes() {
        // The fixture cuts the first response at 50 000 bytes; the install
        // retries by itself and resumes from the kept part, never from zero.
        let (zip, pin) = engine_zip();
        let (url, f) = fixture(zip, 50_000).await;
        let root = tmp();
        let (work, engine) = (root.join("work"), root.join("engine"));
        let http = reqwest::Client::new();
        let mut seen = Vec::new();
        install(
            &http,
            &pin,
            &url,
            &work,
            &engine,
            |s| {
                if let Stage::Downloading { done, .. } = s {
                    seen.push(done);
                }
            },
            never(),
        )
        .await
        .unwrap();
        assert!(
            seen.windows(2).all(|w| w[1] >= w[0]),
            "resumed, not restarted: {seen:?}"
        );
        assert_eq!(f.requests.load(Ordering::SeqCst), 2);
        assert!(engine.join("llama-server.exe").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zip_slip_and_unlisted_entries_are_refused() {
        let root = tmp();
        let zip = root.join("z.zip");
        std::fs::write(
            &zip,
            make_zip(
                &[("../llama-server.exe", b"x"), ("a\\..\\b.dll", b"y")],
                false,
            ),
        )
        .unwrap();
        let engine = root.join("out").join("engine");
        // A path in the ship list is refused before the zip is opened.
        for name in [
            "../llama-server.exe",
            "a\\..\\b.dll",
            "sub/x.dll",
            "C:x.dll",
        ] {
            let e = extract_listed(&zip, &[name.to_string()], &engine);
            assert!(matches!(e, Err(DlError::Checksum(_))), "{name}: {e:?}");
        }
        // A flat name matches only the flat entry, never "../<name>".
        let e = extract_listed(&zip, &["llama-server.exe".to_string()], &engine);
        assert!(matches!(e, Err(DlError::Checksum(_))), "{e:?}");
        assert!(!engine.exists());
        assert!(!root.join("llama-server.exe").exists());
        assert!(!root.join("out").join("llama-server.exe").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stored_entries_and_crc_are_checked() {
        let root = tmp();
        let zip = root.join("z.zip");
        let mut bytes = make_zip(&[("llama-server.exe", b"hello engine")], false);
        std::fs::write(&zip, &bytes).unwrap();
        let engine = root.join("engine");
        let ship = vec!["llama-server.exe".to_string()];
        assert_eq!(extract_listed(&zip, &ship, &engine).unwrap(), 12);
        assert_eq!(
            std::fs::read(engine.join("llama-server.exe")).unwrap(),
            b"hello engine"
        );
        // Flip a data byte: the CRC check fails and nothing new is moved in.
        let at = 30 + "llama-server.exe".len();
        bytes[at] ^= 0xff;
        std::fs::write(&zip, &bytes).unwrap();
        let engine2 = root.join("x").join("engine");
        let e = extract_listed(&zip, &ship, &engine2);
        assert!(matches!(e, Err(DlError::Checksum(_))), "{e:?}");
        assert!(!engine2.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn target_prefers_a_writable_exe_folder() {
        let root = tmp();
        let exe_dir = root.join("portable");
        let data = root.join("data");
        assert_eq!(target_dir(&exe_dir, &data), exe_dir.join("engine"));
        // A folder that cannot be created (its parent is a file).
        std::fs::write(root.join("file"), b"").unwrap();
        let locked = root.join("file").join("app");
        assert!(!writable(&locked));
        assert_eq!(target_dir(&locked, &data), data.join("engine"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
