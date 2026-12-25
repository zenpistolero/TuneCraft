//! OS and system folder exclusions for whole-drive and root scans.
//!
//! A scan of a music folder is unchanged. When ingest asks for a whole drive (or any root that
//! would otherwise walk into operating-system trees), these rules skip directories that are
//! never a music library. The scan root itself is never skipped, so a library that lives under
//! `/Volumes/Music` or `D:\Music` is still walked. Nothing here writes to disk.

use std::path::{Path, PathBuf};

/// True when `path` is an OS/system location that a whole-drive scan should not enter.
/// `root` is the folder the user asked to scan; a root inside a system prefix is allowed.
pub fn is_system_excluded(path: &Path, root: &Path) -> bool {
    is_system_excluded_for(path, root, std::env::consts::OS)
}

/// Same as [`is_system_excluded`], with an explicit OS name (`linux`, `macos`, `windows`).
pub fn is_system_excluded_for(path: &Path, root: &Path, os: &str) -> bool {
    if path == root {
        return false;
    }
    match os {
        "windows" => windows_excluded(path, root),
        "macos" => prefix_excluded(path, root, MACOS_PREFIXES),
        _ => prefix_excluded(path, root, LINUX_PREFIXES),
    }
}

const LINUX_PREFIXES: &[&str] = &["/proc", "/sys", "/dev", "/run", "/boot", "/usr", "/var"];
const MACOS_PREFIXES: &[&str] = &[
    "/System",
    "/Library",
    "/Applications",
    "/private",
    "/Volumes",
];
const WINDOWS_NAMES: &[&str] = &[
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "$Recycle.Bin",
    "System Volume Information",
    "AppData",
];

fn prefix_excluded(path: &Path, root: &Path, prefixes: &[&str]) -> bool {
    for prefix in prefixes {
        let prefix = Path::new(prefix);
        if path.starts_with(prefix) && !root.starts_with(prefix) {
            return true;
        }
    }
    false
}

fn windows_excluded(path: &Path, root: &Path) -> bool {
    let root_parts = windows_parts(root);
    for name in windows_parts(path) {
        if WINDOWS_NAMES.iter().any(|n| name.eq_ignore_ascii_case(n))
            && !root_parts.iter().any(|c| c.eq_ignore_ascii_case(&name))
        {
            return true;
        }
    }
    false
}

/// Path pieces, splitting on both `/` and `\` so the Windows rules can be tested on any OS.
fn windows_parts(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(str::to_string)
        .collect()
}

/// The exclusion list for the running OS, for capability reports.
pub fn system_exclusions() -> Vec<String> {
    system_exclusions_for(std::env::consts::OS)
}

pub fn system_exclusions_for(os: &str) -> Vec<String> {
    match os {
        "windows" => WINDOWS_NAMES.iter().map(|s| (*s).to_string()).collect(),
        "macos" => MACOS_PREFIXES.iter().map(|s| (*s).to_string()).collect(),
        _ => LINUX_PREFIXES.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// Drive roots a whole-drive scan can offer (existing mount points / drive letters).
pub fn drive_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.is_dir() {
                out.push(root);
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        let mut out = vec![PathBuf::from("/")];
        if let Ok(entries) = std::fs::read_dir("/Volumes") {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    out.push(p);
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir("/mnt") {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    out.push(p);
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir("/media") {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    out.push(p);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_prefixes_skip_system_trees_but_not_the_chosen_root() {
        let root = Path::new("/");
        assert!(is_system_excluded_for(
            Path::new("/proc/asound"),
            root,
            "linux"
        ));
        assert!(is_system_excluded_for(
            Path::new("/usr/share/sounds"),
            root,
            "linux"
        ));
        assert!(is_system_excluded_for(Path::new("/var/lib"), root, "linux"));
        assert!(!is_system_excluded_for(
            Path::new("/home/me/Music"),
            root,
            "linux"
        ));
        assert!(!is_system_excluded_for(Path::new("/"), root, "linux"));
        // A library that lives under /usr is still scanned when that is the chosen root.
        assert!(!is_system_excluded_for(
            Path::new("/usr/share/sounds/alsa"),
            Path::new("/usr/share/sounds"),
            "linux"
        ));
    }

    #[test]
    fn macos_prefixes_skip_system_and_volumes_unless_that_is_the_root() {
        let root = Path::new("/");
        assert!(is_system_excluded_for(
            Path::new("/System/Library"),
            root,
            "macos"
        ));
        assert!(is_system_excluded_for(
            Path::new("/Volumes/USB"),
            root,
            "macos"
        ));
        assert!(!is_system_excluded_for(
            Path::new("/Users/me/Music"),
            root,
            "macos"
        ));
        assert!(!is_system_excluded_for(
            Path::new("/Volumes/USB/Music/a.flac"),
            Path::new("/Volumes/USB"),
            "macos"
        ));
    }

    #[test]
    fn windows_names_skip_os_folders_anywhere() {
        let root = Path::new("C:\\");
        assert!(is_system_excluded_for(
            Path::new("C:\\Windows\\System32"),
            root,
            "windows"
        ));
        assert!(is_system_excluded_for(
            Path::new("C:\\Program Files\\App"),
            root,
            "windows"
        ));
        assert!(is_system_excluded_for(
            Path::new("C:\\Users\\me\\AppData\\Local"),
            root,
            "windows"
        ));
        assert!(!is_system_excluded_for(
            Path::new("C:\\Users\\me\\Music"),
            root,
            "windows"
        ));
        assert!(!is_system_excluded_for(
            Path::new("C:\\Users\\me\\AppData\\Music"),
            Path::new("C:\\Users\\me\\AppData\\Music"),
            "windows"
        ));
    }
}
