//! `read_file`: reads one file the user can see in a confirmation card
//! («يقرأ Lemon هذا الملف: …»). Only a path that `search_files` returned in this
//! conversation, or that the user picked, is accepted ([`super::may_read`]).
//! Text comes from `assistants::extract` (the formats the knowledge base reads),
//! read-only, at most [`MAX_BYTES`] of file and [`MAX_CHARS`] of text.
//!
//! The file is opened once, before the card, and that same handle is read after
//! approval ([`open_checked`]), so a swap or a link change in between cannot
//! change what is read. Network paths are refused before any file-system call.

use serde_json::{Value, json};

use super::{Ctx, Done, ToolError, wrap_data};
use crate::assistants::extract;

pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_CHARS: usize = 30_000;

/// Who a file is: volume serial number and file index (Windows), so a path that
/// now points elsewhere is not mistaken for the file that was approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId {
    pub volume: u32,
    pub index: u64,
}

/// A file opened once, before the card: the same handle is read after approval.
#[derive(Debug)]
pub struct Opened {
    pub file: std::fs::File,
    pub id: FileId,
}

#[cfg(windows)]
pub fn file_id(file: &std::fs::File) -> std::io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // SAFETY: plain data, filled by the call below.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is valid for the life of `file`; `info` is a valid out pointer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(FileId {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

#[cfg(not(windows))]
pub fn file_id(file: &std::fs::File) -> std::io::Result<FileId> {
    Ok(FileId {
        volume: 0,
        index: file.metadata()?.len(),
    })
}

/// The path the handle really is (links and junctions resolved), without the
/// `\\?\` prefix; `\\?\UNC\...` is left as is (it is refused by the caller).
#[cfg(windows)]
fn final_path(file: &std::fs::File) -> std::io::Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut buf = vec![0u16; 32_768];
    // SAFETY: the handle is valid; `buf` is writable for `buf.len()` units.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            buf.as_mut_ptr(),
            buf.len() as u32,
            0,
        )
    } as usize;
    if n == 0 || n >= buf.len() {
        return Err(std::io::Error::last_os_error());
    }
    let s = String::from_utf16_lossy(&buf[..n]);
    Ok(match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with(r"UNC\") => rest.to_string(),
        _ => s,
    })
}

#[cfg(not(windows))]
fn final_path(_file: &std::fs::File) -> std::io::Result<String> {
    Err(std::io::Error::other("unsupported platform"))
}

/// Everything checked before the card, on one handle: allowed, not a remote
/// path, a file, small enough, a known type, and really the listed file (the
/// handle's final path equals the requested one, so a link or a junction that
/// leads elsewhere is refused). Blocking: call it from `spawn_blocking`.
#[cfg(test)]
pub fn open_checked(conversation: &str, path: &str) -> Result<Opened, ToolError> {
    open_checked_as(conversation, path, None)
}

