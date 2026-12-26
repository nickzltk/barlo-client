//! Reading and polling the companion mod's state file.
//!
//! Wrapper format written by the mod:
//! `{"seq": N, "ts": unix_ms, "profile": "1", "game_version": "1.0.1o",
//!   "state": <az_state>}`.
//! For compatibility a raw `az_state` object (upstream AnteZero dump) is also
//! accepted.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::inference::{PolicyInput, live_config, observation_from_dump_with_config};
use crate::{Error, Result};

pub const MAX_STATE_BYTES: u64 = 8 * 1024 * 1024;
// Older filesystem timestamps can be far in the future; this threshold is for
// "stale" UI hints, not validation. Use 10 seconds of wall clock as the plan's
// "state file stale" error state.
pub const STALE_AFTER_MS: u64 = 10_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateEnvelope {
    pub seq: u64,
    pub ts: u64,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub mod_version: Option<String>,
    #[serde(default)]
    pub action_protocol: Option<u32>,
    #[serde(default)]
    pub mod_sig: Option<String>,
    /// Set by the companion mod for non-decision control screens
    /// (`win_screen`, `game_over`); no model observation is built for these.
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub control: Option<Value>,
    pub state: Value,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum WatchEvent {
    /// No state file yet (game closed or mod not installed).
    Missing,
    /// The mod is mid-write (lock file present); skip this poll.
    Locked,
    /// File exists but is unchanged since the last poll.
    Unchanged,
    /// A new, parsed state and its policy inputs.
    New {
        envelope: StateEnvelope,
        input: Option<PolicyInput>,
        stale: bool,
    },
    /// Corrupt/truncated or unreadable dump; the watcher retries a few polls
    /// before reporting `Missing`.
    Error(String),
}

impl StateEnvelope {
    /// Display-only hint from the raw dump: the tarot/planet card The Fool
    /// would create (not part of the model observation).
    pub fn last_tarot_planet(&self) -> Option<String> {
        let raw = self
            .state
            .get("last_tarot_planet")
            .or_else(|| {
                self.state
                    .get("history")
                    .and_then(|h| h.get("last_tarot_planet"))
            })
            .and_then(Value::as_str)?;
        if raw.is_empty() || raw == "nil" {
            return None;
        }
        Some(crate::inference::decoder::pretty_key(raw))
    }
}

pub fn is_supported_version(version: Option<&str>) -> bool {
    match version {
        None => true,
        Some(v) => {
            let v = v.trim();
            v.is_empty() || v == "1.0.1o" || v.starts_with("1.0.1o")
        }
    }
}

/// Parse the bytes of a state file into an envelope + optional policy inputs
/// (control screens such as the win screen/game over have no observation).
pub fn parse_state_bytes(bytes: &[u8]) -> Result<(StateEnvelope, Option<PolicyInput>)> {
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(Error::StateFile(format!(
            "state file is {} bytes (limit {MAX_STATE_BYTES})",
            bytes.len()
        )));
    }
    let value: Value = serde_json::from_slice(bytes)?;
    let obj = value
        .as_object()
        .ok_or_else(|| Error::StateFile("state file must be a JSON object".into()))?;
    let is_wrapper = obj.contains_key("seq")
        && (obj.get("state").is_some_and(|s| s.is_object())
            || obj.get("screen").is_some_and(|s| s.is_string()));
    let envelope = if is_wrapper {
        let seq = obj
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| Error::StateFile("wrapper seq must be an unsigned integer".into()))?;
        let ts = obj.get("ts").and_then(Value::as_u64).unwrap_or(0);
        let profile = obj.get("profile").and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        let game_version = obj
            .get("game_version")
            .and_then(Value::as_str)
            .map(str::to_string);
        let state = obj.get("state").cloned().unwrap_or(Value::Null);
        let screen = obj
            .get("screen")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let control = obj.get("control").cloned();
        StateEnvelope {
            seq,
            ts,
            profile,
            game_version,
            mod_version: obj
                .get("mod_version")
                .and_then(Value::as_str)
                .map(str::to_string),
            action_protocol: obj
                .get("action_protocol")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            mod_sig: obj
                .get("mod_sig")
                .and_then(Value::as_str)
                .map(str::to_string),
            screen,
            control,
            state,
        }
    } else {
        // Raw az_state dump. Try to read a version from G.GAME.version or az.
        let game_version = obj
            .get("game_version")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                obj.get("az")
                    .and_then(|az| az.get("game_version"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        StateEnvelope {
            seq: 0,
            ts: 0,
            profile: obj.get("profile").and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            }),
            game_version,
            mod_version: obj
                .get("mod_version")
                .and_then(Value::as_str)
                .map(str::to_string),
            action_protocol: obj
                .get("action_protocol")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            mod_sig: obj
                .get("mod_sig")
                .and_then(Value::as_str)
                .map(str::to_string),
            screen: None,
            control: None,
            state: value,
        }
    };
    let input = if envelope.screen.is_some() {
        None
    } else {
        Some(observation_from_dump_with_config(
            &envelope.state,
            live_config(),
        )?)
    };
    Ok((envelope, input))
}

