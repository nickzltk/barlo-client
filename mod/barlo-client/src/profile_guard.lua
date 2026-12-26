-- Profile/save protection when AI-supported runs do not count.
--
-- Ported from upstream AnteZero mod/src/{bot,core}.lua (MIT, commit
-- 4475dadcdebca50653143f1a6d8185f82c69ddc3), adapted to vanilla Balatro and
-- Lovely-only Client Bridge Mod. It is active only after the user's opt-in
-- "AI-supported runs count..." setting is off (the default). Developer-only
-- helpers (unlock_all, bridge save guard, eval/inject) are intentionally not
-- included.

local P = {
  protected = false,
  saved = nil,
  hooks = {},
}

local function copy_table(v, seen)
  if type(v) ~= "table" then return v end
  seen = seen or {}
  if seen[v] then return seen[v] end
  local out = {}
  seen[v] = out
  for k, val in pairs(v) do
    out[copy_table(k, seen)] = copy_table(val, seen)
  end
  return out
end

local function tables()
  return { G.P_CENTERS, G.P_BLINDS, G.P_TAGS, G.P_SEALS }
end

local function with_choices(saved, live)
  local p = {}
  for k, v in pairs(saved or {}) do p[k] = v end
  for _, k in ipairs({ 'MEMORY', 'last_choices' }) do
    if live then p[k] = live[k] end
  end
  return p
end

function P.guard_saves(on)
  if not G then return end
  if on and not P._no_saving then
    P._no_saving = { G.F_NO_SAVING }
    G.F_NO_SAVING = true
  elseif not on and P._no_saving then
    G.F_NO_SAVING = P._no_saving[1]
    P._no_saving = nil
  end
end

function P.protect(ai_runs_count)
  if P.protected or ai_runs_count then return false end
  if not (G and G.GAME and G.PROFILES and G.SETTINGS) then return false end
  pcall(P.install_hooks)
  local live = G.PROFILES[G.SETTINGS.profile]
  if type(live) ~= 'table' then return false end
  local s = {
    flags = {},
    locked = { unpack(G.P_LOCKED or {}) },
    profile = copy_table(live),
    won = G.GAME.won,
  }
  for _, tbl in ipairs(tables()) do
    for _, v in pairs(tbl or {}) do
      if type(v) == 'table' then
        s.flags[v] = { v.unlocked, v.discovered, v.alerted, v.alert }
      end
    end
  end
  P.saved = s
  P.protected = true
  P.guard_saves(true)
  return true
end

function P.restore()
  local s = P.saved
  if not s or not (G and G.PROFILES and G.SETTINGS) then return end
  for v, f in pairs(s.flags) do
    v.unlocked, v.discovered, v.alerted, v.alert = f[1], f[2], f[3], f[4]
  end
  G.P_LOCKED = { unpack(s.locked) }
  if G.P_CENTER_POOLS and G.P_CENTER_POOLS.Back then
    pcall(table.sort, G.P_CENTER_POOLS.Back, function(a, b)
      local ao = (a and a.order or 0) - (a and a.unlocked and 100 or 0)
      local bo = (b and b.order or 0) - (b and b.unlocked and 100 or 0)
      return ao < bo
    end)
  end
  local live = G.PROFILES[G.SETTINGS.profile]
  if type(live) ~= 'table' then return end
  local profile = with_choices(s.profile, live)
  for k in pairs(live) do live[k] = nil end
  for k, v in pairs(profile) do live[k] = v end
  if type(convert_save_data) == 'function' then pcall(convert_save_data, live, true) end
  if type(set_discover_tallies) == 'function' then pcall(set_discover_tallies) end
  if type(set_profile_progress) == 'function' then pcall(set_profile_progress) end
  if G.FILE_HANDLER and G.FILE_HANDLER.progress and type(G.save_progress) == 'function' then
    pcall(function() G:save_progress() end)
  end
end

function P.release()
  if not P.protected then return end
  P.restore()
  if G and G.GAME and P.saved then G.GAME.won = P.saved.won end
  P.guard_saves(false)
  P.saved = nil
  P.protected = false
end

