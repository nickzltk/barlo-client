# Automatic Balatro helper setup — implementation plan

_Status: implemented 2026-12-24 (tasks 1–5 done; real-game re-verification
pending). UI name per product decision: **Client Bridge Mod**. This supersedes
the "Install companion mod" step in `PLAN.md` §5.5 and the optional "models
only" framing in §7.8._

## 1. Goal

Once Barlo finds the user's Balatro folder, it sets up everything the game
needs in one automatic step, with no install/decline choice:

- the pinned Lovely loader (reused if already present, never overwritten),
- the bundled companion mod (`Mods/barlo-client/`),
- existing safety behavior (backups, restore, non-Lovely conflict refusal,
  Steam console option, Linux/Proton handling).

The user only sees:

1. **Setting up your Balatro helper…** (brief progress card while it runs).
2. **Ready — restart Balatro completely** (or an actionable error with Retry).
3. Normal Play screen.

"Companion mod" stays the internal/doc term; the UI uses **"Balatro helper"**.

## 2. Non-goals / constraints

- **Do not remove the companion mod architecture.** Reading a running Balatro
  without an in-game Lua component means memory reading/DLL hooking, already
  rejected in `PLAN.md` §2. Lovely + the Lua mod still exist under the hood.
- **Do not move game-folder writes into the OS installer.** Game-path
  discovery (Steam libraries, Proton prefixes, manual folder, macOS app
  bundle) and conflict handling already live in the app and must keep working
  if Balatro is installed after Barlo. Setup stays a first-launch/on-detection
  step.
- **No changes** to model/registry/inference/autoplay protocols, the vendored
  sim, or the mod's state dump or action files.
- **Keep the guardrails**: one-line disclosure of what is added and how to
  undo it, backup + restore, never overwrite/downgrade an existing external
  Lovely or Steamodded, refuse a non-Lovely `winmm.dll`, no admin rights.
- **Models tab stays available** without Balatro; only the "models only"
  *choice* on the setup screen goes away.

## 3. Target UX

### 3.1 Onboarding — no Balatro found yet

- Keep the existing find-game flow (auto-detect, Browse, manual path).
- Replace the 3-step "What the companion mod does" card with a short,
  non-technical disclosure, e.g.:

  > **Automatic game setup.** When Balatro is found, Barlo adds the
  > community-standard Lovely loader and a small read-only helper to your
  > Balatro folder. Backups are kept and uninstalling restores everything.
  > The helper never plays for you unless you turn on Barlo plays.

- Remove the **"I don't have Balatro — just browse models"** button. Replace
  with a muted hint: "Don't have Balatro? You can still browse models in the
  Models tab." (sidebar navigation is already there).
- Selecting a folder (`set_game_dir`) or startup auto-detection that finds
  Balatro immediately starts setup; there is no Install button.

### 3.2 Setup in progress (Play and Setup)

- Show a compact status card:
  - "Setting up your Balatro helper…" (+ game directory, optional spinner).
  - "Adding the Lovely loader and read-only helper. Backups are kept;
    uninstall restores everything." + **Details** link to Setup.
- No buttons while running. Hide/disable Repair and Uninstall during install.

### 3.3 Setup succeeded

