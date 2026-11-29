//! Path rules for the PC tools, and the few Windows calls that change files.
//!
//! Every path a PC tool touches goes through [`resolve`]: an absolute, plain,
//! local path (no `..`, `.`, device, stream or network path), with its folder
//! made canonical (links and 8.3 names resolved) and the last name kept, so a
//! link itself is acted on, never silently followed. The result is refused when
//! it lies in a protected folder ([`Rules`]): Windows, Program Files,
//! ProgramData, AppData (other apps' data), Lemon's own data, the system folders
//! at every drive root. Changes never overwrite (`MoveFileExW` without
//! `MOVEFILE_REPLACE_EXISTING`, `CopyFileW` with fail-if-exists) and deleting
//! only moves to the Recycle Bin (`SHFileOperationW` with `FOF_ALLOWUNDO`).

use std::path::{Path, PathBuf};

use super::super::{ToolError, is_remote, path_key};

/// Names right under any drive root that are never touched (also on D:, E:…).
const PROTECTED_TOP: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "boot",
    "$windows.~bt",
    "$windows.~ws",
    "$winreagent",
    "config.msi",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "bootmgr",
];

/// File types that run code when opened: `open_path` refuses them.
pub const RUNNABLE: &[&str] = &[
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "msi",
    "msp",
    "mst",
    "msc",
    "scr",
    "pif",
    "lnk",
    "url",
    "reg",
    "hta",
    "cpl",
    "jar",
    "inf",
    "sct",
    "appref-ms",
    "application",
    "settingcontent-ms",
    "library-ms",
    "search-ms",
    "gadget",
    "msh",
    "msh1",
    "msh2",
    "mshxml",
    "ins",
    "isp",
    "chm",
    "dll",
    "sys",
    "drv",
    "ocx",
    "scf",
    "appx",
    "appxbundle",
    "msix",
    "msixbundle",
    "py",
    "pyw",
    "pl",
    "rb",
    "sh",
    "vb",
];

/// The protected folders (as [`key`]s) and the folders that may be listed and
/// read but never moved, renamed or deleted themselves (drive roots always).
#[derive(Clone, Debug, Default)]
pub struct Rules {
    roots: Vec<String>,
    fixed: Vec<String>,
}

fn canon_key(p: &Path) -> Option<String> {
    let c = canonical(p).unwrap_or_else(|_| p.to_path_buf());
    key(&c.to_string_lossy())
}

impl Rules {
    /// The real rules: Windows' folders from the environment, AppData, Lemon's
    /// data folders (`extra`) and the folder of Lemon's exe.
    pub fn system(extra: &[PathBuf]) -> Rules {
        let mut dirs: Vec<PathBuf> = [
            "SystemRoot",
            "windir",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
            "APPDATA",
            "LOCALAPPDATA",
            crate::config::DATA_DIR_ENV,
        ]
        .iter()
        .filter_map(|v| std::env::var_os(v).filter(|s| !s.is_empty()))
        .map(PathBuf::from)
        .collect();
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join("AppData"));
        }
        // Lemon's exe and the engine and models next to it (not the whole folder:
        // a portable exe may sit in Downloads or on the Desktop).
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.join("engine"));
                dirs.push(dir.join("models"));
            }
            dirs.push(exe);
        }
        dirs.extend(extra.iter().cloned());
        let mut fixed: Vec<PathBuf> = Vec::new();
        if let Some(home) = dirs::home_dir() {
            if let Some(users) = home.parent() {
                fixed.push(users.to_path_buf());
            }
            fixed.push(home);
        }
        fixed.extend(
            [
                dirs::desktop_dir(),
                dirs::document_dir(),
                dirs::download_dir(),
                dirs::picture_dir(),
                dirs::audio_dir(),
                dirs::video_dir(),
            ]
            .into_iter()
            .flatten(),
        );
        Rules {
            roots: dirs.iter().filter_map(|d| canon_key(d)).collect(),
            fixed: fixed.iter().filter_map(|d| canon_key(d)).collect(),
        }
    }

    /// Rules with the given protected and fixed folders only (tests).
    #[cfg(test)]
    pub fn with(roots: &[&Path], fixed: &[&Path]) -> Rules {
        Rules {
            roots: roots.iter().filter_map(|d| canon_key(d)).collect(),
            fixed: fixed.iter().filter_map(|d| canon_key(d)).collect(),
        }
    }

    /// `key` is, or is inside, a protected folder.
    pub fn protected(&self, key: &str) -> bool {
        let top = key
            .split('\\')
            .nth(1)
            .filter(|_| key.get(..3).is_some_and(is_drive_root));
        top.is_some_and(|t| PROTECTED_TOP.contains(&t)) || self.roots.iter().any(|r| within(key, r))
    }

    /// `key` is a drive root or one of the fixed folders.
    pub fn fixed(&self, key: &str) -> bool {
        is_drive_root(key) || self.fixed.iter().any(|f| f == key)
    }

    /// A protected folder lies inside `key` (e.g. the home folder holds AppData).
    pub fn holds_protected(&self, key: &str) -> bool {
        self.roots.iter().any(|r| r != key && within(r, key))
    }
}

