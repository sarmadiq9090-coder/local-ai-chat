//! BM25 over the normalised words of the chunks (the lexical half of the
//! hybrid retrieval in [`super::index`]).
//!
//! Text goes through InstaFind's normaliser (`vendor/fk-normalize`: hamza
//! seats, tashkeel, tatweel, Persian/Kurdish letters, Arabic-Indic digits,
//! case) and a light stemmer (Arabic article/conjunction prefixes and the
//! common plural/pronoun endings, English plural `s`), so «الإرجاع» finds
//! «إرجاع» and «المنتجات» finds «منتج». The query side also asks InstaFind's
//! `query_forms`/`document_forms` for the other spellings a word may have
//! (مسئول = مسؤول, رئيس = ريس, گ = ق); these count half as much.
//!
//! The index is an inverted index built from the chunk texts; it is rebuilt
//! when the chunk list changes (see `AssistantStore::bm25_for`) and is never
//! stored on disk.

use std::collections::HashMap;

use super::normalize::{document_forms, normalize, query_forms};

/// Okapi BM25 parameters (the usual defaults).
const K1: f32 = 1.2;
const B: f32 = 0.75;
/// How much an alternative spelling of a query word counts.
const ALT_WEIGHT: f32 = 0.5;
/// Most alternative spellings kept per query word.
const MAX_ALTS: usize = 4;

/// Question and function words that say nothing about a passage (normalised
/// and stemmed like the words they are compared with). Dropped from queries
/// only; the documents keep them.
const STOP_WORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "of",
    "is",
    "are",
    "was",
    "were",
    "be",
    "to",
    "in",
    "on",
    "at",
    "for",
    "and",
    "or",
    "with",
    "by",
    "from",
    "as",
    "it",
    "its",
    "this",
    "that",
    "what",
    "which",
    "who",
    "how",
    "when",
    "where",
    "why",
    "do",
    "doe",
    "did",
    "can",
    "i",
    "you",
    "we",
    "they",
    "my",
    "your",
    "there",
    "me",
    "ما",
    "ماذا",
    "من",
    "هو",
    "هي",
    "هل",
    "كم",
    "في",
    "علي",
    "الي",
    "عن",
    "مع",
    "او",
    "ان",
    "هذا",
    "هذه",
    "ذلك",
    "التي",
    "الذي",
    "كان",
    "كيف",
    "لماذا",
    "متي",
    "اين",
    "اي",
    "انا",
    "انت",
    "نحن",
    "هم",
    "لا",
    "ثم",
    "قد",
    "كل",
];

/// Arabic prefixes stripped from a word (longest first); at least 3 letters stay.
const AR_PREFIXES: &[&str] = &["وال", "بال", "كال", "فال", "ال", "لل"];
/// Arabic endings stripped from a word (longest first); at least 3 letters stay.
/// ة is ه after normalisation, so «سياسة» and «سياسات» both give «سياس».
const AR_SUFFIXES: &[&str] = &["ات", "ون", "ين", "ان", "ها", "هم", "ه"];

fn is_arabic(w: &str) -> bool {
    w.chars()
        .next()
        .is_some_and(|c| ('\u{0600}'..='\u{06FF}').contains(&c))
}

/// A normalised word reduced to its stem (see the module notes).
fn stem(w: &str) -> String {
    if w == "الله" {
        w.to_string()
    } else if is_arabic(w) {
        let mut s = w;
        for p in AR_PREFIXES {
            if let Some(rest) = s.strip_prefix(p)
                && rest.chars().count() >= 3
            {
                s = rest;
                break;
            }
        }
        for suf in AR_SUFFIXES {
            if let Some(rest) = s.strip_suffix(suf)
                && rest.chars().count() >= 3
            {
                s = rest;
                break;
            }
        }
        s.to_string()
    } else if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") {
        w[..w.len() - 1].to_string()
    } else {
        w.to_string()
    }
}

/// The searchable words of a text: normalised, split on anything that is not a
/// letter or digit, stemmed; one-letter words are dropped unless they are digits.
pub fn tokens(text: &str) -> Vec<String> {
    normalize(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2 || w.chars().any(|c| c.is_ascii_digit()))
        .map(stem)
        .collect()
}

/// One word of a query with the other spellings it may have in a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryTerm {
    pub term: String,
    pub alts: Vec<String>,
}

/// The words of a query, deduplicated, each with its alternative spellings.
pub fn query_terms(query: &str) -> Vec<QueryTerm> {
    let mut out: Vec<QueryTerm> = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        let Some(term) = tokens(raw).pop() else {
            continue;
        };
        if STOP_WORDS.contains(&term.as_str()) {
            continue;
        }
        if out.iter().any(|q| q.term == term) {
            continue;
        }
        let mut alts: Vec<String> = Vec::new();
        let norm = normalize(raw);
        for f in query_forms(raw).into_iter().chain(document_forms(&norm)) {
            for a in tokens(&f) {
                if a != term && !alts.contains(&a) {
                    alts.push(a);
                }
            }
        }
        alts.truncate(MAX_ALTS);
        out.push(QueryTerm { term, alts });
    }
    out
}

/// Inverted index with BM25 statistics.
#[derive(Debug, Default)]
pub struct Bm25 {
    /// term → (chunk, term frequency)
    postings: HashMap<String, Vec<(u32, u32)>>,
    /// Words per chunk.
    len: Vec<u32>,
    avg_len: f32,
}

/// Lexical scores of one query for every chunk.
#[derive(Clone, Debug, Default)]
pub struct Lexical {
    /// BM25 (0 = no query word in the chunk).
    pub bm25: Vec<f32>,
    /// Share of the query's words (weighted by idf) the chunk contains, 0..=1.
    pub coverage: Vec<f32>,
}

