//! Autoplay planning and the client <-> companion-mod action protocol.
//!
//! This module deliberately contains no game I/O: it converts a model
//! recommendation into a validated, serialisable `PlayAction` and provides
//! the reorder loop memory used by the advisor/autoplay planner. The
//! companion mod remains the only component that executes actions.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::inference::{
    FriendlyAction, PolicyInput, Recommendation, StateSummary, action_names, decision_fingerprint,
    decode_action,
};
use crate::{Error, Result};

/// Version of the command/ack protocol between this client and the companion
/// mod. Bump when the action payload or ack format changes incompatibly.
pub const ACTION_PROTOCOL_VERSION: u32 = 1;

/// Oldest mod version that can execute every [`PlayAction`].
pub const MIN_ACTION_MOD_VERSION: &str = "0.5.1";

/// Whether a companion-mod version/capability pair supports action commands.
pub fn mod_supports_actions(version: Option<&str>, protocol: Option<u32>) -> bool {
    if protocol != Some(ACTION_PROTOCOL_VERSION) {
        return false;
    }
    let Some(version) = version else {
        return false;
    };
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let mut parts = s.trim().split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    };
    let Some(v) = parse(version) else {
        return false;
    };
    let Some(min) = parse(MIN_ACTION_MOD_VERSION) else {
        return false;
    };
    v >= min
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandSortBy {
    Rank,
    Suit,
}

/// A validated game action, in 1-based positions matching the companion mod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlayAction {
    #[serde(rename = "select_blind")]
    SelectBlind,
    #[serde(rename = "skip_blind")]
    SkipBlind,
    #[serde(rename = "reroll_boss")]
    RerollBoss,
    #[serde(rename = "play")]
    Play { cards: Vec<u16> },
    #[serde(rename = "discard")]
    Discard { cards: Vec<u16> },
    #[serde(rename = "use")]
    UseConsumable {
        index: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cards: Vec<u16>,
    },
    #[serde(rename = "sell_joker")]
    SellJoker { index: u16 },
    #[serde(rename = "sell_consumable")]
    SellConsumable { index: u16 },
    #[serde(rename = "buy")]
    BuyShopCard { index: u16 },
    #[serde(rename = "buy_and_use")]
    BuyAndUse {
        index: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cards: Vec<u16>,
    },
    #[serde(rename = "redeem")]
    RedeemVoucher { index: u16 },
    #[serde(rename = "open")]
    OpenBooster { index: u16 },
    #[serde(rename = "reroll")]
    RerollShop,
    #[serde(rename = "end_shop")]
    EndShop,
    #[serde(rename = "cash_out")]
    CashOut,
    #[serde(rename = "pick")]
    PickPack {
        index: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cards: Vec<u16>,
    },
    #[serde(rename = "skip_pack")]
    SkipPack,
    /// Full desired joker order as 1-based positions in the current joker
    /// area (a permutation of `1..=jokers.len()`).
    #[serde(rename = "reorder_jokers")]
    ReorderJokers { order: Vec<u16> },
    /// The hand cards (1-based positions) to move to the front of the hand,
    /// in this order; the other cards keep their order behind them.
    #[serde(rename = "reorder_hand")]
    ReorderHand { cards: Vec<u16> },
    /// Move one joker to a 1-based destination position.
    #[serde(rename = "move_joker")]
    MoveJoker { from: u16, to: u16 },
    /// Move one hand card to a 1-based destination position.
    #[serde(rename = "move_hand")]
    MoveHand { from: u16, to: u16 },
    /// Sort the hand by rank or suit.
    #[serde(rename = "sort_hand")]
    SortHand { by: HandSortBy },
    /// Dismiss the win screen overlay via Endless Mode.
    #[serde(rename = "continue_endless")]
    ContinueEndless,
    /// Start a new run from the game-over screen on the same profile,
    /// preserving the last run's deck/stake.
    #[serde(rename = "start_new_run")]
    StartNewRun {
        back: String,
        stake: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<String>,
    },
}

/// Expected game state attached to a command. The mod refuses to execute if
/// its current signature/phase no longer matches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Compact state signature computed by the companion mod and included in
    /// its wrapper; the mod checks it again before acting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mod_sig: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
}

