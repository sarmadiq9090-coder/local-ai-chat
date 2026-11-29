//! Lemon (Local AI Chat) — a Windows desktop chat client for Ollama.
//!
//! Architecture:
//! - `server`  : local HTTP server (axum) serving the embedded UI and the JSON API
//! - `engine`  : local inference engines (bundled llama-server sidecar, or Ollama)
//! - `storage` : conversations persisted as JSON files
//! - `config`  : user settings + data paths
//! - `system`  : hardware summary (GPU/VRAM, RAM, CPU) for model suggestions
//! - `window`  : native window hosting the UI in WebView2
//! - `online`  : online mode panes (AI chat websites in WebView2, allowlisted)
//!
//! The server runs on a tokio runtime in a background thread; the window event
//! loop owns the main thread (required by Windows).

// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assistants;
mod config;
mod crash_log;
mod engine;
mod error;
mod imagegen;
mod more_from;
mod online;
mod server;
mod single_instance;
mod storage;
#[cfg_attr(not(feature = "store"), allow(dead_code))]
mod store;
mod system;
mod tasks;
mod tools;
#[cfg(not(feature = "store"))]
mod update;
mod voice;
mod window;

// The Store build has no self-updater (src/update.rs), the only user of this crate.
#[cfg(feature = "store")]
use minisign_verify as _;

use std::sync::mpsc;

#[cfg(not(feature = "store"))]
/// Shown when the updated exe can't start because the old one is still running.
const AFTER_UPDATE_STUCK: &str = concat!(
    "تم تثبيت التحديث، لكن النسخة السابقة ما زالت تعمل فتعذّر تشغيل النسخة الجديدة.\n",
    "أغلق النسخة السابقة (أو أعد تشغيل الجهاز) ثم افتح التطبيق مجددًا.\n\n",
    "The update was installed, but the previous version is still running, ",
    "so the new version could not start.\n",
    "Close the previous version (or restart Windows) and open the app again.",
);

fn main() -> anyhow::Result<()> {
    // First: record any panic to <data dir>\crash.txt (the release exe has no console).
    crash_log::install();
    // Developer mode: `local-ai-chat --serve [port]` runs only the server (no
    // window, no single-instance lock). In debug builds the UI is read from
    // `ui/` on disk, so UI edits show up on browser refresh without rebuilding.
    let args: Vec<String> = std::env::args().collect();
    // Started by the updater: clean up the old exe, tell the UI (see update.rs).
    #[cfg(not(feature = "store"))]
    let after_update = args.iter().any(|a| a == update::AFTER_UPDATE_ARG);
    #[cfg(feature = "store")]
    let after_update = false; // the Store build has no self-updater
    #[cfg(not(feature = "store"))]
    if after_update {
        update::after_update();
    }
    if args.get(1).is_some_and(|a| a == "--serve") {
        let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8790);
        #[cfg(not(feature = "store"))]
        {
            update::set_relaunch_args(vec!["--serve".into(), port.to_string()]);
            if after_update {
                update::wait_for_port(port);
            }
        }
        return serve_only(port);
    }

    // After an update the old instance may still be exiting: wait for its mutex.
    let instance = if after_update {
        single_instance::acquire_wait(std::time::Duration::from_secs(30))
    } else {
        single_instance::acquire()
    };
    let Some(_instance) = instance else {
        #[cfg(not(feature = "store"))]
        if after_update {
            // The old version never let go: say so instead of vanishing.
            single_instance::show_error(AFTER_UPDATE_STUCK);
        }
        return Ok(()); // already running: the existing window was focused
    };
    let paths = config::Paths::resolve()?;
    store::log_startup(&paths.data_dir);
    let (port_tx, port_rx) = mpsc::channel();

    let server_paths = paths.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async move {
            if let Err(e) = server::run(server_paths, 0, port_tx).await {
                eprintln!("server error: {e:#}");
            }
        });
    });

    let port = port_rx.recv()?;
    window::run(&format!("http://127.0.0.1:{port}/"), &paths)
}

fn serve_only(port: u16) -> anyhow::Result<()> {
    let paths = config::Paths::resolve()?;
    store::log_startup(&paths.data_dir);
    let (port_tx, port_rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(port) = port_rx.recv() {
            println!("Lemon (dev) listening on http://127.0.0.1:{port}/");
        }
    });
    tokio::runtime::Runtime::new()?.block_on(server::run(paths, port, port_tx))
}
