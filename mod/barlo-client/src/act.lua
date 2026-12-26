-- Action validation and execution for the optional Play mode.
--
-- Adapted from upstream AnteZero mod/src/act.lua (MIT, commit
-- 4475dadcdebca50653143f1a6d8185f82c69ddc3), stripped to the action subset
-- Barlo Client uses. No unlock/save/eval/inject helpers are included.
--
-- All indices in action payloads are 1-based, matching the game and the
-- client's FriendlyAction order slots.

local B = require("barlo_client_state")

local A = {}

local function fail(msg)
  error({ barlo_act = true, msg = msg }, 0)
end

local function area_card(area, i, label)
  if type(i) ~= "number" or i ~= math.floor(i) then
    fail((label or "index") .. " must be an integer")
  end
  local cards = area and area.cards or nil
  if not cards or i < 1 or i > #cards then
    fail((label or "index") .. " " .. tostring(i) .. " is out of range")
  end
  return cards[i]
end

local function validate_index(v, name)
  if type(v) ~= "number" or v ~= math.floor(v) or v < 1 or v > 65535 then
    fail(name .. " must be a 1-based integer")
  end
  return v
end

local function validate_cards(cards, label)
  if cards == nil then return {} end
  if type(cards) ~= "table" then fail(label .. " cards must be an array") end
  local out, seen = {}, {}
  for i = 1, #cards do
    local v = cards[i]
    if type(v) ~= "number" or v ~= math.floor(v) or v < 1 or v > #G.hand.cards then
      fail(label .. " card position " .. tostring(v) .. " is out of range")
    end
    if seen[v] then fail(label .. " repeats card position " .. tostring(v)) end
    seen[v] = true
    out[i] = v
  end
  if #out > 5 then fail(label .. " cannot select more than 5 cards") end
  return out
end

local function is_pack_state(s)
  local S = G.STATES or {}
  s = s or G.STATE
  return s == S.TAROT_PACK or s == S.PLANET_PACK or s == S.SPECTRAL_PACK
    or s == S.STANDARD_PACK or s == S.BUFFOON_PACK
end

local function phase_name()
  local screen = B.screen and B.screen() or nil
  if screen then return screen end
  return string.lower(B.vanilla_state_name())
end

function A.phase_name() return phase_name() end

local function require_phase(expected)
  local S = G.STATES or {}
  if expected == "pack" then
    if not is_pack_state() then fail("action requires a booster pack state") end
    return
  end
  if G.STATE ~= S[expected] then
    fail("action requires state " .. expected .. ", current is " .. tostring(B.vanilla_state_name()))
  end
end

local function forced_card(c)
  return c and c.ability and c.ability.forced_selection and true or false
end

local function includes_card(cards, c)
  for _, pos in ipairs(cards) do
    if G.hand.cards[pos] == c then return true end
  end
  return false
end

local function validate_forced(cards)
  for _, c in ipairs(G.hand.cards or {}) do
    if forced_card(c) and not includes_card(cards, c) then
      fail("selection leaves out a forced hand card")
    end
  end
end

local function acts_on_cards(kind, index)
  if kind == "play" or kind == "discard" then return true end
  local area = nil
  if kind == "use" then area = G.consumeables
  elseif kind == "buy_and_use" then area = G.shop_jokers
  elseif kind == "pick" then area = G.pack_cards
  else return false end
  local c = area_card(area, index, kind .. " index")
  local cons = c.ability and c.ability.consumeable
  return (c.config and c.config.center_key == "c_aura")
    or (type(cons) == "table" and (cons.max_highlighted or 0) > 0)
end

local function validate_select_cards(kind, index, cards)
  local requires = acts_on_cards(kind, index)
  if requires and #cards == 0 then
    fail(kind .. " requires hand card targets")
  end
  if requires then validate_forced(cards) end
end