/// [`open_checked`]; with the PC tools on (`rules`), any path that passes
/// [`super::pc::safety::resolve`] (not protected, not hidden or system, not a
/// link) may be read, not only the found or picked ones.
pub fn open_checked_as(
    conversation: &str,
    path: &str,
    rules: Option<&super::pc::safety::Rules>,
) -> Result<Opened, ToolError> {
    if let Some(rules) = rules {
        super::pc::safety::resolve(path, rules)?.existing_plain()?;
    } else if !super::may_read(conversation, path) {
        return Err(ToolError::new(
            "not_allowed",
            "only a file that search_files returned in this conversation, or that the user \
             picked, can be read; search for it first",
        ));
    }
    // Before any file-system call, so no network connection starts without consent.
    if super::is_remote(path) {
        return Err(ToolError::new(
            "remote_path",
            "files on network shares or network drives are not read",
        ));
    }
    let open_err =
        |e: std::io::Error| ToolError::new("read_error", format!("cannot open the file: {e}"));
    let file = std::fs::File::open(path).map_err(open_err)?;
    let meta = file.metadata().map_err(open_err)?;
    if !meta.is_file() {
        return Err(ToolError::new("read_error", "this is a folder, not a file"));
    }
    if meta.len() > MAX_BYTES {
        return Err(ToolError::new(
            "too_large",
            format!("the file is larger than {} MB", MAX_BYTES / (1024 * 1024)),
        ));
    }
    if !extract::is_supported(path) {
        return Err(ToolError::new(
            "unsupported",
            "Lemon cannot read this file type (it reads txt, md, pdf, csv, json and other text files)",
        ));
    }
    let resolved = final_path(&file).map_err(open_err)?;
    let same = match (super::path_key(&resolved), super::path_key(path)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !same {
        return Err(ToolError::new(
            "redirected",
            "this path is, or goes through, a link that leads to another place, so it is not read",
        ));
    }
    let id = file_id(&file).map_err(open_err)?;
    Ok(Opened { file, id })
}

/// At most `cap` bytes from the start of `file`.
pub fn read_capped(file: std::fs::File, cap: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(cap).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `text` cut to `max` characters; true when it was cut.
pub fn cap(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

pub async fn run(ctx: &Ctx, args: &Value) -> Result<Done, ToolError> {
    let path = args["path"].as_str().unwrap_or_default().trim().to_string();
    let (conv, p) = (ctx.conversation_id.clone(), path.clone());
    let rules = ctx.pc.as_ref().map(|pc| pc.rules.clone());
    let opened = tokio::task::spawn_blocking(move || open_checked_as(&conv, &p, rules.as_ref()))
        .await
        .map_err(|e| ToolError::new("read_error", e.to_string()))??;
    // No card only inside a folder the user allowed, and only while no file's text
    // is in the turn yet (see `Ctx::tainted`).
    let key = super::pc::safety::key(&path).unwrap_or_default();
    let allowed = ctx.pc.as_ref().is_some_and(|pc| pc.in_allowed(&key))
        && !ctx.tainted.load(std::sync::atomic::Ordering::SeqCst);
    if !allowed {
        // With the PC tools on, the card may offer to allow the file's folder.
        let folder = ctx.pc.as_ref().and_then(|pc| {
            let parent = std::path::Path::new(&path).parent()?;
            super::pc::allowable_folder(&parent.to_string_lossy(), &pc.rules).ok()
        });
        super::ask_user(
            ctx,
            json!({ "name": "read_file", "path": path, "folder": folder }),
            "the user did not allow reading this file",
        )
        .await?;
    }
    // Read the handle that was checked, never the path again, and never more than the cap.
    let bytes = tokio::task::spawn_blocking(move || {
        // Same file as when the card was shown.
        if file_id(&opened.file)? != opened.id {
            return Err(std::io::Error::other("the file changed"));
        }
        read_capped(opened.file, MAX_BYTES + 1)
    })
    .await
    .map_err(|e| ToolError::new("read_error", e.to_string()))?
    .map_err(|e| ToolError::new("read_error", format!("cannot read the file: {e}")))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ToolError::new(
            "too_large",
            "the file grew past the size limit",
        ));
    }
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let got = extract::extract(&name, bytes)
        .await
        .map_err(|e| ToolError::new("read_error", format!("{e:#}")))?;
    // The file's text is now in the model's context: see `Ctx::tainted`.
    ctx.tainted.store(true, std::sync::atomic::Ordering::SeqCst);
    let (text, truncated) = cap(&got.text, MAX_CHARS);
    let mut body = text.to_string();
    if truncated {
        body.push_str(&format!("\n[… cut after {MAX_CHARS} characters]"));
    }
    Ok(Done {
        content: wrap_data("نص من ملف", "Text from a file", &body),
        ui: json!({
            "path": path,
            "chars": got.text.chars().count(),
            "truncated": truncated,
            "warning": got.warning,
        }),
    })
}
