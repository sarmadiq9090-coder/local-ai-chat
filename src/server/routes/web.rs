//! «البحث في الإنترنت»: the source list for the settings, and the user's
//! «أكمل البحث» / «ارجع إلى …» buttons of a research. See `src/tools/web/`.

use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::tools::web::{research, sources::Source};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/web/sources", get(list_sources))
        .route("/web/research/continue", post(continue_research))
}

async fn list_sources(State(s): State<AppState>) -> Json<Value> {
    let st = s.settings.read().await;
    let list: Vec<Value> = Source::ALL
        .iter()
        .map(|src| {
            json!({
                "name": src.name(),
                "group": src.group(),
                "on": !st.web_sources_off.iter().any(|o| o == src.name()),
            })
        })
        .collect();
    Json(json!({ "enabled": st.web_search, "sources": list }))
}

#[derive(Deserialize)]
struct ContinueBody {
    research_id: String,
    /// A cooled-down source to go back to (its pending queries only).
    #[serde(default)]
    source: Option<String>,
}

/// The user's click allows exactly one more round (the next `research` call).
async fn continue_research(
    State(s): State<AppState>,
    Json(b): Json<ContinueBody>,
) -> ApiResult<Json<Value>> {
    if !s.settings.read().await.web_search {
        return Err(ApiError::bad_request("internet search is off").with_code("web_off"));
    }
    let until = research::approve(&b.research_id, b.source.as_deref())
        .map_err(|e| ApiError::not_found(e.message).with_code(e.code))?;
    Ok(Json(json!({ "ok": true, "until": until })))
}
