//! Auto-update: check GitHub for a newer release and install it. See `docs/API.md`
//! and `src/update.rs`. Network problems never produce a 5xx: `check` returns
//! `available: false` + `error` (plus `"code": "unreachable"` when GitHub refuses
//! the check or has no release: HTTP 403/404/429), `install` streams `{"error": ...}` (plus
//! `"code": "signature"` when the update's minisign signature is missing or invalid).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Query,
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;

use crate::server::AppState;
use crate::update::{self, CURRENT_VERSION, Progress, ReleaseInfo};

const CACHE_TTL: Duration = Duration::from_secs(10 * 60);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/update/check", get(check))
        .route("/update/ack", post(ack))
        .route("/update/install", post(install))
}

#[derive(Clone, Serialize)]
struct CheckResponse {
    current: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest: Option<String>,
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// `"unreachable"`: the update server refused the check or has no release
    /// (the UI shows its own neutral, localized message, on a manual check only).
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    just_updated: Option<String>,
}

/// Last check result: (when, response, newer release if any).
static CACHE: Mutex<Option<(Instant, CheckResponse, Option<ReleaseInfo>)>> = Mutex::new(None);
static INSTALLING: AtomicBool = AtomicBool::new(false);

fn empty_response() -> CheckResponse {
    CheckResponse {
        current: CURRENT_VERSION,
        latest: None,
        available: false,
        notes: None,
        published_at: None,
        error: None,
        code: None,
        just_updated: None,
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CheckQuery {
    /// `1`: ignore the 10-minute cache.
    force: Option<String>,
    /// `1`: no network; return the cached result (or just `current`) + `just_updated`.
    local: Option<String>,
}

fn flag(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| s != "0" && s != "false")
}

/// Fresh (or cached) check. Returns the response and the installable release.
async fn run_check(force: bool) -> (CheckResponse, Option<ReleaseInfo>) {
    if !force
        && let Some((at, resp, rel)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).clone()
        && at.elapsed() < CACHE_TTL
    {
        return (resp, rel);
    }
    let mut resp = empty_response();
    let mut release = None;
    match update::fetch_latest().await {
        Ok(r) => {
            resp.available = update::is_newer(&r.version, CURRENT_VERSION);
            resp.latest = Some(r.version.clone());
            resp.notes = Some(r.notes.clone());
            resp.published_at = r.published_at.clone();
            release = resp.available.then_some(r);
        }
        Err(e) => {
            if update::is_server_unreachable(&e) {
                resp.code = Some("unreachable");
            }
            resp.error = Some(format!("{e:#}"));
        }
    }
    // Errors are cached too (avoids hammering GitHub), but a forced check retries.
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((Instant::now(), resp.clone(), release.clone()));
    (resp, release)
}

async fn check(Query(q): Query<CheckQuery>) -> Json<CheckResponse> {
    let mut resp = if flag(&q.local) {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|c| c.1.clone())
            .unwrap_or_else(empty_response)
    } else {
        run_check(flag(&q.force)).await.0
    };
    // Read-only: the notice stays until the UI acknowledges it (`POST /update/ack`).
    resp.just_updated = update::peek_just_updated();
    Json(resp)
}

/// The UI showed the "updated to ..." notice: forget it.
async fn ack() -> Json<serde_json::Value> {
    update::ack_just_updated();
    Json(json!({ "ok": true }))
}

fn line(v: serde_json::Value) -> Bytes {
    let mut s = v.to_string();
    s.push('\n');
    Bytes::from(s)
}

async fn install() -> Response {
    let (tx, rx) = mpsc::unbounded_channel::<Bytes>();

    if INSTALLING.swap(true, Ordering::SeqCst) {
        let _ = tx.send(line(
            json!({ "error": "an update is already being installed" }),
        ));
    } else {
        tokio::spawn(async move {
            let release = match run_check(false).await {
                (_, Some(r)) => Some(r),
                (resp, None) if resp.error.is_some() => run_check(true).await.1,
                _ => None,
            };
            let result = match release {
                None => Err(anyhow::anyhow!("no update available")),
                Some(r) => {
                    let tx = tx.clone();
                    update::install(&r, move |p| {
                        let v = match p {
                            Progress::Downloading { downloaded, total } => {
                                json!({ "status": "downloading", "downloaded": downloaded, "total": total })
                            }
                            Progress::Verifying => json!({ "status": "verifying" }),
                            Progress::Restarting => json!({ "status": "restarting" }),
                        };
                        let _ = tx.send(line(v));
                    })
                    .await
                }
            };
            match result {
                Ok(()) => {
                    drop(tx); // end the stream so the UI sees "restarting"
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    update::request_exit();
                }
                Err(e) => {
                    let mut msg = json!({ "error": format!("{e:#}") });
                    if update::is_signature_error(&e) {
                        // The UI shows its own localized "couldn't be verified" message.
                        msg["code"] = json!("signature");
                    }
                    let _ = tx.send(line(msg));
                    INSTALLING.store(false, Ordering::SeqCst);
                }
            }
        });
    }

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|b| (Ok::<_, std::io::Error>(b), rx))
    });
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one-time notice survives any number of reads until it is acknowledged.
    #[tokio::test]
    async fn update_notice_is_read_only_until_acknowledged() {
        let local = || {
            Query(CheckQuery {
                local: Some("1".into()),
                ..Default::default()
            })
        };
        update::set_just_updated_for_test(Some("9.9.9"));
        for _ in 0..3 {
            let r = check(local()).await;
            assert_eq!(r.0.just_updated.as_deref(), Some("9.9.9"));
        }
        let _ = ack().await;
        assert_eq!(check(local()).await.0.just_updated, None);
    }
}
