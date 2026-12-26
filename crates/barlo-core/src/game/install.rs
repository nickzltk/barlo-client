//! One-click install / health check / uninstall of the read-only companion mod
//! and the pinned Lovely injector, with backups and restore.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::backup::{
    BACKUP_SUFFIX, backup_file, backup_path, hash_dir, restore_backup, sha256_bytes, sha256_file,
};
use super::paths::{ArchiveKind, GamePaths, Platform};
use super::proton::{
    ProtonOverrideOutcome, ProtonOverrideRecord, ensure_winmm_override,
    proton_prefix_from_save_dir, restore_winmm_override,
};
use crate::game::steam_launch::{
    SteamLaunchRecord, apply_disable_console, restore_disable_console,
};
use crate::models::download::download_verified;
use crate::{Error, Result};

pub const MOD_ID: &str = "barlo-client";
pub const MOD_VERSION: &str = "0.5.1";
pub const MOD_VERSION_READONLY: &str = "0.1.0";
pub const MOD_VERSION_CHOICES: [&str; 2] = [MOD_VERSION, MOD_VERSION_READONLY];
pub const LOVELY_VERSION: &str = "0.10.0";
const MANIFEST_FILE: &str = "barlo_mod_manifest.json";

const MOD_FILES: [(&str, &str); 8] = [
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
    (
        "src/act.lua",
        include_str!("../../../../mod/barlo-client/src/act.lua"),
    ),
    (
        "src/profile_guard.lua",
        include_str!("../../../../mod/barlo-client/src/profile_guard.lua"),
    ),
];

const MOD_FILES_V010: [(&str, &str); 6] = [
    (
        "lovely.toml",
        include_str!("../../../../mod/barlo-client-v0.1.0/lovely.toml"),
    ),
    (
        "mod.json",
        include_str!("../../../../mod/barlo-client-v0.1.0/mod.json"),
    ),
    (
        "main.lua",
        include_str!("../../../../mod/barlo-client-v0.1.0/main.lua"),
    ),
    (
        "src/json.lua",
        include_str!("../../../../mod/barlo-client-v0.1.0/src/json.lua"),
    ),
    (
        "src/config.lua",
        include_str!("../../../../mod/barlo-client-v0.1.0/src/config.lua"),
    ),
    (
        "src/state.lua",
        include_str!("../../../../mod/barlo-client-v0.1.0/src/state.lua"),
    ),
];

pub fn mod_files_for(version: &str) -> Result<&'static [(&'static str, &'static str)]> {
    match version {
        MOD_VERSION => Ok(&MOD_FILES),
        MOD_VERSION_READONLY => Ok(&MOD_FILES_V010),
        other => Err(Error::ModInstall(format!(
            "unsupported companion mod version {other:?}"
        ))),
    }
}

pub fn mod_version_supports_actions(version: &str) -> bool {
    crate::autoplay::mod_supports_actions(
        Some(version),
        Some(crate::autoplay::ACTION_PROTOCOL_VERSION),
    )
}

const DEFAULT_CONFIG: &str = "{\n  \"enabled\": true,\n  \"allow_actions\": false,\n  \"ai_runs_count\": false,\n  \"poll_ms\": 200\n}\n";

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
    /// Proton/Wine DLL override written for Lovely on Linux/Proton.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proton_override: Option<ProtonOverrideRecord>,
    /// Steam LaunchOptions values changed to add/remove Lovely's
    /// `--disable-console` flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steam_launch_options: Vec<SteamLaunchRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LovelyFileSource {
    /// Written by Barlo from the pinned Lovely release.
    #[default]
    App,
    /// Pre-existing Lovely (e.g. installed by Steamodded); never modified or removed.
    Existing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LovelyFileRecord {
    pub path: PathBuf,
    pub sha256: String,
    pub had_backup: bool,
    #[serde(default)]
    pub source: LovelyFileSource,
}

