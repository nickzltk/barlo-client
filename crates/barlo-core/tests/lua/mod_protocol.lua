-- LuaJIT protocol/state-machine smoke test for the companion mod main loop.
-- Run from the repository root by tests/lua_mod.rs.
package.preload['barlo_client_json'] = function() return dofile('mod/barlo-client/src/json.lua') end
package.preload['barlo_client_config'] = function() return {enabled = true, allow_actions = false, poll_ms = 200} end
local B = {frame = 0, quiet = 0, __sig = 'sig1'}
function B.vanilla_state_name() return 'SELECTING_HAND' end
function B.quiet_now() return G.__quiet ~= false end
function B.is_decision_state() return true end
function B.state_signature() return B.__sig end
function B.state_table() return {state = 'SELECTING_HAND'} end
function B.is_pack_state() return false end
package.preload['barlo_client_state'] = function() return B end
package.preload['barlo_client_act'] = function() return dofile('mod/barlo-client/src/act.lua') end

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
print('main protocol ok')
