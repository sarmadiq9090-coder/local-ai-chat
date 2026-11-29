//! Chat attachments (the composer's «+» menu → File): text from a PDF or Word
//! (.docx) file, so the chat can send it to the model like a text file.
//! PDFs go through the knowledge-base extractor (`assistants::extract`);
//! .docx is read here (zip → `word/document.xml` → paragraphs). Plain text
//! files never come here: the UI decodes them itself. See `docs/API.md`.

use std::io::Read;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::assistants::extract;
use crate::error::{ApiError, ApiResult};
use crate::server::AppState;

/// Largest file accepted.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Longest text returned (characters); longer text is cut and `truncated` is set.
pub const MAX_TEXT_CHARS: usize = 200_000;
/// Largest inflated `word/document.xml` read (guards against zip bombs).
const MAX_XML_BYTES: u64 = 64 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/attach/extract",
        post(extract_text).layer(DefaultBodyLimit::max(MAX_FILE_BYTES)),
    )
}

#[derive(Deserialize)]
struct NameQuery {
    name: String,
}

/// `POST /attach/extract?name=<file name>`, body = the file's bytes.
async fn extract_text(Query(q): Query<NameQuery>, body: Bytes) -> ApiResult<Json<Value>> {
    let name = q.name.trim().to_string();
    if body.len() > MAX_FILE_BYTES {
        return Err(ApiError::bad_request("file too large").with_code("too_large"));
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let (text, warning) = match ext.as_str() {
        "pdf" => {
            let ex = extract::extract(&name, body.to_vec())
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()).with_code("unreadable"))?;
            (ex.text, ex.warning)
        }
        "docx" => {
            let bytes = body.to_vec();
            let text = tokio::task::spawn_blocking(move || docx_text(&bytes))
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?
                .map_err(|e| ApiError::bad_request(e).with_code("unreadable"))?;
            (extract::normalize(&text), None)
        }
        _ => {
            return Err(
                ApiError::bad_request(format!("unsupported file type: {name}"))
                    .with_code("unsupported"),
            );
        }
    };
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("no text in the file").with_code("no_text"));
    }
    let (text, truncated) = cap_chars(text, MAX_TEXT_CHARS);
    Ok(Json(json!({
        "name": name,
        "text": text,
        "truncated": truncated,
        "warning": warning,
    })))
}

/// Cut `text` to at most `max` characters (on a char boundary).
fn cap_chars(text: String, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((i, _)) => (text[..i].to_string(), true),
        None => (text, false),
    }
}

fn u16_at(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}

fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

/// The bytes of one zip entry (stored or deflated), read from memory.
fn zip_entry(zip: &[u8], wanted: &str) -> Result<Vec<u8>, String> {
    let bad = || "not a Word (.docx) file".to_string();
    let eocd = (0..zip.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(zip, i) == 0x0605_4b50)
        .ok_or_else(bad)?;
    let (count, cd_off) = (u16_at(zip, eocd + 10), u32_at(zip, eocd + 16));
    let mut i = cd_off;
    for _ in 0..count {
        if i + 46 > zip.len() || u32_at(zip, i) != 0x0201_4b50 {
            return Err(bad());
        }
        let (method, comp, local) = (
            u16_at(zip, i + 10),
            u32_at(zip, i + 20),
            u32_at(zip, i + 42),
        );
        let (n, e, c) = (
            u16_at(zip, i + 28),
            u16_at(zip, i + 30),
            u16_at(zip, i + 32),
        );
        let name = zip.get(i + 46..i + 46 + n).ok_or_else(bad)?;
        if name == wanted.as_bytes() {
            if local + 30 > zip.len() || u32_at(zip, local) != 0x0403_4b50 {
                return Err(bad());
            }
            let start = local + 30 + u16_at(zip, local + 26) + u16_at(zip, local + 28);
            let raw = zip.get(start..start + comp).ok_or_else(bad)?;
            let mut out = Vec::new();
            let read = match method {
                0 => raw.take(MAX_XML_BYTES).read_to_end(&mut out),
                8 => flate2::read::DeflateDecoder::new(raw)
                    .take(MAX_XML_BYTES)
                    .read_to_end(&mut out),
                _ => return Err(bad()),
            };
            read.map_err(|_| bad())?;
            return Ok(out);
        }
        i += 46 + n + e + c;
    }
    Err(bad())
}

/// Plain text of a .docx: one line per paragraph, tabs and line breaks kept.
pub fn docx_text(zip: &[u8]) -> Result<String, String> {
    let xml = zip_entry(zip, "word/document.xml")?;
    let xml = String::from_utf8_lossy(&xml);
    let mut out = String::new();
    let mut rest = xml.as_ref();
    while let Some(lt) = rest.find('<') {
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let tag_name = tag.split([' ', '/']).next().unwrap_or("");
        match tag_name {
            // Text run: everything up to `</w:t>` (unless self-closing `<w:t/>`).
            "w:t" if !tag.ends_with('/') => {
                let end = rest.find("</w:t>").unwrap_or(rest.len());
                out.push_str(&unescape(&rest[..end]));
                rest = &rest[end..];
            }
            "w:tab" => out.push('\t'),
            "w:br" | "w:cr" => out.push('\n'),
            _ if tag == "/w:p" => out.push('\n'),
            _ => {}
        }
    }
    Ok(out)
}

/// XML entities of text content (`&amp;` `&lt;` … and `&#…;`).
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&j| j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::install::tests::make_zip;

    const DOC: &str = r#"<?xml version="1.0"?><w:document><w:body><w:p><w:r><w:t>مرحبا</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> بالعالم &amp; R&amp;D</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>خلية</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Line</w:t><w:br/><w:t>&#1604;</w:t></w:r></w:p></w:body></w:document>"#;

    #[test]
    fn docx_paragraphs_tabs_and_entities() {
        for deflate in [false, true] {
            let zip = make_zip(
                &[
                    ("[Content_Types].xml", b"<Types/>"),
                    ("word/document.xml", DOC.as_bytes()),
                ],
                deflate,
            );
            assert_eq!(
                docx_text(&zip).unwrap(),
                "مرحبا\t بالعالم & R&D\nخلية\nLine\nل\n"
            );
        }
    }

    #[test]
    fn not_a_docx() {
        assert!(docx_text(b"hello").is_err());
        let zip = make_zip(&[("a.txt", b"x")], true);
        assert!(docx_text(&zip).is_err());
    }

    #[test]
    fn text_is_capped_on_a_char_boundary() {
        let (t, cut) = cap_chars("أبجد".into(), 2);
        assert_eq!((t.as_str(), cut), ("أب", true));
        let (t, cut) = cap_chars("ab".into(), 2);
        assert_eq!((t.as_str(), cut), ("ab", false));
    }

    #[test]
    fn unescape_leaves_unknown_entities() {
        assert_eq!(unescape("a &foo; &#x41; &"), "a &foo; A &");
    }
}