/// `key` equals `folder` or lies inside it (whole names only: `c:\windows2` is
/// not inside `c:\windows`).
pub fn within(key: &str, folder: &str) -> bool {
    key == folder
        || key
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('\\') || folder.ends_with('\\'))
}

/// `X:\` (or `X:`).
pub fn is_drive_root(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/')))
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
}

/// A comparable form of an absolute path: [`path_key`], plus drive roots (`c:\`).
pub fn key(p: &str) -> Option<String> {
    let p = p.trim().replace('/', "\\");
    if is_drive_root(&p) {
        return Some(format!("{}\\", p[..2].to_lowercase()));
    }
    path_key(p.trim_end_matches('\\'))
}

/// `std::fs::canonicalize` without the `\\?\` prefix; a network result is an error.
pub fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    let s = c.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => Err(std::io::Error::other("a network path")),
        Some(rest) => Ok(PathBuf::from(rest)),
        None if s.starts_with(r"\\") => Err(std::io::Error::other("a network path")),
        None => Ok(c),
    }
}

/// A checked path: canonical folder + the name as given.
#[derive(Clone, Debug)]
pub struct Target {
    pub path: PathBuf,
    pub key: String,
    pub meta: Option<std::fs::Metadata>,
}

fn err(code: &'static str, msg: impl Into<String>) -> ToolError {
    ToolError::new(code, msg)
}

#[cfg(windows)]
fn attributes(meta: &std::fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes()
}

#[cfg(not(windows))]
fn attributes(_meta: &std::fs::Metadata) -> u32 {
    0
}

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_REPARSE: u32 = 0x400;

/// A hidden or system entry (listings skip them; no tool acts on them).
pub fn hidden_or_system(meta: &std::fs::Metadata) -> bool {
    attributes(meta) & (ATTR_HIDDEN | ATTR_SYSTEM) != 0
}

/// A link, junction or other reparse point.
pub fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink() || attributes(meta) & ATTR_REPARSE != 0
}

/// Checks `raw` and returns its canonical form (see the module doc). The path
/// may or may not exist; its folder must.
pub fn resolve(raw: &str, rules: &Rules) -> Result<Target, ToolError> {
    let raw = raw.trim();
    if raw.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
        return Err(err(
            "bad_path",
            "the path has characters Windows does not allow",
        ));
    }
    // Before any file-system call, so no network connection starts.
    if is_remote(raw) {
        return Err(err(
            "remote_path",
            "network shares and network drives are not used",
        ));
    }
    let plain = raw.replace('/', "\\");
    if is_drive_root(&plain) {
        let root = format!("{}\\", &plain[..2]).to_uppercase();
        let meta = std::fs::metadata(&root)
            .map_err(|_| err("not_found", format!("there is no drive {root}")))?;
        return Ok(Target {
            key: key(&root).unwrap_or_default(),
            path: PathBuf::from(root),
            meta: Some(meta),
        });
    }
    let plain = plain.trim_end_matches('\\');
    if path_key(plain).is_none() {
        return Err(err(
            "bad_path",
            "use a full path such as C:\\Users\\name\\Documents\\file.txt, without `..` or `.`",
        ));
    }
    let p = Path::new(plain);
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Err(err("bad_path", "not a full path"));
    };
    let parent = canonical(parent).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            err(
                "not_found",
                format!("the folder {} does not exist", parent.display()),
            )
        } else {
            err("bad_path", format!("cannot use {}: {e}", parent.display()))
        }
    })?;
    let mut path = parent.join(name);
    let meta = std::fs::symlink_metadata(&path).ok();
    // An existing item that is not a link: its own long name too (`PROGRA~1`).
    if meta.as_ref().is_some_and(|m| !is_link(m))
        && let Ok(full) = canonical(&path)
    {
        path = full;
    }
    let k = key(&path.to_string_lossy()).ok_or_else(|| err("bad_path", "not a plain path"))?;
    if rules.protected(&k) {
        return Err(err(
            "protected",
            "this place belongs to Windows, to installed programs or to app data; Lemon does not touch it",
        ));
    }
    Ok(Target { path, key: k, meta })
}