#[derive(Clone, Debug)]
pub struct ExistingLovely {
    pub valid_files: Vec<(PathBuf, Vec<u8>)>,
    pub missing_files: Vec<PathBuf>,
    pub conflicting_files: Vec<PathBuf>,
    pub steamodded_present: bool,
    /// Whether existing injector files equal the pinned release; `None` when
    /// the pinned files have not been loaded for comparison.
    pub matches_pinned: Option<bool>,
}

impl ExistingLovely {
    pub fn complete(&self) -> bool {
        self.missing_files.is_empty()
            && self.conflicting_files.is_empty()
            && !self.valid_files.is_empty()
    }

    pub fn any_present(&self) -> bool {
        !self.valid_files.is_empty()
    }

    fn file_bytes(&self, name: &str) -> Option<&[u8]> {
        self.valid_files
            .iter()
            .find(|(path, _)| path.file_name().and_then(|s| s.to_str()) == Some(name))
            .map(|(_, bytes)| bytes.as_slice())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InstallReport {
    pub mod_dir: PathBuf,
    pub game_dir: PathBuf,
    pub mod_hash: String,
    pub mod_version: String,
    pub lovely_version: String,
    pub lovely_reused: bool,
    pub lovely_external_count: usize,
    pub lovely_written_count: usize,
    pub lovely_files: Vec<PathBuf>,
    pub backups: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModHealth {
    pub installed: bool,
    pub mod_version: Option<String>,
    pub mod_dir_present: bool,
    pub lovely_present: bool,
    pub lovely_external: bool,
    pub steamodded_present: bool,
    pub hash_match: bool,
    pub mod_hash: Option<String>,
    pub expected_hash: Option<String>,
    pub issues: Vec<String>,
}

/// Result of removing the Client Bridge Mod/Lovely and the app data dir.
#[derive(Clone, Debug, Serialize)]
pub struct CleanupReport {
    pub mod_paths: Vec<PathBuf>,
    pub data_dir: PathBuf,
    pub data_dir_removed: bool,
}

/// Outcome of checking whether the bundled companion mod + Lovely still need
/// to be installed/upgraded for a game folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperSetupCheck {
    pub needs_install: bool,
    pub current_version: bool,
    pub conflict_files: Vec<PathBuf>,
    pub mod_dir_present: bool,
    pub lovely_present: bool,
    pub mod_version: Option<String>,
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

fn check_lovely_conflicts(existing: &ExistingLovely) -> Result<()> {
    match existing.conflicting_files.first() {
        Some(path) => Err(Error::ModInstall(format!(
            "refusing to overwrite existing non-Lovely file {}",
            path.display()
        ))),
        None => Ok(()),
    }
}

fn matches_pinned_files(existing: &ExistingLovely, pinned: &[(String, Vec<u8>)]) -> Option<bool> {
    if existing.valid_files.is_empty() {
        return Some(false);
    }
    Some(existing.valid_files.iter().all(|(path, bytes)| {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        pinned
            .iter()
            .find(|(n, _)| n == name)
            .is_some_and(|(_, pinned_bytes)| pinned_bytes == bytes)
    }))
}

/// Inspect the game folder for the platform's Lovely injector files and
/// whether Steamodded is present in the Mods folder.
pub fn detect_lovely(paths: &GamePaths) -> ExistingLovely {
    let mut valid_files = Vec::new();
    let mut missing_files = Vec::new();
    let mut conflicting_files = Vec::new();
    for name in paths.lovely_platform().lovely_files() {
        let path = paths.game_dir.join(name);
        if !path.is_file() {
            missing_files.push(path);
            continue;
        }
        match std::fs::read(&path) {
            Ok(bytes) if is_lovely_bytes(name, &bytes) => valid_files.push((path, bytes)),
            _ => conflicting_files.push(path),
        }
    }
    let steamodded_present = paths.mods_dir.is_dir()
        && std::fs::read_dir(&paths.mods_dir)
            .map(|entries| {
                entries.flatten().any(|entry| {
                    entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|name| name.eq_ignore_ascii_case("steamodded"))
                })
            })
            .unwrap_or(false);
    ExistingLovely {
        valid_files,
        missing_files,
        conflicting_files,
        steamodded_present,
        matches_pinned: None,
    }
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

/// Full one-click install of the default (interactive) companion mod.
pub fn install_mod(paths: &GamePaths, app_data_dir: &Path) -> Result<InstallReport> {
    install_mod_version(paths, app_data_dir, MOD_VERSION)
}

/// Full one-click install: reuses a valid existing Lovely install, otherwise
/// downloads the pinned release and fills any missing platform files, then
/// writes the selected companion mod version. `paths.via_proton` adds a
/// launch-option warning.
pub fn install_mod_version(
    paths: &GamePaths,
    app_data_dir: &Path,
    version: &str,
) -> Result<InstallReport> {
    let mod_files = mod_files_for(version)?;
    let previous = load_manifest(app_data_dir).ok().flatten();
    let mut existing = detect_lovely(paths);
    check_lovely_conflicts(&existing)?;
    // If every Lovely file is a pre-existing external install (e.g.
    // Steamodded), leave it untouched. If any file belongs to Barlo, fetch the
    // pinned release so we can refresh our own copy.
    let any_barlo_owned = existing.valid_files.iter().any(|(path, bytes)| {
        previous.as_ref().is_some_and(|m| {
            m.lovely_files.iter().any(|f| {
                f.path == *path
                    && f.source == LovelyFileSource::App
                    && f.sha256 == sha256_bytes(bytes)
            })
        })
    });
    let pinned = if existing.complete() && !any_barlo_owned {
        None
    } else {
        let platform = paths.lovely_platform();
        let asset = platform.lovely_asset();
        let archive = fetch_lovely_archive(platform, app_data_dir)?;
        let files = extract_lovely_archive(platform, &archive, asset.archive)?;
        existing.matches_pinned = matches_pinned_files(&existing, &files);
        Some(files)
    };
    install_mod_inner(
        paths,
        app_data_dir,
        version,
        mod_files,
        existing,
        pinned.as_deref(),
    )
}

/// Install the default mod with already-extracted Lovely files (tests/offline).
pub fn install_mod_with_lovely(
    paths: &GamePaths,
    app_data_dir: &Path,
    lovely_files: &[(String, Vec<u8>)],
) -> Result<InstallReport> {
    install_mod_with_lovely_version(paths, app_data_dir, MOD_VERSION, lovely_files)
}

/// Install a selected mod version with already-extracted Lovely files.
pub fn install_mod_with_lovely_version(
    paths: &GamePaths,
    app_data_dir: &Path,
    version: &str,
    lovely_files: &[(String, Vec<u8>)],
) -> Result<InstallReport> {
    let mod_files = mod_files_for(version)?;
    let mut existing = detect_lovely(paths);
    check_lovely_conflicts(&existing)?;
    existing.matches_pinned = matches_pinned_files(&existing, lovely_files);
    install_mod_inner(
        paths,
        app_data_dir,
        version,
        mod_files,
        existing,
        Some(lovely_files),
    )
}

fn install_mod_inner(
    paths: &GamePaths,
    app_data_dir: &Path,
    version: &str,
    mod_files: &[(&str, &str)],
    existing: ExistingLovely,
    pinned_lovely: Option<&[(String, Vec<u8>)]>,
) -> Result<InstallReport> {
    if !paths.game_dir.is_dir() {
        return Err(Error::ModInstall(format!(
            "game directory not found: {}",
            paths.game_dir.display()
        )));
    }
    let platform = paths.lovely_platform();
    let wanted = platform.lovely_files();
    // Validate that every missing Lovely file can be filled from the pinned
    // release before writing anything.
    for name in wanted {
        if existing.file_bytes(name).is_some() {
            continue;
        }
        let available = pinned_lovely
            .and_then(|files| files.iter().find(|(n, _)| n == name))
            .is_some();
        if !available {
            return Err(Error::ModInstall(format!(
                "missing Lovely file {name} for {platform:?}"
            )));
        }
    }

    let previous = load_manifest(app_data_dir).ok().flatten();
    let previous_override = previous.as_ref().and_then(|m| m.proton_override.clone());
    let mod_dir = paths.mods_dir.join(MOD_ID);
    std::fs::create_dir_all(&mod_dir)?;
    std::fs::create_dir_all(&paths.save_dir)?;
    std::fs::create_dir_all(app_data_dir)?;

    let mut manifest = ModManifest {
        mod_version: version.to_string(),
        mod_dir: Some(mod_dir.clone()),
        mod_hash: String::new(),
        files: Vec::new(),
        lovely_files: Vec::new(),
        lovely_version: LOVELY_VERSION.to_string(),
        created_save_config: false,
        proton_override: None,
        steam_launch_options: Vec::new(),
    };
    let mut backups = Vec::new();

    // Switching versions removes files that belonged to the
    // previously installed version and are not part of the selected one.
    if let Some(prev) = previous.as_ref() {
        for prior in &prev.files {
            if prior.path == "barlo_config.json" {
                continue;
            }
            let keep = mod_files
                .iter()
                .any(|(rel, _)| rel.replace('\\', "/") == prior.path);
            if keep {
                continue;
            }
            let dest = mod_dir.join(&prior.path);
            if dest.is_file() && sha256_file(&dest).is_ok_and(|digest| digest == prior.sha256) {
                let _ = std::fs::remove_file(&dest);
                if prior.had_backup && restore_backup(&dest)? {
                    backups.push(backup_path(&dest));
                }
            }
        }
    }

    // Write mod files, backing up any pre-existing files that Barlo did not
    // install itself (reinstalling our own unchanged files creates no backup).
    for &(rel, content) in mod_files {
        let dest = mod_dir.join(rel);
        let rel_posix = rel.replace('\\', "/");
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let prior = previous
            .as_ref()
            .and_then(|m| m.files.iter().find(|f| f.path == rel_posix));
        let prior_owned = dest.is_file()
            && prior.is_some_and(|f| sha256_file(&dest).is_ok_and(|digest| digest == f.sha256));
        let had_backup = if dest.is_file() && !prior_owned {
            if let Some(b) = backup_file(&dest)? {
                backups.push(b);
                true
            } else {
                false
            }
        } else {
            prior_owned && prior.is_some_and(|f| f.had_backup)
        };
        let bytes = content.as_bytes();
        write_atomic(&dest, bytes)?;
        manifest.files.push(ManifestFile {
            path: rel_posix,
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
    } else if let Some(prior) = previous
        .as_ref()
        .and_then(|m| m.files.iter().find(|f| f.path == "barlo_config.json"))
    {
        manifest.files.push(prior.clone());
    }
    let cfg_save = paths.save_dir.join("barlo_config.json");
    let prior_created_save_config = previous.as_ref().is_some_and(|m| m.created_save_config);
    if !cfg_save.exists() {
        write_atomic(&cfg_save, DEFAULT_CONFIG.as_bytes())?;
        manifest.created_save_config = true;
    } else if prior_created_save_config {
        // Preserve ownership across reinstall/upgrade so uninstall still
        // removes the config Barlo originally created.
        manifest.created_save_config = true;
    }

    // External Lovely files are kept untouched. Files Barlo installed itself
    // are refreshed from the pinned release, and missing files are filled in.
    let mut lovely_reused = false;
    let mut lovely_external_count = 0usize;
    let mut lovely_written_count = 0usize;
    for name in wanted {
        let dest = paths.game_dir.join(name);
        if let Some(bytes) = existing.file_bytes(name) {
            lovely_reused = true;
            let digest = sha256_bytes(bytes);
            let prior = previous
                .as_ref()
                .and_then(|m| m.lovely_files.iter().find(|f| f.path == dest));
            let barlo_owned = prior
                .is_some_and(|prev| prev.source == LovelyFileSource::App && prev.sha256 == digest);
            if barlo_owned {
                if let Some((_, pinned_bytes)) =
                    pinned_lovely.and_then(|files| files.iter().find(|(n, _)| n == name))
                {
                    write_atomic(&dest, pinned_bytes)?;
                    lovely_written_count += 1;
                    #[cfg(unix)]
                    if name.ends_with(".sh") {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
                    }
                    manifest.lovely_files.push(LovelyFileRecord {
                        path: dest,
                        sha256: sha256_bytes(pinned_bytes),
                        had_backup: prior.is_some_and(|p| p.had_backup),
                        source: LovelyFileSource::App,
                    });
                    continue;
                }
                manifest.lovely_files.push(LovelyFileRecord {
                    path: dest,
                    sha256: digest,
                    had_backup: prior.is_some_and(|p| p.had_backup),
                    source: LovelyFileSource::App,
                });
                continue;
            }
            // Pre-existing Lovely from another install (e.g. Steamodded).
            lovely_external_count += 1;
            manifest.lovely_files.push(LovelyFileRecord {
                path: dest,
                sha256: digest,
                had_backup: false,
                source: LovelyFileSource::Existing,
            });
            continue;
        }
        let (_, bytes) = pinned_lovely
            .and_then(|files| files.iter().find(|(n, _)| n == name))
            .expect("validated above");
        write_atomic(&dest, bytes)?;
        lovely_written_count += 1;
        #[cfg(unix)]
        if name.ends_with(".sh") {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
        let prior_had_backup = previous
            .as_ref()
            .and_then(|m| m.lovely_files.iter().find(|f| f.path == dest))
            .is_some_and(|f| f.had_backup)
            && backup_path(&dest).is_file();
        manifest.lovely_files.push(LovelyFileRecord {
            path: dest,
            sha256: sha256_bytes(bytes),
            had_backup: prior_had_backup,
            source: LovelyFileSource::App,
        });
    }
    if !manifest
        .lovely_files
        .iter()
        .any(|f| f.source == LovelyFileSource::App)
    {
        manifest.lovely_version = "existing".to_string();
    }

    let (hash, _) = hash_dir(&mod_dir)?;
    manifest.mod_hash = hash.clone();

    let mut warnings = Vec::new();
    if paths.via_proton {
        match proton_prefix_from_save_dir(&paths.save_dir) {
            Some(prefix) => match ensure_winmm_override(&prefix) {
                Ok(ProtonOverrideOutcome::Applied(record)) => {
                    let record = match previous_override {
                        Some(prev) if prev.path == record.path => ProtonOverrideRecord {
                            path: record.path,
                            previous: prev.previous,
                            section_existed: prev.section_existed,
                        },
                        _ => record,
                    };
                    manifest.proton_override = Some(record);
                }
                Ok(ProtonOverrideOutcome::AlreadyPresent) => {
                    manifest.proton_override = previous_override;
                }
                Ok(ProtonOverrideOutcome::NoPrefix) => {
                    warnings.push(
                        "Steam Deck / Proton: could not find the Proton prefix; set the Steam launch option WINEDLLOVERRIDES=\"winmm=n,b\" %command% and restart Balatro."
                            .into(),
                    );
                }
                Err(e) => {
                    warnings.push(format!(
                        "Steam Deck / Proton: could not write the Wine winmm override ({e}); set the Steam launch option WINEDLLOVERRIDES=\"winmm=n,b\" %command% and restart Balatro."
                    ));
                }
            },
            None => {
                warnings.push(
                    "Steam Deck / Proton: could not find the Proton prefix; set the Steam launch option WINEDLLOVERRIDES=\"winmm=n,b\" %command% and restart Balatro."
                        .into(),
                );
            }
        }
    }
    write_manifest(app_data_dir, &manifest)?;

    if platform == Platform::MacOs {
        warnings.push(
            "macOS: launch Balatro with the \"Launch Balatro (Lovely)\" button (Lovely does not load through Steam on macOS)."
                .into(),
        );
    }
    Ok(InstallReport {
        mod_dir,
        game_dir: paths.game_dir.clone(),
        mod_hash: hash,
        mod_version: version.to_string(),
        lovely_version: manifest.lovely_version.clone(),
        lovely_reused,
        lovely_external_count,
        lovely_written_count,
        lovely_files: manifest
            .lovely_files
            .iter()
            .map(|f| f.path.clone())
            .collect(),
        backups,
        warnings,
    })
}

/// Persist the Steam launch-option records on the manifest without touching
/// Steam's config file yet (used when Steam is running and an edit would be
/// overwritten on exit).
pub fn save_steam_launch_options(
    app_data_dir: &Path,
    records: Vec<SteamLaunchRecord>,
) -> Result<()> {
    let Some(mut manifest) = load_manifest(app_data_dir)? else {
        return Ok(());
    };
    manifest.steam_launch_options = records;
    write_manifest(app_data_dir, &manifest)
}

/// Apply the "Hide Lovely console" setting to Steam launch options and keep
/// the original values in the mod manifest so uninstall can restore them.
/// `records` is the manifest's existing list (preserved across reinstalls).
pub fn apply_lovely_console_setting(
    paths: &GamePaths,
    app_data_dir: &Path,
    hidden: bool,
    mut records: Vec<SteamLaunchRecord>,
) -> Result<Vec<String>> {
    let Some(mut manifest) = load_manifest(app_data_dir)? else {
        return Ok(Vec::new());
    };
    let configs = crate::game::paths::steam_userdata_configs_for_game(paths);
    let warnings = apply_disable_console(
        &configs,
        crate::game::paths::STEAM_APP_ID,
        hidden,
        &mut records,
    );
    manifest.steam_launch_options = records;
    write_manifest(app_data_dir, &manifest)?;
    Ok(warnings)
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
        // Pre-existing Lovely files (e.g. from Steamodded) are never removed
        // or restored by Barlo. Legacy manifests default to `app`.
        if f.source == LovelyFileSource::Existing {
            continue;
        }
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
    // Remove the state snapshot and lock written by the companion mod.
    for name in [
        "barlo_state.json",
        "barlo_state.lock",
        "barlo_cmd.json",
        "barlo_cmd_ack.json",
    ] {
        let state_file = paths.save_dir.join(name);
        if state_file.is_file() {
            let _ = std::fs::remove_file(&state_file);
            changed.push(state_file);
        }
    }
    // Lovely writes runtime logs/dumps under Mods/lovely while it loads our
    // mod. Remove that directory only when Barlo installed Lovely itself (never
    // when an existing external Lovely was reused).
    let lovely_external = manifest
        .lovely_files
        .iter()
        .any(|f| f.source == LovelyFileSource::Existing);
    if !lovely_external {
        let lovely_runtime = paths.mods_dir.join("lovely");
        if lovely_runtime.is_dir() {
            let _ = std::fs::remove_dir_all(&lovely_runtime);
            changed.push(lovely_runtime);
        }
    }
    // Remove the Mods directory if Barlo created it and nothing else is left.
    if paths.mods_dir.is_dir()
        && std::fs::read_dir(&paths.mods_dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false)
    {
        let _ = std::fs::remove_dir(&paths.mods_dir);
        changed.push(paths.mods_dir.clone());
    }
    if let Some(record) = &manifest.proton_override
        && restore_winmm_override(record)?
    {
        changed.push(record.path.clone());
    }
    if !manifest.steam_launch_options.is_empty() {
        match restore_disable_console(&manifest.steam_launch_options) {
            Ok(paths) => changed.extend(paths),
            Err(e) => {
                return Err(Error::ModInstall(format!(
                    "restoring Steam launch options: {e}"
                )));
            }
        }
    }
    let _ = std::fs::remove_file(manifest_path(app_data_dir));
    Ok(changed)
}

/// Remove the Client Bridge Mod/Lovely changes (restoring backups, never
/// touching external Lovely/Steamodded or unrelated mods) and then delete the
/// app data dir. If mod cleanup fails, the manifest/data dir are preserved so
/// the user can retry.
pub fn cleanup_all(paths: Option<&GamePaths>, app_data_dir: &Path) -> Result<CleanupReport> {
    let mod_paths = match paths {
        Some(paths) => uninstall_mod(paths, app_data_dir)?,
        None => {
            if load_manifest(app_data_dir).ok().flatten().is_some() {
                return Err(Error::ModInstall(
                    "the Balatro game folder could not be found, so the Client Bridge Mod files were left in place; set the game folder and retry"
                        .into(),
                ));
            }
            Vec::new()
        }
    };
    if app_data_dir.exists() {
        std::fs::remove_dir_all(app_data_dir)?;
    }
    Ok(CleanupReport {
        mod_paths,
        data_dir: app_data_dir.to_path_buf(),
        data_dir_removed: !app_data_dir.exists(),
    })
}

pub fn mod_hash(paths: &GamePaths) -> Result<String> {
    let mod_dir = paths.mods_dir.join(MOD_ID);
    Ok(hash_dir(&mod_dir)?.0)
}

pub fn mod_health(paths: &GamePaths, app_data_dir: &Path) -> ModHealth {
    let manifest = load_manifest(app_data_dir).ok().flatten();
    let existing = detect_lovely(paths);
    let mod_dir = paths.mods_dir.join(MOD_ID);
    let mut issues = Vec::new();
    let mod_dir_present = mod_dir.is_dir();
    let lovely_present = existing.complete();
    for p in &existing.conflicting_files {
        issues.push(format!(
            "Refusing to overwrite non-Lovely file {}.",
            p.display()
        ));
    }
    for p in &existing.missing_files {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("?");
        issues.push(format!(
            "Lovely file {name} is missing from the game folder."
        ));
    }
    let app_lovely: Vec<PathBuf> = manifest
        .as_ref()
        .map(|m| {
            m.lovely_files
                .iter()
                .filter(|f| f.source == LovelyFileSource::App)
                .map(|f| f.path.clone())
                .collect()
        })
        .unwrap_or_default();
    let lovely_external = existing
        .valid_files
        .iter()
        .any(|(path, _)| !app_lovely.contains(path));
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
        issues.push("Client Bridge Mod files differ from the installed version.".to_string());
    }
    let installed = manifest.is_some() && mod_dir_present && lovely_present && hash_match;
    ModHealth {
        installed,
        mod_version: manifest.as_ref().map(|m| m.mod_version.clone()),
        mod_dir_present,
        lovely_present,
        lovely_external,
        steamodded_present: existing.steamodded_present,
        hash_match,
        mod_hash: actual_hash,
        expected_hash,
        issues,
    }
}

fn parse_mod_version(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim().trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn mod_version_is_older(version: &str, bundled: &str) -> bool {
    match (parse_mod_version(version), parse_mod_version(bundled)) {
        (Some(a), Some(b)) => a < b,
        _ => version != bundled,
    }
}

/// Decide whether automatic setup should install or repair the helper for
/// `paths`. A newer installed mod version is left alone (no downgrade);
/// missing/older/hash-mismatched installs need setup.
pub fn helper_setup_check(paths: &GamePaths, app_data_dir: &Path) -> HelperSetupCheck {
    let health = mod_health(paths, app_data_dir);
    let existing = detect_lovely(paths);
    let current_version = health.mod_version.as_deref() == Some(MOD_VERSION);
    let needs_upgrade = health.installed
        && health
            .mod_version
            .as_deref()
            .is_some_and(|v| mod_version_is_older(v, MOD_VERSION));
    HelperSetupCheck {
        needs_install: !health.installed || needs_upgrade,
        current_version,
        conflict_files: existing.conflicting_files,
        mod_dir_present: health.mod_dir_present,
        lovely_present: health.lovely_present,
        mod_version: health.mod_version,
    }
}

/// A config file from the app can change the mod's enabled flag / poll rate.
/// Read the existing companion-mod config, defaulting to the safe values.
pub fn read_mod_config_full(save_dir: &Path) -> (bool, bool, bool, u32) {
    let path = save_dir.join("barlo_config.json");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let flag = |name: &str, default: bool| -> bool {
        let needle = format!("\"{name}\"");
        if let Some(pos) = text.find(&needle) {
            let rest = &text[pos + needle.len()..];
            if let Some(colon) = rest.find(':') {
                let value = rest[colon + 1..].trim_start();
                if value.starts_with("true") {
                    return true;
                }
                if value.starts_with("false") {
                    return false;
                }
            }
        }
        default
    };
    let poll = text
        .find("\"poll_ms\"")
        .and_then(|pos| {
            let rest = &text[pos + "\"poll_ms\"".len()..];
            let colon = rest.find(':')?;
            let digits: String = rest[colon + 1..]
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<u32>().ok()
        })
        .unwrap_or(200)
        .clamp(50, 60_000);
    (
        flag("enabled", true),
        flag("allow_actions", false),
        flag("ai_runs_count", false),
        poll,
    )
}

pub fn read_mod_config(save_dir: &Path) -> (bool, bool, u32) {
    let (enabled, allow_actions, _, poll) = read_mod_config_full(save_dir);
    (enabled, allow_actions, poll)
}

fn write_mod_config_all(
    save_dir: &Path,
    enabled: bool,
    allow_actions: bool,
    ai_runs_count: bool,
    poll_ms: u32,
) -> Result<()> {
    let poll = poll_ms.clamp(50, 60_000);
    let text = format!(
        "{{\n  \"enabled\": {enabled},\n  \"allow_actions\": {allow_actions},\n  \"ai_runs_count\": {ai_runs_count},\n  \"poll_ms\": {poll}\n}}\n"
    );
    write_atomic(&save_dir.join("barlo_config.json"), text.as_bytes())
}

pub fn write_mod_config(save_dir: &Path, enabled: bool, poll_ms: u32) -> Result<()> {
    let (_, allow_actions, ai_runs_count, _) = read_mod_config_full(save_dir);
    write_mod_config_all(save_dir, enabled, allow_actions, ai_runs_count, poll_ms)
}

pub fn write_mod_config_full(
    save_dir: &Path,
    enabled: bool,
    allow_actions: bool,
    poll_ms: u32,
) -> Result<()> {
    let (_, _, ai_runs_count, _) = read_mod_config_full(save_dir);
    write_mod_config_all(save_dir, enabled, allow_actions, ai_runs_count, poll_ms)
}

/// Enable/disable the mod's action-command capability while preserving the
/// existing state-watch settings.
pub fn set_mod_actions_allowed(save_dir: &Path, allow_actions: bool) -> Result<()> {
    let (enabled, _, ai_runs_count, poll) = read_mod_config_full(save_dir);
    write_mod_config_all(save_dir, enabled, allow_actions, ai_runs_count, poll)
}

/// Whether AI-supported runs count toward profile progress, unlocks and
/// achievements. Disabled by default.
pub fn set_ai_runs_count(save_dir: &Path, ai_runs_count: bool) -> Result<()> {
    let (enabled, allow_actions, _, poll) = read_mod_config_full(save_dir);
    write_mod_config_all(save_dir, enabled, allow_actions, ai_runs_count, poll)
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

/// Files touched by or relevant to the app, with whether Barlo manages them
/// (may remove/restore) or leaves them untouched (pre-existing Lovely).
pub fn managed_files(paths: &GamePaths, app_data_dir: &Path) -> Vec<(PathBuf, bool)> {
    let manifest = load_manifest(app_data_dir).ok().flatten();
    let mut out = Vec::new();
    let version = manifest
        .as_ref()
        .map(|m| m.mod_version.as_str())
        .unwrap_or(MOD_VERSION);
    let files = mod_files_for(version).unwrap_or(&MOD_FILES);
    for (rel, _) in files {
        out.push((paths.mods_dir.join(MOD_ID).join(rel), true));
    }
    for name in paths.lovely_platform().lovely_files() {
        let path = paths.game_dir.join(name);
        let managed = manifest.as_ref().is_some_and(|m| {
            m.lovely_files
                .iter()
                .any(|f| f.path == path && f.source == LovelyFileSource::App)
        });
        out.push((path, managed));
    }
    if let Some(m) = manifest {
        for f in m.files {
            if f.had_backup {
                out.push((
                    paths.mods_dir.join(MOD_ID).join(f.path + BACKUP_SUFFIX),
                    true,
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
