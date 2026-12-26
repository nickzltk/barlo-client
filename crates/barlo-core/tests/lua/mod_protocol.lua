-- LuaJIT protocol/state-machine smoke test for the companion mod main loop.
-- Run from the repository root by tests/lua_mod.rs.
package.preload['barlo_client_json'] = function() return dofile('mod/barlo-client/src/json.lua') end
package.preload['barlo_client_config'] = function() return {enabled = true, allow_actions = false, ai_runs_count = false, poll_ms = 200} end
local B = {frame = 0, quiet = 0, __sig = 'sig1'}
function B.vanilla_state_name() return 'SELECTING_HAND' end
function B.quiet_now() return G.__quiet ~= false end
function B.is_decision_state() return true end
function B.stable_state() return true end
function B.is_control_state() return false end
function B.screen() return nil end
function B.is_win_screen() return false end
function B.control_info() return nil end
function B.state_signature() return B.__sig end
function B.state_table() return {state = 'SELECTING_HAND'} end
function B.is_pack_state() return false end
package.preload['barlo_client_state'] = function() return B end
package.preload['barlo_client_act'] = function() return dofile('mod/barlo-client/src/act.lua') end
local protect_calls = 0
package.preload['barlo_client_profile_guard'] = function() return {install_hooks = function() end, protect = function() protect_calls = protect_calls + 1; return false end, release = function() end, protected = false} end

local files = {}
local time = 10.0
love = {
  filesystem = {
    read = function(name) return files[name] end,
    write = function(name, text) files[name] = text; return true end,
    remove = function(name) files[name] = nil; return true end,
  },
  timer = { getTime = function() return time end },
}
local function card(key, sort_id)
  return {key = key, sort_id = sort_id, config = {center_key = key}, ability = {}, highlighted = false}
