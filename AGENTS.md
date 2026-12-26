# Agent notes — `barlo-client`

Read `README.md` and `docs/ARCHITECTURE.md` first. Barlo Client is a Tauri 2
desktop app with Rust/candle inference and a Lovely Lua companion mod. It uses
the signed model registry from the public `barlo` repo.

## Model/client compatibility — non-negotiable

- Never load or run a model whose format, architecture, runtime, observation,
  action, environment, or required features are not fully understood. Fail
  closed with a clear update/unsupported error before inference.
- Old clients only enforce `format` and `min_client_version` (plus manifest and
  hash checks). Incompatible models must bump those gates; do not rely on new
  manifest fields that old clients ignore.
- Never pad, truncate, guess, or drop observation features, and never map an
  unknown action to another action. Validate manifests, tensors, observations,
  action masks, and decoders at load and inference.
- New client versions must either support older contracts through tested
  versioned encoders/decoders/simulators or reject them explicitly. Never
  reinterpret an old model under new semantics.
- Keep the vendored simulator patch minimal (`BalEnv::from_game` and the
  `barlo-env-v2` patch from `barlo/patches/antezero-env-v2.patch`); contract
  changes require a coordinated cross-repo bump in `barlo/CONTRACTS.md`.
