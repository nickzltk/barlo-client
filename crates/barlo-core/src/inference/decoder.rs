//! Decode the 8,282-float observation into plain, human-readable state and
//! render friendly action labels. Mirrors Barlo's `play/decoder.py`.

use serde::{Deserialize, Serialize};

use super::actions::{action_names, hand_names};
use super::ids::{blind_key, center_key};
use super::observe::{PolicyInput, group};
use crate::{Error, Result};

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
    /// Human-readable dynamic value/counter (e.g. Popcorn's current Mult,
    /// Invisible Joker's rounds remaining), when encoded in the observation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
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
    pub pack_choices: i64,
    pub deck_size: i64,
    pub run_won: bool,
    /// Display-only hint from the raw game dump (not present in model obs):
    /// the tarot/planet card The Fool would create.
    #[serde(default)]
    pub last_tarot_planet: Option<String>,
    /// Slots in `hand` that are forced into the selection (boss blind).
    pub forced: Vec<usize>,
    /// Slots in the recommendation's pick area (`hand` or `jokers`) highlighted
    /// by the engine/UI.
    pub highlighted: Vec<usize>,
}

impl StateSummary {
    /// Minimal summary for a mod control screen (win screen/game over) that
    /// has no model observation.
    pub fn control(phase: &str, control: Option<&serde_json::Value>) -> Self {
        let get_i64 = |key: &str| -> i64 {
            control
                .and_then(|c| c.get(key))
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0)
        };
        let get_str = |key: &str| -> String {
            control
                .and_then(|c| c.get(key))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let stake = get_i64("stake");
        StateSummary {
            phase: phase.to_string(),
            ante: get_i64("ante"),
            round: 0,
            dollars: get_i64("dollars"),
            hands_left: 0,
            discards_left: 0,
            chips: 0.0,
            blind_chips: 0.0,
            blind: String::new(),
            is_boss: false,
            blind_disabled: false,
            blind_mult: 1.0,
            hand_size: 0,
            joker_slots: 0,
            consumable_slots: 0,
            reroll_cost: 0.0,
            deck_key: get_str("back"),
            stake,
            stake_name: if stake > 0 {
                format!("Stake {stake}")
            } else {
                String::new()
            },
            hands_played: 0,
            hand_levels: std::collections::BTreeMap::new(),
            hand: Vec::new(),
            jokers: Vec::new(),
            consumables: Vec::new(),
            shop: Vec::new(),
            vouchers: Vec::new(),
            boosters: Vec::new(),
            pack: Vec::new(),
            pack_choices: 0,
            deck_size: 0,
            run_won: control
                .and_then(|c| c.get("won"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(phase == "win_screen"),
            last_tarot_planet: None,
            forced: Vec::new(),
            highlighted: Vec::new(),
        }
    }
}

pub(crate) fn pretty_key(key: &str) -> String {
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

/// Friendly booster-pack name from its center key (e.g. `p_buffoon_jumbo_1`
/// -> `Jumbo Buffoon Pack`, `p_spectral_normal_2` -> `Spectral Pack`).
fn booster_label(center: &str) -> Option<String> {
    let rest = center.strip_prefix("p_")?;
    let mut parts = rest.split('_');
    let kind = match parts.next()? {
        "arcana" => "Arcana",
        "celestial" => "Celestial",
        "standard" => "Standard",
        "buffoon" => "Buffoon",
        "spectral" => "Spectral",
        _ => return None,
    };
    let size = match parts.next()? {
        "normal" => "",
        "jumbo" => "Jumbo ",
        "mega" => "Mega ",
        _ => return None,
    };
    // The trailing part is the pack variant number; not shown to the player.
    parts.next()?;
    Some(format!("{size}{kind} Pack"))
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

fn fmt_stat(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Dynamic joker values encoded in observation columns `f[14]` (`ability.mult`),
/// `f[15]` (`ability.x_mult`), `f[17]/f[18]` (card extras) and `f[22]/f[23]`
/// (`joker_live`). Mirrors `vendor/antezero-sim/src/balatro/ids.rs`.
fn joker_detail(
    center: &str,
    mult: f64,
    x_mult: f64,
    extra0: f64,
    live0: f64,
    live1: f64,
) -> Option<String> {
    let specific = match center {
        "j_popcorn" => {
            if mult.abs() > 0.005 {
                if extra0.abs() > 0.005 {
                    Some(format!(
                        "+{} Mult (-{}/round)",
                        fmt_stat(mult),
                        fmt_stat(extra0)
                    ))
                } else {
                    Some(format!("+{} Mult", fmt_stat(mult)))
                }
            } else {
                None
            }
        }
        "j_invisible" => {
            if live0 >= 2.0 {
                Some("ready to sell".to_string())
            } else {
                Some(format!("{} round(s) left", fmt_stat(live1.max(0.0))))
            }
        }
        "j_castle" | "j_ice_cream" | "j_runner" | "j_square" | "j_wee" => {
            Some(format!("+{} Chips", fmt_stat(live0)))
        }
        "j_rocket" => Some(format!("+${}/round", fmt_stat(live0))),
        "j_selzer" => Some(format!("{} card(s) left", fmt_stat(live1))),
        "j_drivers_license" => Some(format!("{}/16 cards", fmt_stat(live0))),
        "j_loyalty_card" => Some(format!("{} round(s) left", fmt_stat(live1))),
        "j_fortune_teller" => Some(format!("+{} Mult", fmt_stat(live0))),
        "j_satellite" => Some(format!("+${}/round", fmt_stat(live0))),
        "j_throwback" => Some(format!("×{} Mult", fmt_stat(live0))),
        "j_abstract" => Some(format!("+{} Mult", fmt_stat(live0))),
        "j_blue_joker" => Some(format!("+{} Chips", fmt_stat(live0))),
        "j_erosion" => Some(format!("+{} Mult", fmt_stat(live0))),
        "j_banner" | "j_bull" => Some(format!("+{} Chips", fmt_stat(live0))),
        "j_bootstraps" => Some(format!("+{} Mult", fmt_stat(live0))),
        "j_swashbuckler" | "j_green_joker" | "j_ride_the_bus" | "j_trousers" | "j_red_card"
        | "j_flash" | "j_ceremonial" => Some(format!("+{} Mult", fmt_stat(live0))),
        "j_steel_joker" => Some(format!("×{} Mult", fmt_stat(live0))),
        "j_stencil" | "j_hologram" | "j_vampire" | "j_obelisk" | "j_lucky_cat"
        | "j_constellation" | "j_madness" | "j_campfire" | "j_glass" | "j_hit_the_road"
        | "j_ramen" => Some(format!("×{} Mult", fmt_stat(live0))),
        "j_stone" => Some(format!("+{} Chips", fmt_stat(live0))),
        "j_cloud9" => Some(format!("+${}/round", fmt_stat(live0))),
        "j_delayed_grat" | "j_mystic_summit" => Some(format!("+${}", fmt_stat(live0))),
        "j_turtle_bean" => {
            if live0.abs() > 0.005 {
                Some(format!("-{} hand size", fmt_stat(live0)))
            } else {
                None
            }
        }
        _ => None,
    };
    if specific.is_some() {
        return specific;
    }
    let mut parts = Vec::new();
    if mult.abs() > 0.005 {
        parts.push(format!("+{} Mult", fmt_stat(mult)));
    }
    if (x_mult - 1.0).abs() > 0.005 {
        parts.push(format!("×{} Mult", fmt_stat(x_mult)));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

fn decode_card(row: &[f32], slot: Option<usize>) -> Option<Card> {
    if f(row, 0) <= 0.5 {
        return None;
    }
    let rank_i = round_i(f(row, 2));
    let suit_i = round_i(f(row, 3));
    let center = center_key(round_i(f(row, 1)) - 1).unwrap_or("").to_string();
    let face_down = f(row, 7) > 0.5;
    let label = booster_label(&center).unwrap_or_else(|| pretty_key(&center));
    let mut card = Card {
        kind: String::new(),
        center: center.clone(),
        label,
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
        detail: None,
    };
    if face_down {
        card.kind = "hidden".into();
        card.label = "?".into();
        return Some(card);
    }
    if center == "m_stone" {
        // Stone cards have no rank or suit the player can see; only show "Stone".
        card.kind = "playing".into();
        card.center = "Stone".into();
        card.label = "Stone".into();
        card.rank = None;
        card.suit = None;
        card.enhancement = None;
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
            card.label = center.clone();
        }
        if card.label.is_empty() {
            card.label = "card".into();
        }
        if center.starts_with("j_") {
            card.detail = joker_detail(
                &center,
                f(row, 14),
                f(row, 15),
                f(row, 17),
                f(row, 22),
                f(row, 23),
            );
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

/// Add copy-target hints for Blueprint (copies the joker to its right) and
/// Brainstorm (copies the leftmost joker).
fn apply_copy_details(jokers: &mut [Card]) {
    let first = jokers.first().map(|c| c.label.clone());
    for i in 0..jokers.len() {
        match jokers[i].center.as_str() {
            "j_blueprint" => {
                if let Some(right) = jokers.get(i + 1).map(|c| c.label.clone()) {
                    jokers[i].detail = Some(format!("copies {right}"));
                }
            }
            "j_brainstorm" => {
                if let Some(left) = &first
                    && i > 0
                {
                    jokers[i].detail = Some(format!("copies {left}"));
                }
            }
            _ => {}
        }
    }
}

/// Jokers whose card shape stays recognizable when Amber Acorn flips them
/// face down (Balatro changes their card dimensions in `Card:set_ability`).
const SHAPE_IDENTIFIABLE_JOKERS: &[(&str, &str)] = &[
    ("j_half", "Half Joker"),
    ("j_photograph", "Photograph"),
    ("j_square", "Square Joker"),
    ("j_wee", "Wee Joker"),
];

/// Reveal only the face-down jokers that are identifiable by their card shape.
/// The model observation still hides every face-down joker; this is a
/// display-only hint from the raw dump, like `last_tarot_planet`.
pub fn apply_identifiable_face_down_jokers(
    summary: &mut StateSummary,
    raw_state: &serde_json::Value,
) {
    let Some(raw_jokers) = raw_state
        .get("jokers")
        .and_then(serde_json::Value::as_array)
    else {
        return;
    };
    for (i, raw) in raw_jokers.iter().enumerate() {
        let Some(card) = summary.jokers.get_mut(i) else {
            continue;
        };
        if !card.face_down {
            continue;
        }
        let Some(key) = raw.get("key").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if let Some((_, name)) = SHAPE_IDENTIFIABLE_JOKERS
            .iter()
            .find(|(identifiable, _)| *identifiable == key)
        {
            card.kind = "card".into();
            card.center = key.to_string();
            card.label = (*name).to_string();
        }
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
        jokers: {
            let mut jokers = cards(obs, "jokers");
            apply_copy_details(&mut jokers);
            jokers
        },
        consumables: cards(obs, "consumables"),
        shop: cards(obs, "shop"),
        vouchers: cards(obs, "vouchers"),
        boosters: cards(obs, "boosters"),
        pack: cards(obs, "pack"),
        pack_choices: round_i(s(30)),
        deck_size: round_i(s(28)),
        run_won: s(45) > 0.5,
        last_tarot_planet: None,
        forced,
        highlighted: Vec::new(),
    }
}

fn card_label_at(list: &[Card], i: usize) -> String {
    list.get(i)
        .map(|c| c.label.clone())
        .unwrap_or_else(|| "unknown card".to_string())
}

const PLANET_CENTERS: &[&str] = &[
    "c_mercury",
    "c_venus",
    "c_earth",
    "c_mars",
    "c_jupiter",
    "c_saturn",
    "c_uranus",
    "c_neptune",
    "c_pluto",
    "c_planet_x",
    "c_ceres",
    "c_eris",
];

const SPECTRAL_CENTERS: &[&str] = &[
    "c_familiar",
    "c_grim",
    "c_incantation",
    "c_talisman",
    "c_aura",
    "c_wraith",
    "c_sigil",
    "c_ouija",
    "c_ectoplasm",
    "c_immolate",
    "c_ankh",
    "c_deja_vu",
    "c_trance",
    "c_medium",
    "c_cryptid",
    "c_soul",
    "c_black_hole",
];

fn card_category(card: &Card) -> &'static str {
    if card.kind == "playing" {
        return "playing card";
    }
    let center = card.center.as_str();
    if center.starts_with("j_") {
        "joker"
    } else if center.starts_with("v_") {
        "voucher"
    } else if center.starts_with("p_") {
        "booster"
    } else if PLANET_CENTERS.contains(&center) {
        "planet"
    } else if SPECTRAL_CENTERS.contains(&center) {
        "spectral"
    } else if center.starts_with("c_") {
        "tarot"
    } else {
        "card"
    }
}

fn card_category_at(list: &[Card], i: usize) -> &'static str {
    list.get(i).map(card_category).unwrap_or("card")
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

/// One slot in a recommended visual order. `from` is the 1-based position in
/// the current area (hand/jokers) the card comes from.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OrderSlot {
    pub from: usize,
    pub label: String,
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
    /// Visual target order (full joker or hand order for a reorder, pick order
    /// for other hand-card actions). Empty when there is no meaningful order.
    #[serde(default)]
    pub order: Vec<OrderSlot>,
}

/// Apply the semantics of a reorder of the jokers or the hand: the picked
/// positions move to the front in pick order; the other cards keep their
/// relative order behind them. Returns the picked labels (in pick order) and
/// the full resulting order as `OrderSlot`s.
fn reorder_labels(picks: &[i32], cards: &[Card]) -> (Vec<String>, Vec<OrderSlot>) {
    let n = cards.len();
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
            picked.push(cards[i].label.clone());
        }
    }
    for (i, used) in seen.iter().enumerate() {
        if !used {
            order.push(i);
        }
    }
    let full = order
        .into_iter()
        .map(|i| OrderSlot {
            from: i + 1,
            label: cards[i].label.clone(),
        })
        .collect();
    (picked, full)
}

/// Render a friendly label for an action and its picks.
///
/// Unknown action indices are a hard schema error: never map them to another
/// action or invent a fallback label.
pub fn decode_action(
    action_index: usize,
    picks: &[i32],
    state: &StateSummary,
) -> Result<FriendlyAction> {
    let names = action_names();
    let Some(action_name) = names.get(action_index).cloned() else {
        return Err(Error::Inference(format!(
            "unknown action index {action_index}; this client supports {} actions — update Barlo Client",
            names.len()
        )));
    };
    let pick_area = if action_name == "REORDER_JOKERS" {
        "jokers"
    } else if action_name == "PLAY"
        || action_name == "DISCARD"
        || action_name.starts_with("PLAY_")
        || action_name.starts_with("USE_CONS_")
        || action_name.starts_with("PICK_")
        || action_name.starts_with("BUY_USE_")
        || action_name == "REORDER_HAND"
    {
        "hand"
    } else {
        "none"
    };
    // A reorder moves cards without selecting any, so it adds no forced card.
    let reorder = match action_name.as_str() {
        "REORDER_JOKERS" => Some(reorder_labels(picks, &state.jokers)),
        "REORDER_HAND" => Some(reorder_labels(picks, &state.hand)),
        _ => None,
    };
    let forced_slots: Vec<usize> = if pick_area == "hand" {
        state
            .forced
            .iter()
            .copied()
            .filter(|&i| i < state.hand.len())
            .collect()
    } else {
        Vec::new()
    };
    let picked: Vec<String> = if let Some((picked, _)) = &reorder {
        picked.clone()
    } else if pick_area == "hand" {
        let mut out: Vec<String> = forced_slots
            .iter()
            .map(|&i| state.hand[i].label.clone())
            .collect();
        for &i in picks {
            if i >= 0
                && !forced_slots.contains(&(i as usize))
                && let Some(card) = state.hand.get(i as usize)
            {
                out.push(card.label.clone());
            }
        }
        out
    } else {
        Vec::new()
    };
    let order: Vec<OrderSlot> = if let Some((_, order)) = reorder {
        order
    } else if pick_area == "hand" {
        let mut out: Vec<OrderSlot> = forced_slots
            .iter()
            .map(|&i| OrderSlot {
                from: i + 1,
                label: state.hand[i].label.clone(),
            })
            .collect();
        for &i in picks {
            if i >= 0
                && !forced_slots.contains(&(i as usize))
                && let Some(card) = state.hand.get(i as usize)
            {
                out.push(OrderSlot {
                    from: i as usize + 1,
                    label: card.label.clone(),
                });
            }
        }
        out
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
        label.trim().to_string()
    } else if action_name.starts_with("SELL_JOKER_") {
        format!(
            "Sell joker: {}",
            card_label_at(&state.jokers, trailing_index(&action_name))
        )
    } else if action_name.starts_with("SELL_CONS_") {
        let i = trailing_index(&action_name);
        format!(
            "Sell {}: {}",
            card_category_at(&state.consumables, i),
            card_label_at(&state.consumables, i)
        )
    } else if action_name.starts_with("USE_CONS_") {
        let cons_idx = trailing_index(&action_name);
        let name = card_label_at(&state.consumables, cons_idx);
        let category = card_category_at(&state.consumables, cons_idx);
        let is_death = state
            .consumables
            .get(cons_idx)
            .is_some_and(|c| c.center == "c_death");
        let death_picks: Vec<String> = picks
            .iter()
            .filter(|&&i| i >= 0)
            .filter_map(|&i| state.hand.get(i as usize).map(|c| c.label.clone()))
            .collect();
        if is_death && death_picks.len() >= 2 {
            format!(
                "Use {category}: Death on {} → {}",
                death_picks[0], death_picks[1]
            )
        } else if picked.is_empty() {
            format!("Use {category}: {name}")
        } else {
            format!("Use {category}: {name} on {card_list}")
        }
    } else if action_name.starts_with("BUY_USE_") {
        let i = trailing_index(&action_name);
        let name = card_label_at(&state.shop, i);
        let category = card_category_at(&state.shop, i);
        if picked.is_empty() {
            format!("Buy & use {category}: {name}")
        } else {
            format!("Buy & use {category}: {name} on {card_list}")
        }
    } else if action_name.starts_with("BUY_") {
        let i = trailing_index(&action_name);
        format!(
            "Buy {}: {}",
            card_category_at(&state.shop, i),
            card_label_at(&state.shop, i)
        )
    } else if action_name.starts_with("PICK_") {
        let i = trailing_index(&action_name);
        format!(
            "Pick {}: {}",
            card_category_at(&state.pack, i),
            card_label_at(&state.pack, i)
        )
    } else if action_name.starts_with("OPEN_") {
        let i = trailing_index(&action_name);
        format!(
            "Open {}: {}",
            card_category_at(&state.boosters, i),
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
            "REORDER_JOKERS" | "REORDER_HAND" => {
                let (name, cards) = if action_name == "REORDER_HAND" {
                    ("Hand", "hand")
                } else {
                    ("Joker", "jokers")
                };
                let unchanged = !order.is_empty()
                    && order.iter().enumerate().all(|(i, slot)| slot.from == i + 1);
                if unchanged {
                    format!("{name} order is already set")
                } else {
                    format!("Reorder {cards} to")
                }
            }
            _ => action_name.clone(),
        }
    };

    Ok(FriendlyAction {
        action: action_name,
        picks: picks.to_vec(),
        picked,
        label,
        action_type,
        pick_area: pick_area.to_string(),
        order,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::ids::center_id;

    #[test]
    fn stone_card_renders_only_as_stone() {
        let mut row = [0.0f32; 39];
        row[0] = 1.0;
        row[1] = (center_id("m_stone").unwrap() + 1) as f32;
        row[2] = 9.0; // rank 9
        row[3] = 2.0; // hearts
        let card = decode_card(&row, Some(0)).expect("stone card");
        assert_eq!(card.label, "Stone");
        assert_eq!(card.center, "Stone");
        assert!(card.rank.is_none());
        assert!(card.suit.is_none());
        assert!(card.enhancement.is_none());

        // An ordinary enhanced playing card still shows rank/suit and enhancement.
        row[1] = (center_id("m_bonus").unwrap() + 1) as f32;
        let bonus = decode_card(&row, Some(0)).expect("bonus card");
        assert_eq!(bonus.label, "9♥");
        assert_eq!(bonus.enhancement.as_deref(), Some("Bonus"));
    }

    #[test]
    fn control_summary_reads_control_screen_fields() {
        let control = serde_json::json!({
            "screen": "game_over",
            "back": "b_blue",
            "stake": 8,
            "ante": 5,
            "dollars": 12,
            "won": false,
        });
        let summary = StateSummary::control("game_over", Some(&control));
        assert_eq!(summary.phase, "game_over");
        assert_eq!(summary.deck_key, "b_blue");
        assert_eq!(summary.stake, 8);
        assert_eq!(summary.ante, 5);
        assert_eq!(summary.dollars, 12);
        assert!(!summary.run_won);

        let win = StateSummary::control("win_screen", None);
        assert_eq!(win.phase, "win_screen");
        assert!(win.run_won);
        assert!(win.deck_key.is_empty());
    }

    #[test]
    fn shape_identifiable_face_down_jokers_are_revealed() {
        let hidden = || Card {
            kind: "hidden".into(),
            center: String::new(),
            label: "?".into(),
            face_down: true,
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
        let mut summary = StateSummary::control("selecting_hand", None);
        summary.jokers = vec![hidden(), hidden(), hidden(), hidden(), hidden()];
        let raw = serde_json::json!({
            "jokers": [
                {"key": "j_half", "facing": "back"},
                {"key": "j_greedy", "facing": "back"},
                {"key": "j_photograph", "facing": "back"},
                {"key": "j_square", "facing": "back"},
                {"key": "j_wee", "facing": "back"}
            ]
        });
        apply_identifiable_face_down_jokers(&mut summary, &raw);
        assert_eq!(summary.jokers[0].label, "Half Joker");
        assert_eq!(summary.jokers[0].center, "j_half");
        assert!(summary.jokers[0].face_down);
        assert_eq!(summary.jokers[1].label, "?");
        assert_eq!(summary.jokers[2].label, "Photograph");
        assert_eq!(summary.jokers[3].label, "Square Joker");
        assert_eq!(summary.jokers[4].label, "Wee Joker");
    }

    #[test]
    fn booster_labels_use_friendly_pack_names() {
        assert_eq!(
            booster_label("p_spectral_normal_2").as_deref(),
            Some("Spectral Pack")
        );
        assert_eq!(
            booster_label("p_buffoon_jumbo_1").as_deref(),
            Some("Jumbo Buffoon Pack")
        );
        assert_eq!(
            booster_label("p_celestial_mega_2").as_deref(),
            Some("Mega Celestial Pack")
        );
        assert_eq!(
            booster_label("p_arcana_normal_1").as_deref(),
            Some("Arcana Pack")
        );
        assert_eq!(
            booster_label("p_standard_normal_1").as_deref(),
            Some("Standard Pack")
        );
        assert_eq!(booster_label("j_blueprint"), None);
    }

    #[test]
    fn copy_details_for_blueprint_and_brainstorm() {
        let card = |label: &str, center: &str| Card {
            kind: "card".into(),
            center: center.into(),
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
        let mut jokers = vec![
            card("Brainstorm", "j_brainstorm"),
            card("Blueprint", "j_blueprint"),
            card("Business Card", "j_business"),
        ];
        apply_copy_details(&mut jokers);
        assert_eq!(jokers[0].detail, None); // Brainstorm copies itself as leftmost? it copies leftmost (itself)
        assert_eq!(jokers[1].detail.as_deref(), Some("copies Business Card"));
        let mut jokers = vec![
            card("Blueprint", "j_blueprint"),
            card("Business Card", "j_business"),
            card("Brainstorm", "j_brainstorm"),
        ];
        apply_copy_details(&mut jokers);
        assert_eq!(jokers[0].detail.as_deref(), Some("copies Business Card"));
        assert_eq!(jokers[2].detail.as_deref(), Some("copies Blueprint"));
    }

    #[test]
    fn joker_detail_reads_dynamic_ability_and_live_values() {
        // Popcorn: f[14] = ability.mult, f[17] = per-round decay.
        assert_eq!(
            joker_detail("j_popcorn", 8.0, 1.0, 4.0, 8.0, 0.0).as_deref(),
            Some("+8 Mult (-4/round)")
        );
        // Invisible Joker: f[22] = invis_rounds, f[23] = rounds remaining.
        assert_eq!(
            joker_detail("j_invisible", 0.0, 1.0, 2.0, 1.0, 1.0).as_deref(),
            Some("1 round(s) left")
        );
        assert_eq!(
            joker_detail("j_invisible", 0.0, 1.0, 2.0, 2.0, 0.0).as_deref(),
            Some("ready to sell")
        );
        // Generic mult/x-mult fallback; default x_mult = 1 is not shown.
        assert_eq!(
            joker_detail("j_some_joker", 12.0, 1.0, 0.0, 0.0, 0.0).as_deref(),
            Some("+12 Mult")
        );
        assert_eq!(
            joker_detail("j_some_joker", 0.0, 1.5, 0.0, 0.0, 0.0).as_deref(),
            Some("×1.5 Mult")
        );
        assert_eq!(joker_detail("j_unknown", 0.0, 1.0, 0.0, 0.0, 0.0), None);
        // Other encoded counters.
        assert_eq!(
            joker_detail("j_castle", 0.0, 1.0, 3.0, 42.0, 0.0).as_deref(),
            Some("+42 Chips")
        );
        assert_eq!(
            joker_detail("j_drivers_license", 0.0, 1.0, 3.0, 7.0, 9.0).as_deref(),
            Some("7/16 cards")
        );
    }
}
