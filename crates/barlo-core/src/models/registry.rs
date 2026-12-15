//! The public Barlo model registry (`models/registry.json` in the barlo repo).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CLIENT_VERSION, Error, Result};

pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/nickzltk/barlo/main/models/registry.json";
pub const SUPPORTED_REGISTRY_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Registry {
    pub version: u32,
    pub hf_repo: String,
    pub models: BTreeMap<String, ModelEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelEntry {
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    /// Torch checkpoint path in the barlo registry; kept for metadata only.
    pub file: String,
    pub revision: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(default)]
    pub decks: Value,
    #[serde(default)]
    pub stakes: Vec<u8>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub card: String,
    #[serde(default)]
    pub config: String,
    #[serde(default)]
    pub metrics: String,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub hf_repo: Option<String>,
    // Registry v1.1 client fields (backwards compatible).
    #[serde(default)]
    pub safetensors_file: Option<String>,
    #[serde(default)]
    pub safetensors_sha256: Option<String>,
    #[serde(default)]
    pub safetensors_bytes: Option<u64>,
    #[serde(default)]
    pub min_client_version: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RegistryFetch {
    pub registry: Registry,
    pub from_cache: bool,
    pub offline: bool,
}

fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().trim_start_matches('v');
    let core = core.split(&['-', '+'][..]).next().unwrap_or(core);
    let mut it = core.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next().unwrap_or("0").parse().ok()?;
    let c = it.next().unwrap_or("0").parse().ok()?;
    Some((a, b, c))
}

pub fn version_at_least(have: &str, needed: &str) -> bool {
    match (parse_version(have), parse_version(needed)) {
        (Some(h), Some(n)) => h >= n,
        // Unparseable constraints fail closed.
        _ => false,
    }
}

impl ModelEntry {
    pub fn repo<'a>(&'a self, default_repo: &'a str) -> &'a str {
        self.hf_repo.as_deref().unwrap_or(default_repo)
    }

    pub fn safetensors_url(&self, default_repo: &str) -> Option<String> {
        let file = self.safetensors_file.as_ref()?;
        Some(format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo(default_repo),
            self.revision,
            file
        ))
    }

    /// The client architecture manifest sits beside the safetensors file.
    pub fn model_json_url(&self, default_repo: &str) -> Option<String> {
        let file = self.safetensors_file.as_ref()?;
        let dir = match file.rfind('/') {
            Some(i) => &file[..=i],
            None => "",
        };
        Some(format!(
            "https://huggingface.co/{}/resolve/{}/{}model.json",
            self.repo(default_repo),
            self.revision,
            dir
        ))
    }

    pub fn card_url(&self, _default_repo: &str) -> Option<String> {
        if self.card.is_empty() {
            return None;
        }
        Some(format!(
            "https://github.com/nickzltk/barlo/blob/main/{}",
            self.card
        ))
    }

    /// Why this entry cannot be downloaded by this client, if it cannot.
    pub fn unavailable_reason(&self) -> Option<String> {
        if self.safetensors_file.is_none()
            || self.safetensors_sha256.is_none()
            || self.safetensors_bytes.is_none()
        {
            return Some(
                "This model has no client-ready safetensors export yet — update the registry or the app."
                    .into(),
            );
        }
        if let Some(min) = &self.min_client_version
            && !version_at_least(CLIENT_VERSION, min)
        {
            return Some(format!(
                "This model needs Barlo Client v{min} or newer (you have v{CLIENT_VERSION})."
            ));
        }
        None
    }

    pub fn is_downloadable(&self) -> bool {
        self.unavailable_reason().is_none()
    }

    pub fn safetensors_sha256(&self) -> Option<&str> {
        self.safetensors_sha256.as_deref()
    }

    pub fn safetensors_bytes(&self) -> Option<u64> {
        self.safetensors_bytes
    }

    pub fn headline_or_description(&self) -> &str {
        if !self.headline.is_empty() {
            &self.headline
        } else {
            &self.description
        }
    }
}

pub fn parse_registry(text: &str) -> Result<Registry> {
    let value: Value = serde_json::from_str(text)?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| Error::Model("registry.json has no integer version".into()))?
        as u32;
    if version == 0 {
        return Err(Error::Model("registry.json version must be >= 1".into()));
    }
    if version > SUPPORTED_REGISTRY_VERSION {
        return Err(Error::Model(format!(
            "registry version {version} is newer than this app supports ({SUPPORTED_REGISTRY_VERSION}); update Barlo Client"
        )));
    }
    let registry: Registry = serde_json::from_value(value)?;
    if registry.models.is_empty() {
        return Err(Error::Model("registry has no models".into()));
    }
    for (id, entry) in &registry.models {
        if entry.sha256.len() != 64 && entry.safetensors_sha256.is_none() {
            return Err(Error::Model(format!("model {id} has an invalid sha256")));
        }
        if let Some(sha) = &entry.safetensors_sha256
            && sha.len() != 64
        {
            return Err(Error::Model(format!(
                "model {id} has an invalid safetensors_sha256"
            )));
        }
    }
    Ok(registry)
}

pub fn registry_cache_paths(app_data_dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (
        app_data_dir.join("registry.json"),
        app_data_dir.join("registry.etag"),
    )
}

/// Fetch the registry over HTTPS with ETag caching and an offline fallback to
/// the last good copy. Never panics on network failure.
pub fn fetch_registry(url: &str, app_data_dir: &Path, timeout: Duration) -> Result<RegistryFetch> {
    let (cache, etag_path) = registry_cache_paths(app_data_dir);
    let cached_text = std::fs::read_to_string(&cache).ok();
    let cached_registry = cached_text.as_deref().and_then(|t| parse_registry(t).ok());
    let etag = std::fs::read_to_string(&etag_path).ok();

    let agent = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(&format!("barlo-client/{CLIENT_VERSION}"))
        .build();
    let mut req = agent.get(url);
    if let Some(etag) = etag.as_deref() {
        req = req.set("If-None-Match", etag.trim());
    }
    match req.call() {
        Ok(resp) => {
            let new_etag = resp.header("ETag").map(str::to_string);
            let text = resp
                .into_string()
                .map_err(|e| Error::Network(format!("reading registry: {e}")))?;
            let registry = parse_registry(&text)?;
            std::fs::create_dir_all(app_data_dir)?;
            let tmp = cache.with_extension("tmp");
            std::fs::write(&tmp, &text)?;
            std::fs::rename(&tmp, &cache)?;
            if let Some(tag) = new_etag {
                let _ = std::fs::write(&etag_path, tag);
            }
            Ok(RegistryFetch {
                registry,
                from_cache: false,
                offline: false,
            })
        }
        Err(ureq::Error::Status(304, _)) => {
            if let Some(reg) = cached_registry {
                Ok(RegistryFetch {
                    registry: reg,
                    from_cache: true,
                    offline: false,
                })
            } else {
                Err(Error::Network(
                    "registry returned 304 but no cached copy exists".into(),
                ))
            }
        }
        Err(e) => {
            if let Some(reg) = cached_registry {
                Ok(RegistryFetch {
                    registry: reg,
                    from_cache: true,
                    offline: true,
                })
            } else {
                Err(Error::Network(format!("fetching registry: {e}")))
            }
        }
    }
}