- Play view (when no state yet): "Balatro helper is ready. Restart Balatro
  completely, start a run, and press Ask Barlo." Keep a dismissible/one-time
  success notice ("Added Balatro helper. Backups kept; uninstall restores
  everything." + Details link).
- If an old mod version or old install is detected from a stale state dump
  (`state.mod_version != installed`), add the restart reminder prominently
  ("Balatro is still running the old helper — fully close and reopen it").
- Setup tab shows status **Ready** and `Using existing Lovely install
  (Steamodded detected)` when applicable.

### 3.4 Setup failed / needs user action

Show a plain-language card with one action and a Details link:

| Case | Message | Action |
|---|---|---|
| Non-Lovely file at injector path (e.g. `winmm.dll`) | "Barlo can't add the helper because the file `<path>` is already there and isn't Lovely. Rename/remove it, then retry." | **Retry** + Details |
| Offline / Lovely download failed | "Couldn't download the Lovely loader. Check your internet connection, then retry." | **Retry** + Details |
| Game folder not writable / file locked (e.g. Balatro or Steam still open) | "Couldn't write to the Balatro folder. Close Balatro completely and retry." | **Retry** + Details |
| Any other install error | Friendly summary + raw detail in Details/log | **Retry** + Details |

Rules:

- Failure is **not** persisted as "suppressed"; a manual **Retry** works
  immediately, and the app may try again once on next launch.
- Do not auto-retry in a loop within one app session. One automatic attempt
  per game folder/version per launch.
- A conflict writes nothing (existing preflight behavior).

### 3.5 Explicit uninstall / repair (Setup tab)

- Consolidate the current "Lovely" card into one **Balatro helper** card:
  - badge: Ready / Setting up… / Needs attention / Not installed;
  - one-liner + existing-Lovely/Steamodded note;
  - **Repair / reinstall helper** (also recovers from errors and re-enables
    auto setup);
  - **Uninstall & restore backups** (confirm text updated: removes Barlo's
    helper + Lovely files and restores backups; external Lovely/Steamodded
    untouched);
  - macOS **Launch Balatro (Lovely)** when installed (unchanged);
  - move **Hide Lovely console on Balatro startup** and the Lovely/version/
    managed-files details under a collapsed **Advanced / Details** section.
- Explicit uninstall **opts out of automatic reinstall** (`Settings` flag), so
  Uninstall is not immediately undone by the next poll/launch. Switching game
  folder or pressing Repair/Reinstall re-enables automatic behavior.
- If the user uninstalled, Play/Setup shows a simple "Balatro helper is not
  installed" card with **Set up Balatro helper** (the only manual install
  entry point).

## 4. Backend design

### 4.1 Core: pure setup check

Add to `crates/barlo-core/src/game/install.rs` a small testable assessment
(reusing `mod_health` / `detect_lovely`):

```rust
pub struct HelperSetupCheck {
    pub needs_install: bool,      // missing mod dir, missing Lovely, hash mismatch, old mod version
    pub current_version: bool,    // installed mod version == bundled MOD_VERSION
    pub conflict_files: Vec<PathBuf>,
    pub mod_dir_present: bool,
    pub lovely_present: bool,
    pub mod_version: Option<String>,
}
pub fn helper_setup_check(paths: &GamePaths, app_data_dir: &Path) -> HelperSetupCheck;
```

- `needs_install` is true when `!mod_health.installed` OR installed mod version
  is older than / different from the bundled `MOD_VERSION` (auto-upgrade old
  mod 0.1.0 -> 0.2.0) OR missing Lovely file/hash mismatch.
- A newer-than-bundled mod version (dev/manual) is left alone.
- Conflict files are surfaced separately so the backend/UI can produce the
  conflict message without string-matching errors. Keep `mod_health` as the
  source for health/issue display.

### 4.2 App state (`src-tauri/src/lib.rs`)

**Settings** (additive, `serde(default)` so old `settings.json` loads):

- `helper_auto_suppressed: bool` (default `false`) — set on explicit
  uninstall; cleared on explicit Repair/Reinstall or when the game folder is
  changed.

**Runtime** on `Inner`:

- a single setup mutex/atomic guard (no concurrent installs; uninstall waits
  or returns "setup in progress");
- in-memory `HelperSetupState` (`phase`, `report`, structured `error_kind`,
  friendly `message`, raw `error`, `attempted_key`) — not persisted;
- `attempted_key = game_dir + bundled mod version + lovely version` prevents
  repeated auto attempts in one session while still retrying after relaunch
  or an app/mod-version update.

**Automatic trigger:**

