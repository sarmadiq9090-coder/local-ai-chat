//! App endpoints, mounted under `/api/app` (see `docs/API.md`).
//!
//! One file per backend feature. Each exposes `pub fn router() -> Router<AppState>`
//! with routes relative to `/api/app`. To add a feature: create `routes/<name>.rs`,
//! then add one `mod` line and one `.merge(...)` line below.

use axum::Router;

use super::AppState;

mod assistants;
pub(crate) mod attach;
mod conversations;
mod crash;
mod downloads;
mod engine;
mod export;
mod imagegen;
mod memory;
mod more_from;
mod notices;
mod ocr;
mod online;
mod recall;
mod save;
mod screen;
pub(crate) mod settings;
mod status;
mod system;
mod tasks;
mod tools;
#[cfg(not(feature = "store"))]
mod update;
#[cfg(feature = "store")]
#[path = "update_store.rs"]
mod update;
mod voice;
mod web;
mod writing;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(status::router())
        .merge(settings::router())
        .merge(conversations::router())
        .merge(export::router())
        .merge(system::router())
        .merge(assistants::router())
        .merge(update::router())
        .merge(crash::router())
        .merge(notices::router())
        .merge(more_from::router())
        .merge(engine::router())
        .merge(online::router())
        .merge(tools::router())
        .merge(recall::router())
        .merge(attach::router())
        .merge(voice::router())
        .merge(writing::router())
        .merge(screen::router())
        .merge(memory::router())
        .merge(web::router())
        .merge(imagegen::router())
        .merge(downloads::router())
        .merge(tasks::router())
        .merge(save::router())
        .merge(ocr::router())
}
