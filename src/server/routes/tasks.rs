//! «المهام» (background tasks, `src/tasks/`): list, start, read, pause,
//! resume, cancel, mark seen. Cards of a task are answered with
//! `POST /tools/confirm`. See `docs/API.md`.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::{BoxFut, Engine, EngineKind};
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::tasks::{self, Env, Prepared, Runner, TaskError, TaskFile};
use crate::tools::{self, Confirm, code, instafind, pc, reminder};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(list).post(create))
        .route("/tasks/{id}", get(one))
        .route("/tasks/{id}/{action}", post(action))
}

/// The app's settings and engine for each task step.
struct AppEnv(AppState);

impl Env for AppEnv {
    fn engine(&self) -> Arc<dyn Engine> {
        self.0.engines.get(EngineKind::Llama)
    }

    fn prepare<'a>(
        &'a self,
        task: &'a TaskFile,
        confirm: Arc<dyn Confirm>,
    ) -> BoxFut<'a, Prepared> {
        Box::pin(async move {
            let s = &self.0;
            let st = s.settings.read().await.clone();
            if !st.kiwi_tools || st.engine == "ollama" {
                anyhow::bail!(
                    "Kiwi tools are off (or Ollama is used); turn them on and resume the task"
                );
            }
            let conversation_id = format!("{}{}", tasks::PREFIX, task.id);
            let now = reminder::LocalTime::now();
            let mut note = tools::system_note(&now, st.kiwi_pc_tools);
            let mut guards: Vec<Box<dyn std::any::Any + Send>> = Vec::new();
            let pc = if st.kiwi_pc_tools {
                let rules = super::tools::pc_rules(s);
                let journal = pc::journal::path_in(&s.paths.data_dir);
                let allowed = st.kiwi_allowed_folders.clone();
                Some(
                    tokio::task::spawn_blocking(move || {
                        let allowed = allowed
                            .iter()
                            .filter_map(|f| pc::allowable_folder(f, &rules).ok())
                            .filter_map(|p| pc::safety::key(&p.to_string_lossy()))
                            .collect();
                        pc::Pc {
                            rules,
                            allowed,
                            journal,
                        }
                    })
                    .await?,
                )
            } else {
                None
            };
            if pc.is_some() && st.kiwi_code_tools {
                note.push(' ');
                note.push_str(code::NOTE);
                guards.push(Box::new(code::begin(
                    &conversation_id,
                    code::Session {
                        bypass: st.kiwi_code_no_ask,
                        history_tainted: task.tainted || code::history_tainted(&task.messages),
                        data_dir: s.paths.data_dir.clone(),
                        lemon: super::tools::lemon_markers(s),
                        seen_data: Default::default(),
                    },
                )));
            }
            Ok(Prepared {
                ctx: tools::Ctx {
                    conversation_id,
                    search: Arc::new(instafind::InstaFind {
                        picked: st.instafind_path.clone(),
                    }),
                    confirm,
                    reminders_dir: reminder::reminders_dir(),
                    now,
                    tainted: Default::default(),
                    pc,
                },
                note,
                guards,
            })
        })
    }
}

/// The app's runner (made on first use; it marks tasks of a closed Lemon as paused).
pub(super) fn ensure(s: &AppState) -> Arc<Runner> {
    tasks::install(|| Runner::new(s.paths.data_dir.join("tasks"), Arc::new(AppEnv(s.clone()))))
}

fn task_err(e: TaskError) -> ApiError {
    let status = if e.0 == "not_found" {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::BAD_REQUEST
    };
    ApiError::new(status, e.1).with_code(e.0)
}

async fn list(State(s): State<AppState>) -> Json<Value> {
    let r = ensure(&s);
    let all = tokio::task::spawn_blocking(move || r.list())
        .await
        .unwrap_or_default();
    Json(json!({
        "tasks": all.iter().map(TaskFile::summary).collect::<Vec<_>>(),
        "attention": all.iter().filter(|t| t.attention()).count(),
    }))
}

#[derive(Deserialize)]
struct CreateBody {
    goal: String,
    model: String,
}

/// The user started a task in «المهام» (the click is the confirmation).
async fn create(State(s): State<AppState>, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    let st = s.settings.read().await.clone();
    if !st.kiwi_tools || !st.kiwi_pc_tools {
        return Err(
            ApiError::new(StatusCode::FORBIDDEN, "the PC tools are off").with_code("pc_tools_off")
        );
    }
    let engine = s.engines.get(EngineKind::Llama);
    if !engine
        .models()
        .await
        .unwrap_or_default()
        .iter()
        .any(|m| m.id == b.model)
    {
        return Err(ApiError::not_found(format!("model not found: {}", b.model))
            .with_code("model_not_found"));
    }
    let t = ensure(&s)
        .create(&b.goal, &b.model, false)
        .map_err(task_err)?;
    Ok(Json(t.summary()))
}

async fn one(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    ensure(&s)
        .get(&id)
        .map(|t| Json(t.detail()))
        .ok_or_else(|| ApiError::not_found("no such task").with_code("not_found"))
}

async fn action(
    State(s): State<AppState>,
    Path((id, action)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    if !tasks::valid_id(&id) {
        return Err(ApiError::not_found("no such task").with_code("not_found"));
    }
    let r = ensure(&s);
    let status = match action.as_str() {
        "pause" => r.pause(&id),
        "resume" => r.resume(&id),
        "cancel" => r.cancel(&id),
        "seen" => r
            .seen(&id)
            .map(|()| r.get(&id).map_or(tasks::Status::Done, |t| t.status)),
        _ => return Err(ApiError::not_found("unknown action")),
    }
    .map_err(task_err)?;
    Ok(Json(json!({ "ok": true, "status": status })))
}
