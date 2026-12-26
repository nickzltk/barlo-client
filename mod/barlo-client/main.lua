-- Barlo Client companion mod.
--
-- Adapted from upstream AnteZero (MIT, commit
-- 4475dadcdebca50653143f1a6d8185f82c69ddc3). At each settled decision point
-- it writes an atomic JSON snapshot to the Balatro save directory:
--
--   barlo_state.lock  -> written first
--   barlo_state.json  -> {"seq", "ts", "profile", "game_version", "state", ...}
--   lock removed
--
-- When the desktop client explicitly enables `allow_actions` in
-- barlo_config.json, the mod also accepts one-shot action commands from
-- barlo_cmd.json and writes barlo_cmd_ack.json. All game hooks are wrapped in
-- pcall; errors are reported once and never propagate into the game.

local config = require("barlo_client_config")
local B = require("barlo_client_state")
local A = require("barlo_client_act")
local P = require("barlo_client_profile_guard")
local json = require("barlo_client_json")
pcall(P.install_hooks)

local MOD_VERSION = "0.4.1"
local ACTION_PROTOCOL = 1
local COMMAND_MAX_AGE_MS = 5000
local ACTION_TIMEOUT_SEC = 120

local state = {
  seq = 0,
  last_quiet = 0,
  settled_written = false,
  last_write = -1000,
  last_config_read = -1000,
  last_ai_marker_check = -1000,
  enabled = config.enabled ~= false,
  allow_actions = false,
  ai_runs_count = config.ai_runs_count == true,
  poll_ms = tonumber(config.poll_ms) or 200,
  last_error = nil,
  last_cmd_id = nil,
  act = nil,
}

local function log(msg)
  if state.last_error ~= msg then
    state.last_error = msg
    print("[barlo-client] " .. tostring(msg))
  end
end

local function read_config()
  local ok, text = pcall(function()
    if love and love.filesystem and love.filesystem.read then
      return love.filesystem.read("barlo_config.json")
    end
  end)
  if ok and type(text) == "string" and #text > 0 then
    local enabled = text:match('"enabled"%s*:%s*(%a+)')
    if enabled == "false" then
      state.enabled = false
    elseif enabled == "true" then
      state.enabled = true
    end
    local allow = text:match('"allow_actions"%s*:%s*(%a+)')
    state.allow_actions = allow == "true"
    local ai_count = text:match('"ai_runs_count"%s*:%s*(%a+)')
    state.ai_runs_count = ai_count == "true"
    local poll = tonumber(text:match('"poll_ms"%s*:%s*(%d+)'))
    if poll and poll >= 50 then state.poll_ms = poll end
  end
end

local function now_ms()
  local sec, frac = math.modf(love.timer.getTime())
  return os.time() * 1000 + math.floor(frac * 1000 + 0.5)
end

-- The desktop client writes this marker whenever it asks the model for a
-- recommendation (even in Advise mode, before any move is executed). Protect
-- the current run immediately when the user has not opted into counting
-- AI-supported runs.
local function consume_ai_used_marker()
  local ok, text = pcall(function()
    if love and love.filesystem and love.filesystem.read then
      return love.filesystem.read("barlo_ai_used")
    end
  end)
  if not ok or type(text) ~= "string" or #text == 0 then return end
  pcall(function()
    if love and love.filesystem and love.filesystem.remove then
      love.filesystem.remove("barlo_ai_used")
    end
  end)
  local ts = tonumber(text:match("(%d+)"))
  if ts and math.abs(now_ms() - ts) <= 15000 then
    P.protect(state.ai_runs_count)
  end
end

-- Whether the game is settled enough to read a command / write a state.
-- `B.quiet_now()` is deliberately strict (no blocking events, controller
-- locks or STOP_USE), but cosmetic animations can keep those busy for seconds
-- after the decision state is already complete. The post-settle fallback
-- already writes state in that case, so command handling must use the same
-- stable-state criterion instead of waiting for B.quiet forever.
local function state_ready()
  if (B.quiet or 0) >= 3 then return true end
  local sok, stable = pcall(B.stable_state)
  if not (sok and stable) then return false end
  local screen = B.screen and B.screen() or nil
  if screen then return true end
  if G and G.SETTINGS and G.SETTINGS.paused then return false end
  if G and G.OVERLAY_MENU ~= nil then return false end
  local dok, decision = pcall(B.is_decision_state)
  return dok and decision
end

local function game_version()
  local ok, version = pcall(function()
    if G.VERSION ~= nil then return tostring(G.VERSION) end
    if G.GAME and G.GAME.version ~= nil then return tostring(G.GAME.version) end
    if G.VERSION_NUMBER ~= nil then return tostring(G.VERSION_NUMBER) end
    return nil
  end)
  if ok then return version end
  return nil
end

