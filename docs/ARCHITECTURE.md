# Architecture

## Components

- **Barlo Client** (`src-tauri/`, `crates/barlo-core/`, `ui/`): Tauri desktop
  app, model registry/downloads, state watcher, inference, autoplay planning,
  and UI.
- **Client Bridge Mod** (`mod/barlo-client/`): Lovely-only Lua mod. Writes a
  settled game-state snapshot to `barlo_state.json` in the Balatro save folder
  and, in opt-in Play mode, executes bounded one-shot commands from
  `barlo_cmd.json`.
- **Vendored simulator** (`vendor/antezero-sim/`): upstream AnteZero simulator
  at commit `4475dadc…` with the client's minimal additions. It converts the
  live state dump into the exact model observation and supplies legal actions.

No network connection is involved in reading game state or running inference.

## Models

The app downloads models from the signed registry (`models/registry.json` in
`nickzltk/barlo`) and stores them per revision under the app data folder.
`model.json` describes the contract and every tensor; `model.safetensors` holds
the weights.

Two model families are currently supported:

- `policy` (`barlo-safetensors-v1`, `v2`, `v3`): flat 8,282-float observation,
  fixed action table plus card picker.
- `entity-policy` (`barlo-safetensors-v4`): token/global/op observation with
  factored op, card, and destination selection.

### Compatibility rules

- Old clients reject new incompatible formats via `format` and
  `min_client_version`.
- The client validates the complete manifest, contract, tensor shapes/dtypes,
  observation lengths, action schema, and decoder before inference.
- Unknown schemas, architectures, actions, or features fail closed. Inputs are
  never padded, truncated, or reinterpreted.
- New client versions keep support for older model formats where implemented,
  or reject them explicitly.

See [`barlo/CONTRACTS.md`](https://github.com/nickzltk/barlo/blob/main/CONTRACTS.md)
for the cross-repo contract.

## State flow

1. The mod writes the current state at settled decision points.
2. The watcher parses the dump with the vendored simulator and builds the
   model-specific observation.
3. `CandleEngine` loads the selected model and returns the chosen action,
   confidence, and optional value estimate.
4. The UI displays the recommendation. With Play enabled, the planner validates
   the action and sends a one-shot command to the mod.
5. The mod executes it, waits for the game to settle, and writes the next state.

## Autoplay and safety

Play mode is opt-in and requires a compatible mod version. Actions are
validated against the current simulator state and checked by the mod before
execution. Joker/hand reorder loops and no-op reorders are suppressed.

By default, asking the AI protects the current run's profile progress,
unlocks, achievements, and stats. The user can opt into counting AI-supported
runs.

## Updates

Releases are built by GitHub Actions for Windows (NSIS) and Linux (AppImage,
`.deb`). Builds are signed for the Tauri updater and `latest.json` is published
with each release. OS-level code signing is not currently used.
