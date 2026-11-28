//! Hybrid retrieval over the indexed chunks: cosine similarity (dot product of
//! unit vectors) and BM25 ([`super::bm25`]) fused with reciprocal rank
//! fusion (RRF, k = 60) for the order, and a calibrated score for admission.
//!
//! - **Order**: each query contributes a cosine ranking and a BM25 ranking;
//!   a chunk's RRF is the sum of `1 / (60 + rank)` over those lists.
//! - **Score** (what the API and UI show, and what [`MIN_SCORE`] and
//!   [`RELATIVE_WINDOW`] apply to): `cosine + KEYWORD_BOOST * coverage`, where
//!   coverage is the idf-weighted share of the query's (normalised, stemmed)
//!   words the chunk contains. With several queries (deep mode) the best
//!   query counts. Exact names, codes and numbers therefore pass even when
//!   the embedding similarity is mediocre, and the lexical side understands
//!   Arabic spelling variants (InstaFind's normaliser).

#[cfg(test)]
use std::collections::HashSet;

use super::bm25::{Bm25, query_terms};
#[cfg(test)]
use super::types::Index;
use super::types::IndexedChunk;

/// Version of the chunking/index format. Bump it when [`super::chunk`] or the
/// scoring changes in a way that needs new chunks: older indexes report
/// `stale` and are rebuilt. 2 = structural chunker (v2.1.1); 3 = hybrid
/// retrieval with InstaFind's normaliser (Lemon 3.0): the index is rebuilt once
/// so the stored chunks and the BM25 words are in step with the new scoring.
pub const INDEX_VERSION: u32 = 3;

/// Default number of passages returned.
pub const DEFAULT_K: usize = 5;
/// Default minimum score (`cosine + KEYWORD_BOOST * coverage`).
///
/// Tuned on `bge-m3` with `tests::retrieval_eval_live` (and `_llama`: AR/EN
/// questions vs an Arabic FAQ, an English handbook, a dense 550-char Arabic
/// policy paragraph and an off-topic recipe, chunked by [`super::chunk`]; plus
/// a lexical corpus with order codes and hamza spellings). Best scores, same
/// for the Ollama F16 and the bundled Q8_0 model within ±0.01:
///
/// | question → knowledge                         | relevant  | best other |
/// |----------------------------------------------|-----------|------------|
/// | AR → AR FAQ («ما هي سياسة الإرجاع؟»)          | 0.71–0.82 | ≤ 0.56     |
/// | EN → AR FAQ ("What is the return policy?")   | 0.65–0.67 | ≤ 0.54     |
/// | AR → EN handbook («كم بدل النقل الشهري؟»)     | 0.61–0.69 | ≤ 0.70     |
/// | EN → EN handbook                             | 0.80–0.87 | ≤ 0.57     |
/// | EN → dense AR paragraph ("overtime rate?")   | 0.50–0.72 | ≤ 0.64     |
/// | code / spelling variant (ZX-4471, مسئول)      | 0.58–0.83 | ≤ 0.37     |
/// | unrelated (capital of France, World Cup, poem)| –        | 0.27–0.38  |
/// | near-miss (chocolate cake, dollar rate)       | –        | 0.43–0.44  |
///
/// 0.42 (cosine + word overlap, before 3.0) let the two near-misses through;
/// 0.46 drops them and still keeps the weakest relevant hit (0.50) with a
/// margin. Anything that still passes is answered "not in knowledge" in
/// strict mode.
pub const MIN_SCORE: f32 = 0.46;
/// Results scoring more than this below the best result are dropped, so a
/// clear hit isn't padded with loosely related chunks (same size as the
/// maximum keyword boost, so a boosted hit can't push out a semantic one).
pub const RELATIVE_WINDOW: f32 = 0.15;
/// Score added when the chunk contains every (idf-weighted) query word; scaled
/// by the share of them it has ([`super::bm25::Lexical::coverage`]).
pub const KEYWORD_BOOST: f32 = 0.15;

/// Dot product (= cosine similarity for unit vectors).
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Constant of reciprocal rank fusion: `rrf = Σ 1 / (RRF_K + rank)`.
pub const RRF_K: f32 = 60.0;

/// One chunk that has a score for the query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cand {
    /// Index into the chunk list.
    pub i: usize,
    /// `cosine + KEYWORD_BOOST * coverage` (best over the queries).
    pub score: f32,
    /// Reciprocal rank fusion of the cosine and BM25 rankings (all queries).
    pub rrf: f32,
}

/// Add `1 / (RRF_K + rank)` to `rrf` for the chunks in `ranked` (best first).
fn add_rrf(rrf: &mut [f32], ranked: &[usize]) {
    for (r, &i) in ranked.iter().enumerate() {
        rrf[i] += 1.0 / (RRF_K + r as f32 + 1.0);
    }
}

