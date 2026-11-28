//! The on-disk profile layout of the online panes (std only, so it is unit-tested).
//!
//! `<local data>\webview-online\` holds
//! - `current`: `v2 p<32 hex>`, the generation in use, replaced atomically;
//! - `p<32 hex>\<site id>\`: one WebView2 profile per service, so signing in to Microsoft
//!   through one site never signs the others in (no shared cookie jar).
//!
//! "Clear data" switches `current` to a new generation, then deletes every other generation.
//! A generation that is still locked stays on disk and is deleted at the next start
//! (`Host::new` calls [`remove_old_profiles`] again), so a pending deletion is never forgotten.
//! The first layout had one shared profile and a bare `p<hex>` in `current`; it reads as
//! "no current generation" ([`read_current`]) and is deleted like any old one.

use std::io::Write;
use std::path::{Path, PathBuf};

pub const CURRENT_FILE: &str = "current";
const CURRENT_TMP: &str = "current.tmp";
const LAYOUT: &str = "v2";

pub fn new_profile_name() -> String {
    format!("p{}", uuid::Uuid::new_v4().simple())
}

/// Only names this module makes (`p` + 32 hex), so `current` can't point elsewhere.
pub fn valid_profile_name(s: &str) -> bool {
    s.len() == 33 && s.starts_with('p') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// The generation in use, or None (no file, a damaged one, or the old one-profile layout).
pub fn read_current(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(CURRENT_FILE)).ok()?;
    let (layout, name) = text.trim().split_once(' ')?;
    (layout == LAYOUT && valid_profile_name(name)).then(|| name.to_string())
}

/// Replace `current` atomically: the new content is written and flushed to a temporary
/// file, which then renames over the old one. A failure leaves the old file as it was.
pub fn write_current(root: &Path, name: &str) -> std::io::Result<()> {
    if !valid_profile_name(name) {
        return Err(std::io::Error::other("bad profile name"));
    }
    std::fs::create_dir_all(root)?;
    let tmp = root.join(CURRENT_TMP);
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(format!("{LAYOUT} {name}").as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, root.join(CURRENT_FILE)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `<root>\<generation>\<site>`; `site` is one of the fixed ids in `SITES`.
pub fn site_dir(root: &Path, generation: &str, site: &str) -> PathBuf {
    root.join(generation).join(site)
}

/// Delete every generation folder except `keep`. Returns how many could not be deleted
/// (still locked by WebView2): those are retried, and at the next start.
pub fn remove_old_profiles(root: &Path, keep: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut left = 0;
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name != keep
            && valid_profile_name(&name)
            && e.path().is_dir()
            && std::fs::remove_dir_all(e.path()).is_err()
            && e.path().exists()
        {
            left += 1;
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("lemon-online-{}", new_profile_name()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn profile_names() {
        let n = new_profile_name();
        assert!(valid_profile_name(&n), "{n}");
        assert!(!valid_profile_name("../../x"));
        assert!(!valid_profile_name("webview"));
        assert!(!valid_profile_name(&format!("p{}", "g".repeat(32))));
    }

    #[test]
    fn current_is_written_atomically_and_read_back() {
        let root = temp_root();
        assert_eq!(read_current(&root), None);
        let (a, b) = (new_profile_name(), new_profile_name());
        write_current(&root, &a).unwrap();
        assert_eq!(read_current(&root), Some(a));
        write_current(&root, &b).unwrap();
        assert_eq!(read_current(&root), Some(b));
        assert!(!root.join(CURRENT_TMP).exists(), "temp file left behind");
        assert!(write_current(&root, "../evil").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_switch_leaves_nothing_behind() {
        let root = temp_root();
        // Make the rename fail: a folder named `current` cannot be replaced by a file.
        std::fs::create_dir(root.join(CURRENT_FILE)).unwrap();
        assert!(write_current(&root, &new_profile_name()).is_err());
        assert!(!root.join(CURRENT_TMP).exists());
        assert_eq!(read_current(&root), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_one_profile_layout_reads_as_no_current_and_is_deleted() {
        let root = temp_root();
        let old = new_profile_name();
        std::fs::create_dir_all(root.join(&old).join("Default")).unwrap();
        std::fs::write(root.join(CURRENT_FILE), &old).unwrap(); // bare name: old layout
        assert_eq!(read_current(&root), None);
        let fresh = new_profile_name();
        assert_eq!(remove_old_profiles(&root, &fresh), 0);
        assert!(!root.join(&old).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn old_generations_are_removed_and_others_kept() {
        let root = temp_root();
        let (keep, old) = (new_profile_name(), new_profile_name());
        for d in [&keep, &old] {
            for site in ["chatgpt", "claude"] {
                std::fs::create_dir_all(site_dir(&root, d, site).join("Default")).unwrap();
            }
        }
        std::fs::create_dir_all(root.join("other")).unwrap();
        assert_eq!(remove_old_profiles(&root, &keep), 0);
        assert!(site_dir(&root, &keep, "claude").exists());
        assert!(!root.join(&old).exists());
        assert!(root.join("other").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A folder that cannot be deleted is counted, not hidden, so the UI can say "pending".
    #[test]
    fn a_locked_generation_is_reported_as_left() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root();
        let (keep, old) = (new_profile_name(), new_profile_name());
        let dir = site_dir(&root, &old, "chatgpt");
        std::fs::create_dir_all(&dir).unwrap();
        // Windows refuses to delete a folder holding a file that is open without sharing.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(dir.join("Cookies"))
            .unwrap();
        assert_eq!(remove_old_profiles(&root, &keep), 1);
        assert!(root.join(&old).exists());
        drop(held);
        assert_eq!(remove_old_profiles(&root, &keep), 0);
        assert!(!root.join(&old).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
