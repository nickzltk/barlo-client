-- Barlo Client companion mod v0.1.0 (Lovely-only, read-only).
--
-- Adapted from upstream AnteZero (MIT, commit
-- 4475dadcdebca50653143f1a6d8185f82c69ddc3). On each settled decision point
-- it writes an atomic JSON snapshot to the Balatro save directory:
--
--   barlo_state.lock  -> written first
--   barlo_state.json  -> {"seq", "ts", "profile", "game_version", "state"}
--   lock removed
--
-- All game hooks are wrapped in pcall; errors are reported once and never
-- propagate into the game.

local config = require("barlo_client_config")
local B = require("barlo_client_state")
local json = require("barlo_client_json")

local state = {
  seq = 0,
  last_quiet = 0,
  settled_written = false,
  last_write = -1000,
  last_config_read = -1000,
  enabled = config.enabled ~= false,
  poll_ms = tonumber(config.poll_ms) or 200,
  last_error = nil,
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
      local data = love.filesystem.read("barlo_config.json")
      return data
    end
  end)
  if ok and type(text) == "string" and #text > 0 then
    local enabled = text:match('"enabled"%s*:%s*(%a+)')
    if enabled == "false" then
      state.enabled = false
    elseif enabled == "true" then
      state.enabled = true
    end
    local poll = tonumber(text:match('"poll_ms"%s*:%s*(%d+)'))
    if poll and poll >= 50 then state.poll_ms = poll end
  end
end

local function now_ms()
  local sec, frac = math.modf(love.timer.getTime())
  return os.time() * 1000 + math.floor(frac * 1000 + 0.5)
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
    local payload = {
      seq = next_seq,
      ts = now_ms(),
      profile = tostring(G.SETTINGS.profile or ""),
      game_version = game_version(),
      mod_version = "0.1.0",
      state = B.state_table(),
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

local function update(dt)
  local ok, err = pcall(function()
    B.frame = (B.frame or 0) + 1
    local t = love.timer.getTime()
    if t - state.last_config_read > 1.0 then
      state.last_config_read = t
      pcall(read_config)
    end
    if not state.enabled then return end

    local qok, quiet_now = pcall(B.quiet_now)
    if qok and quiet_now then
      B.quiet = (B.quiet or 0) + 1
    else
      B.quiet = 0
      state.settled_written = false
    end

    if B.quiet >= 3 then
      local dok, decision = pcall(B.is_decision_state)
      if dok and decision then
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
        state.settled_written = true
      end
    end
  end)
  if not ok then log("update failed: " .. tostring(err)) end
end

return {
  update = update,
  state = state,
}
