# Testing

## Automated checks

```bash
cargo test -p barlo-core
cargo test -p barlo-client
cargo fmt --all -- --check
cargo clippy -p barlo-core -p barlo-client --all-targets -- -D warnings
node --check ui/app.js
python3 scripts/test_make_latest_json.py -v
```

The Lua module tests run when `luajit` is available. Inference parity tests use
the golden fixtures under `crates/barlo-core/tests/data/parity/` and can be run
against a pinned model with `BARLO_TEST_MODEL_DIR`.

## Manual checks before a release

- Fresh install on Windows and Linux.
- First launch detects Balatro and sets up Lovely + Client Bridge Mod.
- Download a model, start a run, and verify Ask advice on blind select, hand
  select, shop, and booster packs.
- If Play mode is enabled, verify manual move execution and Auto play, including
  shop, packs, win screen, and game over.
- Verify update banner/install from the previous release.
- Verify uninstall removes the mod/Lovely changes while preserving saves and
  unrelated mods.