local function write_state(increment_seq)
  if not (G and G.GAME and G.SETTINGS) then return false, "no game" end
  if not (love and love.filesystem and love.filesystem.write) then return false, "no love.filesystem" end
  local ok, err = pcall(function()
    love.filesystem.write("barlo_state.lock", "1")
  end)
  if not ok then return false, tostring(err) end
  local write_ok, write_err = pcall(function()
    local next_seq = increment_seq and (state.seq + 1) or state.seq
    local screen = B.screen()
    local state_tbl = nil
    if screen then
      local sok, st = pcall(B.state_table)
      if sok then state_tbl = st end
    else
      state_tbl = B.state_table()
    end
    local payload = {
      seq = next_seq,
      ts = now_ms(),
      profile = tostring(G.SETTINGS.profile or ""),
      game_version = game_version(),
      mod_version = MOD_VERSION,
      action_protocol = ACTION_PROTOCOL,
      mod_sig = B.state_signature(),
      screen = screen,
      control = screen and B.control_info() or nil,
      state = state_tbl or json.null,
    }
    local encoded = json.encode(payload)
    if #encoded > 8 * 1024 * 1024 then
      error("state too large")
    end
    local ok_write, err_write = love.filesystem.write("barlo_state.json", encoded)
    if ok_write == false then error(err_write or "write failed") end
    state.seq = next_seq
  end)
  pcall(function()
    if love.filesystem.remove then love.filesystem.remove("barlo_state.lock") end
  end)
  if not write_ok then
    return false, tostring(write_err)
  end
  return true, nil
end

local function remove_file(name)
  pcall(function()
    if love and love.filesystem and love.filesystem.remove then love.filesystem.remove(name) end
  end)
end

local function write_ack(cmd, ok, err, settled)
  local payload = {
    protocol = ACTION_PROTOCOL,
    id = (cmd and type(cmd.id) == "number") and cmd.id or 0,
    ok = ok == true,
    settled = settled == true,
    state_seq = state.seq,
    state_ts = now_ms(),
  }
  if err then payload.error = tostring(err) end
  pcall(function()
    if love and love.filesystem and love.filesystem.write then
      love.filesystem.write("barlo_cmd_ack.json", json.encode(payload))
    end
  end)
end

local function read_command_file()
  local ok, text = pcall(function()
    if love and love.filesystem and love.filesystem.read then
      return love.filesystem.read("barlo_cmd.json")
    end
  end)
  if not ok or type(text) ~= "string" or #text == 0 then return nil end
  local dok, cmd = pcall(json.decode, text)
  if not dok or type(cmd) ~= "table" then
    return { __invalid = "invalid command JSON" }
  end
  return cmd
end

local function validate_command(cmd)
  if cmd.__invalid then return false, cmd.__invalid end
  if cmd.protocol ~= ACTION_PROTOCOL then
    return false, "unsupported action protocol " .. tostring(cmd.protocol)
  end
  if type(cmd.id) ~= "number" or cmd.id ~= math.floor(cmd.id) then
    return false, "command id must be an integer"
  end
  if cmd.id == state.last_cmd_id then return false, "duplicate command id" end
  if type(cmd.ts_ms) ~= "number" or math.abs(now_ms() - cmd.ts_ms) > COMMAND_MAX_AGE_MS then
    return false, "command expired or missing timestamp"
  end
  if type(cmd.action) ~= "table" then return false, "command action must be a table" end
  local exp = cmd.expected
  if type(exp) == "table" then
    local has_sig = exp.mod_sig ~= nil and exp.mod_sig ~= json.null
    if has_sig then
      if exp.mod_sig ~= B.state_signature() then
        return false, "game state changed since the recommendation"
      end
    elseif type(exp.seq) == "number" and exp.seq ~= state.seq then
      -- Sequence numbers are only a fallback for commands without a state
      -- signature. Heartbeats can bump seq for an identical state.
      return false, "state sequence changed since the recommendation"
    end
    if type(exp.phase) == "string" and #exp.phase > 0 and exp.phase ~= A.phase_name() then
      return false, "game phase changed since the recommendation"
    end
  end
  return true, nil
end

