//! Per-revision local model storage and the model downloader.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::download::{download_verified, http_get_bytes, verify_sha256_file};
use super::registry::{ModelEntry, Registry};
use crate::game::backup::sha256_file;
use crate::{Error, Result};

const READY_MARKER: &str = ".barlo-ready.json";
const CONFIG_FILE: &str = "model.json";
const WEIGHTS_FILE: &str = "model.safetensors";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledModel {
    pub model_id: String,
    pub revision: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub installed_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneFailure {
    pub revision: String,
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneOutcome {
    pub deleted: Vec<String>,
    pub failures: Vec<PruneFailure>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ReadyMarker {
    model_id: String,
    revision: String,
    bytes: u64,
    sha256: String,
    #[serde(default)]
    display_name: String,
    installed_at: u64,
}

pub struct ModelStore {
    root: PathBuf,
}

impl ModelStore {
    /// `root` is `$APPDATA/barlo-client` (or an equivalent data dir).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn models_root(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn revision_dir(&self, model_id: &str, revision: &str) -> PathBuf {
        // Sanitize path components defensively (registry ids/revisions are
        // simple tokens, but never allow traversal into arbitrary directories).
        self.models_root()
            .join(sanitize(model_id))
            .join(sanitize(revision))
    }

    pub fn is_ready(&self, model_id: &str, revision: &str) -> bool {
        let dir = self.revision_dir(model_id, revision);
        dir.join(READY_MARKER).is_file()
            && dir.join(CONFIG_FILE).is_file()
            && dir.join(WEIGHTS_FILE).is_file()
    }

    pub fn ready_model_dir(&self, model_id: &str, revision: &str) -> Option<PathBuf> {
        if self.is_ready(model_id, revision) {
            Some(self.revision_dir(model_id, revision))
        } else {
            None
        }
    }

    pub fn list_installed(&self) -> Result<Vec<InstalledModel>> {
        let mut out = Vec::new();
        let root = self.models_root();
        if !root.is_dir() {
            return Ok(out);
        }
        for model_dir in std::fs::read_dir(&root)? {
            let model_dir = model_dir?;
            if !model_dir.path().is_dir() {
                continue;
            }
            for rev_dir in std::fs::read_dir(model_dir.path())? {
                let rev_dir = rev_dir?;
                if !rev_dir.path().is_dir() {
                    continue;
                }
                let marker = rev_dir.path().join(READY_MARKER);
                if !marker.is_file() {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&marker)
                    && let Ok(m) = serde_json::from_str::<ReadyMarker>(&text)
                {
                    out.push(InstalledModel {
                        model_id: m.model_id,
                        revision: m.revision,
                        path: rev_dir.path(),
                        bytes: m.bytes,
                        sha256: m.sha256,
                        display_name: m.display_name,
                        installed_at: m.installed_at,
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            a.model_id
                .cmp(&b.model_id)
                .then(a.revision.cmp(&b.revision))
        });
        Ok(out)
    }

    pub fn delete_revision(&self, model_id: &str, revision: &str) -> Result<bool> {
        let dir = self.revision_dir(model_id, revision);
        if !dir.is_dir() {
            return Ok(false);
        }
        std::fs::remove_dir_all(&dir)?;
        if let Some(parent) = dir.parent()
            && parent
                .read_dir()
                .map(|mut it| it.next().is_none())
                .unwrap_or(false)
        {
            let _ = std::fs::remove_dir(parent);
        }
        Ok(true)
    }

    /// Delete every other ready revision of `model_id`, keeping
    /// `keep_revision`. Other model ids are never touched. Deletion failures
    /// are returned per revision so the caller can log/surface them; the
    /// failed revision stays on disk and remains listed.
    pub fn prune_other_revisions(&self, model_id: &str, keep_revision: &str) -> Result<PruneOutcome> {
        let mut outcome = PruneOutcome::default();
        for installed in self.list_installed()? {
            if installed.model_id != model_id || installed.revision == keep_revision {
                continue;
            }
            match self.delete_revision(&installed.model_id, &installed.revision) {
                Ok(true) => outcome.deleted.push(installed.revision),
                Ok(false) => {}
                Err(e) => outcome.failures.push(PruneFailure {
                    revision: installed.revision,
                    error: e.to_string(),
                }),
            }
        }
        Ok(outcome)
    }

    /// Install an already exported local model directory (`model.safetensors`
    /// + `model.json`). Useful for development and tests.
    pub fn install_local_dir(
        &self,
        model_id: &str,
        revision: &str,
        source_dir: &Path,
        display_name: &str,
    ) -> Result<InstalledModel> {
        let src_weights = source_dir.join(WEIGHTS_FILE);
        let src_config = source_dir.join(CONFIG_FILE);
        if !src_weights.is_file() || !src_config.is_file() {
            return Err(Error::Model(format!(
                "{} must contain {WEIGHTS_FILE} and {CONFIG_FILE}",
                source_dir.display()
            )));
        }
        let dir = self.revision_dir(model_id, revision);
        std::fs::create_dir_all(&dir)?;
        let bytes = std::fs::metadata(&src_weights)?.len();
        let sha = sha256_file(&src_weights)?;
        let dest_weights = dir.join(WEIGHTS_FILE);
        std::fs::copy(&src_weights, &dest_weights)?;
        std::fs::copy(&src_config, dir.join(CONFIG_FILE))?;
        let installed_at = now_secs();
        write_marker(
            &dir,
            &ReadyMarker {
                model_id: model_id.to_string(),
                revision: revision.to_string(),
                bytes,
                sha256: sha.clone(),
                display_name: display_name.to_string(),
                installed_at,
            },
        )?;
        Ok(InstalledModel {
            model_id: model_id.to_string(),
            revision: revision.to_string(),
            path: dir,
            bytes,
            sha256: sha,
            display_name: display_name.to_string(),
            installed_at,
        })
    }

    fn write_ready(&self, marker: &ReadyMarker) -> Result<()> {
        let dir = self.revision_dir(&marker.model_id, &marker.revision);
        write_marker(&dir, marker)
    }
}

fn write_marker(dir: &Path, marker: &ReadyMarker) -> Result<()> {
    let text = serde_json::to_string_pretty(marker)?;
    let tmp = dir.join("marker.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, dir.join(READY_MARKER))?;
    Ok(())
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Download a model's safetensors weights and `model.json` into per-revision
/// storage, verifying SHA-256 and byte length before marking it ready.
pub fn download_model(
    registry: &Registry,
    model_id: &str,
    store: &ModelStore,
    mut progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<InstalledModel> {
    let entry: &ModelEntry = registry
        .models
        .get(model_id)
        .ok_or_else(|| Error::Model(format!("unknown model {model_id}")))?;
    if let Some(reason) = entry.unavailable_reason() {
        return Err(Error::Model(reason));
    }
    let revision = &entry.revision;
    if store.is_ready(model_id, revision) {
        let dir = store.revision_dir(model_id, revision);
        if let Ok(text) = std::fs::read_to_string(dir.join(READY_MARKER))
            && let Ok(m) = serde_json::from_str::<ReadyMarker>(&text)
        {
            return Ok(InstalledModel {
                model_id: m.model_id,
                revision: m.revision,
                path: dir,
                bytes: m.bytes,
                sha256: m.sha256,
                display_name: m.display_name,
                installed_at: m.installed_at,
            });
        }
    }
    let expected_sha = entry
        .safetensors_sha256()
        .ok_or_else(|| Error::Model("registry entry has no safetensors_sha256".into()))?
        .to_string();
    let expected_bytes = entry
        .safetensors_bytes()
        .ok_or_else(|| Error::Model("registry entry has no safetensors_bytes".into()))?;
    let url = entry
        .safetensors_url(&registry.hf_repo)
        .ok_or_else(|| Error::Model("registry entry has no safetensors_file".into()))?;
    let dir = store.revision_dir(model_id, revision);
    std::fs::create_dir_all(&dir)?;
    let weights = dir.join(WEIGHTS_FILE);
    download_verified(
        &url,
        &weights,
        expected_bytes,
        &expected_sha,
        &mut progress,
        cancel,
    )?;

    // Architecture manifest lives beside the weights on Hugging Face.
    let config_path = dir.join(CONFIG_FILE);
    if !config_path.is_file() {
        let config_url = entry
            .model_json_url(&registry.hf_repo)
            .ok_or_else(|| Error::Model("cannot derive model.json URL".into()))?;
        let bytes = http_get_bytes(&config_url, 2 * 1024 * 1024)?;
        let parsed: serde_json::Value = serde_json::from_slice(&bytes)?;
        if parsed.get("config").is_none() {
            return Err(Error::Model(format!(
                "downloaded model.json from {config_url} has no 'config'"
            )));
        }
        std::fs::write(&config_path, &bytes)?;
    }
    // Re-verify before marking ready.
    verify_sha256_file(&weights, expected_bytes, &expected_sha)?;
    let marker = ReadyMarker {
        model_id: model_id.to_string(),
        revision: revision.clone(),
        bytes: expected_bytes,
        sha256: expected_sha.clone(),
        display_name: entry.display_name.clone(),
        installed_at: now_secs(),
    };
    store.write_ready(&marker)?;
    Ok(InstalledModel {
        model_id: model_id.to_string(),
        revision: revision.clone(),
        path: dir,
        bytes: expected_bytes,
        sha256: expected_sha,
        display_name: entry.display_name.clone(),
        installed_at: marker.installed_at,
    })
}
