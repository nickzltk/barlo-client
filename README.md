# Barlo Client

A desktop app for playing Balatro with local AI models. It reads your running
game through a companion mod, runs the selected model on your CPU, and shows
the recommended move. [Download here](https://github.com/nickzltk/barlo-client/releases/latest)

## Supported models
The client can, from inside the app, download and run inference on the following models
- [**Barlo**](https://github.com/nickzltk/barlo)
- [**AnteZero v0.2.0**](https://github.com/namecallfilter/antezero/releases/tag/v0.2.0)
- [**AnteZero-16M**](https://huggingface.co/happyPydog/AnteZero-16M)

## Demo video


https://github.com/user-attachments/assets/8ef56f86-bedc-44cc-bd74-cbb17f93de96



## Features

- **Model hub** — download and switch between models from inside the app.
- **Advisor mode** — shows the recommended action, picked cards, action
  confidence, and position value (when the model provides one).
- **Play mode (optional)** — can execute the recommended move or play
  automatically. Off by default.
- **Automatic setup** — finds Balatro, installs Lovely and the Client Bridge
  Mod, and keeps them updated.
- **Local inference** — Tauri 2 + Rust + `candle`, with no Python or PyTorch
  runtime required.
- **Signed downloads and updates** — models are checksum-verified and updates
  are signed.

Windows and Linux are supported. macOS support is present but not part of the
current release builds.

## Download

Get the latest release from
[GitHub Releases](https://github.com/nickzltk/barlo-client/releases/latest).

- **Windows:** `Barlo_Client_<version>_x64-setup.exe`
- **Linux (Debian/Ubuntu):** `.deb`
- **Linux (other):** `.AppImage`

The builds are unsigned by the OS, so Windows SmartScreen or Linux packaging
may show a first-launch warning.

## How it works

Barlo Client communicates with Balatro only through local files. The Client
Bridge Mod writes a JSON snapshot of settled game states to the save directory;
the app watches that file, builds the model input with the vendored AnteZero
simulator, and runs the policy locally. In Play mode the app writes bounded
one-shot action commands back for the mod to execute.

The companion mod does not modify saves. By default, asking the AI in a run
protects the profile from unlocks, achievements, and stats; this can be changed
in Setup.

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the component layout and
model compatibility rules.

## Development

Requires Rust, Node.js (only for `node --check`), and the Tauri 2 CLI. On Linux
you also need the usual Tauri/WebKitGTK build dependencies.

```bash
cargo test -p barlo-core
cargo test -p barlo-client
cargo fmt --all -- --check
cargo clippy -p barlo-core -p barlo-client --all-targets -- -D warnings
node --check ui/app.js
```

Run the desktop app:

```bash
npm install -g @tauri-apps/cli@^2
tauri dev
```

The UI is plain HTML/CSS/JS in `ui/`; there is no frontend build step.

See [`docs/TESTING.md`](docs/TESTING.md) for the release/testing checklist.

## Repository layout

- `crates/barlo-core/` — registry/downloads, model storage, inference,
  observation encoding, state decoding, and autoplay planning.
- `src-tauri/` — desktop shell and app commands.
- `ui/` — static frontend.
- `mod/barlo-client/` — Lovely Lua companion mod.
- `vendor/antezero-sim/` — vendored AnteZero simulator (MIT).
- `docs/` — architecture and testing notes.
- `models/` — model registry and downloadable model assets.

## Models and compatibility

The client reads the signed registry from
[`nickzltk/barlo`](https://github.com/nickzltk/barlo). Community model
conversions live at
[`nickzltk/barlo-client-community`](https://huggingface.co/nickzltk/barlo-client-community).

A model is only loaded if the client understands its full contract: format,
architecture, runtime, observation/action/environment schemas, and required
features. Incompatible models are rejected before download or load with an
update prompt. Existing cached models are kept usable.

Supported model families currently include the original Barlo policy
(`barlo-safetensors-v1`/`v2`/`v3`) and the AnteZero v0.2.0 entity-token policy
(`barlo-safetensors-v4`).

## Credits and license

Barlo Client is GPL-3.0-or-later. It uses the MIT-licensed
[namecallfilter/antezero](https://github.com/namecallfilter/antezero)
simulator and model architecture work, and the MIT-licensed
[Lovely injector](https://github.com/ethangreen-dev/lovely-injector). See
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

Balatro is by LocalThunk and Playstack. This project is not affiliated with or
endorsed by them.
