# Third-party notices

Barlo Client's own source code is licensed under **GPL-3.0-or-later** (`LICENSE`).
It builds on and redistributes parts of the following third-party work.

## AnteZero

- Repository: <https://github.com/namecallfilter/antezero>
- Pinned commit: `4475dadcdebca50653143f1a6d8185f82c69ddc3`
- License: **MIT**

Used by Barlo Client:

- `vendor/antezero-sim/` is the upstream `sim/` crate vendored verbatim except
  for a small additive method `BalEnv::from_game` (and standalone packaging in
  `Cargo.toml`), so the client can read the exact 8,282-float observation from a
  live state dump, and the `barlo-env-v2` patch (`REORDER_HAND`,
  `patches/antezero-env-v2.patch` in the `barlo` repo). The upstream commit is recorded in
  `vendor/antezero-sim/UPSTREAM_COMMIT`.
- `mod/barlo-client/src/state.lua` and `mod/barlo-client/src/json.lua` are
  adapted from upstream `mod/src/state.lua` and `mod/src/json.lua` into a
  standalone Lovely-only mod (field-for-field compatible `az_state` dump).
- `mod/barlo-client/src/act.lua` is adapted from upstream `mod/src/act.lua`
  (bounded action validation/execution subset), and
  `mod/barlo-client/src/profile_guard.lua` ports the profile/save protection
  from upstream `mod/src/{bot,core}.lua` for the default-off AI-run counting
  setting.
- `crates/barlo-core/src/inference/{policy.rs,hand_select.rs}` port upstream
  `agent/src/antezero_agent/models/{policy.py,layers.py,hand_select.py}` to
  Rust/candle.
- `crates/barlo-core/src/inference/ids.json` is copied from upstream
  `agent/src/antezero_agent/ids.json` (center/blind vocabulary).
- The action/observation layout constants mirror upstream
  `agent/src/antezero_agent/env.py`.

Upstream MIT license text:

```
MIT License

Copyright (c) 2026 namecallfilter (https://github.com/namecallfilter/antezero)

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Lovely injector

- Repository: <https://github.com/ethangreen-dev/lovely-injector>
- Pinned release: `v0.10.0`
- License: **MIT** (Copyright (c) 2024 Ethan Green)

Barlo Client downloads the official release asset for the user's platform at
mod-install time (it is not bundled in this repository), verifies its SHA-256
against the pinned values in `crates/barlo-core/src/game/paths.rs`, and backs up
any existing injector file before replacing it.

## Rust crates

The client depends on open-source Rust crates pinned in `Cargo.lock`, notably:

- `candle-core` (huggingface/candle) — MIT / Apache-2.0
- `safetensors` — Apache-2.0
- `tauri` — MIT / Apache-2.0
- `serde` / `serde_json` — MIT / Apache-2.0
- `ureq`, `rustls`, `ring`, `webpki-roots` — MIT / Apache-2.0 / ISC-style
- `sha2`, `zip`, `tar`, `flate2`, `dirs`, `thiserror`, `base64` — MIT / Apache-2.0

See Cargo's license metadata (`cargo metadata`) for the full dependency list.

## Models

Published Barlo model weights are downloaded from Hugging Face
(`nickzltk/barlo`) and are not distributed in this repository. The Barlo Green
checkpoint is a fine-tune of the upstream AnteZero Run95 checkpoint.

Attributed community models may be downloaded from
`nickzltk/barlo-client-community` (selected via the signed registry). The
first such model is **AnteZero-16M** by **happyPydog**
(<https://huggingface.co/happyPydog/AnteZero-16M>), an independently trained
reproduction of AnteZero Large using the upstream AnteZero simulator and policy
architecture (commit `4475dadc…`, MIT). Barlo distributes a format-converted
safetensors copy of the original weights with attribution; the original
author's license terms should be checked before further reuse. The in-app
model list links back to the original author/model page.

## Balatro

Balatro is a game by LocalThunk, published by Playstack. Barlo is not
affiliated with or endorsed by them. No Balatro game code, assets or saves are
redistributed in this repository; you need your own copy of the game for live
play.
