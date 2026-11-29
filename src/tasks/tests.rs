//! Task runner tests with a scripted engine (no model): steps until done,
//! persistence, pause/resume, cancel during a card, recovery after a restart,
//! taint passed to each step.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

use super::*;
use crate::engine::{ChatEvent, ChatStream, EngineKind, EngineStatus, ModelInfo};
use crate::tools::instafind::Hit;
use crate::tools::{Ctx, Search};

struct Script {
    rounds: Mutex<VecDeque<Vec<ChatEvent>>>,
}

fn done_ev() -> ChatEvent {
    ChatEvent::Done {
        finish_reason: Some("stop".into()),
        usage: None,
        timings: None,
    }
}

fn say(text: &str) -> Vec<ChatEvent> {
    vec![ChatEvent::Content { text: text.into() }, done_ev()]
}

fn call(name: &str, args: Value) -> Vec<ChatEvent> {
    vec![
        ChatEvent::ToolCalls {
            calls: json!([{"index": 0, "id": "c0", "type": "function",
                           "function": {"name": name, "arguments": args.to_string()}}]),
        },
        done_ev(),
    ]
}

impl Engine for Script {
    fn kind(&self) -> EngineKind {
        EngineKind::Llama
    }
    fn models(&self) -> BoxFut<'_, Vec<ModelInfo>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn ensure_running<'a>(&'a self, _m: &'a str) -> BoxFut<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn chat_stream(&self, _req: ChatRequest) -> BoxFut<'_, ChatStream> {
        let evs = self
            .rounds
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| say("…"));
        Box::pin(async move { Ok(stream::iter(evs.into_iter().map(Ok)).boxed()) })
    }
    fn embed<'a>(&'a self, _m: &'a str, _i: Vec<String>) -> BoxFut<'a, Vec<Vec<f32>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn unload(&self) -> BoxFut<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn status(&self) -> BoxFut<'_, EngineStatus> {
        Box::pin(async { Ok(EngineStatus::default()) })
    }
}

struct NoSearch;

impl Search for NoSearch {
    fn search<'a>(&'a self, _q: &'a str, _m: u32) -> BoxFut<'a, Vec<Hit>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct Fake {
    engine: Arc<Script>,
    dir: PathBuf,
    /// `tainted` of the task at each step.
    seen_taint: Mutex<Vec<bool>>,
}

impl Env for Fake {
    fn engine(&self) -> Arc<dyn Engine> {
        self.engine.clone()
    }
    fn prepare<'a>(
        &'a self,
        task: &'a TaskFile,
        confirm: Arc<dyn Confirm>,
    ) -> BoxFut<'a, Prepared> {
        self.seen_taint.lock().unwrap().push(task.tainted);
        let ctx = Ctx {
            conversation_id: format!("{PREFIX}{}", task.id),
            search: Arc::new(NoSearch),
            confirm,
            reminders_dir: self.dir.join("reminders"),
            now: crate::tools::reminder::LocalTime {
                year: 2026,
                month: 11,
                day: 29,
                hour: 10,
                minute: 0,
                second: 0,
            },
            tainted: Default::default(),
            pc: None,
        };
        Box::pin(async move {
            Ok(Prepared {
                ctx,
                note: "note".into(),
                guards: Vec::new(),
            })
        })
    }
}

fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("lemon-tasks-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runner(rounds: Vec<Vec<ChatEvent>>) -> (Arc<Runner>, Arc<Fake>, PathBuf) {
    let dir = temp_dir();
    let fake = Arc::new(Fake {
        engine: Arc::new(Script {
            rounds: Mutex::new(rounds.into()),
        }),
        dir: dir.clone(),
        seen_taint: Mutex::new(Vec::new()),
    });
    (Runner::new(dir.join("tasks"), fake.clone()), fake, dir)
}

