//! Store tests: assistant.json round trip, id validation, and the full
//! add → search → remove → reindex flow against a fake `/api/embed` server.

use super::*;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::config::Settings;
use crate::engine::{BoxFut, ChatEvent, Engine, EngineKind, EngineStatus, ModelInfo, ModelSource};

fn temp_store() -> (AssistantStore, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lac-assistants-test-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    (AssistantStore::new(&dir), dir)
}

/// An in-memory [`Engine`] (Ollama-style model names). Embeddings are a
/// deterministic bag of keywords: each folded keyword hashes into one of 64
/// buckets (32 for the model `"other"`). Chat answers a rewrite prompt with a
/// standalone query and anything else with a small Markdown digest. The
/// chat model `"missing"` isn't installed. With `down`, every call fails.
struct FakeEngine {
    down: bool,
    models: Vec<&'static str>,
}

impl Engine for FakeEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Ollama
    }

    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async move {
            anyhow::ensure!(!self.down, "Ollama is not reachable");
            Ok(self
                .models
                .iter()
                .map(|id| ModelInfo {
                    id: id.to_string(),
                    source: ModelSource::Ollama,
                    size: None,
                    capabilities: None,
                    path: None,
                })
                .collect())
        })
    }

    fn ensure_running<'a>(&'a self, _model: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn chat_stream(
        &self,
        req: crate::engine::ChatRequest,
    ) -> BoxFut<'_, crate::engine::ChatStream> {
        Box::pin(async move {
            anyhow::ensure!(!self.down, "Ollama is not reachable");
            if req.model == "missing" {
                anyhow::bail!(
                    "Ollama: 404 Not Found: model \"missing\" not found, try pulling it first"
                );
            }
            assert_eq!(req.think, Some(false));
            let system = req.messages[0]["content"].as_str().unwrap_or_default();
            let reply = if system.contains("standalone search query") {
                "<think>x</think>Query: \"housing allowance for managers\"".to_string()
            } else {
                "## Overview
The handbook explains housing allowance and leave.

## Key facts and numbers
- Housing allowance: 25% of salary"
                    .to_string()
            };
            let half = (0..=reply.len() / 2)
                .rev()
                .find(|&i| reply.is_char_boundary(i))
                .unwrap();
            let events = vec![
                Ok(ChatEvent::Content {
                    text: reply[..half].to_string(),
                }),
                Ok(ChatEvent::Content {
                    text: reply[half..].to_string(),
                }),
                Ok(ChatEvent::Done {
                    finish_reason: None,
                    usage: None,
                    timings: None,
                }),
            ];
            Ok(futures_util::stream::iter(events).boxed())
        })
    }

    fn embed<'a>(&'a self, model: &'a str, input: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            anyhow::ensure!(!self.down, "Ollama is not reachable");
            let dim = if model.starts_with("other") { 32 } else { 64 };
            Ok(input
                .iter()
                .map(|t| {
                    let mut v = vec![0.0f32; dim];
                    for kw in index::keywords(t) {
                        let h = kw
                            .bytes()
                            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
                        v[h as usize % dim] += 1.0;
                    }
                    v
                })
                .collect())
        })
    }

    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async { Ok(EngineStatus::default()) })
    }
}

fn backend(down: bool) -> Backend {
    Backend(Arc::new(FakeEngine {
        down,
        models: vec!["bge-m3:latest", "other:latest", "m"],
    }))
}

async fn fake_ollama() -> Backend {
    backend(false)
}

