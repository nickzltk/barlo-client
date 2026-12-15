//! One-click install / health check / uninstall of the read-only companion mod
//! and the pinned Lovely injector, with backups and restore.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::backup::{
    BACKUP_SUFFIX, backup_file, backup_path, hash_dir, restore_backup, sha256_bytes, sha256_file,
};
use super::paths::{ArchiveKind, GamePaths, Platform};
use crate::models::download::download_verified;
use crate::{Error, Result};

pub const MOD_ID: &str = "barlo-client";
pub const MOD_VERSION: &str = "0.1.0";
const MANIFEST_FILE: &str = "barlo_mod_manifest.json";

const MOD_FILES: [(&str, &str); 6] = [
    (
        "lovely.toml",
        include_str!("../../../../mod/barlo-client/lovely.toml"),
    ),
    (
        "mod.json",
        include_str!("../../../../mod/barlo-client/mod.json"),
    ),
    (
        "main.lua",
        include_str!("../../../../mod/barlo-client/main.lua"),
    ),
    (
        "src/json.lua",
        include_str!("../../../../mod/barlo-client/src/json.lua"),
    ),
    (
        "src/config.lua",
        include_str!("../../../../mod/barlo-client/src/config.lua"),
    ),
    (
        "src/state.lua",
        include_str!("../../../../mod/barlo-client/src/state.lua"),
    ),
];