local function begin_command(cmd)
  local valid, why = validate_command(cmd)
  if not valid then
    remove_file("barlo_cmd.json")
    state.last_cmd_id = type(cmd.id) == "number" and cmd.id or state.last_cmd_id
    write_ack(cmd, false, why, false)
    return false
  end
  local pok, prep_or_err = pcall(A.prepare, cmd.action)
  if not pok then
    remove_file("barlo_cmd.json")
    state.last_cmd_id = cmd.id
    write_ack(cmd, false, A.error_text(prep_or_err), false)
    return false
  end
  -- A run that uses AI stops counting for the rest of that run unless the
  -- user opted in (default off, matching upstream AnteZero's "Bot runs count").
  -- start_new_run protects the new run after Game:start_run has released the
  -- previous one (see step_action).
  if cmd.action.type ~= "start_new_run" then
    P.protect(state.ai_runs_count)
  end
  remove_file("barlo_cmd.json")
  state.last_cmd_id = cmd.id
  state.act = {
    cmd = cmd,
    prep = prep_or_err,
    phase = prep_or_err.needs_settle and "pre_settle" or "ready",
    frames = 0,
    started = love.timer.getTime(),
    executed_at = nil,
    pre_sig = B.state_signature(),
  }
  if prep_or_err.needs_settle then
    -- Force at least three quiet frames after highlighting/reordering cards
    -- before pressing the action button.
    B.quiet = 0
  end
  return true
end

local function step_action(t)
  local act = state.act
  if not act then return end
  if not state.allow_actions then
    write_ack(act.cmd, false, "actions disabled", false)
    state.act = nil
    return
  end
  if t - act.started > ACTION_TIMEOUT_SEC then
    write_ack(act.cmd, false, "action timed out waiting for the game to settle", false)
    state.act = nil
    return
  end
  if act.phase == "pre_settle" then
    act.frames = act.frames + 1
    local ready = B.quiet >= 3
    if not ready and act.frames >= 3 then
      local sok, stable = pcall(B.stable_state)
      ready = sok and stable
    end
    if ready then
      local ok, err = pcall(A.execute, act.prep)
      if not ok then
        write_ack(act.cmd, false, A.error_text(err), false)
        state.act = nil
        return
      end
      if act.cmd.action and act.cmd.action.type == "start_new_run" then
        P.protect(state.ai_runs_count)
      end
      write_ack(act.cmd, true, nil, false)
      act.phase = "post_settle"
      act.frames = 0
      act.executed_at = t
    end
  elseif act.phase == "ready" then
    if act.cmd.action and act.cmd.action.type == "start_new_run" then
      -- Release the previous run's protection before deleting its save and
      -- starting the new run; re-protect the new run below.
      P.release()
    end
    local ok, err = pcall(A.execute, act.prep)
    if not ok then
      if act.cmd.action and act.cmd.action.type == "start_new_run" then
        P.protect(state.ai_runs_count)
      end
      write_ack(act.cmd, false, A.error_text(err), false)
      state.act = nil
      return
    end
    if act.cmd.action and act.cmd.action.type == "start_new_run" then
      P.protect(state.ai_runs_count)
    end
    write_ack(act.cmd, true, nil, false)
    act.phase = "post_settle"
    act.frames = 0
    act.executed_at = t
  elseif act.phase == "post_settle" then
    act.frames = act.frames + 1
    local settled = B.quiet >= 3
    if not settled and act.executed_at and (t - act.executed_at) >= 1.0 then
      -- Fallback for cases where quiet_now stays false (e.g. an overlay or a
      -- lingering lock) even though the game has visibly advanced.
      local sok, stable = pcall(B.stable_state)
      local gok, sig = pcall(B.state_signature)
      if sok and stable and gok and sig ~= act.pre_sig then
        settled = true
      end
    end
    if act.frames >= 2 and settled then
      local wok, werr = write_state(true)
      if not wok then
        write_ack(act.cmd, false, "action ran but state write failed: " .. tostring(werr), true)
      else
        -- The forced state write above is the settled snapshot; do not let
        -- the next update immediately increment the sequence again.
        state.settled_written = true
        state.last_write = t
        write_ack(act.cmd, true, nil, true)
      end
      state.act = nil
    end
  end
end

local function update(dt)
  local ok, err = pcall(function()
    B.frame = (B.frame or 0) + 1
    local t = love.timer.getTime()
    if t - state.last_config_read > 1.0 then
      state.last_config_read = t
      pcall(read_config)
      pcall(P.install_hooks)
    end
    if not state.enabled then return end

    if t - state.last_ai_marker_check >= 0.1 then
      state.last_ai_marker_check = t
      pcall(consume_ai_used_marker)
    end

    local qok, quiet_now = pcall(B.quiet_now)
    if qok and quiet_now then
      B.quiet = (B.quiet or 0) + 1
    else
      B.quiet = 0
    end

    if state.act then
      step_action(t)
      return
    end

    if state_ready() then
      local dok, decision = pcall(B.is_decision_state)
      local cok, control = pcall(B.is_control_state)
      if (dok and decision) or (cok and control) then
        if state.allow_actions then
          local cmd = read_command_file()
          if cmd and begin_command(cmd) then
            step_action(t)
            return
          end
        end
        local first = not state.settled_written
        if first or (t - state.last_write >= 2.0) then
          state.last_write = t
          local wok, werr = write_state(first)
          if wok then
            state.settled_written = true
            state.last_error = nil
          else
            log("write failed: " .. tostring(werr))
          end
        end
      else
        state.settled_written = false
      end
    else
      state.settled_written = false
    end
  end)
  if not ok then log("update failed: " .. tostring(err)) end
end

return {
  update = update,
  state = state,
  MOD_VERSION = MOD_VERSION,
  ACTION_PROTOCOL = ACTION_PROTOCOL,
}