end
local function area(cards)
  return {cards = cards, highlighted = {}, unhighlight_all = function(self) for _, c in ipairs(self.cards) do c.highlighted = false end; self.highlighted = {} end,
    add_to_highlighted = function(self, c) c.highlighted = true; self.highlighted[#self.highlighted+1] = c end,
    set_ranks = function(self) end}
end
local play_calls = 0
G = {
  VERSION = '1.0.1o', SETTINGS = {profile = '1', paused = false}, STATE_COMPLETE = true, buttons = {},
  STATES = {SELECTING_HAND=1, SHOP=2, BLIND_SELECT=3, ROUND_EVAL=4, TAROT_PACK=5, PLANET_PACK=6, SPECTRAL_PACK=7, STANDARD_PACK=8, BUFFOON_PACK=9, GAME_OVER=10},
  STATE = 1,
  GAME = {round_resets = {ante=1, blind_choices={Small='bl_small'}}, round=1, dollars=4, chips=0, blind_on_deck='Small',
    current_round = {hands_left=4, discards_left=3}, blind={name='Small'}, pack_choices=1, used_jokers={}, used_vouchers={}, tags={}, hands={}, pseudorandom={}, selected_back_key={key='b_red'}, selected_back={effect={center={key='b_red'}}}},
  hand = area({card('A',1), card('B',2)}),
  jokers = area({}), consumeables = area({}), shop_jokers = area({}), shop_vouchers = area({}), shop_booster = area({}), pack_cards = area({}),
  P_BLINDS = {}, blind_select_opts = {}, FUNCS = {},
  E_MANAGER = {queues = {base = {}}}, CONTROLLER = {locks = {}}, OVERLAY_MENU = nil,
  FUNCS = {play_cards_from_highlighted = function() play_calls = play_calls + 1; B.__sig = 'sig2'; return true end},
}
G.FUNCS.play_cards_from_highlighted = function() play_calls = play_calls + 1; B.__sig = 'sig2'; return true end

local M = dofile('mod/barlo-client/main.lua')
files['barlo_config.json'] = '{"enabled":true,"allow_actions":true,"poll_ms":200}'
for i=1,3 do M.update(0.016); time = time + 0.016 end
assert(files['barlo_state.json'], 'state should be written')
assert(files['barlo_state.json']:find('"action_protocol":1', 1, true))
local sec, frac = math.modf(time)
local now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":7,"ts_ms":%d,"action":{"type":"play","cards":[1]},"expected":{"mod_sig":"sig1","phase":"selecting_hand"}}', now)
for i=1,12 do M.update(0.016); time = time + 0.016 end
assert(play_calls == 1, 'play should execute once, got ' .. tostring(play_calls))
assert(files['barlo_cmd.json'] == nil, 'command should be consumed')
assert(files['barlo_cmd_ack.json'], 'ack should be written')
local ack = require('barlo_client_json').decode(files['barlo_cmd_ack.json'])
assert(ack.ok == true and ack.id == 7 and ack.settled == true, 'bad ack ' .. files['barlo_cmd_ack.json'])
assert(files['barlo_state.json']:find('"mod_sig":"sig2"', 1, true), 'state should refresh after action')

-- Sequence numbers are ignored when the mod signature still matches.
time = time + 0.05
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":9,"ts_ms":%d,"action":{"type":"play","cards":[1]},"expected":{"seq":999,"mod_sig":"sig2","phase":"selecting_hand"}}', now)
for i=1,12 do M.update(0.016); time = time + 0.016 end
assert(play_calls == 2, 'matching mod_sig should tolerate seq bump, got ' .. tostring(play_calls))
assert(files['barlo_cmd.json'] == nil)
local ack9 = require('barlo_client_json').decode(files['barlo_cmd_ack.json'])
assert(ack9.ok == true and ack9.id == 9, 'bad ack for seq-tolerant command')

-- Disabled actions: a fresh command must not execute.
files['barlo_config.json'] = '{"enabled":true,"allow_actions":false,"poll_ms":200}'
time = time + 2.0
for i=1,2 do M.update(0.016); time = time + 0.016 end
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":8,"ts_ms":%d,"action":{"type":"play","cards":[1]}}', now)
for i=1,5 do M.update(0.016); time = time + 0.016 end
assert(play_calls == 2, 'disabled mod must not execute actions')
assert(files['barlo_cmd.json'] ~= nil, 'disabled mod leaves command untouched')

-- Control screen (win screen): no observation, screen/control wrapper, and
-- continue_endless is accepted with the control phase even when quiet_now is
-- false (the game pauses itself behind the win overlay).
G.__quiet = false
local control_calls = 0
B.screen = function() return 'win_screen' end
B.is_control_state = function() return true end
B.is_decision_state = function() return false end
B.is_win_screen = function() return true end
B.control_info = function() return {screen = 'win_screen', back = 'b_red', stake = 8, ante = 8, won = true} end
B.state_table = function() error('no observation on control screen') end
B.__sig = 'sig3'
G.FUNCS.exit_overlay_menu = function() control_calls = control_calls + 1; B.__sig = 'sig4' end
files['barlo_config.json'] = '{"enabled":true,"allow_actions":true,"ai_runs_count":false,"poll_ms":200}'
time = time + 2.0
for i = 1, 5 do M.update(0.016); time = time + 0.016 end
assert(files['barlo_state.json']:find('"screen":"win_screen"', 1, true), 'control screen missing from wrapper')
assert(files['barlo_state.json']:find('"state":null', 1, true), 'control screen should have null state')
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":10,"ts_ms":%d,"action":{"type":"continue_endless"},"expected":{"mod_sig":"sig3","phase":"win_screen"}}', now)
for i = 1, 12 do M.update(0.016); time = time + 0.016 end
assert(control_calls == 1, 'continue_endless should execute once, got ' .. tostring(control_calls))
local ack10 = require('barlo_client_json').decode(files['barlo_cmd_ack.json'])
assert(ack10.ok == true and ack10.id == 10 and ack10.settled == true, 'bad control ack ' .. files['barlo_cmd_ack.json'])

-- Game over screen: start_new_run executes and acks.
local start_calls, delete_calls = 0, 0
B.screen = function() return 'game_over' end
B.is_control_state = function() return true end
B.is_decision_state = function() return false end
B.is_win_screen = function() return false end
B.control_info = function() return {screen = 'game_over', back = 'b_red', stake = 8, ante = 5, won = false} end
B.__sig = 'sig5'
G.STATE = G.STATES.GAME_OVER
G.P_CENTERS = { b_red = { key = 'b_red', set = 'Back' } }
G.SETTINGS = { paused = true }
G.GAME.challenge = nil
G.delete_run = function() delete_calls = delete_calls + 1 end
G.start_run = function(_, args) start_calls = start_calls + 1; G.started = args end
Back = function(center) return { center = center } end
time = time + 2.0
for i = 1, 5 do M.update(0.016); time = time + 0.016 end
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":11,"ts_ms":%d,"action":{"type":"start_new_run","back":"b_red","stake":8},"expected":{"mod_sig":"sig5","phase":"game_over"}}', now)
for i = 1, 12 do M.update(0.016); time = time + 0.016 end
assert(delete_calls == 1 and start_calls == 1, 'start_new_run should execute once')
assert(G.started.stake == 8 and G.started.seed == nil)
local ack11 = require('barlo_client_json').decode(files['barlo_cmd_ack.json'])
assert(ack11.ok == true and ack11.id == 11 and ack11.settled == true, 'bad new-run ack ' .. files['barlo_cmd_ack.json'])

-- Asking the AI writes a fresh marker; the mod consumes it and protects the
-- run even without an action command. Stale markers are ignored.
protect_calls = 0
time = time + 0.2
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_ai_used'] = tostring(now)
for i = 1, 3 do M.update(0.016); time = time + 0.016 end
assert(protect_calls >= 1, 'fresh AI-used marker should protect the run')
assert(files['barlo_ai_used'] == nil, 'AI-used marker should be consumed')
protect_calls = 0
time = time + 0.2
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_ai_used'] = tostring(now - 60000)
for i = 1, 3 do M.update(0.016); time = time + 0.016 end
assert(protect_calls == 0, 'stale AI-used marker should not protect')
assert(files['barlo_ai_used'] == nil, 'stale AI-used marker should be consumed')

-- A command must wait while quiet_now is false (e.g. round-eval row events
-- still pending); executing cash_out early removes G.round_eval and crashes
-- the game when those queued events fire.
G.STATE = G.STATES.ROUND_EVAL
B.screen = function() return nil end
B.is_control_state = function() return false end
B.is_decision_state = function() return true end
B.stable_state = function() return true end
B.quiet_now = function() return G.__quiet ~= false end
B.state_table = function() return {state = 'ROUND_EVAL'} end
B.__sig = 'sig6'
G.__quiet = false
local cash_calls = 0
G.FUNCS.cash_out = function() cash_calls = cash_calls + 1; B.__sig = 'sig7' end
files['barlo_config.json'] = '{"enabled":true,"allow_actions":true,"ai_runs_count":false,"poll_ms":200}'
time = time + 2.0
for i = 1, 5 do M.update(0.016); time = time + 0.016 end
sec, frac = math.modf(time)
now = os.time() * 1000 + math.floor(frac * 1000 + 0.5)
files['barlo_cmd.json'] = string.format('{"protocol":1,"id":12,"ts_ms":%d,"action":{"type":"cash_out"},"expected":{"mod_sig":"sig6","phase":"selecting_hand"}}', now)
for i = 1, 5 do M.update(0.016); time = time + 0.016 end
assert(cash_calls == 0, 'cash_out must not execute while quiet_now is false')
G.__quiet = true
for i = 1, 12 do M.update(0.016); time = time + 0.016 end
assert(cash_calls == 1, 'cash_out should execute once the game is quiet')
local ack12 = require('barlo_client_json').decode(files['barlo_cmd_ack.json'])
assert(ack12.ok == true and ack12.id == 12, 'bad quiet ack ' .. files['barlo_cmd_ack.json'])
print('main protocol ok')