/// One-shot command written by the client to `barlo_cmd.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionCommand {
    pub protocol: u32,
    pub id: u64,
    pub ts_ms: u64,
    pub action: PlayAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<ExpectedState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Ack written by the mod to `barlo_cmd_ack.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAck {
    pub protocol: u32,
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub settled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_ts: Option<u64>,
}

/// Which recommendation produced a planned move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanSource {
    Primary,
    Alternate,
}

/// A validated executable move derived from a recommendation.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedMove {
    pub action_index: usize,
    pub action: FriendlyAction,
    pub play: PlayAction,
    pub source: PlanSource,
}

fn parse_trailing_index(name: &str, prefix: &str) -> Result<u16> {
    let rest = name
        .strip_prefix(prefix)
        .ok_or_else(|| Error::Inference(format!("unexpected action name {name}")))?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Inference(format!(
            "action name {name} has no numeric suffix after {prefix}"
        )));
    }
    rest.parse::<u16>()
        .map_err(|_| Error::Inference(format!("action index out of range in {name}")))
}

fn hand_cards(action: &FriendlyAction, summary: &StateSummary) -> Result<Vec<u16>> {
    let hand_len = summary.hand.len();
    let mut cards: Vec<u16> = Vec::new();
    // The order of a hand reorder is the whole hand, not the cards it moves.
    if !action.order.is_empty() && action.action != "REORDER_HAND" {
        for slot in &action.order {
            if slot.from == 0 || slot.from > hand_len {
                return Err(Error::Inference(format!(
                    "{} order references hand position {} but hand has {} cards",
                    action.action, slot.from, hand_len
                )));
            }
            let pos = u16::try_from(slot.from)
                .map_err(|_| Error::Inference("hand position out of range".into()))?;
            if cards.contains(&pos) {
                return Err(Error::Inference(format!(
                    "{} order repeats hand position {}",
                    action.action, pos
                )));
            }
            cards.push(pos);
        }
    } else {
        for &p in &action.picks {
            if p < 0 {
                continue;
            }
            let idx = p as usize;
            if idx >= hand_len {
                return Err(Error::Inference(format!(
                    "{} pick {} is outside the hand ({} cards)",
                    action.action, p, hand_len
                )));
            }
            let pos = u16::try_from(idx + 1)
                .map_err(|_| Error::Inference("hand position out of range".into()))?;
            if !cards.contains(&pos) {
                cards.push(pos);
            }
        }
    }
    Ok(cards)
}

fn require_forced_in_cards(
    action: &FriendlyAction,
    summary: &StateSummary,
    cards: &[u16],
) -> Result<()> {
    if cards.is_empty() {
        return Ok(());
    }
    for &slot in &summary.forced {
        let pos = u16::try_from(slot + 1)
            .map_err(|_| Error::Inference("forced hand position out of range".into()))?;
        if !cards.contains(&pos) {
            return Err(Error::Inference(format!(
                "{} leaves out forced hand card at position {}",
                action.action, pos
            )));
        }
    }
    Ok(())
}

fn area_index(name: &str, prefix: &str, area: &str, len: usize) -> Result<u16> {
    let idx = parse_trailing_index(name, prefix)?;
    if usize::from(idx) >= len {
        return Err(Error::Inference(format!(
            "{name} references {area} index {idx} but there are {len} {area} cards"
        )));
    }
    Ok(idx + 1)
}

/// Convert a decoded model action into a validated `PlayAction`.
///
/// `action_index` must agree with `action.action` and be legal in
/// `input.mask`. All positions are checked against `summary`; unknown action
/// names and never-legal joker-move ids fail closed.
pub fn plan_action(
    action_index: usize,
    action: &FriendlyAction,
    summary: &StateSummary,
    input: &PolicyInput,
) -> Result<PlayAction> {
    let names = action_names();
    let Some(expected_name) = names.get(action_index) else {
        return Err(Error::Inference(format!(
            "unknown action index {action_index}"
        )));
    };
    if expected_name != &action.action {
        return Err(Error::Inference(format!(
            "action index {action_index} is {expected_name}, but action is {}",
            action.action
        )));
    }
    if input.mask.get(action_index).copied().unwrap_or(0) == 0 {
        return Err(Error::Inference(format!(
            "action {} is not legal in the current state mask",
            action.action
        )));
    }

    let name = action.action.as_str();
    let hand_action = |cards_required: bool| -> Result<Vec<u16>> {
        let cards = hand_cards(action, summary)?;
        if cards_required && cards.is_empty() {
            return Err(Error::Inference(format!(
                "{name} requires at least one hand card"
            )));
        }
        require_forced_in_cards(action, summary, &cards)?;
        Ok(cards)
    };

    let play = if name == "SELECT_BLIND" {
        PlayAction::SelectBlind
    } else if name == "SKIP_BLIND" {
        PlayAction::SkipBlind
    } else if name == "REROLL_BOSS" {
        PlayAction::RerollBoss
    } else if name == "PLAY" || name.starts_with("PLAY_") {
        if action.pick_area != "hand" {
            return Err(Error::Inference(format!(
                "{name} must pick from the hand, got {}",
                action.pick_area
            )));
        }
        PlayAction::Play {
            cards: hand_action(true)?,
        }
    } else if name == "DISCARD" {
        if action.pick_area != "hand" {
            return Err(Error::Inference(format!(
                "DISCARD must pick from the hand, got {}",
                action.pick_area
            )));
        }
        PlayAction::Discard {
            cards: hand_action(true)?,
        }
    } else if name.starts_with("USE_CONS_") {
        let index = area_index(name, "USE_CONS_", "consumables", summary.consumables.len())?;
        PlayAction::UseConsumable {
            index,
            cards: hand_action(false)?,
        }
    } else if name.starts_with("SELL_JOKER_") {
        PlayAction::SellJoker {
            index: area_index(name, "SELL_JOKER_", "jokers", summary.jokers.len())?,
        }
    } else if name.starts_with("SELL_CONS_") {
        PlayAction::SellConsumable {
            index: area_index(name, "SELL_CONS_", "consumables", summary.consumables.len())?,
        }
    } else if name.starts_with("BUY_USE_") {
        let index = area_index(name, "BUY_USE_", "shop", summary.shop.len())?;
        PlayAction::BuyAndUse {
            index,
            cards: hand_action(false)?,
        }
    } else if name.starts_with("BUY_") {
        PlayAction::BuyShopCard {
            index: area_index(name, "BUY_", "shop", summary.shop.len())?,
        }
    } else if name.starts_with("REDEEM_") {
        PlayAction::RedeemVoucher {
            index: area_index(name, "REDEEM_", "vouchers", summary.vouchers.len())?,
        }
    } else if name.starts_with("OPEN_") {
        PlayAction::OpenBooster {
            index: area_index(name, "OPEN_", "boosters", summary.boosters.len())?,
        }
    } else if name == "REROLL" {
        PlayAction::RerollShop
    } else if name == "END_SHOP" {
        PlayAction::EndShop
    } else if name == "CASH_OUT" {
        PlayAction::CashOut
    } else if name.starts_with("PICK_") {
        let index = area_index(name, "PICK_", "pack", summary.pack.len())?;
        PlayAction::PickPack {
            index,
            cards: hand_action(false)?,
        }
    } else if name == "SKIP_PACK" {
        PlayAction::SkipPack
    } else if name == "REORDER_JOKERS" {
        if action.order.is_empty() {
            return Err(Error::Inference(
                "REORDER_JOKERS has no target joker order".into(),
            ));
        }
        if action.order.len() != summary.jokers.len() {
            return Err(Error::Inference(format!(
                "REORDER_JOKERS target has {} jokers but current joker area has {}",
                action.order.len(),
                summary.jokers.len()
            )));
        }
        let mut order = Vec::with_capacity(action.order.len());
        let mut seen = HashSet::new();
        for slot in &action.order {
            let pos = u16::try_from(slot.from)
                .map_err(|_| Error::Inference("joker position out of range".into()))?;
            if pos == 0 || pos as usize > summary.jokers.len() {
                return Err(Error::Inference(format!(
                    "REORDER_JOKERS target references joker at position {} of {}",
                    pos,
                    summary.jokers.len()
                )));
            }
            if !seen.insert(pos) {
                return Err(Error::Inference(format!(
                    "REORDER_JOKERS target repeats joker at position {}",
                    pos
                )));
            }
            order.push(pos);
        }
        PlayAction::ReorderJokers { order }
    } else if name == "REORDER_HAND" {
        let cards = hand_cards(action, summary)?;
        if cards.is_empty() {
            return Err(Error::Inference(
                "REORDER_HAND has no card to move to the front".into(),
            ));
        }
        PlayAction::ReorderHand { cards }
    } else {
        // Includes JOKER_RIGHT_/JOKER_FRONT_/JOKER_BACK_ (never legal in the
        // simulator mask) and any future/unknown action name.
        return Err(Error::Inference(format!(
            "action {name} is not executable by this client"
        )));
    };

    Ok(play)
}

/// Context key for joker-order loop memory: one per shop visit or blind.
pub fn reorder_context(summary: &StateSummary) -> String {
    let phase = summary.phase.as_str();
    let group = if phase == "shop" || phase.ends_with("_pack") {
        "shop"
    } else {
        "blind"
    };
    format!("{group}:{}:{}", summary.ante, summary.round)
}

/// Label sequence of the current jokers (order matters).
pub fn joker_order_key(summary: &StateSummary) -> String {
    summary
        .jokers
        .iter()
        .map(|c| c.label.as_str())
        .collect::<Vec<_>>()
        .join(">")
}

/// Label sequence of a reorder recommendation's target order.
pub fn reorder_target_key(action: &FriendlyAction) -> String {
    action
        .order
        .iter()
        .map(|s| s.label.as_str())
        .collect::<Vec<_>>()
        .join(">")
}

/// Whether a reorder recommendation already matches the current joker order.
pub fn reorder_satisfied(action: &FriendlyAction, summary: &StateSummary) -> bool {
    if action.action != "REORDER_JOKERS" || action.order.is_empty() {
        return false;
    }
    reorder_target_key(action) == joker_order_key(summary)
}

/// Per-shop/per-blind memory of joker orders observed in the game, and the
/// last hand reorder. Used to suppress ping-pong reorder recommendations.
#[derive(Clone, Debug, Default)]
pub struct ReorderMemory {
    context: Option<String>,
    seen: HashSet<String>,
    /// The decision at which the hand was last reordered and the hand's order
    /// before that.
    hand_reorder: Option<(String, String)>,
}

/// The cards of the hand in order, as the policy sees them.
fn hand_order_key(input: &PolicyInput) -> String {
    let rows = crate::inference::group("hand")
        .and_then(|g| input.obs.get(g.offset..g.offset + g.rows * g.cols))
        .unwrap_or_default();
    format!("{rows:?}")
}

impl ReorderMemory {
    pub fn observe(&mut self, summary: &StateSummary) {
        if summary.jokers.is_empty() {
            return;
        }
        let ctx = reorder_context(summary);
        if self.context.as_deref() != Some(ctx.as_str()) {
            self.context = Some(ctx);
            self.seen.clear();
        }
        self.seen.insert(joker_order_key(summary));
    }

    pub fn is_seen_target(&self, action: &FriendlyAction) -> bool {
        self.seen.contains(&reorder_target_key(action))
    }

    /// Whether an entity model's target joker order was already seen in this
    /// shop/blind context. Uses the visual label order carried by
    /// `FriendlyAction.order`.
    pub fn is_seen_order_labels(&self, action: &FriendlyAction) -> bool {
        if action.order.is_empty() {
            return false;
        }
        let target = action
            .order
            .iter()
            .map(|slot| slot.label.as_str())
            .collect::<Vec<_>>()
            .join(">");
        self.seen.contains(&target)
    }

    pub fn mark_target(&mut self, action: &FriendlyAction) {
        self.seen.insert(reorder_target_key(action));
    }

    /// Whether the hand was already reordered at this decision: one reorder
    /// until another action is taken, as in the simulator. The decision
    /// fingerprint ignores the order of the hand; an unchanged order means the
    /// reorder did not reach the game.
    fn hand_already_reordered(&self, input: &PolicyInput) -> bool {
        self.hand_reorder
            .as_ref()
            .is_some_and(|(decision, before)| {
                *decision == decision_fingerprint(input) && *before != hand_order_key(input)
            })
    }

    fn mark_hand_reorder(&mut self, input: &PolicyInput) {
        self.hand_reorder = Some((decision_fingerprint(input), hand_order_key(input)));
    }

    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    pub fn seen_len(&self) -> usize {
        self.seen.len()
    }
}

fn promoted_alternate(rec: &Recommendation) -> Result<(usize, FriendlyAction)> {
    let alt = rec.alternate_action.as_ref().ok_or_else(|| {
        Error::Inference(
            "reorder recommendation was suppressed but no non-reorder alternate exists".into(),
        )
    })?;
    Ok((alt.action_index, alt.action.clone()))
}

/// Turn a recommendation into a validated executable move, applying the
/// reorder loop rules:
///
/// * a joker reorder whose target already matches the current order, or was
///   already seen in this shop/blind context, is not executed; the best
///   non-reorder alternate is used instead;
/// * the hand is reordered at most once until another action is taken; after
///   that the alternate is used;
/// * a fresh reorder is allowed and recorded;
/// * non-reorder recommendations convert directly.
pub fn plan_recommendation(
    rec: &Recommendation,
    summary: &StateSummary,
    input: &PolicyInput,
    memory: &mut ReorderMemory,
) -> Result<PlannedMove> {
    if let Some(entity) = &rec.entity_action {
        // Entity actions are validated against the exact legal op and sim
        // decode when the recommendation is produced.
        return Ok(PlannedMove {
            action_index: rec.action_index,
            action: rec.action.clone(),
            play: entity.play.clone(),
            source: PlanSource::Primary,
        });
    }
    let done = match rec.action.action.as_str() {
        "REORDER_JOKERS" => {
            reorder_satisfied(&rec.action, summary) || memory.is_seen_target(&rec.action)
        }
        "REORDER_HAND" => memory.hand_already_reordered(input),
        _ => false,
    };
    if done {
        let (index, action) = promoted_alternate(rec)?;
        let play = plan_action(index, &action, summary, input)?;
        return Ok(PlannedMove {
            action_index: index,
            action,
            play,
            source: PlanSource::Alternate,
        });
    }
    let play = plan_action(rec.action_index, &rec.action, summary, input)?;
    if rec.action.action == "REORDER_HAND" {
        memory.mark_hand_reorder(input);
    }
    Ok(PlannedMove {
        action_index: rec.action_index,
        action: rec.action.clone(),
        play,
        source: PlanSource::Primary,
    })
}

/// Deterministic move at the cash-out screen (model is not trained there).
pub fn cash_out_move(summary: &StateSummary, input: &PolicyInput) -> Result<PlannedMove> {
    if summary.phase != "round_eval" {
        return Err(Error::Inference(format!(
            "cash-out move requested in phase {}",
            summary.phase
        )));
    }
    let index = action_names()
        .iter()
        .position(|n| n == "CASH_OUT")
        .ok_or_else(|| Error::Inference("CASH_OUT missing from action schema".into()))?;
    let action = decode_action(index, &[], summary)?;
    let play = plan_action(index, &action, summary, input)?;
    Ok(PlannedMove {
        action_index: index,
        action,
        play,
        source: PlanSource::Primary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::Card;
    use crate::inference::decoder::HandLevel;
    use std::collections::BTreeMap;

    fn card(label: &str, kind: &str, center: &str) -> Card {
        Card {
            kind: kind.into(),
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
        }
    }

    fn sample_summary() -> StateSummary {
        let mut hand = Vec::new();
        for i in 0..24 {
            hand.push(card(&format!("H{}", i + 1), "playing", "c_base"));
        }
        let mut jokers = Vec::new();
        for i in 0..20 {
            jokers.push(card(&format!("J{}", i + 1), "card", "j_test"));
        }
        let mut consumables = Vec::new();
        for i in 0..10 {
            consumables.push(card(&format!("C{}", i + 1), "card", "c_test"));
        }
        let mut shop = Vec::new();
        for i in 0..8 {
            shop.push(card(&format!("S{}", i + 1), "card", "j_test"));
        }
        let mut vouchers = Vec::new();
        for i in 0..4 {
            vouchers.push(card(&format!("V{}", i + 1), "card", "v_test"));
        }
        let mut boosters = Vec::new();
        for i in 0..4 {
            boosters.push(card(&format!("B{}", i + 1), "card", "p_test"));
        }
        let mut pack = Vec::new();
        for i in 0..8 {
            pack.push(card(&format!("P{}", i + 1), "card", "c_test"));
        }
        StateSummary {
            phase: "selecting_hand".into(),
            ante: 1,
            round: 1,
            dollars: 4,
            hands_left: 4,
            discards_left: 3,
            chips: 0.0,
            blind_chips: 300.0,
            blind: "Small".into(),
            is_boss: false,
            blind_disabled: false,
            blind_mult: 1.0,
            hand_size: 8,
            joker_slots: 5,
            consumable_slots: 2,
            reroll_cost: 5.0,
            deck_key: "b_red".into(),
            stake: 1,
            stake_name: "White".into(),
            hands_played: 0,
            hand_levels: BTreeMap::<String, HandLevel>::new(),
            hand,
            jokers,
            consumables,
            shop,
            vouchers,
            boosters,
            pack,
            pack_choices: 1,
            deck_size: 52,
            run_won: false,
            last_tarot_planet: None,
            forced: vec![],
            highlighted: vec![],
        }
    }

    fn all_legal_input() -> PolicyInput {
        PolicyInput {
            obs: vec![0.0; crate::inference::observe::OBS_LEN],
            sel: vec![0.0; crate::inference::observe::SEL_LEN],
            mask: vec![1; crate::inference::actions::N_ACTIONS],
            specs: vec![0; crate::inference::observe::SPEC_LEN],
            hctx: vec![0; sim::balatro::HS_CTX],
            reorder_may_matter: false,
        }
    }

    #[test]
    fn converts_every_executable_action_and_rejects_never_legal_ones() {
        let summary = sample_summary();
        let input = all_legal_input();
        let names = action_names();
        for (index, name) in names.iter().enumerate() {
            let picks: Vec<i32> = if name == "REORDER_JOKERS" || name == "REORDER_HAND" {
                vec![19, 18]
            } else if name == "PLAY"
                || name == "DISCARD"
                || name.starts_with("PLAY_")
                || name.starts_with("USE_CONS_")
                || name.starts_with("BUY_USE_")
                || name.starts_with("PICK_")
            {
                vec![1, 0]
            } else {
                vec![]
            };
            let action = decode_action(index, &picks, &summary).unwrap();
            let result = plan_action(index, &action, &summary, &input);
            if name.starts_with("JOKER_RIGHT_")
                || name.starts_with("JOKER_FRONT_")
                || name.starts_with("JOKER_BACK_")
            {
                assert!(result.is_err(), "{name} must not be executable");
            } else {
                assert!(result.is_ok(), "{name}: {result:?}");
            }
        }
    }

    #[test]
    fn preserves_pick_order_and_forced_cards() {
        let mut summary = sample_summary();
        summary.forced = vec![0];
        let input = all_legal_input();
        let play_idx = action_names()
            .iter()
            .position(|n| n == "PLAY_PAIR")
            .unwrap();
        let action = decode_action(play_idx, &[2, 1], &summary).unwrap();
        // Forced card #1 comes first, then picks #3, #2.
        assert_eq!(
            plan_action(play_idx, &action, &summary, &input).unwrap(),
            PlayAction::Play {
                cards: vec![1, 3, 2]
            }
        );

        let discard_idx = action_names().iter().position(|n| n == "DISCARD").unwrap();
        let discard = decode_action(discard_idx, &[1, 0], &summary).unwrap();
        assert_eq!(
            plan_action(discard_idx, &discard, &summary, &input).unwrap(),
            PlayAction::Discard { cards: vec![1, 2] }
        );

        let reorder_idx = action_names()
            .iter()
            .position(|n| n == "REORDER_JOKERS")
            .unwrap();
        let reorder = decode_action(reorder_idx, &[2, 0], &summary).unwrap();
        assert_eq!(
            plan_action(reorder_idx, &reorder, &summary, &input).unwrap(),
            PlayAction::ReorderJokers {
                order: vec![
                    3, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20
                ]
            }
        );
    }

    #[test]
    fn hand_reorder_moves_only_the_picks_and_happens_once_per_decision() {
        let index = |name: &str| action_names().iter().position(|n| n == name).unwrap();
        let mut summary = sample_summary();
        summary.forced = vec![0];
        let mut input = all_legal_input();
        let hand = crate::inference::group("hand").unwrap();
        for slot in 0..3 {
            input.obs[hand.offset + slot * hand.cols] = slot as f32 + 1.0;
        }

        // A forced card is not moved: the reorder selects nothing.
        let reorder = decode_action(index("REORDER_HAND"), &[2, 1], &summary).unwrap();
        assert_eq!(reorder.label, "Reorder hand to");
        assert_eq!(reorder.picked, vec!["H3", "H2"]);
        assert_eq!(reorder.order.len(), summary.hand.len());
        let rec = Recommendation {
            action_index: index("REORDER_HAND"),
            action: reorder,
            confidence: 0.5,
            value: Some(1.0),
            state: summary.clone(),
            model_id: "test".into(),
            model_display_name: "Test".into(),
            inference_ms: 1.0,
            illegal: false,
            alternate_action: Some(crate::inference::AlternateAction {
                action_index: index("DISCARD"),
                action: decode_action(index("DISCARD"), &[0], &summary).unwrap(),
                confidence: 0.4,
                value: Some(0.9),
            }),
            entity_action: None,
        };
        let mut memory = ReorderMemory::default();
        let mut plan = |input: &PolicyInput| {
            plan_recommendation(&rec, &summary, input, &mut memory)
                .unwrap()
                .play
        };
        let moved = PlayAction::ReorderHand { cards: vec![3, 2] };
        assert_eq!(plan(&input), moved);
        // The game never saw the command: it is sent again.
        assert_eq!(plan(&input), moved);
        // The hand has a new order: another reorder would be the second one.
        let mut after = input.clone();
        after.obs.swap(hand.offset, hand.offset + 2 * hand.cols);
        assert!(matches!(plan(&after), PlayAction::Discard { .. }));
        // Another action was taken since: the hand can be reordered again.
        after.obs[0] += 1.0;
        assert_eq!(plan(&after), moved);

        let text = serde_json::to_string(&moved).unwrap();
        assert_eq!(text, r#"{"type":"reorder_hand","cards":[3,2]}"#);
    }

    #[test]
    fn rejects_illegal_mask_and_bad_indices() {
        let summary = sample_summary();
        let mut input = all_legal_input();
        let idx = action_names().iter().position(|n| n == "DISCARD").unwrap();
        let action = decode_action(idx, &[0], &summary).unwrap();
        input.mask[idx] = 0;
        assert!(plan_action(idx, &action, &summary, &input).is_err());

        let input = all_legal_input();
        let mut bad = action.clone();
        bad.action = "PLAY_PAIR".into();
        assert!(plan_action(idx, &bad, &summary, &input).is_err());

        let sell_idx = action_names()
            .iter()
            .position(|n| n == "SELL_JOKER_19")
            .unwrap();
        let mut small = summary.clone();
        small.jokers.truncate(2);
        let sell = decode_action(sell_idx, &[], &small).unwrap();
        assert!(plan_action(sell_idx, &sell, &small, &input).is_err());
    }

    #[test]
    fn reorder_memory_suppresses_satisfied_and_seen_orders() {
        let mut summary = sample_summary();
        summary.jokers.truncate(3);
        summary.jokers[0].label = "A".into();
        summary.jokers[1].label = "B".into();
        summary.jokers[2].label = "C".into();
        let input = all_legal_input();
        let idx = action_names()
            .iter()
            .position(|n| n == "REORDER_JOKERS")
            .unwrap();
        let to_bac = decode_action(idx, &[1, 0], &summary).unwrap(); // B, A, C
        let mut memory = ReorderMemory::default();
        memory.observe(&summary);
        assert!(!memory.is_seen_target(&to_bac));

        let rec = Recommendation {
            action_index: idx,
            action: to_bac.clone(),
            confidence: 0.5,
            value: Some(1.0),
            state: summary.clone(),
            model_id: "test".into(),
            model_display_name: "Test".into(),
            inference_ms: 1.0,
            illegal: false,
            alternate_action: Some(crate::inference::AlternateAction {
                action_index: action_names().iter().position(|n| n == "DISCARD").unwrap(),
                action: decode_action(
                    action_names().iter().position(|n| n == "DISCARD").unwrap(),
                    &[0],
                    &summary,
                )
                .unwrap(),
                confidence: 0.4,
                value: Some(0.9),
            }),
            entity_action: None,
        };
        let planned = plan_recommendation(&rec, &summary, &input, &mut memory).unwrap();
        assert_eq!(planned.source, PlanSource::Primary);
        assert!(matches!(planned.play, PlayAction::ReorderJokers { .. }));
        assert!(!memory.is_seen_target(&to_bac));

        // If the player follows it, current order equals target -> satisfied
        // and the target order becomes observed memory.
        summary.jokers = vec![
            card("B", "card", "j_test"),
            card("A", "card", "j_test"),
            card("C", "card", "j_test"),
        ];
        memory.observe(&summary);
        assert!(memory.is_seen_target(&to_bac));
        assert!(reorder_satisfied(&to_bac, &summary));
        let planned = plan_recommendation(&rec, &summary, &input, &mut memory).unwrap();
        assert_eq!(planned.source, PlanSource::Alternate);
        assert!(matches!(planned.play, PlayAction::Discard { .. }));

        // A different order back to an already-seen order is also suppressed.
        summary.jokers = vec![
            card("C", "card", "j_test"),
            card("B", "card", "j_test"),
            card("A", "card", "j_test"),
        ];
        memory.observe(&summary);
        assert!(memory.is_seen_target(&to_bac));
        let planned = plan_recommendation(&rec, &summary, &input, &mut memory).unwrap();
        assert_eq!(planned.source, PlanSource::Alternate);

        // New shop context resets memory.
        summary.phase = "shop".into();
        summary.jokers = vec![
            card("A", "card", "j_test"),
            card("B", "card", "j_test"),
            card("C", "card", "j_test"),
        ];
        memory.observe(&summary);
        assert!(!memory.is_seen_target(&to_bac));
    }

    #[test]
    fn entity_seen_joker_order_labels_are_suppressed() {
        let summary = sample_summary();
        let mut memory = ReorderMemory::default();
        memory.observe(&summary);
        let action = FriendlyAction {
            action: "MOVE_JOKER".into(),
            picks: vec![],
            picked: vec![],
            label: "Move joker".into(),
            action_type: "other".into(),
            pick_area: "jokers".into(),
            order: vec![
                crate::inference::OrderSlot {
                    from: 2,
                    label: "J1".into(),
                },
                crate::inference::OrderSlot {
                    from: 1,
                    label: "J2".into(),
                },
            ],
        };
        assert!(!memory.is_seen_order_labels(&action));
        let mut seen = memory.clone();
        seen.seen.insert("J1>J2".into());
        assert!(seen.is_seen_order_labels(&action));
    }

    #[test]
    fn cash_out_move_is_deterministic_round_eval() {
        let mut summary = sample_summary();
        summary.phase = "round_eval".into();
        let input = all_legal_input();
        let planned = cash_out_move(&summary, &input).unwrap();
        assert_eq!(planned.play, PlayAction::CashOut);
        assert_eq!(planned.action.action, "CASH_OUT");
        summary.phase = "shop".into();
        assert!(cash_out_move(&summary, &input).is_err());
    }

    #[test]
    fn checks_mod_action_capability() {
        assert!(mod_supports_actions(Some("0.5.1"), Some(1)));
        assert!(mod_supports_actions(Some("0.5.2"), Some(1)));
        assert!(!mod_supports_actions(Some("0.5.0"), Some(1)));
        assert!(!mod_supports_actions(Some("0.4.2"), Some(1)));
        assert!(!mod_supports_actions(Some("0.4.1"), Some(1)));
        assert!(!mod_supports_actions(Some("0.4.0"), Some(1)));
        assert!(!mod_supports_actions(Some("0.3.0"), Some(1)));
        assert!(!mod_supports_actions(Some("0.5.1"), None));
        assert!(!mod_supports_actions(None, Some(1)));
        assert!(!mod_supports_actions(Some("0.5.1"), Some(2)));
    }

    #[test]
    fn protocol_round_trips() {
        let cmd = ActionCommand {
            protocol: ACTION_PROTOCOL_VERSION,
            id: 7,
            ts_ms: 123,
            action: PlayAction::UseConsumable {
                index: 1,
                cards: vec![2, 1],
            },
            expected: Some(ExpectedState {
                seq: Some(4),
                fingerprint: Some("abc".into()),
                mod_sig: Some("sig".into()),
                phase: "selecting_hand".into(),
            }),
            note: None,
        };
        let text = serde_json::to_string(&cmd).unwrap();
        let back: ActionCommand = serde_json::from_str(&text).unwrap();
        assert_eq!(cmd, back);
        assert!(text.contains("\"type\":\"use\""));
        let ack = ActionAck {
            protocol: ACTION_PROTOCOL_VERSION,
            id: 7,
            ok: true,
            error: None,
            settled: true,
            state_seq: Some(5),
            state_ts: Some(456),
        };
        let back: ActionAck = serde_json::from_str(&serde_json::to_string(&ack).unwrap()).unwrap();
        assert_eq!(ack, back);
    }

    #[test]
    fn control_actions_round_trip() {
        for action in [
            PlayAction::ContinueEndless,
            PlayAction::StartNewRun {
                back: "b_red".into(),
                stake: 8,
                seed: None,
            },
        ] {
            let cmd = ActionCommand {
                protocol: ACTION_PROTOCOL_VERSION,
                id: 8,
                ts_ms: 1,
                action,
                expected: None,
                note: None,
            };
            let text = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<ActionCommand>(&text).unwrap(), cmd);
        }
    }
}
