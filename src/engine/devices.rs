//! Hardware facts for picking models: GPUs as llama.cpp sees them
//! (`llama-server --list-devices`) and RAM (`GlobalMemoryStatusEx`).

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Device {
    /// llama.cpp device id, e.g. `Vulkan1` (what `--device` takes).
    pub id: String,
    pub name: String,
    pub total_mib: u64,
    pub free_mib: u64,
}

/// Parse `--list-devices` output:
/// ```text
/// Available devices:
///   Vulkan0: Intel(R) UHD Graphics 630 (32667 MiB, 32667 MiB free)
///   Vulkan1: NVIDIA GeForce RTX 2070 (8220 MiB, 7451 MiB free)
/// ```
/// Note: an integrated GPU reports shared system memory as its total.
pub fn parse_list_devices(out: &str) -> Vec<Device> {
    out.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Device> {
    let line = line.trim();
    let (id, rest) = line.split_once(": ")?;
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    let open = rest.rfind(" (")?;
    let name = rest[..open].trim();
    let inner = rest[open + 2..].strip_suffix(')')?;
    let (total, free) = inner.split_once(", ")?;
    let mib = |s: &str| s.trim().strip_suffix("MiB")?.trim().parse::<u64>().ok();
    Some(Device {
        id: id.to_string(),
        name: name.to_string(),
        total_mib: mib(total)?,
        free_mib: mib(free.trim().strip_suffix("free")?)?,
    })
}

/// A stable key for "this PC's GPUs" (per-device memory such as the FA fallback).
pub fn fingerprint(devices: &[Device]) -> String {
    if devices.is_empty() {
        return "cpu".into();
    }
    let mut names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    names.sort_unstable();
    names.join(" | ")
}

/// Run `<engine dir>\llama-server.exe --list-devices` (20 s cap).
pub async fn list_devices(server_exe: &Path) -> anyhow::Result<Vec<Device>> {
    let mut cmd = tokio::process::Command::new(server_exe);
    cmd.arg("--list-devices")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    super::llama::harden(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output()).await??;
    // Device lines go to stdout or stderr depending on the build: read both.
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(parse_list_devices(&text))
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Ram {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Physical RAM, total and available now.
#[cfg(windows)]
pub fn ram() -> Option<Ram> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: `m` is a correctly sized, zeroed MEMORYSTATUSEX with dwLength set.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 {
            return None;
        }
        Some(Ram {
            total_bytes: m.ullTotalPhys,
            available_bytes: m.ullAvailPhys,
        })
    }
}

#[cfg(not(windows))]
pub fn ram() -> Option<Ram> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "ggml_vulkan: Found 2 Vulkan devices:\n\
        ggml_vulkan: 0 = Intel(R) UHD Graphics 630 (Intel Corporation) | uma: 1 | fp16: 1\n\
        Available devices:\n  \
        Vulkan0: Intel(R) UHD Graphics 630 (32667 MiB, 32667 MiB free)\n  \
        Vulkan1: NVIDIA GeForce RTX 2070 (8220 MiB, 7451 MiB free)\n";

    #[test]
    fn parses_list_devices() {
        let d = parse_list_devices(FIXTURE);
        assert_eq!(
            d,
            vec![
                Device {
                    id: "Vulkan0".into(),
                    name: "Intel(R) UHD Graphics 630".into(),
                    total_mib: 32667,
                    free_mib: 32667,
                },
                Device {
                    id: "Vulkan1".into(),
                    name: "NVIDIA GeForce RTX 2070".into(),
                    total_mib: 8220,
                    free_mib: 7451,
                },
            ]
        );
        assert_eq!(
            fingerprint(&d),
            "Intel(R) UHD Graphics 630 | NVIDIA GeForce RTX 2070"
        );
    }

    #[test]
    fn names_with_parentheses_and_no_devices() {
        let d = parse_list_devices(
            "  Vulkan0: AMD Radeon(TM) Graphics (RADV) (4096 MiB, 3000 MiB free)",
        );
        assert_eq!(d[0].name, "AMD Radeon(TM) Graphics (RADV)");
        assert_eq!((d[0].total_mib, d[0].free_mib), (4096, 3000));
        assert!(parse_list_devices("Available devices:\n").is_empty());
        assert!(parse_list_devices("load_backend: loaded CPU backend from x.dll").is_empty());
        assert_eq!(fingerprint(&[]), "cpu");
    }

    #[test]
    fn ram_is_reported() {
        if cfg!(windows) {
            let r = ram().unwrap();
            assert!(r.total_bytes > 0 && r.available_bytes <= r.total_bytes);
        }
    }
}
