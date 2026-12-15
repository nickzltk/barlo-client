pub mod download;
pub mod registry;
pub mod store;
pub mod updates;

pub use download::{download_verified, verify_sha256_file};
pub use registry::{
    DEFAULT_REGISTRY_URL, ModelEntry, Registry, RegistryFetch, SUPPORTED_REGISTRY_VERSION,
    fetch_registry, parse_registry, version_at_least,
};
pub use store::{InstalledModel, ModelStore, download_model};
pub use updates::{ModelUpdate, UpdateTracker};