- `maybe_start_helper_setup(inner: Arc<Inner>)`:
  1. return if no paths, if suppressed, if already running, or if
     `helper_setup_check` says no install needed;
  2. return if `attempted_key` equals the current key;
  3. mark running + key, spawn blocking thread running the existing
     `install_companion_mod_inner` (which already does Lovely download/reuse,
     mod install, backups, console option, autoplay cleanup);
  4. record success report or classify failure (`conflict` / `offline` /
     `io_locked` / `other`) from the core check + error.
- Call it from:
  - app startup after `Inner::new` (background thread, like the console sync);
  - after a successful `set_game_dir` (clear suppression if folder changed,
    reset state, then trigger);
  - nothing on `get_dashboard` (keep it a pure getter).
- Keep `install_companion_mod` as the explicit repair/reinstall command:
  clears suppression, resets error/attempt, runs install (blocks on the same
  guard), updates state.
- `uninstall_companion_mod`: after successful uninstall set
  `helper_auto_suppressed = true`, clear helper report/error, save settings.
- `set_game_dir`: when manual path differs from previous, clear
  `helper_auto_suppressed`, reset helper state, then `maybe_start_helper_setup`.

**Dashboard response** gains:

```ts
helper_setup: {
  phase: "idle" | "installing" | "ready" | "error" | "suppressed" | "no_game",
  needs_restart: bool,
  auto: bool,
  suppressed: bool,
  error_kind: "conflict" | "offline" | "io_locked" | "other" | null,
  message: string | null,
  error: string | null,
  report: InstallReport | null, // last report this session
}
```

- `phase == ready` when no setup running/error and `mod_health` is current;
  `needs_restart` = a setup succeeded this session (or state dump reports a
  different/old mod version) and no state dump with the current mod version
  has been seen yet.
- Keep `mod_health` and `managed_files` fields as-is for Setup details/tests.

**Logging:** log auto-setup skip reason, start, success (hashes/version) and
failure category; never log unrelated file contents. Errors remain in
`get_logs`.

**Note on Windows file locks:** writing `winmm.dll` while Balatro is running
can fail with an OS sharing/permission error. Classify that as `io_locked`
with "Close Balatro completely and retry"; never write while in doubt.

## 5. Frontend changes (`ui/app.js`, `ui/styles.css`)

- `S` state: replace one-shot `S.installReport` usage with dashboard
  `helper_setup` (+ local busy flag), or keep last report only for Setup
  details.
- Remove `installModCardHtml` (old "Balatro found ✓ / Install companion mod")
  and the onboarding "browse models" button.
- Add render helpers:
  - `helperSetupCardHtml(dash)` — installing / error / suppressed / ready
    states shared by Play and Setup;
  - update `playView()` gate: no paths → onboarding; installing/error/
    suppressed → helper status card; ready → existing Play view;
  - update `setupView()` to the consolidated **Balatro helper** card with
    Advanced details;
  - Play top waiting copy uses "helper" wording; add restart notice when
    `helper_setup.needs_restart`.
- Actions:
  - `retryHelperSetup` / `repairHelper` → invoke `install_companion_mod`
    (rename label only in UI; keep Tauri command names stable or add thin
    aliases);
  - `uninstallMod` updated confirm copy;
  - poll faster (e.g. 1 s) while `helper_setup.phase === "installing"` or
    emit a `helper-setup` event; otherwise existing 2.5 s dashboard poll is
    fine.
- Copy sweep in `ui/app.js`: replace "companion mod" / "Reinstall the
  companion mod in Setup" / "Please install the 'Lovely' mod" with "Balatro
  helper" and "Repair the helper in Setup"; keep "Lovely" named where it is
  genuinely the loader (roster/detail text). Toasts: "Balatro helper
  installed — restart Balatro completely." (include any warnings).
- `ui/styles.css`: progress/error/ready card styles; no new dependencies.

## 6. Files to touch

- `crates/barlo-core/src/game/install.rs` — `HelperSetupCheck` +
  `helper_setup_check`; unit/integration tests.
- `src-tauri/src/lib.rs` — settings flag, runtime state/guard, auto trigger
  from startup and `set_game_dir`, explicit install/uninstall updates,
  `Dashboard.helper_setup`, logging.