/// Score every chunk accepted by `include` for `queries` (`qvecs[q]` is the
/// unit embedding of `queries[q]`). Chunks whose vector size differs from the
/// query vector's are skipped, like in the cosine-only search before.
pub fn hybrid(
    chunks: &[IndexedChunk],
    bm25: &Bm25,
    include: &dyn Fn(&IndexedChunk) -> bool,
    qvecs: &[Vec<f32>],
    queries: &[String],
) -> Vec<Cand> {
    let n = chunks.len();
    let mut score = vec![f32::MIN; n];
    let mut rrf = vec![0.0f32; n];
    let usable = |i: usize| bm25.chunks() == n && include(&chunks[i]);
    for (qv, q) in qvecs.iter().zip(queries) {
        let lex = bm25.score(&query_terms(q));
        let mut cos_rank: Vec<(usize, f32)> = Vec::new();
        for (i, c) in chunks.iter().enumerate() {
            if !usable(i) || c.vec.len() != qv.len() {
                continue;
            }
            let cos = dot(&c.vec, qv);
            let s = cos + KEYWORD_BOOST * lex.coverage.get(i).copied().unwrap_or(0.0);
            score[i] = score[i].max(s);
            cos_rank.push((i, cos));
        }
        cos_rank.sort_by(|a, b| b.1.total_cmp(&a.1));
        add_rrf(&mut rrf, &cos_rank.iter().map(|x| x.0).collect::<Vec<_>>());
        let mut lex_rank: Vec<(usize, f32)> = cos_rank
            .iter()
            .map(|&(i, _)| (i, lex.bm25.get(i).copied().unwrap_or(0.0)))
            .filter(|x| x.1 > 0.0)
            .collect();
        lex_rank.sort_by(|a, b| b.1.total_cmp(&a.1));
        add_rrf(&mut rrf, &lex_rank.iter().map(|x| x.0).collect::<Vec<_>>());
    }
    (0..n)
        .filter(|&i| score[i] > f32::MIN)
        .map(|i| Cand {
            i,
            score: score[i],
            rrf: rrf[i],
        })
        .collect()
}

/// Keep the candidates with `score >= min_score` and within
/// [`RELATIVE_WINDOW`] of the best score, best RRF first, at most `k`.
/// Returns `(chunk index, score)`.
pub fn select(mut cands: Vec<Cand>, k: usize, min_score: f32) -> Vec<(usize, f32)> {
    cands.retain(|c| c.score >= min_score);
    let best = cands.iter().map(|c| c.score).fold(f32::MIN, f32::max);
    cands.retain(|c| c.score >= best - RELATIVE_WINDOW);
    cands.sort_by(|a, b| b.rrf.total_cmp(&a.rrf).then(b.score.total_cmp(&a.score)));
    cands.truncate(k);
    cands.into_iter().map(|c| (c.i, c.score)).collect()
}

/// Fold a char for keyword matching: lowercase, unify Arabic letter variants;
/// `None` drops it (Arabic diacritics and tatweel).
#[cfg(test)]
fn fold(c: char) -> Option<char> {
    match c {
        '\u{064B}'..='\u{0652}' | '\u{0670}' | '\u{0640}' => None,
        'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
        'ى' => Some('ي'),
        'ة' => Some('ه'),
        'ؤ' => Some('و'),
        'ئ' => Some('ي'),
        // Arabic-Indic digits → ASCII.
        '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10),
        '۰'..='۹' => char::from_digit(c as u32 - '۰' as u32, 10),
        _ => c.to_lowercase().next(),
    }
}