impl Bm25 {
    pub fn new<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut postings: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
        let mut len = Vec::new();
        for (i, text) in texts.enumerate() {
            let toks = tokens(text);
            len.push(toks.len() as u32);
            let mut tf: HashMap<&str, u32> = HashMap::new();
            for t in &toks {
                *tf.entry(t.as_str()).or_default() += 1;
            }
            for (t, n) in tf {
                postings
                    .entry(t.to_string())
                    .or_default()
                    .push((i as u32, n));
            }
        }
        let total: u64 = len.iter().map(|&l| u64::from(l)).sum();
        let avg_len = if len.is_empty() {
            0.0
        } else {
            total as f32 / len.len() as f32
        };
        Self {
            postings,
            len,
            avg_len,
        }
    }

    pub fn chunks(&self) -> usize {
        self.len.len()
    }

    fn idf(&self, df: usize) -> f32 {
        let n = self.len.len() as f32;
        let df = df as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    /// BM25 and idf-weighted coverage of `terms` for every chunk. A word counts
    /// through its best spelling (an alternative at half weight).
    pub fn score(&self, terms: &[QueryTerm]) -> Lexical {
        let n = self.len.len();
        let mut bm25 = vec![0.0f32; n];
        let mut cov = vec![0.0f32; n];
        let mut total_w = 0.0f32;
        for qt in terms {
            let main = self.postings.get(&qt.term);
            // A word the knowledge base never uses weighs as much as a rare one.
            let w = self.idf(main.map_or(0, Vec::len)).max(1e-3);
            total_w += w;
            // chunk → (best bm25 contribution, weight factor of the spelling that gave it)
            let mut best: HashMap<u32, (f32, f32)> = HashMap::new();
            let spellings =
                std::iter::once((&qt.term, 1.0f32)).chain(qt.alts.iter().map(|a| (a, ALT_WEIGHT)));
            for (sp, factor) in spellings {
                let Some(post) = self.postings.get(sp) else {
                    continue;
                };
                let idf = self.idf(post.len());
                for &(c, tf) in post {
                    let tf = tf as f32;
                    let dl = self.len[c as usize] as f32;
                    let norm = 1.0 - B + B * dl / self.avg_len.max(1.0);
                    let s = factor * idf * tf * (K1 + 1.0) / (tf + K1 * norm);
                    let e = best.entry(c).or_insert((0.0, 0.0));
                    if s > e.0 {
                        *e = (s, factor);
                    }
                }
            }
            for (c, (s, factor)) in best {
                bm25[c as usize] += s;
                cov[c as usize] += w * factor;
            }
        }
        if total_w > 0.0 {
            cov.iter_mut().for_each(|c| *c = (*c / total_w).min(1.0));
        }
        Lexical {
            bm25,
            coverage: cov,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_arabic_and_english() {
        let t = |s: &str| tokens(s);
        assert_eq!(t("الإرجاع"), t("إرجاع"));
        assert_eq!(t("المنتجات"), t("منتج"));
        assert_eq!(t("للموظفين"), t("موظف"));
        assert_eq!(t("سياسة"), t("سياسات"));
        assert_eq!(t("Days"), t("day"));
        assert_eq!(t("class"), vec!["class"]);
        // Short words are not eaten.
        assert_eq!(t("الله"), vec!["الله"]);
        // Hamza seats, tashkeel and Indic digits.
        assert_eq!(t("مَسْؤُول"), t("مسوول"));
        assert_eq!(t("٤٢"), vec!["42"]);
        assert!(t("a 7 x").contains(&"7".to_string()));
    }

    #[test]
    fn query_alternatives_follow_instafind_forms() {
        let q = query_terms("مسئول المبيعات");
        assert_eq!(q.len(), 2);
        // «مسئول» is normalised «مسيول» and is also written «مسوول».
        assert!(q[0].alts.contains(&tokens("مسوول")[0]), "{q:?}");
        // The same word twice is one term.
        assert_eq!(query_terms("شحن الشحن").len(), 1);
    }

    fn corpus() -> Bm25 {
        Bm25::new(
            [
                "يمكن إرجاع المنتجات خلال 14 يومًا من تاريخ الشراء مع الفاتورة",
                "الشحن داخل بغداد خلال يوم واحد بتكلفة 5,000 دينار",
                "Employees receive 21 days of paid annual leave",
                "To make hummus blend chickpeas with tahini",
            ]
            .into_iter(),
        )
    }

    #[test]
    fn scores_rank_the_matching_chunk_first() {
        let b = corpus();
        assert_eq!(b.chunks(), 4);
        let best = |q: &str| {
            let s = b.score(&query_terms(q));
            let (i, _) = s
                .bm25
                .iter()
                .enumerate()
                .max_by(|a, c| a.1.total_cmp(c.1))
                .unwrap();
            (i, s.bm25[i], s.coverage[i])
        };
        assert_eq!(best("سياسة الإرجاع").0, 0);
        assert_eq!(best("كم تكلفة الشحن").0, 1);
        assert_eq!(best("annual leave days").0, 2);
        assert_eq!(best("how to make hummus").0, 3);
        // A query that shares nothing scores zero everywhere.
        let none = b.score(&query_terms("capital of France"));
        assert!(none.bm25.iter().all(|&s| s == 0.0));
        assert!(none.coverage.iter().all(|&s| s == 0.0));
        // Full coverage for a query contained in the chunk.
        assert!(best("annual leave").2 > 0.99);
    }

    #[test]
    fn empty_corpus_and_query() {
        let b = Bm25::new(std::iter::empty());
        assert_eq!(b.score(&query_terms("x y")).bm25.len(), 0);
        let b = corpus();
        let s = b.score(&query_terms("؟ !"));
        assert!(s.bm25.iter().all(|&v| v == 0.0));
    }
}
