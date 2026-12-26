-- Companion mod state dump. Adapted from upstream AnteZero mod/src/state.lua
-- (MIT, commit 4475dadcdebca50653143f1a6d8185f82c69ddc3); standalone
-- (Lovely-only, no Steamodded).
-- Original header: State dump: a port of H.state() from sim/oracle/lua/harness.lua. The
-- top-level keys/shape are identical so `canon::from_lua` (Rust) and
-- antezero_bridge.canon.from_lua (Python) consume it unchanged. Extra
-- information lives under the `az` key, which canon ignores.

local json = require("barlo_client_json")
local B = {}

local function vanilla_suit_original(v)
  return v
end

local function edition_of(c)
  return c.edition and c.edition.type or nil
end

-- The card's place in its area's highlight list, false if it is not
-- highlighted.
local function highlight_place(c)
  for i, h in ipairs(c.area and c.area.highlighted or {}) do
    if h == c then return i end
  end
  return false
end

local function card_info(c)
  local t = {
    key = c.config.center_key,
    sort_id = c.sort_id,
    edition = edition_of(c) or json.null,
    debuff = c.debuff or false,
    cost = c.cost,
    sell_cost = c.sell_cost,
    facing = c.facing,
  }
  if c.ability.set == 'Default' or c.ability.set == 'Enhanced' then
    t.card = c.config.card_key
    t.highlighted = highlight_place(c)
    t.seal = c.seal or json.null
    t.rank = c.base.id
    t.suit = c.base.suit
    t.bonus = c.ability.bonus
    t.perma_bonus = c.ability.perma_bonus
    t.times_played = c.base.times_played
    t.suit_nominal_original = vanilla_suit_original(c.base.suit_nominal_original)
  end
  t.base_cost = c.base_cost
  t.extra_cost = c.extra_cost
  t.added_to_deck = c.added_to_deck or false
  local ab = {}
  for kk, vv in pairs(c.ability) do
    local tv = type(vv)
    if tv == 'number' or tv == 'string' or tv == 'boolean' then ab[kk] = vv
    elseif tv == 'table' and kk == 'extra' then
      local e = {}
      for k3, v3 in pairs(vv) do if type(v3) ~= 'table' then e[k3] = v3 end end
      ab.extra = e
    end
  end
  ab.consumeable = nil
  t.ability = ab
  return t
end

local function area_info(area)
  local out = {__array = true}
  if area and area.cards then
    for i, c in ipairs(area.cards) do out[i] = card_info(c) end
  end
  return out
end

function B.vanilla_voucher(v)
  return v
end

