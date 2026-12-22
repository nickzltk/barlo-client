//! Decode the 8,282-float observation into plain, human-readable state and
//! render friendly action labels. Mirrors Barlo's `play/decoder.py`.

use serde::{Deserialize, Serialize};

use super::actions::{action_names, hand_names};
use super::ids::{blind_key, center_key};
use super::observe::{PolicyInput, group};

const RANK_LABEL: [&str; 15] = [
    "", "", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K", "A",
];
const SUIT_LABEL: [&str; 5] = ["", "♠", "♥", "♣", "♦"];
const PHASES: [&str; 10] = [
    "blind_select",
    "selecting_hand",
    "round_eval",
    "shop",
    "tarot_pack",
    "planet_pack",
    "spectral_pack",
    "standard_pack",
    "buffoon_pack",
    "game_over",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Card {
    pub kind: String,
    pub center: String,
    pub label: String,
    pub face_down: bool,
    pub debuff: bool,
    pub edition: String,
    pub seal: String,
    pub eternal: bool,
    pub perishable: i64,
    pub rental: bool,
    pub cost: f64,
    pub sell: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enhancement: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HandLevel {
    pub level: i64,
    pub chips: f64,
    pub mult: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct StateSummary {
    pub phase: String,
    pub ante: i64,
    pub round: i64,
    pub dollars: i64,
    pub hands_left: i64,
    pub discards_left: i64,
    pub chips: f64,
    pub blind_chips: f64,
    pub blind: String,
    pub is_boss: bool,
    pub blind_disabled: bool,
    pub blind_mult: f64,
    pub hand_size: i64,
    pub joker_slots: i64,
    pub consumable_slots: i64,
    pub reroll_cost: f64,
    pub deck_key: String,
    pub stake: i64,
    pub stake_name: String,
    pub hands_played: i64,
    pub hand_levels: std::collections::BTreeMap<String, HandLevel>,
    pub hand: Vec<Card>,
    pub jokers: Vec<Card>,
    pub consumables: Vec<Card>,
    pub shop: Vec<Card>,
    pub vouchers: Vec<Card>,
    pub boosters: Vec<Card>,
    pub pack: Vec<Card>,
    pub deck_size: i64,
    pub run_won: bool,
    /// Slots in `hand` that are forced into the selection (boss blind).
    pub forced: Vec<usize>,
    /// Slots in the recommendation's pick area (`hand` or `jokers`) highlighted
    /// by the engine/UI.
    pub highlighted: Vec<usize>,
}

fn pretty_key(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    let mut key = key;
    for prefix in ["j_", "c_", "p_", "v_", "m_", "e_", "b_", "bl_", "tag_"] {
        if let Some(rest) = key.strip_prefix(prefix) {
            key = rest;
            break;
        }
    }
    if let Some(rest) = key.strip_prefix("final_") {
        key = rest;
    }
    key.split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn edition_label(v: i64) -> &'static str {
    match v {
        1 => "foil",
        2 => "holo",
        3 => "polychrome",
        4 => "negative",
        _ => "",
    }
}

fn seal_label(v: i64) -> &'static str {
    match v {
        1 => "gold",
        2 => "red",
        3 => "blue",
        4 => "purple",
        _ => "",
    }
}

fn f(row: &[f32], i: usize) -> f64 {
    row.get(i).copied().unwrap_or(0.0) as f64
}

fn round_i(x: f64) -> i64 {
    x.round() as i64
}

fn decode_card(row: &[f32], slot: Option<usize>) -> Option<Card> {
    if f(row, 0) <= 0.5 {
        return None;
    }
    let rank_i = round_i(f(row, 2));
    let suit_i = round_i(f(row, 3));
    let center = center_key(round_i(f(row, 1)) - 1).unwrap_or("").to_string();
    let face_down = f(row, 7) > 0.5;
    let mut card = Card {
        kind: String::new(),
        center: center.clone(),
        label: pretty_key(&center),
        face_down,
        debuff: f(row, 6) > 0.5,
        edition: edition_label(round_i(f(row, 4))).to_string(),
        seal: seal_label(round_i(f(row, 5))).to_string(),
        eternal: f(row, 11) > 0.5,
        perishable: round_i(f(row, 12)),
        rental: f(row, 13) > 0.5,
        cost: f(row, 9),
        sell: f(row, 10),
        rank: None,
        suit: None,
        enhancement: None,
        slot,
    };
    if face_down {
        card.kind = "hidden".into();
        card.label = "?".into();
        return Some(card);
    }
    if (2..=14).contains(&rank_i) && (1..=4).contains(&suit_i) {
        let rank = RANK_LABEL[rank_i as usize].to_string();
        let suit = SUIT_LABEL[suit_i as usize].to_string();
        let enh = if center.starts_with("m_") {
            pretty_key(&center)
        } else {
            String::new()
        };
        card.kind = "playing".into();
        card.label = format!("{rank}{suit}");
        card.rank = Some(rank);
        card.suit = Some(suit);
        card.enhancement = Some(enh);
    } else {
        card.kind = "card".into();
        if card.label.is_empty() && !center.is_empty() {
            card.label = center;
        }
        if card.label.is_empty() {
            card.label = "card".into();
        }
    }
    Some(card)
}

fn cards(obs: &[f32], group_name: &str) -> Vec<Card> {
    let Some(g) = group(group_name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..g.rows {
        let start = g.offset + i * g.cols;
        let end = start + g.cols;
        if end <= obs.len()
            && let Some(card) = decode_card(&obs[start..end], None)
        {
            out.push(card);
        }
    }
    out
}

fn stake_name(stake: i64) -> &'static str {
    match stake {
        1 => "White",
        2 => "Red",
        3 => "Green",
        4 => "Black",
        5 => "Blue",
        6 => "Purple",
        7 => "Orange",
        8 => "Gold",
        _ => "",
    }
}

/// Decode the observation into a friendly state summary shown in the UI.
/// Everything comes from the masked observation, never the raw dump, so hidden
/// cards stay hidden.
pub fn decode_state(input: &PolicyInput) -> StateSummary {
    let obs = &input.obs;
    let scalars = group("scalars").map(|g| g.offset).unwrap_or(0);
    let s = |i: usize| -> f64 { f(obs, scalars + i) };

    let mut phase_idx: Option<usize> = None;
    for i in 0..PHASES.len() {
        if f(obs, scalars + i) > 0.0 && phase_idx.is_none() {
            phase_idx = Some(i);
        }
    }
    let phase = phase_idx
        .map(|i| PHASES[i].to_string())
        .unwrap_or_else(|| "unknown".into());

    let blind_id = if s(17) > 0.0 { round_i(s(17)) - 1 } else { -1 };
    let blind_key_name = if blind_id >= 0 {
        blind_key(blind_id).unwrap_or("").to_string()
    } else {
        String::new()
    };
    let on_deck_idx = round_i(s(26)) - 1;
    let stake = if s(37) > 0.0 { round_i(s(37)) } else { 0 };
    let deck_id = round_i(s(38)) - 1;
    let deck_key = if deck_id >= 0 {
        center_key(deck_id).unwrap_or("").to_string()
    } else {
        String::new()
    };

    let blind_label = if phase == "blind_select" {
        let on_deck = match on_deck_idx {
            0 => "Small",
            1 => "Big",
            2 => "Boss",
            _ => "",
        };
        let boss_id = round_i(s(27)) - 1;
        let boss = if on_deck == "Boss" && boss_id >= 0 {
            blind_key(boss_id).unwrap_or("")
        } else {
            ""
        };
        let pretty = pretty_key(boss);
        if !pretty.is_empty() {
            format!("{on_deck} ({pretty})")
        } else {
            on_deck.to_string()
        }
    } else {
        pretty_key(&blind_key_name)
    };

    let mut hand_levels = std::collections::BTreeMap::new();
    if let Some(g) = group("hand_levels") {
        for (i, name) in hand_names().into_iter().enumerate() {
            let start = g.offset + i * g.cols;
            if start + 2 < obs.len() && obs[start] > 0.0 {
                hand_levels.insert(
                    name,
                    HandLevel {
                        level: round_i(f(obs, start)),
                        chips: f(obs, start + 1),
                        mult: f(obs, start + 2),
                    },
                );
            }
        }
    }

    let mut forced = Vec::new();
    for (i, entry) in input.hctx.iter().take(24).enumerate() {
        if (entry & (1 << 9)) != 0 {
            forced.push(i);
        }
    }

    StateSummary {
        phase,
        ante: round_i(s(10)),
        round: round_i(s(11)),
        dollars: round_i(s(12)),
        hands_left: round_i(s(13)),
        discards_left: round_i(s(14)),
        chips: s(15),
        blind_chips: s(16),
        blind: blind_label,
        is_boss: s(18) > 0.5,
        blind_disabled: s(19) > 0.5,
        blind_mult: s(47),
        hand_size: round_i(s(20)),
        joker_slots: round_i(s(21)),
        consumable_slots: round_i(s(22)),
        reroll_cost: s(23),
        deck_key,
        stake,
        stake_name: stake_name(stake).to_string(),
        hands_played: round_i(s(44)),
        hand_levels,
        hand: cards(obs, "hand"),
        jokers: cards(obs, "jokers"),
        consumables: cards(obs, "consumables"),
        shop: cards(obs, "shop"),
        vouchers: cards(obs, "vouchers"),
        boosters: cards(obs, "boosters"),
        pack: cards(obs, "pack"),
        deck_size: round_i(s(28)),
        run_won: s(45) > 0.5,
        forced,
        highlighted: Vec::new(),
    }
}

fn card_label_at(list: &[Card], i: usize) -> String {
    list.get(i)
        .map(|c| c.label.clone())
        .unwrap_or_else(|| format!("#{i}"))
}

fn title_words(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let lower = w.to_lowercase();
            let mut c = lower.chars();
            match c.next() {
                Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn trailing_index(name: &str) -> usize {
    name.rsplit('_')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FriendlyAction {
    pub action: String,
    pub picks: Vec<i32>,
    pub picked: Vec<String>,
    pub label: String,
    pub action_type: String,
    /// Which state area `picks` index into: `"hand"`, `"jokers"` or `"none"`.
    #[serde(default)]
    pub pick_area: String,
}

/// Apply `ACT_REORDER_JOKERS` semantics: the picked joker positions move to
/// the front in pick order; the remaining jokers keep their relative order
/// behind them. Returns the picked labels (in pick order) and the full
/// resulting joker order as `#position label` strings (1-based positions in
/// the current order, so duplicate jokers stay distinguishable).
fn reorder_joker_labels(picks: &[i32], jokers: &[Card]) -> (Vec<String>, Vec<String>) {
    let n = jokers.len();
    let mut seen = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut picked = Vec::new();
    for &p in picks {
        let Ok(i) = usize::try_from(p) else {
            continue;
        };
        if i < n && !seen[i] {
            seen[i] = true;
            order.push(i);
            picked.push(format!("#{} {}", i + 1, jokers[i].label));
        }
    }
    for (i, used) in seen.iter().enumerate() {
        if !used {
            order.push(i);
        }
    }
    let full = order
        .into_iter()
        .map(|i| format!("#{} {}", i + 1, jokers[i].label))
        .collect();
    (picked, full)
}

/// Render a friendly label for an action and its picks.
pub fn decode_action(action_index: usize, picks: &[i32], state: &StateSummary) -> FriendlyAction {
    let names = action_names();
    let action_name = names
        .get(action_index)
        .cloned()
        .unwrap_or_else(|| format!("ACTION_{action_index}"));
    let pick_area = if action_name == "REORDER_JOKERS" {
        "jokers"
    } else if action_name == "PLAY"
        || action_name == "DISCARD"
        || action_name.starts_with("PLAY_")
        || action_name.starts_with("USE_CONS_")
        || action_name.starts_with("PICK_")
        || action_name.starts_with("BUY_USE_")
    {
        "hand"
    } else {
        "none"
    };
    let picked: Vec<String> = if pick_area == "hand" {
        picks
            .iter()
            .filter(|&&i| i >= 0)
            .filter_map(|&i| state.hand.get(i as usize).map(|c| c.label.clone()))
            .collect()
    } else if pick_area == "jokers" {
        reorder_joker_labels(picks, &state.jokers).0
    } else {
        Vec::new()
    };

    let action_type = if action_name == "PLAY" || action_name.starts_with("PLAY_") {
        "play"
    } else if action_name == "DISCARD" {
        "discard"
    } else if action_name.starts_with("BUY")
        || action_name.starts_with("PICK")
        || action_name.starts_with("OPEN")
        || action_name.starts_with("REDEEM")
    {
        "shop"
    } else {
        "other"
    }
    .to_string();

    let card_list = picked.join(" ");
    let label = if action_name == "SELECT_BLIND" {
        format!(
            "Select blind: {}",
            if state.blind.is_empty() {
                "current"
            } else {
                &state.blind
            }
        )
    } else if action_name == "PLAY" || action_name == "DISCARD" || action_name.starts_with("PLAY_")
    {
        let verb = if action_name == "DISCARD" {
            "Discard"
        } else {
            "Play"
        };
        let hand_type = if let Some(rest) = action_name.strip_prefix("PLAY_") {
            title_words(rest)
        } else {
            String::new()
        };
        let label = format!("{verb} {hand_type}");
        let label = label.trim().to_string();
        if card_list.is_empty() {
            label
        } else {
            format!("{label}: {card_list}")
        }
    } else if action_name.starts_with("SELL_JOKER_") {
        format!(
            "Sell joker: {}",
            card_label_at(&state.jokers, trailing_index(&action_name))
        )
    } else if action_name.starts_with("SELL_CONS_") {
        format!(
            "Sell consumable: {}",
            card_label_at(&state.consumables, trailing_index(&action_name))
        )
    } else if action_name.starts_with("USE_CONS_") {
        let name = card_label_at(&state.consumables, trailing_index(&action_name));
        if picked.is_empty() {
            format!("Use {name}")
        } else {
            format!("Use {name} on {card_list}")
        }
    } else if action_name.starts_with("BUY_USE_") {
        let name = card_label_at(&state.shop, trailing_index(&action_name));
        let i = trailing_index(&action_name);
        if picked.is_empty() {
            format!("Buy & use #{i} {name}")
        } else {
            format!("Buy & use #{} {name} on {card_list}", i + 1)
        }
    } else if action_name.starts_with("BUY_") {
        let i = trailing_index(&action_name);
        format!("Buy #{}: {}", i + 1, card_label_at(&state.shop, i))
    } else if action_name.starts_with("PICK_") {
        let i = trailing_index(&action_name);
        let name = card_label_at(&state.pack, i);
        if picked.is_empty() {
            format!("Pick #{}: {name}", i + 1)
        } else {
            format!("Pick #{}: {name} on {card_list}", i + 1)
        }
    } else if action_name.starts_with("OPEN_") {
        let i = trailing_index(&action_name);
        format!(
            "Open booster #{}: {}",
            i + 1,
            card_label_at(&state.boosters, i)
        )
    } else if action_name.starts_with("REDEEM_") {
        let i = trailing_index(&action_name);
        format!("Redeem voucher: {}", card_label_at(&state.vouchers, i))
    } else {
        match action_name.as_str() {
            "SKIP_BLIND" => "Skip blind".into(),
            "REROLL_BOSS" => "Reroll boss".into(),
            "CASH_OUT" => "Cash out".into(),
            "END_SHOP" => "Leave shop".into(),
            "REROLL" => "Reroll shop".into(),
            "SKIP_PACK" => "Skip pack".into(),
            "REORDER_JOKERS" => {
                let (_, full) = reorder_joker_labels(picks, &state.jokers);
                if full.is_empty() {
                    "Reorder jokers".into()
                } else {
                    format!("Reorder jokers to: {}", full.join(" → "))
                }
            }
            _ => action_name.clone(),
        }
    };

    FriendlyAction {
        action: action_name,
        picks: picks.to_vec(),
        picked,
        label,
        action_type,
        pick_area: pick_area.to_string(),
    }
}
