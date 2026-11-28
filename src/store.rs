//! Microsoft Store (MSIX) build (council plan 2026-11-28, WP9).
//!
//! The same exe runs as the portable program and, unchanged, inside the MSIX
//! package that `packaging/msix/` builds. The `store` cargo feature selects the
//! Store build: `src/update.rs` is not compiled (updates come from the Store,
//! the package folder under `C:\Program Files\WindowsApps\` is read-only) and
//! [`crate::engine::catalog::STORE_MODE`] is on (catalog models only).
//!
//! Packaged, Windows gives the process a package identity
//! (`GetCurrentPackageFullName` succeeds), and:
//! - the bundled engine and the starter model are read from the package folder
//!   (`<exe dir>\engine\`, `<exe dir>\models\starter\`), read-only;
//! - everything Lemon writes under `%APPDATA%` / `%LOCALAPPDATA%` is redirected
//!   by Windows to `%LOCALAPPDATA%\Packages\<family>\LocalCache\...` and removed
//!   on uninstall (no code needed; the user's exports under `Documents\Lemon`
//!   stay).
//!
//! The decisions are plain functions, unit-tested on every platform; the
//! Windows call is in `win` below. `tests` keeps the manifest and the code in
//! step (exe name, `runFullTrust`, MinVersion, capabilities, identity).

/// Whether this binary was built with `--features store`.
pub const STORE_BUILD: bool = cfg!(feature = "store");

/// The Application `Executable` in `packaging/msix/AppxManifest.xml`.
#[cfg(test)]
pub const EXE_NAME: &str = "local-ai-chat.exe";
/// The Application `Id` in the manifest.
#[cfg(test)]
pub const APP_ID: &str = "Lemon";

/// The Store product id (12 characters, from Partner Center, Lemon, Product
/// identity, Store ID). Empty until the listing exists; then the Store link
/// appears in the update note and About. Keep identity.json's `storeId` equal.
pub const PRODUCT_ID: &str = "";

/// `ERROR_SUCCESS` / `ERROR_INSUFFICIENT_BUFFER` / `APPMODEL_ERROR_NO_PACKAGE`.
const ERROR_SUCCESS: i32 = 0;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
#[cfg(test)]
const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;

/// What `GetCurrentPackageFullName(&mut 0, null)` returning `status` means:
/// a packaged process gets "buffer too small" (or success), an unpackaged one
/// `APPMODEL_ERROR_NO_PACKAGE`. Any other error counts as not packaged, so the
/// portable program keeps working.
pub fn packaged_from_status(status: i32) -> bool {
    status == ERROR_SUCCESS || status == ERROR_INSUFFICIENT_BUFFER
}

/// `Name_Version_Arch_ResourceId_PublisherId` -> `Name_PublisherId`.
#[cfg(test)]
pub fn family_from_full_name(full: &str) -> Option<String> {
    match full.split('_').collect::<Vec<_>>().as_slice() {
        [name, _version, _arch, _resource, publisher_id]
            if !name.is_empty() && !publisher_id.is_empty() =>
        {
            Some(format!("{name}_{publisher_id}"))
        }
        _ => None,
    }
}

