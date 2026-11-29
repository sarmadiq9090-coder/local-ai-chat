//! «المهام الطويلة في الخلفية» (background tasks): a task is a goal the chat
//! model works on with the same Kiwi tools as the chat, step by step, outside
//! any chat view. Each step is one tool turn ([`crate::tools::run_turn`]); after
//! a step that used tools the model is asked to continue, and a step without a
//! tool call is the final answer. At most [`MAX_STEPS`] steps.
//!
//! - Saved as `<data dir>\tasks\<id>.json` (status, steps, result, the messages
//!   so far, the open card); written after every change, so it survives closing
//!   the chat view and the UI can show it any time. When Lemon starts, a task that
//!   was queued, running or waiting becomes `paused` (the user resumes it).
//! - One task runs at a time (the GPU and the chat model are shared): the rest
//!   wait in a queue. Between steps a task waits while the user is chatting
//!   ([`chat_busy`] guards the chat routes); an engine error while the user chats
//!   (e.g. a model switch) retries the step instead of failing the task.
//! - Approvals: the same cards as in the chat (same rules: the coding tools'
//!   bypass and taint rules apply, see `tools::code`). A card is kept on the task
//!   (`pending`, status `waiting`) and answered with the usual
//!   `POST /tools/confirm`; it waits up to [`CARD_TIMEOUT`].
//! - Pause takes effect between steps; cancel stops the running step at once
//!   (dropping it kills its processes and closes its card).

pub mod tool;

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use crate::engine::{BoxFut, ChatRequest, Engine};
use crate::tools::{self, Confirm, Ctx, StreamConfirm};

pub const MAX_STEPS: u32 = 12;
/// A task's card waits this long before it counts as declined.
pub const CARD_TIMEOUT: Duration = Duration::from_secs(24 * 3600);
/// Steps kept in a task file's log (the messages keep everything).
const MAX_LOG: usize = 200;
/// Retries of one step after engine errors while the user was chatting.
const MAX_RETRIES: u32 = 3;
/// The conversation id of a task's turns starts with this.
pub const PREFIX: &str = "task-";

pub const TASK_NOTE: &str = "You are working on a background task for the user, step by step, \
     with the tools. The user is not watching each step; they see a log and approve the cards. \
     Do only what the task needs. Do the work with tool calls: never only describe a plan or say \
     what you will do, because a reply without a tool call ends the task. When the task is \
     finished (or cannot be done), reply with the final answer and do not call a tool.";
const CONTINUE: &str =
    "Continue the task. If it is finished, give the final answer without calling a tool.";
/// Sent once when the first reply of a task called no tool (a plan instead of the work).
const START_NUDGE: &str = "Nothing has been done yet. If the task needs a tool, call it now; \
     if it truly needs none, give the final answer.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    /// A card waits for the user.
    Waiting,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl Status {
    pub fn finished(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Cancelled)
    }
}

/// One line of a task's log.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub ts: u64,
    /// `tool`, `text` (the model's answer of a step) or `note`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default)]
    pub text: String,
    /// The tool result as the chat UI gets it (`tool_result`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskFile {
    pub id: String,
    pub goal: String,
    pub model: String,
    pub status: Status,
    pub created: u64,
    pub updated: u64,
    /// Steps done (model turns).
    pub step: u32,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// The open card (`tool_confirm` event), while status is `waiting`.
    #[serde(default)]
    pub pending: Option<Value>,
    /// Untrusted text (a file, a web page, the screen, command output) is or was in
    /// the task's context: commands always need a card (`tools::code::needs_card`).
    #[serde(default)]
    pub tainted: bool,
    /// The user saw the finished task (no badge).
    #[serde(default)]
    pub seen: bool,
    /// The conversation so far (without the system note).
    #[serde(default)]
    pub messages: Vec<Value>,
}

impl TaskFile {
    /// What the list shows (no messages).
    pub fn summary(&self) -> Value {
        json!({
            "id": self.id, "goal": self.goal, "model": self.model, "status": self.status,
            "created": self.created, "updated": self.updated, "step": self.step,
            "max_steps": MAX_STEPS, "result": self.result, "error": self.error,
            "pending": self.pending, "seen": self.seen, "attention": self.attention(),
            "last": self.steps.last(),
        })
    }

    /// Wants the user: a card is open, or it finished and was not seen yet.
    pub fn attention(&self) -> bool {
        self.status == Status::Waiting || (self.status.finished() && !self.seen)
    }

