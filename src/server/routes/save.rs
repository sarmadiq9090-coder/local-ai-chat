//! «حفظ كملف» under an assistant reply: save the reply as Word (.docx, the
//! writing tools' OOXML builder), PDF (a clean printable HTML of the reply
//! printed by the installed Microsoft Edge, headless, so Arabic shaping and
//! right-to-left layout come from the browser engine), Markdown or text, into
//! `Documents\LocalAiChat` (never over an existing file). See `docs/API.md`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server::AppState;
use crate::tools::write::{free_name, ooxml, slug, without_title_heading};

/// Largest reply text / HTML accepted (bytes).
pub const MAX_BODY: usize = 2 * 1024 * 1024;
/// Edge gets this long to print the PDF.
const PDF_TIMEOUT: Duration = Duration::from_secs(60);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/save-reply", post(save_reply))
        .route("/save-reply/reveal", post(reveal))
}

#[derive(Deserialize)]
struct SaveReq {
    /// "docx" | "pdf" | "md" | "txt"
    format: String,
    #[serde(default)]
    title: String,
    /// The reply in Markdown (docx, md, txt).
    #[serde(default)]
    markdown: String,
    /// The reply as rendered HTML (pdf).
    #[serde(default)]
    html: String,
}

async fn save_reply(State(s): State<AppState>, Json(req): Json<SaveReq>) -> ApiResult<Json<Value>> {
    let ext: &'static str = match req.format.as_str() {
        "docx" => "docx",
        "pdf" => "pdf",
        "md" => "md",
        "txt" => "txt",
        _ => return Err(ApiError::bad_request("format: docx, pdf, md or txt")),
    };
    if req.markdown.len() > MAX_BODY || req.html.len() > MAX_BODY {
        return Err(ApiError::bad_request("the reply is too long").with_code("too_large"));
    }
    let src = if ext == "pdf" {
        &req.html
    } else {
        &req.markdown
    };
    if src.trim().is_empty() {
        return Err(ApiError::bad_request("nothing to save").with_code("empty"));
    }
    let title: String = req.title.trim().chars().take(200).collect();
    let dir = s.paths.export_dir.clone();
    let path = tokio::task::spawn_blocking(move || -> Result<PathBuf, ApiError> {
        let bytes = match ext {
            "docx" => {
                let md = without_title_heading(&title, &req.markdown);
                ooxml::docx(&title, md).map_err(internal)?
            }
            "md" => req.markdown.into_bytes(),
            "txt" => plain_text(&req.markdown).into_bytes(),
            _ => print_pdf(&printable_html(&title, &req.html))?,
        };
        std::fs::create_dir_all(&dir).map_err(internal)?;
        let path = free_name(&dir, &slug(&title), ext);
        write_new(&path, &bytes).map_err(internal)?;
        Ok(path)
    })
    .await
    .map_err(internal)??;
    Ok(Json(json!({ "path": path })))
}

#[derive(Deserialize)]
struct RevealReq {
    path: String,
}

/// Shows a saved file in Explorer (only files in the export folder).
async fn reveal(State(s): State<AppState>, Json(req): Json<RevealReq>) -> ApiResult<Json<Value>> {
    let p = PathBuf::from(&req.path);
    let inside = p.parent() == Some(s.paths.export_dir.as_path()) && p.is_file();
    if !inside {
        return Err(ApiError::bad_request("not a saved reply").with_code("not_allowed"));
    }
    super::export::reveal_in_explorer(&p);
    Ok(Json(json!({ "ok": true })))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Markdown → plain text: heading marks, emphasis, code fences and the link
/// syntax are dropped; list markers and table bars stay readable. Pure.
pub fn plain_text(md: &str) -> String {
    let mut out = Vec::new();
    for line in md.replace('\r', "").lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            continue;
        }
        let t = t.trim_start_matches('#').trim_start();
        let t = if line.trim_start().starts_with('#') {
            t
        } else {
            line
        };
        let mut s = t.replace("**", "").replace("__", "").replace('`', "");
        // [text](url) → text (url)
        while let Some(a) = s.find("](") {
            let Some(open) = s[..a].rfind('[') else { break };
            let Some(close) = s[a..].find(')').map(|c| a + c) else {
                break;
            };
            let text = s[open + 1..a].to_string();
            let url = s[a + 2..close].to_string();
            s.replace_range(open..=close, &format!("{text} ({url})"));
        }
        out.push(s);
    }
    out.join("\r\n")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A standalone page for printing: no scripts (CSP), right to left with each
