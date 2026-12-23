use barlo_core::game::parse_state_bytes;
use barlo_core::inference::{
    Card, OrderSlot, PolicyInput, action_names, decision_fingerprint, decode_action, decode_state,
    eval_config, observation_from_dump, observation_from_game,
};
use sim::balatro::BalEnv;
use sim::{Action, Back, CardMask, Game, Stake, State};

fn env_obs(env: &mut BalEnv) -> PolicyInput {
    let mut obs = vec![0.0f32; sim::balatro::OBS_SIZE];
    let mut sel = vec![0.0f32; sim::balatro::SEL_F];
    let mut mask = vec![0u8; sim::balatro::N_ACTIONS];
    let mut specs = vec![0i32; sim::balatro::N_SEL_VERBS * 3];
    let mut hctx = vec![0i32; sim::balatro::HS_CTX];
    env.write_all_obs(&mut obs, &mut sel, &mut mask, &mut specs, &mut hctx);
    PolicyInput {
        obs,
        sel,
        mask,
        specs,
        hctx,
        reorder_may_matter: env.reorder_may_matter(),
    }
}

#[test]
fn observation_from_dump_matches_live_env() {
    for seed in ["BARLO1", "BARLO2", "GREEN1"] {
        let mut env = BalEnv::try_new(eval_config()).expect("env");
        env.reset(seed);
        // Decision 0 (blind select or hand select)
        let live = env_obs(&mut env);
        let game = Game::from_dump(&env.game().to_dump()).expect("from_dump");
        let from_dump = observation_from_game(game).expect("observe");
        assert_eq!(from_dump, live, "seed {seed} decision 0");

        // Advance to hand selection and compare again.
        if env.game().flow.state == sim::State::BlindSelect {
            let info = env.step_select(sim::balatro::ACT_SELECT_BLIND as i32, &[]);
            assert!(!info.illegal, "select blind should be legal");
            let live = env_obs(&mut env);
            let game = Game::from_dump(&env.game().to_dump()).expect("from_dump");
            let from_dump = observation_from_game(game).expect("observe");
            assert_eq!(from_dump, live, "seed {seed} after select blind");
        }
    }
}

#[test]
fn from_game_does_not_auto_advance_blind_select() {
    // Build a fresh game at BLIND_SELECT, wrap it without taking an action.
    let game = Game::new_run("BARLO1", sim::Back::Red, sim::Stake::White);
    let dump = game.to_dump();
    let cfg = eval_config();
    let env = BalEnv::from_game(Game::from_dump(&dump).unwrap(), cfg).expect("from_game");
    let state = env.game().flow.state;
    assert!(
        matches!(state, sim::State::BlindSelect | sim::State::SelectingHand),
        "unexpected state {state:?}"
    );
    let mut env = env;
    let obs = env_obs(&mut env);
    assert!(obs.obs.len() == 8282);
    let summary = decode_state(&obs);
    assert!(summary.ante >= 1);
}

#[test]
fn observation_exposes_reorder_may_matter_for_real_t1_states() {
    for (name, expected) in [
        ("shop_2_jokers.json", false),
        ("standard_pack.json", false),
        ("hand_duo_mystic.json", true),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/data/t1")
            .join(name);
        let bytes = std::fs::read(&path).expect("read T1 fixture");
        let (_, input) = parse_state_bytes(&bytes).expect("parse T1 fixture");
        assert_eq!(
            input.reorder_may_matter, expected,
            "reorder_may_matter mismatch for {name}"
        );
    }
}

#[test]
fn t1_display_hints_decode_from_captured_fixtures() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/t1/standard_pack.json");
    let bytes = std::fs::read(&path).expect("read pack fixture");
    let (envelope, input) = parse_state_bytes(&bytes).expect("parse pack fixture");
    assert_eq!(envelope.last_tarot_planet().as_deref(), Some("Judgement"));
    let state = decode_state(&input);
    assert_eq!(state.pack_choices, 1);
    let pick = action_names().iter().position(|n| n == "PICK_0").unwrap();
    let action = decode_action(pick, &[], &state).unwrap();
    assert_eq!(
        action.label,
        format!("Pick playing card: {}", state.pack[0].label)
    );

    // Mega pack with two picks left: label stays just "Pick {card}".
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/t1/standard_pack_choices2.json");
    let bytes = std::fs::read(&path).expect("read mega pack fixture");
    let (_, input) = parse_state_bytes(&bytes).expect("parse mega pack fixture");
    let state = decode_state(&input);
    assert_eq!(state.pack_choices, 2);
    let action = decode_action(pick, &[], &state).unwrap();
    assert_eq!(
        action.label,
        format!("Pick playing card: {}", state.pack[0].label)
    );

    // The Wheel face-down hand renders hidden cards as "?".
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/t1/face_down_wheel.json");
    let bytes = std::fs::read(&path).expect("read face-down fixture");
    let (_, input) = parse_state_bytes(&bytes).expect("parse face-down fixture");
    let state = decode_state(&input);
    assert!(
        state
            .hand
            .iter()
            .any(|c| c.face_down && c.kind == "hidden" && c.label == "?"),
        "expected a face-down hidden hand card"
    );
}