    /// The task with its log (no messages), for `GET /tasks/{id}`.
    pub fn detail(&self) -> Value {
        let mut v = self.summary();
        v["steps"] = json!(self.steps);
        v
    }

    fn log(&mut self, step: Step) {
        self.steps.push(Step { ts: now(), ..step });
        if self.steps.len() > MAX_LOG {
            let cut = self.steps.len() - MAX_LOG;
            self.steps.drain(..cut);
        }
    }

    fn note(&mut self, text: &str) {
        self.log(Step {
            kind: "note".into(),
            text: text.into(),
            ..Default::default()
        });
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A task id: 32 hex digits (so an id never names another file).
pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn file_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Writes the task through a temp file (a crash never leaves half a file).
pub fn save(dir: &Path, t: &TaskFile) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{}.tmp", t.id));
    std::fs::write(&tmp, serde_json::to_vec_pretty(t)?)?;
    std::fs::rename(&tmp, file_of(dir, &t.id))
}

pub fn load(dir: &Path, id: &str) -> Option<TaskFile> {
    if !valid_id(id) {
        return None;
    }
    serde_json::from_slice(&std::fs::read(file_of(dir, id)).ok()?).ok()
}

// ---------- the user is chatting ----------

static BUSY: AtomicUsize = AtomicUsize::new(0);
static LAST_CHAT: Mutex<Option<Instant>> = Mutex::new(None);
/// After a chat reply ends, tasks wait this long (the user may type the next message).
const CHAT_QUIET: Duration = Duration::from_secs(5);

/// Held by a chat route for the whole reply: tasks wait between steps meanwhile.
pub struct Busy(());

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::SeqCst);
        *LAST_CHAT.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }
}

pub fn chat_busy() -> Busy {
    BUSY.fetch_add(1, Ordering::SeqCst);
    Busy(())
}

/// A chat reply is running or ended moments ago.
pub fn chatting() -> bool {
    BUSY.load(Ordering::SeqCst) > 0
        || LAST_CHAT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|t| t.elapsed() < CHAT_QUIET)
}

// ---------- the runner ----------

/// What one step of a task uses (the app builds it from its settings).
pub struct Prepared {
    pub ctx: Ctx,
    /// The tools' system note for this step.
    pub note: String,
    /// Kept (not read) for the step: e.g. the coding tools' session ends when dropped.
    #[allow(dead_code)]
    pub guards: Vec<Box<dyn std::any::Any + Send>>,
}

/// The app around the runner (fake in tests).
pub trait Env: Send + Sync {
    fn engine(&self) -> Arc<dyn Engine>;
    /// The tool context of one step of `task` (conversation id [`PREFIX`]`<id>`).
    fn prepare<'a>(&'a self, task: &'a TaskFile, confirm: Arc<dyn Confirm>)
    -> BoxFut<'a, Prepared>;
}

/// A task's cards: the stream's card with a long timeout. Once answered, the
/// card leaves the task at once (the tool may run for minutes after it).
struct TaskConfirm {
    stream: StreamConfirm,
    task: Arc<Mutex<TaskFile>>,
    dir: PathBuf,
}

impl Confirm for TaskConfirm {
    fn ask(&self, card: Value) -> BoxFut<'_, bool> {
        Box::pin(async move {
            let answer = self.stream.ask_for(card, CARD_TIMEOUT).await;
            let mut t = lock(&self.task);
            if t.status == Status::Waiting {
                t.status = Status::Running;
            }
            t.pending = None;
            t.updated = now();
            let _ = save(&self.dir, &t);
            answer
        })
    }
}

struct Current {
    id: String,
    task: Arc<Mutex<TaskFile>>,
    cancel: Arc<Notify>,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<String>,
    current: Option<Current>,
    pause: HashSet<String>,
    cancel: HashSet<String>,
}

pub struct Runner {
    dir: PathBuf,
    env: Arc<dyn Env>,
    inner: Mutex<Inner>,
    wake: Notify,
    /// Serialises file writes of tasks that are not running.
    io: Mutex<()>,
}

