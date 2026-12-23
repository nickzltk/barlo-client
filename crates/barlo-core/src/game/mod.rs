pub mod backup;
pub mod install;
pub mod paths;
pub mod proton;
pub mod steam_launch;
pub mod watcher;

pub use paths::{GamePaths, Platform, detect_paths};
pub use watcher::{
    MAX_STATE_BYTES, StateEnvelope, StateWatcher, WatchEvent, is_supported_version,
    parse_state_bytes, read_state_file,
};
