//! The public Barlo model registry (`models/registry.json` in the barlo repo).
//!
//! The registry is signed with a Minisign/Ed25519 key whose public half is
//! embedded in the client ([`REGISTRY_PUBLIC_KEY`]). Both the fresh download
//! and any cached copy used for offline/304 fallback must verify before they
//! are parsed or trusted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::compat::{SUPPORTED_FORMATS, is_supported_format, validate_mirrored_contract};
use crate::{CLIENT_VERSION, Error, Result};

pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/nickzltk/barlo/main/models/registry.json";
pub const SUPPORTED_REGISTRY_VERSION: u32 = 1;
pub const SUPPORTED_MODEL_FORMAT: &str = "barlo-safetensors-v1";
pub const SUPPORTED_MODEL_FORMAT_V2: &str = "barlo-safetensors-v2";
pub const MAX_MODEL_JSON_BYTES: u64 = 2 * 1024 * 1024;
/// Minisign Ed25519 public key embedded in the binary as the registry trust
/// root (`models/registry.json.pub` in the barlo repo).
pub const REGISTRY_PUBLIC_KEY: &str = "RWTaRyUzXhPtzo10xwI4rVLjFG6iaodlQCLgchyuT4fXRDUa7OVNB6X7";

pub(crate) const HF_BASE_URL: &str = "https://huggingface.co";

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
    /// Optional attribution/provenance metadata for third-party models.
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub author_url: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub attribution: String,
    /// Canonical mirrored compatibility contract object (`contract` block).
    #[serde(default)]
    pub contract: Option<Value>,
    // Registry v1.1 client fields (backwards compatible).
    #[serde(default)]
    pub safetensors_file: Option<String>,
    #[serde(default)]
    pub safetensors_sha256: Option<String>,
    #[serde(default)]
    pub safetensors_bytes: Option<u64>,
    #[serde(default)]
    pub model_json_file: Option<String>,
    #[serde(default)]
    pub model_json_sha256: Option<String>,
    #[serde(default)]
    pub model_json_bytes: Option<u64>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    // Optional mirrored compatibility contract (new-style entries).
    #[serde(default)]
    pub arch: Option<Value>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub obs_schema: Option<String>,
    #[serde(default)]
    pub action_schema: Option<String>,
    #[serde(default)]
    pub env_schema: Option<String>,
    #[serde(default)]
    pub sim_commit: Option<String>,
    #[serde(default)]
    pub state: Option<Value>,
    #[serde(default)]
    pub required_features: Option<Vec<String>>,
    #[serde(default)]
    pub optional_features: Option<Vec<String>>,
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

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_safe_revision(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('?')
        || path.contains('#')
    {
        return false;
    }
    path.split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    })
}

fn is_safe_hf_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let Some(owner) = parts.next() else {
        return false;
    };
    let Some(name) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let valid_part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    valid_part(owner) && valid_part(name)
}

fn has_expected_basename(path: &str, expected: &str) -> bool {
    is_safe_relative_path(path) && path.rsplit('/').next() == Some(expected)
}

impl ModelEntry {
    pub fn repo<'a>(&'a self, default_repo: &'a str) -> &'a str {
        self.hf_repo.as_deref().unwrap_or(default_repo)
    }

    fn artifact_url_with_base(
        &self,
        default_repo: &str,
        base_url: &str,
        file: &str,
    ) -> Option<String> {
        let repo = self.repo(default_repo);
        if !is_safe_hf_repo(repo)
            || !is_safe_revision(&self.revision)
            || !is_safe_relative_path(file)
        {
            return None;
        }
        Some(format!(
            "{base_url}/{repo}/resolve/{}/{file}",
            self.revision
        ))
    }

    pub fn safetensors_url(&self, default_repo: &str) -> Option<String> {
        self.safetensors_url_with_base(default_repo, HF_BASE_URL)
    }