/// block picking its own direction, code left to right. The title is only the
/// page's `<title>` (it usually is the reply's own first heading). Pure.
pub fn printable_html(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"ar\" dir=\"rtl\"><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\
         <title>{t}</title><style>{css}</style></head><body>{body}</body></html>",
        t = esc(title),
        css = PRINT_CSS,
    )
}

const PRINT_CSS: &str = "@page{size:A4;margin:18mm 16mm}\
body{font-family:'Segoe UI',Tahoma,Arial,sans-serif;font-size:12pt;line-height:1.7;color:#111;background:#fff}\
p,h1,h2,h3,h4,h5,h6,li,blockquote,th,td{unicode-bidi:plaintext;text-align:start}\
h1{font-size:20pt;margin:0 0 12pt}h2{font-size:16pt}h3{font-size:14pt}\
ul,ol{padding-inline:22pt}table{border-collapse:collapse;margin:0 0 10pt}\
th,td{border:1px solid #999;padding:4pt 8pt}th{background:#eee}\
blockquote{border-inline-start:3px solid #bbb;margin:0 0 10pt;padding-inline-start:10pt;color:#444}\
code{font-family:Consolas,'Courier New',monospace;font-size:.9em;background:#f2f2f2;padding:0 3pt;border-radius:3pt;direction:ltr;unicode-bidi:isolate}\
.codebox{direction:ltr;margin:0 0 10pt}.codebar,button{display:none}\
pre{white-space:pre-wrap;background:#f6f6f6;border:1px solid #ddd;border-radius:4pt;padding:8pt;direction:ltr;text-align:left}\
pre code{background:none;padding:0}a{color:#0645ad}";

/// The installed Microsoft Edge (`msedge.exe`), if any.
pub fn find_edge() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join(r"Microsoft\Edge\Application\msedge.exe"))
        .find(|p| p.is_file())
}

/// Prints `html` to PDF with headless Edge (its own throw-away profile, so it
/// never hands the job to the user's open Edge). Scripts are off by the page's CSP
/// (Edge's `--blink-settings=scriptEnabled=false` stops it printing at all). Blocking.
fn print_pdf(html: &str) -> Result<Vec<u8>, ApiError> {
    let edge = find_edge().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Microsoft Edge was not found",
        )
        .with_code("pdf_unavailable")
    })?;
    let work = std::env::temp_dir().join(format!("lemon-pdf-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&work).map_err(internal)?;
    let result = (|| {
        let page = work.join("reply.html");
        let out = work.join("reply.pdf");
        std::fs::write(&page, html).map_err(internal)?;
        let url = format!("file:///{}", page.to_string_lossy().replace('\\', "/"));
        let mut cmd = std::process::Command::new(&edge);
        cmd.args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-sync",
            "--no-pdf-header-footer",
        ])
        .arg(format!(
            "--user-data-dir={}",
            work.join("profile").display()
        ))
        .arg(format!("--print-to-pdf={}", out.display()))
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("cannot start Edge: {e}"),
            )
            .with_code("pdf_unavailable")
        })?;
        let start = Instant::now();
        loop {
            if child.try_wait().map_err(internal)?.is_some() {
                break;
            }
            if start.elapsed() > PDF_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    ApiError::new(StatusCode::GATEWAY_TIMEOUT, "Edge took too long")
                        .with_code("pdf_failed"),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        match std::fs::read(&out) {
            Ok(b) if b.starts_with(b"%PDF") => Ok(b),
            _ => Err(
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Edge made no PDF")
                    .with_code("pdf_failed"),
            ),
        }
    })();
    // Edge may still hold its profile for a moment after it exits.
    for _ in 0..20 {
        if std::fs::remove_dir_all(&work).is_ok() || !work.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_drops_markdown_marks() {
        let md = "# عنوان\n\n**مهم** و `ملاحظات.txt`\n- بند\n```\ncode\n```\n[موقع](https://a.b)";
        assert_eq!(
            plain_text(md),
            "عنوان\r\n\r\nمهم و ملاحظات.txt\r\n- بند\r\ncode\r\nموقع (https://a.b)"
        );
    }

    #[test]
    fn printable_html_is_rtl_without_scripts() {
        let h = printable_html("تقرير <1>", "<p dir=\"auto\">مرحبا</p>");
        assert!(h.contains("dir=\"rtl\""));
        assert!(h.contains("default-src 'none'"));
        assert!(h.contains("<title>تقرير &lt;1&gt;</title>"));
        assert!(h.contains("<p dir=\"auto\">مرحبا</p>"));
    }
}
