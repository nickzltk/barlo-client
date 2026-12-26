# Agent notes — `barlo-client`

Read `README.md`, `PLAN.md`, and `docs/PROGRESS.md` first. This is the desktop
app: Tauri 2 + Rust/candle CPU inference + a read-only Lua companion mod. It
consumes the signed `models/registry.json` from the public `barlo` repo.

## Model/client compatibility protocol — non-negotiable

The canonical cross-repo text is `barlo/CONTRACTS.md` §Model/client
compatibility protocol; the client-specific rules are summarized in `PLAN.md`
§6.1. We are near release: a faulty recommendation from a mismatched model is
not acceptable.

- A client must **never** load or run a model whose format, architecture,
  runtime, observation schema, action space, environment/legality semantics or
  required features it does not fully understand. Fail closed with a clear
  "update Barlo" / unsupported-model error before inference.
- Old clients only see gates they already ship: `format` and
  `min_client_version` (plus manifest/hash checks). New incompatible models
  must bump `format` and/or raise `min_client_version`; never rely only on new
  manifest fields that older clients ignore.
- Never pad, truncate, guess or silently drop observation features; never map
  an unknown action index to a different action. Validate the full manifest and
  tensors at load, plus obs length, action mask/count/names and decoder schema
  at inference.
- Raw game data may grow, but the model-specific observation encoder must build
  exactly the schema declared by the model. New observation fields (e.g.
  `last_tarot_planet` for The Fool), new actions, changed legality (e.g.
  cash-out tarot/planets), stateful models or new architectures require a
  cross-repo contract bump and model-side work in `barlo-internal` — do not
  hot-patch the vendored simulator or invent a client-only encoding.
- New client + old model: either support old schemas via versioned
  encoder/decoder/simulator paths (parity-tested) or explicitly refuse the old
  model; never reinterpret it under new semantics. Do not auto-replace a
  working cached model with an incompatible revision.
- Architecture work: same-family smaller models (`d_model`/`layers`/`heads`)
  are config variants only once the client is truly config-driven and validates
  all tensor shapes (currently `policy.rs` has hardcoded `D = 384`). New
  architecture families need explicit `arch` dispatch + golden parity tests.
- Contract/release order: bump `barlo/CONTRACTS.md` + version stamps → land
  client support for the new schema/arch first (with rejection/backward tests)
  → only then can the public repo publish models requiring it.
- Keep the vendored `vendor/antezero-sim` patch minimal (`BalEnv::from_game`
  and the `barlo-env-v2` patch from `barlo/patches/antezero-env-v2.patch`);
  simulator/observation contract changes come from a coordinated version bump,
  not ad-hoc edits here.
