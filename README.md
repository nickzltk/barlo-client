# Barlo Client

Desktop app for the [Barlo](https://github.com/nickzltk/barlo) Balatro AI:

- download and switch between published Barlo models
- read your running Balatro game (read-only companion mod)
- press **"What would Barlo do?"** for the model's recommended play in plain words
- lightweight: Tauri 2 + Rust, CPU `candle` inference, no Python/torch needed at runtime

Targets: Windows, macOS, Linux (Tauri app + auto-installed read-only companion
mod), no terminal, no admin rights, unsigned v1.0 with GUI-only first-launch
steps (see `PLAN.md` §5.6).

**Status: building (Phase 0 feasibility complete, Phase 1 MVP in progress).**
See [`docs/PROGRESS.md`](docs/PROGRESS.md) for the precise checklist and
[`PLAN.md`](PLAN.md) for the full architecture and roadmap.

## What works today

- `vendor/antezero-sim`: upstream AnteZero simulator (pinned commit
  `4475dadcdebca50653143f1a6d8185f82c69ddc3`, MIT) with one added method,
  `BalEnv::from_game`, to build the exact 8,282-float observation from a live
  state dump without taking an action.
- `crates/barlo-core`:
  - state file watcher (lock/seq/stale/corrupt-retry/size-cap) and friendly
    observation decoder
  - full `candle` port of the Barlo policy transformer + 5-step card picker +
    HandMasker; verified **100% matching greedy actions and picks** against the
    upstream torch policy on 960 decisions across all game phases (43-state
    smoke fixture in `tests/data/golden_fixture.jsonl`)
  - model registry validation, ETag-cached fetches with offline fallback,
    resumable SHA-256-verified downloads, per-revision storage, update tracker
  - path detection (Steam/Proton), Lovely v0.10.0 install with backups/restore,
    companion mod install/health/uninstall, local rotating logs
- `mod/barlo-client/`: Lovely-only read-only Lua companion mod (no Steamodded).
  Writes an atomic `barlo_state.json` wrapper at settled decision points.
  Syntax/smoke checked with LuaJIT; **not yet run inside a real Balatro copy**
  (Phase 0 item 3 on a machine with the game).
- `src-tauri/` + `ui/`: Tauri 2 shell and plain HTML/CSS/JS UI with onboarding,
  dashboard + Ask button, recommendation panel with highlighted cards, model
  manager, setup/health, settings/logs, error states, update notifications.
- `.github/workflows/`: CI (fmt, clippy, tests, Tauri check), blocking parity
  gate, unsigned installer release workflow.
- `scripts/export_inference.py`: exports `model.pt` to client `model.safetensors`
  + `model.json` (also proposed for the public `barlo` repo, PLAN §8).

## Known gaps / next steps

- The public `nickzltk/barlo` registry does not yet include the v1.1
  `safetensors_*` fields, so downloadable registry models show "update
  app/registry" until the §8 changes land. For local development use
  **Models → Import local model folder…** with the output of
  `scripts/export_inference.py`.
- Real-game validation of the companion mod (Lovely + Balatro 1.0.1o) still
  needs a manual test on a machine with Balatro — see Phase 0 item 3 in
  `PLAN.md`.
- Signed auto-update (Tauri updater + minisign keys) and code signing are
  Phase 2; `scripts/gen_keys.sh` and `scripts/make_release.sh` are ready.
- Platform installers are built by CI; only Linux `cargo check` was run in the
  initial build environment.

## Development quick start

```bash
# core tests (Lua smoke test needs luajit; otherwise it skips)
cargo test -p barlo-core

# optional: golden inference parity against a real exported model
python scripts/export_inference.py /path/to/model.pt --out /tmp/barlo-model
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
