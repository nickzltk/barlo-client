# Barlo Client

Desktop app for the [Barlo](https://github.com/nickzltk/barlo) Balatro AI:

- download and switch between published Barlo models
- read your running Balatro game (advisor-first **Client Bridge Mod**, set up
  automatically with Lovely when Balatro is found; optional opt-in **Play**
  mode can execute the recommended move, default off)
- press **Ask** for the selected model's recommended play in plain words
- lightweight: Tauri 2 + Rust, CPU `candle` inference, no Python/torch needed at runtime

Targets: Windows and Linux for now (Tauri app + automatically installed Client
Bridge Mod/Lovely; macOS code exists but is unverified and not in the release
matrix yet), no terminal, no admin rights, unsigned v1.0 with GUI-only
first-launch steps (see `PLAN.md` §5.6).

**Status: building (Phase 0 feasibility complete, Phase 1 MVP in progress).**
See [`docs/PROGRESS.md`](docs/PROGRESS.md) for the precise checklist and
[`PLAN.md`](PLAN.md) for the full architecture and roadmap.

## Model/client compatibility protocol (must-read before model/schema changes)

The client must **never run a model it does not fully understand**. A clear
"update required / unsupported model" message is always preferred over a
mismatched recommendation.

- **Old client + new model:** must be rejected before download/load. Shipped
  clients only enforce `format` and `min_client_version`; any incompatible
  model must bump one of those gates (new `model.json` fields are invisible to
  old clients). Keep cached compatible revisions usable and prompt an update.
- **New client + old model:** support old observation/action/environment
  schemas through explicit versioned encoders/decoders/simulator paths with
  parity tests, or refuse the old model explicitly — never reinterpret it under
  new semantics.
- **Never pad/truncate/drop inputs or guess actions.** Validate the manifest,
  tensor shapes/dtypes, observation length, action mask/count/names and decoder
  before inference; unknown action/changed legality = hard error.
- **Contract changes** — new observation fields (e.g. `last_tarot_planet`),
  new actions, changed legality/phase rules (e.g. cash-out tarot/planets),
  stateful models or new architectures — require a `barlo/CONTRACTS.md` version
  bump and client support released **before** any model depending on them is
  published. Smaller same-family models (`d_model`/`layers`/`heads`) are config
  variants only once the client is fully config-driven and shape-validated.
- Full client rules: [`PLAN.md`](PLAN.md) §6.1 and [`AGENTS.md`](AGENTS.md);
  canonical cross-repo protocol:
  [`barlo/CONTRACTS.md`](https://github.com/nickzltk/barlo/blob/main/CONTRACTS.md).

## What works today

- `vendor/antezero-sim`: upstream AnteZero simulator (pinned commit
  `4475dadcdebca50653143f1a6d8185f82c69ddc3`, MIT) with one added method,
  `BalEnv::from_game`, to build the exact 8,282-float observation from a live
  state dump without taking an action, and the `REORDER_HAND` action
  (`barlo-env-v2`), which only models of format `barlo-safetensors-v3` use.
- `crates/barlo-core`:
  - state file watcher (lock/seq/stale/corrupt-retry/size-cap) and friendly
    observation decoder
  - full `candle` port of the Barlo policy transformer + 5-step card picker +
    HandMasker; verified **100% matching greedy actions and picks** against the
    upstream torch policy on 960 decisions across all game phases (43-state
    smoke fixture in `tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl`)
  - signed model registry (Ed25519/Minisign verified against an embedded public
    key before parsing, including cached offline/304 copies), strict registry
    schema validation, resumable exact-size + SHA-256 verified downloads of both
    `model.safetensors` and `model.json` (size-capped), per-revision storage with
    ready-marker/registry verification before select/load, update tracker
  - path detection (Steam/Proton), automatic Lovely v0.10.0 + Client Bridge Mod
    setup with backups/restore (no install choice; Error/Retry states, explicit
    uninstall opts out of auto-reinstall until Repair), health check, local
    rotating logs
- `mod/barlo-client/`: Lovely-only Lua companion mod v0.4.0 (UI name: Client
  Bridge Mod; no Steamodded), read-only in Advise mode. Writes an atomic
  `barlo_state.json` wrapper at settled decision points, including win/game-over
  control screens; optional opt-in **Play** mode accepts bounded one-shot action
  commands from the client (`barlo_cmd.json`/`barlo_cmd_ack.json`) after explicit
  user selection, including Endless Mode and starting a new run. By default a
  run stops counting toward the profile/unlocks/achievements as soon as the AI
  plays a move in it (opt-in setting to let AI-supported runs count). Syntax/smoke,
  action-module and profile-guard tests run with LuaJIT; real-game Play execution
  is still pending manual verification.
- Developer trace (optional, Settings): appends JSONL state/recommendation/action
  records to `<app data>/traces/trace-*.jsonl` for offline replay in
  `barlo-internal`; off by default.
- `src-tauri/` + `ui/`: Tauri 2 shell and plain HTML/CSS/JS UI with onboarding,
  dashboard + Ask button, recommendation panel with highlighted cards, model
  manager, setup/health, settings/logs, error states, update notifications,
  signed in-app auto-updates (Tauri updater + `latest.json`), and clean
  in-app/OS-uninstall cleanup.
- `.github/workflows/`: CI (fmt, clippy, tests, Tauri check), blocking parity
  gate, unsigned installer release workflow.

## Known gaps / next steps

- Model export, publishing and registry signing live in the public
  [`nickzltk/barlo`](https://github.com/nickzltk/barlo) repo
  (`scripts/export_inference.py`, `scripts/publish_model.py`,
  `scripts/sign_registry.py`, `models/registry.json.minisig`). The live
  `models/registry.json` now carries the v1.1 `safetensors_*`/`model_json_*`/
  `format` fields and all published models download and load directly from it.
- Real-game validation of the companion mod (Lovely + Balatro 1.0.1o) still
  needs a manual test on a machine with Balatro — see Phase 0 item 3 in
  `PLAN.md`. Play mode (Client Bridge Mod 0.4.0) has unit/Lua/fake-channel tests
  but still needs the real-game autoplay checklist (`docs/AUTOPLAY_PLAN.md`).
- Auto-update code/release workflow is implemented (`tauri-plugin-updater`,
  `plugins.updater`, signed updater artifacts + generated `latest.json`,
  Settings/banner UI). One-time setup: keep the generated private key
  `~/.tauri/barlo-updater.key` in GitHub secret `TAURI_SIGNING_PRIVATE_KEY`
  (public key is already in `tauri.conf.json`); verify a real vN → vN+1 update
  before release. OS code signing is still deferred (unsigned build warnings
  remain).
- Platform installers are built by CI; only Linux `cargo check` was run in the
  initial build environment.

## Development quick start

```bash
# core tests (Lua smoke test needs luajit; otherwise it skips)
cargo test -p barlo-core

# optional: golden inference parity against a real exported model
# (exporter lives in the barlo repo: github.com/nickzltk/barlo)
python /path/to/barlo/scripts/export_inference.py /path/to/model.pt --out /tmp/barlo-model
BARLO_TEST_MODEL_DIR=/tmp/barlo-model cargo test -p barlo-core --test parity -- --nocapture

# check lint/format and the Tauri shell
cargo fmt --all -- --check
cargo clippy -p barlo-core -p barlo-client --all-targets -- -D warnings
cargo check -p barlo-client

# run the desktop app (needs the Tauri CLI and Linux webkit2gtk dev packages)
npm install -g @tauri-apps/cli@^2
tauri dev
```

The UI lives in `ui/` as static files; there is no Node build step.

See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for licenses and
attribution.