#[test]
fn decision_fingerprint_ignores_hand_order() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/t1/face_down_wheel.json");
    let bytes = std::fs::read(&path).expect("read fixture");
    let envelope: serde_json::Value = serde_json::from_slice(&bytes).expect("parse dump");
    let dump = envelope["state"].clone();
    let original = observation_from_dump(&dump).expect("observe original");
    let mut reordered = dump.clone();
    reordered["hand"]
        .as_array_mut()
        .expect("hand array")
        .reverse();
    let moved = observation_from_dump(&reordered).expect("observe reordered");
    assert_ne!(original.obs, moved.obs, "hand order should change raw obs");
    assert_eq!(
        decision_fingerprint(&original),
        decision_fingerprint(&moved),
        "hand order alone must not change the decision fingerprint"
    );

    // Swap two hand slots directly (including hctx and selection eligible
    // bits) to cover subsets of eligible cards, not just the all-eligible case.
    let hand = barlo_core::inference::group("hand").expect("hand group");
    let mut swapped = original.clone();
    for r in 0..hand.cols {
        swapped
            .obs
            .swap(hand.offset + r, hand.offset + hand.cols + r);
    }
    swapped.hctx.swap(0, 1);
    for v in 0..(swapped.specs.len() / 3) {
        if v == 20 {
            continue;
        }
        let mask = swapped.specs[v * 3 + 2] as u32;
        let b0 = mask & 1;
        let b1 = (mask >> 1) & 1;
        if b0 != b1 {
            swapped.specs[v * 3 + 2] ^= (1 << 0) | (1 << 1);
        }
    }
    assert_eq!(
        decision_fingerprint(&original),
        decision_fingerprint(&swapped),
        "swapping hand slots and their eligible bits must not change the decision fingerprint"
    );

    // Joker order is likewise not part of the decision fingerprint.
    let joker_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/t1/shop_2_jokers.json");
    let joker_bytes = std::fs::read(&joker_path).expect("read joker fixture");
    let joker_envelope: serde_json::Value =
        serde_json::from_slice(&joker_bytes).expect("parse joker dump");
    let joker_dump = joker_envelope["state"].clone();
    let original_jokers = observation_from_dump(&joker_dump).expect("observe jokers");
    let mut moved_jokers = joker_dump.clone();
    moved_jokers["jokers"]
        .as_array_mut()
        .expect("jokers array")
        .reverse();
    let reordered_jokers = observation_from_dump(&moved_jokers).expect("observe moved jokers");
    assert_ne!(original_jokers.obs, reordered_jokers.obs);
    assert_eq!(
        decision_fingerprint(&original_jokers),
        decision_fingerprint(&reordered_jokers),
        "joker order alone must not change the decision fingerprint"
    );
}

#[test]
fn round_eval_dump_observes_and_offers_cash_out() {
    let mut game = Game::new_run("BARLO1", Back::Red, Stake::White);
    if game.flow.state == State::BlindSelect {
        game.step(Action::SelectBlind).expect("select blind");
    }
    // Make the first hand clear the blind so the game settles on the cash-out screen.
    game.round.chips = 1_000_000.0;
    let n = game.areas.hand.cards.len().min(5);
    let mask: CardMask = (0..n).collect();
    game.step(Action::Play(mask)).expect("play a hand");
    assert_eq!(game.flow.state, State::RoundEval);
    let dump = game.to_dump();
    let input = observation_from_dump(&dump).expect("observe round_eval");
    let state = decode_state(&input);
    assert_eq!(state.phase, "round_eval");
    let cash = action_names().iter().position(|n| n == "CASH_OUT").unwrap();
    assert_eq!(input.mask[cash], 1, "cash out should be legal");
}