- `ui/app.js`, `ui/styles.css` — onboarding/setup/play flow and copy.
- Tests:
  - `crates/barlo-core/tests/mod_install.rs` (or a new
    `tests/helper_setup.rs`): check classification (missing mod, missing
    Lovely, hash mismatch, old version, current, conflict, external
    Lovely+Steamodded).
  - Rust tests around settings serde default backwards compatibility and
    suppression clear/set logic (pure helper in `lib.rs` or core).
- Docs after implementation: `PLAN.md` (§5.1 / §5.5 / §7.8 / §14 remove
  "Install companion mod?" choice; document automatic setup + suppression),
  `README.md` (feature bullets), `docs/PROGRESS.md`, `docs/CLEAN_INSTALL_CHECKLIST.md`
  (§A.4/B.4: automatic install, no offered choice; failure/Retry; uninstall
  suppresses auto reinstall; Repair restores it), `scripts/clean_vm_checklist.md`.

## 7. Test plan

### Automated

- `cargo test -p barlo-core`:
  - `helper_setup_check`: fresh install needs setup; current install does
    not; old mod version triggers upgrade; hash mismatch triggers repair;
    external Lovely + Steamodded is NOT flagged as conflict; non-Lovely
    `winmm.dll` is reported in `conflict_files`;
  - reuse/extend existing `mod_install` tests to assert conflict writes
    nothing and external Lovely files keep their bytes/source.
- Backend unit tests (where feasible without a Tauri runtime): settings
  default load for old JSON; suppression set on uninstall decision and
  cleared on repair/path change; attempted-key prevents same-session retry.
- `cargo fmt --all -- --check`,
  `cargo clippy -p barlo-core -p barlo-client --all-targets -- -D warnings`,
  `cargo check -p barlo-client`, existing `mod_install` suite + parity
  unaffected.

### Manual / real-game

- Fresh app data + game folder with no Lovely/mod → launch app → helper
  installs automatically with no button; restart Balatro; state dumps appear
  and recommendations work. Repeat on Linux/Proton and Windows if available.
- Existing Steamodded/Lovely install → auto setup adds only the mod; Lovely
  bytes untouched; uninstall leaves Lovely/Steamodded intact.
- Non-Lovely `winmm.dll` present → clear conflict card, nothing written,
  Retry after renaming file succeeds.
- Offline first run (no cached Lovely) → offline error card; Retry after
  reconnect succeeds; no retry loop in the same session.
- Explicit Uninstall → Play/Setup show "not installed" + **Set up Balatro
  helper**; relaunch app → stays uninstalled (no auto reinstall); Repair
  reinstalls.
- Change game folder → auto setup runs for the new folder.
- Update checklist docs and record results.

## 8. Decisions (defaults proposed)

- UI name: **"Client Bridge Mod"** (per product decision; docs keep "companion mod" internally).
- Disclosure: non-blocking progress/ready card with one-line
  what/why/undo + Details link (no blocking modal, no install button).
- Auto-upgrade: when the app ships a newer bundled mod, automatically update
  an installed helper (unless the user explicitly uninstalled it).
- Suppression: explicit uninstall opts out of auto reinstall; Repair or
  choosing a game folder re-enables it.
- Timing: first launch / game detection in the app (not the OS installer).

## 9. Task list

1. [x] Core: `helper_setup_check` + tests.
2. [x] Backend: settings flag, runtime setup state/guard, auto trigger on
   startup + `set_game_dir`, explicit repair/uninstall behavior,
   `Dashboard.helper_setup`, logging.
3. [x] UI: onboarding/setup/play flow, remove install choice and "browse
   models" button, consolidated Client Bridge Mod card (with the requested
   disclosure line), copy sweep, error/retry panel.
4. [x] Tests/lint: core + backend tests, fmt/clippy/Tauri check.
5. [x] Docs: update PLAN/README/PROGRESS/checklists.
6. [ ] Manual verification (Linux/Proton + Windows dev machine) and record
   results in PROGRESS.
