//! Optional Lua syntax/smoke check for the companion mod (runs when `luajit`
//! is available on PATH; skipped otherwise).

use std::process::Command;

#[test]
fn companion_mod_lua_files_load() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ok = Command::new("luajit")
        .arg("-v")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("luajit not installed — skipping Lua mod smoke test");
        return;
    }
    for rel in [
        "mod/barlo-client/main.lua",
        "mod/barlo-client/src/config.lua",
        "mod/barlo-client/src/json.lua",
        "mod/barlo-client/src/state.lua",
    ] {
        let status = Command::new("luajit")
            .arg("-e")
            .arg(format!(
                "assert(loadfile({:?}))",
                root.join(rel).display().to_string()
            ))
            .status()
            .expect("run luajit");
        assert!(status.success(), "luajit syntax check failed for {rel}");
    }
    // Smoke-load the modules with the same package names Lovely registers.
    let script = r#"
      package.preload['barlo_client_json'] = function()
        return dofile('mod/barlo-client/src/json.lua')
      end
      package.path = 'mod/barlo-client/src/?.lua;' .. package.path
      local B = dofile('mod/barlo-client/src/state.lua')
      assert(type(B.state_table) == 'function')
      assert(type(B.is_decision_state) == 'function')
      assert(type(B.is_settled) == 'function')
      local cfg = dofile('mod/barlo-client/src/config.lua')
      assert(cfg.enabled == true)
      local json = require('barlo_client_json')
      local enc = json.encode({seq = 1, state = {a = true}})
      assert(enc:find('"seq":1', 1, true))
      assert(enc:find('"state":{"a":true}', 1, true))
      -- state helpers must not crash before a run exists
      assert(B.quiet_now() == false)
      assert(B.is_settled() == false)
    "#;
    let out = Command::new("luajit")
        .arg("-e")
        .arg(script)
        .current_dir(&root)
        .output()
        .expect("run luajit smoke");
    assert!(
        out.status.success(),
        "lua smoke failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
