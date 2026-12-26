//! Per-revision local model storage and the model downloader.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::download::{download_verified, verify_sha256_file};
use super::registry::{HF_BASE_URL, MAX_MODEL_JSON_BYTES, ModelEntry, Registry};
use crate::compat::{ModelManifest, supported_format};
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
    /// Safetensors weights size in bytes.
    bytes: u64,
    /// Safetensors weights SHA-256.
    sha256: String,
    #[serde(default)]
    display_name: String,
    installed_at: u64,
    /// Model manifest format (`barlo-safetensors-v1`); empty for older local
    /// imports created before v1.1 markers were introduced.
    #[serde(default)]
    format: String,
    /// `model.json` SHA-256.
    #[serde(default)]
    model_json_sha256: String,
    /// `model.json` size in bytes.
    #[serde(default)]
    model_json_bytes: u64,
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

    /// Cheap readiness check: ready marker exists and matches the expected
    /// identity, files exist, and sizes agree with the marker. Full SHA-256
    /// verification happens in [`ModelStore::verify_ready_revision`] before a
    /// model is selected or loaded.
    pub fn is_ready(&self, model_id: &str, revision: &str) -> bool {
        let dir = self.revision_dir(model_id, revision);
        let Ok(text) = std::fs::read_to_string(dir.join(READY_MARKER)) else {
            return false;
        };
        let Ok(m) = serde_json::from_str::<ReadyMarker>(&text) else {
            return false;
        };
        if m.model_id != model_id || m.revision != revision {
            return false;
        }
        if !m.format.is_empty() && supported_format(&m.format).is_err() {
            return false;
        }
        let weights = dir.join(WEIGHTS_FILE);
        let config = dir.join(CONFIG_FILE);
        let (Ok(wmeta), Ok(cmeta)) = (weights.metadata(), config.metadata()) else {
            return false;
        };
        wmeta.is_file()
            && cmeta.is_file()
            && wmeta.len() == m.bytes
            && (m.model_json_bytes == 0 || cmeta.len() == m.model_json_bytes)
    }

    pub fn ready_model_dir(&self, model_id: &str, revision: &str) -> Option<PathBuf> {
        if self.is_ready(model_id, revision) {
            Some(self.revision_dir(model_id, revision))
        } else {
            None
        }
    }

    /// Fully verify a ready revision before selecting or loading it: the ready
    /// marker must match the revision, both artifact files must match the
    /// marker hashes/bytes, `model.json` must be a supported manifest, and —
    /// when the registry has an entry for this exact revision — the marker must
    /// match the registry's hashes/bytes/format.
    pub fn verify_ready_revision(
        &self,
        model_id: &str,
        revision: &str,
        registry: Option<&Registry>,
    ) -> Result<InstalledModel> {
        let dir = self.revision_dir(model_id, revision);
        let marker_path = dir.join(READY_MARKER);
        let text = std::fs::read_to_string(&marker_path).map_err(|_| {
            Error::Model(format!(
                "model {model_id} @ {revision} is not installed (missing ready marker)"
            ))
        })?;
        let marker: ReadyMarker = serde_json::from_str(&text).map_err(|e| {
            Error::Model(format!(
                "invalid ready marker for {model_id} @ {revision}: {e}"
            ))
        })?;
        if marker.model_id != model_id || marker.revision != revision {
            return Err(Error::Model(format!(
                "ready marker identity mismatch for {model_id} @ {revision}"
            )));
        }
        if !marker.format.is_empty() && supported_format(&marker.format).is_err() {
            return Err(Error::Model(format!(
                "unsupported model format {:?} in ready marker for {model_id} @ {revision}",
                marker.format
            )));
        }
        let weights = dir.join(WEIGHTS_FILE);
        let config = dir.join(CONFIG_FILE);
        if !weights.is_file() || !config.is_file() {
            return Err(Error::Model(format!(
                "model {model_id} @ {revision} is missing model.safetensors or model.json"
            )));
        }

        if let Some(entry) = registry.and_then(|r| r.models.get(model_id))
            && entry.revision == revision
        {
            if let Some(reason) = entry.unavailable_reason() {
                return Err(Error::Model(format!(
                    "registry entry for {model_id} is not downloadable: {reason}"
                )));
            }
            let expected_st_sha = entry.safetensors_sha256.as_deref().unwrap_or_default();
            let expected_st_bytes = entry.safetensors_bytes.unwrap_or(0);
            let expected_mj_sha = entry.model_json_sha256.as_deref().unwrap_or_default();
            let expected_mj_bytes = entry.model_json_bytes.unwrap_or(0);
            let expected_format = entry.format.as_deref().unwrap_or_default();
            if !marker.sha256.eq_ignore_ascii_case(expected_st_sha)
                || marker.bytes != expected_st_bytes
            {
                return Err(Error::Model(format!(
                    "ready marker weights hash/bytes do not match the registry for {model_id} @ {revision}"
                )));
            }
            if !marker
                .model_json_sha256
                .eq_ignore_ascii_case(expected_mj_sha)
                || marker.model_json_bytes != expected_mj_bytes
            {
                return Err(Error::Model(format!(
                    "ready marker model.json hash/bytes do not match the registry for {model_id} @ {revision}"
                )));
            }
            if marker.format != expected_format {
                return Err(Error::Model(format!(
                    "ready marker format does not match the registry for {model_id} @ {revision}"
                )));
            }
            if let Some(reg) = registry
                && (entry.safetensors_url(&reg.hf_repo).is_none()
                    || entry.model_json_url(&reg.hf_repo).is_none())
            {
                return Err(Error::Model(format!(
                    "registry entry for {model_id} has an invalid download URL"
                )));
            }
        }

        // Verify both artifacts against the ready marker.
        verify_sha256_file(&weights, marker.bytes, &marker.sha256).map_err(|e| {
            Error::Model(format!(
                "weights failed verification for {model_id} @ {revision}: {e}"
            ))
        })?;
        if !marker.model_json_sha256.is_empty() {
            verify_sha256_file(&config, marker.model_json_bytes, &marker.model_json_sha256)
                .map_err(|e| {
                    Error::Model(format!(
                        "model.json failed verification for {model_id} @ {revision}: {e}"
                    ))
                })?;
        } else if marker.model_json_bytes != 0 {
            let len = std::fs::metadata(&config)?.len();
            if len != marker.model_json_bytes {
                return Err(Error::Model(format!(
                    "model.json is {len} bytes, ready marker says {} for {model_id} @ {revision}",
                    marker.model_json_bytes
                )));
            }
        }

        // Validate the full manifest contract and safetensors binding.
        let cfg_bytes = std::fs::read(&config)?;
        let cfg: Value = serde_json::from_slice(&cfg_bytes).map_err(|e| {
            Error::Model(format!(
                "model.json for {model_id} @ {revision} is invalid JSON: {e}"
            ))
        })?;
        let manifest = ModelManifest::parse_bytes(&cfg_bytes).map_err(|e| {
            Error::Model(format!(
                "model.json for {model_id} @ {revision} failed contract validation: {e}"
            ))
        })?;
        if !marker.format.is_empty() && marker.format != manifest.format {
            return Err(Error::Model(format!(
                "ready marker format does not match model.json for {model_id} @ {revision}"
            )));
        }
        if let Some(st) = cfg.get("safetensors") {
            let sha_ok = st
                .get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(&marker.sha256));
            let bytes_ok = st.get("bytes").and_then(Value::as_u64) == Some(marker.bytes);
            if !sha_ok || !bytes_ok {
                return Err(Error::Model(format!(
                    "model.json safetensors metadata does not match weights for {model_id} @ {revision}"
                )));
            }
        } else if !marker.format.is_empty() {
            return Err(Error::Model(format!(
                "model.json for {model_id} @ {revision} is missing 'safetensors' metadata"
            )));
        }

        Ok(InstalledModel {
            model_id: marker.model_id,
            revision: marker.revision,
            path: dir,
            bytes: marker.bytes,
            sha256: marker.sha256,
            display_name: marker.display_name,
            installed_at: marker.installed_at,
        })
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
    pub fn prune_other_revisions(
        &self,
        model_id: &str,
        keep_revision: &str,
    ) -> Result<PruneOutcome> {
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
    /// and `model.json`). The manifest and tensor shapes are validated before
    /// the files are copied into the managed store.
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
        let config_bytes = std::fs::read(&src_config)?;
        let manifest = ModelManifest::parse_bytes(&config_bytes).map_err(|e| {
            Error::Model(format!(
                "local model {} failed contract validation: {e}",
                src_config.display()
            ))
        })?;
        let weights_bytes = std::fs::read(&src_weights)?;
        manifest.validate_safetensors(&weights_bytes).map_err(|e| {
            Error::Model(format!(
                "local model {} failed validation: {e}",
                src_weights.display()
            ))
        })?;
        let bytes = weights_bytes.len() as u64;
        let sha = crate::game::backup::sha256_bytes(&weights_bytes);
        let config_value: Value = serde_json::from_slice(&config_bytes)?;
        if let Some(st) = config_value.get("safetensors") {
            let sha_ok = st
                .get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(&sha));
            let bytes_ok = st.get("bytes").and_then(Value::as_u64) == Some(bytes);
            if !sha_ok || !bytes_ok {
                return Err(Error::Model(
                    "model.json safetensors metadata does not match model.safetensors".into(),
                ));
            }
        } else {
            return Err(Error::Model(
                "model.json is missing 'safetensors' metadata".into(),
            ));
        }
        let config_sha = crate::game::backup::sha256_bytes(&config_bytes);
        let config_bytes_len = config_bytes.len() as u64;
        let dir = self.revision_dir(model_id, revision);
        std::fs::create_dir_all(&dir)?;
        let dest_weights = dir.join(WEIGHTS_FILE);
        let dest_config = dir.join(CONFIG_FILE);
        // Avoid truncating the source when the user picked a folder that is
        // already inside the managed store.
        if src_weights != dest_weights {
            std::fs::copy(&src_weights, &dest_weights)?;
        }
        if src_config != dest_config {
            std::fs::copy(&src_config, &dest_config)?;
        }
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
                format: manifest.format,
                model_json_sha256: config_sha,
                model_json_bytes: config_bytes_len,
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

