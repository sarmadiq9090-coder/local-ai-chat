//! The chat's task tools: `start_task(goal)` (a card, then the goal is queued
//! with the turn's model) and `task_status(id)`. Offered with the PC tools,
//! once the app's runner exists, and not inside a task (no nested tasks).
//!
//! A task started from a turn that held untrusted text (this turn, or the
//! history when the coding tools are on; unknown counts as yes) is born
//! `tainted`: its commands always get a card.

use serde_json::{Value, json};

use super::{PREFIX, Status, global};
use crate::tools::write::Llm;
use crate::tools::{Ctx, Done, Tool, ToolError, ask_user, code, wrap_data};

pub const TOOLS: [Tool; 2] = [Tool::StartTask, Tool::TaskStatus];

pub fn is_task(t: Tool) -> bool {
    TOOLS.contains(&t)
}

/// The task tools are offered in this turn.
pub fn offered(ctx: &Ctx) -> bool {
    ctx.pc.is_some() && global().is_some() && !ctx.conversation_id.starts_with(PREFIX)
}

pub fn description(t: Tool) -> &'static str {
    match t {
        Tool::StartTask => {
            "Start a long background task (مهمة في الخلفية) that Lemon works on step by step with \
             these tools while the user does other things; the user follows it in «المهام». Use it \
             only when the user asks for a long job to run in the background. The user is asked \
             first. Returns the task id."
        }
        Tool::TaskStatus => "The status, last steps and result of a background task by its id.",
        _ => "",
    }
}

pub fn schema(t: Tool) -> Value {
    match t {
        Tool::StartTask => json!({
            "type": "object",
            "properties": {
                "goal": { "type": "string", "minLength": 5, "maxLength": 4000,
                          "description": "What the task must do, complete and self-contained" }
            },
            "required": ["goal"],
            "additionalProperties": false
        }),
        _ => json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "minLength": 32, "maxLength": 32 }
            },
            "required": ["id"],
            "additionalProperties": false
        }),
    }
}

/// The OpenAI `tools` array `defs` with the task tools appended when `on`.
pub fn with_tasks(defs: Value, on: bool) -> Value {
    let Value::Array(mut list) = defs else {
        return defs;
    };
    if on {
        list.extend(TOOLS.iter().map(|t| {
            json!({
                "type": "function",
                "function": { "name": t.name(), "description": description(*t), "parameters": schema(*t) }
            })
        }));
    }
    Value::Array(list)
}

/// Whether a task started from this turn starts tainted.
pub fn turn_tainted(ctx: &Ctx) -> bool {
    ctx.tainted.load(std::sync::atomic::Ordering::SeqCst)
        || code::session(&ctx.conversation_id).is_none_or(|s| s.history_tainted)
}

pub async fn run(t: Tool, ctx: &Ctx, llm: Option<&Llm>, args: &Value) -> Result<Done, ToolError> {
    let runner =
        global().ok_or_else(|| ToolError::new("unknown_tool", "tasks are not available"))?;
    match t {
        Tool::StartTask => {
            let goal = args
                .get("goal")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let model = llm
                .map(|l| l.model.clone())
                .ok_or_else(|| ToolError::new("tool_error", "no model for the task"))?;
            ask_user(
                ctx,
                json!({ "name": "start_task", "goal": goal }),
                "the user did not want this task",
            )
            .await?;
            let task = runner
                .create(&goal, &model, turn_tainted(ctx))
                .map_err(|e| ToolError::new(e.0, e.1))?;
            Ok(Done {
                content: json!({ "task_id": task.id, "status": "queued",
                                 "note": "the task runs in the background; the user follows it in «المهام»" })
                .to_string(),
                ui: json!({ "task_id": task.id, "goal": goal, "status": "queued" }),
            })
        }
        _ => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or_default();
            let task = runner
                .get(id)
                .ok_or_else(|| ToolError::new("not_found", "no task with this id"))?;
            let last: Vec<String> = task
                .steps
                .iter()
                .rev()
                .take(5)
                .rev()
                .map(|s| {
                    format!(
                        "[{}] {} {}",
                        s.kind,
                        s.name.as_deref().unwrap_or(""),
                        s.text
                    )
                })
                .collect();
            let body = json!({
                "status": task.status, "step": task.step, "max_steps": super::MAX_STEPS,
                "result": task.result, "error": task.error, "last_steps": last,
            });
            // Task results hold tool output: data for the model, and a taint.
            ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(Done {
                content: wrap_data("حالة مهمة", "Task status", &body.to_string()),
                ui: json!({ "task_id": task.id, "goal": task.goal, "status": task.status,
                            "done": task.status == Status::Done }),
            })
        }
    }
}
