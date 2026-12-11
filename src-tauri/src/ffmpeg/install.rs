//! Downloading, verifying and unpacking an official static FFmpeg build into the app data folder.
//!
//! The list of builds is pinned in manifest.json (URL, size and SHA-256 per platform). A download is
//! hashed while it streams to disk and is only unpacked when the SHA-256 matches, so a changed or
//! tampered file is refused. Everything lives in <app data>/ffmpeg and is removed with one call;
//! nothing is installed system-wide and TuneCraft itself never contains FFmpeg code.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MANIFEST: &str = include_str!("manifest.json");

#[derive(Debug, Clone, Deserialize)]
pub struct FileSpec {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// "zip" or "tar.xz".
    pub archive: String,
    /// File names to pull out of the archive (wherever they are inside it).
    pub extract: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Platform {
    pub version: String,
    pub files: Vec<FileSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub note: String,
    pub platforms: HashMap<String, Platform>,
}

pub fn manifest() -> Manifest {
    serde_json::from_str(MANIFEST).expect("manifest.json is valid")
}

/// "windows-x86_64", "macos-aarch64", "linux-x86_64" and so on.
pub fn platform_key() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// What would be downloaded on this computer.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadInfo {
    pub version: String,
    pub size_bytes: u64,
    pub host: String,
}

pub fn download_info() -> Option<DownloadInfo> {
    let m = manifest();
    let p = m.platforms.get(&platform_key())?;
    let host = p.files.first()?.url.split('/').nth(2)?.to_string();
    Some(DownloadInfo {
        version: p.version.clone(),
        size_bytes: p.files.iter().map(|f| f.size).sum(),
        host,
    })
}

pub fn managed_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("ffmpeg")
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

/// The downloaded ffmpeg executable, when installed.
pub fn managed_exe(data_dir: &Path) -> Option<PathBuf> {
    let p = managed_dir(data_dir).join("bin").join(exe_name("ffmpeg"));
    p.is_file().then_some(p)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub version: String,
    pub installed_at: u64,
    pub platform: String,
}

pub fn installed_info(data_dir: &Path) -> Option<Installed> {
    serde_json::from_str(&fs::read_to_string(managed_dir(data_dir).join("installed.json")).ok()?)
        .ok()
}

/// Deletes the downloaded FFmpeg.
pub fn remove(data_dir: &Path) -> Result<(), String> {
    let dir = managed_dir(data_dir);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Progress of an install, for the UI.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// "downloading", "verifying", "extracting", "done" or "error".
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies reader to dest while hashing it; returns the SHA-256 (hex) and the byte count.
pub fn stream_to_file(
    reader: &mut dyn Read,
    dest: &Path,
    total: u64,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
) -> Result<(String, u64), String> {
    let mut out =
        File::create(dest).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    let mut last = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        done += n as u64;
        if done - last >= 512 * 1024 {
            last = done;
            progress(Progress {
                phase: "downloading",
                done,
                total: total.max(done),
            });
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    progress(Progress {
        phase: "downloading",
        done,
        total: done,
    });
    Ok((hex(&hasher.finalize()), done))
}

/// Pulls the named files out of a zip archive into dest_dir (flat); returns the names found.
pub fn extract_zip(
    archive: &Path,
    wanted: &[String],
    dest_dir: &Path,
) -> Result<Vec<String>, String> {
    let mut zip = zip::ZipArchive::new(BufReader::new(
        File::open(archive).map_err(|e| e.to_string())?,
    ))
    .map_err(|e| format!("bad zip: {e}"))?;
    let mut found = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("bad zip entry: {e}"))?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().rsplit('/').next().unwrap_or("").to_string();
        if !wanted.contains(&name) || found.contains(&name) {
            continue;
        }
        let mut out = File::create(dest_dir.join(&name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("cannot unpack {name}: {e}"))?;
        found.push(name);
    }
    Ok(found)
}

/// Pulls the named files out of a .tar.xz archive into dest_dir (flat); returns the names found.
pub fn extract_tar_xz(
    archive: &Path,
    wanted: &[String],
    dest_dir: &Path,
) -> Result<Vec<String>, String> {
    // lzma-rs decodes to a writer, so unpack the xz layer to a temporary .tar first.
    let tar_path = archive.with_extension("tar");
    {
        let mut input = BufReader::new(File::open(archive).map_err(|e| e.to_string())?);
        let mut out = std::io::BufWriter::new(File::create(&tar_path).map_err(|e| e.to_string())?);
        lzma_rs::xz_decompress(&mut input, &mut out).map_err(|e| format!("bad xz data: {e}"))?;
        out.flush().map_err(|e| e.to_string())?;
    }
    let mut found = Vec::new();
    let result = (|| -> Result<(), String> {
        let mut tar = tar::Archive::new(BufReader::new(
            File::open(&tar_path).map_err(|e| e.to_string())?,
        ));
        for entry in tar.entries().map_err(|e| format!("bad tar: {e}"))? {
            let mut entry = entry.map_err(|e| format!("bad tar entry: {e}"))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry.path().map_err(|e| e.to_string())?.into_owned();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !wanted.contains(&name) || found.contains(&name) {
                continue;
            }
            let mut out = File::create(dest_dir.join(&name)).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("cannot unpack {name}: {e}"))?;
            found.push(name);
        }
        Ok(())
    })();
    let _ = fs::remove_file(&tar_path);
    result.map(|()| found)
}

