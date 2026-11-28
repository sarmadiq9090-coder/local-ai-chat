//! Online mode «على الإنترنت» (`crate::online`): the site list, and commands for the
//! panes that the window hosts. Used by `ui/features/online`. See `docs/API.md`.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::Query,
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::online::{self, Cmd, Event, Rect};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/online", get(info))
        .route("/online/show", post(show))
        .route("/online/bounds", post(bounds))
        .route("/online/hide", post(hide))
        .route("/online/clear", post(clear))
        .route("/online/events", get(events))
}

async fn info() -> Json<Value> {
    let window = online::has_window();
    let sites: Vec<Value> = online::SITES
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "home": s.home,
                "embedded": window && online::embedded(s),
            })
        })
        .collect();
    // `seq`: events up to here are old news for a page that just loaded.
    Json(json!({ "sites": sites, "seq": online::subscribe().borrow().seq }))
}

fn send(cmd: Cmd) -> ApiResult<Json<Value>> {
    if online::send(cmd) {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(
            ApiError::new(StatusCode::CONFLICT, "no window to show the site in")
                .with_code("no_window"),
        )
    }
}

#[derive(Deserialize)]
struct ShowBody {
    site: String,
    rect: Rect,
}

async fn show(Json(b): Json<ShowBody>) -> ApiResult<Json<Value>> {
    let site = online::site(&b.site).ok_or_else(|| ApiError::not_found("unknown site"))?;
    if !online::embedded(site) {
        return Err(
            ApiError::bad_request("this site opens in the browser").with_code("not_embedded")
        );
    }
    if b.rect.physical().is_none() {
        return Err(ApiError::bad_request("bad rectangle"));
    }
    send(Cmd::Show { site, rect: b.rect })
}

async fn bounds(Json(rect): Json<Rect>) -> ApiResult<Json<Value>> {
    if rect.physical().is_none() {
        return Err(ApiError::bad_request("bad rectangle"));
    }
    send(Cmd::Bounds(rect))
}

async fn hide() -> ApiResult<Json<Value>> {
    send(Cmd::Hide)
}

async fn clear() -> ApiResult<Json<Value>> {
    send(Cmd::Clear)
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    after: u64,
}

/// Long poll: the first event with `seq > after`, or the current one after 25 s.
async fn events(Query(q): Query<EventsQuery>) -> Json<Event> {
    let mut rx = online::subscribe();
    let wait = async {
        loop {
            if rx.borrow_and_update().seq > q.after {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(25), wait).await;
    Json(rx.borrow().clone())
}
