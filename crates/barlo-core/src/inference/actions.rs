//! Action and selection-verb names matching the upstream AnteZero master layout
//! (`agent/src/antezero_agent/env.py` at the pinned commit).

use sim::data::HandType;

pub const N_ACTIONS: usize = 152;
pub const N_SEL_VERBS: usize = 32;

/// The twelve poker hand names in `HandType::ALL` order (Flush Five .. High Card).
pub fn hand_names() -> Vec<String> {
    HandType::ALL.iter().map(|h| h.name().to_string()).collect()
}

/// The action names index-aligned with the policy's 152-action head.
pub fn action_names() -> Vec<String> {
    const J: usize = 20;
    const C: usize = 10;
    const S: usize = 8;
    const V: usize = 4;
    const B: usize = 4;
    const P: usize = 8;

    let mut names: Vec<String> = vec![
        "PLAY",
        "DISCARD",
        "SELECT_BLIND",
        "SKIP_BLIND",
        "REROLL_BOSS",
        "CASH_OUT",
        "END_SHOP",
        "REROLL",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    for i in 0..S {
        names.push(format!("BUY_{i}"));
    }
    for i in 0..S {
        names.push(format!("BUY_USE_{i}"));
    }
    for i in 0..V {
        names.push(format!("REDEEM_{i}"));
    }
    for i in 0..B {
        names.push(format!("OPEN_{i}"));
    }
    for i in 0..P {
        names.push(format!("PICK_{i}"));
    }
    names.push("SKIP_PACK".to_string());
    for i in 0..J {
        names.push(format!("SELL_JOKER_{i}"));
    }
    for i in 0..C {
        names.push(format!("SELL_CONS_{i}"));
    }
    for i in 0..C {
        names.push(format!("USE_CONS_{i}"));
    }
    for i in 0..(J - 1) {
        names.push(format!("JOKER_RIGHT_{i}"));
    }
    for i in 0..J {
        names.push(format!("JOKER_FRONT_{i}"));
    }
    for i in 0..J {
        names.push(format!("JOKER_BACK_{i}"));
    }
    names.push("REORDER_JOKERS".to_string());
    for h in play_hand_actions() {
        names.push(h);
    }
    debug_assert_eq!(names.len(), N_ACTIONS);
    names
}

fn play_hand_actions() -> Vec<String> {
    hand_names()
        .into_iter()
        .filter(|h| h != "High Card")
        .map(|h| format!("PLAY_{}", h.to_uppercase().replace(' ', "_")))
        .collect()
}

/// The 32 selection verbs, index-aligned with `sel_specs` and the card
/// picker's `sel_*` tables.
pub fn sel_verbs() -> Vec<String> {
    let mut verbs = vec!["PLAY".to_string(), "DISCARD".to_string()];
    for i in 0..10 {
        verbs.push(format!("USE_CONS_{i}"));
    }
    for i in 0..8 {
        verbs.push(format!("PICK_{i}"));
    }
    verbs.push("REORDER_JOKERS".to_string());
    verbs.extend(play_hand_actions());
    debug_assert_eq!(verbs.len(), N_SEL_VERBS);
    verbs
}

/// Per selection verb: the declared poker hand (0..11, 12 = any/high card) or -1.
pub fn verb_targets(verbs: &[String]) -> (Vec<i64>, Vec<bool>) {
    let hands: Vec<String> = hand_names()
        .into_iter()
        .filter(|h| h != "High Card")
        .map(|h| format!("PLAY_{}", h.to_uppercase().replace(' ', "_")))
        .collect();
    let mut ht = Vec::with_capacity(verbs.len());
    let mut he = Vec::with_capacity(verbs.len());
    for name in verbs {
        if name == "PLAY" {
            ht.push(12);
            he.push(true);
        } else if let Some(i) = hands.iter().position(|h| h == name) {
            ht.push(i as i64);
            he.push(true);
        } else {
            ht.push(-1);
            he.push(name == "DISCARD");
        }
    }
    (ht, he)
}
