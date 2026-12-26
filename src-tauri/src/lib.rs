//! Barlo Client — Tauri 2 desktop shell over `barlo-core`.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use barlo_core::autoplay::{
    ACTION_PROTOCOL_VERSION, ActionAck, ActionCommand, ExpectedState, PlayAction, ReorderMemory,
    cash_out_move, mod_supports_actions, plan_recommendation,
};
use barlo_core::game::install::{
    CleanupReport, InstallReport, LOVELY_VERSION, MOD_VERSION, ModHealth,
    apply_lovely_console_setting, bundled_mod_hash, cleanup_all as cleanup_installation,
    helper_setup_check, install_mod_version, load_manifest, managed_files as list_managed_files,
    mod_files_for, mod_health, mod_version_supports_actions, save_steam_launch_options,
    set_ai_runs_count as set_mod_ai_runs_count, set_mod_actions_allowed, uninstall_mod,
    write_mod_config,
};
use barlo_core::game::paths::{STEAM_APP_ID, macos_lovely_script, steam_userdata_configs_for_game};
use barlo_core::game::steam_launch::{
    balatro_process_running, disable_console_matches, steam_process_running,
};
use barlo_core::game::{
    GamePaths, Platform, StateWatcher, WatchEvent, detect_paths, is_supported_version,
};
use barlo_core::inference::engine::validate_input;
use barlo_core::inference::{
    CandleEngine, EntityInput, PolicyInput, Recommendation, StateSummary,
    apply_identifiable_face_down_jokers, decision_fingerprint, decode_state,
};
use barlo_core::logging::FileLogger;
use barlo_core::models::{
    DEFAULT_REGISTRY_URL, InstalledModel, ModelStore, ModelUpdate, Registry, UpdateTracker,
    activate_installed_revision, download_model, fallback_selection_after_delete, fetch_registry,
};
use barlo_core::{CLIENT_VERSION, SUPPORTED_GAME_VERSION};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

const APP_IDENTIFIER: &str = "com.nickzltk.barlo-client";

