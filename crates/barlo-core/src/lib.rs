//! Core library for the Barlo desktop client.
//!
//! The client is deliberately split so the core can be tested without a GUI:
//!
//! * [`autoplay`] — action planning/validation and the companion-mod action protocol.
//! * [`game`] — locating Balatro, installing the read-only companion mod, and
//!   reading/validating the state file it writes.
//! * [`inference`] — turning a state dump into AnteZero's 8,282-float
//!   observation and running Barlo's policy locally with `candle`.
//! * [`models`] — the public model registry, checksum-verified downloads and
//!   per-revision local storage.
//! * [`logging`] — small rotating file logger.

pub mod autoplay;
pub mod compat;
pub mod game;
pub mod inference;
pub mod logging;
pub mod models;

/// The client version reported to the model registry's `min_client_version`
/// check and displayed in the UI.
pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The Balatro version the embedded simulator is trained/verified against.
pub const SUPPORTED_GAME_VERSION: &str = "1.0.1o";

/// Shared error type for the core library.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("state dump error: {0}")]
    Dump(#[from] sim::dump::DumpError),
    #[error("simulator error: {0}")]
    Sim(String),
    #[error("inference error: {0}")]
    Inference(String),
    #[error("model error: {0}")]
    Model(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("state file error: {0}")]
    StateFile(String),
    #[error("mod install error: {0}")]
    ModInstall(String),
}
