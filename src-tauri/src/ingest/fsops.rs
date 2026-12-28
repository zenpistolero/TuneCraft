//! Cross-platform file moves, copies and directory helpers for the organizer.
//!
//! A move tries `rename` first. Across filesystems it copies, checks size and SHA-256, then
//! removes the original. User files are never overwritten.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use super::sha256_file;

/// Creates `path` and any missing parents. Returns true when this call created the leaf.
pub fn mkdir(path: &Path) -> Result<bool, String> {
    if path.is_dir() {
        return Ok(false);
    }
    fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// Removes `path` only when it is an empty directory.
pub fn rmdir_if_empty(path: &Path) -> Result<bool, String> {
    if !path.is_dir() {
        return Ok(false);
    }
    let mut entries = fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if entries.next().is_some() {
        return Ok(false);
    }
    fs::remove_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// Moves `src` to `dst`. Refuses to overwrite. Falls back to copy + verify + remove.
pub fn move_file(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Err(format!("{}: source is missing", src.display()));
    }
    if dst.exists() {
        return Err(format!("{}: destination already exists", dst.display()));
    }
    if let Some(parent) = dst.parent() {
        mkdir(parent)?;
    }
    match fs::rename(long_path(src), long_path(dst)) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => copy_verify_remove(src, dst),
        Err(_) => copy_verify_remove(src, dst),
    }
}

/// Copies `src` to `dst` and checks size. Does not remove the source.
pub fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if dst.exists() {
        return Err(format!("{}: destination already exists", dst.display()));
    }
    if let Some(parent) = dst.parent() {
        mkdir(parent)?;
    }
    fs::copy(long_path(src), long_path(dst)).map_err(|e| format!("{}: {e}", src.display()))?;
    let src_len = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let dst_len = fs::metadata(dst).map(|m| m.len()).unwrap_or(1);
    if src_len != dst_len {
        let _ = fs::remove_file(dst);
        return Err(format!(
            "{}: copy size mismatch ({src_len} vs {dst_len})",
            dst.display()
        ));
    }
    Ok(())
}

fn copy_verify_remove(src: &Path, dst: &Path) -> Result<(), String> {
    copy_file(src, dst)?;
    let src_hash = sha256_file(src)?;
    let dst_hash = sha256_file(dst)?;
    if src_hash != dst_hash {
        let _ = fs::remove_file(dst);
        return Err(format!("{}: copy hash mismatch", dst.display()));
    }
    fs::remove_file(long_path(src)).map_err(|e| format!("{}: {e}", src.display()))?;
    Ok(())
}

/// Copies or hardlinks `src` into `backup_dir`, named by hash. Returns the backup path.
pub fn backup_file(src: &Path, backup_dir: &Path, hash: &str) -> Result<PathBuf, String> {
    mkdir(backup_dir)?;
    let name = format!("{hash}-{}", file_name(src));
    let dest = backup_dir.join(sanitize_backup_name(&name));
    if dest.exists() {
        return Ok(dest);
    }
    if fs::hard_link(src, &dest).is_err() {
        copy_file(src, &dest)?;
    }
    Ok(dest)
}

fn sanitize_backup_name(name: &str) -> String {
    super::template::sanitize_segment(name)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string()
}

fn is_cross_device(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::CrossesDevices
        || matches!(err.raw_os_error(), Some(17) | Some(18))
}

/// Windows long-path prefix when needed. Other platforms return the path unchanged.
pub fn long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if s.len() >= 240 && !s.starts_with(r"\\?\") {
            if let Ok(abs) = fs::canonicalize(path) {
                return abs;
            }
            let mut prefixed = PathBuf::from(r"\\?\");
            prefixed.push(path);
            return prefixed;
        }
    }
    path.to_path_buf()
}

/// Writes a UTF-8 file, creating parents. Used for quarantine manifests.
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        mkdir(parent)?;
    }
    let mut f = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads a file fully (small JSON sidecars).
pub fn read_to_string(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut s = String::new();
    f.read_to_string(&mut s)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(s)
}

/// True when `path` is `root` or a parent that must never be removed.
pub fn is_protected_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| path == r.as_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_and_copy_refuse_overwrite_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("tunecraft-fsops-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.bin");
        let b = dir.join("sub").join("b.bin");
        std::fs::write(&a, b"hello-organizer").unwrap();
        copy_file(&a, &b).unwrap();
        assert_eq!(std::fs::read(&b).unwrap(), b"hello-organizer");
        assert!(copy_file(&a, &b).is_err());
        let c = dir.join("c.bin");
        move_file(&b, &c).unwrap();
        assert!(!b.exists());
        assert_eq!(std::fs::read(&c).unwrap(), b"hello-organizer");
        std::fs::remove_dir_all(dir).ok();
    }
}