/// An HTTPS client that uses rustls with the ring crypto provider (no system TLS library and no
/// C toolchain extras are needed to build it).
#[allow(deprecated)] // rustls marks the ring provider as lacking post-quantum key exchange; fine here, since every download is also pinned by SHA-256
fn agent() -> ureq::Agent {
    use ureq::tls::{TlsConfig, TlsProvider};
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .build()
        .new_agent()
}

/// Downloads, verifies and unpacks FFmpeg for this platform into <data_dir>/ffmpeg. The previous
/// install is replaced only when the new one is complete.
pub fn install(
    data_dir: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
) -> Result<Installed, String> {
    let key = platform_key();
    let m = manifest();
    let platform = m
        .platforms
        .get(&key)
        .ok_or_else(|| format!("no FFmpeg download is listed for this platform ({key}); choose an FFmpeg you installed yourself"))?;
    let root = managed_dir(data_dir);
    let staging = root.with_file_name("ffmpeg.installing");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(staging.join("bin"))
        .map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let result = (|| -> Result<(), String> {
        for spec in &platform.files {
            let archive = staging.join(format!("download.{}", spec.archive.replace('.', "_")));
            let response = agent()
                .get(&spec.url)
                .header(
                    "User-Agent",
                    concat!(
                        "TuneCraft/",
                        env!("CARGO_PKG_VERSION"),
                        " (+https://github.com/zenpistolero/TuneCraft)"
                    ),
                )
                .call()
                .map_err(|e| format!("download failed ({}): {e}", spec.url))?;
            let total = response.body().content_length().unwrap_or(spec.size);
            let mut reader = response.into_body().into_reader();
            let (sha, bytes) = stream_to_file(&mut reader, &archive, total, cancel, progress)?;
            progress(Progress {
                phase: "verifying",
                done: bytes,
                total: bytes,
            });
            if !sha.eq_ignore_ascii_case(&spec.sha256) {
                return Err(format!(
                    "the downloaded file does not match the pinned checksum (expected {}, got {sha}); nothing was installed",
                    spec.sha256
                ));
            }
            progress(Progress {
                phase: "extracting",
                done: 0,
                total: 1,
            });
            let bin = staging.join("bin");
            let found = match spec.archive.as_str() {
                "zip" => extract_zip(&archive, &spec.extract, &bin)?,
                "tar.xz" => extract_tar_xz(&archive, &spec.extract, &bin)?,
                other => return Err(format!("unknown archive type {other}")),
            };
            let _ = fs::remove_file(&archive);
            if !found
                .iter()
                .any(|f| f == &exe_name("ffmpeg") || f == "ffmpeg")
            {
                return Err("the archive does not contain ffmpeg".into());
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for e in fs::read_dir(staging.join("bin"))
                .map_err(|e| e.to_string())?
                .flatten()
            {
                fs::set_permissions(e.path(), fs::Permissions::from_mode(0o755))
                    .map_err(|e| e.to_string())?;
            }
        }
        let exe = staging.join("bin").join(exe_name("ffmpeg"));
        super::version(&exe).map_err(|e| format!("the unpacked FFmpeg does not run: {e}"))?;
        let info = Installed {
            version: platform.version.clone(),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            platform: key.clone(),
        };
        fs::write(
            staging.join("installed.json"),
            serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    let _ = fs::remove_dir_all(&root);
    fs::rename(&staging, &root).map_err(|e| format!("cannot finish the install: {e}"))?;
    progress(Progress {
        phase: "done",
        done: 1,
        total: 1,
    });
    installed_info(data_dir).ok_or_else(|| "install record missing".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("tunecraft-ffinstall-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn manifest_covers_every_platform_with_checksums() {
        let m = manifest();
        for key in [
            "windows-x86_64",
            "macos-x86_64",
            "macos-aarch64",
            "linux-x86_64",
            "linux-aarch64",
        ] {
            let p = &m.platforms[key];
            assert!(!p.files.is_empty(), "{key}");
            for f in &p.files {
                assert!(
                    f.url.starts_with("https://"),
                    "{key}: downloads must be https"
                );
                assert_eq!(f.sha256.len(), 64, "{key}");
                assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{key}");
                assert!(f.extract.iter().any(|e| e.starts_with("ffmpeg")), "{key}");
            }
        }
        assert!(m.note.contains("SHA-256"));
        let info = download_info();
        if let Some(i) = info {
            assert!(i.size_bytes > 10_000_000 && !i.host.is_empty());
        }
    }

    #[test]
    fn streaming_hashes_and_cancels() {
        let d = temp("stream");
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 253) as u8).collect();
        let dest = d.join("f");
        let (sha, n) = stream_to_file(
            &mut &data[..],
            &dest,
            data.len() as u64,
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();
        assert_eq!(n, data.len() as u64);
        assert_eq!(sha, hex(&Sha256::digest(&data)));
        assert_eq!(fs::read(&dest).unwrap(), data);
        let stop = AtomicBool::new(true);
        assert_eq!(
            stream_to_file(&mut &data[..], &d.join("g"), 0, &stop, &|_| {}).unwrap_err(),
            "cancelled"
        );
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn unpacks_wanted_files_from_zip_and_tar_xz() {
        let d = temp("unpack");
        // zip with the files in a subfolder, like the Windows builds
        let zip_path = d.join("a.zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                ("ffmpeg-9.1/bin/ffmpeg.exe", "EXE"),
                ("ffmpeg-9.1/bin/ffprobe.exe", "PROBE"),
                ("ffmpeg-9.1/LICENSE", "no"),
            ] {
                w.start_file(name, opts).unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let out = d.join("zipout");
        fs::create_dir_all(&out).unwrap();
        let wanted = vec!["ffmpeg.exe".to_string(), "ffprobe.exe".to_string()];
        let mut found = extract_zip(&zip_path, &wanted, &out).unwrap();
        found.sort();
        assert_eq!(found, wanted);
        assert_eq!(fs::read_to_string(out.join("ffmpeg.exe")).unwrap(), "EXE");
        assert!(!out.join("LICENSE").exists());

        // tar.xz with a top folder, like the Linux builds
        let tar_path = d.join("b.tar");
        {
            let mut b = tar::Builder::new(File::create(&tar_path).unwrap());
            for (name, body) in [
                ("ffmpeg-7.0.2-amd64-static/ffmpeg", "ELF"),
                ("ffmpeg-7.0.2-amd64-static/ffprobe", "PROBE"),
                ("ffmpeg-7.0.2-amd64-static/manpages/ffmpeg.txt", "doc"),
            ] {
                let mut h = tar::Header::new_gnu();
                h.set_size(body.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                b.append_data(&mut h, name, body.as_bytes()).unwrap();
            }
            b.finish().unwrap();
        }
        let xz_path = d.join("b.tar.xz");
        {
            let mut input = BufReader::new(File::open(&tar_path).unwrap());
            let mut out = File::create(&xz_path).unwrap();
            lzma_rs::xz_compress(&mut input, &mut out).unwrap();
        }
        let out2 = d.join("tarout");
        fs::create_dir_all(&out2).unwrap();
        let wanted = vec!["ffmpeg".to_string(), "ffprobe".to_string()];
        let mut found = extract_tar_xz(&xz_path, &wanted, &out2).unwrap();
        found.sort();
        assert_eq!(found, wanted);
        assert_eq!(
            fs::read_to_string(out2.join("ffmpeg")).unwrap(),
            "ELF",
            "the manpage named ffmpeg.txt is not it"
        );
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn remove_and_installed_state() {
        let d = temp("remove");
        assert!(managed_exe(&d).is_none() && installed_info(&d).is_none());
        let dir = managed_dir(&d);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin").join(exe_name("ffmpeg")), b"x").unwrap();
        assert!(managed_exe(&d).is_some());
        remove(&d).unwrap();
        assert!(managed_exe(&d).is_none());
        remove(&d).unwrap(); // removing nothing is fine
        fs::remove_dir_all(d).ok();
    }
}