/// Keywords of a text: alphanumeric words, folded; words shorter than 2 chars
/// are skipped unless they contain a digit.
#[cfg(test)]
pub fn keywords(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut word = String::new();
    let mut flush = |w: &mut String| {
        if w.chars().count() >= 2 || w.chars().any(|c| c.is_ascii_digit()) {
            out.insert(std::mem::take(w));
        } else {
            w.clear();
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() || ('\u{064B}'..='\u{0652}').contains(&c) || c == '\u{0640}' {
            if let Some(f) = fold(c) {
                word.push(f);
            }
        } else if !word.is_empty() {
            flush(&mut word);
        }
    }
    if !word.is_empty() {
        flush(&mut word);
    }
    out
}

/// Boost in `[0, KEYWORD_BOOST]`: the fraction of query keywords present in the chunk.
#[cfg(test)]
pub fn keyword_boost(query_kw: &HashSet<String>, chunk_text: &str) -> f32 {
    if query_kw.is_empty() {
        return 0.0;
    }
    let chunk_kw = keywords(chunk_text);
    let hits = query_kw.iter().filter(|k| chunk_kw.contains(*k)).count();
    KEYWORD_BOOST * hits as f32 / query_kw.len() as f32
}

/// Indices into `index.chunks` with their combined score, best first:
/// `score = cosine + keyword_boost`, keeping at most `k` with `score >= min_score`.
#[cfg(test)]
pub fn top_k(
    index: &Index,
    query_vec: &[f32],
    query: &str,
    k: usize,
    min_score: f32,
) -> Vec<(usize, f32)> {
    let qkw = keywords(query);
    let scored: Vec<(usize, f32)> = index
        .chunks
        .iter()
        .enumerate()
        .filter(|(_, c)| c.vec.len() == query_vec.len())
        .map(|(i, c)| (i, dot(&c.vec, query_vec) + keyword_boost(&qkw, &c.text)))
        .collect();
    top_k_from(scored, k, min_score)
}

/// Best first; keep at most `k` with `score >= min_score` and within
/// [`RELATIVE_WINDOW`] of the best score.
#[cfg(test)]
pub fn top_k_from(mut scored: Vec<(usize, f32)>, k: usize, min_score: f32) -> Vec<(usize, f32)> {
    scored.retain(|&(_, s)| s >= min_score);
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    if let Some(&(_, best)) = scored.first() {
        scored.retain(|&(_, s)| s >= best - RELATIVE_WINDOW);
    }
    scored.truncate(k);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistants::embed::normalize;
    use crate::assistants::types::IndexedChunk;

    fn chunk(text: &str, mut vec: Vec<f32>) -> IndexedChunk {
        normalize(&mut vec);
        IndexedChunk {
            doc_id: "d".into(),
            i: 0,
            kind: None,
            text: text.into(),
            vec,
        }
    }

    fn index() -> Index {
        Index {
            version: INDEX_VERSION,
            embed_model: "m".into(),
            dim: 3,
            chunks: vec![
                chunk("alpha", vec![1.0, 0.0, 0.0]),
                chunk("beta", vec![0.9, 0.1, 0.0]),
                chunk("gamma", vec![0.0, 1.0, 0.0]),
                chunk("delta", vec![0.5, 0.5, 0.0]),
                chunk("wrong dim", vec![1.0, 0.0]),
            ],
        }
    }

    #[test]
    fn ordering_threshold_and_k() {
        let idx = index();
        // Query between alpha and delta: alpha 0.92, beta 0.95, delta 0.92, gamma 0.38.
        let q = [0.92, 0.38, 0.0];
        let r = top_k(&idx, &q, "", 10, 0.35);
        let order: Vec<usize> = r.iter().map(|x| x.0).collect();
        // gamma is within the threshold but far below the best; wrong dim skipped.
        assert_eq!(order.len(), 3);
        assert_eq!(order[0], 1);
        assert!(!order.contains(&2) && !order.contains(&4));
        assert!(r.windows(2).all(|w| w[0].1 >= w[1].1));
        assert_eq!(top_k(&idx, &q, "", 2, 0.35).len(), 2);
        assert!(top_k(&idx, &q, "", 5, 1.01).is_empty());
    }

    #[test]
    fn relative_window_drops_far_results() {
        let scored = vec![(0, 0.80), (1, 0.70), (2, 0.66), (3, 0.50), (4, 0.30)];
        let r = top_k_from(scored, 10, 0.42);
        assert_eq!(r, vec![(0, 0.80), (1, 0.70), (2, 0.66)]);
        // Weak best: everything near it stays, the threshold still applies.
        let r = top_k_from(vec![(0, 0.45), (1, 0.43), (2, 0.40)], 10, 0.42);
        assert_eq!(r, vec![(0, 0.45), (1, 0.43)]);
        assert!(top_k_from(vec![(0, 0.2)], 10, 0.42).is_empty());
    }

    #[test]
    fn keyword_boost_lifts_exact_match() {
        let idx = index();
        let q = [0.0, 1.0, 0.0];
        // gamma 1.0; alpha 0 (+0.15 boost) stays far below the best.
        assert!(top_k(&idx, &q, "alpha", 5, 0.1).iter().all(|x| x.0 != 0));
        // Alone (no strong hit), the boost alone can lift it over a low threshold.
        let r = top_k_from(
            vec![(0, keyword_boost(&keywords("alpha"), "alpha"))],
            5,
            0.1,
        );
        assert_eq!(r.len(), 1);
        // Boost reorders near-ties: "beta" (0.994) + boost beats "alpha" (1.0).
        let r = top_k(&idx, &[1.0, 0.0, 0.0], "beta", 5, 0.35);
        assert_eq!(r[0].0, 1);
    }

    #[test]
    fn keywords_fold_arabic_and_numbers() {
        let kw = keywords("ما هي عاصِمةُ «فرنسا»؟ رقم ٤٢ و A-7");
        assert!(kw.contains("عاصمه"));
        assert!(kw.contains("فرنسا"));
        assert!(kw.contains("42"));
        assert!(kw.contains("7"));
        assert!(!kw.contains("و")); // single letter dropped
        let q = keywords("أحمد 2024");
        assert!((keyword_boost(&q, "كتب احمد هذا في عام 2024.") - KEYWORD_BOOST).abs() < 1e-6);
        assert!((keyword_boost(&q, "Ahmed in 2024") - KEYWORD_BOOST / 2.0).abs() < 1e-6);
        assert_eq!(keyword_boost(&HashSet::new(), "anything"), 0.0);
    }
}