#[test]
fn id_validation() {
    assert!(AssistantStore::valid_id("abc-DEF_123"));
    assert!(!AssistantStore::valid_id(""));
    assert!(!AssistantStore::valid_id("../etc"));
    assert!(!AssistantStore::valid_id("a/b"));
    assert!(!AssistantStore::valid_id("a\\b"));
    assert!(!AssistantStore::valid_id("مساعد"));
    assert!(!AssistantStore::valid_id(&"x".repeat(65)));
    let (store, dir) = temp_store();
    assert!(store.get("../x").unwrap().is_none());
    assert!(store.doc_text("ok", "../../secret").unwrap().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn assistant_json_round_trip_keeps_unknown_fields() {
    let src = json!({
        "id": "a1", "name": "مساعد", "future_field": { "x": [1, 2] },
        "docs": [{ "id": "d1", "name": "n.pdf", "kind": "file", "size": 10, "chunks": 2, "added_at": 5, "pinned": true }]
    });
    let a: Assistant = serde_json::from_value(src).unwrap();
    // Defaults for missing fields.
    assert!(a.strict);
    assert_eq!(a.embed_model, DEFAULT_EMBED_MODEL);
    assert_eq!(a.docs[0].kind, DocKind::File);
    let out = serde_json::to_value(&a).unwrap();
    assert_eq!(out["future_field"], json!({ "x": [1, 2] }));
    assert_eq!(out["docs"][0]["pinned"], json!(true));
    assert_eq!(out["name"], json!("مساعد"));
    let back: Assistant = serde_json::from_value(out).unwrap();
    assert_eq!(back, a);
}

#[test]
fn patch_distinguishes_null_and_absent_model() {
    let p: AssistantPatch = serde_json::from_value(json!({ "name": "x" })).unwrap();
    assert_eq!(p.model, None);
    let p: AssistantPatch = serde_json::from_value(json!({ "model": null })).unwrap();
    assert_eq!(p.model, Some(None));
    let p: AssistantPatch = serde_json::from_value(json!({ "model": "qwen3" })).unwrap();
    assert_eq!(p.model, Some(Some("qwen3".into())));
}

#[tokio::test]
async fn crud_and_list_order() {
    let (store, dir) = temp_store();
    assert!(
        store
            .create(NewAssistant {
                name: "  ".into(),
                ..Default::default()
            })
            .is_err()
    );
    let a = store
        .create(NewAssistant {
            name: "First".into(),
            ..Default::default()
        })
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = store
        .create(NewAssistant {
            name: "Second".into(),
            strict: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert!(!b.strict && a.strict);
    let names: Vec<_> = store
        .list()
        .unwrap()
        .assistants
        .into_iter()
        .map(|x| x.name)
        .collect();
    assert_eq!(names, ["Second", "First"]);

    std::thread::sleep(std::time::Duration::from_millis(5));
    let patch = AssistantPatch {
        instructions: Some("كن مختصرا".into()),
        ..Default::default()
    };
    let a2 = store.update(&a.id, patch).await.unwrap();
    assert_eq!(a2.instructions, "كن مختصرا");
    assert_eq!(store.list().unwrap().assistants[0].id, a.id);

    let err = store
        .update("nope", AssistantPatch::default())
        .await
        .unwrap_err();
    assert!(err.downcast_ref::<NotFound>().is_some());
    store.delete(&a.id).await.unwrap();
    store.delete(&a.id).await.unwrap(); // idempotent
    assert!(store.get(&a.id).unwrap().is_none());
    assert_eq!(store.list().unwrap().assistants.len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn add_search_remove_reindex() {
    let url = fake_ollama().await;
    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "KB".into(),
            ..Default::default()
        })
        .unwrap();

    let mut events = Vec::new();
    let note = store
        .add_document(
            &url,
            &a.id,
            "notes",
            DocInput::Note("عاصمة فرنسا هي باريس.\n\nThe secret code is ZX-4471.".into()),
            |p| events.push(p),
        )
        .await
        .unwrap();
    assert_eq!(note.kind, DocKind::Note);
    assert_eq!(note.chunks, 1);
    assert!(
        events
            .iter()
            .any(|p| p.status == "embedding" && p.done == 1 && p.total == 1)
    );

    let long = "Bananas are yellow fruit rich in potassium. ".repeat(60);
    let file = store
        .add_document(
            &url,
            &a.id,
            "fruit.txt",
            DocInput::File(long.into_bytes()),
            |_| {},
        )
        .await
        .unwrap();
    assert!(file.chunks > 1);
    assert!(
        store
            .add_document(&url, &a.id, "x.png", DocInput::File(vec![1, 2]), |_| {})
            .await
            .is_err()
    );
    assert!(
        store
            .add_document(&url, &a.id, "empty", DocInput::Note("  \n ".into()), |_| {})
            .await
            .is_err()
    );

    let r = store
        .search(&url, &a.id, "ما هي عاصمة فرنسا؟", None)
        .await
        .unwrap();
    assert_eq!(r[0].doc_name, "notes");
    assert!(r[0].text.contains("باريس"));
    let r = store
        .search(&url, &a.id, "bananas potassium", Some(2))
        .await
        .unwrap();
    assert!(r.len() <= 2 && r[0].doc_id == file.id);
    assert!(
        store
            .search(&url, &a.id, "", None)
            .await
            .unwrap()
            .is_empty()
    );

    // Persistence: a fresh store (empty cache) sees the same data.
    let store2 = AssistantStore::new(&dir);
    let st = store2.index_status(&a.id).await.unwrap();
    assert_eq!(st.chunks, 1 + file.chunks);
    assert!(!st.stale);
    assert_eq!(
        store2.doc_text(&a.id, &note.id).unwrap().unwrap(),
        "عاصمة فرنسا هي باريس.\n\nThe secret code is ZX-4471."
    );

    // Remove a doc: its chunks go away.
    store.remove_document(&a.id, &file.id).await.unwrap();
    assert!(
        store
            .remove_document(&a.id, &file.id)
            .await
            .unwrap_err()
            .downcast_ref::<NotFound>()
            .is_some()
    );
    assert_eq!(store.index_status(&a.id).await.unwrap().chunks, 1);
    assert!(
        store
            .search(&url, &a.id, "bananas potassium", None)
            .await
            .unwrap()
            .is_empty()
    );

    // Change embed model → stale → search refuses; reindex fixes it.
    store
        .update(
            &a.id,
            AssistantPatch {
                embed_model: Some("other".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(store.index_status(&a.id).await.unwrap().stale);
    let err = store.search(&url, &a.id, "فرنسا", None).await.unwrap_err();
    assert!(err.downcast_ref::<ReindexRequired>().is_some(), "{err:#}");
    let re = store.reindex(&url, &a.id, |_| {}).await.unwrap();
    assert_eq!(re.docs[0].chunks, 1);
    let st = store.index_status(&a.id).await.unwrap();
    assert!(!st.stale && st.dim == 32 && st.embed_model == "other");
    assert!(
        !store
            .search(&url, &a.id, "عاصمة فرنسا", None)
            .await
            .unwrap()
            .is_empty()
    );

    // Missing embed model → typed error, nothing recorded.
    store
        .update(
            &a.id,
            AssistantPatch {
                embed_model: Some("missing".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let err = store
        .add_document(
            &url,
            &a.id,
            "n2",
            DocInput::Note("hello there".into()),
            |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<ModelMissing>(),
        Some(&ModelMissing("missing".into()))
    );
    assert_eq!(
        err.to_string(),
        "embedding model 'missing' is not installed"
    );
    let after = store.get(&a.id).unwrap().unwrap();
    assert_eq!(after.docs.len(), 1);
    assert_eq!(
        std::fs::read_dir(dir.join(&a.id).join("docs"))
            .unwrap()
            .count(),
        1
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn size_limit_helpers() {
    assert!(check_doc_text_size("a.txt", MAX_DOC_TEXT_BYTES).is_ok());
    let e = check_doc_text_size("a.txt", MAX_DOC_TEXT_BYTES + 1).unwrap_err();
    assert!(e.to_string().contains("document too large"), "{e}");
    assert!(check_chunk_total(MAX_CHUNKS).is_ok());
    let e = check_chunk_total(MAX_CHUNKS + 1).unwrap_err();
    assert!(e.to_string().contains("knowledge base too large"), "{e}");
}

/// Both caps reject before any embedding call: the Ollama URL is
/// unreachable, so reaching `/api/embed` would fail with a different error.
#[tokio::test]
async fn oversized_doc_and_knowledge_base_are_rejected_before_embedding() {
    let dead = &backend(true);
    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "Big".into(),
            ..Default::default()
        })
        .unwrap();

    // 1) One document with more than 5 MB of text.
    let huge = "word ".repeat(MAX_DOC_TEXT_BYTES / 5 + 10);
    let err = store
        .add_document(dead, &a.id, "huge", DocInput::Note(huge), |_| {})
        .await
        .unwrap_err();
    assert!(err.downcast_ref::<TooLarge>().is_some(), "{err:#}");
    assert!(store.get(&a.id).unwrap().unwrap().docs.is_empty());
    let docs_dir = dir.join(&a.id).join("docs");
    assert_eq!(std::fs::read_dir(&docs_dir).unwrap().count(), 0);

    // 2) A knowledge base already at the chunk cap.
    let full = Index {
        version: index::INDEX_VERSION,
        embed_model: a.embed_model.clone(),
        dim: 0,
        chunks: (0..MAX_CHUNKS)
            .map(|i| IndexedChunk {
                doc_id: "old".into(),
                i,
                kind: None,
                text: String::new(),
                vec: Vec::new(),
            })
            .collect(),
    };
    store.save_index(&a.id, full).await.unwrap();
    let err = store
        .add_document(
            dead,
            &a.id,
            "one more",
            DocInput::Note("small note".into()),
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(err.downcast_ref::<TooLarge>().is_some(), "{err:#}");
    assert!(store.get(&a.id).unwrap().unwrap().docs.is_empty());
    assert_eq!(std::fs::read_dir(&docs_dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// Retrieval eval corpus: an Arabic FAQ, an English handbook, a dense Arabic
/// policy paragraph and an off-topic recipe (the corpus `MIN_SCORE` was first
/// tuned on).
const EVAL_DOCS: &[(&str, &str)] = &[
    (
        "faq_ar",
        "س: ما هي سياسة الإرجاع؟\n\nج: يمكن إرجاع المنتجات خلال 14 يومًا من تاريخ الشراء مع الفاتورة، بشرط أن تكون غير مستعملة وفي علبتها الأصلية. لا تُقبل إعادة المنتجات المستعملة.\n\n\
         س: كم تكلفة الشحن؟\n\nج: الشحن داخل بغداد خلال يوم واحد بتكلفة 5,000 دينار، وإلى باقي المحافظات خلال ثلاثة أيام بتكلفة 8,000 دينار.\n\n\
         س: ما هي أوقات الدوام؟\n\nج: نعمل يوميًا من التاسعة صباحًا حتى التاسعة مساءً ما عدا يوم الجمعة حيث نفتح من الثانية ظهرًا.",
    ),
    (
        "handbook_en",
        "# Employee handbook\n\n## Transport allowance\n\nEvery full-time employee receives a monthly transport allowance of 75,000 Iraqi dinars, paid with the salary at the end of each month.\n\n\
         ## Annual leave\n\nEmployees are entitled to 21 days of paid annual leave per year. Leave requests must be submitted to the manager two weeks in advance.\n\n\
         ## Working from home\n\nRemote work is allowed up to two days per week after the probation period of three months, with the manager's approval.",
    ),
    (
        "policy_ar",
        "سياسة الموظفين: يبدأ الدوام الرسمي في الساعة الثامنة صباحًا وينتهي في الرابعة عصرًا من الأحد إلى الخميس.              تُحتسب ساعات العمل الإضافية بأجر ونصف عن كل ساعة بعد موافقة المدير المباشر. يحق للموظف الحصول على عشرة أيام إجازة مرضية سنويًا بشرط تقديم تقرير طبي معتمد.              يلتزم الموظفون بالزي الرسمي طوال أيام الأسبوع، ويُسمح بالملابس غير الرسمية يوم الخميس فقط.              يتوفر موقف سيارات مجاني للموظفين في الطابق السفلي من المبنى، وتُصرف بطاقة الدخول من قسم الموارد البشرية.",
    ),
    (
        "cooking_en",
        "To make hummus, blend two cups of cooked chickpeas with tahini, lemon juice, garlic and a little salt until smooth, then drizzle olive oil on top.",
    ),
];

/// (question, Some(substring of the relevant chunk) | None = out of scope)
const EVAL_QS: &[(&str, Option<&str>)] = &[
    ("ما هي سياسة الإرجاع؟", Some("14 يومًا")),
    ("هل يمكن إرجاع منتج مستعمل؟", Some("14 يومًا")),
    ("كم تكلفة الشحن إلى البصرة؟", Some("8,000")),
    ("متى تفتحون يوم الجمعة؟", Some("الجمعة")),
    ("What is the return policy?", Some("14 يومًا")),
    ("How much does shipping cost?", Some("8,000")),
    ("What are your opening hours?", Some("الجمعة")),
    ("كم بدل النقل الشهري للموظف؟", Some("75,000")),
    ("كم يوم إجازة سنوية يحصل عليها الموظف؟", Some("21 days")),
    ("هل يمكنني العمل من المنزل؟", Some("Remote work")),
    (
        "How much is the monthly transport allowance?",
        Some("75,000"),
    ),
    ("How many days of annual leave do I get?", Some("21 days")),
    ("How do I make hummus?", Some("hummus")),
    ("What is the overtime pay rate?", Some("بأجر ونصف")),
    ("Is there a dress code?", Some("بأجر ونصف")),
    ("هل يوجد موقف سيارات للموظفين؟", Some("بأجر ونصف")),
    ("How many sick days are allowed?", Some("بأجر ونصف")),
    ("Can I park my car at the office?", Some("بأجر ونصف")),
    ("What is the capital of France?", None),
    ("ما هي عاصمة فرنسا؟", None),
    ("من فاز بكأس العالم 2018؟", None),
    ("How do I bake a chocolate cake?", None),
    ("ما هو سعر صرف الدولار اليوم؟", None),
    ("Who is the CEO of the company?", None),
    ("اكتب لي قصيدة عن البحر", None),
];

/// Lexical corpus: an order status list with codes, Arabic spelling variants
/// and a copy of two base documents.
const EVAL_DOCS_LEX: &[(&str, &str)] = &[
    (
        "orders_ar",
        "## حالة الطلبات\n\nالطلب ZX-4471 شُحن إلى الموصل بتاريخ ٢٠٢٤/٠٣/١٢ وسيصل خلال يومين.\n\n\
         ## المسؤول عن المبيعات\n\nمسؤول المبيعات في الفرع هو الأستاذ كرار، ويمكن التواصل معه عبر الرقم الداخلي 214.\n\n\
         ## رئاسة الفرع\n\nرئيس الفرع هو السيد حيدر، ويستقبل المراجعين يوم الثلاثاء فقط.",
    ),
    ("handbook_en", EVAL_DOCS[1].1),
    ("faq_ar", EVAL_DOCS[0].1),
];
const EVAL_QS_LEX: &[(&str, Option<&str>)] = &[
    ("ما حالة الطلب ZX-4471؟", Some("ZX-4471")),
    ("اين وصل zx4471", Some("ZX-4471")),
    ("من مسئول المبيعات؟", Some("مسؤول المبيعات")),
    ("من هو رئيس الفرع؟", Some("رئيس الفرع")),
    ("ما رقم تحويلة كرار؟", Some("214")),
    (
        "What is the monthly transport allowance in dinars?",
        Some("75,000"),
    ),
    ("كم عدد أيام الاجازه السنويه", Some("21 days")),
    ("ما هو لون السماء؟", None),
    ("Who won the football match yesterday?", None),
];

struct EvalRow {
    want: Option<&'static str>,
    old_kept: Vec<usize>,
    new_kept: Vec<usize>,
}

/// Run every question against the chunks of `docs` with the old scoring
/// (cosine + keyword overlap, `old_min`) and the new hybrid one; print a table
/// and a summary. Returns (recall old, recall new, relevant questions,
/// near-misses old, near-misses new, out-of-scope questions).
async fn run_eval(
    label: &str,
    be: &Backend,
    model: &str,
    docs: &[(&str, &str)],
    qs: &'static [(&'static str, Option<&'static str>)],
    old_min: f32,
) -> (usize, usize, usize, usize, usize, usize) {
    let mut texts: Vec<String> = Vec::new();
    for (_, text) in docs {
        texts.extend(chunk::chunk(text));
    }
    let cvecs = embed::embed_batched(be, model, &texts)
        .await
        .expect("embed chunks");
    let questions: Vec<String> = qs.iter().map(|q| q.0.to_string()).collect();
    let qvecs = embed::embed_batched(be, model, &questions)
        .await
        .expect("embed questions");
    let chunks: Vec<IndexedChunk> = texts
        .iter()
        .zip(cvecs)
        .enumerate()
        .map(|(i, (t, v))| IndexedChunk {
            doc_id: "d".into(),
            i,
            kind: None,
            text: t.clone(),
            vec: v,
        })
        .collect();
    let bm = bm25::Bm25::new(chunks.iter().map(|c| c.text.as_str()));
    println!(
        "== {label}: {} chunks, {} questions",
        chunks.len(),
        qs.len()
    );
    let mut rows = Vec::new();
    for ((q, want), qv) in qs.iter().zip(&qvecs) {
        let kw = index::keywords(q);
        let old: Vec<(usize, f32)> = chunks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    i,
                    index::dot(&c.vec, qv) + index::keyword_boost(&kw, &c.text),
                )
            })
            .collect();
        let old_kept: Vec<usize> = index::top_k_from(old.clone(), 5, old_min)
            .into_iter()
            .map(|x| x.0)
            .collect();
        let cands = index::hybrid(
            &chunks,
            &bm,
            &|_| true,
            std::slice::from_ref(qv),
            &[q.to_string()],
        );
        let new_scores: Vec<(usize, f32)> = cands.iter().map(|c| (c.i, c.score)).collect();
        let new_kept: Vec<usize> = index::select(cands, 5, index::MIN_SCORE)
            .into_iter()
            .map(|x| x.0)
            .collect();
        let best = |s: &[(usize, f32)], rel: bool| {
            s.iter()
                .filter(|(i, _)| want.is_some_and(|w| chunks[*i].text.contains(w)) == rel)
                .map(|x| x.1)
                .fold(f32::MIN, f32::max)
        };
        let verdict = |kept: &[usize]| match want {
            Some(w) if kept.iter().any(|&i| chunks[i].text.contains(w)) => "found",
            Some(_) => "MISSED",
            None if kept.is_empty() => "dropped",
            None => "near-miss",
        };
        println!(
            "old {:9} new {:9} | relevant old {:.3} new {:.3} | others old {:.3} new {:.3} | kept {}/{} | {q}",
            verdict(&old_kept),
            verdict(&new_kept),
            best(&old, true),
            best(&new_scores, true),
            best(&old, false),
            best(&new_scores, false),
            old_kept.len(),
            new_kept.len(),
        );
        rows.push(EvalRow {
            want: *want,
            old_kept,
            new_kept,
        });
    }
    let hit = |r: &EvalRow, kept: &[usize]| {
        r.want
            .is_some_and(|w| kept.iter().any(|&i| chunks[i].text.contains(w)))
    };
    let rel = rows.iter().filter(|r| r.want.is_some()).count();
    let oos = rows.len() - rel;
    let old_found = rows.iter().filter(|r| hit(r, &r.old_kept)).count();
    let new_found = rows.iter().filter(|r| hit(r, &r.new_kept)).count();
    let old_near = rows
        .iter()
        .filter(|r| r.want.is_none() && !r.old_kept.is_empty())
        .count();
    let new_near = rows
        .iter()
        .filter(|r| r.want.is_none() && !r.new_kept.is_empty())
        .count();
    println!(
        "SUMMARY {label}: recall@5 old {old_found}/{rel} new {new_found}/{rel}; out-of-scope passed on (near-miss) old {old_near}/{oos} new {new_near}/{oos}"
    );
    (old_found, new_found, rel, old_near, new_near, oos)
}

async fn retrieval_eval(be: Backend, model: &str) {
    let (of, nf, rel, on, nn, oos) =
        run_eval("base corpus", &be, model, EVAL_DOCS, EVAL_QS, 0.42).await;
    assert!(nf >= of, "recall dropped: {of} -> {nf} of {rel}");
    assert!(nn <= on, "near-misses grew: {on} -> {nn} of {oos}");
    let (of, nf, rel, on, nn, oos) = run_eval(
        "lexical corpus",
        &be,
        model,
        EVAL_DOCS_LEX,
        EVAL_QS_LEX,
        0.42,
    )
    .await;
    assert!(nf >= of, "recall dropped: {of} -> {nf} of {rel}");
    assert!(nn <= on, "near-misses grew: {on} -> {nn} of {oos}");
}

/// Retrieval eval against the real `bge-m3` in Ollama (needs it pulled):
/// `cargo test retrieval_eval_live -- --ignored --nocapture --test-threads 1`
/// (`OLLAMA_URL` overrides `http://127.0.0.1:11434`). Prints, per question,
/// the verdict and best relevant/other scores of the old scoring (cosine +
/// keyword overlap, 0.42) and the new hybrid one, then a summary (recall@5
/// and out-of-scope questions that still pass on passages).
#[tokio::test]
#[ignore]
async fn retrieval_eval_live() {
    let url = std::env::var("OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let settings = Settings {
        ollama_url: url,
        ..Settings::default()
    };
    let engine = crate::engine::ollama::OllamaEngine::new(
        crate::engine::ollama::Ollama::new(),
        Arc::new(tokio::sync::RwLock::new(settings)),
    );
    retrieval_eval(Backend(engine), "bge-m3").await;
}

/// The same eval through the bundled engine: needs `LEMON_TEST_ENGINE_DIR`
/// (folder with llama-server.exe) and `LEMON_TEST_EMBED_GGUF` (a bge-m3 GGUF,
/// any quantisation).
#[tokio::test]
#[ignore]
async fn retrieval_eval_live_llama() {
    use crate::engine::llama::{LlamaConfig, LlamaEngine};
    let gguf = PathBuf::from(
        std::env::var_os("LEMON_TEST_EMBED_GGUF").expect("set LEMON_TEST_EMBED_GGUF"),
    );
    let tmp = std::env::temp_dir().join(format!("lemon-eval-{}", new_id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = LlamaConfig {
        engine_dir: PathBuf::from(
            std::env::var_os("LEMON_TEST_ENGINE_DIR").expect("set LEMON_TEST_ENGINE_DIR"),
        ),
        model_dirs: vec![(ModelSource::User, gguf.parent().unwrap().to_path_buf())],
        state_file: tmp.join("engine.json"),
        log_file: tmp.join("engine.log"),
    };
    let http = crate::engine::ollama::Ollama::new().http().clone();
    let engine = LlamaEngine::new(
        cfg,
        Arc::new(tokio::sync::RwLock::new(Settings::default())),
        http,
    );
    retrieval_eval(Backend(engine.clone()), "bge-m3").await;
    engine.unload().await.unwrap();
    let _ = std::fs::remove_dir_all(tmp);
}

/// An index written by the old chunker (no `version`) is stale: search asks
/// for a re-index, and re-indexing rebuilds it with the current version.
#[tokio::test]
async fn old_index_version_requires_reindex() {
    let url = fake_ollama().await;
    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "Old".into(),
            ..Default::default()
        })
        .unwrap();
    let doc = store
        .add_document(
            &url,
            &a.id,
            "faq",
            DocInput::Note("Returns are accepted within 14 days with the receipt.".into()),
            |_| {},
        )
        .await
        .unwrap();
    // Rewrite index.json the way v2.1.0 wrote it (no "version" field).
    let path = dir.join(&a.id).join("index.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("version");
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();

    let store2 = AssistantStore::new(&dir);
    assert!(store2.index_status(&a.id).await.unwrap().stale);
    let err = store2
        .search(&url, &a.id, "returns", None)
        .await
        .unwrap_err();
    assert!(err.downcast_ref::<ReindexRequired>().is_some(), "{err:#}");
    let re = store2.reindex(&url, &a.id, |_| {}).await.unwrap();
    assert_eq!(re.docs[0].id, doc.id);
    assert!(!store2.index_status(&a.id).await.unwrap().stale);
    let r = store2
        .search(&url, &a.id, "returns 14 days", None)
        .await
        .unwrap();
    assert_eq!(r[0].doc_id, doc.id);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn corrupt_assistant_json_is_backed_up_and_skipped() {
    let (store, dir) = temp_store();
    let good = store
        .create(NewAssistant {
            name: "Good".into(),
            ..Default::default()
        })
        .unwrap();
    let bad = store
        .create(NewAssistant {
            name: "Bad".into(),
            ..Default::default()
        })
        .unwrap();
    let bad_file = dir.join(&bad.id).join("assistant.json");
    std::fs::write(&bad_file, b"{ \"name\": \"Bad\", oops").unwrap();

    let list = store.list().unwrap();
    assert_eq!(list.assistants.len(), 1);
    assert_eq!(list.assistants[0].id, good.id);
    assert_eq!(list.corrupt, vec![bad.id.clone()]);
    assert!(!bad_file.exists());
    let backups: Vec<_> = std::fs::read_dir(dir.join(&bad.id))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("assistant.json.corrupt-"))
        .collect();
    assert_eq!(backups.len(), 1);
    // Next time it is simply gone (no repeated warning).
    let list = store.list().unwrap();
    assert_eq!(list.assistants.len(), 1);
    assert!(list.corrupt.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn embed_model_installed_check() {
    let be = backend(false);
    assert_eq!(embed::is_installed(&be, "bge-m3").await, Some(true));
    assert_eq!(embed::is_installed(&be, "bge-m3:latest").await, Some(true));
    assert_eq!(
        embed::is_installed(&be, "nomic-embed-text").await,
        Some(false)
    );
    // Unreachable engine: unknown, not "missing".
    assert_eq!(embed::is_installed(&backend(true), "bge-m3").await, None);

    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "E".into(),
            embed_model: Some("nomic-embed-text".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        store.missing_embed_model(&be, &a.id).await.as_deref(),
        Some("nomic-embed-text")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn latest_tag_is_the_same_embed_model() {
    assert!(same_model("bge-m3", "bge-m3:latest"));
    assert!(same_model(" bge-m3:latest", "bge-m3"));
    assert!(!same_model("bge-m3", "bge-m3:567m"));
    // A GGUF of the same model (bundled engine) is the same logical model.
    assert!(same_model("bge-m3", "bge-m3-Q8_0.gguf"));
    assert!(same_model("bge-m3.gguf", "bge-m3:latest"));
    assert!(!same_model("bge-m3", "nomic-embed-text-v1.5.f16.gguf"));
    let a = Assistant {
        embed_model: "bge-m3".into(),
        ..Default::default()
    };
    let idx = Index {
        version: index::INDEX_VERSION,
        embed_model: "bge-m3:latest".into(),
        dim: 1,
        chunks: vec![IndexedChunk {
            doc_id: "x".into(),
            ..Default::default()
        }],
    };
    assert!(!is_stale(&a, &idx));
    let other = Index {
        embed_model: "nomic-embed-text".into(),
        ..idx
    };
    assert!(is_stale(&a, &other));
}

#[tokio::test]
async fn deep_mode_digest_context_and_cleanup() {
    use super::deep::{AppDefaults, ChatTurn, ContextRequest, KIND_DIGEST};
    let url = fake_ollama().await;
    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "HR".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(a.deep, "new assistants get deep understanding");
    let text = (1..=12)
        .map(|i| format!("## Section {i}\nRule {i}: housing allowance grade {i} is {} dollars per month for staff.", i * 100))
        .collect::<Vec<_>>()
        .join("\n\n");
    let doc = store
        .add_document(
            &url,
            &a.id,
            "handbook.md",
            DocInput::File(text.into_bytes()),
            |_| {},
        )
        .await
        .unwrap();
    assert!(doc.chunks >= 2);
    assert!(doc.chars.unwrap() > 100);

    // Digest: generated, saved, embedded; the index stays consistent.
    let never = || false;
    let job = digest::DigestJob {
        model: "m",
        num_ctx: 8192,
        cancelled: &never,
    };
    let mut events = Vec::new();
    let mut results = Vec::new();
    let a2 = store
        .digest_documents(
            &url,
            &a.id,
            None,
            false,
            &job,
            |p| events.push(p),
            |d, _, r| {
                results.push((
                    d.to_string(),
                    r.map(|m| m.status).map_err(|e| e.to_string()),
                ))
            },
        )
        .await
        .unwrap();
    assert_eq!(results, vec![(doc.id.clone(), Ok("ok".to_string()))]);
    assert!(
        events
            .iter()
            .any(|p| p.status == "digesting" && p.done == 1)
    );
    let meta = a2.docs[0].digest.clone().unwrap();
    assert!(meta.chunks >= 1 && meta.chars > 20 && meta.model == "m");
    assert!(
        store
            .digest_text(&a.id, &doc.id)
            .unwrap()
            .unwrap()
            .contains("25%")
    );
    let st = store.index_status(&a.id).await.unwrap();
    assert_eq!(st.digest_chunks, meta.chunks);
    assert!(!st.stale);
    // Nothing left to do without force.
    let mut n = 0;
    store
        .digest_documents(&url, &a.id, None, false, &job, |_| {}, |_, _, _| n += 1)
        .await
        .unwrap();
    assert_eq!(n, 0);

    // /search never returns digest chunks.
    let r = store
        .search(&url, &a.id, "housing allowance overview handbook", Some(50))
        .await
        .unwrap();
    assert!(r.iter().all(|x| !x.text.contains("## Overview")));

    // Context: rewritten follow-up, full digest first, expanded passages.
    let app = AppDefaults {
        num_ctx: 8192,
        think: false,
        default_model: Some("m".into()),
    };
    let turn = |r: &str, c: &str| ChatTurn {
        role: r.into(),
        content: c.into(),
    };
    let req = ContextRequest {
        messages: vec![
            turn("user", "What is the housing allowance for grade 3?"),
            turn("assistant", "It is 300 dollars per month."),
            turn("user", "and for managers?"),
        ],
        ..Default::default()
    };
    let ctx = store.context(&url, &a.id, req.clone(), &app).await.unwrap();
    assert_eq!(ctx.rewrite, "done");
    assert_eq!(
        ctx.rewritten.as_deref(),
        Some("housing allowance for managers")
    );
    // Message, rewrite, and previous question + message.
    assert_eq!(ctx.queries.len(), 3);
    assert_eq!(
        ctx.queries[2],
        "What is the housing allowance for grade 3?
and for managers?"
    );
    assert_eq!(ctx.num_ctx, deep::DEEP_NUM_CTX);
    assert!(ctx.think);
    assert!(!ctx.passages.is_empty());
    assert_eq!(ctx.passages[0].kind, KIND_DIGEST);
    assert!(ctx.passages[0].full_digest);
    assert!(ctx.used_tokens <= ctx.budget_tokens);
    assert!(ctx.passages.iter().any(|p| p.expanded));
    // Second call: cached rewrite.
    let ctx2 = store.context(&url, &a.id, req, &app).await.unwrap();
    assert_eq!(ctx2.rewrite, "cached");

    // Edited digest replaces the chunks; reindex keeps them.
    let d = store
        .save_digest(
            &url,
            &a.id,
            &doc.id,
            "## Overview\nEdited.\n\n## Facts\n- One\n\n## More\n- Two",
        )
        .await
        .unwrap();
    assert_eq!(d.digest.as_ref().unwrap().status, "edited");
    let after = store.reindex(&url, &a.id, |_| {}).await.unwrap();
    assert_eq!(
        after.docs[0].digest.as_ref().unwrap().chunks,
        d.digest.as_ref().unwrap().chunks
    );
    assert!(!store.index_status(&a.id).await.unwrap().stale);

    // A missing chat model: the digest fails, the document stays indexed and
    // the previous digest is kept.
    let job_missing = digest::DigestJob {
        model: "missing",
        num_ctx: 8192,
        cancelled: &never,
    };
    let mut errs = Vec::new();
    store
        .digest_documents(
            &url,
            &a.id,
            Some(&doc.id),
            true,
            &job_missing,
            |_| {},
            |_, _, r| errs.push(r.is_err()),
        )
        .await
        .unwrap();
    assert_eq!(errs, vec![true]);
    let a3 = store.get(&a.id).unwrap().unwrap();
    assert_eq!(a3.docs[0].digest.as_ref().unwrap().status, "edited");
    // Cancelled before any work: nothing is digested.
    let yes = || true;
    let job_cancel = digest::DigestJob {
        model: "m",
        num_ctx: 8192,
        cancelled: &yes,
    };
    let mut calls = 0;
    store
        .digest_documents(
            &url,
            &a.id,
            None,
            true,
            &job_cancel,
            |_| {},
            |_, _, _| calls += 1,
        )
        .await
        .unwrap();
    assert_eq!(calls, 0);

    // Clearing the digest removes its chunks; deleting the doc removes files.
    store.save_digest(&url, &a.id, &doc.id, "  ").await.unwrap();
    assert_eq!(store.index_status(&a.id).await.unwrap().digest_chunks, 0);
    store
        .save_digest(&url, &a.id, &doc.id, "## X\nY")
        .await
        .unwrap();
    store.remove_document(&a.id, &doc.id).await.unwrap();
    assert!(store.digest_text(&a.id, &doc.id).unwrap().is_none());
    assert_eq!(store.index_status(&a.id).await.unwrap().chunks, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn old_assistants_load_with_deep_off_and_digest_failure_is_recorded() {
    let url = fake_ollama().await;
    let (store, dir) = temp_store();
    // An assistant.json written by v2.1.1 (no deep fields).
    let id = "old1";
    std::fs::create_dir_all(dir.join(id).join("docs")).unwrap();
    std::fs::write(
        dir.join(id).join("assistant.json"),
        r#"{"id":"old1","name":"Old","strict":true,"embed_model":"bge-m3","docs":[]}"#,
    )
    .unwrap();
    let a = store.get(id).unwrap().unwrap();
    assert!(!a.deep && a.num_ctx.is_none() && a.think.is_none());
    let a = store
        .update(
            id,
            serde_json::from_value(json!({ "deep": true, "num_ctx": 999999, "think": false }))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(a.deep);
    assert_eq!(a.num_ctx, Some(deep::MAX_NUM_CTX));
    assert_eq!(a.think, Some(false));
    let a = store
        .update(
            id,
            serde_json::from_value(json!({ "num_ctx": null, "think": null })).unwrap(),
        )
        .await
        .unwrap();
    assert!(a.num_ctx.is_none() && a.think.is_none());

    let doc = store
        .add_document(
            &url,
            id,
            "n",
            DocInput::Note("Some note text about parking. ".repeat(20)),
            |_| {},
        )
        .await
        .unwrap();
    let never = || false;
    let job = digest::DigestJob {
        model: "missing",
        num_ctx: 8192,
        cancelled: &never,
    };
    let mut errs = Vec::new();
    store
        .digest_documents(
            &url,
            id,
            None,
            false,
            &job,
            |_| {},
            |_, _, r| errs.push(format!("{:#}", r.unwrap_err())),
        )
        .await
        .unwrap();
    assert!(errs[0].contains("not installed"), "{errs:?}");
    let a = store.get(id).unwrap().unwrap();
    let g = a.docs[0].digest.as_ref().unwrap();
    assert_eq!(g.status, "failed");
    assert!(g.error.as_deref().unwrap().contains("not installed"));
    // A failed digest doesn't make the index stale and search still works.
    assert!(!store.index_status(id).await.unwrap().stale);
    let r = store.search(&url, id, "parking note", None).await.unwrap();
    assert_eq!(r[0].doc_id, doc.id);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tiny_documents_get_no_digest() {
    let url = fake_ollama().await;
    let (store, dir) = temp_store();
    let a = store
        .create(NewAssistant {
            name: "Tiny".into(),
            ..Default::default()
        })
        .unwrap();
    let doc = store
        .add_document(
            &url,
            &a.id,
            "n",
            DocInput::Note("الرمز البريدي هو 10011.".into()),
            |_| {},
        )
        .await
        .unwrap();
    let never = || false;
    let job = digest::DigestJob {
        model: "m",
        num_ctx: 8192,
        cancelled: &never,
    };
    let mut results = Vec::new();
    store
        .digest_documents(
            &url,
            &a.id,
            None,
            false,
            &job,
            |_| {},
            |_, _, r| results.push(r.map(|m| m.status).map_err(|e| e.to_string())),
        )
        .await
        .unwrap();
    assert_eq!(results, vec![Ok(digest::STATUS_SHORT.to_string())]);
    assert!(store.digest_text(&a.id, &doc.id).unwrap().is_none());
    let st = store.index_status(&a.id).await.unwrap();
    assert_eq!(st.digest_chunks, 0);
    assert!(!st.stale);
    // Not offered again, and a re-index keeps the "short" state.
    let mut n = 0;
    store
        .digest_documents(&url, &a.id, None, false, &job, |_| {}, |_, _, _| n += 1)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let after = store.reindex(&url, &a.id, |_| {}).await.unwrap();
    assert_eq!(
        after.docs[0].digest.as_ref().unwrap().status,
        digest::STATUS_SHORT
    );
    assert!(digest::needs_digest(&"x".repeat(digest::MIN_DIGEST_CHARS)));
    assert!(!digest::needs_digest("  short  "));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn windows_pack_seeds_searches_and_is_read_only() {
    use super::winkb;
    let (store, dir) = temp_store();
    let be = backend(false);
    let a = store.ensure_windows_pack(&be, |_| {}).await.unwrap();
    assert_eq!(a.id, winkb::ASSISTANT_ID);
    assert!(winkb::is_builtin(&a));
    assert_eq!(a.docs.len(), winkb::articles().len());
    assert!(a.docs.iter().all(|d| d.chunks > 0));
    let wifi = a.docs.iter().find(|d| d.id == "wifi-connect").unwrap();
    assert_eq!(
        wifi.extra.get("settings_uri").and_then(Value::as_str),
        Some("ms-settings:network-wifi")
    );
    assert!(!store.index_status(&a.id).await.unwrap().stale);

    // Enabling again with an unchanged pack does nothing (same timestamps).
    let again = store.ensure_windows_pack(&be, |_| {}).await.unwrap();
    assert_eq!(again.updated_at, a.updated_at);

    // A pack changed by an app update (other hash) is re-seeded.
    let mut old = store.get(&a.id).unwrap().unwrap();
    old.extra.insert("pack_hash".into(), json!("old"));
    store.write(&old).unwrap();
    let fresh = store.ensure_windows_pack(&be, |_| {}).await.unwrap();
    assert_eq!(fresh.extra["pack_hash"], json!(winkb::pack_hash()));

    // Read-only: texts and documents refuse edits; the model choice is allowed.
    let patch = AssistantPatch {
        name: Some("x".into()),
        instructions: Some("y".into()),
        strict: Some(false),
        model: Some(Some("m".into())),
        ..Default::default()
    };
    let u = store.update(&a.id, patch).await.unwrap();
    assert_eq!(u.name, "مساعد ويندوز");
    assert!(u.strict);
    assert_eq!(u.model.as_deref(), Some("m"));
    let e = store
        .add_document(&be, &a.id, "n.txt", DocInput::Note("hello".into()), |_| {})
        .await
        .unwrap_err();
    assert!(e.downcast_ref::<winkb::ReadOnly>().is_some());
    let e = store
        .remove_document(&a.id, "wifi-connect")
        .await
        .unwrap_err();
    assert!(e.downcast_ref::<winkb::ReadOnly>().is_some());
    // Removing the whole assistant (= disabling it) is allowed.
    store.delete(&a.id).await.unwrap();
    assert!(store.get(&a.id).unwrap().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn windows_pack_that_failed_to_index_is_not_up_to_date() {
    use super::winkb;
    let (store, dir) = temp_store();
    // The engine fails while embedding: the pack must not look ready.
    assert!(
        store
            .ensure_windows_pack(&backend(true), |_| {})
            .await
            .is_err()
    );
    let a = store.get(winkb::ASSISTANT_ID).unwrap();
    assert_eq!(winkb::status_json(a.as_ref())["up_to_date"], false);
    // The next try with a working engine seeds it.
    let a = store
        .ensure_windows_pack(&backend(false), |_| {})
        .await
        .unwrap();
    assert!(a.docs.iter().all(|d| d.chunks > 0));
    assert_eq!(winkb::status_json(Some(&a))["up_to_date"], true);

    // A refresh after an app update that fails keeps it marked as outdated.
    let mut old = store.get(&a.id).unwrap().unwrap();
    old.extra.insert("pack_hash".into(), json!("old"));
    store.write(&old).unwrap();
    assert!(
        store
            .ensure_windows_pack(&backend(true), |_| {})
            .await
            .is_err()
    );
    let a = store.get(winkb::ASSISTANT_ID).unwrap();
    assert_eq!(winkb::status_json(a.as_ref())["up_to_date"], false);
    let _ = std::fs::remove_dir_all(dir);
}