impl Target {
    pub fn exists(&self) -> bool {
        self.meta.is_some()
    }

    pub fn is_dir(&self) -> bool {
        self.meta.as_ref().is_some_and(|m| m.is_dir())
    }

    pub fn shown(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    /// It exists, and is not hidden, system or a link.
    pub fn existing_plain(&self) -> Result<&Self, ToolError> {
        let Some(meta) = &self.meta else {
            return Err(err("not_found", format!("{} does not exist", self.shown())));
        };
        if is_drive_root(&self.shown()) {
            return Ok(self);
        }
        if attributes(meta) & ATTR_SYSTEM != 0 {
            return Err(err("protected", "this is a Windows system file"));
        }
        if attributes(meta) & ATTR_HIDDEN != 0 {
            return Err(err(
                "hidden",
                "this is a hidden file or folder; Lemon leaves it alone",
            ));
        }
        if is_link(meta) {
            return Err(err(
                "link",
                "this is a link or junction; Lemon does not act on links",
            ));
        }
        Ok(self)
    }

    /// Nothing exists here yet (no overwrite, ever).
    pub fn missing(&self) -> Result<&Self, ToolError> {
        if self.exists() {
            return Err(err(
                "exists",
                format!(
                    "{} already exists; Lemon never replaces it. Choose another name, or ask the user",
                    self.shown()
                ),
            ));
        }
        Ok(self)
    }

    /// May be moved, renamed or deleted (not a drive root or a main user folder).
    pub fn movable(&self, rules: &Rules) -> Result<&Self, ToolError> {
        if rules.fixed(&self.key) || rules.holds_protected(&self.key) {
            return Err(err(
                "fixed_folder",
                "a drive, a main folder (Users, Desktop, Documents, Downloads…) or a folder that holds \
                 app or system data is not moved, renamed or deleted",
            ));
        }
        Ok(self)
    }
}

/// A plain file or folder name (no path, nothing Windows refuses or reserves).
pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty()
        || n != name
        || n.chars().count() > 200
        || n.ends_with(['.', ' '])
        || n == "."
        || n == ".."
        || n.chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return false;
    }
    let stem = n
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    !reserved
}

/// The file runs code when opened (see [`RUNNABLE`]).
pub fn is_runnable(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| RUNNABLE.contains(&e.as_str()))
}

// ---------- Windows calls ----------

