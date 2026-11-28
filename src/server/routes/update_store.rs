//! Store build: there is no self-updater (`src/update.rs` is not compiled).
//! `/update/check` only says so, with the Store page link when the product id
//! is known (`crate::store`), so the UI shows «التحديثات من Microsoft Store».
//! `/update/install` does not exist. See `docs/API.md`.

use axum::{Json, Router, routing::get};
use serde_json::{Value, json};

use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/update/check", get(check))
}

async fn check() -> Json<Value> {
    Json(json!({
        "current": env!("CARGO_PKG_VERSION"),
        "available": false,
        "store": true,
        "store_uri": crate::store::store_page_uri(),
    }))
}
