//! «التحكم بالشاشة» stop button of Lemon's window banner (`ui/features/screen`):
//! `POST /screen/stop` stops every screen task now (`tools::screen::stop_all`).
//! The click is the user's; it can only stop, never start, screen control.

use axum::{Json, Router, routing::post};
use serde_json::{Value, json};

use crate::server::AppState;
use crate::tools::screen;

pub fn router() -> Router<AppState> {
    Router::new().route("/screen/stop", post(stop))
}

async fn stop() -> Json<Value> {
    Json(json!({ "ok": true, "stopped": screen::stop_all() }))
}