-- The run's rules beyond its deck and stake (the importer refuses any it
-- does not have) and what the profile keeps out of the pools
-- (`get_current_pool`): the cards it has not unlocked, and the tags whose
-- prerequisite it has not discovered.
local function rules_and_profile(s, g)
  local m = {}
  for k, v in pairs(g.modifiers or {}) do
    if type(v) == 'table' then
      for k2, v2 in pairs(v) do m[k .. '.' .. tostring(k2)] = v2 end
    else
      m[k] = v
    end
  end
  s.modifiers = m
  s.challenge = g.challenge or json.null
  s.vouchers_in_shop = g.starting_params.vouchers_in_shop or json.null
  s.boosters_in_shop = g.starting_params.boosters_in_shop or json.null
  local p = g.starting_params -- what of it holds after the run's start (Steamodded adds the limits)
  s.starting_params = {ante_scaling = p.ante_scaling, no_faces = p.no_faces, erratic_suits_and_ranks = p.erratic_suits_and_ranks,
                       play_limit = p.play_limit or json.null, discard_limit = p.discard_limit or json.null}
  local POOLS = {Joker = true, Tarot = true, Planet = true, Spectral = true, Voucher = true}
  s.locked = {__array = true}
  for k, v in pairs(G.P_CENTERS) do
    if v.unlocked == false and POOLS[v.set] then s.locked[#s.locked+1] = k end
  end
  table.sort(s.locked)
  s.tags_locked = {__array = true}
  for k, v in pairs(G.P_TAGS) do
    if v.requires and not (G.P_CENTERS[v.requires] and G.P_CENTERS[v.requires].discovered) then s.tags_locked[#s.tags_locked+1] = k end
  end
  table.sort(s.tags_locked)
end

-- What the game may leave nil, written as null: a dump without the key is
-- then refused.
local NILS = {
  'blind_on_deck', 'blind_selected', 'voucher', 'pack_cards', 'pack_choices', 'pack_interrupt', 'last_hand_played',
  'last_tarot_planet', 'dollar_buffer', 'temp_reroll_cost', 'temp_handsize', 'hand_real_limit', 'joker_real_limit',
  'consumable_real_limit', 'mail', 'consumeable_usage_total',
}
local BLIND_NILS = {'disabled', 'only_hand', 'discards_sub', 'hands_sub'}

local function nulls(t, keys)
  for _, k in ipairs(keys) do
    if t[k] == nil then t[k] = json.null end
  end
end

-- What a simulator built from the dump needs beyond the compared state
-- (see `sim::dump`), as the harness's H.state adds it.
local function sim_state(s, g)
  local function true_keys(t, keep)
    local out = {__array = true}
    for k, v in pairs(t or {}) do if v and (not keep or keep(v)) then out[#out+1] = k end end
    table.sort(out)
    return out
  end
  s.back = g.selected_back.effect.center.key
  s.stake = g.stake
  s.win_ante = g.win_ante
  s.sort_id = G.sort_id
  s.win_notified = g.win_notified or false
  s.dollar_buffer = g.dollar_buffer
  s.rental_rate = g.rental_rate
  s.perishable_rounds = g.perishable_rounds
  s.joker_rate = g.joker_rate
  s.joker_buffer = g.joker_buffer
  s.consumeable_buffer = g.consumeable_buffer
  s.consumeable_usage_total = g.consumeable_usage_total
  s.planets_used = true_keys(g.consumeable_usage, function(v) return v.set == 'Planet' end)
  s.shop_open = G.shop ~= nil
  s.shop_free = g.shop_free or false
  s.shop_d6ed = g.shop_d6ed or false
  s.first_shop_buffoon = g.first_shop_buffoon or false
  s.reroll_cost_increase = g.current_round.reroll_cost_increase
  s.temp_reroll_cost = g.round_resets.temp_reroll_cost
  s.temp_handsize = g.round_resets.temp_handsize
  s.round_bonus = {next_hands = g.round_bonus.next_hands, discards = g.round_bonus.discards}
  s.used_packs = {__array = true}
  for i, p in ipairs(g.current_round.used_packs or {}) do s.used_packs[i] = p end
  s.pack_interrupt = g.PACK_INTERRUPT and B.state_name(g.PACK_INTERRUPT)
  s.facing_blind = g.facing_blind or false
  s.last_blind_boss = (g.last_blind and g.last_blind.boss) or false
  s.bosses_used = g.bosses_used
  s.blind_selected = g.round_resets.blind and g.round_resets.blind.name
  s.orbital_choices = {__array = true}
  for ante, c in pairs(g.orbital_choices or {}) do
    s.orbital_choices[#s.orbital_choices+1] = {ante = ante, Small = c.Small or json.null, Big = c.Big or json.null, Boss = c.Boss or json.null}
  end
  table.sort(s.orbital_choices, function(a, b) return a.ante < b.ante end)
  s.idol_card = {rank = g.current_round.idol_card.rank, suit = g.current_round.idol_card.suit, id = g.current_round.idol_card.id or json.null}
  s.mail_card = {rank = g.current_round.mail_card.rank, id = g.current_round.mail_card.id or json.null}
  s.hand_real_limit = G.hand and G.hand.config.real_card_limit
  s.joker_real_limit = G.jokers and G.jokers.config.real_card_limit
  s.consumable_real_limit = G.consumeables and G.consumeables.config.real_card_limit
  if g.blind then
    s.blind.mult = g.blind.mult
    s.blind.triggered = g.blind.triggered or false
    s.blind.prepped = g.blind.prepped or false
    s.blind.hands = true_keys(g.blind.hands)
    s.blind.only_hand = g.blind.only_hand or nil
    s.blind.discards_sub = g.blind.discards_sub
    s.blind.hands_sub = g.blind.hands_sub
    nulls(s.blind, BLIND_NILS)
  end
  rules_and_profile(s, g)
  nulls(s, NILS)
end


function B.state_name(s)
  local names = {}
  for k, v in pairs(G.STATES or {}) do names[v] = k end
  return names[s] or tostring(s)
end

function B.vanilla_state_name()
  return B.state_name(G.STATE)
end

function B.is_pack_state(s)
  s = s or G.STATE
  local S = G.STATES or {}
  return s == S.TAROT_PACK or s == S.PLANET_PACK or s == S.SPECTRAL_PACK or s == S.STANDARD_PACK or s == S.BUFFOON_PACK
end

function B.blocking_pending()
  local n = 0
  local queues = G.E_MANAGER and G.E_MANAGER.queues
  local base = queues and queues.base or {}
  for _, ev in ipairs(base) do
    if ev.blocking then n = n + 1 end
  end
  return n
end

function B.stable_state()
  local s = G.STATE
  local S = G.STATES or {}
  if B.is_win_screen() then return true end
  if s == S.SELECTING_HAND then return G.STATE_COMPLETE and G.buttons ~= nil end
  if s == S.SHOP then return G.STATE_COMPLETE and G.shop ~= nil and G.shop_jokers ~= nil end
  if s == S.BLIND_SELECT then return G.STATE_COMPLETE and G.blind_select ~= nil end
  if s == S.ROUND_EVAL then return G.STATE_COMPLETE and G.round_eval ~= nil and G.GAME.current_round.dollars ~= nil end
  if B.is_pack_state(s) then
    return G.STATE_COMPLETE and G.pack_cards ~= nil and G.pack_cards.cards ~= nil and #G.pack_cards.cards > 0
  end
  if s == S.GAME_OVER then return G.STATE_COMPLETE == true end
  return false
end

function B.is_win_screen()
  local ok, res = pcall(function()
    return G and G.OVERLAY_MENU and G.STATE ~= (G.STATES and G.STATES.GAME_OVER)
      and G.OVERLAY_MENU.get_UIE_by_ID ~= nil
      and G.OVERLAY_MENU:get_UIE_by_ID('you_win_UI') ~= nil
  end)
  return ok and res == true
end

function B.screen()
  if not (G and G.GAME and G.STATES) then return nil end
  if G.STATE == G.STATES.GAME_OVER then return "game_over" end
  if B.is_win_screen() then return "win_screen" end
  return nil
end

function B.is_control_state()
  return B.screen() ~= nil
end

function B.control_info()
  local screen = B.screen()
  if not screen then return nil end
  local g = G.GAME
  local back = nil
  if g.selected_back and g.selected_back.effect and g.selected_back.effect.center then
    back = g.selected_back.effect.center.key
  elseif g.selected_back_key then
    back = g.selected_back_key.key
  end
  return {
    screen = screen,
    back = back,
    stake = g.stake,
    seed = g.pseudorandom and g.pseudorandom.seed or nil,
    ante = g.round_resets and g.round_resets.ante or nil,
    dollars = g.dollars,
    won = g.won,
    win_ante = g.win_ante,
    challenge = g.challenge,
  }
end

function B.quiet_now()
  if not (G and G.E_MANAGER and G.CONTROLLER and G.GAME) then return false end
  -- Win and game-over screens are control states: the game pauses itself and
  -- opens an overlay menu there, and its blocking events/locks may never clear
  -- while paused. Treat the stable control screen itself as quiet so commands
  -- (Endless Mode / Start new run) are still read and acknowledged.
  if B.screen() ~= nil then
    -- The game pauses on these screens, so pending stop_use decrements may
    -- never run and G.GAME.STOP_USE can stay non-zero. The stable control
    -- screen itself is settled.
    return B.stable_state()
  end
  local locked = false
  for _, v in pairs(G.CONTROLLER.locks or {}) do if v then locked = true end end
  local paused_or_menu = (G.SETTINGS and G.SETTINGS.paused) or G.OVERLAY_MENU ~= nil
  return B.blocking_pending() == 0 and not locked and B.stable_state()
    and (G.GAME.STOP_USE or 0) == 0 and not paused_or_menu
end

function B.is_decision_state()
  local s = G.STATE
  local S = G.STATES or {}
  if s == S.SELECTING_HAND or s == S.BLIND_SELECT or s == S.SHOP or s == S.ROUND_EVAL then return true end
  return B.is_pack_state(s)
end

function B.is_settled()
  return (B.quiet or 0) >= 3
end

function B.smods_only_rng(k)
  local patterns = {'^soul_smods_', '^small$', '^big$'}
  for _, pat in ipairs(patterns) do
    if tostring(k):find(pat) then return true end
  end
  return false
end

function B.is_bridge()
  return false
end

B.frame = B.frame or 0
B.quiet = B.quiet or 0
B.pack_size = B.pack_size
B.rearranges = B.rearranges or 0
B.rearrange_epoch = B.rearrange_epoch

-- Coarse state counters that do not change on a reorder but do change when
-- any other player action happens. Used to reset the consecutive-rearrange
-- counter even if an action was taken outside the companion mod.
function B.rearrange_epoch_key()
  local g = (G and G.GAME) or {}
  local hand = G and G.hand and G.hand.cards or {}
  local jokers = G and G.jokers and G.jokers.cards or {}
  local cons = G and G.consumeables and G.consumeables.cards or {}
  return table.concat({
    tostring(B.vanilla_state_name()), tostring(g.round_resets and g.round_resets.ante),
    tostring(g.round), tostring(g.hands_played), tostring(g.dollars), tostring(g.chips),
    tostring(g.pack_choices), tostring(#hand), tostring(#jokers), tostring(#cons),
  }, "|")
end

function B.note_action(reorder)
  local ep = B.rearrange_epoch_key()
  if reorder then
    if B.rearrange_epoch ~= nil and B.rearrange_epoch ~= ep then B.rearranges = 0 end
    B.rearrange_epoch = ep
    B.rearranges = math.min((B.rearranges or 0) + 1, 255)
  else
    B.rearranges = 0
    B.rearrange_epoch = ep
  end
end

function B.state_table()
  local ep = B.rearrange_epoch_key()
  if B.rearrange_epoch ~= nil and B.rearrange_epoch ~= ep then B.rearranges = 0 end
  B.rearrange_epoch = ep
  local g = G.GAME
  local s = {
    frame = B.frame,
    state = B.vanilla_state_name(),
    ante = g.round_resets.ante,
    round = g.round,
    dollars = g.dollars,
    chips = g.chips,
    hands_left = g.current_round.hands_left,
    discards_left = g.current_round.discards_left,
    reroll_cost = g.current_round.reroll_cost,
    blind = g.blind and {name = g.blind.name, chips = g.blind.chips, disabled = g.blind.disabled, dollars = g.blind.dollars} or nil,
    blind_on_deck = g.blind_on_deck,
    blind_states = g.round_resets.blind_states,
    blind_choices = g.round_resets.blind_choices,
    blind_tags = g.round_resets.blind_tags,
    voucher = B.vanilla_voucher(g.current_round.voucher),
    hand = area_info(G.hand),
    deck = area_info(G.deck),
    discard = area_info(G.discard),
    jokers = area_info(G.jokers),
    consumables = area_info(G.consumeables),
    shop_jokers = area_info(G.shop_jokers),
    shop_vouchers = area_info(G.shop_vouchers),
    shop_booster = area_info(G.shop_booster),
    pack_cards = G.pack_cards and area_info(G.pack_cards) or nil,
    pack_choices = g.pack_choices,
    joker_limit = G.jokers and G.jokers.config.card_limit,
    consumable_limit = G.consumeables and G.consumeables.config.card_limit,
    hand_limit = G.hand and G.hand.config.card_limit,
    hands = {},
    rng = {},
    won = g.won,
    skips = g.skips,
    free_rerolls = g.current_round.free_rerolls,
    rr_hands = g.round_resets.hands,
    rr_discards = g.round_resets.discards,
    rr_reroll_cost = g.round_resets.reroll_cost,
    interest_cap = g.interest_cap,
    interest_amount = g.interest_amount,
    discount_percent = g.discount_percent,
    bankrupt_at = g.bankrupt_at,
    probabilities = g.probabilities.normal,
    shop_joker_max = g.shop.joker_max,
    tarot_rate = g.tarot_rate, planet_rate = g.planet_rate, edition_rate = g.edition_rate,
    playing_card_rate = g.playing_card_rate, spectral_rate = g.spectral_rate,
    last_hand_played = g.last_hand_played,
    last_tarot_planet = g.last_tarot_planet,
    most_played = g.current_round.most_played_poker_hand,
    round_dollars = g.current_round.dollars,
    idol = {rank = g.current_round.idol_card.id, suit = g.current_round.idol_card.suit},
    mail = g.current_round.mail_card.id,
    ancient = g.current_round.ancient_card.suit,
    castle = g.current_round.castle_card.suit,
    hands_played = g.hands_played,
    hands_played_round = g.current_round.hands_played,
    discards_used = g.current_round.discards_used,
    unused_discards = g.unused_discards,
    ecto_minus = g.ecto_minus,
    gros_michel_extinct = g.pool_flags.gros_michel_extinct or false,
    boss_rerolled = g.round_resets.boss_rerolled,
    starting_deck_size = g.starting_deck_size,
    sort_mode = G.hand and G.hand.config.sort,
    pack_size = B.pack_size or g.pack_size, -- vanilla value (SMODS leaves pack_size alone)
  }
  local function keys_of(t)
    local out = {__array = true}
    for k, v in pairs(t or {}) do if v then out[#out+1] = k end end
    table.sort(out)
    return out
  end
  -- Vanilla (name-based) used_jokers in a bridge session (see core.lua),
  -- else the game's own; SMODS's key-based set also goes to az.
  s.used_jokers = keys_of(g.used_jokers)
  local uv = {__array = true}
  for k, v in pairs(g.used_vouchers) do if v then uv[#uv+1] = k end end
  table.sort(uv)
  s.used_vouchers = uv
  s.tag_info = {__array = true}
  for i, t in ipairs(g.tags) do s.tag_info[i] = {key = t.key, triggered = t.triggered, orbital = t.ability and t.ability.orbital_hand or json.null} end
  for k, v in pairs(g.hands) do
    s.hands[k] = {level = v.level, chips = v.chips, mult = v.mult, played = v.played, played_this_round = v.played_this_round, visible = v.visible}
  end
  sim_state(s, g)
  local extra_rng = {}
  for k, v in pairs(g.pseudorandom) do
    if B.smods_only_rng(k) then extra_rng[k] = v else s.rng[k] = v end
  end
  s.az = {
    raw_state = B.state_name(G.STATE),
    booster = nil,
    seed = g.pseudorandom and g.pseudorandom.seed or nil,
    stake = g.stake,
    back = g.selected_back_key and g.selected_back_key.key or nil,
    settled = B.is_settled(),
    paused = G.SETTINGS.paused and true or false,
    smods_used_jokers = keys_of(g.used_jokers),
    smods_rng = extra_rng,
    steamodded = false,
    rearranges = B.rearranges or 0,
  }
  return s
end

-- Compact signature of the current decision-relevant game state. The client
-- sends the signature it saw back with an action command; the mod refuses to
-- execute if the live game no longer matches it.
function B.state_signature()
  if not (G and G.GAME) then return "" end
  local parts = {}
  local function add(v) parts[#parts + 1] = tostring(v == nil and "" or v) end
  local function area(area)
    for _, c in ipairs(area and area.cards or {}) do
      add(c.sort_id or "")
      add(c.config and c.config.center_key or "")
    end
    add("|")
  end
  add(B.vanilla_state_name())
  add(B.screen() or "")
  add(G.GAME.won and "won" or "")
  add(G.GAME.round_resets and G.GAME.round_resets.ante or "")
  add(G.GAME.round or "")
  add(G.GAME.dollars or "")
  add(G.GAME.chips or "")
  add(G.GAME.blind and G.GAME.blind.name or "")
  add(G.GAME.current_round and G.GAME.current_round.hands_left or "")
  add(G.GAME.current_round and G.GAME.current_round.discards_left or "")
  add(G.GAME.pack_choices or "")
  area(G.hand)
  area(G.jokers)
  area(G.consumeables)
  area(G.shop_jokers)
  area(G.shop_vouchers)
  area(G.shop_booster)
  area(G.pack_cards)
  return table.concat(parts, ",")
end

function B.state()
  return json.encode(B.state_table())
end

return B
