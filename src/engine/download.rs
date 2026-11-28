//! Verified, resumable model downloads (Lemon 3.0, WP2).
//!
//! - The file is written to `<dest>.part`; an existing `.part` is resumed with
//!   an HTTP `Range` request (a server that ignores it restarts from zero).
//! - Before any byte is fetched, the volume must have the missing bytes free
//!   plus a 10 % margin ([`DlError::DiskFull`]); a write that still runs out of
//!   space maps to the same error.
//! - The size must match exactly and the SHA-256 is checked before the file is
//!   renamed into place; on a mismatch the `.part` is deleted.
//! - Cancelling (the `cancel` future resolving, or dropping the future) keeps
//!   the `.part` for the next attempt.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// A read that stalls this long fails the download (it can be resumed).
const STALL: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum DlError {
    /// Not enough free space (bytes needed incl. margin, bytes free).
    DiskFull {
        need: u64,
        free: u64,
    },
    /// Size or SHA-256 differ from the pinned values; the partial file was removed.
    Checksum(String),
    /// Network or HTTP error; the partial file is kept for a resume.
    Http(String),
    Io(std::io::Error),
    Canceled,
}

impl DlError {
    /// Machine-readable code for the API (`{"error", "code"}`).
    pub fn code(&self) -> &'static str {
        match self {
            DlError::DiskFull { .. } => "disk_full",
            DlError::Checksum(_) => "checksum",
            DlError::Http(_) => "network",
            DlError::Io(_) => "io",
            DlError::Canceled => "canceled",
        }
    }
}

impl std::fmt::Display for DlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DlError::DiskFull { need, free } => write!(
                f,
                "not enough disk space: {} MB needed, {} MB free",
                need / 1_000_000,
                free / 1_000_000
            ),
            DlError::Checksum(m) => write!(f, "download is corrupt: {m}"),
            DlError::Http(m) => write!(f, "download failed: {m}"),
            DlError::Io(e) => write!(f, "could not write the file: {e}"),
            DlError::Canceled => write!(f, "download canceled"),
        }
    }
}

impl From<std::io::Error> for DlError {
    fn from(e: std::io::Error) -> Self {
        if is_disk_full(&e) {
            DlError::DiskFull { need: 0, free: 0 }
        } else {
            DlError::Io(e)
        }
    }
}

/// ERROR_HANDLE_DISK_FULL (39), ERROR_DISK_FULL (112), or ENOSPC.
pub fn is_disk_full(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(39) | Some(112))
}

/// Missing bytes plus a 10 % margin must be free.
pub fn check_space(missing: u64, free: Option<u64>) -> Result<(), DlError> {
    let need = missing + missing / 10;
    match free {
        Some(free) if free < need => Err(DlError::DiskFull { need, free }),
        _ => Ok(()),
    }
}

