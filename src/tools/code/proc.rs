//! Runs one command for the coding tools: no window, no stdin, stdout and
//! stderr captured up to a cap, a timeout, and the whole process tree in a
//! Job Object (`KILL_ON_JOB_CLOSE`, optional memory limit). The job is owned by
//! the running future: a timeout, a stopped turn or a cancelled task drops it,
//! and dropping it kills every process the command started. Processes the
//! command leaves behind are killed when it ends, too.
//!
//! The process is put into the job right after it starts; a child it spawns in
//! that first instant (before `AssignProcessToJobObject`) would escape the job.
//! PowerShell and the interpreters take far longer than that to run user code.

use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;

/// What one run produced.
#[derive(Debug, Default)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    /// Some output was cut at the cap.
    pub truncated: bool,
    pub ms: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub timeout: Duration,
    /// Bytes for the whole job (`None` = no limit).
    pub memory: Option<usize>,
    /// Bytes kept of each stream.
    pub max_out: usize,
}

#[cfg(windows)]
mod job {
    use std::io;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// A kill-on-close job (like `engine::job::Job`) with an optional memory limit.
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a kernel object handle, usable from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new(memory: Option<usize>) -> io::Result<Self> {
            // SAFETY: an anonymous job; the handle is owned by `Job` and closed once in `Drop`.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let job = Job(h);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
                if let Some(m) = memory {
                    info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                    info.JobMemoryLimit = m;
                }
                let ok = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn assign(&self, process: std::os::windows::io::RawHandle) -> io::Result<()> {
            // SAFETY: both handles are valid for the duration of the call.
            if unsafe { AssignProcessToJobObject(self.0, process as HANDLE) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: owned handle, closed once. Closing kills the job's processes.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Reads `r` to its end, keeping at most `cap` bytes (the rest is read and dropped,
/// so the child never blocks on a full pipe).
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(mut r: R, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut cut = false;
    let mut buf = [0u8; 8192];
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                cut |= n > room;
            }
        }
    }
    (kept, cut)
}

/// UTF-8 text of `bytes`, cut on a character boundary.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Starts `cmd` and waits for it under `limits`. Dropping the future kills the tree.
pub async fn run(mut cmd: tokio::process::Command, limits: Limits) -> std::io::Result<Output> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = CREATE_NO_WINDOW;
    #[cfg(windows)]
    let job = job::Job::new(limits.memory)?;
    let start = Instant::now();
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    if let Some(h) = child.raw_handle()
        && let Err(e) = job.assign(h)
    {
        let _ = child.kill().await;
        return Err(e);
    }
    let out = child
        .stdout
        .take()
        .map(|s| tokio::spawn(read_capped(s, limits.max_out)));
    let err = child
        .stderr
        .take()
        .map(|s| tokio::spawn(read_capped(s, limits.max_out)));
    let waited = tokio::time::timeout(limits.timeout, child.wait()).await;
    // First the job (kills the tree, closes every copy of the pipes), then the readers:
    // reading to the end first would hang on a grandchild that holds the pipe open.
    #[cfg(windows)]
    drop(job);
    let (exit_code, timed_out) = match waited {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(e),
        Err(_) => {
            let _ = child.kill().await;
            (None, true)
        }
    };
    let join = |h: Option<tokio::task::JoinHandle<(Vec<u8>, bool)>>| async move {
        match h {
            Some(h) => tokio::time::timeout(Duration::from_secs(3), h)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default(),
            None => (Vec::new(), false),
        }
    };
    let (o, oc) = join(out).await;
    let (e, ec) = join(err).await;
    Ok(Output {
        stdout: text(&o),
        stderr: text(&e),
        exit_code,
        timed_out,
        truncated: oc || ec,
        ms: start.elapsed().as_millis() as u64,
    })
}

/// Standard base64 (for `-EncodedCommand`).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Windows PowerShell (always present on Windows 10/11).
pub fn powershell_exe() -> std::path::PathBuf {
    let windows = std::env::var_os("SystemRoot").map_or_else(
        || std::path::PathBuf::from(r"C:\Windows"),
        std::path::PathBuf::from,
    );
    windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// `powershell.exe -NoProfile -NonInteractive -EncodedCommand <script>` in `cwd`.
/// The script first sets UTF-8 output, so Arabic text comes back intact.
/// `-EncodedCommand` passes the text exactly (no command-line quoting rules).
pub fn powershell(script: &str, cwd: &std::path::Path) -> tokio::process::Command {
    let full = format!(
        "$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8\n{script}"
    );
    let utf16: Vec<u8> = full.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut cmd = tokio::process::Command::new(powershell_exe());
    cmd.args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(base64(&utf16))
        .current_dir(cwd);
    cmd
}

/// The first `name` on PATH (`python.exe`, `node.exe`), skipping the Store's
/// `WindowsApps` stubs (they open the Store instead of running code).
pub fn on_path(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|d| !d.to_string_lossy().to_lowercase().contains("windowsapps"))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Text cut to at most `max` characters (with a note when cut).
pub fn cap(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}\n[… cut]", &s[..i]),
        None => s.to_string(),
    }
}