#[test]
fn decoder_renders_friendly_state_and_actions() {
    let mut env = BalEnv::try_new(eval_config()).expect("env");
    env.reset("BARLO1");
    if env.game().flow.state == sim::State::BlindSelect {
        env.step_select(sim::balatro::ACT_SELECT_BLIND as i32, &[]);
    }
    let input = env_obs(&mut env);
    let state = decode_state(&input);
    assert_eq!(state.phase, "selecting_hand");
    assert_eq!(state.ante, 1);
    assert!(!state.hand.is_empty(), "hand should have cards");
    assert!(state.dollars >= 0);
    // At least one card has a readable label.
    assert!(state.hand.iter().any(|c| !c.label.is_empty()));

    let leave = decode_action(6, &[], &state).unwrap();
    assert_eq!(leave.label, "Leave shop");
    assert_eq!(leave.action, "END_SHOP");
    assert_eq!(leave.pick_area, "none");

    let select = decode_action(2, &[], &state).unwrap();
    assert!(select.label.starts_with("Select blind:"));
    assert_eq!(select.pick_area, "none");

    let play = decode_action(141, &[0, 1], &state).unwrap();
    assert_eq!(play.action, "PLAY_FLUSH_FIVE");
    assert!(play.label.starts_with("Play Flush Five"));
    assert_eq!(play.pick_area, "hand");
    let discard = decode_action(1, &[0], &state).unwrap();
    assert_eq!(discard.label, "Discard");
    assert_eq!(discard.pick_area, "hand");

    // REORDER_JOKERS picks are joker positions moved to the front in pick
    // order, not hand-card positions.
    let mut joker_state = state.clone();
    let joker = |label: &str| Card {
        kind: "card".into(),
        center: "j_test".into(),
        label: label.into(),
        face_down: false,
        debuff: false,
        edition: String::new(),
        seal: String::new(),
        eternal: false,
        perishable: 0,
        rental: false,
        cost: 0.0,
        sell: 0.0,
        rank: None,
        suit: None,
        enhancement: None,
        slot: None,
        detail: None,
    };
    joker_state.jokers = vec![joker("Blueprint"), joker("Brainstorm"), joker("Popcorn")];
    let joker_state_with_three = joker_state.clone();
    let reorder_idx = action_names()
        .iter()
        .position(|n| n == "REORDER_JOKERS")
        .unwrap();
    let reorder = decode_action(reorder_idx, &[1, 0, 2], &joker_state).unwrap();
    assert_eq!(reorder.action, "REORDER_JOKERS");
    assert_eq!(reorder.pick_area, "jokers");
    assert_eq!(reorder.picked, vec!["Brainstorm", "Blueprint", "Popcorn"]);
    assert_eq!(reorder.label, "Reorder jokers to");
    assert_eq!(
        reorder.order,
        vec![
            OrderSlot {
                from: 2,
                label: "Brainstorm".into()
            },
            OrderSlot {
                from: 1,
                label: "Blueprint".into()
            },
            OrderSlot {
                from: 3,
                label: "Popcorn".into()
            },
        ]
    );

    // With more than five jokers only five move to the front; the rest keep
    // their relative order behind them.
    joker_state.jokers = vec![
        joker("A"),
        joker("B"),
        joker("C"),
        joker("D"),
        joker("E"),
        joker("F"),
        joker("G"),
    ];
    let reorder = decode_action(reorder_idx, &[6, 4, 2, 1, 0], &joker_state).unwrap();
    assert_eq!(reorder.label, "Reorder jokers to");
    assert_eq!(reorder.picked, vec!["G", "E", "C", "B", "A"]);
    let order: Vec<(usize, &str)> = reorder
        .order
        .iter()
        .map(|s| (s.from, s.label.as_str()))
        .collect();
    assert_eq!(
        order,
        vec![
            (7, "G"),
            (5, "E"),
            (3, "C"),
            (2, "B"),
            (1, "A"),
            (4, "D"),
            (6, "F")
        ]
    );

    // Already in the same order: say so instead of pretending to reorder.
    let same = decode_action(reorder_idx, &[0, 1, 2], &joker_state_with_three).unwrap();
    assert_eq!(same.label, "Joker order is already set");

    // Every action name in schema v1 decodes, and an out-of-range action is a
    // hard error (never a fallback label).
    for i in 0..action_names().len() {
        assert!(
            decode_action(i, &[], &state).is_ok(),
            "action {i} should decode"
        );
    }
    let err = decode_action(action_names().len(), &[], &state)
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown action index"), "{err}");

    // Forced cards (Cerulean Bell) are included in the pick/order list even
    // though the simulator's picks exclude them.
    let mut forced_state = state.clone();
    forced_state.forced = vec![0];
    forced_state.pack_choices = 1;
    let play = decode_action(0, &[1], &forced_state).unwrap();
    assert_eq!(play.picked[0], forced_state.hand[0].label);
    assert_eq!(play.order[0].from, 1);
    assert!(play.order.iter().any(|s| s.from == 2));
    let pack_idx = action_names().iter().position(|n| n == "PICK_0").unwrap();
    let mut pack_state = state.clone();
    pack_state.pack = vec![joker("Pack Card")];
    pack_state.pack_choices = 1;
    let pack_action = decode_action(pack_idx, &[], &pack_state).unwrap();
    assert_eq!(pack_action.label, "Pick joker: Pack Card");

    // Death: ordered picks are source → target.
    let mut death_state = state.clone();
    let mut death = joker("Death");
    death.center = "c_death".into();
    death_state.consumables = vec![death];
    let use_death = action_names()
        .iter()
        .position(|n| n == "USE_CONS_0")
        .unwrap();
    let death_action = decode_action(use_death, &[1, 0], &death_state).unwrap();
    assert!(
        death_action.label.starts_with("Use tarot: Death on "),
        "{}",
        death_action.label
    );
    assert!(death_action.label.contains(" → "), "{}", death_action.label);

    // Decoding never exposes raw face-down cards from the dump: a synthetic
    // face-down hand row renders as "?".
    let mut input2 = input.clone();
    let hand_off = barlo_core::inference::group("hand").unwrap().offset;
    input2.obs[hand_off + 7] = 1.0; // face_down column > 0.5 after write
    let state2 = decode_state(&input2);
    assert!(
        state2
            .hand
            .iter()
            .any(|c| c.kind == "hidden" && c.label == "?")
    );
}
