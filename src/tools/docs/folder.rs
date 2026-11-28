//! `ask_folder(folder, question)`: questions over a whole folder.
//!
//! The folder is walked like `find_files` (no links, hidden, system or
//! protected folders; at most [`MAX_DEPTH`] levels, [`MAX_FILES`] files and
//! [`MAX_TOTAL_BYTES`]). Each txt/md/csv/pdf/docx file is extracted and chunked
//! (PDFs page by page, so a passage knows its page); the chunks are cached in
//! `<data dir>\docs-cache\<folder>.json` by file size and modification time.
//! BM25 picks a shortlist; when the bge-m3 embedding model is installed the
//! shortlist is re-ranked with its vectors (reciprocal rank fusion, vectors
//! cached with the chunks). Any embedding problem falls back to BM25 alone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;

use super::{Ctx, Done, Pc, Text, ToolError, arg, ask_user, blocking, file_text, needs_card};
use crate::assistants::{bm25, chunk, embed, extract::PdfLimits};
use crate::engine::Engine;
use crate::tools::pc::safety::{self, Rules};
use crate::tools::wrap_data;

pub const MAX_FILES: usize = 300;
pub const MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_DEPTH: usize = 8;
const MAX_VISIT: usize = 20_000;
/// Text kept from the whole folder at most.
pub const MAX_TOTAL_CHARS: usize = 3_000_000;
/// Text kept from one file at most.
pub const MAX_FILE_CHARS: usize = 300_000;
/// Passages returned.
pub const TOP_K: usize = 6;
/// BM25 candidates re-ranked with vectors.
pub const SHORTLIST: usize = 40;
/// Reading the folder stops after this (the rest is read next time: cached).
const READ_TIME: Duration = Duration::from_secs(90);
const EMBED_TIME: Duration = Duration::from_secs(60);
pub const EMBED_MODEL: &str = "bge-m3";
const CACHE_VERSION: u32 = 1;
const RRF_K: f32 = 60.0;

/// A file the walk found.
#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    /// Path inside the folder, for citations.
    pub rel: String,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Debug, Default)]
pub struct Walk {
    pub files: Vec<Found>,
    /// A limit stopped the walk.
    pub cut: bool,
    /// Files over [`super::MAX_FILE_BYTES`], not read.
    pub too_large: usize,
}

fn mtime(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// The supported files under `root` (blocking), sorted by path.
pub fn walk(root: &Path, rules: &Rules) -> Walk {
    let mut w = Walk::default();
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    'outer: while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited > MAX_VISIT {
                w.cut = true;
                break 'outer;
            }
            let p = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if safety::hidden_or_system(&meta) || safety::is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                let protected =
                    safety::key(&p.to_string_lossy()).is_none_or(|k| rules.protected(&k));
                if depth + 1 < MAX_DEPTH && !protected {
                    stack.push((p, depth + 1));
                } else if !protected {
                    w.cut = true;
                }
                continue;
            }
            if !super::supported(&p) {
                continue;
            }
            if meta.len() > super::MAX_FILE_BYTES {
                w.too_large += 1;
                continue;
            }
            if w.files.len() >= MAX_FILES || total + meta.len() > MAX_TOTAL_BYTES {
                w.cut = true;
                break 'outer;
            }
            total += meta.len();
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .into_owned();
            w.files.push(Found {
                size: meta.len(),
                mtime: mtime(&meta),
                path: p,
                rel,
            });
        }
    }
    w.files
        .sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));
    w
}

// ---------- cache ----------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Chunk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    pub text: String,
    /// bge-m3 vector (unit length), once it was computed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vec: Option<Vec<f32>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cached {
    pub size: u64,
    pub mtime: u64,
    pub chunks: Vec<Chunk>,
    /// Why the file could not be read this time (not saved: it is tried again).
    #[serde(skip)]
    pub error: Option<String>,
    /// Read only in part because of the time limit (not saved either).
    #[serde(skip)]
    pub partial: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Cache {
    pub version: u32,
    /// Full path → its chunks.
    pub files: BTreeMap<String, Cached>,
}