local function validate_action(a)
  if type(a) ~= "table" then fail("action must be a table") end
  local k = a.type
  if type(k) ~= "string" then fail("action.type must be a string") end
  if k == "continue_endless" then
    if not (B.is_win_screen and B.is_win_screen()) then
      fail("continue_endless requires the win screen")
    end
    return { action = a, kind = k, needs_settle = false }
  elseif k == "start_new_run" then
    if not (B.screen and B.screen() == "game_over") then
      fail("start_new_run requires the game over screen")
    end
    local deck = type(a.back) == "string" and G.P_CENTERS[a.back] or nil
    if type(deck) ~= "table" or (deck.set ~= nil and deck.set ~= "Back") then
      fail("start_new_run requires a known deck key")
    end
    if type(a.stake) ~= "number" or a.stake ~= math.floor(a.stake) or a.stake < 1 or a.stake > 8 then
      fail("start_new_run stake must be an integer 1..8")
    end
    if a.seed ~= nil and (type(a.seed) ~= "string" or #a.seed == 0 or #a.seed > 32) then
      fail("start_new_run seed must be a short non-empty string")
    end
    if G.GAME and G.GAME.challenge then fail("challenge runs are not supported") end
    return { action = a, kind = k, back = a.back, stake = math.floor(a.stake), seed = a.seed, needs_settle = false }
  end
  if B.screen and B.screen() then fail("control screen") end
  if G.STATE == G.STATES.GAME_OVER then fail("game over") end

  if k == "select_blind" then
    require_phase("BLIND_SELECT")
    return { action = a, kind = k, needs_settle = false }
  elseif k == "skip_blind" then
    require_phase("BLIND_SELECT")
    local deck = G.GAME.blind_on_deck
    if deck ~= "Small" and deck ~= "Big" then fail("cannot skip " .. tostring(deck)) end
    return { action = a, kind = k, needs_settle = false }
  elseif k == "reroll_boss" then
    require_phase("BLIND_SELECT")
    return { action = a, kind = k, needs_settle = false }
  elseif k == "play" or k == "discard" then
    require_phase("SELECTING_HAND")
    local cards = validate_cards(a.cards, k)
    if #cards == 0 then fail(k .. " requires at least one card") end
    validate_forced(cards)
    return { action = a, kind = k, cards = cards, needs_settle = true }
  elseif k == "use" then
    local index = validate_index(a.index, "use index")
    area_card(G.consumeables, index, "use index")
    local cards = validate_cards(a.cards, "use")
    validate_select_cards("use", index, cards)
    return { action = a, kind = k, index = index, cards = cards, needs_settle = true }
  elseif k == "sell_joker" then
    local index = validate_index(a.index, "sell_joker index")
    area_card(G.jokers, index, "sell_joker index")
    return { action = a, kind = k, index = index, needs_settle = false }
  elseif k == "sell_consumable" then
    local index = validate_index(a.index, "sell_consumable index")
    area_card(G.consumeables, index, "sell_consumable index")
    return { action = a, kind = k, index = index, needs_settle = false }
  elseif k == "buy" then
    require_phase("SHOP")
    local index = validate_index(a.index, "buy index")
    area_card(G.shop_jokers, index, "buy index")
    return { action = a, kind = k, index = index, needs_settle = false }
  elseif k == "buy_and_use" then
    require_phase("SHOP")
    local index = validate_index(a.index, "buy_and_use index")
    area_card(G.shop_jokers, index, "buy_and_use index")
    local cards = validate_cards(a.cards, "buy_and_use")
    validate_select_cards("buy_and_use", index, cards)
    return { action = a, kind = k, index = index, cards = cards, needs_settle = true }
  elseif k == "redeem" then
    require_phase("SHOP")
    local index = validate_index(a.index, "redeem index")
    area_card(G.shop_vouchers, index, "redeem index")
    return { action = a, kind = k, index = index, needs_settle = false }
  elseif k == "open" then
    require_phase("SHOP")
    local index = validate_index(a.index, "open index")
    area_card(G.shop_booster, index, "open index")
    return { action = a, kind = k, index = index, needs_settle = false }
  elseif k == "reroll" or k == "end_shop" then
    require_phase("SHOP")
    return { action = a, kind = k, needs_settle = false }
  elseif k == "cash_out" then
    require_phase("ROUND_EVAL")
    return { action = a, kind = k, needs_settle = false }
  elseif k == "pick" then
    require_phase("pack")
    local index = validate_index(a.index, "pick index")
    area_card(G.pack_cards, index, "pick index")
    local cards = validate_cards(a.cards, "pick")
    validate_select_cards("pick", index, cards)
    return { action = a, kind = k, index = index, cards = cards, needs_settle = true }
  elseif k == "skip_pack" then
    require_phase("pack")
    return { action = a, kind = k, needs_settle = false }
  elseif k == "reorder_jokers" then
    local S = G.STATES or {}
    if not (G.STATE == S.SELECTING_HAND or G.STATE == S.SHOP or G.STATE == S.BLIND_SELECT or is_pack_state()) then
      fail("reorder_jokers is not allowed in this state")
    end
    local n = #(G.jokers and G.jokers.cards or {})
    if n < 2 then fail("reorder_jokers requires at least two jokers") end
    local order = a.order
    if type(order) ~= "table" or #order ~= n then
      fail("reorder_jokers.order must list all " .. n .. " jokers")
    end
    local seen, same = {}, true
    for i = 1, n do
      local v = order[i]
      if type(v) ~= "number" or v ~= math.floor(v) or v < 1 or v > n or seen[v] then
        fail("reorder_jokers.order must be a permutation of 1.." .. n)
      end
      seen[v] = true
      if v ~= i then same = false end
    end
    if same then fail("jokers are already in the target order") end
    return { action = a, kind = k, order = order, needs_settle = false }
  elseif k == "reorder_hand" then
    -- Moves the cards to the front of the hand in this order. It selects
    -- nothing, so a forced card needs no place in it.
    require_phase("SELECTING_HAND")
    local cards = validate_cards(a.cards, k)
    if #cards == 0 then fail("reorder_hand requires at least one card") end
    return { action = a, kind = k, cards = cards, needs_settle = false }
  elseif k == "move_joker" then
    local S = G.STATES or {}
    if not (G.STATE == S.SELECTING_HAND or G.STATE == S.SHOP or G.STATE == S.BLIND_SELECT or is_pack_state()) then
      fail("move_joker is not allowed in this state")
    end
    local n = #(G.jokers and G.jokers.cards or {})
    local from = validate_index(a.from, "move_joker from")
    local to = validate_index(a.to, "move_joker to")
    if from > n or to > n then fail("move_joker position out of range") end
    if from == to then fail("move_joker requires two different positions") end
    return { action = a, kind = k, from = from, to = to, needs_settle = false }
  elseif k == "move_hand" then
    local S = G.STATES or {}
    if not (G.STATE == S.SELECTING_HAND or is_pack_state()) then
      fail("move_hand is not allowed in this state")
    end
    local n = #(G.hand and G.hand.cards or {})
    local from = validate_index(a.from, "move_hand from")
    local to = validate_index(a.to, "move_hand to")
    if from > n or to > n then fail("move_hand position out of range") end
    if from == to then fail("move_hand requires two different positions") end
    return { action = a, kind = k, from = from, to = to, needs_settle = false }
  elseif k == "sort_hand" then
    local S = G.STATES or {}
    if not (G.STATE == S.SELECTING_HAND or is_pack_state()) then
      fail("sort_hand is not allowed in this state")
    end
    if a.by ~= "rank" and a.by ~= "suit" then
      fail("sort_hand.by must be 'rank' or 'suit'")
    end
    return { action = a, kind = k, by = a.by, needs_settle = false }
  else
    fail("unknown action type " .. tostring(k))
  end
end

local function hand_pos(card)
  for i, c in ipairs(G.hand.cards or {}) do
    if c == card then return i end
  end
  return nil
end

local function move_hand_at(from, to)
  local cards = G.hand.cards
  local c = table.remove(cards, from)
  table.insert(cards, to, c)
  if G.hand.set_ranks then G.hand:set_ranks() end
end

-- Port of the simulator's hs_order_play: arrange the selected cards so their
-- hand order matches the requested scoring order.
local function arrange_play_cards(cards)
  local selected = {}
  for i, pos in ipairs(cards) do selected[i] = G.hand.cards[pos] end
  for i = 1, #selected - 1 do
    local first, second = selected[i], selected[i + 1]
    local p, q = hand_pos(second), hand_pos(first)
    if p and q and p < q then move_hand_at(p, q) end
  end
  local out = {}
  for i, c in ipairs(selected) do
    local p = hand_pos(c)
    if not p then fail("hand reorder lost a selected card") end
    out[i] = p
  end
  return out
end

local function apply_death_reorder(cards)
  if #cards == 2 and cards[1] < cards[2] then
    local src, dst = cards[1] - 1, cards[2] - 1
    for k = dst - 1, src, -1 do
      move_hand_at(k + 1, k + 2)
    end
    return { src + 1, src + 2 }
  end
  return cards
end

local function highlight(cards)
  G.hand:unhighlight_all()
  for _, pos in ipairs(cards) do
    local c = area_card(G.hand, pos, "hand position")
    if not c.highlighted then G.hand:add_to_highlighted(c) end
  end
end

-- Validate the action and perform the selection/highlight phase. Returns a
-- prepared table; if prepared.needs_settle is true, the caller waits for the
-- game to settle before calling execute().
function A.prepare(a)
  local prep = validate_action(a)
  if type(prep) ~= "table" then fail("action did not produce a prepared move") end
  local k = prep.kind
  if k == "play" then
    prep.cards = arrange_play_cards(prep.cards)
    highlight(prep.cards)
    prep.needs_settle = true
  elseif k == "discard" then
    highlight(prep.cards)
    prep.needs_settle = true
  elseif k == "use" or k == "buy_and_use" or k == "pick" then
    if #prep.cards > 0 then
      if k == "use" then
        local c = G.consumeables.cards[prep.index]
        if c and c.config and c.config.center_key == "c_death" then
          prep.cards = apply_death_reorder(prep.cards)
        end
      end
      highlight(prep.cards)
    else
      G.hand:unhighlight_all()
    end
    prep.needs_settle = true
  end
  return prep
end

local function is_rearrange(k)
  return k == "reorder_jokers" or k == "reorder_hand" or k == "move_joker"
    or k == "move_hand" or k == "sort_hand"
end

function A.execute(prep)
  local k = prep.kind
  local a = prep.action
  if k == "select_blind" then
    local key = G.GAME.round_resets.blind_choices[G.GAME.blind_on_deck]
    G.FUNCS.select_blind({ config = { ref_table = G.P_BLINDS[key] }, UIBox = G.blind_select_opts[string.lower(G.GAME.blind_on_deck)] })
  elseif k == "skip_blind" then
    G.FUNCS.skip_blind({ UIBox = G.blind_select_opts[string.lower(G.GAME.blind_on_deck)] })
  elseif k == "reroll_boss" then
    G.FUNCS.reroll_boss()
  elseif k == "play" then
    G.FUNCS.play_cards_from_highlighted()
  elseif k == "discard" then
    G.FUNCS.discard_cards_from_highlighted()
  elseif k == "use" then
    G.FUNCS.use_card({ config = { ref_table = area_card(G.consumeables, prep.index, "use index") } })
  elseif k == "sell_joker" then
    G.FUNCS.sell_card({ config = { ref_table = area_card(G.jokers, prep.index, "sell_joker index") } })
  elseif k == "sell_consumable" then
    G.FUNCS.sell_card({ config = { ref_table = area_card(G.consumeables, prep.index, "sell_consumable index") } })
  elseif k == "buy" then
    if G.FUNCS.buy_from_shop({ config = { ref_table = area_card(G.shop_jokers, prep.index, "buy index") } }) == false then
      fail("no room for the card")
    end
  elseif k == "buy_and_use" then
    G.FUNCS.buy_from_shop({ config = { ref_table = area_card(G.shop_jokers, prep.index, "buy_and_use index"), id = "buy_and_use" } })
  elseif k == "redeem" then
    G.FUNCS.use_card({ config = { ref_table = area_card(G.shop_vouchers, prep.index, "redeem index") } })
  elseif k == "open" then
    G.FUNCS.use_card({ config = { ref_table = area_card(G.shop_booster, prep.index, "open index") } })
  elseif k == "reroll" then
    G.FUNCS.reroll_shop()
  elseif k == "end_shop" then
    G.FUNCS.toggle_shop()
  elseif k == "cash_out" then
    G.FUNCS.cash_out({ config = {} })
  elseif k == "pick" then
    G.FUNCS.use_card({ config = { ref_table = area_card(G.pack_cards, prep.index, "pick index") } })
  elseif k == "skip_pack" then
    G.FUNCS.skip_booster()
  elseif k == "reorder_jokers" then
    local old = G.jokers.cards
    local new = {}
    for i, pos in ipairs(prep.order) do new[i] = old[pos] end
    for i = 1, #new do old[i] = new[i] end
    if G.jokers.set_ranks then G.jokers:set_ranks() end
  elseif k == "continue_endless" then
    if G.FUNCS and type(G.FUNCS.exit_overlay_menu) == "function" then
      G.FUNCS.exit_overlay_menu()
    else
      fail("Endless Mode control is unavailable")
    end
  elseif k == "start_new_run" then
    local back = G.P_CENTERS[prep.back]
    if not back then fail("unknown deck " .. tostring(prep.back)) end
    if G.OVERLAY_MENU and G.FUNCS and type(G.FUNCS.exit_overlay_menu) == "function" then
      pcall(G.FUNCS.exit_overlay_menu)
    end
    if G.SETTINGS then G.SETTINGS.paused = false end
    if Back and G.GAME then
      pcall(function() G.GAME.viewed_back = Back(back) end)
    end
    if type(G.delete_run) == "function" then
      pcall(function() G:delete_run() end)
    end
    if type(G.start_run) == "function" then
      G:start_run({ stake = prep.stake, seed = prep.seed })
      if Back and G.GAME then
        pcall(function() G.GAME.viewed_back = Back(back) end)
      end
    else
      fail("cannot start a new run in this game state")
    end
  elseif k == "reorder_hand" then
    local moved = {}
    for i, pos in ipairs(prep.cards) do moved[i] = G.hand.cards[pos] end
    for i, c in ipairs(moved) do move_hand_at(hand_pos(c), i) end
  elseif k == "move_joker" then
    local c = table.remove(G.jokers.cards, prep.from)
    table.insert(G.jokers.cards, prep.to, c)
    if G.jokers.set_ranks then G.jokers:set_ranks() end
  elseif k == "move_hand" then
    move_hand_at(prep.from, prep.to)
  elseif k == "sort_hand" then
    if prep.by == "suit" then
      if G.FUNCS and G.FUNCS.sort_hand_suit then G.FUNCS.sort_hand_suit() end
    else
      if G.FUNCS and G.FUNCS.sort_hand_value then G.FUNCS.sort_hand_value() end
    end
  else
    fail("unknown prepared action " .. tostring(k))
  end
  if B.note_action then
    B.note_action(is_rearrange(k))
  elseif is_rearrange(k) then
    B.rearranges = math.min((B.rearranges or 0) + 1, 255)
  else
    B.rearranges = 0
  end
  return true
end

function A.error_text(e)
  if type(e) == "table" and e.barlo_act then return e.msg end
  return tostring(e)
end

-- Exposed for Lua unit tests.
A._validate = validate_action
A._arrange_play_cards = arrange_play_cards
A._apply_death_reorder = apply_death_reorder

return A
