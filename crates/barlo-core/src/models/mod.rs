pub mod download;
pub mod registry;
pub mod selection;
pub mod store;
pub mod updates;

pub use download::{download_verified, verify_sha256_file};
pub use registry::{
    DEFAULT_REGISTRY_URL, MAX_MODEL_JSON_BYTES, ModelEntry, REGISTRY_PUBLIC_KEY, Registry,
    RegistryFetch, SUPPORTED_MODEL_FORMAT, SUPPORTED_MODEL_FORMAT_V2, SUPPORTED_REGISTRY_VERSION,
    fetch_registry, fetch_registry_with_key, parse_registry, registry_cache_paths,
    registry_signature_cache_path, verify_registry_signature, version_at_least,
};
pub use selection::{
    ActivationOutcome, activate_installed_revision, fallback_selection_after_delete,
};
pub use store::{InstalledModel, ModelStore, PruneFailure, PruneOutcome, download_model};
pub use updates::{ModelUpdate, UpdateTracker};