async fn wait_for(r: &Runner, id: &str, f: impl Fn(&TaskFile) -> bool) -> TaskFile {
    for _ in 0..400 {
        if let Some(t) = r.get(id).filter(|t| f(t)) {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out; task is {:?}", r.get(id).map(|t| t.status));
}

const AMOUNT: &str = "amount_in_words";

#[tokio::test]
async fn task_runs_steps_until_an_answer_without_tools() {
    let (r, _, dir) = runner(vec![
        call(AMOUNT, json!({"number": "15", "lang": "en"})),
        say("step one done"),
        say("all done"),
    ]);
    r.spawn();
    let t = r.create("write fifteen in words", "m.gguf", false).unwrap();
    let t = wait_for(&r, &t.id, |t| t.status == Status::Done).await;
    assert_eq!(t.result.as_deref(), Some("all done"));
    assert_eq!(t.step, 2);
    assert!(
        t.steps
            .iter()
            .any(|s| s.kind == "tool" && s.name.as_deref() == Some(AMOUNT) && s.ok == Some(true))
    );
    assert!(t.attention(), "finished and not seen: a badge");
    // Persisted, with the conversation for a resume.
    let saved = load(&dir.join("tasks"), &t.id).unwrap();
    assert_eq!(saved.status, Status::Done);
    assert!(saved.messages.iter().any(|m| m["role"] == "tool"));
    r.seen(&t.id).unwrap();
    assert!(!r.get(&t.id).unwrap().attention());
}

#[tokio::test]
async fn queued_task_pauses_and_resumes() {
    let (r, _, _) = runner(vec![say("I will do it."), say("finished")]);
    let t = r.create("a goal", "m.gguf", false).unwrap();
    assert_eq!(r.pause(&t.id).unwrap(), Status::Paused);
    assert_eq!(r.get(&t.id).unwrap().status, Status::Paused);
    r.spawn();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        r.get(&t.id).unwrap().status,
        Status::Paused,
        "a paused task does not run"
    );
    assert_eq!(r.resume(&t.id).unwrap(), Status::Queued);
    let t = wait_for(&r, &t.id, |t| t.status == Status::Done).await;
    assert_eq!(t.result.as_deref(), Some("finished"));
}

fn reminder_call() -> Vec<ChatEvent> {
    call(
        "create_reminder",
        json!({"title": "x", "when": "2027-01-01T10:00"}),
    )
}

#[tokio::test]
async fn card_waits_then_pause_applies_after_the_step() {
    let (r, _, _) = runner(vec![reminder_call(), say("made it"), say("done now")]);
    r.spawn();
    let t = r.create("make a reminder", "m.gguf", false).unwrap();
    let w = wait_for(&r, &t.id, |t| t.status == Status::Waiting).await;
    let card = w.pending.clone().unwrap();
    assert_eq!(card["name"], "create_reminder");
    assert!(w.attention(), "a card needs the user");
    // The card is on disk too (the UI shows it after a reload).
    assert!(load(&r.dir, &t.id).unwrap().pending.is_some());
    assert_eq!(
        r.pause(&t.id).unwrap(),
        Status::Running,
        "pause waits for the step"
    );
    assert!(crate::tools::answer(
        card["confirm_id"].as_str().unwrap(),
        false
    ));
    let p = wait_for(&r, &t.id, |t| t.status == Status::Paused).await;
    assert_eq!(p.step, 1);
    assert!(p.pending.is_none());
    r.resume(&t.id).unwrap();
    let d = wait_for(&r, &t.id, |t| t.status == Status::Done).await;
    assert_eq!(d.result.as_deref(), Some("done now"));
}

#[tokio::test]
async fn cancel_stops_a_waiting_step_and_closes_its_card() {
    let (r, _, _) = runner(vec![reminder_call()]);
    r.spawn();
    let t = r.create("make a reminder", "m.gguf", false).unwrap();
    let w = wait_for(&r, &t.id, |t| t.status == Status::Waiting).await;
    let id = w.pending.unwrap()["confirm_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(r.cancel(&t.id).unwrap(), Status::Cancelled);
    let c = wait_for(&r, &t.id, |t| t.status == Status::Cancelled).await;
    assert!(c.pending.is_none());
    assert!(!crate::tools::answer(&id, true), "the card is gone");
    assert_eq!(load(&r.dir, &t.id).unwrap().status, Status::Cancelled);
    assert!(r.cancel(&t.id).is_err(), "already ended");
}

#[tokio::test]
async fn tasks_of_a_closed_lemon_come_back_paused() {
    let dir = temp_dir();
    let tasks_dir = dir.join("tasks");
    let mut t = TaskFile {
        id: uuid::Uuid::new_v4().simple().to_string(),
        goal: "g".into(),
        model: "m".into(),
        status: Status::Waiting,
        created: 1,
        updated: 1,
        step: 3,
        steps: Vec::new(),
        result: None,
        error: None,
        pending: Some(json!({"name": "run_powershell"})),
        tainted: true,
        seen: false,
        messages: vec![json!({"role": "user", "content": "Background task: g"})],
    };
    save(&tasks_dir, &t).unwrap();
    t.id = uuid::Uuid::new_v4().simple().to_string();
    t.status = Status::Done;
    save(&tasks_dir, &t).unwrap();
    let (r, fake, _) = {
        let fake = Arc::new(Fake {
            engine: Arc::new(Script {
                rounds: Mutex::new(vec![say("resumed and done")].into()),
            }),
            dir: dir.clone(),
            seen_taint: Mutex::new(Vec::new()),
        });
        (
            Runner::new(tasks_dir.clone(), fake.clone()),
            fake,
            dir.clone(),
        )
    };
    let list = r.list();
    assert_eq!(list.len(), 2);
    let paused = list
        .iter()
        .find(|x| x.status == Status::Paused)
        .unwrap()
        .clone();
    assert!(paused.pending.is_none());
    assert!(
        list.iter().any(|x| x.status == Status::Done),
        "finished tasks stay as they were"
    );
    r.spawn();
    r.resume(&paused.id).unwrap();
    let d = wait_for(&r, &paused.id, |t| t.status == Status::Done).await;
    assert_eq!(d.step, 4, "it went on from its saved step");
    assert_eq!(
        *fake.seen_taint.lock().unwrap(),
        [true],
        "the saved taint reaches the step"
    );
}

#[tokio::test]
async fn one_task_at_a_time_in_order() {
    let (r, _, _) = runner(vec![say("plan"), say("first"), say("plan"), say("second")]);
    let a = r.create("first goal", "m.gguf", false).unwrap();
    let b = r.create("second goal", "m.gguf", true).unwrap();
    r.spawn();
    let b = wait_for(&r, &b.id, |t| t.status == Status::Done).await;
    let a = r.get(&a.id).unwrap();
    assert_eq!(a.result.as_deref(), Some("first"));
    assert_eq!(b.result.as_deref(), Some("second"));
    assert!(b.tainted);
    assert!(r.create("", "m", false).is_err());
    assert!(load(&r.dir, "../settings").is_none());
}

#[test]
fn a_task_from_a_turn_with_unknown_history_starts_tainted() {
    let ctx = Ctx {
        conversation_id: "no-code-session".into(),
        search: Arc::new(NoSearch),
        confirm: Arc::new(crate::tools::StreamConfirm(tokio::sync::mpsc::channel(1).0)),
        reminders_dir: temp_dir(),
        now: crate::tools::reminder::LocalTime::now(),
        tainted: Default::default(),
        pc: None,
    };
    assert!(
        tool::turn_tainted(&ctx),
        "no coding session: history unknown, counts as tainted"
    );
    let _g = crate::tools::code::begin(
        "clean-turn",
        crate::tools::code::Session {
            history_tainted: false,
            ..Default::default()
        },
    );
    let clean = Ctx {
        conversation_id: "clean-turn".into(),
        ..ctx
    };
    assert!(!tool::turn_tainted(&clean));
    clean.tainted.store(true, Ordering::SeqCst);
    assert!(tool::turn_tainted(&clean), "untrusted text in this turn");
}

#[tokio::test]
async fn an_answered_card_leaves_the_task_at_once() {
    let dir = temp_dir();
    let (r, _, _) = runner(Vec::new());
    let t = r.create("goal", "m.gguf", false).unwrap();
    let task = Arc::new(Mutex::new(load(&r.dir, &t.id).unwrap()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let confirm = Arc::new(TaskConfirm {
        stream: StreamConfirm(tx),
        task: task.clone(),
        dir: dir.clone(),
    });
    let c2 = confirm.clone();
    let waiting = tokio::spawn(async move {
        c2.ask(json!({"name": "run_powershell", "command": "Get-Date"}))
            .await
    });
    let ev = rx.recv().await.unwrap();
    {
        let mut t = task.lock().unwrap();
        t.status = Status::Waiting;
        t.pending = Some(ev.clone());
    }
    assert!(crate::tools::answer(
        ev["confirm_id"].as_str().unwrap(),
        true
    ));
    assert!(waiting.await.unwrap().unwrap());
    let t = task.lock().unwrap().clone();
    assert_eq!(
        t.status,
        Status::Running,
        "the tool runs now; the card is gone"
    );
    assert!(t.pending.is_none());
    assert!(load(&dir, &t.id).unwrap().pending.is_none(), "saved too");
}