const DEFAULT_CONFIG: &str = "{\n  \"enabled\": true,\n  \"poll_ms\": 200\n}\n";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub had_backup: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ModManifest {
    pub mod_version: String,
    pub mod_dir: Option<PathBuf>,
    pub mod_hash: String,
    pub files: Vec<ManifestFile>,
    pub lovely_files: Vec<LovelyFileRecord>,
    pub lovely_version: String,
    pub created_save_config: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LovelyFileRecord {
    pub path: PathBuf,
    pub sha256: String,
    pub had_backup: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstallReport {
    pub mod_dir: PathBuf,
    pub game_dir: PathBuf,
    pub mod_hash: String,
    pub mod_version: String,
    pub lovely_version: String,
    pub lovely_files: Vec<PathBuf>,
    pub backups: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModHealth {
    pub installed: bool,
    pub mod_dir_present: bool,
    pub lovely_present: bool,
    pub hash_match: bool,
    pub mod_hash: Option<String>,
    pub expected_hash: Option<String>,
    pub issues: Vec<String>,
}

fn manifest_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(MANIFEST_FILE)
}

pub fn load_manifest(app_data_dir: &Path) -> Result<Option<ModManifest>> {
    let p = manifest_path(app_data_dir);
    if !p.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(p)?;
    Ok(Some(serde_json::from_str(&text)?))
}

fn write_manifest(app_data_dir: &Path, manifest: &ModManifest) -> Result<()> {
    std::fs::create_dir_all(app_data_dir)?;
    let text = serde_json::to_string_pretty(manifest)?;
    std::fs::write(manifest_path(app_data_dir), text)?;
    Ok(())
}

fn is_lovely_bytes(name: &str, bytes: &[u8]) -> bool {
    if name.ends_with(".sh") || name.contains("lovely") {
        return true;
    }
    // Windows DLL: Lovely's binary contains its own name in logs/metadata.
    let needle = b"lovely";
    bytes.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

/// Extract the platform's files from a Lovely release archive.
pub fn extract_lovely_archive(
    platform: Platform,
    archive: &[u8],
    kind: ArchiveKind,
) -> Result<Vec<(String, Vec<u8>)>> {
    let wanted: Vec<&str> = platform.lovely_files().to_vec();
    let mut out = Vec::new();
    match kind {
        ArchiveKind::Zip => {
            let cursor = std::io::Cursor::new(archive);
            let mut zip = zip::ZipArchive::new(cursor)
                .map_err(|e| Error::ModInstall(format!("opening Lovely zip: {e}")))?;
            for i in 0..zip.len() {
                let mut file = zip
                    .by_index(i)
                    .map_err(|e| Error::ModInstall(format!("reading Lovely zip: {e}")))?;
                let name = Path::new(file.name())
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if wanted.contains(&name.as_str()) {
                    let mut buf = Vec::new();
                    file.read_to_end(&mut buf)?;
                    out.push((name, buf));
                }
            }
        }
        ArchiveKind::TarGz => {
            let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(archive));
            let mut tar = tar::Archive::new(decoder);
            let entries = tar
                .entries()
                .map_err(|e| Error::ModInstall(format!("reading Lovely archive: {e}")))?;
            for entry in entries {
                let mut entry =
                    entry.map_err(|e| Error::ModInstall(format!("reading Lovely archive: {e}")))?;
                let path = entry
                    .path()
                    .map_err(|e| Error::ModInstall(format!("archive path: {e}")))?
                    .to_path_buf();
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if wanted.contains(&name.as_str()) {
                    let mut buf = Vec::new();
                    entry.read_to_end(&mut buf)?;
                    out.push((name, buf));
                }
            }
        }
    }
    for w in &wanted {
        if !out.iter().any(|(n, _)| n == w) {
            return Err(Error::ModInstall(format!(
                "Lovely archive did not contain {w}"
            )));
        }
    }
    Ok(out)
}

/// Download (or reuse cached) Lovely asset and return its bytes after
/// SHA-256 verification.
pub fn fetch_lovely_archive(platform: Platform, app_data_dir: &Path) -> Result<Vec<u8>> {
    let asset = platform.lovely_asset();
    let filename = asset.url.rsplit('/').next().unwrap_or("lovely");
    let dir = app_data_dir.join("lovely");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(filename);
    if dest.is_file() {
        let data = std::fs::read(&dest)?;
        if data.len() as u64 == asset.bytes && sha256_bytes(&data) == asset.sha256 {
            return Ok(data);
        }
        let _ = std::fs::remove_file(&dest);
    }
    download_verified(
        asset.url,
        &dest,
        asset.bytes,
        asset.sha256,
        |_, _| {},
        &|| false,
    )?;
    Ok(std::fs::read(&dest)?)
}

/// Full one-click install: downloads pinned Lovely, extracts it and writes the
/// companion mod. `paths.via_proton` adds a launch-option warning.
pub fn install_mod(paths: &GamePaths, app_data_dir: &Path) -> Result<InstallReport> {
    let asset = paths.platform.lovely_asset();
    let archive = fetch_lovely_archive(paths.platform, app_data_dir)?;
    let lovely = extract_lovely_archive(paths.platform, &archive, asset.archive)?;
    install_mod_with_lovely(paths, app_data_dir, &lovely)
}

/// Install with already-extracted Lovely files (also used by offline tests).
pub fn install_mod_with_lovely(
    paths: &GamePaths,
    app_data_dir: &Path,
    lovely_files: &[(String, Vec<u8>)],
) -> Result<InstallReport> {
    if !paths.game_dir.is_dir() {
        return Err(Error::ModInstall(format!(
            "game directory not found: {}",
            paths.game_dir.display()
        )));
    }
    let platform = paths.platform;
    let wanted = platform.lovely_files();
    // Validate all Lovely files first, before writing anything.
    for name in wanted {
        let Some((_, bytes)) = lovely_files.iter().find(|(n, _)| n == name) else {
            return Err(Error::ModInstall(format!(
                "missing Lovely file {name} for {platform:?}"
            )));
        };
        let target = paths.game_dir.join(name);
        if target.is_file() && !is_lovely_bytes(name, &std::fs::read(&target)?) {
            return Err(Error::ModInstall(format!(
                "refusing to overwrite existing non-Lovely file {}",
                target.display()
            )));
        }
        let _ = bytes;
    }

    let mod_dir = paths.mods_dir.join(MOD_ID);
    std::fs::create_dir_all(&mod_dir)?;
    std::fs::create_dir_all(&paths.save_dir)?;
    std::fs::create_dir_all(app_data_dir)?;

    let mut manifest = ModManifest {
        mod_version: MOD_VERSION.to_string(),
        mod_dir: Some(mod_dir.clone()),
        mod_hash: String::new(),
        files: Vec::new(),
        lovely_files: Vec::new(),
        lovely_version: "0.10.0".to_string(),
        created_save_config: false,
    };
    let mut backups = Vec::new();

    // Write mod files, backing up any pre-existing files.
    for (rel, content) in MOD_FILES {
        let dest = mod_dir.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let had_backup = if dest.is_file() {
            let bak = backup_file(&dest)?;
            if let Some(b) = bak {
                backups.push(b);
                true
            } else {
                false
            }
        } else {
            false
        };
        let bytes = content.as_bytes();
        write_atomic(&dest, bytes)?;
        manifest.files.push(ManifestFile {
            path: rel.replace('\\', "/"),
            sha256: sha256_bytes(bytes),
            had_backup,
        });
    }
    // Also place the config in the mod folder for documentation; the mod reads
    // barlo_config.json from the save directory.
    let cfg_mod = mod_dir.join("barlo_config.json");
    if !cfg_mod.exists() {
        write_atomic(&cfg_mod, DEFAULT_CONFIG.as_bytes())?;
        manifest.files.push(ManifestFile {
            path: "barlo_config.json".into(),
            sha256: sha256_bytes(DEFAULT_CONFIG.as_bytes()),
            had_backup: false,
        });
    }
    let cfg_save = paths.save_dir.join("barlo_config.json");
    if !cfg_save.exists() {
        write_atomic(&cfg_save, DEFAULT_CONFIG.as_bytes())?;
        manifest.created_save_config = true;
    }

    // Install Lovely files into the game dir.
    for name in wanted {
        let (_, bytes) = lovely_files
            .iter()
            .find(|(n, _)| n == name)
            .expect("validated above");
        let dest = paths.game_dir.join(name);
        let had_backup = if dest.is_file() {
            if let Some(b) = backup_file(&dest)? {
                backups.push(b);
                true
            } else {
                false
            }
        } else {
            false
        };
        write_atomic(&dest, bytes)?;
        #[cfg(unix)]
        if name.ends_with(".sh") {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
        manifest.lovely_files.push(LovelyFileRecord {
            path: dest,
            sha256: sha256_bytes(bytes),
            had_backup,
        });
    }

    let (hash, _) = hash_dir(&mod_dir)?;
    manifest.mod_hash = hash.clone();
    write_manifest(app_data_dir, &manifest)?;

    let mut warnings = Vec::new();
    if paths.via_proton {
        warnings.push(
            "Steam Deck / Proton: set the Steam launch option WINEDLLOVERRIDES=\"winmm=n,b\" %command% and restart Balatro."
                .into(),
        );
    }
    if platform == Platform::MacOs {
        warnings.push(
            "macOS: launch Balatro with run_lovely_macos.sh (Lovely does not load through Steam on macOS)."
                .into(),
        );
    }
    Ok(InstallReport {
        mod_dir,
        game_dir: paths.game_dir.clone(),
        mod_hash: hash,
        mod_version: MOD_VERSION.to_string(),
        lovely_version: manifest.lovely_version.clone(),
        lovely_files: manifest
            .lovely_files
            .iter()
            .map(|f| f.path.clone())
            .collect(),
        backups,
        warnings,
    })
}

/// Remove exactly what install created and restore any backups.
pub fn uninstall_mod(paths: &GamePaths, app_data_dir: &Path) -> Result<Vec<PathBuf>> {
    let Some(manifest) = load_manifest(app_data_dir)? else {
        return Ok(Vec::new());
    };
    let mut changed = Vec::new();
    let mod_dir = manifest
        .mod_dir
        .clone()
        .unwrap_or_else(|| paths.mods_dir.join(MOD_ID));
    for f in &manifest.files {
        let dest = mod_dir.join(&f.path);
        if dest.exists() {
            let _ = std::fs::remove_file(&dest);
            changed.push(dest.clone());
        }
        if f.had_backup && restore_backup(&dest)? {
            changed.push(backup_path(&dest));
        }
    }
    // Remove now-empty directories inside the mod folder (but leave unrelated
    // user files alone).
    let mut dirs = vec![mod_dir.join("src"), mod_dir.clone()];
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in dirs {
        if d.is_dir()
            && std::fs::read_dir(&d)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false)
        {
            let _ = std::fs::remove_dir(&d);
            changed.push(d);
        }
    }
    for f in &manifest.lovely_files {
        if f.path.is_file() {
            let _ = std::fs::remove_file(&f.path);
            changed.push(f.path.clone());
        }
        if f.had_backup && restore_backup(&f.path)? {
            changed.push(backup_path(&f.path));
        }
    }
    if manifest.created_save_config {
        let cfg = paths.save_dir.join("barlo_config.json");
        if cfg.is_file() {
            let _ = std::fs::remove_file(&cfg);
            changed.push(cfg);
        }
    }
    let _ = std::fs::remove_file(manifest_path(app_data_dir));
    Ok(changed)
}

pub fn mod_hash(paths: &GamePaths) -> Result<String> {
    let mod_dir = paths.mods_dir.join(MOD_ID);
    Ok(hash_dir(&mod_dir)?.0)
}

pub fn mod_health(paths: &GamePaths, app_data_dir: &Path) -> ModHealth {
    let manifest = load_manifest(app_data_dir).ok().flatten();
    let mod_dir = paths.mods_dir.join(MOD_ID);
    let mut issues = Vec::new();
    let mod_dir_present = mod_dir.is_dir();
    if !mod_dir_present {
        issues.push("Companion mod folder is not installed.".to_string());
    }
    let mut lovely_present = true;
    for name in paths.platform.lovely_files() {
        let p = paths.game_dir.join(name);
        if !p.is_file() {
            lovely_present = false;
            issues.push(format!(
                "Lovely file {name} is missing from the game folder."
            ));
        }
    }
    let actual_hash = if mod_dir_present {
        hash_dir(&mod_dir).ok().map(|(h, _)| h)
    } else {
        None
    };
    let expected_hash = manifest.as_ref().map(|m| m.mod_hash.clone());
    let hash_match = match (&actual_hash, &expected_hash) {
        (Some(a), Some(e)) => a == e,
        _ => false,
    };
    if mod_dir_present && manifest.is_some() && !hash_match {
        issues.push("Companion mod files differ from the installed version.".to_string());
    }
    let installed = manifest.is_some() && mod_dir_present && lovely_present && hash_match;
    ModHealth {
        installed,
        mod_dir_present,
        lovely_present,
        hash_match,
        mod_hash: actual_hash,
        expected_hash,
        issues,
    }
}

/// A config file from the app can change the mod's enabled flag / poll rate.
pub fn write_mod_config(save_dir: &Path, enabled: bool, poll_ms: u32) -> Result<()> {
    let poll = poll_ms.clamp(50, 60_000);
    let text = format!("{{\n  \"enabled\": {enabled},\n  \"poll_ms\": {poll}\n}}\n");
    write_atomic(&save_dir.join("barlo_config.json"), text.as_bytes())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("barlo-tmp");
    std::fs::write(&tmp, bytes)?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Used by the UI/settings to show which files are managed by the app.
pub fn managed_files(paths: &GamePaths, app_data_dir: &Path) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    for (rel, _) in MOD_FILES {
        out.push((paths.mods_dir.join(MOD_ID).join(rel), false));
    }
    for name in paths.platform.lovely_files() {
        out.push((paths.game_dir.join(name), true));
    }
    if let Ok(Some(m)) = load_manifest(app_data_dir) {
        for f in m.files {
            if f.had_backup {
                out.push((
                    paths.mods_dir.join(MOD_ID).join(f.path + BACKUP_SUFFIX),
                    false,
                ));
            }
        }
        for f in m.lovely_files {
            if f.had_backup {
                out.push((backup_path(&f.path), true));
            }
        }
    }
    out
}

pub fn mod_file_sha(rel: &str) -> Result<String> {
    let (_, content) = MOD_FILES
        .iter()
        .find(|(r, _)| *r == rel)
        .ok_or_else(|| Error::ModInstall(format!("unknown mod file {rel}")))?;
    Ok(sha256_bytes(content.as_bytes()))
}

/// A quick checksum of the bundled mod files for the About box.
pub fn bundled_mod_hash() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut files: Vec<(&str, &str)> = MOD_FILES.to_vec();
    files.sort_by_key(|(r, _)| *r);
    for (rel, content) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0]);
        hasher.update(sha256_bytes(content.as_bytes()).as_bytes());
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// Read a local file's checksum (helper for tests/diagnostics).
pub fn file_sha(path: &Path) -> Result<String> {
    sha256_file(path)
}

#[allow(dead_code)]
fn _unused_suffix() -> &'static str {
    BACKUP_SUFFIX
}