/// Move models installed by older builds that accidentally wrote to
/// `<app_data>/models/models/<id>/<revision>` into the intended
/// `<app_data>/models/<id>/<revision>` layout. Existing destination entries
/// are left untouched; missing revisions are moved alongside them.
pub fn migrate_legacy_nested_root(app_data_dir: &Path) {
    let new_root = app_data_dir.join("models");
    let old_root = new_root.join("models");
    if !old_root.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&old_root) else {
        return;
    };
    for entry in entries.flatten() {
        let src = entry.path();
        if !src.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let dst = new_root.join(&name);
        if !dst.exists() {
            let _ = std::fs::rename(&src, &dst);
            continue;
        }
        if !dst.is_dir() {
            continue;
        }
        let Ok(revs) = std::fs::read_dir(&src) else {
            continue;
        };
        for rev in revs.flatten() {
            let rev_src = rev.path();
            let rev_dst = dst.join(rev.file_name());
            if !rev_dst.exists() {
                let _ = std::fs::rename(&rev_src, &rev_dst);
            }
        }
        let _ = std::fs::remove_dir(&src);
    }
    let _ = std::fs::remove_dir(&old_root);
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
/// storage, verifying exact bytes and SHA-256 of both files before marking the
/// revision ready.
pub fn download_model(
    registry: &Registry,
    model_id: &str,
    store: &ModelStore,
    progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<InstalledModel> {
    download_model_with_base(registry, model_id, store, HF_BASE_URL, progress, cancel)
}

fn download_model_with_base(
    registry: &Registry,
    model_id: &str,
    store: &ModelStore,
    base_url: &str,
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
    let expected_weights_sha = entry
        .safetensors_sha256()
        .ok_or_else(|| Error::Model("registry entry has no safetensors_sha256".into()))?
        .to_string();
    let expected_weights_bytes = entry
        .safetensors_bytes()
        .ok_or_else(|| Error::Model("registry entry has no safetensors_bytes".into()))?;
    let expected_config_sha = entry
        .model_json_sha256
        .clone()
        .ok_or_else(|| Error::Model("registry entry has no model_json_sha256".into()))?;
    let expected_config_bytes = entry
        .model_json_bytes
        .ok_or_else(|| Error::Model("registry entry has no model_json_bytes".into()))?;
    let expected_format = entry
        .format
        .clone()
        .ok_or_else(|| Error::Model("registry entry has no format".into()))?;
    if expected_config_bytes > MAX_MODEL_JSON_BYTES {
        return Err(Error::Model(format!(
            "model.json for {model_id} is {expected_config_bytes} bytes, exceeding the {MAX_MODEL_JSON_BYTES} byte limit"
        )));
    }
    let weights_url = entry
        .safetensors_url_with_base(&registry.hf_repo, base_url)
        .ok_or_else(|| Error::Model("registry entry has no valid safetensors URL".into()))?;
    let config_url = entry
        .model_json_url_with_base(&registry.hf_repo, base_url)
        .ok_or_else(|| Error::Model("registry entry has no valid model.json URL".into()))?;

    let dir = store.revision_dir(model_id, revision);
    if store.is_ready(model_id, revision) {
        match store.verify_ready_revision(model_id, revision, Some(registry)) {
            Ok(installed) => {
                log::info!(
                    "model already installed and verified: {} @ {} sha256={} source={}",
                    installed.model_id,
                    installed.revision,
                    installed.sha256,
                    weights_url
                );
                return Ok(installed);
            }
            Err(e) => {
                log::warn!(
                    "existing model {model_id} @ {revision} failed verification ({e}); re-downloading"
                );
                let _ = std::fs::remove_file(dir.join(READY_MARKER));
            }
        }
    }
    // Never leave a stale marker around while re-downloading.
    let _ = std::fs::remove_file(dir.join(READY_MARKER));
    std::fs::create_dir_all(&dir)?;
    let weights = dir.join(WEIGHTS_FILE);
    let config_path = dir.join(CONFIG_FILE);

    if let Err(e) = download_verified(
        &weights_url,
        &weights,
        expected_weights_bytes,
        &expected_weights_sha,
        &mut progress,
        cancel,
    ) {
        log::warn!(
            "model weights download/verification failed: {model_id} @ {revision} source={weights_url} sha256={expected_weights_sha} bytes={expected_weights_bytes} error={e}"
        );
        let _ = std::fs::remove_file(dir.join(READY_MARKER));
        return Err(e);
    }

    if let Err(e) = download_verified(
        &config_url,
        &config_path,
        expected_config_bytes,
        &expected_config_sha,
        |_, _| {},
        cancel,
    ) {
        log::warn!(
            "model.json download/verification failed: {model_id} @ {revision} source={config_url} sha256={expected_config_sha} bytes={expected_config_bytes} error={e}"
        );
        let _ = std::fs::remove_file(dir.join(READY_MARKER));
        return Err(e);
    }

    // Validate the full manifest contract before accepting it.
    let manifest_result: Result<()> = (|| {
        let bytes = std::fs::read(&config_path)?;
        let parsed: Value = serde_json::from_slice(&bytes).map_err(|e| {
            Error::Model(format!(
                "downloaded model.json from {config_url} is invalid JSON: {e}"
            ))
        })?;
        let manifest = ModelManifest::parse_bytes(&bytes).map_err(|e| {
            Error::Model(format!(
                "downloaded model.json from {config_url} failed contract validation: {e}"
            ))
        })?;
        if manifest.format != expected_format {
            return Err(Error::Model(format!(
                "downloaded model.json format {:?} does not match registry format {expected_format:?}",
                manifest.format
            )));
        }
        if let Some(mid) = parsed.get("model_id").and_then(Value::as_str)
            && mid != model_id
        {
            return Err(Error::Model(format!(
                "downloaded model.json model_id {mid:?} does not match {model_id:?}"
            )));
        }
        let st = parsed
            .get("safetensors")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                Error::Model(format!(
                    "downloaded model.json from {config_url} has no 'safetensors' metadata"
                ))
            })?;
        let st_sha = st.get("sha256").and_then(Value::as_str);
        let st_bytes = st.get("bytes").and_then(Value::as_u64);
        if !st_sha.is_some_and(|s| s.eq_ignore_ascii_case(&expected_weights_sha))
            || st_bytes != Some(expected_weights_bytes)
        {
            return Err(Error::Model(format!(
                "downloaded model.json safetensors metadata does not match registry for {model_id} @ {revision}"
            )));
        }
        Ok(())
    })();
    if let Err(e) = manifest_result {
        log::warn!(
            "model.json validation failed: {model_id} @ {revision} source={config_url} error={e}"
        );
        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(dir.join("model.json.part"));
        let _ = std::fs::remove_file(dir.join(READY_MARKER));
        return Err(e);
    }

    // Re-verify both artifacts before atomically writing the ready marker.
    if let Err(e) = verify_sha256_file(&weights, expected_weights_bytes, &expected_weights_sha) {
        log::warn!(
            "weights re-verification failed: {model_id} @ {revision} source={weights_url} error={e}"
        );
        let _ = std::fs::remove_file(&weights);
        let _ = std::fs::remove_file(dir.join("model.safetensors.part"));
        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(dir.join("model.json.part"));
        return Err(e);
    }
    if let Err(e) = verify_sha256_file(&config_path, expected_config_bytes, &expected_config_sha) {
        log::warn!(
            "model.json re-verification failed: {model_id} @ {revision} source={config_url} error={e}"
        );
        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(dir.join("model.json.part"));
        return Err(e);
    }

    let installed_at = now_secs();
    let marker = ReadyMarker {
        model_id: model_id.to_string(),
        revision: revision.clone(),
        bytes: expected_weights_bytes,
        sha256: expected_weights_sha.clone(),
        display_name: entry.display_name.clone(),
        installed_at,
        format: expected_format.clone(),
        model_json_sha256: expected_config_sha.clone(),
        model_json_bytes: expected_config_bytes,
    };
    store.write_ready(&marker)?;
    log::info!(
        "model verified and marked ready: {model_id} @ {revision} format={expected_format} weights_source={weights_url} weights_sha256={expected_weights_sha} weights_bytes={expected_weights_bytes} model_json_source={config_url} model_json_sha256={expected_config_sha} model_json_bytes={expected_config_bytes}"
    );
    Ok(InstalledModel {
        model_id: model_id.to_string(),
        revision: revision.clone(),
        path: dir,
        bytes: expected_weights_bytes,
        sha256: expected_weights_sha,
        display_name: entry.display_name.clone(),
        installed_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::backup::sha256_bytes;
    use std::collections::{BTreeMap, HashMap};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn migrates_legacy_models_models_directory() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("appdata");
        let old = app
            .join("models")
            .join("models")
            .join("barlo-green")
            .join("rev1");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(WEIGHTS_FILE), WEIGHTS).unwrap();
        migrate_legacy_nested_root(&app);
        let moved = app.join("models").join("barlo-green").join("rev1");
        assert!(moved.join(WEIGHTS_FILE).is_file());
        assert!(!app.join("models").join("models").exists());
    }

    const WEIGHTS: &[u8] = b"foo";
    const FORMAT: &str = crate::compat::FORMAT_V1;

    fn manifest_for(weights: &[u8], format: &str) -> Vec<u8> {
        format!(
            r#"{{"format":"{format}","arch":"policy","model_id":"barlo-green","config":{{"arch":"policy","d_model":384,"layers":8,"heads":12,"value_bins":0}},"tensors":{{"readout":{{"shape":[384],"dtype":"float32"}}}},"safetensors":{{"file":"model.safetensors","sha256":"{}","bytes":{}}}}}"#,
            sha256_bytes(weights),
            weights.len()
        )
        .into_bytes()
    }

    fn registry_for(weights: &[u8], manifest: &[u8], format: &str) -> Registry {
        let mut models = BTreeMap::new();
        models.insert(
            "barlo-green".to_string(),
            ModelEntry {
                display_name: "Barlo Green".into(),
                description: String::new(),
                file: "barlo_green/model.pt".into(),
                revision: "rev1".into(),
                sha256: "a".repeat(64),
                bytes: 3,
                decks: serde_json::Value::Null,
                stakes: vec![],
                role: String::new(),
                card: String::new(),
                config: String::new(),
                metrics: String::new(),
                headline: String::new(),
                hf_repo: None,
                safetensors_file: Some("barlo_green/model.safetensors".into()),
                safetensors_sha256: Some(sha256_bytes(weights)),
                safetensors_bytes: Some(weights.len() as u64),
                model_json_file: Some("barlo_green/model.json".into()),
                model_json_sha256: Some(sha256_bytes(manifest)),
                model_json_bytes: Some(manifest.len() as u64),
                format: Some(format.into()),
                min_client_version: Some("0.1.0".into()),
                arch: None,
                runtime: None,
                obs_schema: None,
                action_schema: None,
                env_schema: None,
                sim_commit: None,
                state: None,
                required_features: None,
                optional_features: None,
                contract: None,
                author: String::new(),
                author_url: String::new(),
                source_url: String::new(),
                license: String::new(),
                attribution: String::new(),
                benchmarks: None,
            },
        );
        Registry {
            version: 1,
            hf_repo: "nickzltk/barlo".into(),
            models,
        }
    }

    fn serve_paths(
        routes: HashMap<String, Vec<u8>>,
        accept_n: usize,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..accept_n {
                let (mut stream, _) = match listener.accept() {
                    Ok(x) => x,
                    Err(_) => break,
                };
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&buf);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some(body) = routes.get(path) {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}"), handle)
    }

    fn routes_for(weights: &[u8], manifest: &[u8]) -> HashMap<String, Vec<u8>> {
        let mut routes = HashMap::new();
        routes.insert(
            "/nickzltk/barlo/resolve/rev1/barlo_green/model.safetensors".into(),
            weights.to_vec(),
        );
        routes.insert(
            "/nickzltk/barlo/resolve/rev1/barlo_green/model.json".into(),
            manifest.to_vec(),
        );
        routes
    }

    #[test]
    fn download_verifies_both_artifacts_and_writes_ready_marker() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path().join("appdata"));
        let manifest = manifest_for(WEIGHTS, FORMAT);
        let registry = registry_for(WEIGHTS, &manifest, FORMAT);
        let (base, server) = serve_paths(routes_for(WEIGHTS, &manifest), 2);
        let installed =
            download_model_with_base(&registry, "barlo-green", &store, &base, |_, _| {}, &|| {
                false
            })
            .unwrap();
        server.join().unwrap();
        assert_eq!(installed.revision, "rev1");
        assert_eq!(installed.sha256, sha256_bytes(WEIGHTS));
        assert!(store.is_ready("barlo-green", "rev1"));
        let marker_path = store.revision_dir("barlo-green", "rev1").join(READY_MARKER);
        let marker: Value =
            serde_json::from_str(&std::fs::read_to_string(marker_path).unwrap()).unwrap();
        assert_eq!(marker["model_id"], "barlo-green");
        assert_eq!(marker["revision"], "rev1");
        assert_eq!(marker["format"], FORMAT);
        assert_eq!(marker["sha256"], sha256_bytes(WEIGHTS));
        assert_eq!(marker["bytes"], WEIGHTS.len() as u64);
        assert_eq!(marker["model_json_sha256"], sha256_bytes(&manifest));
        assert_eq!(marker["model_json_bytes"], manifest.len() as u64);
        store
            .verify_ready_revision("barlo-green", "rev1", Some(&registry))
            .unwrap();
        // Tampering with a file (same size) is refused before loading.
        let weights_path = store.revision_dir("barlo-green", "rev1").join(WEIGHTS_FILE);
        std::fs::write(&weights_path, b"bar").unwrap();
        let err = store
            .verify_ready_revision("barlo-green", "rev1", Some(&registry))
            .unwrap_err();
        assert!(
            err.to_string().contains("weights failed verification"),
            "{err}"
        );
        // Restore weights, tamper marker registry binding.
        std::fs::write(&weights_path, WEIGHTS).unwrap();
        let mut tampered_registry = registry.clone();
        if let Some(entry) = tampered_registry.models.get_mut("barlo-green") {
            entry.format = Some("future-format".into());
        }
        assert!(
            store
                .verify_ready_revision("barlo-green", "rev1", Some(&tampered_registry))
                .is_err()
        );
    }

    #[test]
    fn download_rejects_weights_and_model_json_mismatches() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path().join("appdata"));
        let manifest = manifest_for(WEIGHTS, FORMAT);

        // Weights hash mismatch: server sends different bytes.
        let registry = registry_for(WEIGHTS, &manifest, FORMAT);
        let (base, server) = serve_paths(routes_for(b"bar", &manifest), 1);
        assert!(
            download_model_with_base(&registry, "barlo-green", &store, &base, |_, _| {}, &|| {
                false
            })
            .is_err()
        );
        server.join().unwrap();
        assert!(!store.is_ready("barlo-green", "rev1"));
        assert!(
            !store
                .revision_dir("barlo-green", "rev1")
                .join(READY_MARKER)
                .exists()
        );
        assert!(
            !store
                .revision_dir("barlo-green", "rev1")
                .join(WEIGHTS_FILE)
                .exists()
        );

        // model.json hash mismatch: weights verify, manifest bytes don't.
        let other_manifest = String::from_utf8(manifest_for(WEIGHTS, FORMAT))
            .unwrap()
            .replace("384", "385")
            .into_bytes();
        let (base, server) = serve_paths(routes_for(WEIGHTS, &other_manifest), 2);
        let err =
            download_model_with_base(&registry, "barlo-green", &store, &base, |_, _| {}, &|| {
                false
            })
            .unwrap_err();
        server.join().unwrap();
        assert!(
            err.to_string().contains("sha256") || err.to_string().contains("model.json"),
            "{err}"
        );
        assert!(!store.is_ready("barlo-green", "rev1"));
        let config_path = store.revision_dir("barlo-green", "rev1").join(CONFIG_FILE);
        assert!(!config_path.exists());
        assert!(
            !store
                .revision_dir("barlo-green", "rev1")
                .join("model.json.part")
                .exists()
        );

        // Manifest bytes match the registry, but its format/config binding is
        // wrong: validation fails and the manifest is removed.
        let bad_format_manifest = manifest_for(WEIGHTS, "wrong-format");
        let bad_registry = registry_for(WEIGHTS, &bad_format_manifest, FORMAT);
        // Weights from the previous attempt still verify, so only model.json is fetched.
        let (base, server) = serve_paths(routes_for(WEIGHTS, &bad_format_manifest), 1);
        let err = download_model_with_base(
            &bad_registry,
            "barlo-green",
            &store,
            &base,
            |_, _| {},
            &|| false,
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(err.to_string().contains("format"), "{err}");
        assert!(!store.is_ready("barlo-green", "rev1"));
        assert!(!config_path.exists());

        // Oversized model.json is refused before any network request.
        let mut oversized = registry_for(WEIGHTS, &manifest, FORMAT);
        if let Some(entry) = oversized.models.get_mut("barlo-green") {
            entry.model_json_bytes = Some(MAX_MODEL_JSON_BYTES + 1);
        }
        let err = download_model_with_base(
            &oversized,
            "barlo-green",
            &store,
            "http://127.0.0.1:1",
            |_, _| {},
            &|| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
    }
}