    pub(crate) fn safetensors_url_with_base(
        &self,
        default_repo: &str,
        base_url: &str,
    ) -> Option<String> {
        let file = self.safetensors_file.as_deref()?;
        if !has_expected_basename(file, "model.safetensors") {
            return None;
        }
        self.artifact_url_with_base(default_repo, base_url, file)
    }

    pub fn model_json_url(&self, default_repo: &str) -> Option<String> {
        self.model_json_url_with_base(default_repo, HF_BASE_URL)
    }

    pub(crate) fn model_json_url_with_base(
        &self,
        default_repo: &str,
        base_url: &str,
    ) -> Option<String> {
        let file = self.model_json_file.as_deref()?;
        if !has_expected_basename(file, "model.json") {
            return None;
        }
        self.artifact_url_with_base(default_repo, base_url, file)
    }

    pub fn card_url(&self, _default_repo: &str) -> Option<String> {
        if !self.source_url.is_empty() {
            return Some(self.source_url.clone());
        }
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
        if self.model_json_file.is_none()
            || self.model_json_sha256.is_none()
            || self.model_json_bytes.is_none()
            || self.format.is_none()
            || self.min_client_version.is_none()
        {
            return Some(
                "This model's registry entry is missing required v1.1 integrity fields — update the registry or the app."
                    .into(),
            );
        }
        if !is_supported_format(self.format.as_deref().unwrap_or_default()) {
            return Some(format!(
                "This model uses unsupported format {:?}; this app supports {SUPPORTED_FORMATS:?} — update Barlo Client.",
                self.format.as_deref().unwrap_or_default()
            ));
        }
        if let Some(min) = self.min_client_version.as_deref()
            && !version_at_least(CLIENT_VERSION, min)
        {
            return Some(format!(
                "This model needs Barlo Client v{min} or newer (you have v{CLIENT_VERSION}) — update Barlo Client."
            ));
        }
        let nested = match self.contract.as_ref() {
            Some(Value::Object(m)) => Some(m),
            Some(_) => return Some("This model's mirrored contract is not an object.".into()),
            None => None,
        };
        let has_mirrored_contract = nested.is_some()
            || self.arch.is_some()
            || self.runtime.is_some()
            || self.obs_schema.is_some()
            || self.action_schema.is_some()
            || self.env_schema.is_some()
            || self.sim_commit.is_some()
            || self.state.is_some()
            || self.required_features.is_some()
            || self.optional_features.is_some();
        if self.format.as_deref() != Some(SUPPORTED_MODEL_FORMAT) && !has_mirrored_contract {
            return Some(format!(
                "This model uses format {:?} without a mirrored contract block — update Barlo Client.",
                self.format.as_deref().unwrap_or_default()
            ));
        }
        let (arch, runtime, obs_schema, action_schema, env_schema, sim_commit, state) = match nested
        {
            Some(m) => (
                m.get("arch"),
                m.get("runtime").and_then(Value::as_str),
                m.get("obs_schema").and_then(Value::as_str),
                m.get("action_schema").and_then(Value::as_str),
                m.get("env_schema").and_then(Value::as_str),
                m.get("sim_commit").and_then(Value::as_str),
                m.get("state"),
            ),
            None => (
                self.arch.as_ref(),
                self.runtime.as_deref(),
                self.obs_schema.as_deref(),
                self.action_schema.as_deref(),
                self.env_schema.as_deref(),
                self.sim_commit.as_deref(),
                self.state.as_ref(),
            ),
        };
        let feature_list = |key: &str,
                            top: Option<&Vec<String>>|
         -> std::result::Result<Option<Vec<String>>, String> {
            if let Some(m) = nested {
                match m.get(key) {
                    Some(Value::Array(items)) => {
                        let mut out = Vec::with_capacity(items.len());
                        for item in items {
                            let Some(s) = item.as_str() else {
                                return Err(format!("mirrored `{key}` must contain strings"));
                            };
                            out.push(s.to_string());
                        }
                        Ok(Some(out))
                    }
                    Some(_) => Err(format!("mirrored `{key}` must be an array")),
                    None => Ok(None),
                }
            } else {
                Ok(top.cloned())
            }
        };
        let required = match feature_list("required_features", self.required_features.as_ref()) {
            Ok(v) => v,
            Err(e) => return Some(e),
        };
        let optional = match feature_list("optional_features", self.optional_features.as_ref()) {
            Ok(v) => v,
            Err(e) => return Some(e),
        };
        if let Err(e) = validate_mirrored_contract(
            arch,
            runtime,
            obs_schema,
            action_schema,
            env_schema,
            sim_commit,
            state,
            required.as_deref(),
            optional.as_deref(),
        ) {
            return Some(e.to_string());
        }
        if !is_sha256_hex(self.safetensors_sha256.as_deref().unwrap_or_default())
            || self.safetensors_bytes() == Some(0)
        {
            return Some("This model's registry entry has invalid safetensors hash/bytes.".into());
        }
        if !is_sha256_hex(self.model_json_sha256.as_deref().unwrap_or_default())
            || self.model_json_bytes == Some(0)
        {
            return Some("This model's registry entry has invalid model.json hash/bytes.".into());
        }
        if !self
            .safetensors_file
            .as_deref()
            .is_some_and(|f| has_expected_basename(f, "model.safetensors"))
        {
            return Some("This model's registry entry has an invalid safetensors_file.".into());
        }
        if !self
            .model_json_file
            .as_deref()
            .is_some_and(|f| has_expected_basename(f, "model.json"))
        {
            return Some("This model's registry entry has an invalid model_json_file.".into());
        }
        if !is_safe_revision(&self.revision) {
            return Some("This model's registry entry has an invalid revision.".into());
        }
        if let Some(bytes) = self.model_json_bytes
            && bytes > MAX_MODEL_JSON_BYTES
        {
            return Some(format!(
                "This model's model.json is too large ({bytes} bytes; limit {MAX_MODEL_JSON_BYTES})."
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

fn is_safe_http_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && !url
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
}

fn validate_entry(id: &str, entry: &ModelEntry) -> Result<()> {
    for (name, url) in [
        ("author_url", &entry.author_url),
        ("source_url", &entry.source_url),
    ] {
        if !url.is_empty() && !is_safe_http_url(url) {
            return Err(Error::Model(format!("model {id} has an invalid {name}")));
        }
    }
    if !entry.author_url.is_empty() && entry.author.trim().is_empty() {
        return Err(Error::Model(format!(
            "model {id} has author_url without author"
        )));
    }
    if !is_sha256_hex(&entry.sha256) {
        return Err(Error::Model(format!("model {id} has an invalid sha256")));
    }
    if entry.bytes == 0 {
        return Err(Error::Model(format!("model {id} has invalid bytes")));
    }
    if !is_safe_relative_path(&entry.file) {
        return Err(Error::Model(format!("model {id} has an invalid file path")));
    }
    if !is_safe_revision(&entry.revision) {
        return Err(Error::Model(format!("model {id} has an invalid revision")));
    }
    if let Some(sha) = &entry.safetensors_sha256
        && !is_sha256_hex(sha)
    {
        return Err(Error::Model(format!(
            "model {id} has an invalid safetensors_sha256"
        )));
    }
    if let Some(bytes) = entry.safetensors_bytes
        && bytes == 0
    {
        return Err(Error::Model(format!(
            "model {id} has invalid safetensors_bytes"
        )));
    }
    if let Some(file) = &entry.safetensors_file
        && !has_expected_basename(file, "model.safetensors")
    {
        return Err(Error::Model(format!(
            "model {id} has an invalid safetensors_file"
        )));
    }
    if let Some(sha) = &entry.model_json_sha256
        && !is_sha256_hex(sha)
    {
        return Err(Error::Model(format!(
            "model {id} has an invalid model_json_sha256"
        )));
    }
    if let Some(bytes) = entry.model_json_bytes
        && bytes == 0
    {
        return Err(Error::Model(format!(
            "model {id} has invalid model_json_bytes"
        )));
    }
    if let Some(file) = &entry.model_json_file
        && !has_expected_basename(file, "model.json")
    {
        return Err(Error::Model(format!(
            "model {id} has an invalid model_json_file"
        )));
    }
    if let Some(format) = &entry.format
        && format.is_empty()
    {
        return Err(Error::Model(format!("model {id} has an empty format")));
    }
    if let Some(min) = &entry.min_client_version
        && min.trim().is_empty()
    {
        return Err(Error::Model(format!(
            "model {id} has an empty min_client_version"
        )));
    }
    Ok(())
}

pub fn parse_registry(text: &str) -> Result<Registry> {
    let value: Value = serde_json::from_str(text)?;
    let version_u64 = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| Error::Model("registry.json has no integer version".into()))?;
    let version = u32::try_from(version_u64)
        .map_err(|_| Error::Model(format!("registry version {version_u64} is unsupported")))?;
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
    if !is_safe_hf_repo(&registry.hf_repo) {
        return Err(Error::Model("registry has an invalid hf_repo".into()));
    }
    for (id, entry) in &registry.models {
        validate_entry(id, entry)?;
        if let Some(repo) = &entry.hf_repo
            && !is_safe_hf_repo(repo)
        {
            return Err(Error::Model(format!("model {id} has an invalid hf_repo")));
        }
    }
    Ok(registry)
}

/// Verify a Minisign signature document over the raw registry bytes. Only
/// pre-hashed Ed25519 Minisign signatures are accepted (the format produced by
/// `models/registry.json.minisig`); legacy/other algorithms are rejected.
pub fn verify_registry_signature(
    registry_bytes: &[u8],
    signature_text: &str,
    public_key_b64: &str,
) -> Result<()> {
    let public_key = PublicKey::from_base64(public_key_b64.trim())
        .map_err(|e| Error::Model(format!("invalid registry public key: {e}")))?;
    let signature = Signature::decode(signature_text)
        .map_err(|e| Error::Model(format!("invalid registry signature file: {e}")))?;
    public_key
        .verify(registry_bytes, &signature, false)
        .map_err(|e| Error::Model(format!("registry signature verification failed: {e}")))?;
    Ok(())
}

pub fn registry_cache_paths(app_data_dir: &Path) -> (PathBuf, PathBuf) {
    (
        app_data_dir.join("registry.json"),
        app_data_dir.join("registry.etag"),
    )
}

pub fn registry_signature_cache_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("registry.json.minisig")
}

enum FetchOutcome {
    NotModified,
    Ok { text: String, etag: Option<String> },
}

enum FetchError {
    HttpStatus(u16),
    Transport(String),
    Body(String),
}

impl FetchError {
    fn describe(&self) -> String {
        match self {
            FetchError::HttpStatus(code) => format!("HTTP {code}"),
            FetchError::Transport(e) => e.clone(),
            FetchError::Body(e) => format!("reading body: {e}"),
        }
    }
}

fn http_get_text(
    agent: &ureq::Agent,
    url: &str,
    etag: Option<&str>,
) -> std::result::Result<FetchOutcome, FetchError> {
    let mut req = agent.get(url);
    if let Some(etag) = etag {
        req = req.set("If-None-Match", etag.trim());
    }
    match req.call() {
        Ok(resp) => {
            if resp.status() == 304 {
                return Ok(FetchOutcome::NotModified);
            }
            let new_etag = resp.header("ETag").map(str::to_string);
            let text = resp
                .into_string()
                .map_err(|e| FetchError::Body(e.to_string()))?;
            Ok(FetchOutcome::Ok {
                text,
                etag: new_etag,
            })
        }
        Err(ureq::Error::Status(304, _)) => Ok(FetchOutcome::NotModified),
        Err(ureq::Error::Status(code, _)) => Err(FetchError::HttpStatus(code)),
        Err(e) => Err(FetchError::Transport(e.to_string())),
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn verify_and_parse_registry(
    text: &str,
    signature_text: &str,
    public_key_b64: &str,
) -> Result<Registry> {
    verify_registry_signature(text.as_bytes(), signature_text, public_key_b64)?;
    parse_registry(text)
}

/// Fetch the registry over HTTPS with ETag caching and an offline fallback to
/// the last good copy. Both the freshly fetched copy and any cached fallback
/// must pass signature verification against the embedded key before parsing.
/// Never panics on network failure.
pub fn fetch_registry(url: &str, app_data_dir: &Path, timeout: Duration) -> Result<RegistryFetch> {
    fetch_registry_with_key(url, app_data_dir, timeout, REGISTRY_PUBLIC_KEY)
}

/// Same as [`fetch_registry`], with an explicit public key (used by tests and
/// key-rotation tooling).
pub fn fetch_registry_with_key(
    url: &str,
    app_data_dir: &Path,
    timeout: Duration,
    public_key_b64: &str,
) -> Result<RegistryFetch> {
    let (cache, etag_path) = registry_cache_paths(app_data_dir);
    let sig_cache = registry_signature_cache_path(app_data_dir);

    // Offline/304 cache is only usable while its signature verifies again.
    let cached_registry = match (
        std::fs::read_to_string(&cache),
        std::fs::read_to_string(&sig_cache),
    ) {
        (Ok(text), Ok(signature_text)) => {
            verify_and_parse_registry(&text, &signature_text, public_key_b64).ok()
        }
        _ => None,
    };
    let etag = std::fs::read_to_string(&etag_path).ok();
    let signature_url = format!("{url}.minisig");

    let agent = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(&format!("barlo-client/{CLIENT_VERSION}"))
        .build();

    match http_get_text(&agent, url, etag.as_deref()) {
        Ok(FetchOutcome::NotModified) => match cached_registry {
            Some(registry) => Ok(RegistryFetch {
                registry,
                from_cache: true,
                offline: false,
            }),
            None => Err(Error::Network(
                "registry returned 304 but no validly signed cached copy exists".into(),
            )),
        },
        Ok(FetchOutcome::Ok {
            text,
            etag: new_etag,
        }) => {
            let signature_text = match http_get_text(&agent, &signature_url, None) {
                Ok(FetchOutcome::Ok { text, .. }) => text,
                Ok(FetchOutcome::NotModified) => {
                    return Err(Error::Model(
                        "registry signature request returned 304 unexpectedly".into(),
                    ));
                }
                Err(FetchError::HttpStatus(code)) => {
                    return Err(Error::Model(format!(
                        "registry signature is missing (HTTP {code} from {signature_url})"
                    )));
                }
                Err(FetchError::Body(e)) => {
                    return Err(Error::Network(format!(
                        "reading registry signature {signature_url}: {e}"
                    )));
                }
                Err(err) => {
                    // Transport failure on the signature: use a verified cached
                    // copy if available, otherwise fail.
                    return match cached_registry {
                        Some(registry) => Ok(RegistryFetch {
                            registry,
                            from_cache: true,
                            offline: true,
                        }),
                        None => Err(Error::Network(format!(
                            "fetching registry signature {signature_url}: {}",
                            err.describe()
                        ))),
                    };
                }
            };
            // Verify BEFORE parsing or caching: missing/tampered signatures are
            // rejected and never fall back to an older copy.
            let registry = verify_and_parse_registry(&text, &signature_text, public_key_b64)?;
            std::fs::create_dir_all(app_data_dir)?;
            write_atomic(&cache, &text)?;
            write_atomic(&sig_cache, &signature_text)?;
            if let Some(tag) = new_etag {
                let _ = std::fs::write(&etag_path, tag);
            } else {
                let _ = std::fs::remove_file(&etag_path);
            }
            Ok(RegistryFetch {
                registry,
                from_cache: false,
                offline: false,
            })
        }
        Err(err) => match cached_registry {
            Some(registry) => Ok(RegistryFetch {
                registry,
                from_cache: true,
                offline: true,
            }),
            None => Err(Error::Network(format!(
                "fetching registry: {}",
                err.describe()
            ))),
        },
    }
}
