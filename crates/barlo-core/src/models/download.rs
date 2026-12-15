//! Checksum-verified, resumable HTTP(S) downloads.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use crate::game::backup::{sha256_bytes, sha256_file};
use crate::{CLIENT_VERSION, Error, Result};

fn user_agent() -> String {
    format!("barlo-client/{CLIENT_VERSION}")
}

fn part_path(dest: &Path) -> std::path::PathBuf {
    let mut s = dest.as_os_str().to_os_string();
    s.push(".part");
    std::path::PathBuf::from(s)
}

fn verify_file(path: &Path, expected_bytes: u64, expected_sha256: &str) -> Result<()> {
    let meta = std::fs::metadata(path)?;
    if meta.len() != expected_bytes {
        return Err(Error::Network(format!(
            "{} is {} bytes, expected {expected_bytes}",
            path.display(),
            meta.len()
        )));
    }
    let sha = sha256_file(path)?;
    if !sha.eq_ignore_ascii_case(expected_sha256) {
        return Err(Error::Network(format!(
            "{} sha256 {sha} does not match expected {expected_sha256}",
            path.display()
        )));
    }
    Ok(())
}

/// Download `url` to `dest`, resuming an existing `.part` with Range requests,
/// then verify exact byte length and SHA-256 before renaming into place.
/// Progress callback receives `(downloaded_bytes, total_bytes)`.
pub fn download_verified(
    url: &str,
    dest: &Path,
    expected_bytes: u64,
    expected_sha256: &str,
    mut progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    if dest.is_file() && verify_file(dest, expected_bytes, expected_sha256).is_ok() {
        progress(expected_bytes, expected_bytes);
        return Ok(());
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = part_path(dest);
    let mut existing = part.metadata().map(|m| m.len()).unwrap_or(0);
    if existing > expected_bytes {
        std::fs::remove_file(&part)?;
        existing = 0;
    }
    if existing == expected_bytes {
        if verify_file(&part, expected_bytes, expected_sha256).is_ok() {
            std::fs::rename(&part, dest)?;
            progress(expected_bytes, expected_bytes);
            return Ok(());
        }
        std::fs::remove_file(&part)?;
        existing = 0;
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(&user_agent())
        .build();
    let mut req = agent.get(url);
    if existing > 0 {
        req = req.set("Range", &format!("bytes={existing}-"));
    }
    let resp = req
        .call()
        .map_err(|e| Error::Network(format!("download {url}: {e}")))?;
    let status = resp.status();
    let append = if existing > 0 && status == 206 {
        true
    } else if status == 200 {
        false
    } else {
        return Err(Error::Network(format!(
            "unexpected HTTP status {status} for {url}"
        )));
    };
    let mut file = if append {
        std::fs::OpenOptions::new().append(true).open(&part)?
    } else {
        std::fs::File::create(&part)?
    };
    let mut downloaded = if append { existing } else { 0 };
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel() {
            return Err(Error::Network("download cancelled".into()));
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| Error::Network(format!("download read: {e}")))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        if downloaded > expected_bytes {
            drop(file);
            let _ = std::fs::remove_file(&part);
            return Err(Error::Network(format!(
                "download exceeded expected size {expected_bytes}"
            )));
        }
        progress(downloaded, expected_bytes);
    }
    file.flush()?;
    drop(file);
    if downloaded != expected_bytes {
        return Err(Error::Network(format!(
            "download finished at {downloaded} of {expected_bytes} bytes (kept .part for resume)"
        )));
    }
    if let Err(e) = verify_file(&part, expected_bytes, expected_sha256) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Fetch a small file (e.g. `model.json`) with a size cap.
pub fn http_get_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .user_agent(&user_agent())
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| Error::Network(format!("GET {url}: {e}")))?;
    let mut reader = resp.into_reader().take(max_bytes as u64 + 1);
    let mut out = Vec::new();
    reader.read_to_end(&mut out)?;
    if out.len() > max_bytes {
        return Err(Error::Network(format!("{url} exceeds {max_bytes} bytes")));
    }
    Ok(out)
}

/// Verify a local file against expected size and SHA-256.
pub fn verify_sha256_file(path: &Path, bytes: u64, sha256: &str) -> Result<()> {
    verify_file(path, bytes, sha256)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256_bytes(bytes)
}