#[cfg(windows)]
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Moves (or renames) `from` to `to`; fails when `to` exists.
#[cfg(windows)]
pub fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_COPY_ALLOWED, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let (f, t) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both are NUL-terminated wide strings that outlive the call.
    let ok = unsafe {
        MoveFileExW(
            f.as_ptr(),
            t.as_ptr(),
            MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Copies one file; fails when `to` exists.
#[cfg(windows)]
fn copy_file_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::CopyFileW;
    let (f, t) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both are NUL-terminated wide strings that outlive the call; 1 = fail if it exists.
    if unsafe { CopyFileW(f.as_ptr(), t.as_ptr(), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn move_no_replace(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported platform"))
}

#[cfg(not(windows))]
fn copy_file_new(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported platform"))
}

/// At most this many entries and bytes are copied in one `copy_path`.
pub const MAX_COPY_ENTRIES: usize = 10_000;
pub const MAX_COPY_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Copies a file, or a folder with everything in it, to `to` (which must not
/// exist). The folder is checked first: no links, no hidden or system entries,
/// within [`MAX_COPY_ENTRIES`] and [`MAX_COPY_BYTES`]. A copy that fails half
/// way is removed again (it is Lemon's own new folder).
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), ToolError> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|e| err("copy_error", format!("cannot read {}: {e}", from.display())))?;
    if !meta.is_dir() {
        return copy_file_new(from, to).map_err(|e| err("copy_error", format!("cannot copy: {e}")));
    }
    // Check the whole folder before writing anything.
    let mut plan: Vec<(PathBuf, bool)> = Vec::new();
    let mut bytes = 0u64;
    let mut stack = vec![from.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = std::fs::read_dir(&dir)
            .map_err(|e| err("copy_error", format!("cannot read {}: {e}", dir.display())))?;
        for entry in rd {
            let entry = entry.map_err(|e| err("copy_error", e.to_string()))?;
            let m = entry
                .metadata()
                .map_err(|e| err("copy_error", e.to_string()))?;
            let m = std::fs::symlink_metadata(entry.path()).unwrap_or(m);
            if is_link(&m) || hidden_or_system(&m) {
                return Err(err(
                    "copy_refused",
                    format!(
                        "the folder holds a link, hidden or system item ({}); it is not copied",
                        entry.path().display()
                    ),
                ));
            }
            plan.push((entry.path(), m.is_dir()));
            if plan.len() > MAX_COPY_ENTRIES {
                return Err(err(
                    "too_large",
                    format!("the folder has more than {MAX_COPY_ENTRIES} items"),
                ));
            }
            if m.is_dir() {
                stack.push(entry.path());
            } else {
                bytes += m.len();
                if bytes > MAX_COPY_BYTES {
                    return Err(err("too_large", "the folder is larger than 4 GB"));
                }
            }
        }
    }
    std::fs::create_dir(to)
        .map_err(|e| err("copy_error", format!("cannot create the copy: {e}")))?;
    // Parents come before their children in `plan` (a folder is pushed before it is read).
    let result = plan.iter().try_for_each(|(src, is_dir)| {
        let rel = src.strip_prefix(from).map_err(std::io::Error::other)?;
        let dst = to.join(rel);
        if *is_dir {
            std::fs::create_dir(&dst)
        } else {
            copy_file_new(src, &dst)
        }
    });
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(to);
        return Err(err("copy_error", format!("cannot copy: {e}")));
    }
    Ok(())
}

/// A local fixed disk (only these have a Recycle Bin for sure).
#[cfg(windows)]
pub fn on_fixed_drive(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    let root = [u16::from(b[0]), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: `root` is a NUL-terminated wide string.
    unsafe { GetDriveTypeW(root.as_ptr()) == 3 } // DRIVE_FIXED
}

#[cfg(not(windows))]
pub fn on_fixed_drive(_path: &Path) -> bool {
    false
}

/// Moves `path` to the Recycle Bin. With `FOF_WANTNUKEWARNING` Windows asks the
/// user before anything would be deleted for good (too large for the bin).
#[cfg(windows)]
pub fn recycle(path: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    let mut from = wide(path.as_os_str());
    from.push(0); // a double-NUL-terminated list of one path
    // SAFETY: plain data; zero is "unset" for every field.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
            as _;
    // SAFETY: `op` points into `from`, which outlives the call.
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 {
        return Err(std::io::Error::other(format!("Windows error {r:#x}")));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err(std::io::Error::other("cancelled"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn recycle(_path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported platform"))
}

/// Opens `target` (a path or an `ms-settings:` page) with its default app.
#[cfg(windows)]
pub fn shell_open(target: &std::ffi::OsStr) -> std::io::Result<()> {
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = wide(target);
    let verb = wide(std::ffi::OsStr::new("open"));
    // SAFETY: COM for this (blocking) thread, as ShellExecute asks; undone below.
    let co = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as _,
        )
    };
    // SAFETY: NUL-terminated wide strings; null = no window, parameters or folder.
    let h = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if co >= 0 {
        // SAFETY: pairs the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    if (h as isize) <= 32 {
        return Err(std::io::Error::other(format!(
            "Windows could not open it ({})",
            h as isize
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn shell_open(_target: &std::ffi::OsStr) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported platform"))
}