function P.outgoing(msg)
  if not P.protected or type(msg) ~= 'table' then return msg end
  local t = msg.type
  -- Run saves are stopped at the source by G.F_NO_SAVING; a save_run already
  -- queued before protection is the player's and passes through.
  if t == 'save_run' then return msg end
  if t ~= 'save_settings' and t ~= 'save_progress' then return nil end
  local s = P.saved
  if not s or not (G and G.PROFILES and G.SETTINGS) then return nil end
  local live = G.PROFILES[G.SETTINGS.profile]
  local profile = with_choices(s.profile, live)
  local p = msg.save_progress
  local settings = p and p.SETTINGS or msg.save_settings
  if not p then
    return { type = t, save_settings = settings, profile_num = msg.profile_num, save_profile = profile }
  end
  local uda = {}
  for _, tbl in ipairs(tables()) do
    for k, v in pairs(tbl or {}) do
      local f = s.flags[v]
      if f then
        uda[k] = (f[1] and 'u' or '') .. (f[2] and 'd' or '') .. (f[3] and 'a' or '')
      end
    end
  end
  return { type = t, save_progress = { UDA = uda, SETTINGS = settings, PROFILE = profile } }
end

local function wrap_func(t, name)
  if type(t) ~= 'table' or type(t[name]) ~= 'function' then return false end
  if P.hooks[name] then return true end
  local orig = t[name]
  P.hooks[name] = orig
  t[name] = function(...)
    P.release()
    return orig(...)
  end
  return true
end

function P.install_hooks()
  if type(G) ~= 'table' then return end
  if G.SAVE_MANAGER and type(G.SAVE_MANAGER) == 'table'
    and type(G.SAVE_MANAGER.channel) == 'table' and not P._real_channel then
    local real = G.SAVE_MANAGER.channel
    P._real_channel = real
    G.SAVE_MANAGER.channel = setmetatable({
      push = function(_, msg)
        local t = type(msg) == 'table' and tostring(msg.type) or tostring(msg)
        if t:sub(1, 5) == 'save_' then
          msg = P.outgoing(msg)
          if not msg then return true end
        end
        return real:push(msg)
      end,
    }, {
      __index = function(_, k)
        local v = real[k]
        if type(v) == 'function' then
          return function(_, ...) return v(real, ...) end
        end
        return v
      end,
    })
  end
  if type(remove_save) == 'function' and not P._remove_save then
    P._remove_save = remove_save
    remove_save = function(...)
      if P.protected then return end
      return P._remove_save(...)
    end
  end
  if type(unlock_achievement) == 'function' and not P._unlock_achievement then
    P._unlock_achievement = unlock_achievement
    unlock_achievement = function(...)
      if P.protected then return end
      return P._unlock_achievement(...)
    end
  end
  if type(unlock_notify) == 'function' and not P._unlock_notify then
    P._unlock_notify = unlock_notify
    unlock_notify = function(...)
      if P.protected then return end
      return P._unlock_notify(...)
    end
  end
  if type(Game) == 'table' then
    wrap_func(Game, 'start_run')
    wrap_func(Game, 'main_menu')
  end
  if type(G.FUNCS) == 'table' then
    wrap_func(G.FUNCS, 'start_setup_run')
    wrap_func(G.FUNCS, 'start_challenge_run')
    wrap_func(G.FUNCS, 'go_to_menu')
  end
  if G.UIDEF and type(G.UIDEF.run_setup) == 'function' and not P._run_setup then
    P._run_setup = G.UIDEF.run_setup
    G.UIDEF.run_setup = function(...)
      if P.protected then pcall(P.restore) end
      return P._run_setup(...)
    end
  end
  if type(Controller) == 'table' and type(Controller.key_hold_update) == 'function'
    and not P._key_hold_update then
    local orig = Controller.key_hold_update
    P._key_hold_update = orig
    Controller.key_hold_update = function(self, key, dt)
      if key == 'r' and P.protected
        and not (self.locked or (self.locks and self.locks.frame) or self.frame_buttonpress
          or (G.SETTINGS and G.SETTINGS.paused))
        and ((self.held_key_times and self.held_key_times[key]) or 0) > 0.7 then
        P.release()
      end
      return orig(self, key, dt)
    end
  end
end

return P
