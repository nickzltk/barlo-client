//! New-model notifications: persist `(model_id -> last seen revision)` and
//! report entries whose revision changed since the last check.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::registry::Registry;
use crate::Result;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelUpdate {
    pub model_id: String,
    pub display_name: String,
    pub previous_revision: String,
    pub revision: String,
    pub headline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct TrackerState {
    #[serde(default)]
    last_seen: BTreeMap<String, String>,
}

pub struct UpdateTracker {
    path: PathBuf,
}

impl UpdateTracker {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            path: app_data_dir.join("seen_revisions.json"),
        }
    }

    fn load(&self) -> TrackerState {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, state: &TrackerState) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    /// Compare the registry against the persisted revisions, persist the new
    /// revisions, and return the entries whose revision changed since the
    /// previous check. On the very first run all models are recorded without
    /// producing notifications (the user just installed the app).
    pub fn check_and_record(&self, registry: &Registry) -> Result<Vec<ModelUpdate>> {
        let mut state = self.load();
        let mut updates = Vec::new();
        for (id, entry) in &registry.models {
            // Never advertise an update the current client cannot run; keep
            // the previous seen revision so the notification can appear after
            // the user updates Barlo Client.
            if entry.unavailable_reason().is_some() {
                continue;
            }
            match state.last_seen.get(id) {
                Some(prev) if prev != &entry.revision => {
                    updates.push(ModelUpdate {
                        model_id: id.clone(),
                        display_name: entry.display_name.clone(),
                        previous_revision: prev.clone(),
                        revision: entry.revision.clone(),
                        headline: entry.headline.clone(),
                        card_url: entry.card_url(&registry.hf_repo),
                    });
                }
                _ => {}
            }
            state.last_seen.insert(id.clone(), entry.revision.clone());
        }
        self.save(&state)?;
        Ok(updates)
    }

    /// Mark a specific revision as acknowledged (e.g. after a user clicks
    /// Later, so the toast doesn't repeat forever).
    pub fn mark_seen(&self, model_id: &str, revision: &str) -> Result<()> {
        let mut state = self.load();
        state
            .last_seen
            .insert(model_id.to_string(), revision.to_string());
        self.save(&state)
    }

    /// Read-only diff used to compute toasts without recording first-run
    /// baseline changes.
    pub fn pending_updates(&self, registry: &Registry) -> Vec<ModelUpdate> {
        let state = self.load();
        registry
            .models
            .iter()
            .filter(|(_, entry)| entry.unavailable_reason().is_none())
            .filter_map(|(id, entry)| {
                state.last_seen.get(id).and_then(|prev| {
                    if prev != &entry.revision {
                        Some(ModelUpdate {
                            model_id: id.clone(),
                            display_name: entry.display_name.clone(),
                            previous_revision: prev.clone(),
                            revision: entry.revision.clone(),
                            headline: entry.headline.clone(),
                            card_url: entry.card_url(&registry.hf_repo),
                        })
                    } else {
                        None
                    }
                })
            })
            .collect()
    }

    pub fn last_seen(&self, model_id: &str) -> Option<String> {
        self.load().last_seen.get(model_id).cloned()
    }
}