/// `<data dir>\docs-cache\<hash of the folder>.json`.
pub fn cache_path(data_dir: &Path, folder_key: &str) -> PathBuf {
    let h = sha2::Sha256::digest(folder_key.as_bytes());
    let hex: String = h.iter().take(8).map(|b| format!("{b:02x}")).collect();
    data_dir.join("docs-cache").join(format!("{hex}.json"))
}

pub fn load_cache(file: &Path) -> Cache {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
        .filter(|c| c.version == CACHE_VERSION)
        .unwrap_or_default()
}

/// Saves the complete reads of `cache` (not the failed or partial ones).
fn save_cache(file: &Path, cache: &Cache) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let done = Cache {
        version: cache.version,
        files: cache
            .files
            .iter()
            .filter(|(_, c)| c.error.is_none() && !c.partial)
            .map(|(k, c)| (k.clone(), c.clone()))
            .collect(),
    };
    if let Ok(bytes) = serde_json::to_vec(&done) {
        let _ = crate::config::write_atomic(file, &bytes);
    }
}

/// The chunks of a document, each with its PDF page; at most `max` characters
/// of its text are used.
pub fn chunks_of(t: &Text, max: usize) -> Vec<Chunk> {
    let mut left = max;
    let mut out = Vec::new();
    for (page, text) in &t.parts {
        if left == 0 {
            break;
        }
        let (text, _) = super::cap(text, left);
        left -= text.chars().count();
        out.extend(chunk::chunk(text).into_iter().map(|c| Chunk {
            page: *page,
            text: c,
            vec: None,
        }));
    }
    out
}

fn chars_of(c: &Cached) -> usize {
    c.chunks.iter().map(|c| c.text.chars().count()).sum()
}

// ---------- ranking (pure) ----------

/// BM25 candidates for `question`: (index, score), best first, score > 0, at most `n`.
pub fn shortlist(texts: &[&str], question: &str, n: usize) -> Vec<(usize, f32)> {
    let index = bm25::Bm25::new(texts.iter().copied());
    let lex = index.score(&bm25::query_terms(question));
    let mut s: Vec<(usize, f32)> = lex
        .bm25
        .iter()
        .copied()
        .enumerate()
        .filter(|x| x.1 > 0.0)
        .collect();
    s.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    s.truncate(n);
    s
}

/// Reciprocal rank fusion of two rankings (best first); the best `k` indexes.
pub fn fuse(lexical: &[usize], semantic: &[usize], k: usize) -> Vec<usize> {
    let mut score: BTreeMap<usize, f32> = BTreeMap::new();
    for list in [lexical, semantic] {
        for (r, &i) in list.iter().enumerate() {
            *score.entry(i).or_default() += 1.0 / (RRF_K + r as f32 + 1.0);
        }
    }
    let mut v: Vec<(usize, f32)> = score.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(k).map(|x| x.0).collect()
}

/// bge-m3 vectors of `inputs`, or `None` (model not installed, error, too slow).
async fn vectors(engine: Arc<dyn Engine>, inputs: &[String]) -> Option<Vec<Vec<f32>>> {
    let be = embed::Backend(engine);
    if embed::is_installed(&be, EMBED_MODEL).await != Some(true) {
        return None;
    }
    tokio::time::timeout(EMBED_TIME, embed::embed_batched(&be, EMBED_MODEL, inputs))
        .await
        .ok()?
        .ok()
        .filter(|v| v.len() == inputs.len())
}

// ---------- the tool ----------

fn chunk_ref<'a>(cache: &'a Cache, walked: &Walk, (fi, ci): (usize, usize)) -> &'a Chunk {
    &cache.files[walked.files[fi].path.to_string_lossy().as_ref()].chunks[ci]
}

fn read_found(f: &Found) -> Result<Vec<u8>, String> {
    // Checked again right before reading: still a plain file, not a link.
    let meta = std::fs::symlink_metadata(&f.path).map_err(|e| e.to_string())?;
    if safety::is_link(&meta) || !meta.is_file() {
        return Err("not a plain file any more".into());
    }
    let file = std::fs::File::open(&f.path).map_err(|e| e.to_string())?;
    super::read_capped(file, super::MAX_FILE_BYTES).map_err(|e| e.to_string())
}

