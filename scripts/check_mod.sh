#!/usr/bin/env bash
# Syntax-check the companion Lua mod when luajit is installed.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v luajit >/dev/null 2>&1; then
  echo "luajit not installed; skipping Lua syntax check"
  exit 0
fi

for f in mod/barlo-client/main.lua mod/barlo-client/src/*.lua mod/barlo-client-v0.1.0/main.lua mod/barlo-client-v0.1.0/src/*.lua; do
  luajit -e "assert(loadfile('$f'))"
  echo "OK $f"
done

luajit -e "
  package.preload['barlo_client_json'] = function() return dofile('mod/barlo-client/src/json.lua') end
  package.path = 'mod/barlo-client/src/?.lua;' .. package.path
  local B = dofile('mod/barlo-client/src/state.lua')
  assert(type(B.state_table) == 'function')
  assert(type(B.quiet_now) == 'function')
  assert(B.quiet_now() == false)
  print('lua smoke: OK')
"
