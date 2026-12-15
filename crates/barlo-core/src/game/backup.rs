//! Backup helpers for files the app writes into the game directory.

use std::path::{Path, PathBuf};

use crate::{Error, Result};

pub const BACKUP_SUFFIX: &str = ".barlo-backup";

pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(BACKUP_SUFFIX);
    PathBuf::from(name)
}

pub fn has_backup(path: &Path) -> bool {
    backup_path(path).exists()
}

/// Move an existing file aside to `<name>.barlo-backup` unless a backup
/// already exists (existing backups are never overwritten).
pub fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let bak = backup_path(path);
    if bak.exists() {
        return Ok(Some(bak));
    }
    std::fs::copy(path, &bak)?;
    Ok(Some(bak))
}

/// Restore `<name>.barlo-backup` over `path`, removing the backup afterwards.
pub fn restore_backup(path: &Path) -> Result<bool> {
    let bak = backup_path(path);
    if !bak.is_file() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&bak, path)?;
    Ok(true)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Recursively list files (relative paths, sorted) and hash their contents.
pub fn hash_dir(dir: &Path) -> Result<(String, Vec<(PathBuf, String)>)> {
    let mut entries = Vec::new();
    collect(dir, dir, &mut entries)?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    use sha2::{Digest, Sha256};
    let mut top = Sha256::new();
    let mut files = Vec::new();
    for (rel, abs) in entries {
        let hash = sha256_file(&abs)?;
        top.update(rel.to_string_lossy().as_bytes());
        top.update([0]);
        top.update(hash.as_bytes());
        top.update([0]);
        files.push((rel, hash));
    }
    Ok((hex::encode(top.finalize()), files))
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    if !dir.is_dir() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("not a directory: {}", dir.display()),
        )));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect(root, &p, out)?;
        } else if p.is_file() {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
            out.push((rel, p));
        }
    }
    Ok(())
}