/// An error code for the UI and its text.
#[derive(Debug)]
pub struct TaskError(pub &'static str, pub String);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Runner {
    /// A runner over `dir`. Tasks left queued, running or waiting by a closed Lemon
    /// become paused.
    pub fn new(dir: PathBuf, env: Arc<dyn Env>) -> Arc<Runner> {
        let r = Arc::new(Runner {
            dir,
            env,
            inner: Mutex::new(Inner::default()),
            wake: Notify::new(),
            io: Mutex::new(()),
        });
        for mut t in r.files() {
            if matches!(t.status, Status::Queued | Status::Running | Status::Waiting) {
                t.status = Status::Paused;
                t.pending = None;
                t.note("Lemon was closed; resume the task to go on");
                let _ = save(&r.dir, &t);
            }
        }
        r
    }

    /// Starts the worker (one task at a time).
    pub fn spawn(self: &Arc<Self>) {
        let r = self.clone();
        tokio::spawn(async move {
            loop {
                let next = lock(&r.inner).queue.pop_front();
                match next {
                    Some(id) => r.run_task(&id).await,
                    None => r.wake.notified().await,
                }
            }
        });
    }

    fn files(&self) -> Vec<TaskFile> {
        let mut all: Vec<TaskFile> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                load(&self.dir, name.strip_suffix(".json")?)
            })
            .collect();
        all.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
        all
    }

    /// Every task, newest first (the running one as it is in memory).
    pub fn list(&self) -> Vec<TaskFile> {
        self.files()
            .into_iter()
            .map(|t| self.get(&t.id).unwrap_or(t))
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<TaskFile> {
        let current = lock(&self.inner)
            .current
            .as_ref()
            .filter(|c| c.id == id)
            .map(|c| c.task.clone());
        match current {
            Some(t) => Some(lock(&t).clone()),
            None => load(&self.dir, id),
        }
    }

    /// A new queued task.
    pub fn create(&self, goal: &str, model: &str, tainted: bool) -> Result<TaskFile, TaskError> {
        let goal = goal.trim();
        if goal.is_empty() || goal.chars().count() > 4000 {
            return Err(TaskError(
                "bad_goal",
                "the goal must be 1 to 4000 characters".into(),
            ));
        }
        if model.trim().is_empty() {
            return Err(TaskError("no_model", "no model".into()));
        }
        let t = TaskFile {
            id: uuid::Uuid::new_v4().simple().to_string(),
            goal: goal.into(),
            model: model.into(),
            status: Status::Queued,
            created: now(),
            updated: now(),
            step: 0,
            steps: Vec::new(),
            result: None,
            error: None,
            pending: None,
            tainted,
            seen: false,
            messages: Vec::new(),
        };
        save(&self.dir, &t).map_err(|e| TaskError("write_error", e.to_string()))?;
        lock(&self.inner).queue.push_back(t.id.clone());
        self.wake.notify_one();
        Ok(t)
    }

    /// Changes a task that is not running, under the file lock.
    fn update_idle(
        &self,
        id: &str,
        f: impl FnOnce(&mut TaskFile) -> Result<(), TaskError>,
    ) -> Result<TaskFile, TaskError> {
        let _g = lock(&self.io);
        let mut t =
            load(&self.dir, id).ok_or_else(|| TaskError("not_found", "no such task".into()))?;
        f(&mut t)?;
        t.updated = now();
        save(&self.dir, &t).map_err(|e| TaskError("write_error", e.to_string()))?;
        Ok(t)
    }

    /// Pause: at once when queued, after the running step otherwise.
    pub fn pause(&self, id: &str) -> Result<Status, TaskError> {
        {
            let mut inner = lock(&self.inner);
            if inner.current.as_ref().is_some_and(|c| c.id == id) {
                inner.pause.insert(id.to_string());
                return Ok(Status::Running);
            }
            inner.queue.retain(|q| q != id);
        }
        let t = self.update_idle(id, |t| match t.status {
            Status::Queued | Status::Paused => {
                t.status = Status::Paused;
                Ok(())
            }
            _ => Err(TaskError("not_running", "the task is not running".into())),
        })?;
        Ok(t.status)
    }

    /// A paused (or failed) task goes back into the queue.
    pub fn resume(&self, id: &str) -> Result<Status, TaskError> {
        {
            let mut inner = lock(&self.inner);
            if inner.current.as_ref().is_some_and(|c| c.id == id) {
                inner.pause.remove(id);
                return Ok(Status::Running);
            }
        }
        self.update_idle(id, |t| match t.status {
            Status::Paused | Status::Failed => {
                t.status = Status::Queued;
                t.error = None;
                t.seen = false;
                Ok(())
            }
            _ => Err(TaskError("not_paused", "the task is not paused".into())),
        })?;
        {
            let mut inner = lock(&self.inner);
            if !inner.queue.iter().any(|q| q == id) {
                inner.queue.push_back(id.to_string());
            }
        }
        self.wake.notify_one();
        Ok(Status::Queued)
    }

    /// Cancel: the running step stops at once.
    pub fn cancel(&self, id: &str) -> Result<Status, TaskError> {
        {
            let mut inner = lock(&self.inner);
            if let Some(n) = inner
                .current
                .as_ref()
                .filter(|c| c.id == id)
                .map(|c| c.cancel.clone())
            {
                inner.cancel.insert(id.to_string());
                n.notify_one();
                return Ok(Status::Cancelled);
            }
            inner.queue.retain(|q| q != id);
        }
        self.update_idle(id, |t| {
            if t.status.finished() {
                return Err(TaskError("finished", "the task has already ended".into()));
            }
            t.status = Status::Cancelled;
            t.pending = None;
            t.seen = true;
            Ok(())
        })?;
        Ok(Status::Cancelled)
    }

    /// The user opened the finished task (the badge goes).
    pub fn seen(&self, id: &str) -> Result<(), TaskError> {
        let current = lock(&self.inner)
            .current
            .as_ref()
            .filter(|c| c.id == id)
            .map(|c| c.task.clone());
        if let Some(t) = current {
            lock(&t).seen = true;
            return Ok(());
        }
        self.update_idle(id, |t| {
            t.seen = true;
            Ok(())
        })
        .map(|_| ())
    }

    fn flag(&self, id: &str) -> Option<Status> {
        let mut inner = lock(&self.inner);
        if inner.cancel.remove(id) {
            inner.pause.remove(id);
            return Some(Status::Cancelled);
        }
        inner.pause.remove(id).then_some(Status::Paused)
    }

    fn store(&self, task: &Arc<Mutex<TaskFile>>) {
        let mut t = lock(task);
        t.updated = now();
        let _ = save(&self.dir, &t);
    }

    async fn run_task(&self, id: &str) {
        let Some(mut t) = load(&self.dir, id) else {
            return;
        };
        if t.status != Status::Queued {
            return;
        }
        t.status = Status::Running;
        t.seen = false;
        if t.messages.is_empty() {
            t.messages
                .push(json!({ "role": "user", "content": format!("Background task: {}", t.goal) }));
        }
        let task = Arc::new(Mutex::new(t));
        let cancel = Arc::new(Notify::new());
        lock(&self.inner).current = Some(Current {
            id: id.into(),
            task: task.clone(),
            cancel: cancel.clone(),
        });
        self.store(&task);
        self.steps(id, &task, &cancel).await;
        {
            let mut inner = lock(&self.inner);
            inner.current = None;
            inner.pause.remove(id);
            inner.cancel.remove(id);
        }
        self.store(&task);
    }

    /// Sets the end status of the task.
    fn end(&self, task: &Arc<Mutex<TaskFile>>, status: Status) {
        let mut t = lock(task);
        t.status = status;
        t.pending = None;
        if status == Status::Cancelled {
            t.seen = true;
        }
    }

    async fn steps(&self, id: &str, task: &Arc<Mutex<TaskFile>>, cancel: &Arc<Notify>) {
        let mut retries = 0;
        let mut nudged = false;
        loop {
            if let Some(s) = self.flag(id) {
                return self.end(task, s);
            }
            // Yield to the user's chat between steps.
            let mut noted = false;
            while chatting() {
                if !noted {
                    noted = true;
                    lock(task).note("waiting while you chat");
                    self.store(task);
                }
                tokio::select! {
                    _ = cancel.notified() => return self.end(task, Status::Cancelled),
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
                if let Some(s) = self.flag(id) {
                    return self.end(task, s);
                }
            }
            let snapshot = lock(task).clone();
            if snapshot.step >= MAX_STEPS {
                let mut t = lock(task);
                t.status = Status::Done;
                if t.result.is_none() {
                    t.result = t
                        .steps
                        .iter()
                        .rev()
                        .find(|s| s.kind == "text")
                        .map(|s| s.text.clone());
                }
                t.note("stopped at the step limit");
                return;
            }
            let (tx, rx) = mpsc::channel::<Value>(64);
            let confirm: Arc<dyn Confirm> = Arc::new(TaskConfirm {
                stream: StreamConfirm(tx.clone()),
                task: task.clone(),
                dir: self.dir.clone(),
            });
            let prepared = match self.env.prepare(&snapshot, confirm).await {
                Ok(p) => p,
                Err(e) => {
                    lock(task).error = Some(format!("{e:#}"));
                    return self.end(task, Status::Failed);
                }
            };
            let req = ChatRequest {
                model: snapshot.model.clone(),
                messages: tools::with_system_note(
                    snapshot.messages.clone(),
                    &format!("{}\n\n{TASK_NOTE}", prepared.note),
                ),
                ..Default::default()
            };
            let collector = tokio::spawn(collect(rx, task.clone(), self.dir.clone()));
            let engine = self.env.engine();
            let r = tokio::select! {
                _ = cancel.notified() => None,
                r = tools::run_turn(engine, req, &prepared.ctx, &tx) => Some(r),
            };
            let step_tainted = prepared.ctx.tainted.load(Ordering::SeqCst);
            drop(tx);
            drop(prepared);
            let (text, trace, tools_ran) = collector.await.unwrap_or_default();
            match r {
                None => return self.end(task, Status::Cancelled),
                Some(Err(e)) => {
                    // A retry replays the step: only when no tool ran in it (never run a command twice).
                    if chatting() && retries < MAX_RETRIES && tools_ran == 0 {
                        retries += 1;
                        lock(task).note("the model was busy with your chat; this step runs again");
                        self.store(task);
                        continue;
                    }
                    lock(task).error = Some(format!("{e:#}"));
                    return self.end(task, Status::Failed);
                }
                Some(Ok(())) => {}
            }
            retries = 0;
            let mut t = lock(task);
            t.tainted |= step_tainted || tools::code::history_tainted(&trace);
            let used_tools = !trace.is_empty();
            t.messages.extend(trace);
            t.messages
                .push(json!({ "role": "assistant", "content": text }));
            t.step += 1;
            if !text.trim().is_empty() {
                t.log(Step {
                    kind: "text".into(),
                    text: text.clone(),
                    ..Default::default()
                });
            }
            // A first reply that only announced a plan: ask once for the tool call itself.
            if !used_tools && !nudged && t.step == 1 {
                nudged = true;
                t.messages
                    .push(json!({ "role": "user", "content": START_NUDGE }));
                drop(t);
                self.store(task);
                continue;
            }
            if !used_tools {
                t.status = Status::Done;
                t.result = Some(text);
                return;
            }
            t.messages
                .push(json!({ "role": "user", "content": CONTINUE }));
            drop(t);
            self.store(task);
        }
    }
}

/// Reads one step's events into the task (log, open card); returns the step's
/// text, its `tool_trace` messages and how many tool results it had.
async fn collect(
    mut rx: mpsc::Receiver<Value>,
    task: Arc<Mutex<TaskFile>>,
    dir: PathBuf,
) -> (String, Vec<Value>, usize) {
    let mut text = String::new();
    let mut trace = Vec::new();
    let mut tools_ran = 0;
    while let Some(ev) = rx.recv().await {
        let kind = ev.get("type").and_then(Value::as_str).unwrap_or_default();
        let mut t = lock(&task);
        let changed = match kind {
            "content" => {
                text.push_str(ev.get("text").and_then(Value::as_str).unwrap_or_default());
                false
            }
            "tool_confirm" => {
                t.status = Status::Waiting;
                t.pending = Some(ev.clone());
                true
            }
            "tool_start" => {
                t.status = Status::Running;
                t.pending = None;
                true
            }
            "tool_result" => {
                tools_ran += 1;
                t.status = Status::Running;
                t.pending = None;
                let name = ev.get("name").and_then(Value::as_str).map(String::from);
                let ok = ev.get("ok").and_then(Value::as_bool);
                let msg = ev
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                t.log(Step {
                    kind: "tool".into(),
                    name,
                    ok,
                    text: msg,
                    ui: Some(ev.clone()),
                    ts: 0,
                });
                true
            }
            "tool_trace" => {
                trace = ev
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                false
            }
            _ => false,
        };
        if changed {
            t.updated = now();
            let _ = save(&dir, &t);
        }
    }
    (text, trace, tools_ran)
}

// ---------- the app's runner ----------

static RUNNER: OnceLock<Arc<Runner>> = OnceLock::new();

/// The app's runner, once the tasks route made it.
pub fn global() -> Option<Arc<Runner>> {
    RUNNER.get().cloned()
}

/// Makes the app's runner with `make` (once) and starts its worker.
pub fn install(make: impl FnOnce() -> Arc<Runner>) -> Arc<Runner> {
    RUNNER
        .get_or_init(|| {
            let r = make();
            r.spawn();
            r
        })
        .clone()
}

#[cfg(test)]
mod tests;