/// Free bytes on the volume holding `dir` (None when unknown).
#[cfg(windows)]
pub fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated; the out pointer is valid; the others may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_dir: &Path) -> Option<u64> {
    None
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Download `url` to `dest` (exactly `size` bytes with SHA-256 `sha256`).
/// `progress(done)` is called as bytes arrive; when `cancel` resolves the
/// download stops and the partial file is kept.
pub async fn fetch(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    size: u64,
    sha256: &str,
    mut progress: impl FnMut(u64),
    cancel: impl Future<Output = ()>,
) -> Result<(), DlError> {
    tokio::pin!(cancel);
    let dir = dest
        .parent()
        .ok_or_else(|| DlError::Io(std::io::Error::other("no parent folder")))?;
    tokio::fs::create_dir_all(dir).await?;
    let part = part_path(dest);

    let mut have = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    if have > size {
        tokio::fs::remove_file(&part).await?;
        have = 0;
    }
    check_space(size - have, free_space(dir))?;

    // Hash what is already there (resume), off the async threads.
    let mut hasher = Sha256::new();
    if have > 0 {
        let p = part.clone();
        hasher = tokio::task::spawn_blocking(move || -> std::io::Result<Sha256> {
            use std::io::Read as _;
            let mut h = Sha256::new();
            let mut f = std::fs::File::open(p)?;
            let mut buf = vec![0u8; 1 << 20];
            loop {
                match f.read(&mut buf)? {
                    0 => return Ok(h),
                    n => h.update(&buf[..n]),
                }
            }
        })
        .await
        .map_err(|e| DlError::Io(std::io::Error::other(e)))??;
        progress(have);
    }

    if have < size {
        let mut req = http.get(url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let resp = tokio::select! {
            _ = &mut cancel => return Err(DlError::Canceled),
            r = tokio::time::timeout(STALL, req.send()) => r
                .map_err(|_| DlError::Http("no answer".into()))?
                .map_err(|e| DlError::Http(e.to_string()))?,
        };
        let status = resp.status();
        let mut file = if have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT {
            tokio::fs::OpenOptions::new()
                .append(true)
                .open(&part)
                .await?
        } else if status.is_success() {
            // 200: the server sent the whole file; start over.
            have = 0;
            hasher = Sha256::new();
            tokio::fs::File::create(&part).await?
        } else {
            return Err(DlError::Http(format!("HTTP {status}")));
        };

        let mut body = resp.bytes_stream();
        let mut done = have;
        loop {
            let chunk = tokio::select! {
                _ = &mut cancel => {
                    file.flush().await?;
                    return Err(DlError::Canceled);
                }
                c = tokio::time::timeout(STALL, body.next()) => c
                    .map_err(|_| DlError::Http("the download stalled".into()))?,
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|e| DlError::Http(e.to_string()))?;
            done += chunk.len() as u64;
            if done > size {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(DlError::Checksum(format!("more than {size} bytes")));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            progress(done);
        }
        file.flush().await?;
        file.sync_all().await?;
        if done < size {
            return Err(DlError::Http(format!(
                "connection closed after {done} of {size} bytes"
            )));
        }
    }

    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(sha256) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(DlError::Checksum(format!(
            "SHA-256 {digest} does not match {sha256}"
        )));
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use axum::{
        Router,
        body::Body,
        extract::State,
        http::{HeaderMap, StatusCode, header},
        response::{IntoResponse, Response},
        routing::get,
    };

    use super::*;

    /// Serves `data` with Range support; the first response is cut after
    /// `cut` bytes (0 = never), like a dropped connection.
    #[derive(Clone)]
    pub(crate) struct Fixture {
        data: Arc<Vec<u8>>,
        cut: Arc<AtomicU64>,
        pub(crate) requests: Arc<AtomicU64>,
    }

    async fn serve(State(f): State<Fixture>, headers: HeaderMap) -> Response {
        f.requests.fetch_add(1, Ordering::SeqCst);
        let start = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.trim_end_matches('-').parse::<usize>().ok());
        let from = start.unwrap_or(0);
        let mut body = f.data[from..].to_vec();
        let cut = f.cut.swap(0, Ordering::SeqCst) as usize;
        let status = if start.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        };
        if cut > 0 {
            body.truncate(cut);
            use futures_util::stream;
            let first = stream::once(async move { Ok::<_, std::io::Error>(body) });
            let drop_it = stream::once(async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Err(std::io::Error::other("connection dropped"))
            });
            return (status, Body::from_stream(first.chain(drop_it))).into_response();
        }
        (status, body).into_response()
    }

    /// A local server for `data` (also used by `engine::install`'s tests).
    pub(crate) async fn fixture(data: Vec<u8>, cut: u64) -> (String, Fixture) {
        let f = Fixture {
            data: Arc::new(data),
            cut: Arc::new(AtomicU64::new(cut)),
            requests: Arc::new(AtomicU64::new(0)),
        };
        let app = Router::new()
            .route("/m.gguf", get(serve))
            .with_state(f.clone());
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!("http://{}/m.gguf", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, f)
    }

    fn data() -> (Vec<u8>, String) {
        let d: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sha = Sha256::digest(&d)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        (d, sha)
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lemon-dl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn never() -> std::future::Pending<()> {
        std::future::pending()
    }

    #[tokio::test]
    async fn interrupted_download_resumes() {
        let (d, sha) = data();
        let (url, f) = fixture(d.clone(), 100_000).await;
        let dir = tmp();
        let dest = dir.join("m.gguf");
        let http = reqwest::Client::new();
        let size = d.len() as u64;

        let e = fetch(&http, &url, &dest, size, &sha, |_| {}, never()).await;
        assert!(matches!(e, Err(DlError::Http(_))), "{e:?}");
        assert!(!dest.exists());
        let kept = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert!(kept > 0 && kept <= 100_000, "{kept}");

        let mut seen = Vec::new();
        fetch(&http, &url, &dest, size, &sha, |n| seen.push(n), never())
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), d);
        assert!(!part_path(&dest).exists());
        assert_eq!(seen.first(), Some(&kept), "resumed, not restarted");
        assert_eq!(seen.last(), Some(&size));
        assert_eq!(f.requests.load(Ordering::SeqCst), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_corrupted_byte_is_rejected() {
        let (mut d, sha) = data();
        d[123_456] ^= 0x01;
        let (url, _f) = fixture(d.clone(), 0).await;
        let dir = tmp();
        let dest = dir.join("m.gguf");
        let e = fetch(
            &reqwest::Client::new(),
            &url,
            &dest,
            d.len() as u64,
            &sha,
            |_| {},
            never(),
        )
        .await;
        assert!(matches!(&e, Err(DlError::Checksum(_))), "{e:?}");
        assert_eq!(e.unwrap_err().code(), "checksum");
        assert!(!dest.exists() && !part_path(&dest).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn wrong_size_and_http_errors() {
        let (d, sha) = data();
        let (url, _f) = fixture(d.clone(), 0).await;
        let dir = tmp();
        let dest = dir.join("m.gguf");
        let http = reqwest::Client::new();
        // Server sends more than pinned.
        let e = fetch(&http, &url, &dest, 1000, &sha, |_| {}, never()).await;
        assert!(matches!(e, Err(DlError::Checksum(_))), "{e:?}");
        // 404.
        let e = fetch(&http, &format!("{url}x"), &dest, 10, &sha, |_| {}, never()).await;
        assert!(matches!(e, Err(DlError::Http(_))), "{e:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn cancel_keeps_the_partial_file() {
        let (d, sha) = data();
        let (url, _f) = fixture(d.clone(), 0).await;
        let dir = tmp();
        let dest = dir.join("m.gguf");
        let e = fetch(
            &reqwest::Client::new(),
            &url,
            &dest,
            d.len() as u64,
            &sha,
            |_| {},
            std::future::ready(()),
        )
        .await;
        assert!(matches!(e, Err(DlError::Canceled)), "{e:?}");
        assert!(!dest.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn disk_space_needs_a_ten_percent_margin() {
        assert!(check_space(1000, Some(1100)).is_ok());
        let e = check_space(1000, Some(1099)).unwrap_err();
        assert!(matches!(
            e,
            DlError::DiskFull {
                need: 1100,
                free: 1099
            }
        ));
        assert_eq!(e.code(), "disk_full");
        assert!(check_space(1000, None).is_ok());
        assert!(is_disk_full(&std::io::Error::from_raw_os_error(112)));
        assert!(is_disk_full(&std::io::Error::from_raw_os_error(39)));
        assert!(!is_disk_full(&std::io::Error::from_raw_os_error(5)));
        assert_eq!(
            DlError::from(std::io::Error::from_raw_os_error(112)).code(),
            "disk_full"
        );
        if cfg!(windows) {
            assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
        }
    }

    #[tokio::test]
    async fn too_little_space_fails_before_any_request() {
        let (d, sha) = data();
        let (url, f) = fixture(d, 0).await;
        let dir = tmp();
        let free = free_space(&dir);
        if let Some(free) = free {
            let e = fetch(
                &reqwest::Client::new(),
                &url,
                &dir.join("m.gguf"),
                free,
                &sha,
                |_| {},
                never(),
            )
            .await;
            assert!(matches!(e, Err(DlError::DiskFull { .. })), "{e:?}");
            assert_eq!(f.requests.load(Ordering::SeqCst), 0);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