fn default_auto_delay_ms() -> u64 {
    1200
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    game_dir: Option<String>,
    #[serde(default)]
    selected_model: Option<String>,
    #[serde(default)]
    selected_revision: Option<String>,
    #[serde(default = "default_auto_delay_ms")]
    auto_delay_ms: u64,
    #[serde(default)]
    dev_trace: bool,
    /// Pass `--disable-console` to Balatro so Lovely's debug console stays
    /// hidden. Default on.
    #[serde(default = "default_true")]
    hide_lovely_console: bool,
    /// Explicit uninstall opts out of automatic Client Bridge Mod reinstall.
    #[serde(default)]
    helper_auto_suppressed: bool,
    /// Check GitHub Releases for a newer Barlo Client on startup.
    #[serde(default = "default_true")]
    auto_check_updates: bool,
    /// Version the user pressed "Later" on, so the banner stays hidden.
    #[serde(default)]
    dismissed_update_version: Option<String>,
    /// Auto-play starts a new run on the same deck/stake after game over.
    #[serde(default)]
    auto_start_new_runs: bool,
    /// Auto-play presses Endless Mode on the win screen.
    #[serde(default)]
    auto_goes_into_endless: bool,
    /// Whether AI-supported runs count toward the profile. Default off.
    #[serde(default)]
    ai_runs_count: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            game_dir: None,
            selected_model: None,
            selected_revision: None,
            auto_delay_ms: default_auto_delay_ms(),
            dev_trace: false,
            hide_lovely_console: true,
            helper_auto_suppressed: false,
            auto_check_updates: true,
            dismissed_update_version: None,
            auto_start_new_runs: false,
            auto_goes_into_endless: false,
            ai_runs_count: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct AppUpdateInfo {
    version: String,
    current_version: String,
    notes: Option<String>,
    date: Option<String>,
    target: String,
}

#[derive(Clone, Debug, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
struct AppUpdateStatus {
    current_version: String,
    auto_check: bool,
    checking: bool,
    installing: bool,
    available: Option<AppUpdateInfo>,
    dismissed_version: Option<String>,
    installed_version: Option<String>,
    error: Option<String>,
    progress: Option<UpdateProgress>,
    last_checked_ms: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct AppUpdateRuntime {
    checking: bool,
    installing: bool,
    available: Option<AppUpdateInfo>,
    installed_version: Option<String>,
    error: Option<String>,
    progress: Option<UpdateProgress>,
    last_checked_ms: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct HelperSetupRuntime {
    running: bool,
    attempted_key: Option<String>,
    error_kind: Option<String>,
    message: Option<String>,
    error: Option<String>,
    report: Option<InstallReport>,
    restart_needed: bool,
}

#[derive(Clone)]
struct Latest {
    seq: u64,
    ts: u64,
    profile: Option<String>,
    game_version: Option<String>,
    input: Option<PolicyInput>,
    state: serde_json::Value,
    summary: StateSummary,
    stale: bool,
    fingerprint: String,
    decision_fingerprint: String,
    mod_version: Option<String>,
    action_protocol: Option<u32>,
    mod_sig: Option<String>,
    blind_on_deck: Option<String>,
    error: Option<String>,
}

struct CachedEngine {
    key: (String, String, PathBuf),
    engine: Arc<CandleEngine>,
}

struct Inner {
    data_dir: PathBuf,
    log: FileLogger,
    store: ModelStore,
    settings: Mutex<Settings>,
    paths: Mutex<Option<GamePaths>>,
    latest: Mutex<Option<Latest>>,
    watch_status: Mutex<String>,
    watch_error: Mutex<Option<String>>,
    registry: Mutex<Option<Registry>>,
    registry_offline: Mutex<bool>,
    registry_error: Mutex<Option<String>>,
    pending_updates: Mutex<Vec<ModelUpdate>>,
    engine: Mutex<Option<CachedEngine>>,
    downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    autoplay: Mutex<AutoplayController>,
    recommend_memory: Mutex<ReorderMemory>,
    trace: Mutex<Option<PathBuf>>,
    shutdown: AtomicBool,
    lovely_console_apply_pending: AtomicBool,
    helper_setup: Mutex<HelperSetupRuntime>,
    app_update: Mutex<AppUpdateRuntime>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum PlayMode {
    #[default]
    Ask,
    Play,
}

#[derive(Clone, Debug)]
struct InFlight {
    id: u64,
    expected_fingerprint: String,
    sent_ms: u64,
    label: String,
    context: String,
    ack_received: bool,
    post_state_seen: bool,
}

#[derive(Clone, Debug, Serialize)]
struct HistoryEntry {
    label: String,
    context: String,
}

struct AutoplayController {
    mode: PlayMode,
    /// Auto switch is armed (does not start playing by itself).
    auto: bool,
    /// Auto-play loop is actively playing moves.
    auto_running: bool,
    status: String,
    message: Option<String>,
    in_flight: Option<InFlight>,
    last_action: Option<String>,
    last_error: Option<String>,
    action_count: u64,
    next_id: u64,
    auto_delay_ms: u64,
    next_auto_at: Option<u64>,
    history: Vec<HistoryEntry>,
    reorder_memory: ReorderMemory,
    start_new_runs: bool,
    goes_into_endless: bool,
}

impl Default for AutoplayController {
    fn default() -> Self {
        Self {
            mode: PlayMode::Ask,
            auto: false,
            auto_running: false,
            status: "idle".into(),
            message: None,
            in_flight: None,
            last_action: None,
            last_error: None,
            action_count: 0,
            next_id: 1,
            auto_delay_ms: default_auto_delay_ms(),
            next_auto_at: None,
            history: Vec::new(),
            reorder_memory: ReorderMemory::default(),
            start_new_runs: false,
            goes_into_endless: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct AutoplayStatus {
    mode: PlayMode,
    auto: bool,
    auto_running: bool,
    status: String,
    message: Option<String>,
    busy: bool,
    in_flight: bool,
    can_act: bool,
    last_action: Option<String>,
    last_error: Option<String>,
    action_count: u64,
    auto_delay_ms: u64,
    start_new_runs: bool,
    goes_into_endless: bool,
    history: Vec<HistoryEntry>,
}

#[derive(Clone, Debug, Serialize)]
struct TraceStatus {
    enabled: bool,
    path: Option<String>,
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Inner>,
}

fn app_data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| dirs_fallback())
}

fn default_app_data_dir() -> PathBuf {
    dirs_fallback()
}

fn dirs_fallback() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_IDENTIFIER)
}

impl Inner {
    fn new(data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let log = FileLogger::new(&data_dir).map_err(|e| e.to_string())?;
        let settings_path = data_dir.join("settings.json");
        let settings: Settings = std::fs::read_to_string(&settings_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let paths = match settings.game_dir.as_deref() {
            Some(p) if !p.is_empty() => detect_paths(Some(std::path::Path::new(p))),
            _ => detect_paths(None),
        };
        barlo_core::models::migrate_legacy_nested_root(&data_dir);
        let store = ModelStore::new(&data_dir);
        let trace = if settings.dev_trace {
            new_trace_path(&data_dir).ok()
        } else {
            None
        };
        let autoplay = AutoplayController {
            auto_delay_ms: settings.auto_delay_ms,
            start_new_runs: settings.auto_start_new_runs,
            goes_into_endless: settings.auto_goes_into_endless,
            ..AutoplayController::default()
        };
        let inner = Self {
            data_dir,
            log,
            store,
            settings: Mutex::new(settings),
            paths: Mutex::new(paths),
            latest: Mutex::new(None),
            watch_status: Mutex::new("waiting".into()),
            watch_error: Mutex::new(None),
            registry: Mutex::new(None),
            registry_offline: Mutex::new(false),
            registry_error: Mutex::new(None),
            pending_updates: Mutex::new(Vec::new()),
            engine: Mutex::new(None),
            downloads: Mutex::new(HashMap::new()),
            autoplay: Mutex::new(autoplay),
            recommend_memory: Mutex::new(ReorderMemory::default()),
            trace: Mutex::new(trace),
            shutdown: AtomicBool::new(false),
            lovely_console_apply_pending: AtomicBool::new(false),
            helper_setup: Mutex::new(HelperSetupRuntime::default()),
            app_update: Mutex::new(AppUpdateRuntime::default()),
        };
        if let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) {
            cleanup_autoplay_files(&paths);
        }
        Ok(inner)
    }

    fn save_settings(&self) -> Result<(), String> {
        let settings = self
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?
            .clone();
        std::fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        let tmp = self.data_dir.join("settings.json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.data_dir.join("settings.json")).map_err(|e| e.to_string())
    }

    fn hide_lovely_console(&self) -> bool {
        self.settings
            .lock()
            .ok()
            .map(|s| s.hide_lovely_console)
            .unwrap_or(true)
    }
}

fn helper_setup_key(paths: &GamePaths) -> String {
    format!(
        "{}|{}|{}",
        paths.game_dir.display(),
        MOD_VERSION,
        LOVELY_VERSION
    )
}

fn classify_helper_setup_error(error: &str, conflict_files: &[PathBuf]) -> (&'static str, String) {
    if !conflict_files.is_empty()
        || error.contains("refusing to overwrite existing non-Lovely file")
    {
        let paths = if conflict_files.is_empty() {
            "an existing file".to_string()
        } else {
            conflict_files
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return (
            "conflict",
            format!(
                "Barlo can't add the Client Bridge Mod because the file {paths} is already there and isn't Lovely. Rename or remove it, then retry."
            ),
        );
    }
    let lower = error.to_ascii_lowercase();
    if error.contains("network error")
        || lower.contains("download")
        || lower.contains("http status")
        || lower.contains("connection")
        || lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("offline")
    {
        return (
            "offline",
            "Couldn't download the Lovely loader. Check your internet connection, then retry."
                .to_string(),
        );
    }
    if error.contains("I/O error")
        || lower.contains("permission denied")
        || lower.contains("access is denied")
        || lower.contains("being used by another process")
        || lower.contains("sharing violation")
        || lower.contains("os error 5")
        || lower.contains("os error 32")
    {
        return (
            "io_locked",
            "Couldn't write to the Balatro folder. Close Balatro completely, then retry."
                .to_string(),
        );
    }
    (
        "other",
        "Couldn't set up the Client Bridge Mod. Check the details and try again.".to_string(),
    )
}

fn finish_helper_setup(
    inner: &Arc<Inner>,
    result: Result<InstallReport, String>,
) -> Result<InstallReport, String> {
    let conflict_files = inner
        .paths
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .map(|paths| helper_setup_check(&paths, &inner.data_dir).conflict_files)
        .unwrap_or_default();
    let (outcome, log_level, log_message) = {
        let mut rt = match inner.helper_setup.lock() {
            Ok(guard) => guard,
            Err(_) => return Err("setup lock poisoned".to_string()),
        };
        rt.running = false;
        match result {
            Ok(report) => {
                let log = format!(
                    "Client Bridge Mod v{} ready: {}",
                    report.mod_version, report.mod_hash
                );
                rt.report = Some(report.clone());
                rt.error_kind = None;
                rt.message = None;
                rt.error = None;
                rt.restart_needed = true;
                (Ok(report), "info", log)
            }
            Err(error) => {
                let (kind, message) = classify_helper_setup_error(&error, &conflict_files);
                let log = format!("Client Bridge Mod setup failed ({kind}): {error}");
                rt.report = None;
                rt.error_kind = Some(kind.to_string());
                rt.message = Some(message);
                rt.error = Some(error.clone());
                rt.restart_needed = false;
                (Err(error), "warn", log)
            }
        }
    };
    inner.log.log(log_level, &log_message);
    outcome
}

fn maybe_start_helper_setup(inner: &Arc<Inner>) {
    let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) else {
        return;
    };
    let check = helper_setup_check(&paths, &inner.data_dir);
    if !check.needs_install {
        return;
    }
    let suppressed = inner
        .settings
        .lock()
        .ok()
        .map(|s| s.helper_auto_suppressed)
        .unwrap_or(false);
    if suppressed {
        return;
    }
    let key = helper_setup_key(&paths);
    {
        let Ok(mut rt) = inner.helper_setup.lock() else {
            return;
        };
        if rt.running || rt.attempted_key.as_deref() == Some(key.as_str()) {
            return;
        }
        rt.running = true;
        rt.attempted_key = Some(key);
        rt.error_kind = None;
        rt.message = None;
        rt.error = None;
        rt.report = None;
        rt.restart_needed = false;
    }
    inner.log.log(
        "info",
        &format!(
            "automatic Client Bridge Mod setup starting for {}",
            paths.game_dir.display()
        ),
    );
    let thread_inner = inner.clone();
    std::thread::spawn(move || {
        let result = install_companion_mod_inner(&thread_inner, MOD_VERSION);
        let _ = finish_helper_setup(&thread_inner, result);
        maybe_start_helper_setup(&thread_inner);
    });
}

fn reset_helper_setup_runtime(inner: &Inner) {
    if let Ok(mut rt) = inner.helper_setup.lock() {
        rt.attempted_key = None;
        if !rt.running {
            rt.error_kind = None;
            rt.message = None;
            rt.error = None;
            rt.report = None;
            rt.restart_needed = false;
        }
    }
}

/// Best-effort read of the wrapper's `mod_version` even when the state dump
/// itself is rejected (e.g. challenge runs). This lets the UI know the current
/// mod is loaded without treating a parse error as "old mod still running".
fn state_file_mod_version(paths: &GamePaths) -> Option<String> {
    let bytes = std::fs::read(paths.save_dir.join("barlo_state.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("mod_version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn helper_needs_restart(
    phase: &str,
    game_running: bool,
    state_has_current_mod: bool,
    state_has_old_mod: bool,
    restart_needed: bool,
) -> bool {
    phase == "ready"
        && game_running
        && !state_has_current_mod
        && (restart_needed || state_has_old_mod)
}

fn helper_setup_status(inner: &Inner) -> HelperSetupStatus {
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    let suppressed = inner
        .settings
        .lock()
        .ok()
        .map(|s| s.helper_auto_suppressed)
        .unwrap_or(false);
    let mut runtime = inner
        .helper_setup
        .lock()
        .ok()
        .map(|rt| rt.clone())
        .unwrap_or_default();
    let Some(paths) = paths else {
        return HelperSetupStatus {
            phase: "no_game".into(),
            needs_restart: false,
            auto: !suppressed,
            suppressed,
            error_kind: None,
            message: None,
            error: None,
            report: None,
        };
    };
    let check = helper_setup_check(&paths, &inner.data_dir);
    let phase = if runtime.running {
        "installing"
    } else if !check.needs_install {
        "ready"
    } else if suppressed {
        "suppressed"
    } else if runtime.error_kind.is_some() || runtime.error.is_some() {
        "error"
    } else {
        "idle"
    };
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    let latest_version = latest.as_ref().and_then(|l| l.mod_version.clone());
    let latest_fresh = latest.as_ref().is_some_and(|l| !l.stale);
    let file_version = state_file_mod_version(&paths);
    let state_has_current_mod = latest_version.as_deref() == Some(MOD_VERSION)
        || file_version.as_deref() == Some(MOD_VERSION);
    let state_has_old_mod =
        latest_fresh && latest_version.as_deref().is_some_and(|v| v != MOD_VERSION);
    let game_running = balatro_process_running();
    // Once Balatro is closed (or has reported the current mod), no restart is
    // pending. This also keeps the banner from reappearing on transient state
    // errors such as challenge runs.
    if state_has_current_mod || !game_running {
        runtime.restart_needed = false;
        if let Ok(mut rt) = inner.helper_setup.lock() {
            rt.restart_needed = false;
        }
    }
    let needs_restart = helper_needs_restart(
        phase,
        game_running,
        state_has_current_mod,
        state_has_old_mod,
        runtime.restart_needed,
    );
    HelperSetupStatus {
        phase: phase.into(),
        needs_restart,
        auto: !suppressed,
        suppressed,
        error_kind: runtime.error_kind,
        message: runtime.message,
        error: runtime.error,
        report: runtime.report,
    }
}

fn app_update_status(inner: &Inner) -> AppUpdateStatus {
    let runtime = inner
        .app_update
        .lock()
        .ok()
        .map(|rt| rt.clone())
        .unwrap_or_default();
    let settings = inner
        .settings
        .lock()
        .ok()
        .map(|s| s.clone())
        .unwrap_or_default();
    AppUpdateStatus {
        current_version: CLIENT_VERSION.to_string(),
        auto_check: settings.auto_check_updates,
        checking: runtime.checking,
        installing: runtime.installing,
        available: runtime.available,
        dismissed_version: settings.dismissed_update_version,
        installed_version: runtime.installed_version,
        error: runtime.error,
        progress: runtime.progress,
        last_checked_ms: runtime.last_checked_ms,
    }
}

fn app_update_info(update: &tauri_plugin_updater::Update) -> AppUpdateInfo {
    AppUpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone(),
        date: update.date.map(|d| d.to_string()),
        target: update.target.clone(),
    }
}

async fn check_app_update_inner(
    app: &AppHandle,
    inner: &Arc<Inner>,
    record_error: bool,
) -> AppUpdateStatus {
    let proceed = match inner.app_update.lock() {
        Ok(mut rt) => {
            if rt.checking || rt.installing || rt.installed_version.is_some() {
                false
            } else {
                rt.checking = true;
                rt.error = None;
                true
            }
        }
        Err(_) => false,
    };
    if !proceed {
        return app_update_status(inner);
    }
    let result = async {
        let updater = app
            .updater_builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    let mut rt = match inner.app_update.lock() {
        Ok(guard) => guard,
        Err(_) => return app_update_status(inner),
    };
    rt.checking = false;
    rt.last_checked_ms = Some(now_ms());
    let log = match result {
        Ok(Some(update)) => {
            let info = app_update_info(&update);
            let log = format!(
                "app update available: {} -> {}",
                info.current_version, info.version
            );
            rt.available = Some(info);
            rt.error = None;
            Some(("info", log))
        }
        Ok(None) => {
            rt.available = None;
            rt.error = None;
            Some((
                "info",
                format!("app update check: up to date (v{CLIENT_VERSION})"),
            ))
        }
        Err(error) => {
            if record_error {
                rt.error = Some(error.clone());
            }
            Some(("warn", format!("app update check failed: {error}")))
        }
    };
    drop(rt);
    if let Some((level, message)) = log {
        inner.log.log(level, &message);
    }
    app_update_status(inner)
}

fn read_saved_game_dir(data_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_dir.join("settings.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let raw = value.get("game_dir")?.as_str()?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

/// Headless cleanup used by `barlo-client --uninstall-cleanup`.
pub fn run_uninstall_cleanup() -> Result<CleanupReport, String> {
    let data_dir = default_app_data_dir();
    let paths = read_saved_game_dir(&data_dir)
        .and_then(|p| detect_paths(Some(p.as_path())))
        .or_else(|| detect_paths(None));
    cleanup_installation(paths.as_ref(), &data_dir).map_err(|e| e.to_string())
}

fn cleanup_all_inner(inner: &Arc<Inner>) -> Result<CleanupReport, String> {
    {
        let rt = inner
            .helper_setup
            .lock()
            .map_err(|_| "setup lock poisoned".to_string())?;
        if rt.running {
            return Err(
                "Client Bridge Mod setup is in progress. Wait for it to finish, then try again."
                    .into(),
            );
        }
    }
    if inner
        .downloads
        .lock()
        .map(|d| !d.is_empty())
        .unwrap_or(false)
    {
        return Err(
            "A model download is in progress. Cancel it or wait for it to finish, then try again."
                .into(),
        );
    }
    {
        let update = inner
            .app_update
            .lock()
            .map_err(|_| "update lock poisoned".to_string())?;
        if update.installing {
            return Err(
                "A Barlo Client update is being installed. Wait for it to finish, then try again."
                    .into(),
            );
        }
    }
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    inner.log.log("info", "cleanup_all requested");
    inner.shutdown.store(true, Ordering::Relaxed);
    if let Ok(mut engine) = inner.engine.lock() {
        *engine = None;
    }
    if let Ok(mut trace) = inner.trace.lock() {
        *trace = None;
    }
    if let Ok(mut latest) = inner.latest.lock() {
        *latest = None;
    }
    if let Ok(mut status) = inner.watch_status.lock() {
        *status = "missing".into();
    }
    match cleanup_installation(paths.as_ref(), &inner.data_dir) {
        Ok(report) => {
            // Do not log after deleting the data dir: writing the log would
            // recreate logs/ inside it.
            Ok(report)
        }
        Err(error) => {
            inner.shutdown.store(false, Ordering::Relaxed);
            inner
                .log
                .log("warn", &format!("cleanup_all failed: {error}"));
            Err(error.to_string())
        }
    }
}

fn apply_current_lovely_console_setting(inner: &Inner) -> Result<Vec<String>, String> {
    let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) else {
        return Ok(Vec::new());
    };
    let Some(manifest) = load_manifest(&inner.data_dir).ok().flatten() else {
        return Ok(Vec::new());
    };
    apply_lovely_console_setting(
        &paths,
        &inner.data_dir,
        inner.hide_lovely_console(),
        manifest.steam_launch_options,
    )
    .map_err(|e| e.to_string())
}

fn lovely_console_matches(inner: &Inner) -> Option<bool> {
    let paths = inner.paths.lock().ok().and_then(|p| p.clone())?;
    load_manifest(&inner.data_dir).ok().flatten()?;
    let configs = steam_userdata_configs_for_game(&paths);
    Some(disable_console_matches(
        &configs,
        STEAM_APP_ID,
        inner.hide_lovely_console(),
    ))
}

fn lovely_console_notice_for(matches: bool, steam_running: bool) -> Option<String> {
    if matches || !steam_running {
        return None;
    }
    Some(
        "Steam is running. Close Steam completely and Barlo Client will apply this change automatically."
            .into(),
    )
}

fn lovely_console_notice(inner: &Inner) -> Option<String> {
    let matches = lovely_console_matches(inner)?;
    lovely_console_notice_for(matches, steam_process_running())
}

/// If Steam is running, localconfig.vdf edits are lost when Steam exits.
/// Schedule a background thread to apply the current setting once Steam
/// closes. Returns true when the apply was deferred.
fn defer_lovely_console_until_steam_exits(inner: &Arc<Inner>) -> bool {
    if !steam_process_running() {
        return false;
    }
    if lovely_console_matches(inner) == Some(true) {
        return false;
    }
    if inner
        .lovely_console_apply_pending
        .swap(true, Ordering::SeqCst)
    {
        return true;
    }
    let wait_inner = inner.clone();
    std::thread::spawn(move || {
        // Wait up to 30 minutes for Steam to exit.
        for _ in 0..1800 {
            if !steam_process_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
        wait_inner
            .lovely_console_apply_pending
            .store(false, Ordering::SeqCst);
        if steam_process_running() {
            return;
        }
        match apply_current_lovely_console_setting(&wait_inner) {
            Ok(warnings) => wait_inner.log.log(
                "info",
                &format!(
                    "applied Lovely console setting after Steam exit (warnings: {})",
                    warnings.len()
                ),
            ),
            Err(e) => wait_inner.log.log(
                "warn",
                &format!("could not apply Lovely console setting after Steam exit: {e}"),
            ),
        }
    });
    true
}

fn apply_lovely_console_on_startup(inner: &Arc<Inner>) {
    if defer_lovely_console_until_steam_exits(inner) {
        inner
            .log
            .log("info", "Steam is running; deferred Lovely console setting");
        return;
    }
    match apply_current_lovely_console_setting(inner) {
        Ok(warnings) if warnings.is_empty() => {}
        Ok(warnings) => inner.log.log(
            "warn",
            &format!("Lovely console setting warnings: {}", warnings.join(" | ")),
        ),
        Err(e) => inner.log.log(
            "warn",
            &format!("could not apply Lovely console setting: {e}"),
        ),
    }
}

// ---------------------------------------------------------------------------
// Serialisable views for the UI
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AppInfo {
    version: String,
    supported_game_version: String,
    data_dir: String,
    models_dir: String,
    lovely_version: String,
    bundled_mod_hash: String,
    registry_url: String,
    ai_runs_count: bool,
}

#[derive(Serialize)]
struct StateView {
    status: String,
    error: Option<String>,
    summary: Option<StateSummary>,
    seq: Option<u64>,
    ts: Option<u64>,
    profile: Option<String>,
    game_version: Option<String>,
    version_warning: Option<String>,
    stale: bool,
    fingerprint: Option<String>,
    decision_fingerprint: Option<String>,
    mod_version: Option<String>,
    action_protocol: Option<u32>,
    mod_sig: Option<String>,
    can_act: bool,
}

#[derive(Serialize, Clone)]
struct InstalledRevisionView {
    revision: String,
    path: String,
    bytes: u64,
    sha256: String,
    installed_at: u64,
    selected: bool,
    matches_registry: bool,
}

#[derive(Serialize)]
struct ModelCard {
    id: String,
    display_name: String,
    description: String,
    headline: String,
    revision: String,
    role: String,
    decks: serde_json::Value,
    stakes: Vec<u8>,
    downloadable: bool,
    unavailable_reason: Option<String>,
    installed: bool,
    safetensors_sha256: Option<String>,
    safetensors_bytes: Option<u64>,
    hf_card_url: Option<String>,
    author: String,
    author_url: String,
    benchmarks: Option<serde_json::Value>,
    selected: bool,
    installed_revisions: Vec<InstalledRevisionView>,
}

#[derive(Serialize)]
struct ManagedFileView {
    path: String,
    managed: bool,
}

#[derive(Serialize, Clone)]
struct HelperSetupStatus {
    phase: String,
    needs_restart: bool,
    auto: bool,
    suppressed: bool,
    error_kind: Option<String>,
    message: Option<String>,
    error: Option<String>,
    report: Option<InstallReport>,
}

#[derive(Serialize)]
struct Dashboard {
    paths: Option<GamePaths>,
    mod_health: Option<ModHealth>,
    helper_setup: HelperSetupStatus,
    app_update: AppUpdateStatus,
    managed_files: Vec<ManagedFileView>,
    watch_status: String,
    watch_error: Option<String>,
    models: Vec<ModelCard>,
    selected_model: Option<String>,
    selected_revision: Option<String>,
    pending_updates: Vec<ModelUpdate>,
    registry_offline: bool,
    registry_error: Option<String>,
    has_registry: bool,
    lovely_console_notice: Option<String>,
}

#[derive(Serialize, Clone)]
struct DownloadProgress {
    model_id: String,
    downloaded: u64,
    total: u64,
    phase: String,
}

#[derive(Serialize)]
struct DownloadResult {
    installed: InstalledModel,
    activated: bool,
    previous_revision: Option<String>,
    pruned_revisions: Vec<String>,
    prune_failures: Vec<String>,
}

#[derive(Serialize)]
struct AskResponse {
    ok: bool,
    recommendation: Option<Recommendation>,
    error_kind: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct PathsResponse {
    paths: Option<GamePaths>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn effective_selection(
    store: &ModelStore,
    settings: &Settings,
    registry: Option<&Registry>,
) -> Option<(String, String, String, PathBuf)> {
    let installed = store.list_installed().unwrap_or_default();
    let pick = |model_id: &str, revision: Option<&str>| -> Option<InstalledModel> {
        let mut matches: Vec<InstalledModel> = installed
            .iter()
            .filter(|m| m.model_id == model_id && revision.is_none_or(|r| r == m.revision))
            .cloned()
            .collect();
        matches.sort_by_key(|m| std::cmp::Reverse(m.installed_at));
        matches.into_iter().next()
    };
    if let Some(model_id) = settings.selected_model.as_deref()
        && let Some(m) = pick(model_id, settings.selected_revision.as_deref())
    {
        let display = registry
            .and_then(|r| r.models.get(&m.model_id))
            .map(|e| e.display_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if m.display_name.is_empty() {
                    m.model_id.clone()
                } else {
                    m.display_name.clone()
                }
            });
        return Some((
            m.model_id.clone(),
            m.revision.clone(),
            display,
            m.path.clone(),
        ));
    }
    // Otherwise prefer an installed revision matching the registry's latest.
    if let Some(reg) = registry {
        for (id, entry) in &reg.models {
            if let Some(m) = pick(id, Some(&entry.revision)) {
                return Some((
                    id.clone(),
                    m.revision.clone(),
                    entry.display_name.clone(),
                    m.path.clone(),
                ));
            }
        }
    }
    installed.into_iter().next().map(|m| {
        let display = if m.display_name.is_empty() {
            m.model_id.clone()
        } else {
            m.display_name.clone()
        };
        (
            m.model_id.clone(),
            m.revision.clone(),
            display,
            m.path.clone(),
        )
    })
}

fn state_view(inner: &Inner) -> StateView {
    let status = inner
        .watch_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "error".into());
    let error = inner.watch_error.lock().ok().and_then(|e| e.clone());
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    match latest {
        Some(l) => {
            let version_warning = match l.game_version.as_deref() {
                Some(v) if !is_supported_version(Some(v)) => Some(format!(
                    "Your game reports version {v}; the simulator is verified against {SUPPORTED_GAME_VERSION}. Advice may be off."
                )),
                _ => None,
            };
            StateView {
                status,
                error: l.error.or(error),
                summary: Some(l.summary),
                seq: Some(l.seq),
                ts: Some(l.ts),
                profile: l.profile,
                game_version: l.game_version,
                version_warning,
                stale: l.stale,
                fingerprint: Some(l.fingerprint),
                decision_fingerprint: Some(l.decision_fingerprint),
                can_act: mod_supports_actions(l.mod_version.as_deref(), l.action_protocol)
                    && l.mod_sig.is_some(),
                mod_version: l.mod_version,
                action_protocol: l.action_protocol,
                mod_sig: l.mod_sig,
            }
        }
        None => StateView {
            status,
            error,
            summary: None,
            seq: None,
            ts: None,
            profile: None,
            game_version: None,
            version_warning: None,
            stale: false,
            fingerprint: None,
            decision_fingerprint: None,
            mod_version: None,
            action_protocol: None,
            mod_sig: None,
            can_act: false,
        },
    }
}

fn new_trace_path(data_dir: &std::path::Path) -> Result<PathBuf, String> {
    let dir = data_dir.join("traces");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(format!("trace-{}.jsonl", now_ms())))
}

fn trace_write(inner: &Inner, event: &serde_json::Value) {
    let guard = match inner.trace.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    let Some(path) = guard.as_ref() else {
        return;
    };
    let Ok(mut line) = serde_json::to_string(event) else {
        return;
    };
    line.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = std::io::Write::write_all(&mut file, line.as_bytes());
    }
}

fn trace_status(inner: &Inner) -> TraceStatus {
    let path = inner
        .trace
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|p| p.display().to_string()));
    TraceStatus {
        enabled: path.is_some(),
        path,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn command_path(paths: &GamePaths) -> PathBuf {
    paths.save_dir.join("barlo_cmd.json")
}

fn ack_path(paths: &GamePaths) -> PathBuf {
    paths.save_dir.join("barlo_cmd_ack.json")
}

fn ai_used_path(paths: &GamePaths) -> PathBuf {
    paths.save_dir.join("barlo_ai_used")
}

fn write_ai_used_marker(paths: &GamePaths) -> Result<(), String> {
    write_json_atomic(&ai_used_path(paths), &now_ms())
}

fn mark_ai_used(inner: &Inner) {
    if let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) {
        let _ = write_ai_used_marker(&paths);
    }
}

fn cleanup_autoplay_files(paths: &GamePaths) {
    let _ = std::fs::remove_file(command_path(paths));
    let _ = std::fs::remove_file(ack_path(paths));
    let _ = std::fs::remove_file(ai_used_path(paths));
    if paths.save_dir.join("barlo_config.json").is_file() {
        let _ = set_mod_actions_allowed(&paths.save_dir, false);
    }
}

fn write_json_atomic(path: &std::path::Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("barlo-tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn read_ack(paths: &GamePaths) -> Option<ActionAck> {
    let bytes = std::fs::read(ack_path(paths)).ok()?;
    serde_json::from_slice::<ActionAck>(&bytes).ok()
}

fn autoplay_status(inner: &Inner) -> AutoplayStatus {
    let ctl = match inner.autoplay.lock() {
        Ok(c) => c,
        Err(_) => {
            return AutoplayStatus {
                mode: PlayMode::Ask,
                auto: false,
                auto_running: false,
                status: "stopped".into(),
                message: Some("Internal autoplay state error.".into()),
                busy: false,
                in_flight: false,
                can_act: false,
                last_action: None,
                last_error: Some("autoplay lock poisoned".into()),
                action_count: 0,
                auto_delay_ms: default_auto_delay_ms(),
                start_new_runs: false,
                goes_into_endless: false,
                history: Vec::new(),
            };
        }
    };
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    let can_act = latest.as_ref().is_some_and(|l| {
        mod_supports_actions(l.mod_version.as_deref(), l.action_protocol) && l.mod_sig.is_some()
    });
    AutoplayStatus {
        mode: ctl.mode,
        auto: ctl.auto,
        auto_running: ctl.auto_running,
        status: ctl.status.clone(),
        message: ctl.message.clone(),
        busy: ctl.in_flight.is_some() || ctl.status == "thinking",
        in_flight: ctl.in_flight.is_some(),
        can_act,
        last_action: ctl.last_action.clone(),
        last_error: ctl.last_error.clone(),
        action_count: ctl.action_count,
        auto_delay_ms: ctl.auto_delay_ms,
        start_new_runs: ctl.start_new_runs,
        goes_into_endless: ctl.goes_into_endless,
        history: ctl.history.clone(),
    }
}

fn action_capability_error(latest: Option<&Latest>) -> Option<String> {
    let Some(l) = latest else {
        return Some(
            "Waiting for the game state. Start Balatro (restart it if it is already open) and get to a decision point."
                .into(),
        );
    };
    if mod_supports_actions(l.mod_version.as_deref(), l.action_protocol) && l.mod_sig.is_some() {
        return None;
    }
    if l.mod_version.is_none() || l.action_protocol.is_none() {
        return Some(
            "Balatro is still running an older Client Bridge Mod (not Lovely). Fully restart Balatro so Client Bridge Mod 0.5.2 loads, then try Play mode."
                .into(),
        );
    }
    Some(
        "Play mode needs Client Bridge Mod 0.5.2 or newer. Repair it in Setup, then fully restart Balatro."
            .into(),
    )
}

fn ensure_installed_actions(inner: &Inner, paths: &GamePaths) -> Result<(), String> {
    let health = mod_health(paths, &inner.data_dir);
    if !health.installed {
        return Err(
            "Play mode needs the Client Bridge Mod v0.5.2 installed. Repair it in Setup.".into(),
        );
    }
    match health.mod_version.as_deref() {
        Some(v) if mod_version_supports_actions(v) => Ok(()),
        Some(v) => Err(format!(
            "Play mode needs Client Bridge Mod v0.5.2 installed (currently v{v}). Repair it in Setup."
        )),
        None => Err(
            "Play mode needs the Client Bridge Mod v0.5.2 installed. Repair it in Setup.".into(),
        ),
    }
}

fn is_transient_state_mismatch(msg: &str) -> bool {
    [
        "game state changed",
        "state sequence changed",
        "game phase changed",
        "command expired",
    ]
    .iter()
    .any(|needle| msg.contains(needle))
}

fn history_context(summary: &StateSummary, blind_on_deck: Option<&str>) -> String {
    let raw = blind_on_deck
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let lower = summary.blind.to_ascii_lowercase();
            if lower.contains("small") {
                Some("Small".into())
            } else if lower.contains("big") {
                Some("Big".into())
            } else if summary.is_boss || lower.contains("boss") {
                Some("Boss".into())
            } else {
                None
            }
        });
    let blind = match raw.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("small") => "Small",
        Some("big") => "Big",
        Some("boss") => "Boss",
        _ => "Blind",
    };
    let suffix = if summary.phase == "shop" || summary.phase.ends_with("_pack") {
        " shop"
    } else {
        ""
    };
    format!("Ante {}, {} blind{}", summary.ante, blind, suffix)
}

fn record_move_complete(inner: &Inner, ctl: &mut AutoplayController, label: &str, context: &str) {
    let now = now_ms();
    ctl.last_action = Some(label.to_string());
    ctl.action_count += 1;
    ctl.history.push(HistoryEntry {
        label: label.to_string(),
        context: context.to_string(),
    });
    if ctl.history.len() > 200 {
        let drop_n = ctl.history.len() - 200;
        ctl.history.drain(0..drop_n);
    }
    ctl.last_error = None;
    ctl.status = "idle".into();
    ctl.message = Some(label.to_string());
    ctl.next_auto_at = if ctl.auto && ctl.auto_running {
        Some(now + ctl.auto_delay_ms)
    } else {
        None
    };
    inner.log.log(
        "info",
        &format!(
            "autoplay action complete: {label} ({} total)",
            ctl.action_count
        ),
    );
}

fn autoplay_fail(inner: &Inner, ctl: &mut AutoplayController, msg: String) {
    // An interruption pauses execution but must not clear the user's Auto
    // checkbox. Only explicit user actions (unchecking Auto / leaving Play
    // mode) clear it.
    ctl.auto_running = false;
    ctl.status = "stopped".into();
    ctl.message = Some(msg.clone());
    ctl.last_error = Some(msg.clone());
    ctl.in_flight = None;
    ctl.next_auto_at = None;
    inner.log.log("warn", &format!("autoplay paused: {msg}"));
}

#[allow(clippy::too_many_arguments)]
fn send_action_command(
    inner: &Inner,
    paths: &GamePaths,
    latest: &Latest,
    ctl: &mut AutoplayController,
    action: PlayAction,
    label: String,
    context: String,
) -> Result<(), String> {
    let _ = std::fs::remove_file(ack_path(paths));
    set_mod_actions_allowed(&paths.save_dir, true).map_err(|e| e.to_string())?;

    let id = ctl.next_id;
    ctl.next_id += 1;
    let now = now_ms();
    let command = ActionCommand {
        protocol: ACTION_PROTOCOL_VERSION,
        id,
        ts_ms: now,
        action: action.clone(),
        expected: Some(ExpectedState {
            seq: Some(latest.seq),
            fingerprint: Some(latest.fingerprint.clone()),
            mod_sig: latest.mod_sig.clone(),
            phase: latest.summary.phase.clone(),
        }),
        note: Some(label.clone()),
    };
    write_json_atomic(&command_path(paths), &command)?;
    ctl.in_flight = Some(InFlight {
        id,
        expected_fingerprint: latest.fingerprint.clone(),
        sent_ms: now,
        label: label.clone(),
        context,
        ack_received: false,
        post_state_seen: false,
    });
    ctl.status = "playing".into();
    ctl.message = Some(format!("Playing {label}"));
    ctl.last_error = None;
    ctl.next_auto_at = None;
    inner.log.log(
        "info",
        &format!("autoplay command id={id} action={action:?} label={label}"),
    );
    trace_write(
        inner,
        &serde_json::json!({
            "type": "action_command",
            "ts": now,
            "id": id,
            "state_seq": latest.seq,
            "fingerprint": latest.fingerprint,
            "decision_fingerprint": latest.decision_fingerprint,
            "label": label,
            "action": action,
        }),
    );
    Ok(())
}

fn execute_cycle(
    inner: &Inner,
    paths: &GamePaths,
    latest: &Latest,
    ctl: &mut AutoplayController,
) -> Result<(), String> {
    if latest.stale {
        return Err("Game state is stale — waiting for Balatro to update.".into());
    }
    if let Some(msg) = action_capability_error(Some(latest)) {
        return Err(msg);
    }
    match latest.summary.phase.as_str() {
        "win_screen" => {
            if !ctl.goes_into_endless {
                return Err(
                    "Run won — press Endless Mode in Balatro (or enable 'Goes into endless')."
                        .into(),
                );
            }
            let context = format!("Ante {} win screen", latest.summary.ante.max(8));
            return send_action_command(
                inner,
                paths,
                latest,
                ctl,
                PlayAction::ContinueEndless,
                "Enter Endless Mode".into(),
                context,
            );
        }
        "game_over" => {
            if !ctl.start_new_runs {
                return Err(
                    "Run over — start a new run in Balatro (or enable 'Start new runs').".into(),
                );
            }
            if latest.summary.deck_key.is_empty() || !(1..=8).contains(&latest.summary.stake) {
                return Err("Cannot start a new run: deck/stake missing from game state.".into());
            }
            let action = PlayAction::StartNewRun {
                back: latest.summary.deck_key.clone(),
                stake: latest.summary.stake as u8,
                seed: None,
            };
            let context = format!("New run: {}", latest.summary.deck_key);
            return send_action_command(
                inner,
                paths,
                latest,
                ctl,
                action,
                "Start new run".into(),
                context,
            );
        }
        _ => {}
    }
    if latest.summary.phase == "game_over" || latest.summary.phase == "win_screen" {
        return Err("No model action on this screen.".into());
    }
    let input = latest
        .input
        .as_ref()
        .ok_or_else(|| "No model observation for this screen.".to_string())?;

    let (play_action, label, context) = if latest.summary.phase == "round_eval" {
        let plan = cash_out_move(&latest.summary, input).map_err(|e| e.to_string())?;
        (
            plan.play,
            plan.action.label.clone(),
            history_context(&latest.summary, latest.blind_on_deck.as_deref()),
        )
    } else {
        ctl.status = "thinking".into();
        ctl.message = Some("Thinking…".into());
        let rec = recommend_for_latest(inner, latest).map_err(|(_, msg)| msg)?;
        let still_current = inner
            .latest
            .lock()
            .ok()
            .and_then(|l| l.clone())
            .is_some_and(|l| l.fingerprint == latest.fingerprint);
        if !still_current {
            ctl.status = "idle".into();
            ctl.message = None;
            return Ok(());
        }
        ctl.reorder_memory.observe(&latest.summary);
        let plan = plan_recommendation(&rec, &latest.summary, input, &mut ctl.reorder_memory)
            .map_err(|e| e.to_string())?;
        (
            plan.play,
            plan.action.label.clone(),
            history_context(&latest.summary, latest.blind_on_deck.as_deref()),
        )
    };

    send_action_command(inner, paths, latest, ctl, play_action, label, context)
}

fn autoplay_tick(inner: &Arc<Inner>) {
    let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) else {
        return;
    };
    let mut ctl = match inner.autoplay.lock() {
        Ok(c) => c,
        Err(_) => return,
    };

    if let Some(mut flight) = ctl.in_flight.take() {
        let now = now_ms();
        if !flight.ack_received
            && let Some(ack) = read_ack(&paths)
            && ack.id == flight.id
        {
            let _ = std::fs::remove_file(ack_path(&paths));
            trace_write(
                inner,
                &serde_json::json!({
                    "type": "action_ack",
                    "ts": now,
                    "id": flight.id,
                    "ok": ack.ok,
                    "error": ack.error,
                    "settled": ack.settled,
                }),
            );
            if ack.ok {
                flight.ack_received = true;
                if !flight.post_state_seen {
                    ctl.message = Some("Waiting for game to settle…".into());
                }
            } else {
                let _ = std::fs::remove_file(command_path(&paths));
                let msg = ack
                    .error
                    .unwrap_or_else(|| "Client Bridge Mod rejected the action".into());
                if is_transient_state_mismatch(&msg) {
                    ctl.status = "idle".into();
                    ctl.message = Some("Game changed — replanning…".into());
                    ctl.last_error = None;
                    ctl.next_auto_at = if ctl.auto && ctl.auto_running {
                        Some(now + 200)
                    } else {
                        None
                    };
                    inner.log.log(
                        "info",
                        &format!("autoplay command id={} skipped: {msg}", flight.id),
                    );
                    return;
                }
                autoplay_fail(inner, &mut ctl, msg);
                return;
            }
        }
        let latest = inner.latest.lock().ok().and_then(|l| l.clone());
        if let Some(l) = &latest
            && l.fingerprint != flight.expected_fingerprint
        {
            flight.post_state_seen = true;
        }
        let elapsed = now.saturating_sub(flight.sent_ms);
        if !flight.ack_received && elapsed > 8000 && flight.post_state_seen {
            inner.log.log(
                "warn",
                &format!(
                    "autoplay command id={} missing ack but game state changed; continuing",
                    flight.id
                ),
            );
            flight.ack_received = true;
        }
        if flight.ack_received && flight.post_state_seen {
            record_move_complete(inner, &mut ctl, &flight.label, &flight.context);
            trace_write(
                inner,
                &serde_json::json!({
                    "type": "action_result",
                    "ts": now,
                    "id": flight.id,
                    "ok": true,
                    "label": flight.label,
                    "latency_ms": elapsed,
                }),
            );
            return;
        }
        if !flight.ack_received && elapsed > 8000 {
            let _ = std::fs::remove_file(command_path(&paths));
            trace_write(
                inner,
                &serde_json::json!({
                    "type": "action_result",
                    "ts": now,
                    "id": flight.id,
                    "ok": false,
                    "label": flight.label,
                    "error": "ack timeout",
                    "latency_ms": elapsed,
                }),
            );
            autoplay_fail(
                inner,
                &mut ctl,
                "Client Bridge Mod did not acknowledge the action. Repair it in Setup.".into(),
            );
            return;
        }
        if elapsed > 120_000 {
            let _ = std::fs::remove_file(command_path(&paths));
            trace_write(
                inner,
                &serde_json::json!({
                    "type": "action_result",
                    "ts": now,
                    "id": flight.id,
                    "ok": false,
                    "label": flight.label,
                    "error": "state timeout",
                    "latency_ms": elapsed,
                }),
            );
            autoplay_fail(
                inner,
                &mut ctl,
                "Action timed out waiting for the game state to change.".into(),
            );
            return;
        }
        ctl.in_flight = Some(flight);
        return;
    }

    if ctl.mode != PlayMode::Play {
        ctl.next_auto_at = None;
        ctl.auto_running = false;
        ctl.status = "idle".into();
        return;
    }
    if !ctl.auto || !ctl.auto_running {
        ctl.next_auto_at = None;
        if matches!(ctl.status.as_str(), "thinking" | "playing" | "waiting") {
            ctl.status = "idle".into();
        }
        return;
    }
    let now = now_ms();
    if let Some(at) = ctl.next_auto_at {
        if now < at {
            let secs = (at - now) as f64 / 1000.0;
            ctl.status = "waiting".into();
            ctl.message = Some(format!("Next move in {secs:.1}s"));
            return;
        }
        ctl.next_auto_at = None;
    }

    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    let Some(latest) = latest else {
        ctl.status = "waiting".into();
        ctl.message = Some("Waiting for game state…".into());
        return;
    };
    if latest.stale {
        // A stale state is usually a closed game or a paused transition. Keep
        // Auto armed and waiting so the next valid state resumes automatically.
        ctl.status = "waiting".into();
        ctl.message = Some("Waiting for game state…".into());
        ctl.next_auto_at = None;
        return;
    }
    if let Some(msg) = action_capability_error(Some(&latest)) {
        autoplay_fail(inner, &mut ctl, msg);
        return;
    }
    if let Err(msg) = execute_cycle(inner, &paths, &latest, &mut ctl) {
        autoplay_fail(inner, &mut ctl, msg);
    }
}

fn autoplay_loop(inner: Arc<Inner>) {
    while !inner.shutdown.load(Ordering::Relaxed) {
        autoplay_tick(&inner);
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn watcher_loop(inner: Arc<Inner>) {
    let mut watcher: Option<(PathBuf, StateWatcher)> = None;
    while !inner.shutdown.load(Ordering::Relaxed) {
        let paths = inner.paths.lock().ok().and_then(|p| p.clone());
        match paths {
            None => {
                watcher = None;
                if let Ok(mut w) = inner.watch_status.lock() {
                    *w = "no_game".into();
                }
                if let Ok(mut l) = inner.latest.lock() {
                    *l = None;
                }
            }
            Some(paths) => {
                let state_path = paths.save_dir.join("barlo_state.json");
                let needs_new = watcher.as_ref().is_none_or(|(p, _)| p != &state_path);
                if needs_new {
                    inner.log.log(
                        "info",
                        &format!("watching state file {}", state_path.display()),
                    );
                    watcher = Some((state_path.clone(), StateWatcher::new(state_path)));
                }
                let (_, w) = watcher.as_mut().expect("watcher just created");
                match w.poll() {
                    WatchEvent::Missing => {
                        set_watch(inner.as_ref(), "missing", None);
                        if let Ok(mut l) = inner.latest.lock() {
                            *l = None;
                        }
                    }
                    WatchEvent::Locked => {
                        // Mid-write; leave the previous snapshot intact.
                    }
                    WatchEvent::Unchanged => {
                        let now = now_ms();
                        let mut stale_now = None;
                        if let Ok(mut guard) = inner.latest.lock()
                            && let Some(l) = guard.as_mut()
                        {
                            if l.ts > 0 && now.saturating_sub(l.ts) > 10_000 {
                                l.stale = true;
                                if l.error.is_none() {
                                    l.error = None;
                                }
                            }
                            stale_now = Some(l.stale);
                        }
                        if let Some(stale) = stale_now {
                            let status = if stale { "stale" } else { "ready" };
                            set_watch(inner.as_ref(), status, None);
                        }
                    }
                    WatchEvent::New {
                        envelope,
                        input,
                        stale,
                    } => {
                        let screen = envelope.screen.clone();
                        let validation: std::result::Result<Option<PolicyInput>, String> =
                            if let Some(screen) = screen.as_deref() {
                                if screen == "win_screen" || screen == "game_over" {
                                    Ok(None)
                                } else {
                                    Err(format!("unknown control screen {screen:?}"))
                                }
                            } else if let Some(input) = input.as_ref() {
                                validate_input(input)
                                    .map(|_| Some(input.clone()))
                                    .map_err(|e| e.to_string())
                            } else {
                                Err(
                                    "state file has neither a screen nor a parseable observation"
                                        .into(),
                                )
                            };
                        if let Err(e) = validation {
                            set_watch(inner.as_ref(), "error", Some(e));
                        } else {
                            let (summary, input_opt, fingerprint, decision_fingerprint) =
                                if let Some(screen) = screen.clone() {
                                    let summary =
                                        StateSummary::control(&screen, envelope.control.as_ref());
                                    let mut hasher =
                                        std::collections::hash_map::DefaultHasher::new();
                                    screen.hash(&mut hasher);
                                    envelope.control.hash(&mut hasher);
                                    envelope.seq.hash(&mut hasher);
                                    let fingerprint = format!("{:016x}", hasher.finish());
                                    (summary, None, fingerprint.clone(), fingerprint)
                                } else {
                                    let input = input.expect("validated input");
                                    let mut summary = decode_state(&input);
                                    summary.last_tarot_planet = envelope.last_tarot_planet();
                                    apply_identifiable_face_down_jokers(
                                        &mut summary,
                                        &envelope.state,
                                    );
                                    let mut hasher =
                                        std::collections::hash_map::DefaultHasher::new();
                                    for v in &input.obs {
                                        v.to_bits().hash(&mut hasher);
                                    }
                                    for v in &input.sel {
                                        v.to_bits().hash(&mut hasher);
                                    }
                                    input.mask.hash(&mut hasher);
                                    input.specs.hash(&mut hasher);
                                    input.hctx.hash(&mut hasher);
                                    let fingerprint = format!("{:016x}", hasher.finish());
                                    let decision_fingerprint = decision_fingerprint(&input);
                                    (summary, Some(input), fingerprint, decision_fingerprint)
                                };
                            let previous_key =
                                inner.latest.lock().ok().and_then(|l| {
                                    l.as_ref().map(|l| (l.seq, l.fingerprint.clone()))
                                });
                            let new_key = (envelope.seq, fingerprint.clone());
                            let latest = Latest {
                                seq: envelope.seq,
                                ts: envelope.ts,
                                profile: envelope.profile.clone(),
                                game_version: envelope.game_version.clone(),
                                input: input_opt,
                                state: envelope.state.clone(),
                                summary,
                                stale,
                                fingerprint,
                                decision_fingerprint: decision_fingerprint.clone(),
                                mod_version: envelope.mod_version.clone(),
                                action_protocol: envelope.action_protocol,
                                mod_sig: envelope.mod_sig.clone(),
                                blind_on_deck: envelope
                                    .state
                                    .get("blind_on_deck")
                                    .and_then(serde_json::Value::as_str)
                                    .map(str::to_string),
                                error: None,
                            };
                            *inner.latest.lock().expect("latest lock") = Some(latest);
                            if previous_key.as_ref() != Some(&new_key) {
                                trace_write(
                                    inner.as_ref(),
                                    &serde_json::json!({
                                        "type": "state",
                                        "ts": now_ms(),
                                        "state_ts": envelope.ts,
                                        "seq": envelope.seq,
                                        "profile": envelope.profile,
                                        "game_version": envelope.game_version,
                                        "mod_version": envelope.mod_version,
                                        "action_protocol": envelope.action_protocol,
                                        "mod_sig": envelope.mod_sig,
                                        "screen": envelope.screen,
                                        "control": envelope.control,
                                        "fingerprint": new_key.1,
                                        "decision_fingerprint": decision_fingerprint,
                                        "state": envelope.state,
                                    }),
                                );
                            }
                            let status = if stale { "stale" } else { "ready" };
                            set_watch(inner.as_ref(), status, None);
                            inner
                                .log
                                .log("info", &format!("new game state seq={}", envelope.seq));
                        }
                    }
                    WatchEvent::Error(msg) => {
                        set_watch(inner.as_ref(), "error", Some(msg));
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn set_watch(inner: &Inner, status: &str, error: Option<String>) {
    if let Ok(mut w) = inner.watch_status.lock() {
        let changed = *w != status;
        *w = status.to_string();
        if changed && status == "error" {
            inner
                .log
                .log("warn", &format!("state watcher: {status} {:?}", error));
        }
    }
    if let Ok(mut e) = inner.watch_error.lock() {
        *e = error;
    }
}

fn refresh_registry_impl(inner: &Arc<Inner>) -> Result<(Registry, bool), String> {
    let result = {
        let data_dir = inner.data_dir.clone();
        fetch_registry(DEFAULT_REGISTRY_URL, &data_dir, Duration::from_secs(15))
    };
    match result {
        Ok(fetch) => {
            let updates = UpdateTracker::new(&inner.data_dir)
                .check_and_record(&fetch.registry)
                .unwrap_or_default();
            *inner.registry.lock().unwrap() = Some(fetch.registry.clone());
            *inner.registry_offline.lock().unwrap() = fetch.offline;
            *inner.registry_error.lock().unwrap() = None;
            {
                let mut pending = inner.pending_updates.lock().unwrap();
                for u in updates {
                    if !pending.iter().any(|p| p.model_id == u.model_id) {
                        pending.push(u);
                    }
                }
            }
            inner.log.log(
                "info",
                &format!(
                    "registry loaded ({} models, offline={})",
                    fetch.registry.models.len(),
                    fetch.offline
                ),
            );
            Ok((fetch.registry, fetch.offline))
        }
        Err(e) => {
            let msg = e.to_string();
            *inner.registry_error.lock().unwrap() = Some(msg.clone());
            inner
                .log
                .log("warn", &format!("registry refresh failed: {msg}"));
            Err(msg)
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: CLIENT_VERSION.to_string(),
        supported_game_version: SUPPORTED_GAME_VERSION.to_string(),
        data_dir: state.inner.data_dir.display().to_string(),
        models_dir: state.inner.store.models_root().display().to_string(),
        lovely_version: LOVELY_VERSION.into(),
        bundled_mod_hash: bundled_mod_hash(),
        registry_url: DEFAULT_REGISTRY_URL.into(),
        ai_runs_count: state
            .inner
            .settings
            .lock()
            .ok()
            .map(|s| s.ai_runs_count)
            .unwrap_or(false),
    }
}

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> StateView {
    state_view(&state.inner)
}

#[tauri::command]
fn get_dashboard(state: State<'_, AppState>) -> Dashboard {
    let inner = &state.inner;
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    let health = paths.as_ref().map(|p| mod_health(p, &inner.data_dir));
    let managed_files = paths
        .as_ref()
        .map(|p| {
            list_managed_files(p, &inner.data_dir)
                .into_iter()
                .map(|(path, managed)| ManagedFileView {
                    path: path.display().to_string(),
                    managed,
                })
                .collect()
        })
        .unwrap_or_default();
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    let installed = inner.store.list_installed().unwrap_or_default();
    let settings = inner.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let selection = effective_selection(&inner.store, &settings, registry.as_ref());
    let revision_views =
        |model_id: &str, registry_revision: Option<&str>| -> Vec<InstalledRevisionView> {
            let mut revs: Vec<&InstalledModel> = installed
                .iter()
                .filter(|m| m.model_id == model_id)
                .collect();
            revs.sort_by(|a, b| {
                b.installed_at
                    .cmp(&a.installed_at)
                    .then_with(|| a.revision.cmp(&b.revision))
            });
            revs.into_iter()
                .map(|m| InstalledRevisionView {
                    revision: m.revision.clone(),
                    path: m.path.display().to_string(),
                    bytes: m.bytes,
                    sha256: m.sha256.clone(),
                    installed_at: m.installed_at,
                    selected: selection
                        .as_ref()
                        .is_some_and(|(sid, srev, _, _)| sid == &m.model_id && srev == &m.revision),
                    matches_registry: registry_revision.is_some_and(|rev| rev == m.revision),
                })
                .collect()
        };
    let mut cards: Vec<ModelCard> = Vec::new();
    if let Some(reg) = &registry {
        for (id, e) in &reg.models {
            let revisions = revision_views(id, Some(e.revision.as_str()));
            let selected = revisions.iter().any(|r| r.selected);
            cards.push(ModelCard {
                id: id.clone(),
                display_name: e.display_name.clone(),
                description: e.description.clone(),
                headline: e.headline.clone(),
                revision: e.revision.clone(),
                role: e.role.clone(),
                decks: e.decks.clone(),
                stakes: e.stakes.clone(),
                downloadable: e.is_downloadable(),
                unavailable_reason: e.unavailable_reason(),
                installed: !revisions.is_empty(),
                safetensors_sha256: e.safetensors_sha256.clone(),
                safetensors_bytes: e.safetensors_bytes,
                hf_card_url: e.card_url(&reg.hf_repo),
                author: e.author.clone(),
                author_url: e.author_url.clone(),
                benchmarks: e.benchmarks.clone(),
                selected,
                installed_revisions: revisions,
            });
        }
    }
    // Include installed models not present in the registry (e.g. local/dev
    // builds), grouped per model id with every installed revision.
    let registry_ids: BTreeSet<&str> = registry
        .as_ref()
        .map(|r| r.models.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let local_ids: BTreeSet<String> = installed
        .iter()
        .filter(|m| !registry_ids.contains(m.model_id.as_str()))
        .map(|m| m.model_id.clone())
        .collect();
    for id in local_ids {
        let revisions = revision_views(&id, None);
        let Some(newest) = installed
            .iter()
            .filter(|m| m.model_id == id)
            .max_by(|a, b| {
                a.installed_at
                    .cmp(&b.installed_at)
                    .then_with(|| a.revision.cmp(&b.revision))
            })
        else {
            continue;
        };
        let selected = revisions.iter().any(|r| r.selected);
        cards.push(ModelCard {
            id: id.clone(),
            display_name: if newest.display_name.is_empty() {
                id
            } else {
                newest.display_name.clone()
            },
            description: "Locally installed model.".into(),
            headline: String::new(),
            revision: newest.revision.clone(),
            role: "local".into(),
            decks: serde_json::Value::String("unknown".into()),
            stakes: vec![],
            downloadable: false,
            unavailable_reason: None,
            installed: true,
            safetensors_sha256: Some(newest.sha256.clone()),
            safetensors_bytes: Some(newest.bytes),
            hf_card_url: None,
            author: String::new(),
            author_url: String::new(),
            benchmarks: None,
            selected,
            installed_revisions: revisions,
        });
    }
    Dashboard {
        paths,
        mod_health: health,
        helper_setup: helper_setup_status(inner),
        app_update: app_update_status(inner),
        managed_files,
        watch_status: inner
            .watch_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "waiting".into()),
        watch_error: inner.watch_error.lock().ok().and_then(|e| e.clone()),
        models: cards,
        selected_model: selection.as_ref().map(|s| s.0.clone()),
        selected_revision: selection.as_ref().map(|s| s.1.clone()),
        pending_updates: inner
            .pending_updates
            .lock()
            .map(|u| {
                u.iter()
                    .filter(|u| {
                        registry
                            .as_ref()
                            .and_then(|r| r.models.get(&u.model_id))
                            .is_some_and(|e| e.is_downloadable())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
        registry_offline: inner.registry_offline.lock().map(|b| *b).unwrap_or(false),
        registry_error: inner.registry_error.lock().ok().and_then(|e| e.clone()),
        has_registry: registry.is_some(),
        lovely_console_notice: lovely_console_notice(inner),
    }
}

#[tauri::command]
fn refresh_registry(state: State<'_, AppState>) -> Result<Vec<ModelUpdate>, String> {
    refresh_registry_impl(&state.inner)?;
    Ok(state
        .inner
        .pending_updates
        .lock()
        .map(|u| u.clone())
        .unwrap_or_default())
}

#[tauri::command]
fn dismiss_update(state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    let pending = {
        let mut guard = state
            .inner
            .pending_updates
            .lock()
            .map_err(|_| "updates lock poisoned".to_string())?;
        let found = guard
            .iter()
            .find(|u| u.model_id == model_id)
            .map(|u| u.revision.clone());
        guard.retain(|u| u.model_id != model_id);
        found
    };
    if let Some(rev) = pending {
        UpdateTracker::new(&state.inner.data_dir)
            .mark_seen(&model_id, &rev)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn set_game_dir(state: State<'_, AppState>, path: Option<String>) -> Result<PathsResponse, String> {
    let inner = &state.inner;
    let manual = path.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let paths = match manual {
        Some(p) => detect_paths(Some(std::path::Path::new(p))),
        None => detect_paths(None),
    };
    let Some(paths) = paths else {
        return Err(
            "Could not find Balatro there. Pick the folder that contains Balatro.exe / Balatro.app."
                .into(),
        );
    };
    let previous_game_dir = inner
        .paths
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .map(|p| p.game_dir);
    let game_dir_changed = previous_game_dir.as_ref() != Some(&paths.game_dir);
    {
        let mut guard = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        guard.game_dir = manual.map(|s| s.to_string());
        if game_dir_changed {
            guard.helper_auto_suppressed = false;
        }
    }
    inner.save_settings()?;
    *inner.paths.lock().map_err(|_| "paths lock".to_string())? = Some(paths.clone());
    reset_helper_setup_runtime(inner);
    cleanup_autoplay_files(&paths);
    if let Ok(mut ctl) = inner.autoplay.lock() {
        ctl.in_flight = None;
        ctl.mode = PlayMode::Ask;
        ctl.auto = false;
        ctl.auto_running = false;
        ctl.status = "idle".into();
        ctl.message = None;
        ctl.next_auto_at = None;
        ctl.history.clear();
    }
    if defer_lovely_console_until_steam_exits(&state.inner) {
        inner.log.log(
            "info",
            "game path set; deferred Lovely console setting until Steam exits",
        );
    } else if let Err(e) = apply_current_lovely_console_setting(inner) {
        inner.log.log(
            "warn",
            &format!("could not apply Lovely console setting: {e}"),
        );
    }
    maybe_start_helper_setup(&state.inner);
    inner.log.log(
        "info",
        &format!(
            "game path set: game={} save={} mods={}",
            paths.game_dir.display(),
            paths.save_dir.display(),
            paths.mods_dir.display()
        ),
    );
    Ok(PathsResponse { paths: Some(paths) })
}

fn require_paths(inner: &Inner) -> Result<GamePaths, String> {
    inner
        .paths
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .ok_or_else(|| "Balatro was not found. Choose its folder first.".to_string())
}

#[tauri::command]
async fn install_companion_mod(
    state: State<'_, AppState>,
    version: Option<String>,
) -> Result<InstallReport, String> {
    let inner = state.inner.clone();
    let version = version.unwrap_or_else(|| MOD_VERSION.to_string());
    mod_files_for(&version).map_err(|e| e.to_string())?;
    let paths = require_paths(&inner)?;
    let was_suppressed = {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        let was = settings.helper_auto_suppressed;
        settings.helper_auto_suppressed = false;
        was
    };
    if was_suppressed {
        inner.save_settings()?;
    }
    {
        let mut rt = inner
            .helper_setup
            .lock()
            .map_err(|_| "setup lock poisoned".to_string())?;
        if rt.running {
            return Err("Client Bridge Mod setup is already in progress.".into());
        }
        rt.running = true;
        rt.attempted_key = Some(helper_setup_key(&paths));
        rt.error_kind = None;
        rt.message = None;
        rt.error = None;
        rt.report = None;
        rt.restart_needed = false;
    }
    let inner_for_task = inner.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        install_companion_mod_inner(&inner_for_task, &version)
    })
    .await
    {
        Ok(result) => result,
        Err(e) => {
            let message = format!("install task failed: {e}");
            let _ = finish_helper_setup(&inner, Err(message.clone()));
            return Err(message);
        }
    };
    finish_helper_setup(&inner, result)
}

fn reset_autoplay_controller(inner: &Inner) {
    if let Ok(mut ctl) = inner.autoplay.lock() {
        ctl.in_flight = None;
        ctl.mode = PlayMode::Ask;
        ctl.auto = false;
        ctl.auto_running = false;
        ctl.status = "idle".into();
        ctl.message = None;
        ctl.last_error = None;
        ctl.next_auto_at = None;
    }
}

fn install_companion_mod_inner(
    inner: &Arc<Inner>,
    version: &str,
) -> Result<barlo_core::game::install::InstallReport, String> {
    let paths = require_paths(inner)?;
    let prior_launch_records = load_manifest(&inner.data_dir)
        .ok()
        .flatten()
        .map(|m| m.steam_launch_options)
        .unwrap_or_default();
    let mut report =
        install_mod_version(&paths, &inner.data_dir, version).map_err(|e| e.to_string())?;
    if steam_process_running() {
        if let Err(e) = save_steam_launch_options(&inner.data_dir, prior_launch_records) {
            report
                .warnings
                .push(format!("Could not save Steam launch-option state: {e}"));
        }
        defer_lovely_console_until_steam_exits(inner);
    } else if let Err(e) = apply_lovely_console_setting(
        &paths,
        &inner.data_dir,
        inner.hide_lovely_console(),
        prior_launch_records,
    ) {
        report
            .warnings
            .push(format!("Could not update Steam launch options: {e}"));
    }
    let ai_runs_count = inner
        .settings
        .lock()
        .ok()
        .map(|s| s.ai_runs_count)
        .unwrap_or(false);
    if let Err(e) = set_mod_ai_runs_count(&paths.save_dir, ai_runs_count) {
        report
            .warnings
            .push(format!("Could not write AI-run counting setting: {e}"));
    }
    cleanup_autoplay_files(&paths);
    reset_autoplay_controller(inner);
    inner.log.log(
        "info",
        &format!(
            "Client Bridge Mod v{} installed: {}",
            report.mod_version, report.mod_hash
        ),
    );
    Ok(report)
}

#[tauri::command]
async fn uninstall_companion_mod(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let inner = state.inner.clone();
    {
        let rt = inner
            .helper_setup
            .lock()
            .map_err(|_| "setup lock poisoned".to_string())?;
        if rt.running {
            return Err(
                "Client Bridge Mod setup is in progress. Wait for it to finish, then uninstall."
                    .into(),
            );
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        let paths = require_paths(&inner)?;
        let changed = uninstall_mod(&paths, &inner.data_dir).map_err(|e| e.to_string())?;
        cleanup_autoplay_files(&paths);
        reset_autoplay_controller(&inner);
        if let Ok(mut latest) = inner.latest.lock() {
            *latest = None;
        }
        if let Ok(mut status) = inner.watch_status.lock() {
            *status = "missing".into();
        }
        {
            let mut settings = inner
                .settings
                .lock()
                .map_err(|_| "settings lock poisoned".to_string())?;
            settings.helper_auto_suppressed = true;
        }
        if let Err(e) = inner.save_settings() {
            inner
                .log
                .log("warn", &format!("saving uninstall preference failed: {e}"));
            return Err(format!(
                "Removed the Client Bridge Mod but could not save the uninstall setting (it may reinstall on next launch): {e}"
            ));
        }
        if let Ok(mut rt) = inner.helper_setup.lock() {
            rt.attempted_key = None;
            rt.error_kind = None;
            rt.message = None;
            rt.error = None;
            rt.report = None;
            rt.restart_needed = false;
        }
        inner.log.log("info", "Client Bridge Mod uninstalled");
        Ok(changed
            .into_iter()
            .map(|p| p.display().to_string())
            .collect())
    })
    .await
    .map_err(|e| format!("uninstall task failed: {e}"))?
}

#[tauri::command]
fn get_mod_health(state: State<'_, AppState>) -> Option<ModHealth> {
    let paths = state.inner.paths.lock().ok().and_then(|p| p.clone())?;
    Some(mod_health(&paths, &state.inner.data_dir))
}

fn macos_lovely_launch_script(paths: &GamePaths) -> Result<PathBuf, String> {
    if paths.platform != Platform::MacOs {
        return Err("Launching Balatro through Lovely is only available on macOS.".into());
    }
    let script = macos_lovely_script(&paths.game_dir);
    if !script.is_file() {
        return Err(
            "run_lovely_macos.sh was not found in the Balatro folder. Repair the Client Bridge Mod in Setup."
                .into(),
        );
    }
    Ok(script)
}

#[tauri::command]
fn launch_game_lovely(state: State<'_, AppState>) -> Result<(), String> {
    let paths = require_paths(&state.inner)?;
    let script = macos_lovely_launch_script(&paths)?;
    let hidden = state
        .inner
        .settings
        .lock()
        .ok()
        .map(|s| s.hide_lovely_console)
        .unwrap_or(true);
    let mut command = std::process::Command::new("/bin/bash");
    command.arg(&script);
    if hidden {
        command.arg("--disable-console");
    }
    command
        .current_dir(&paths.game_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not launch Balatro: {e}"))?;
    state.inner.log.log(
        "info",
        &format!("launched Balatro via Lovely: {}", script.display()),
    );
    Ok(())
}

#[tauri::command]
async fn download_model_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<DownloadResult, String> {
    let inner = state.inner.clone();
    let registry = inner
        .registry
        .lock()
        .map_err(|_| "registry lock".to_string())?
        .clone()
        .ok_or_else(|| {
            "The model list has not loaded yet. Check your internet connection and refresh."
                .to_string()
        })?;
    let (source_weights, source_manifest, source_format) = registry
        .models
        .get(&model_id)
        .map(|e| {
            (
                e.safetensors_url(&registry.hf_repo).unwrap_or_default(),
                e.model_json_url(&registry.hf_repo).unwrap_or_default(),
                e.format.clone().unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let cancel = Arc::new(AtomicBool::new(false));
    inner
        .downloads
        .lock()
        .map_err(|_| "downloads lock".to_string())?
        .insert(model_id.clone(), cancel.clone());
    let model_id_for_thread = model_id.clone();
    let inner_for_thread = inner.clone();
    let app_for_thread = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut last_emit = 0u64;
        let model_id_for_progress = model_id_for_thread.clone();
        let res = download_model(
            &registry,
            &model_id_for_thread,
            &inner_for_thread.store,
            |downloaded, total| {
                if downloaded >= total || downloaded.saturating_sub(last_emit) >= 512 * 1024 {
                    last_emit = downloaded;
                    let _ = app_for_thread.emit(
                        "download-progress",
                        DownloadProgress {
                            model_id: model_id_for_progress.clone(),
                            downloaded,
                            total,
                            phase: "weights".into(),
                        },
                    );
                }
            },
            &|| cancel.load(Ordering::Relaxed),
        );
        inner_for_thread
            .downloads
            .lock()
            .ok()
            .map(|mut m| m.remove(&model_id_for_thread));
        res
    })
    .await
    .map_err(|e| format!("download task failed: {e}"))?;
    let installed = match result {
        Ok(installed) => installed,
        Err(e) => {
            inner.log.log(
                "warn",
                &format!(
                    "model download/verification failed: {} source_weights={} source_manifest={} error={}",
                    model_id, source_weights, source_manifest, e
                ),
            );
            return Err(e.to_string());
        }
    };
    inner.log.log(
        "info",
        &format!(
            "model verified: {} @ {} format={} sha256={} bytes={} source_weights={} source_manifest={}",
            installed.model_id,
            installed.revision,
            source_format,
            installed.sha256,
            installed.bytes,
            source_weights,
            source_manifest
        ),
    );
    // The new revision is ready (verified + marker written). Activate it if
    // nothing was selected or this model was already selected.
    let activation = {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        let mut selected_model = settings.selected_model.clone();
        let mut selected_revision = settings.selected_revision.clone();
        let activation =
            activate_installed_revision(&mut selected_model, &mut selected_revision, &installed);
        settings.selected_model = selected_model;
        settings.selected_revision = selected_revision;
        activation
    };
    if activation.changed {
        {
            let mut engine = inner.engine.lock().map_err(|_| "engine lock".to_string())?;
            if let Some(cached) = engine.as_ref()
                && cached.key.0 == installed.model_id
                && cached.key.1 != installed.revision
            {
                *engine = None;
            }
        }
        if let Err(e) = inner.save_settings() {
            inner.log.log(
                "warn",
                &format!("saving selection after install failed: {e}"),
            );
        }
    }
    // New install resolves any pending update for this model.
    {
        let mut pending = inner
            .pending_updates
            .lock()
            .map_err(|_| "updates lock".to_string())?;
        pending.retain(|u| u.model_id != installed.model_id);
    }
    let _ = UpdateTracker::new(&inner.data_dir).mark_seen(&installed.model_id, &installed.revision);

    // Prune superseded revisions only after the new revision is verified and
    // selected. Failures leave the old revision on disk (still listed by the
    // Models UI) and are logged.
    let mut pruned_revisions = Vec::new();
    let mut prune_failures = Vec::new();
    if activation.changed {
        match inner
            .store
            .prune_other_revisions(&installed.model_id, &installed.revision)
        {
            Ok(outcome) => {
                for revision in &outcome.deleted {
                    inner.log.log(
                        "info",
                        &format!(
                            "pruned superseded revision: {} @ {revision}",
                            installed.model_id
                        ),
                    );
                }
                for failure in &outcome.failures {
                    inner.log.log(
                        "warn",
                        &format!(
                            "failed to prune {} @ {}: {}",
                            installed.model_id, failure.revision, failure.error
                        ),
                    );
                    prune_failures.push(format!("{}: {}", failure.revision, failure.error));
                }
                pruned_revisions = outcome.deleted;
            }
            Err(e) => {
                inner.log.log(
                    "warn",
                    &format!(
                        "failed to list installed revisions for {}: {e}",
                        installed.model_id
                    ),
                );
                prune_failures.push(e.to_string());
            }
        }
    }
    Ok(DownloadResult {
        installed,
        activated: activation.changed,
        previous_revision: activation.previous_revision,
        pruned_revisions,
        prune_failures,
    })
}

#[tauri::command]
fn cancel_model_download(state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    if let Some(flag) = state
        .inner
        .downloads
        .lock()
        .map_err(|_| "downloads lock".to_string())?
        .get(&model_id)
    {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
fn delete_model(
    state: State<'_, AppState>,
    model_id: String,
    revision: String,
) -> Result<bool, String> {
    let inner = &state.inner;
    let removed = inner
        .store
        .delete_revision(&model_id, &revision)
        .map_err(|e| e.to_string())?;
    {
        let mut engine = inner.engine.lock().map_err(|_| "engine lock".to_string())?;
        if let Some(cached) = engine.as_ref()
            && cached.key.0 == model_id
            && cached.key.1 == revision
        {
            *engine = None;
        }
    }
    let mut selection_changed = false;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        if settings.selected_model.as_deref() == Some(model_id.as_str())
            && settings.selected_revision.as_deref() == Some(revision.as_str())
        {
            let registry = inner.registry.lock().ok().and_then(|r| r.clone());
            let fallback =
                fallback_selection_after_delete(&inner.store, registry.as_ref(), &model_id);
            settings.selected_model = fallback.as_ref().map(|m| m.model_id.clone());
            settings.selected_revision = fallback.as_ref().map(|m| m.revision.clone());
            selection_changed = true;
        }
    }
    if selection_changed {
        let _ = inner.save_settings();
    }
    inner
        .log
        .log("info", &format!("model deleted: {model_id} @ {revision}"));
    Ok(removed)
}

#[tauri::command]
fn select_model(
    state: State<'_, AppState>,
    model_id: String,
    revision: String,
) -> Result<(), String> {
    let inner = &state.inner;
    if inner.store.ready_model_dir(&model_id, &revision).is_none() {
        return Err("That model revision is not installed.".into());
    }
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    if let Err(e) = inner
        .store
        .verify_ready_revision(&model_id, &revision, registry.as_ref())
    {
        inner.log.log(
            "warn",
            &format!("model verification failed before select: {model_id} @ {revision}: {e}"),
        );
        return Err(format!("Model files failed verification: {e}"));
    }
    inner.log.log(
        "info",
        &format!("model selected after verification: {model_id} @ {revision}"),
    );
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        settings.selected_model = Some(model_id);
        settings.selected_revision = Some(revision);
    }
    inner.save_settings()?;
    Ok(())
}

fn recommend_for_latest(
    inner: &Inner,
    latest: &Latest,
) -> std::result::Result<Recommendation, (String, String)> {
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    let settings = inner.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let Some((model_id, revision, display, model_dir)) =
        effective_selection(&inner.store, &settings, registry.as_ref())
    else {
        return Err((
            "no_model".into(),
            "No model installed yet. Download one in the Models tab.".into(),
        ));
    };

    // Load/cached engine. A model is verified against its ready marker (and
    // registry entry, when present) before its files are loaded from disk.
    let engine = {
        let mut cache = match inner.engine.lock() {
            Ok(c) => c,
            Err(_) => {
                return Err((
                    "inference_failed".into(),
                    "Internal engine lock error.".into(),
                ));
            }
        };
        let key = (model_id.clone(), revision.clone(), model_dir.clone());
        if let Some(cached) = cache.as_ref()
            && cached.key == key
        {
            cached.engine.clone()
        } else {
            let verified =
                match inner
                    .store
                    .verify_ready_revision(&model_id, &revision, registry.as_ref())
                {
                    Ok(verified) => verified,
                    Err(e) => {
                        inner.log.log(
                        "warn",
                        &format!(
                            "model verification failed before load: {model_id} @ {revision}: {e}"
                        ),
                    );
                        return Err((
                            "model_load_failed".into(),
                            format!("Model files failed verification: {e}"),
                        ));
                    }
                };
            inner.log.log(
                "info",
                &format!(
                    "model verified before load: {} @ {} sha256={} bytes={}",
                    verified.model_id, verified.revision, verified.sha256, verified.bytes
                ),
            );
            match CandleEngine::load(&verified.path) {
                Ok(e) => {
                    let e = Arc::new(e);
                    *cache = Some(CachedEngine {
                        key,
                        engine: e.clone(),
                    });
                    e
                }
                Err(e) => {
                    return Err(("model_load_failed".into(), e.to_string()));
                }
            }
        }
    };

    let old_input = latest.input.as_ref();
    if engine.is_entity() && old_input.is_none() {
        return Err((
            "control_screen".into(),
            "No model recommendation is available on this screen.".into(),
        ));
    }
    if !engine.is_entity() && old_input.is_none() {
        return Err((
            "control_screen".into(),
            "No model recommendation is available on this screen.".into(),
        ));
    }
    // Asking the model for a recommendation is enough to mark the run as
    // AI-supported; the companion mod protects the profile immediately.
    mark_ai_used(inner);
    let recommendation = if engine.is_entity() {
        let cfg = engine.entity_config().ok_or_else(|| {
            (
                "inference_failed".to_string(),
                "Missing entity config.".to_string(),
            )
        })?;
        let entity_input = EntityInput::from_dump(&latest.state, cfg)
            .map_err(|e| ("inference_failed".to_string(), e.to_string()))?;
        let mut memory = inner.recommend_memory.lock().map_err(|_| {
            (
                "inference_failed".to_string(),
                "recommendation memory lock error".to_string(),
            )
        })?;
        engine.recommend_entity(
            &entity_input,
            &latest.summary,
            &model_id,
            &display,
            Some(&mut memory),
        )
    } else {
        let input = old_input.expect("checked non-entity input");
        engine.recommend(input, &model_id, &display)
    };
    match recommendation {
        Ok(mut rec) => {
            rec.state.highlighted = rec
                .action
                .picks
                .iter()
                .filter(|&&p| p >= 0)
                .map(|&p| p as usize)
                .collect();
            inner.log.log(
                "info",
                &format!(
                    "recommendation: action={} picks={:?} in {:.1} ms",
                    rec.action.action, rec.action.picks, rec.inference_ms
                ),
            );
            trace_write(
                inner,
                &serde_json::json!({
                    "type": "recommendation",
                    "ts": now_ms(),
                    "state_seq": latest.seq,
                    "state_ts": latest.ts,
                    "fingerprint": latest.fingerprint,
                    "decision_fingerprint": latest.decision_fingerprint,
                    "phase": latest.summary.phase,
                    "ante": latest.summary.ante,
                    "round": latest.summary.round,
                    "model_id": rec.model_id,
                    "model_display_name": rec.model_display_name,
                    "action_index": rec.action_index,
                    "action": rec.action,
                    "confidence": rec.confidence,
                    "value": rec.value,
                    "inference_ms": rec.inference_ms,
                    "alternate_action": rec.alternate_action,
                    "reorder_may_matter": latest.input.as_ref().is_some_and(|i| i.reorder_may_matter),
                }),
            );
            Ok(rec)
        }
        Err(e) => Err(("inference_failed".into(), e.to_string())),
    }
}

#[tauri::command]
fn ask_barlo(state: State<'_, AppState>) -> AskResponse {
    let inner = &state.inner;
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    let Some(_paths) = paths else {
        return AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("no_game".into()),
            error: Some("Balatro was not found. Choose its folder in onboarding.".into()),
        };
    };
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    let Some(latest) = latest else {
        let status = inner
            .watch_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "missing".into());
        return AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("no_state".into()),
            error: Some(match status.as_str() {
                "missing" => {
                    "No game state yet. Start a run in Balatro with the Client Bridge Mod installed."
                        .into()
                }
                "error" => {
                    "The state file is unreadable right now; waiting for the game to update it."
                        .into()
                }
                _ => "Waiting for the game state…".into(),
            }),
        };
    };
    match recommend_for_latest(inner, &latest) {
        Ok(rec) => AskResponse {
            ok: true,
            recommendation: Some(rec),
            error_kind: None,
            error: None,
        },
        Err((kind, message)) => AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some(kind),
            error: Some(message),
        },
    }
}

#[tauri::command]
fn get_autoplay_status(state: State<'_, AppState>) -> AutoplayStatus {
    autoplay_status(&state.inner)
}

#[tauri::command]
fn play_move(state: State<'_, AppState>) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let paths = require_paths(inner)?;
    let latest = inner
        .latest
        .lock()
        .ok()
        .and_then(|l| l.clone())
        .ok_or_else(|| "Waiting for game state…".to_string())?;
    let mut ctl = inner
        .autoplay
        .lock()
        .map_err(|_| "autoplay lock poisoned".to_string())?;
    if ctl.in_flight.is_some() {
        return Err("An action is already in progress.".into());
    }
    if ctl.mode != PlayMode::Play {
        return Err("Switch to Play mode first.".into());
    }
    ensure_installed_actions(inner, &paths)?;
    if let Err(msg) = execute_cycle(inner, &paths, &latest, &mut ctl) {
        autoplay_fail(inner, &mut ctl, msg.clone());
        return Err(msg);
    }
    drop(ctl);
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn set_play_mode(state: State<'_, AppState>, mode: String) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let paths = require_paths(inner)?;
    let new_mode = match mode.as_str() {
        "ask" => PlayMode::Ask,
        "play" => PlayMode::Play,
        other => return Err(format!("unknown play mode {other:?}")),
    };
    if new_mode == PlayMode::Play {
        ensure_installed_actions(inner, &paths)?;
    }
    let mut ctl = inner
        .autoplay
        .lock()
        .map_err(|_| "autoplay lock poisoned".to_string())?;
    if new_mode == PlayMode::Play {
        if ctl.mode != PlayMode::Play {
            let _ = std::fs::remove_file(command_path(&paths));
            let _ = std::fs::remove_file(ack_path(&paths));
        }
        ctl.mode = PlayMode::Play;
        ctl.auto_running = false;
        ctl.status = "idle".into();
        ctl.message = None;
        ctl.last_error = None;
        ctl.next_auto_at = None;
        set_mod_actions_allowed(&paths.save_dir, true).map_err(|e| e.to_string())?;
        inner.log.log("info", "play mode: play");
    } else {
        let had_flight = ctl.in_flight.take().is_some();
        ctl.mode = PlayMode::Ask;
        ctl.auto = false;
        ctl.auto_running = false;
        ctl.status = "idle".into();
        ctl.message = None;
        ctl.last_error = None;
        ctl.next_auto_at = None;
        let _ = std::fs::remove_file(command_path(&paths));
        let _ = std::fs::remove_file(ack_path(&paths));
        set_mod_actions_allowed(&paths.save_dir, false).map_err(|e| e.to_string())?;
        if had_flight {
            inner
                .log
                .log("warn", "switched to Ask mode while an action was in flight");
        }
        inner.log.log("info", "play mode: advise");
    }
    drop(ctl);
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn set_auto_play(state: State<'_, AppState>, auto: bool) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let mut ctl = inner
        .autoplay
        .lock()
        .map_err(|_| "autoplay lock poisoned".to_string())?;
    if auto && ctl.mode != PlayMode::Play {
        return Err("Switch to Play mode first.".into());
    }
    if auto {
        let paths = require_paths(inner)?;
        ensure_installed_actions(inner, &paths)?;
        ctl.auto = true;
        if !ctl.auto_running {
            ctl.status = "idle".into();
            ctl.message = None;
            ctl.last_error = None;
            ctl.next_auto_at = None;
        }
    } else {
        ctl.auto = false;
        ctl.auto_running = false;
        ctl.next_auto_at = None;
        let had_flight = ctl.in_flight.take().is_some();
        if let Ok(paths) = require_paths(inner) {
            let _ = std::fs::remove_file(command_path(&paths));
            let _ = std::fs::remove_file(ack_path(&paths));
        }
        ctl.status = "idle".into();
        ctl.message = None;
        if had_flight {
            inner
                .log
                .log("warn", "auto-play turned off while an action was in flight");
        }
    }
    drop(ctl);
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn start_autoplay(state: State<'_, AppState>) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let paths = require_paths(inner)?;
    ensure_installed_actions(inner, &paths)?;
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    if let Some(msg) = action_capability_error(latest.as_ref()) {
        return Err(msg);
    }
    let mut ctl = inner
        .autoplay
        .lock()
        .map_err(|_| "autoplay lock poisoned".to_string())?;
    if ctl.mode != PlayMode::Play {
        return Err("Switch to Play mode first.".into());
    }
    if !ctl.auto {
        return Err("Turn on Auto first.".into());
    }
    if ctl.in_flight.is_some() {
        return Err("An action is already in progress.".into());
    }
    ctl.auto_running = true;
    ctl.status = "idle".into();
    ctl.message = None;
    ctl.last_error = None;
    ctl.next_auto_at = Some(now_ms() + ctl.auto_delay_ms);
    inner.log.log("info", "auto-play started by user");
    drop(ctl);
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn stop_autoplay(state: State<'_, AppState>) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let paths = require_paths(inner)?;
    let mut ctl = inner
        .autoplay
        .lock()
        .map_err(|_| "autoplay lock poisoned".to_string())?;
    ctl.in_flight = None;
    ctl.auto_running = false;
    ctl.status = "stopped".into();
    ctl.message = Some("Stopped.".into());
    ctl.last_error = None;
    ctl.next_auto_at = None;
    let _ = std::fs::remove_file(command_path(&paths));
    let _ = std::fs::remove_file(ack_path(&paths));
    // Stay in Play mode; manual Play next move remains available.
    if ctl.mode == PlayMode::Play {
        set_mod_actions_allowed(&paths.save_dir, true).map_err(|e| e.to_string())?;
    }
    inner.log.log("info", "auto-play stopped by user");
    drop(ctl);
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let safe = url.starts_with("https://")
        && url.len() <= 2048
        && !url
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control());
    if !safe {
        return Err("Refusing to open an unexpected URL.".into());
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", &url]);
        // CREATE_NO_WINDOW: never flash a console window when opening a link.
        c.creation_flags(0x0800_0000);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(&url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&url);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open link: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn import_local_model(
    state: State<'_, AppState>,
    path: String,
) -> Result<InstalledModel, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || import_local_model_inner(&inner, &path))
        .await
        .map_err(|e| format!("import task failed: {e}"))?
}

fn import_local_model_inner(inner: &Inner, path: &str) -> Result<InstalledModel, String> {
    let src = PathBuf::from(path);
    let cfg_path = src.join("model.json");
    let weights_path = src.join("model.safetensors");
    if !src.is_dir() || !cfg_path.is_file() || !weights_path.is_file() {
        return Err("Choose a folder containing model.json and model.safetensors.".into());
    }
    let cfg_text = std::fs::read_to_string(&cfg_path).map_err(|e| e.to_string())?;
    let cfg: serde_json::Value = serde_json::from_str(&cfg_text).map_err(|e| e.to_string())?;
    let display = cfg
        .get("model_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .or_else(|| src.file_name().and_then(|s| s.to_str()).map(str::to_string))
        .unwrap_or_else(|| "Local model".into());
    let folder: String = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let folder = if folder.is_empty() {
        "model".to_string()
    } else {
        folder
    };
    let sha = barlo_core::game::backup::sha256_file(&weights_path).map_err(|e| e.to_string())?;
    let model_id = format!("local-{folder}");
    let revision = format!("local-{}", &sha[..12.min(sha.len())]);
    let installed = inner
        .store
        .install_local_dir(&model_id, &revision, &src, &display)
        .map_err(|e| e.to_string())?;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        settings.selected_model = Some(installed.model_id.clone());
        settings.selected_revision = Some(installed.revision.clone());
    }
    inner.save_settings()?;
    inner.log.log(
        "info",
        &format!(
            "local model imported: {} @ {} from {}",
            installed.model_id, installed.revision, path
        ),
    );
    Ok(installed)
}

#[tauri::command]
fn set_mod_config(state: State<'_, AppState>, enabled: bool, poll_ms: u32) -> Result<(), String> {
    let paths = require_paths(&state.inner)?;
    write_mod_config(&paths.save_dir, enabled, poll_ms).map_err(|e| e.to_string())?;
    state.inner.log.log(
        "info",
        &format!("mod config: enabled={enabled} poll_ms={poll_ms}"),
    );
    Ok(())
}

#[tauri::command]
fn set_auto_delay(state: State<'_, AppState>, delay_ms: u64) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    let delay_ms = delay_ms.min(10_000);
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.auto_delay_ms = delay_ms;
    }
    inner.save_settings()?;
    {
        let mut ctl = inner
            .autoplay
            .lock()
            .map_err(|_| "autoplay lock poisoned".to_string())?;
        ctl.auto_delay_ms = delay_ms;
        if ctl.auto && ctl.auto_running && ctl.in_flight.is_none() {
            ctl.next_auto_at = Some(now_ms() + delay_ms);
        }
    }
    inner
        .log
        .log("info", &format!("auto-play delay: {delay_ms} ms"));
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn get_dev_trace(state: State<'_, AppState>) -> TraceStatus {
    trace_status(&state.inner)
}

#[tauri::command]
fn set_dev_trace(state: State<'_, AppState>, enabled: bool) -> Result<TraceStatus, String> {
    let inner = &state.inner;
    if enabled {
        let path = new_trace_path(&inner.data_dir)?;
        *inner
            .trace
            .lock()
            .map_err(|_| "trace lock poisoned".to_string())? = Some(path.clone());
        inner
            .log
            .log("info", &format!("developer trace: {}", path.display()));
    } else {
        *inner
            .trace
            .lock()
            .map_err(|_| "trace lock poisoned".to_string())? = None;
        inner.log.log("info", "developer trace: off");
    }
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.dev_trace = enabled;
    }
    inner.save_settings()?;
    Ok(trace_status(inner))
}

#[tauri::command]
fn set_auto_run_options(
    state: State<'_, AppState>,
    start_new_runs: bool,
    goes_into_endless: bool,
) -> Result<AutoplayStatus, String> {
    let inner = &state.inner;
    {
        let mut ctl = inner
            .autoplay
            .lock()
            .map_err(|_| "autoplay lock poisoned".to_string())?;
        ctl.start_new_runs = start_new_runs;
        ctl.goes_into_endless = goes_into_endless;
    }
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.auto_start_new_runs = start_new_runs;
        settings.auto_goes_into_endless = goes_into_endless;
    }
    inner.save_settings()?;
    inner.log.log(
        "info",
        &format!(
            "auto options: start_new_runs={start_new_runs} goes_into_endless={goes_into_endless}"
        ),
    );
    Ok(autoplay_status(inner))
}

#[tauri::command]
fn set_ai_runs_count(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let inner = &state.inner;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.ai_runs_count = enabled;
    }
    inner.save_settings()?;
    let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) else {
        return Ok(());
    };
    if paths.save_dir.join("barlo_config.json").is_file() {
        set_mod_ai_runs_count(&paths.save_dir, enabled).map_err(|e| e.to_string())?;
    }
    inner.log.log(
        "info",
        &format!("AI-supported runs count setting: {enabled}"),
    );
    Ok(())
}

#[tauri::command]
fn get_hide_lovely_console(state: State<'_, AppState>) -> bool {
    state
        .inner
        .settings
        .lock()
        .ok()
        .map(|s| s.hide_lovely_console)
        .unwrap_or(true)
}

#[tauri::command]
fn set_hide_lovely_console(
    state: State<'_, AppState>,
    hidden: bool,
) -> Result<Vec<String>, String> {
    let inner = &state.inner;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.hide_lovely_console = hidden;
    }
    inner.save_settings()?;
    let Some(paths) = inner.paths.lock().ok().and_then(|p| p.clone()) else {
        return Ok(Vec::new());
    };
    let Some(manifest) = load_manifest(&inner.data_dir).ok().flatten() else {
        return Ok(Vec::new());
    };
    let configs = steam_userdata_configs_for_game(&paths);
    if disable_console_matches(&configs, STEAM_APP_ID, hidden) {
        inner.log.log(
            "info",
            &format!("hide Lovely console: {hidden} (already applied)"),
        );
        return Ok(Vec::new());
    }
    if defer_lovely_console_until_steam_exits(inner) {
        inner.log.log(
            "info",
            &format!("hide Lovely console: {hidden} (deferred until Steam exits)"),
        );
        return Ok(vec![
            "Steam is running. Close Steam completely and Barlo Client will apply this change automatically."
                .into(),
        ]);
    }
    let warnings = apply_lovely_console_setting(
        &paths,
        &inner.data_dir,
        hidden,
        manifest.steam_launch_options,
    )
    .map_err(|e| e.to_string())?;
    inner.log.log(
        "info",
        &format!(
            "hide Lovely console: {hidden} (warnings: {})",
            warnings.len()
        ),
    );
    Ok(warnings)
}

#[tauri::command]
async fn check_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    manual: Option<bool>,
) -> Result<AppUpdateStatus, String> {
    let inner = state.inner.clone();
    Ok(check_app_update_inner(&app, &inner, manual.unwrap_or(false)).await)
}

#[tauri::command]
async fn install_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateStatus, String> {
    let inner = state.inner.clone();
    if inner
        .downloads
        .lock()
        .map(|d| !d.is_empty())
        .unwrap_or(false)
    {
        return Err(
            "A model download is in progress. Wait for it to finish, then install the update."
                .into(),
        );
    }
    if inner
        .helper_setup
        .lock()
        .map(|rt| rt.running)
        .unwrap_or(false)
    {
        return Err(
            "Client Bridge Mod setup is in progress. Wait for it to finish, then install the update."
                .into(),
        );
    }
    {
        let mut rt = inner
            .app_update
            .lock()
            .map_err(|_| "update lock poisoned".to_string())?;
        if rt.installing {
            return Err("An update is already being installed.".into());
        }
        if rt.checking {
            return Err("An update check is already running.".into());
        }
        rt.installing = true;
        rt.error = None;
        rt.progress = Some(UpdateProgress {
            downloaded: 0,
            total: None,
        });
    }
    let result: Result<String, String> = async {
        let updater = app
            .updater_builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
            return Err("No update is available.".to_string());
        };
        let version = update.version.clone();
        inner.log.log(
            "info",
            &format!(
                "app update install starting: {} -> {}",
                update.current_version, version
            ),
        );
        let progress_inner = inner.clone();
        let progress_app = app.clone();
        let mut downloaded = 0u64;
        let mut last_emit = 0u64;
        update
            .download_and_install(
                move |chunk_len, total| {
                    downloaded = downloaded.saturating_add(chunk_len as u64);
                    if let Ok(mut rt) = progress_inner.app_update.lock() {
                        rt.progress = Some(UpdateProgress { downloaded, total });
                    }
                    if downloaded.saturating_sub(last_emit) >= 256 * 1024
                        || total == Some(downloaded)
                    {
                        last_emit = downloaded;
                        let _ = progress_app
                            .emit("app-update-progress", UpdateProgress { downloaded, total });
                    }
                },
                || {},
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(version)
    }
    .await;
    let mut rt = inner
        .app_update
        .lock()
        .map_err(|_| "update lock poisoned".to_string())?;
    rt.installing = false;
    rt.progress = None;
    match result {
        Ok(version) => {
            rt.installed_version = Some(version.clone());
            rt.available = None;
            rt.error = None;
            rt.last_checked_ms = Some(now_ms());
            drop(rt);
            inner
                .log
                .log("info", &format!("app update installed: v{version}"));
            Ok(app_update_status(&inner))
        }
        Err(error) => {
            rt.error = Some(error.clone());
            drop(rt);
            inner
                .log
                .log("warn", &format!("app update install failed: {error}"));
            Err(error)
        }
    }
}

#[tauri::command]
fn dismiss_app_update(state: State<'_, AppState>) -> Result<AppUpdateStatus, String> {
    let inner = &state.inner;
    let version = inner
        .app_update
        .lock()
        .ok()
        .and_then(|rt| rt.available.as_ref().map(|u| u.version.clone()));
    if let Some(version) = version {
        {
            let mut settings = inner
                .settings
                .lock()
                .map_err(|_| "settings lock poisoned".to_string())?;
            settings.dismissed_update_version = Some(version);
        }
        inner.save_settings()?;
        if let Ok(mut rt) = inner.app_update.lock() {
            rt.available = None;
        }
    }
    Ok(app_update_status(inner))
}

#[tauri::command]
fn set_auto_check_updates(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AppUpdateStatus, String> {
    let inner = &state.inner;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        settings.auto_check_updates = enabled;
    }
    inner.save_settings()?;
    Ok(app_update_status(inner))
}

#[tauri::command]
fn restart_app(app: AppHandle) {
    app.restart();
}

#[tauri::command]
async fn cleanup_all(state: State<'_, AppState>) -> Result<CleanupReport, String> {
    let inner = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || cleanup_all_inner(&inner))
        .await
        .map_err(|e| format!("cleanup task failed: {e}"))?
}

#[tauri::command]
fn get_logs(state: State<'_, AppState>) -> String {
    state.inner.log.read_all()
}

#[tauri::command]
fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state.inner.shutdown.store(true, Ordering::Relaxed);
    app.exit(0);
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let data_dir = app_data_dir(app.handle());
            let inner = Arc::new(
                Inner::new(data_dir)
                    .map_err(|e| Box::<dyn std::error::Error>::from(std::io::Error::other(e)))?,
            );
            // Do the Steam launch-option sync after startup rather than blocking
            // window creation on filesystem/process work.
            let console_inner = inner.clone();
            std::thread::spawn(move || apply_lovely_console_on_startup(&console_inner));
            // Auto-install/upgrade the Client Bridge Mod + Lovely once Balatro
            // has been found; no user install choice.
            maybe_start_helper_setup(&inner);
            let update_app = app.handle().clone();
            let update_inner = inner.clone();
            tauri::async_runtime::spawn(async move {
                let auto_check = update_inner
                    .settings
                    .lock()
                    .ok()
                    .map(|s| s.auto_check_updates)
                    .unwrap_or(true);
                if auto_check {
                    let _ = check_app_update_inner(&update_app, &update_inner, false).await;
                }
            });
            let app_state = AppState {
                inner: inner.clone(),
            };
            app.manage(app_state);
            let handle = app.handle().clone();
            let watcher_inner = inner.clone();
            std::thread::spawn(move || watcher_loop(watcher_inner));
            let autoplay_inner = inner.clone();
            std::thread::spawn(move || autoplay_loop(autoplay_inner));
            // Fetch the registry in the background so startup stays instant
            // and offline launches use the cached copy.
            let registry_inner = inner.clone();
            let _ = handle;
            std::thread::spawn(move || {
                let _ = refresh_registry_impl(&registry_inner);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            get_state,
            get_dashboard,
            refresh_registry,
            dismiss_update,
            set_game_dir,
            install_companion_mod,
            uninstall_companion_mod,
            get_mod_health,
            launch_game_lovely,
            download_model_cmd,
            cancel_model_download,
            delete_model,
            select_model,
            import_local_model,
            ask_barlo,
            get_autoplay_status,
            play_move,
            set_play_mode,
            set_auto_play,
            start_autoplay,
            stop_autoplay,
            set_auto_delay,
            set_auto_run_options,
            set_ai_runs_count,
            get_dev_trace,
            set_dev_trace,
            get_hide_lovely_console,
            set_hide_lovely_console,
            open_url,
            set_mod_config,
            check_app_update,
            install_app_update,
            dismiss_app_update,
            set_auto_check_updates,
            restart_app,
            cleanup_all,
            get_logs,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running Barlo Client");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_helper_suppression_defaults_and_round_trips() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.helper_auto_suppressed);
        assert!(old.hide_lovely_console);
        let suppressed: Settings =
            serde_json::from_str(r#"{"helper_auto_suppressed": true}"#).unwrap();
        assert!(suppressed.helper_auto_suppressed);
        let json = serde_json::to_string(&suppressed).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert!(back.helper_auto_suppressed);
    }

    #[test]
    fn helper_setup_error_classification() {
        let (kind, msg) = classify_helper_setup_error(
            "mod install error: refusing to overwrite existing non-Lovely file /x/winmm.dll",
            &[],
        );
        assert_eq!(kind, "conflict");
        assert!(msg.contains("Client Bridge Mod"));
        let conflict = vec![PathBuf::from("/game/winmm.dll")];
        let (kind, msg) = classify_helper_setup_error("whatever", &conflict);
        assert_eq!(kind, "conflict");
        assert!(msg.contains("/game/winmm.dll"));
        assert!(msg.contains("Lovely"));
        let (kind, _) =
            classify_helper_setup_error("network error: download https://x: offline", &[]);
        assert_eq!(kind, "offline");
        let (kind, msg) =
            classify_helper_setup_error("I/O error: Permission denied (os error 13)", &[]);
        assert_eq!(kind, "io_locked");
        assert!(msg.contains("Close Balatro"));
        let (kind, _) = classify_helper_setup_error("some unexpected failure", &[]);
        assert_eq!(kind, "other");
    }

    #[test]
    fn settings_update_fields_have_safe_defaults() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.auto_check_updates);
        assert!(old.dismissed_update_version.is_none());
        assert!(!old.auto_start_new_runs);
        assert!(!old.auto_goes_into_endless);
        assert!(!old.ai_runs_count);
        let parsed: Settings = serde_json::from_str(
            r#"{"auto_check_updates": false, "dismissed_update_version": "1.2.0", "auto_start_new_runs": true, "auto_goes_into_endless": true, "ai_runs_count": true}"#,
        )
        .unwrap();
        assert!(!parsed.auto_check_updates);
        assert_eq!(parsed.dismissed_update_version.as_deref(), Some("1.2.0"));
        assert!(parsed.auto_start_new_runs);
        assert!(parsed.auto_goes_into_endless);
        assert!(parsed.ai_runs_count);
        let json = serde_json::to_string(&parsed).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert!(back.auto_start_new_runs);
        assert!(back.auto_goes_into_endless);
        assert!(back.ai_runs_count);
    }

    #[test]
    fn autoplay_run_options_default_off() {
        let settings = Settings::default();
        assert!(!settings.auto_start_new_runs);
        assert!(!settings.auto_goes_into_endless);
        let ctl = AutoplayController::default();
        assert!(!ctl.start_new_runs);
        assert!(!ctl.goes_into_endless);
    }

    #[test]
    fn lovely_console_notice_only_when_mismatched_and_steam_running() {
        assert!(lovely_console_notice_for(false, true).is_some());
        assert!(lovely_console_notice_for(true, true).is_none());
        assert!(lovely_console_notice_for(false, false).is_none());
        assert!(lovely_console_notice_for(true, false).is_none());
    }

    #[test]
    fn helper_restart_banner_only_shows_for_running_old_or_unrestarted_mod() {
        assert!(helper_needs_restart("ready", true, false, false, true));
        assert!(helper_needs_restart("ready", true, false, true, false));
        // Balatro closed: no restart banner.
        assert!(!helper_needs_restart("ready", false, false, false, true));
        // Current mod already running: no banner even after a transient error.
        assert!(!helper_needs_restart("ready", true, true, false, true));
        // Restarted into a challenge run (state error) after the install was
        // acknowledged: no banner.
        assert!(!helper_needs_restart("ready", true, false, false, false));
        assert!(!helper_needs_restart(
            "installing",
            true,
            false,
            false,
            true
        ));
    }

    #[test]
    fn ai_used_marker_is_written_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths {
            game_dir: dir.path().join("game"),
            mods_dir: dir.path().join("mods"),
            save_dir: dir.path().to_path_buf(),
            platform: Platform::Linux,
            via_proton: false,
        };
        write_ai_used_marker(&paths).unwrap();
        let text = std::fs::read_to_string(ai_used_path(&paths)).unwrap();
        let ts: u64 = text.parse().unwrap();
        assert!(ts > 0);
        assert!(!paths.save_dir.join("barlo_ai_used.barlo-tmp").exists());
    }

    #[test]
    fn state_file_mod_version_reads_wrapper_even_for_rejected_dump() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths {
            game_dir: dir.path().join("game"),
            mods_dir: dir.path().join("mods"),
            save_dir: dir.path().to_path_buf(),
            platform: Platform::Linux,
            via_proton: false,
        };
        assert_eq!(state_file_mod_version(&paths), None);
        std::fs::write(
            paths.save_dir.join("barlo_state.json"),
            r#"{"seq":1,"ts":2,"mod_version":"0.5.2","state":{"challenge":"c_omelette_1"}}"#,
        )
        .unwrap();
        assert_eq!(state_file_mod_version(&paths).as_deref(), Some("0.5.2"));
        std::fs::write(paths.save_dir.join("barlo_state.json"), "not json").unwrap();
        assert_eq!(state_file_mod_version(&paths), None);
    }

    #[test]
    fn read_saved_game_dir_handles_missing_and_present_values() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_saved_game_dir(dir.path()), None);
        std::fs::write(
            dir.path().join("settings.json"),
            r#"{"game_dir": "  /games/Balatro  "}"#,
        )
        .unwrap();
        assert_eq!(
            read_saved_game_dir(dir.path()),
            Some(PathBuf::from("/games/Balatro"))
        );
        std::fs::write(dir.path().join("settings.json"), r#"{"game_dir": ""}"#).unwrap();
        assert_eq!(read_saved_game_dir(dir.path()), None);
        std::fs::write(dir.path().join("settings.json"), "not json").unwrap();
        assert_eq!(read_saved_game_dir(dir.path()), None);
    }
}
