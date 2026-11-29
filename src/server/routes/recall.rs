//! «دفتر ليمون» helper: find the old messages of a chat (the ones folded into its notebook)
//! that best match the new question, so exact details come back. Hybrid search like the
//! assistants: BM25 always, plus bge-m3 vectors when that embedding model is installed.
//! Vectors are cached in memory per conversation. See `docs/API.md` (`/recall`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use axum::{Json, Router, extract::State, routing::post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::assistants::bm25::Bm25;
use crate::assistants::chunk::chunk_with;
use crate::assistants::embed;
use crate::assistants::index::{hybrid, select};
use crate::assistants::types::IndexedChunk;
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::storage::ConversationStore;

/// The helper embedding model (catalog id / Ollama tag).
const EMBED: &str = "bge-m3";
const CHUNK_CHARS: usize = 900;
const MAX_EXCERPT_CHARS: usize = 1200;
/// Cosine + keyword boost below this is not shown (vectors); BM25-only needs a word hit.
const MIN_SCORE: f32 = 0.45;
/// BM25-only mode: share of the question's weighted words a passage must contain.
const BM25_MIN_COVERAGE: f32 = 0.6;

/// conversation id → (chunk text → unit vector)
type Cache = HashMap<String, HashMap<String, Vec<f32>>>;
fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn router() -> Router<AppState> {
    Router::new().route("/recall", post(recall))
}

#[derive(Deserialize)]
struct RecallReq {
    conversation_id: String,
    query: String,
    /// Search messages[0..upto] (the folded part).
    upto: usize,
    #[serde(default = "default_k")]
    k: usize,
}
fn default_k() -> usize {
    3
}

/// Plain text of a stored message (user text + attachment text).
fn message_text(m: &Value) -> String {
    let mut s = m["content"].as_str().unwrap_or_default().to_string();
    if let Some(atts) = m["attachments"].as_array() {
        for a in atts {
            if let Some(c) = a["content"].as_str() {
                s.push_str("\n\n");
                s.push_str(a["name"].as_str().unwrap_or("file"));
                s.push_str(":\n");
                s.push_str(c);
            }
        }
    }
    s
}

/// Chunks of the folded messages: (role, text). Pure.
pub(crate) fn chunks_of(messages: &[Value], upto: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in messages.iter().take(upto) {
        let role = m["role"].as_str().unwrap_or("user");
        if role != "user" && role != "assistant" {
            continue;
        }
        let text = message_text(m);
        if text.trim().is_empty() {
            continue;
        }
        for c in chunk_with(&text, CHUNK_CHARS, 120) {
            out.push((role.to_string(), c));
        }
    }
    out
}

async fn recall(State(s): State<AppState>, Json(req): Json<RecallReq>) -> ApiResult<Json<Value>> {
    if !ConversationStore::valid_id(&req.conversation_id) {
        return Err(ApiError::bad_request("invalid id"));
    }
    let query = req.query.trim().to_string();
    let none = || Ok(Json(json!({ "excerpts": [], "mode": "none" })));
    if query.is_empty() || req.upto == 0 {
        return none();
    }
    let Some(conv) = s.store.get(&req.conversation_id)? else {
        return none();
    };
    let msgs = conv["messages"].as_array().cloned().unwrap_or_default();
    let pieces = chunks_of(&msgs, req.upto.min(msgs.len()));
    if pieces.is_empty() {
        return none();
    }
    let texts: Vec<String> = pieces.iter().map(|p| p.1.clone()).collect();
    let bm25 = Bm25::new(texts.iter().map(String::as_str));

    // Vectors (bge-m3) when installed; otherwise BM25 alone through zero-length vectors.
    let be = s.assistant_backend().await;
    let mut mode = "bm25";
    let mut qvec: Vec<f32> = Vec::new();
    let mut vecs: Vec<Vec<f32>> = vec![Vec::new(); texts.len()];
    if embed::is_installed(&be, EMBED).await == Some(true) {
        let missing: Vec<String> = {
            let c = cache().lock().unwrap();
            let known = c.get(&req.conversation_id);
            texts
                .iter()
                .filter(|t| known.is_none_or(|k| !k.contains_key(*t)))
                .cloned()
                .collect()
        };
        let new = embed::embed_batched(&be, EMBED, &missing).await;
        let q = embed::embed(&be, EMBED, std::slice::from_ref(&query)).await;
        if let (Ok(new), Ok(mut q)) = (new, q) {
            let mut c = cache().lock().unwrap();
            let entry = c.entry(req.conversation_id.clone()).or_default();
            for (t, v) in missing.into_iter().zip(new) {
                entry.insert(t, v);
            }
            for (i, t) in texts.iter().enumerate() {
                if let Some(v) = entry.get(t) {
                    vecs[i] = v.clone();
                }
            }
            qvec = q.pop().unwrap_or_default();
            mode = "hybrid";
        }
    }

    let top: Vec<usize> = if mode == "hybrid" {
        let chunks: Vec<IndexedChunk> = texts
            .iter()
            .zip(vecs)
            .enumerate()
            .map(|(i, (t, v))| IndexedChunk {
                doc_id: String::new(),
                i,
                kind: None,
                text: t.clone(),
                vec: v,
            })
            .collect();
        let cands = hybrid(
            &chunks,
            &bm25,
            &|_| true,
            std::slice::from_ref(&qvec),
            std::slice::from_ref(&query),
        );
        select(cands, req.k.clamp(1, 8), MIN_SCORE)
            .into_iter()
            .map(|(i, _)| i)
            .collect()
    } else {
        // Without vectors, a passage must hold most of the question's (idf-weighted) words.
        let lex = bm25.score(&crate::assistants::bm25::query_terms(&query));
        let mut ranked: Vec<(usize, f32)> = lex
            .bm25
            .iter()
            .copied()
            .enumerate()
            .filter(|&(i, s)| {
                s > 0.0 && lex.coverage.get(i).copied().unwrap_or(0.0) >= BM25_MIN_COVERAGE
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked
            .into_iter()
            .take(req.k.clamp(1, 8))
            .map(|x| x.0)
            .collect()
    };
    let excerpts: Vec<Value> = top
        .into_iter()
        .map(|i| {
            let (role, text) = &pieces[i];
            json!({ "role": role, "text": crate::engine::truncate(text, MAX_EXCERPT_CHARS) })
        })
        .collect();
    Ok(Json(json!({ "excerpts": excerpts, "mode": mode })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_skip_tools_and_respect_upto() {
        let msgs = vec![
            json!({ "role": "user", "content": "my code is BLUE-77", "attachments": [{ "name": "a.txt", "content": "file body" }] }),
            json!({ "role": "tool", "content": "ignored" }),
            json!({ "role": "assistant", "content": "ok" }),
            json!({ "role": "user", "content": "not folded yet" }),
        ];
        let c = chunks_of(&msgs, 3);
        assert_eq!(c.len(), 2);
        assert!(c[0].1.contains("BLUE-77") && c[0].1.contains("file body"));
        assert_eq!(c[1].0, "assistant");
    }
}
