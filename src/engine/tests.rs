//! Local integration tests for the engines. All `#[ignore]`: they need the
//! pinned llama.cpp build and a GGUF on disk (or a local Ollama). Run with
//!
//! ```text
//! set LEMON_TEST_ENGINE_DIR=<folder with llama-server.exe>   (tools/fetch_engine.py --out)
//! set LEMON_TEST_GGUF=<path>\Qwen3.5-0.8B-Q4_K_M.gguf
//! set LEMON_TEST_EMBED_GGUF=<path>\bge-m3.gguf               (optional)
//! set LEMON_TEST_OLLAMA_MODEL=qwen3:8b                        (Ollama tests)
//! cargo test engine::tests -- --ignored --nocapture --test-threads 1
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::RwLock;

use super::llama::{LlamaConfig, LlamaEngine};
use super::ollama::{Ollama, OllamaEngine};
use super::{ChatEvent, ChatRequest, Engine, ModelSource};
use crate::config::Settings;

fn env_path(key: &str) -> PathBuf {
    PathBuf::from(
        std::env::var_os(key).unwrap_or_else(|| panic!("set {key} (see engine/tests.rs)")),
    )
}

fn http() -> reqwest::Client {
    Ollama::new().http().clone()
}

/// An engine over the test engine folder, with the GGUFs' folders as model dirs.
fn llama(models: &[PathBuf]) -> (Arc<LlamaEngine>, PathBuf) {
    let tmp = std::env::temp_dir().join(format!("lemon-engine-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = LlamaConfig {
        engine_dir: env_path("LEMON_TEST_ENGINE_DIR"),
        model_dirs: models
            .iter()
            .map(|m| (ModelSource::User, m.parent().unwrap().to_path_buf()))
            .collect(),
        state_file: tmp.join("engine.json"),
        log_file: tmp.join("engine.log"),
    };
    let settings = Settings {
        num_ctx: 4096,
        ..Settings::default()
    };
    (
        LlamaEngine::new(cfg, Arc::new(RwLock::new(settings)), http()),
        tmp,
    )
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

/// Stream one short answer; returns (content, time to first token, Done event).
async fn stream_20(engine: &dyn Engine, model: &str) -> (String, Duration, ChatEvent) {
    let req = ChatRequest {
        model: model.into(),
        messages: vec![
            json!({"role": "system", "content": "أنت مساعد مفيد. أجب بالعربية."}),
            json!({"role": "user", "content": "اكتب فقرة قصيرة عن الليمون."}),
        ],
        temperature: Some(0.7),
        max_tokens: Some(20),
        num_ctx: None,
        tools: None,
        think: Some(false),
    };
    let start = Instant::now();
    let mut s = engine.chat_stream(req).await.unwrap();
    let (mut text, mut ttft, mut done) = (String::new(), None, None);
    while let Some(ev) = s.next().await {
        match ev.unwrap() {
            ChatEvent::Content { text: t } => {
                ttft.get_or_insert_with(|| start.elapsed());
                text.push_str(&t);
            }
            ev @ ChatEvent::Done { .. } => done = Some(ev),
            _ => {}
        }
    }
    (text, ttft.expect("no content"), done.expect("no Done"))
}

fn vram_used_mib() -> Option<String> {
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader"])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[tokio::test]
#[ignore = "needs the pinned engine and a GGUF (LEMON_TEST_ENGINE_DIR, LEMON_TEST_GGUF)"]
async fn llama_streams_then_unloads_when_idle() {
    let gguf = env_path("LEMON_TEST_GGUF");
    let (engine, tmp) = llama(std::slice::from_ref(&gguf));
    let model = file_name(&gguf);
    eprintln!("devices: {:?}", engine.devices().await);
    eprintln!("VRAM before: {:?}", vram_used_mib());

    let t = Instant::now();
    engine.ensure_running(&model).await.unwrap();
    eprintln!("cold start (load + /health): {:?}", t.elapsed());
    eprintln!("VRAM loaded: {:?}", vram_used_mib());
    let status = engine.status().await.unwrap();
    assert!(status.running && status.available, "{status:?}");
    eprintln!("flash attention: {:?}", status.flash_attn);

    let (text, ttft, done) = stream_20(engine.as_ref(), &model).await;
    eprintln!("answer: {text}\nTTFT {ttft:?}\n{done:?}");
    let ChatEvent::Done { usage, timings, .. } = done else {
        unreachable!()
    };
    assert_eq!(usage.unwrap()["completion_tokens"], 20);
    assert!(timings.unwrap()["predicted_per_second"].as_f64().unwrap() > 0.0);
    // Second request reuses the system-prompt prefix from the slot cache.
    let (_, ttft2, done2) = stream_20(engine.as_ref(), &model).await;
    let ChatEvent::Done { timings, .. } = done2 else {
        unreachable!()
    };
    let cached = timings.unwrap()["cache_n"].as_u64().unwrap_or(0);
    eprintln!("second TTFT {ttft2:?}, cached prompt tokens {cached}");
    assert!(cached > 0, "prompt cache not used");

    // Idle unload after 1 minute without requests.
    engine.set_idle_override(Duration::from_secs(60));
    let idle_start = Instant::now();
    while engine.status().await.unwrap().running {
        assert!(
            idle_start.elapsed() < Duration::from_secs(120),
            "not unloaded"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    eprintln!("unloaded after {:?} idle", idle_start.elapsed());
    assert!(idle_start.elapsed() >= Duration::from_secs(59));
    eprintln!("VRAM after unload: {:?}", vram_used_mib());
    // The next request starts it again.
    let (text, _, _) = stream_20(engine.as_ref(), &model).await;
    assert!(!text.is_empty());
    engine.unload().await.unwrap();
    assert!(!engine.status().await.unwrap().running);
    let log = std::fs::read_to_string(tmp.join("engine.log")).unwrap();
    assert!(
        log.contains("listening on http://127.0.0.1:"),
        "child output is logged"
    );
    let _ = std::fs::remove_dir_all(tmp);
}

#[tokio::test]
#[ignore = "needs the pinned engine and LEMON_TEST_EMBED_GGUF (bge-m3)"]
async fn llama_embeds_in_order() {
    let gguf = env_path("LEMON_TEST_EMBED_GGUF");
    let (engine, tmp) = llama(std::slice::from_ref(&gguf));
    let model = file_name(&gguf);
    let input = vec![
        "الليمون فاكهة حمضية".to_string(),
        "Lemons are citrus fruits".to_string(),
        "برنامج لتشغيل الذكاء الاصطناعي".to_string(),
    ];
    let t = Instant::now();
    let v = engine.embed(&model, input).await.unwrap();
    eprintln!(
        "3 embeddings (incl. start) in {:?}, dim {}",
        t.elapsed(),
        v[0].len()
    );
    assert_eq!(v.len(), 3);
    assert_eq!(v[0].len(), 1024);
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    // Same meaning across languages is closer than an unrelated sentence.
    assert!(
        dot(&v[0], &v[1]) > dot(&v[0], &v[2]),
        "{} {}",
        dot(&v[0], &v[1]),
        dot(&v[0], &v[2])
    );
    assert_eq!(
        engine.status().await.unwrap().embed_model.as_deref(),
        Some(model.as_str())
    );
    engine.unload().await.unwrap();
    let _ = std::fs::remove_dir_all(tmp);
}

/// Child half of the Job Object test: starts the engine, prints its PID, waits.
#[tokio::test]
#[ignore = "helper, started by llama_child_dies_with_lemon"]
async fn job_helper() {
    if std::env::var_os("LEMON_JOB_HELPER").is_none() {
        return;
    }
    let gguf = env_path("LEMON_TEST_GGUF");
    let (engine, _tmp) = llama(std::slice::from_ref(&gguf));
    engine.ensure_running(&file_name(&gguf)).await.unwrap();
    println!("ENGINE_PID={}", engine.chat_pid().await.unwrap());
    tokio::time::sleep(Duration::from_secs(300)).await;
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

#[cfg(windows)]
#[test]
#[ignore = "needs the pinned engine and a GGUF (LEMON_TEST_ENGINE_DIR, LEMON_TEST_GGUF)"]
fn llama_child_dies_with_lemon() {
    use std::io::BufRead;
    // "Lemon" here is a copy of this test binary running `job_helper`.
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "engine::tests::job_helper",
            "--ignored",
            "--exact",
            "--nocapture",
        ])
        .env("LEMON_JOB_HELPER", "1")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let out = std::io::BufReader::new(helper.stdout.take().unwrap());
    let pid: u32 = out
        .lines()
        .map_while(Result::ok)
        .find_map(|l| {
            l.strip_prefix("ENGINE_PID=")
                .map(|p| p.trim().parse().unwrap())
        })
        .expect("helper printed no engine PID");
    assert!(pid_alive(pid));
    // Hard kill (TerminateProcess), as Task Manager's "End task" would.
    let t = Instant::now();
    helper.kill().unwrap();
    helper.wait().unwrap();
    while pid_alive(pid) {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "llama-server {pid} outlived Lemon"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!(
        "llama-server {pid} gone {:?} after the parent was killed",
        t.elapsed()
    );
}

fn ollama_engine() -> Arc<OllamaEngine> {
    OllamaEngine::new(Ollama::new(), Arc::new(RwLock::new(Settings::default())))
}

#[tokio::test]
#[ignore = "needs a local Ollama with LEMON_TEST_OLLAMA_MODEL pulled"]
async fn ollama_streams_over_openai_api() {
    let model = std::env::var("LEMON_TEST_OLLAMA_MODEL").unwrap_or("qwen3:8b".into());
    let engine = ollama_engine();
    engine.ensure_running(&model).await.unwrap();
    let models = engine.models().await.unwrap();
    assert!(models.iter().any(|m| m.id == model), "{models:?}");
    let t = Instant::now();
    let (text, ttft, done) = stream_20(engine.as_ref(), &model).await;
    eprintln!(
        "ollama answer: {text}\nTTFT {ttft:?} (total {:?})\n{done:?}",
        t.elapsed()
    );
    let ChatEvent::Done { usage, .. } = done else {
        unreachable!()
    };
    assert!(usage.unwrap()["completion_tokens"].as_u64().unwrap() <= 20);
    assert!(engine.status().await.unwrap().available);
    engine.unload().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a local Ollama with bge-m3 pulled"]
async fn ollama_embeds() {
    let engine = ollama_engine();
    let v = engine
        .embed("bge-m3", vec!["مرحبا".into(), "hello".into()])
        .await
        .unwrap();
    assert_eq!((v.len(), v[0].len()), (2, 1024));
}

#[test]
fn tool_template_errors_are_recognised() {
    use super::{is_tool_args_error, is_tool_template_error};
    for e in [
        "500 Internal Server Error: tools param requires --jinja flag",
        "400 Bad Request: this model does not support tools",
        "500: Unsupported param: tools",
        "500: error rendering chat template with tools",
    ] {
        assert!(is_tool_template_error(e), "{e}");
    }
    let args = "500: Failed to parse tool call arguments as JSON";
    assert!(is_tool_args_error(args) && !is_tool_template_error(args));
    for e in [
        "context size exceeded",
        "400 Bad Request: something else",
        "template not found",
    ] {
        assert!(!is_tool_template_error(e), "{e}");
    }
}