pub async fn run(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    run_with(ctx, pc, args, super::engine()).await
}

/// [`run`] with the engine for vectors given (`None`: BM25 only).
pub async fn run_with(
    ctx: &Ctx,
    pc: &Pc,
    args: &Value,
    engine: Option<Arc<dyn Engine>>,
) -> Result<Done, ToolError> {
    let question = arg(args, "question").to_string();
    let (raw, rules) = (arg(args, "folder").to_string(), pc.rules.clone());
    let t = blocking(move || safety::resolve(&raw, &rules)).await?;
    t.existing_plain()?;
    if !t.is_dir() {
        return Err(ToolError::new(
            "not_folder",
            "this is a file; use read_file or pdf_pages for one file",
        ));
    }
    if needs_card(ctx, pc, &[&t.key]) {
        ask_user(
            ctx,
            json!({ "name": "ask_folder", "path": t.shown(), "query": question,
                    "folder": super::offer_folder(pc, &t.path) }),
            "the user did not allow reading this folder",
        )
        .await?;
    }
    let (root, rules) = (t.path.clone(), pc.rules.clone());
    let walked = blocking(move || Ok(walk(&root, &rules))).await?;
    let data_dir = pc
        .journal
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let cache_file = cache_path(&data_dir, &t.key);
    let cf = cache_file.clone();
    let mut old = blocking(move || Ok(load_cache(&cf))).await?;
    let mut cache = Cache {
        version: CACHE_VERSION,
        files: BTreeMap::new(),
    };
    let start = Instant::now();
    let (mut chars, mut not_read) = (0usize, 0usize);
    let (mut unread_time, mut unread_cap) = (0usize, 0usize);
    for f in &walked.files {
        let key = f.path.to_string_lossy().into_owned();
        if let Some(c) = old
            .files
            .remove(&key)
            .filter(|c| c.size == f.size && c.mtime == f.mtime)
        {
            chars += chars_of(&c);
            cache.files.insert(key, c);
            continue;
        }
        let left = READ_TIME.saturating_sub(start.elapsed());
        if chars >= MAX_TOTAL_CHARS {
            unread_cap += 1;
            continue;
        }
        if left.is_zero() {
            unread_time += 1;
            continue;
        }
        let ff = f.clone();
        let got = match blocking(move || Ok(read_found(&ff))).await? {
            Ok(bytes) => {
                let limits = PdfLimits {
                    max_pages: 300,
                    max_chars: MAX_FILE_CHARS,
                    timeout: left.min(Duration::from_secs(30)),
                    glyphs: false,
                };
                file_text(&f.rel, bytes, limits)
                    .await
                    .map_err(|e| e.message)
            }
            Err(e) => Err(e),
        };
        let entry = match got {
            Ok(text) => Cached {
                size: f.size,
                mtime: f.mtime,
                chunks: chunks_of(&text, MAX_FILE_CHARS),
                error: None,
                partial: text.timed_out,
            },
            Err(e) => Cached {
                size: f.size,
                mtime: f.mtime,
                chunks: Vec::new(),
                error: Some(e),
                partial: false,
            },
        };
        if entry.partial {
            unread_time += 1;
        }
        chars += chars_of(&entry);
        cache.files.insert(key, entry);
    }
    // The flat list of passages: (file index in the walk, chunk index).
    let mut flat: Vec<(usize, usize)> = Vec::new();
    for (fi, f) in walked.files.iter().enumerate() {
        match cache.files.get(f.path.to_string_lossy().as_ref()) {
            Some(c) if c.error.is_some() => not_read += 1,
            Some(c) => flat.extend((0..c.chunks.len()).map(|ci| (fi, ci))),
            None => {}
        }
    }
    let texts: Vec<String> = flat
        .iter()
        .map(|&x| chunk_ref(&cache, &walked, x).text.clone())
        .collect();
    let pages: Vec<Option<u32>> = flat
        .iter()
        .map(|&x| chunk_ref(&cache, &walked, x).page)
        .collect();
    let q = question.clone();
    let (texts, short) = blocking(move || {
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let s = shortlist(&refs, &q, SHORTLIST);
        Ok((texts, s))
    })
    .await?;
    let lexical: Vec<usize> = short.iter().map(|x| x.0).collect();
    let mut ranking = "bm25";
    let mut top: Vec<usize> = lexical.iter().copied().take(TOP_K).collect();
    if let Some(engine) = engine {
        // Without a BM25 match, the vectors look at the first passages.
        let pool: Vec<usize> = if lexical.is_empty() {
            (0..flat.len().min(200)).collect()
        } else {
            lexical.clone()
        };
        let missing: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|&i| chunk_ref(&cache, &walked, flat[i]).vec.is_none())
            .collect();
        let mut inputs = vec![question.clone()];
        inputs.extend(missing.iter().map(|&i| texts[i].clone()));
        if !pool.is_empty()
            && let Some(vecs) = vectors(engine, &inputs).await
        {
            for (&i, v) in missing.iter().zip(&vecs[1..]) {
                let (fi, ci) = flat[i];
                let key = walked.files[fi].path.to_string_lossy().into_owned();
                if let Some(c) = cache.files.get_mut(&key) {
                    c.chunks[ci].vec = Some(v.clone());
                }
            }
            let qv = &vecs[0];
            let mut sem: Vec<(usize, f32)> = pool
                .iter()
                .filter_map(|&i| {
                    let v = chunk_ref(&cache, &walked, flat[i]).vec.as_ref()?;
                    (v.len() == qv.len()).then(|| (i, crate::assistants::index::dot(v, qv)))
                })
                .collect();
            sem.sort_by(|a, b| b.1.total_cmp(&a.1));
            let sem: Vec<usize> = sem.into_iter().map(|x| x.0).collect();
            top = fuse(&lexical, &sem, TOP_K);
            ranking = "bm25 + bge-m3";
        }
    }
    let files_read = cache.files.values().filter(|c| c.error.is_none()).count();
    let cf = cache_file.clone();
    blocking(move || {
        save_cache(&cf, &cache);
        Ok(())
    })
    .await?;
    super::mark_tainted(ctx);

    let mut body = format!(
        "Folder: {}\nRead {files_read} files ({} passages); ranking: {ranking}.\n",
        t.shown(),
        flat.len()
    );
    if top.is_empty() {
        body.push_str("\nNo passage matches the question. Files in the folder:\n");
        for f in walked.files.iter().take(40) {
            body.push_str(&format!("- {}\n", f.rel));
        }
    }
    for (n, &i) in top.iter().enumerate() {
        let (fi, _) = flat[i];
        let c = &texts[i];
        let at = match pages[i] {
            Some(p) => format!(", صفحة {p} (page {p})"),
            None => String::new(),
        };
        body.push_str(&format!(
            "\n[{}] {}{at}\n{}\n",
            n + 1,
            walked.files[fi].rel,
            c
        ));
    }
    let mut notes = Vec::new();
    if walked.cut {
        notes.push(format!(
            "the folder is larger than the limits ({MAX_FILES} files, {} MB, {MAX_DEPTH} levels); only part of it was read",
            MAX_TOTAL_BYTES / (1024 * 1024)
        ));
    }
    if unread_time > 0 {
        notes.push(format!(
            "{unread_time} files were not read (fully) yet because of the time limit; asking again reads them"
        ));
    }
    if unread_cap > 0 {
        notes.push(format!(
            "{unread_cap} files were not read: the folder has more text than the limit; ask about a smaller folder"
        ));
    }
    if walked.too_large > 0 {
        notes.push(format!(
            "{} files are over 20 MB and were skipped",
            walked.too_large
        ));
    }
    if not_read > 0 {
        notes.push(format!("{not_read} files could not be read"));
    }
    for n in &notes {
        body.push_str(&format!("\n[{n}]"));
    }
    let (body, cut) = super::cap(&body, super::MAX_OUT_CHARS);
    Ok(Done {
        content: wrap_data(
            &format!("مقاطع من ملفات المجلد {}", t.shown()),
            &format!("Passages from the files of the folder {}", t.shown()),
            body,
        ),
        ui: json!({ "path": t.shown(), "query": question, "count": top.len(),
                    "truncated": cut || !notes.is_empty() }),
    })
}