/// Read and validate a state file, skipping locked files. `None` when the file
/// or its lock is absent.
pub fn read_state_file(state_path: &Path) -> Result<Option<(StateEnvelope, Option<PolicyInput>)>> {
    let lock = state_path.with_extension("lock");
    if lock.exists() {
        return Ok(None);
    }
    if !state_path.is_file() {
        return Ok(None);
    }
    let meta = std::fs::metadata(state_path)?;
    if meta.len() > MAX_STATE_BYTES {
        return Err(Error::StateFile(format!(
            "state file is {} bytes (limit {MAX_STATE_BYTES})",
            meta.len()
        )));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(state_path)?.read_to_end(&mut bytes)?;
    let (env, input) = parse_state_bytes(&bytes)?;
    Ok(Some((env, input)))
}

/// Stateful poller with `seq` tracking and bounded retry on corrupt files.
pub struct StateWatcher {
    state_path: PathBuf,
    last_sig: Option<u64>,
    last_seq: Option<u64>,
    consecutive_errors: u32,
    max_errors: u32,
}

impl StateWatcher {
    pub fn new(state_path: impl Into<PathBuf>) -> Self {
        Self {
            state_path: state_path.into(),
            last_sig: None,
            last_seq: None,
            consecutive_errors: 0,
            max_errors: 3,
        }
    }

    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    pub fn reset(&mut self) {
        self.last_sig = None;
        self.last_seq = None;
        self.consecutive_errors = 0;
    }

    pub fn poll(&mut self) -> WatchEvent {
        self.poll_at(std::time::SystemTime::now())
    }

    pub fn poll_at(&mut self, now: std::time::SystemTime) -> WatchEvent {
        let lock = self.state_path.with_extension("lock");
        if lock.exists() {
            return WatchEvent::Locked;
        }
        if !self.state_path.is_file() {
            // Forget the previous file signature so a recreated state file with
            // identical bytes (e.g. same game state after a mod reinstall) is
            // still delivered as a fresh `New` event.
            self.reset();
            return WatchEvent::Missing;
        }
        let bytes = match std::fs::read(&self.state_path) {
            Ok(b) => b,
            Err(e) => return self.error(format!("reading state file: {e}")),
        };
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let sig = hasher.finish();
        if self.last_sig == Some(sig) {
            return WatchEvent::Unchanged;
        }
        match parse_state_bytes(&bytes) {
            Ok((envelope, input)) => {
                if let Some(prev) = self.last_seq
                    && envelope.seq != 0
                    && envelope.seq < prev
                {
                    // Game restarted and reset the sequence counter.
                }
                self.consecutive_errors = 0;
                self.last_sig = Some(sig);
                self.last_seq = Some(envelope.seq);
                let stale = is_stale(&envelope, now);
                WatchEvent::New {
                    envelope,
                    input,
                    stale,
                }
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    fn error(&mut self, msg: String) -> WatchEvent {
        self.consecutive_errors += 1;
        if self.consecutive_errors > self.max_errors {
            self.reset();
            WatchEvent::Missing
        } else {
            WatchEvent::Error(msg)
        }
    }
}

pub fn is_stale(envelope: &StateEnvelope, now: std::time::SystemTime) -> bool {
    if envelope.ts == 0 {
        return false;
    }
    let now_ms = now
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    now_ms.saturating_sub(envelope.ts) > STALE_AFTER_MS
}
