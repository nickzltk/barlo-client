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
        "mod/barlo-client/src/act.lua",
        "mod/barlo-client/src/profile_guard.lua",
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
      assert(cfg.allow_actions == false)
      assert(cfg.ai_runs_count == false)
      local json = require('barlo_client_json')
      local enc = json.encode({seq = 1, state = {a = true}})
      assert(enc:find('"seq":1', 1, true))
      assert(enc:find('"state":{"a":true}', 1, true))
      local dec = json.decode('{"protocol":1,"id":2,"action":{"type":"cash_out"}}')
      assert(dec.protocol == 1 and dec.id == 2 and dec.action.type == 'cash_out')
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

#[test]
fn companion_mod_action_module_validates_and_orders_cards() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ok = Command::new("luajit")
        .arg("-v")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("luajit not installed — skipping Lua action-module test");
        return;
    }
    let script = r#"
      package.preload['barlo_client_json'] = function()
        return dofile('mod/barlo-client/src/json.lua')
      end
      package.preload['barlo_client_state'] = function()
        return dofile('mod/barlo-client/src/state.lua')
      end
      package.path = 'mod/barlo-client/src/?.lua;' .. package.path
      local A = dofile('mod/barlo-client/src/act.lua')

      local function card(key, center, sort_id)
        return {
          key = key, sort_id = sort_id or 1,
          config = { center_key = center or key },
          ability = {},
          highlighted = false,
        }
      end
      local function area(cards)
        return {
          cards = cards,
          unhighlight_all = function(self)
            for _, c in ipairs(self.cards) do c.highlighted = false end
            self.highlighted = {}
          end,
          add_to_highlighted = function(self, c)
            c.highlighted = true
            self.highlighted = self.highlighted or {}
            self.highlighted[#self.highlighted + 1] = c
          end,
          set_ranks = function(self) self.ranked = true end,
        }
      end
      local calls = {}
      G = {
        STATES = {
          SELECTING_HAND = 1, SHOP = 2, BLIND_SELECT = 3, ROUND_EVAL = 4,
          TAROT_PACK = 5, PLANET_PACK = 6, SPECTRAL_PACK = 7,
          STANDARD_PACK = 8, BUFFOON_PACK = 9, GAME_OVER = 10,
        },
        STATE = 1,
        GAME = {
          round_resets = { ante = 1, blind_choices = { Small = 'bl_small' } },
          round = 1, dollars = 4, chips = 0, blind_on_deck = 'Small',
          current_round = { hands_left = 4, discards_left = 3 },
          blind = { name = 'Small' }, pack_choices = 1,
        },
        hand = area({ card('A', 'c_base', 1), card('B', 'c_base', 2), card('C', 'c_base', 3) }),
        jokers = area({ card('J1', 'j_a', 10), card('J2', 'j_b', 11), card('J3', 'j_c', 12) }),
        consumeables = area({ card('Death', 'c_death', 20) }),
        shop_jokers = area({ card('Shop1', 'j_x', 30) }),
        shop_vouchers = area({ card('Voucher', 'v_x', 31) }),
        shop_booster = area({ card('Pack', 'p_x', 32) }),
        pack_cards = area({ card('PackCard', 'j_y', 33) }),
        P_BLINDS = { bl_small = { name = 'Small' } },
        blind_select_opts = { small = {} },
        FUNCS = {},
      }
      local function fn(name)
        return function(...) calls[#calls + 1] = { name = name, args = { ... } }; return true end
      end
      for _, name in ipairs({
        'select_blind', 'skip_blind', 'reroll_boss', 'play_cards_from_highlighted',
        'discard_cards_from_highlighted', 'use_card', 'sell_card', 'buy_from_shop',
        'reroll_shop', 'toggle_shop', 'cash_out', 'skip_booster',
      }) do G.FUNCS[name] = fn(name) end

      -- Ordered play: cards {2,1} must reorder B before A in hand.
      local prep = A.prepare({ type = 'play', cards = { 2, 1 } })
      assert(G.hand.cards[1].key == 'B' and G.hand.cards[2].key == 'A')
      assert(#G.hand.highlighted == 2)
      assert(prep.needs_settle == true)
      A.execute(prep)
      assert(calls[#calls].name == 'play_cards_from_highlighted')

      -- Forced card must be included.
      G.hand.cards = { card('A', 'c_base', 1), card('B', 'c_base', 2) }
      G.hand.cards[1].ability.forced_selection = true
      G.hand = area(G.hand.cards)
      local ok, err = pcall(A.prepare, { type = 'play', cards = { 2 } })
      assert(not ok, 'forced card omission should fail')
      local ok2 = pcall(A.prepare, { type = 'play', cards = { 1, 2 } })
      assert(ok2)

      -- Death source before target reorders hand and highlights the right pair.
      G.hand = area({ card('A', 'c_base', 1), card('B', 'c_base', 2), card('C', 'c_base', 3) })
      local dprep = A.prepare({ type = 'use', index = 1, cards = { 1, 3 } })
      assert(G.hand.cards[1].key == 'C' and G.hand.cards[2].key == 'A' and G.hand.cards[3].key == 'B')
      assert(#G.hand.highlighted == 2)
      A.execute(dprep)
      assert(calls[#calls].name == 'use_card')

      -- Reorder jokers direct permutation.
      local rprep = A.prepare({ type = 'reorder_jokers', order = { 3, 1, 2 } })
      A.execute(rprep)
      assert(G.jokers.cards[1].key == 'J3' and G.jokers.cards[2].key == 'J1' and G.jokers.cards[3].key == 'J2')
      local same_ok = pcall(A.prepare, { type = 'reorder_jokers', order = { 1, 2, 3 } })
      assert(not same_ok)

      -- Reorder hand: the picks go to the front, the rest keep their order.
      local function hand_keys()
        local keys = {}
        for i, c in ipairs(G.hand.cards) do keys[i] = c.key end
        return table.concat(keys)
      end
      local function five()
        G.hand = area({ card('A', 'c_base', 1), card('B', 'c_base', 2), card('C', 'c_base', 3),
          card('D', 'c_base', 4), card('E', 'c_base', 5) })
      end
      for _, case in ipairs({
        { { 3, 2 }, 'CBADE' }, { { 5 }, 'EABCD' }, { { 2, 4, 1 }, 'BDACE' },
        { { 5, 4, 3, 2, 1 }, 'EDCBA' }, { { 1, 5 }, 'AEBCD' },
      }) do
        five()
        A.execute(A.prepare({ type = 'reorder_hand', cards = case[1] }))
        assert(hand_keys() == case[2], hand_keys())
      end
      for _, bad in ipairs({ {}, { 0 }, { 6 }, { 2, 2 }, { 1.5 }, { 'x' } }) do
        five()
        assert(not pcall(A.prepare, { type = 'reorder_hand', cards = bad }))
        assert(hand_keys() == 'ABCDE')
      end
      assert(not pcall(A.prepare, { type = 'reorder_hand' }))
      G.STATE = G.STATES.SHOP
      assert(not pcall(A.prepare, { type = 'reorder_hand', cards = { 2 } }))
      assert(hand_keys() == 'ABCDE')

      -- Upstream-style move/sort actions.
      G.STATE = G.STATES.SELECTING_HAND
      G.hand = area({ card('A', 'c_base', 1), card('B', 'c_base', 2), card('C', 'c_base', 3) })
      local Bst = require('barlo_client_state')
      local mv = A.prepare({ type = 'move_hand', from = 1, to = 3 })
      A.execute(mv)
      assert(hand_keys() == 'BCA', hand_keys())
      assert(Bst.rearranges == 1, 'move_hand should count one rearrange')
      local mj = A.prepare({ type = 'move_joker', from = 1, to = 3 })
      A.execute(mj)
      assert(G.jokers.cards[1].key == 'J1' and G.jokers.cards[2].key == 'J2' and G.jokers.cards[3].key == 'J3')
      assert(Bst.rearranges == 2, 'move_joker should count one rearrange')
      local sort_calls = {}
      G.FUNCS.sort_hand_value = function() sort_calls[#sort_calls+1] = 'rank' end
      G.FUNCS.sort_hand_suit = function() sort_calls[#sort_calls+1] = 'suit' end
      A.execute(A.prepare({ type = 'sort_hand', by = 'suit' }))
      assert(sort_calls[#sort_calls] == 'suit')
      assert(Bst.rearranges == 3, 'sort_hand should count one rearrange')
      assert(not pcall(A.prepare, { type = 'sort_hand', by = 'bad' }))
      assert(not pcall(A.prepare, { type = 'move_hand', from = 1, to = 1 }))

      -- Blind selection actions prepare and execute.
      G.STATE = G.STATES.BLIND_SELECT
      local bprep = A.prepare({ type = 'select_blind' })
      assert(bprep and bprep.needs_settle == false)
      A.execute(bprep)
      assert(calls[#calls].name == 'select_blind')
      assert(Bst.rearranges == 0, 'non-reorder action should reset rearrange count')
      local sprep = A.prepare({ type = 'skip_blind' })
      assert(sprep and sprep.needs_settle == false)
      A.execute(sprep)
      assert(calls[#calls].name == 'skip_blind')
      local rbprep = A.prepare({ type = 'reroll_boss' })
      assert(rbprep and rbprep.needs_settle == false)
      A.execute(rbprep)
      assert(calls[#calls].name == 'reroll_boss')

      -- Phase and bounds fail closed.
      G.STATE = G.STATES.SHOP
      assert(not pcall(A.prepare, { type = 'play', cards = { 1 } }))
      G.STATE = G.STATES.ROUND_EVAL
      local cprep = A.prepare({ type = 'cash_out' })
      A.execute(cprep)
      assert(calls[#calls].name == 'cash_out')
      assert(not pcall(A.prepare, { type = 'buy', index = 9 }))

      -- Control screens: continue_endless and start_new_run.
      G.P_CENTERS = { b_red = { key = 'b_red', set = 'Back' }, j_joker = { key = 'j_joker', set = 'Joker' } }
      G.SETTINGS = { paused = true }
      G.GAME.challenge = nil
      local endless_calls, start_calls, delete_calls = 0, 0, 0
      G.FUNCS.exit_overlay_menu = function() endless_calls = endless_calls + 1 end
      G.delete_run = function() delete_calls = delete_calls + 1 end
      G.start_run = function(_, args) start_calls = start_calls + 1; G.started = args end
      Back = function(center) return { center = center } end
      G.OVERLAY_MENU = { get_UIE_by_ID = function(_, id) return id == 'you_win_UI' and {} or nil end }
      G.STATE = G.STATES.ROUND_EVAL
      assert(not pcall(A.prepare, { type = 'play', cards = { 1 } }), 'normal actions fail on win screen')
      local eprep = A.prepare({ type = 'continue_endless' })
      assert(eprep and eprep.needs_settle == false)
      A.execute(eprep)
      assert(endless_calls == 1)
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'b_red', stake = 8 }), 'new run requires game over')

      G.OVERLAY_MENU = nil
      G.STATE = G.STATES.GAME_OVER
      assert(not pcall(A.prepare, { type = 'play', cards = { 1 } }), 'normal actions fail on game over')
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'j_joker', stake = 8 }))
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'b_red', stake = 0 }))
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'b_red', stake = 9 }))
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'b_red', stake = 8, seed = '' }))
      local nprep = A.prepare({ type = 'start_new_run', back = 'b_red', stake = 8 })
      assert(nprep and nprep.needs_settle == false)
      A.execute(nprep)
      assert(delete_calls == 1 and start_calls == 1)
      assert(G.started.stake == 8 and G.started.seed == nil)
      assert(G.GAME.viewed_back.center.key == 'b_red')
      G.GAME.challenge = 'c_omelette_1'
      assert(not pcall(A.prepare, { type = 'start_new_run', back = 'b_red', stake = 8 }), 'challenge runs are refused')
    "#;
    let out = Command::new("luajit")
        .arg("-e")
        .arg(script)
        .current_dir(&root)
        .output()
        .expect("run luajit action test");
    assert!(
        out.status.success(),
        "lua action test failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn companion_mod_main_protocol_executes_and_acks_commands() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ok = Command::new("luajit")
        .arg("-v")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("luajit not installed — skipping Lua protocol test");
        return;
    }
    let out = Command::new("luajit")
        .arg("crates/barlo-core/tests/lua/mod_protocol.lua")
        .current_dir(&root)
        .output()
        .expect("run luajit protocol test");
    assert!(
        out.status.success(),
        "lua protocol test failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn companion_mod_profile_guard_protects_and_restores_profile() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ok = Command::new("luajit")
        .arg("-v")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("luajit not installed — skipping Lua profile guard test");
        return;
    }
    let script = r#"
      local saved_calls = 0
      local function noop() end
      local function copy(t)
        if type(t) ~= 'table' then return t end
        local o = {}
        for k, v in pairs(t) do o[k] = copy(v) end
        return o
      end
      local red = { key = 'b_red', order = 1, unlocked = true, discovered = true }
      local blue = { key = 'b_blue', order = 2, unlocked = false, discovered = false }
      local joker = { key = 'j_joker', order = 1, unlocked = true, discovered = true }
      local profile = { career_stats = { c_wins = 2 }, MEMORY = { deck = 'Red Deck' }, last_choices = { deck_choice = 'b_red' } }
      G = {
        GAME = { won = false },
        SETTINGS = { profile = 1 },
        PROFILES = { [1] = profile },
        P_CENTERS = { b_red = red, b_blue = blue, j_joker = joker },
        P_BLINDS = {}, P_TAGS = {}, P_SEALS = {},
        P_LOCKED = { joker },
        P_CENTER_POOLS = { Back = { red, blue } },
        SAVE_MANAGER = { channel = { push = function(_, msg) saved_calls = saved_calls + 1; return msg end } },
        FUNCS = { start_setup_run = function() return 'setup' end, go_to_menu = function() return 'menu' end },
        UIDEF = { run_setup = function() return 'run_setup' end },
        FILE_HANDLER = {},
      }
      Game = { start_run = function() return 'start' end, main_menu = function() return 'main' end }
      Controller = { key_hold_update = function() return 'hold' end }
      convert_save_data, set_discover_tallies, set_profile_progress = noop, noop, noop
      local unlock_calls, notify_calls, remove_calls = 0, 0, 0
      unlock_achievement = function() unlock_calls = unlock_calls + 1 end
      unlock_notify = function() notify_calls = notify_calls + 1 end
      remove_save = function() remove_calls = remove_calls + 1 end
      local P = dofile('mod/barlo-client/src/profile_guard.lua')
      P.install_hooks()

      assert(P.protect(true) == false and not P.protected, 'opt-in counting must not protect')
      assert(P.protect(false) == true and P.protected, 'default must protect')
      assert(G.F_NO_SAVING == true)
      profile.career_stats.c_wins = 9
      profile.MEMORY.deck = 'Blue Deck'
      profile.last_choices.deck_choice = 'b_blue'
      blue.unlocked, blue.discovered = true, true
      G.P_LOCKED = {}
      G.GAME.won = true
      unlock_achievement(); unlock_notify(); remove_save()
      assert(unlock_calls == 0 and notify_calls == 0 and remove_calls == 0, 'protected hooks must be blocked')

      -- Saves sent while protected carry the player's profile/unlocks and the
      -- live next-run choices; queued run saves pass through.
      local progress = P.outgoing({ type = 'save_progress', save_progress = { UDA = {}, SETTINGS = { GAMESPEED = 2 }, PROFILE = profile } })
      assert(progress and progress.save_progress.PROFILE.career_stats.c_wins == 2)
      assert(progress.save_progress.PROFILE.MEMORY.deck == 'Blue Deck')
      assert(progress.save_progress.PROFILE.last_choices.deck_choice == 'b_blue')
      assert(progress.save_progress.UDA.j_joker == 'ud')
      assert(progress.save_progress.UDA.b_blue == '')
      local settings = P.outgoing({ type = 'save_settings', save_settings = { GAMESPEED = 2 }, profile_num = 1, save_profile = profile })
      assert(settings and settings.save_profile.career_stats.c_wins == 2)
      assert(settings.save_profile.MEMORY.deck == 'Blue Deck')
      local run = { type = 'save_run', save_table = { GAME = { round = 1 } } }
      assert(P.outgoing(run) == run, 'queued player run save passes through')
      assert(P.outgoing({ type = 'kill' }) == nil, 'other saves are dropped while protected')

      -- The New Run screen sees the player's profile without leaving protection.
      assert(G.UIDEF.run_setup() == 'run_setup')
      assert(blue.unlocked == false and profile.career_stats.c_wins == 2 and P.protected)

      -- Leaving the run releases and restores the player's state.
      assert(Game.start_run() == 'start')
      assert(not P.protected and G.F_NO_SAVING == nil)
      assert(profile.career_stats.c_wins == 2 and profile.MEMORY.deck == 'Blue Deck')
      assert(blue.unlocked == false and G.P_LOCKED[1] == joker and G.GAME.won == false)

      -- Holding R while protected also releases before the game restarts.
      assert(P.protect(false))
      profile.career_stats.c_wins = 7
      local c = { held_key_times = { r = 0.8 }, locks = {} }
      Controller.key_hold_update(c, 'r', 0.1)
      assert(not P.protected and profile.career_stats.c_wins == 2)
    "#;
    let out = Command::new("luajit")
        .arg("-e")
        .arg(script)
        .current_dir(&root)
        .output()
        .expect("run luajit profile guard test");
    assert!(
        out.status.success(),
        "lua profile guard test failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn companion_mod_control_screens_are_quiet_even_when_paused() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ok = Command::new("luajit")
        .arg("-v")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("luajit not installed — skipping Lua control-screen quiet test");
        return;
    }
    let script = r#"
      package.preload['barlo_client_json'] = function()
        return dofile('mod/barlo-client/src/json.lua')
      end
      local B = dofile('mod/barlo-client/src/state.lua')
      G = {
        STATES = { SELECTING_HAND = 1, ROUND_EVAL = 4, GAME_OVER = 10 },
        STATE = 10,
        STATE_COMPLETE = true,
        buttons = {},
        SETTINGS = { paused = true },
        CONTROLLER = { locks = { frame = true } },
        E_MANAGER = { queues = { base = { { blocking = true } } } },
        OVERLAY_MENU = { get_UIE_by_ID = function() return nil end },
        GAME = { STOP_USE = 2, won = true },
        hand = { cards = {} }, jokers = { cards = {} }, consumeables = { cards = {} },
        shop_jokers = { cards = {} }, shop_vouchers = { cards = {} }, shop_booster = { cards = {} },
        pack_cards = { cards = {} },
      }
      assert(B.screen() == 'game_over')
      assert(B.quiet_now() == true, 'game over should be quiet despite pause/lock/blocking event and stale STOP_USE')
      G.STATE_COMPLETE = false
      assert(B.quiet_now() == false, 'game over is not quiet before its overlay finishes')
      G.STATE_COMPLETE = true

      G.STATE = G.STATES.ROUND_EVAL
      G.OVERLAY_MENU = { get_UIE_by_ID = function(_, id) return id == 'you_win_UI' and {} or nil end }
      assert(B.screen() == 'win_screen')
      assert(B.quiet_now() == true, 'win screen should be quiet despite pause/lock/blocking event and stale STOP_USE')

      G.STATE = G.STATES.SELECTING_HAND
      G.OVERLAY_MENU = nil
      G.SETTINGS.paused = false
      G.CONTROLLER.locks = {}
      G.E_MANAGER.queues.base = {}
      assert(B.quiet_now() == false, 'normal state with STOP_USE set is not quiet')
      G.GAME.STOP_USE = 0
      assert(B.quiet_now() == true, 'normal settled state should be quiet')
      G.SETTINGS.paused = true
      assert(B.quiet_now() == false, 'normal paused state is not quiet')
      G.SETTINGS.paused = false
      G.CONTROLLER.locks.frame = true
      assert(B.quiet_now() == false, 'normal locked state is not quiet')
      G.CONTROLLER.locks = {}
      G.E_MANAGER.queues.base = { { blocking = true } }
      assert(B.quiet_now() == false, 'normal blocking event is not quiet')
    "#;
    let out = Command::new("luajit")
        .arg("-e")
        .arg(script)
        .current_dir(&root)
        .output()
        .expect("run luajit control-screen quiet test");
    assert!(
        out.status.success(),
        "lua control-screen quiet test failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