/// A usable Store product id: 12 upper-case letters or digits (the shape
/// `more_from` and the window accept for `ms-windows-store://pdp/`).
pub fn is_product_id(id: &str) -> bool {
    id.len() == 12
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

/// Lemon's page in the Store app (it has the Update button when one is due),
/// or `None` while [`PRODUCT_ID`] is not set.
pub fn store_page_uri() -> Option<String> {
    is_product_id(PRODUCT_ID).then(|| format!("ms-windows-store://pdp/?productid={PRODUCT_ID}"))
}

/// The line written to `<data dir>\store.log` at start-up in the Store build;
/// `packaging/msix/test-install.ps1` reads it.
pub fn startup_log_line(package: Option<&str>) -> String {
    let packaged = match package {
        Some(name) if !name.is_empty() => format!("packaged as {name}"),
        Some(_) => "packaged".to_string(),
        None => "not packaged".to_string(),
    };
    format!(
        "store: {packaged}, version {}, store build {}",
        env!("CARGO_PKG_VERSION"),
        STORE_BUILD
    )
}

/// Records the Store start-up facts (Store build only; best effort).
pub fn log_startup(data_dir: &std::path::Path) {
    if !STORE_BUILD {
        return;
    }
    let line = startup_log_line(package_full_name());
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(data_dir.join("store.log"), format!("{line}\n"));
}

/// The package full name when running from an MSIX package, `None` for the
/// portable program. Asked once.
pub fn package_full_name() -> Option<&'static str> {
    #[cfg(windows)]
    {
        win::package_full_name()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Whether this is a packaged (Store) run.
#[cfg(test)]
pub fn is_packaged() -> bool {
    package_full_name().is_some()
}

#[cfg(windows)]
mod win {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    type GetCurrentPackageFullName = unsafe extern "system" fn(*mut u32, *mut u16) -> i32;

    /// `GetCurrentPackageFullName`, looked up at run time so the exe imports no
    /// extra API set (`tools/check_imports.py`).
    fn package_full_name_fn() -> Option<GetCurrentPackageFullName> {
        let kernel32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated wide string; kernel32 is always loaded.
        let module = unsafe { GetModuleHandleW(kernel32.as_ptr()) };
        if module.is_null() {
            return None;
        }
        // SAFETY: `module` is a valid handle and the name is NUL-terminated.
        let f = unsafe { GetProcAddress(module, c"GetCurrentPackageFullName".as_ptr().cast()) }?;
        // SAFETY: the documented signature of GetCurrentPackageFullName.
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetCurrentPackageFullName>(
                f,
            )
        })
    }

    pub fn package_full_name() -> Option<&'static str> {
        static NAME: OnceLock<Option<String>> = OnceLock::new();
        NAME.get_or_init(|| {
            let f = package_full_name_fn()?;
            let mut len = 0u32;
            // SAFETY: a null buffer with length 0 asks for the needed size.
            let status = unsafe { f(&mut len, std::ptr::null_mut()) };
            if !super::packaged_from_status(status) {
                return None;
            }
            let mut buf = vec![0u16; len.max(1) as usize];
            // SAFETY: `buf` holds `len` UTF-16 units.
            let status = unsafe { f(&mut len, buf.as_mut_ptr()) };
            if status != super::ERROR_SUCCESS {
                // Packaged, but the name could not be read: still packaged.
                return Some(String::new());
            }
            buf.truncate(buf.iter().position(|&c| c == 0).unwrap_or(buf.len()));
            Some(String::from_utf16_lossy(&buf))
        })
        .as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = include_str!("../packaging/msix/AppxManifest.xml");
    const IDENTITY: &str = include_str!("../packaging/msix/identity.json");

    /// The values of `attr` on every `<tag ...>` element of the manifest.
    fn attrs(tag: &str, attr: &str) -> Vec<String> {
        let open = format!("<{tag}");
        let mut out = Vec::new();
        let mut rest = MANIFEST;
        while let Some(i) = rest.find(&open) {
            let after = &rest[i + open.len()..];
            // `<Application ` but not `<ApplicationFoo`.
            let boundary = after
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>');
            let end = after.find('>').unwrap_or(after.len());
            if boundary {
                let el = &after[..end];
                let key = format!("{attr}=\"");
                if let Some(k) = el.find(&key) {
                    let v = &el[k + key.len()..];
                    out.push(v[..v.find('"').unwrap_or(v.len())].to_string());
                }
            }
            rest = &after[end..];
        }
        out
    }

    #[test]
    fn package_status_codes() {
        assert!(packaged_from_status(ERROR_INSUFFICIENT_BUFFER));
        assert!(packaged_from_status(ERROR_SUCCESS));
        assert!(!packaged_from_status(APPMODEL_ERROR_NO_PACKAGE));
        assert!(!packaged_from_status(5));
    }

    #[test]
    fn family_name_from_full_name() {
        assert_eq!(
            family_from_full_name("FastKiwi.Lemon_3.0.0.0_x64__abc123").as_deref(),
            Some("FastKiwi.Lemon_abc123")
        );
        assert_eq!(family_from_full_name("nonsense"), None);
    }

    #[test]
    fn the_test_run_is_not_packaged() {
        assert!(!is_packaged());
    }

    #[test]
    fn product_ids() {
        assert!(is_product_id("9NGB1F7T7JGN"));
        assert!(!is_product_id(""));
        assert!(!is_product_id("9ngb1f7t7jgn"));
        assert!(!is_product_id("9NGB1F7T7JG,"));
        assert_eq!(store_page_uri().is_some(), is_product_id(PRODUCT_ID));
    }

    #[test]
    fn startup_line_says_what_the_installer_test_needs() {
        let l = startup_log_line(Some("FastKiwi.Lemon_3.0.0.0_x64__abc"));
        assert!(l.starts_with("store: packaged as FastKiwi.Lemon_3.0.0.0_x64__abc"));
        assert!(startup_log_line(None).contains("not packaged"));
    }

    #[test]
    fn manifest_agrees_with_the_program() {
        // One application: the one exe the build produces, as full trust.
        assert_eq!(attrs("Application", "Executable"), [EXE_NAME]);
        assert_eq!(attrs("Application", "Id"), [APP_ID]);
        assert_eq!(
            attrs("Application", "EntryPoint"),
            ["Windows.FullTrustApplication"]
        );
        assert_eq!(attrs("rescap:Capability", "Name"), ["runFullTrust"]);
        // Honest about the internet; no loopback capability (full trust needs none).
        assert_eq!(attrs("Capability", "Name"), ["internetClient"]);
        assert!(!MANIFEST.contains("privateNetworkClientServer"));
        assert_eq!(attrs("TargetDeviceFamily", "Name"), ["Windows.Desktop"]);
        assert_eq!(attrs("TargetDeviceFamily", "MinVersion"), ["10.0.17763.0"]);
        assert_eq!(
            attrs("TargetDeviceFamily", "MaxVersionTested"),
            ["10.0.26100.0"]
        );
        // Filled in by packaging/msix/make_layout.py.
        assert_eq!(attrs("Identity", "Name"), ["{{IDENTITY_NAME}}"]);
        assert_eq!(attrs("Identity", "Publisher"), ["{{PUBLISHER}}"]);
        assert_eq!(attrs("Identity", "ProcessorArchitecture"), ["{{ARCH}}"]);
        // The Store build has no self-updater and starts nothing on its own.
        assert!(!MANIFEST.contains("windows.startupTask"));
    }

    #[test]
    fn identity_json_is_consistent() {
        let v: serde_json::Value = serde_json::from_str(IDENTITY).unwrap();
        assert_eq!(v["publisher"], "CN=8EFD6949-D088-481F-886D-82300679C5E5");
        assert_eq!(v["publisherDisplayName"], "FastKiwi");
        // The test identity never equals the real one (a test package must not upload).
        assert_ne!(v["test"]["name"], v["name"]);
        assert_ne!(v["test"]["publisher"], v["publisher"]);
        // Once Partner Center gives the Store id it must match PRODUCT_ID.
        let id = v["storeId"].as_str().unwrap_or_default();
        if !id.contains("TODO") {
            assert_eq!(id, PRODUCT_ID);
        }
    }
}
