//! Selection rules for installed model revisions.

use super::registry::Registry;
use super::store::{InstalledModel, ModelStore};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivationOutcome {
    /// Whether the model revision is selected after this call.
    pub selected: bool,
    /// Whether the selection actually changed.
    pub changed: bool,
    /// Revision selected before this call, if it was the same model.
    pub previous_revision: Option<String>,
}

/// Apply an installed revision to the persisted selection.
///
/// The new revision is selected when the model is already selected or when
/// nothing was selected. A different selected model is left untouched.
pub fn activate_installed_revision(
    selected_model: &mut Option<String>,
    selected_revision: &mut Option<String>,
    installed: &InstalledModel,
) -> ActivationOutcome {
    let previous_revision = if selected_model.as_deref() == Some(installed.model_id.as_str()) {
        selected_revision.clone()
    } else {
        None
    };
    let should_select = match selected_model.as_deref() {
        None => true,
        Some(id) => id == installed.model_id,
    };
    if !should_select {
        return ActivationOutcome {
            selected: false,
            changed: false,
            previous_revision: None,
        };
    }
    let already_selected = selected_model.as_deref() == Some(installed.model_id.as_str())
        && selected_revision.as_deref() == Some(installed.revision.as_str());
    *selected_model = Some(installed.model_id.clone());
    *selected_revision = Some(installed.revision.clone());
    ActivationOutcome {
        selected: true,
        changed: !already_selected,
        previous_revision,
    }
}

/// Pick the next selection after deleting the selected revision: prefer
/// another installed revision of the same model, then a revision matching the
/// registry's current revision, then the most recently installed revision.
pub fn fallback_selection_after_delete(
    store: &ModelStore,
    registry: Option<&Registry>,
    deleted_model_id: &str,
) -> Option<InstalledModel> {
    let installed = store.list_installed().ok()?;
    if installed.is_empty() {
        return None;
    }
    let newest = |mut items: Vec<&InstalledModel>| -> Option<InstalledModel> {
        items.sort_by(|a, b| {
            b.installed_at
                .cmp(&a.installed_at)
                .then_with(|| a.model_id.cmp(&b.model_id))
                .then_with(|| a.revision.cmp(&b.revision))
        });
        items.into_iter().next().cloned()
    };
    let same_model: Vec<&InstalledModel> = installed
        .iter()
        .filter(|m| m.model_id == deleted_model_id)
        .collect();
    if let Some(m) = newest(same_model) {
        return Some(m);
    }
    if let Some(reg) = registry {
        let registry_matches: Vec<&InstalledModel> = installed
            .iter()
            .filter(|m| {
                reg.models
                    .get(&m.model_id)
                    .is_some_and(|e| e.revision == m.revision)
            })
            .collect();
        if let Some(m) = newest(registry_matches) {
            return Some(m);
        }
    }
    newest(installed.iter().collect())
}
