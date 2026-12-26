//! The Barlo policy transformer ported to `candle` (float32 CPU).
//!
//! Reference: upstream AnteZero `agent/src/antezero_agent/models/`
//! (`policy.py`, `layers.py`, `hand_select.py`) at the pinned commit (MIT).
//! The tensor names in `model.safetensors` are one-to-one with the torch
//! state dict, so no weight renaming is needed here.

use std::collections::HashMap;
use std::path::Path;

use candle_core::{Device, Tensor};
use serde::Deserialize;
use sim::balatro::{HCTX_FORCED, OBS_GROUPS};

use super::actions::{ActionSchema, action_names, sel_verbs, verb_targets};
use super::hand_select::{self, HandMasker, MAX_HAND};
use super::ids::center_id;
use super::observe::{PolicyInput, group};
use crate::compat::ModelManifest;
use crate::{Error, Result};

const N_CENTER: i64 = 300;
const N_BLIND: i64 = 31;
const N_TAG: i64 = 25;
const N_CARD_FEATURES: usize = 39;
const N_SEL: usize = 44;
const CARD_GROUPS: [(&str, usize); 7] = [
    ("hand", 24),
    ("jokers", 20),
    ("consumables", 10),
    ("shop", 8),
    ("vouchers", 4),
    ("boosters", 4),
    ("pack", 8),
];
const VERBS: [(&str, &str); 11] = [
    ("BUY_USE_", "shop"),
    ("BUY_", "shop"),
    ("REDEEM_", "vouchers"),
    ("OPEN_", "boosters"),
    ("PICK_", "pack"),
    ("SELL_JOKER_", "jokers"),
    ("SELL_CONS_", "consumables"),
    ("USE_CONS_", "consumables"),
    ("JOKER_RIGHT_", "jokers"),
    ("JOKER_FRONT_", "jokers"),
    ("JOKER_BACK_", "jokers"),
];
const JOKER_MOVES: [&str; 3] = ["JOKER_RIGHT_", "JOKER_FRONT_", "JOKER_BACK_"];

fn inf<E: std::fmt::Display>(e: E) -> Error {
    Error::Inference(e.to_string())
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModelConfig {
    #[serde(default = "default_arch")]
    pub arch: String,
    pub d_model: usize,
    pub layers: usize,
    pub heads: usize,
    #[serde(default)]
    pub deck_emb: bool,
    #[serde(default)]
    pub value_bins: i64,
    #[serde(default)]
    pub value_range: Option<Vec<f32>>,
}

fn default_arch() -> String {
    "policy".into()
}

#[derive(Clone, Debug)]
pub struct PolicyOutput {
    pub action: usize,
    pub picks: Vec<i32>,
    pub value: f32,
    pub action_logprob: f32,
    pub action_prob: f32,
    pub logits: Vec<f32>,
}

impl PolicyOutput {
    /// Card picks without the -1 padding.
    pub fn picks_clean(&self) -> Vec<i32> {
        self.picks.iter().copied().filter(|&p| p >= 0).collect()
    }
}

struct LayerMeta {
    in_proj_weight: String,
    in_proj_bias: String,
    out_proj: String,
    linear1: String,
    linear2: String,
    norm1: String,
    norm2: String,
}

struct Embs {
    d_model: usize,
    readout: Vec<f32>,
    sel_stop: Vec<f32>,
    deck_emb: Vec<f32>,
    stake_emb: Vec<f32>,
    center: Vec<f32>,
    rank: Vec<f32>,
    suit: Vec<f32>,
    edition: Vec<f32>,
    seal: Vec<f32>,
    group: Vec<f32>,
    slot: Vec<f32>,
    blind: Vec<f32>,
    boss: Vec<f32>,
    tag: Vec<f32>,
    sel_verb: Vec<f32>,
    hand_emb: Vec<f32>,
}

impl Embs {
    fn row<'a>(&'a self, table: &'a [f32], idx: i64, rows: usize) -> &'a [f32] {
        let i = idx.clamp(0, rows as i64 - 1) as usize;
        let d = self.d_model;
        &table[i * d..(i + 1) * d]
    }
}

pub struct Policy {
    cfg: ModelConfig,
    schema: ActionSchema,
    d_model: usize,
    device: Device,
    weights: HashMap<String, Tensor>,
    embs: Embs,
    // Compiled state from the architecture.
    scalars_off: usize,
    hand_levels_off: usize,
    hand_off: usize,
    deck_off: usize,
    tags_off: usize,
    counts_off: usize,
    blind_tags_off: usize,
    round_ctx_off: usize,
    n_ctx: usize,
    n_glob_in: usize,
    n_deck_hist: usize,
    action_names: Vec<String>,
    sel_verbs: Vec<String>,
    action_verb: Vec<i64>,
    action_is_card: Vec<bool>,
    action_tok_orig: Vec<usize>,
    action_glob_idx: Vec<i64>,
    sel_vmap: Vec<i64>,
    sel_ht: Vec<i64>,
    sel_he: Vec<bool>,
    sel_vtok: Vec<usize>,
    sel_verb_reorder_jokers: usize,
    jmove_mask: Vec<bool>,
    tok_off: HashMap<&'static str, usize>,
    card_gi: Vec<i64>,
    card_si: Vec<i64>,
    mod_centers: [i64; 3],
    card_hand: Vec<i64>,
    todo_feature: i64,
    wild_center: i64,
    stone_center: i64,
    c_base: i64,
    layers: Vec<LayerMeta>,
    n_heads: usize,
    d_head: usize,
    /// HL-Gauss value bin centers for categorical value heads; None for scalar.
    value_centers: Option<Vec<f32>>,
}

fn symlog(x: f32) -> f32 {
    x.signum() * (1.0 + x.abs()).ln()
}

fn log_softmax_masked(logits: &[f32], allowed: &[bool]) -> Vec<f32> {
    let masked: Vec<f32> = logits
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            if allowed.get(i).copied().unwrap_or(false) {
                v
            } else {
                -1e9
            }
        })
        .collect();
    let max = masked.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = masked.iter().map(|&v| (v - max).exp()).collect();
    let sum: f32 = exps.iter().sum();
    let ln = sum.ln();
    masked.iter().map(|&v| v - max - ln).collect()
}

fn expected_tensor_shapes(
    cfg: &ModelConfig,
    n_glob_in: usize,
    n_deck_hist: usize,
    n_glob: usize,
    n_ctx: usize,
    n_sel_verbs: usize,
) -> Result<HashMap<String, Vec<usize>>> {
    let d = cfg.d_model;
    let v_out = if cfg.value_bins > 0 {
        usize::try_from(cfg.value_bins)
            .map_err(|_| Error::Inference(format!("invalid value_bins={}", cfg.value_bins)))?
    } else {
        1
    };
    let mut out: HashMap<String, Vec<usize>> = HashMap::new();
    let mut put = |name: String, shape: Vec<usize>| {
        out.insert(name, shape);
    };
    for (name, shape) in [
        ("readout", vec![d]),
        ("sel_stop", vec![d]),
        ("deck_emb.weight", vec![20, d]),
        ("stake_emb.weight", vec![10, d]),
        ("center.weight", vec![(N_CENTER as usize) + 1, d]),
        ("rank.weight", vec![16, d]),
        ("suit.weight", vec![6, d]),
        ("edition.weight", vec![6, d]),
        ("seal.weight", vec![6, d]),
        ("num.weight", vec![d, 33]),
        ("num.bias", vec![d]),
        ("group.weight", vec![11, d]),
        ("slot.weight", vec![24, d]),
        ("glob.0.weight", vec![2 * d, n_glob_in]),
        ("glob.0.bias", vec![2 * d]),
        ("glob.2.weight", vec![d, 2 * d]),
        ("glob.2.bias", vec![d]),
        ("blind.weight", vec![32, d]),
        ("boss.weight", vec![32, d]),
        ("tag.weight", vec![26, d]),
        ("deck.0.weight", vec![2 * d, n_deck_hist]),
        ("deck.0.bias", vec![2 * d]),
        ("deck.2.weight", vec![d, 2 * d]),
        ("deck.2.bias", vec![d]),
        ("norm.weight", vec![d]),
        ("norm.bias", vec![d]),
        ("verb_head.weight", vec![11, d]),
        ("verb_head.bias", vec![11]),
        ("glob_head.weight", vec![n_glob, d]),
        ("glob_head.bias", vec![n_glob]),
        ("v.0.weight", vec![d, d]),
        ("v.0.bias", vec![d]),
        ("v.2.weight", vec![v_out, d]),
        ("v.2.bias", vec![v_out]),
        ("sel_verb.weight", vec![n_sel_verbs, d]),
        ("sel_q.0.weight", vec![d, 2 * d]),
        ("sel_q.0.bias", vec![d]),
        ("sel_q.2.weight", vec![d, d]),
        ("sel_q.2.bias", vec![d]),
        ("sel_k.weight", vec![d, d]),
        ("sel_k.bias", vec![d]),
        ("sel_cond.weight", vec![d, d]),
        ("sel_cond.bias", vec![d]),
        ("count_emb.weight", vec![17, d]),
        ("hand_emb.weight", vec![13, d]),
        ("jmove_gate.weight", vec![1, d]),
        ("jmove_gate.bias", vec![1]),
        ("glob_ctx.weight", vec![2 * d, n_ctx]),
    ] {
        put(name.to_string(), shape);
    }
    for i in 0..cfg.layers {
        let p = format!("enc.layers.{i}");
        for (suffix, shape) in [
            ("self_attn.in_proj_weight", vec![3 * d, d]),
            ("self_attn.in_proj_bias", vec![3 * d]),
            ("self_attn.out_proj.weight", vec![d, d]),
            ("self_attn.out_proj.bias", vec![d]),
            ("linear1.weight", vec![4 * d, d]),
            ("linear1.bias", vec![4 * d]),
            ("linear2.weight", vec![d, 4 * d]),
            ("linear2.bias", vec![d]),
            ("norm1.weight", vec![d]),
            ("norm1.bias", vec![d]),
            ("norm2.weight", vec![d]),
            ("norm2.bias", vec![d]),
        ] {
            put(format!("{p}.{suffix}"), shape);
        }
    }
    Ok(out)
}

impl Policy {
    /// Load `model.json` + `model.safetensors` from a directory.
    pub fn load(dir: &Path) -> Result<Self> {
        let model_json = std::fs::read(dir.join("model.json"))?;
        let manifest = ModelManifest::parse_bytes(&model_json)?;
        let cfg: ModelConfig = serde_json::from_value(manifest.config.clone())
            .map_err(|e| Error::Inference(format!("invalid model config in model.json: {e}")))?;
        let bytes = std::fs::read(dir.join("model.safetensors"))?;
        Self::from_manifest(&manifest, cfg, &bytes)
    }

    /// Load after validating a parsed manifest contract against the weights.
    pub fn from_manifest(
        manifest: &ModelManifest,
        cfg: ModelConfig,
        safetensors_bytes: &[u8],
    ) -> Result<Self> {
        manifest.validate_safetensors(safetensors_bytes)?;
        let schema = ActionSchema::from_name(&manifest.action_schema).ok_or_else(|| {
            Error::Inference(format!(
                "unsupported action schema {} — update Barlo Client",
                manifest.action_schema
            ))
        })?;
        match (manifest.arch.id.as_str(), manifest.arch.version.as_str()) {
            ("policy", "v1" | "v2") => Self::from_parts(cfg, schema, safetensors_bytes),
            (id, version) => Err(Error::Inference(format!(
                "unsupported model arch {id} {version} — update Barlo Client"
            ))),
        }
    }

    /// Load from an already parsed config, action schema and safetensors bytes.
    pub fn from_parts(
        cfg: ModelConfig,
        schema: ActionSchema,
        safetensors_bytes: &[u8],
    ) -> Result<Self> {
        if cfg.arch != "policy" {
            return Err(Error::Inference(format!(
                "unsupported model arch: {} — update Barlo Client",
                cfg.arch
            )));
        }
        if cfg.value_bins < 0 {
            return Err(Error::Inference(format!(
                "invalid policy config: value_bins={} must be non-negative",
                cfg.value_bins
            )));
        }
        if cfg.d_model == 0 || cfg.layers == 0 || cfg.heads == 0 {
            return Err(Error::Inference(format!(
                "invalid policy config: d_model={}, layers={}, heads={}",
                cfg.d_model, cfg.layers, cfg.heads
            )));
        }
        if !cfg.d_model.is_multiple_of(cfg.heads) {
            return Err(Error::Inference(format!(
                "invalid policy config: d_model={} is not divisible by heads={}",
                cfg.d_model, cfg.heads
            )));
        }
        if !cfg.deck_emb {
            return Err(Error::Inference(
                "unsupported policy config: deck_emb=false — update Barlo Client".into(),
            ));
        }
        let value_centers: Option<Vec<f32>> = if cfg.value_bins > 0 {
            let range = cfg.value_range.as_deref().ok_or_else(|| {
                Error::Inference(
                    "invalid policy config: value_range is required when value_bins > 0".into(),
                )
            })?;
            let [lo, hi] = range else {
                return Err(Error::Inference(
                    "invalid policy config: value_range must contain two numbers".into(),
                ));
            };
            if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                return Err(Error::Inference(
                    "invalid policy config: value_range must be finite with low < high".into(),
                ));
            }
            let bins = usize::try_from(cfg.value_bins)
                .map_err(|_| Error::Inference("value_bins is too large".into()))?;
            if bins > 1_000_000 {
                return Err(Error::Inference(format!(
                    "invalid policy config: value_bins={bins} is too large"
                )));
            }
            let edges: Vec<f32> = (0..=bins)
                .map(|i| {
                    if i == bins {
                        *hi
                    } else {
                        *lo + (i as f32) * ((*hi - *lo) / (bins as f32))
                    }
                })
                .collect();
            Some(
                (0..bins)
                    .map(|i| (edges[i] + edges[i + 1]) * 0.5)
                    .collect(),
            )
        } else {
            None
        };
        let device = Device::Cpu;
        let st = safetensors::SafeTensors::deserialize(safetensors_bytes)
            .map_err(|e| Error::Inference(format!("safetensors: {e}")))?;
        let mut weights: HashMap<String, Tensor> = HashMap::new();
        for (name, view) in st.tensors() {
            if view.dtype() != safetensors::Dtype::F32 {
                return Err(Error::Inference(format!(
                    "tensor {name} has unsupported dtype {:?}",
                    view.dtype()
                )));
            }
            let data: Vec<f32> = view
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let shape: Vec<usize> = view.shape().to_vec();
            let tensor = Tensor::from_vec(data, shape, &device).map_err(inf)?;
            weights.insert(name.to_string(), tensor);
        }

        let take_emb = |name: &str| -> Result<Vec<f32>> {
            let t = weights
                .get(name)
                .ok_or_else(|| Error::Inference(format!("missing tensor {name}")))?;
            t.flatten_all().map_err(inf)?.to_vec1::<f32>().map_err(inf)
        };
        let d_model = cfg.d_model;
        let embs = Embs {
            d_model,
            readout: take_emb("readout")?,
            sel_stop: take_emb("sel_stop")?,
            deck_emb: take_emb("deck_emb.weight")?,
            stake_emb: take_emb("stake_emb.weight")?,
            center: take_emb("center.weight")?,
            rank: take_emb("rank.weight")?,
            suit: take_emb("suit.weight")?,
            edition: take_emb("edition.weight")?,
            seal: take_emb("seal.weight")?,
            group: take_emb("group.weight")?,
            slot: take_emb("slot.weight")?,
            blind: take_emb("blind.weight")?,
            boss: take_emb("boss.weight")?,
            tag: take_emb("tag.weight")?,
            sel_verb: take_emb("sel_verb.weight")?,
            hand_emb: take_emb("hand_emb.weight")?,
        };

        let grp = |name: &str| -> Result<(usize, usize, usize)> {
            let g = group(name)
                .ok_or_else(|| Error::Inference(format!("missing observation group {name}")))?;
            Ok((g.offset, g.rows, g.cols))
        };
        let (scalars_off, _, _) = grp("scalars")?;
        let (hand_levels_off, hl_rows, hl_cols) = grp("hand_levels")?;
        let (hand_off, _, _) = grp("hand")?;
        let (deck_off, _, _) = grp("deck")?;
        let (tags_off, _, _) = grp("tags")?;
        let (counts_off, _, counts_cols) = grp("counts")?;
        let (blind_tags_off, _, _) = grp("blind_tags")?;
        let (round_ctx_off, _, n_ctx) = grp("round_ctx")?;
        let n_sel = N_SEL;

        let mut tok_off: HashMap<&'static str, usize> = HashMap::new();
        let mut off = 4usize;
        let mut card_gi = Vec::new();
        let mut card_si = Vec::new();
        for (gi, (name, rows)) in CARD_GROUPS.iter().enumerate() {
            tok_off.insert(*name, off);
            off += rows;
            for r in 0..*rows {
                card_gi.push(gi as i64);
                card_si.push(r as i64);
            }
        }

        // Action table.
        let mut action_names = action_names();
        action_names.truncate(schema.n_actions());
        let mut sel_verbs = sel_verbs();
        sel_verbs.truncate(schema.n_sel_verbs());
        let (n_actions, n_sel_verbs) = (action_names.len(), sel_verbs.len());
        let mut action_verb = vec![-1i64; n_actions];
        let mut action_aslot = vec![0usize; n_actions];
        let mut action_is_card = vec![false; n_actions];
        let mut action_tok_orig = vec![0usize; n_actions];
        let mut action_glob_idx = vec![-1i64; n_actions];
        let mut n_glob = 0usize;
        for (ai, name) in action_names.iter().enumerate() {
            for (v, (prefix, group)) in VERBS.iter().enumerate() {
                if let Some(rest) = name.strip_prefix(prefix)
                    && !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_digit())
                {
                    let slot: usize = rest.parse().unwrap_or(0);
                    action_verb[ai] = v as i64;
                    action_aslot[ai] = slot;
                    action_is_card[ai] = true;
                    action_tok_orig[ai] = tok_off[group] + slot;
                    break;
                }
            }
            if action_verb[ai] < 0 {
                action_glob_idx[ai] = n_glob as i64;
                n_glob += 1;
            }
        }
        let mut sel_vmap = vec![-1i64; n_actions];
        for (v, name) in sel_verbs.iter().enumerate() {
            if let Some(ai) = action_names.iter().position(|a| a == name) {
                sel_vmap[ai] = v as i64;
            }
        }
        let (ht, he) = verb_targets(&sel_verbs);
        let mut sel_vtok = vec![0usize; n_sel_verbs];
        for (v, name) in sel_verbs.iter().enumerate() {
            if let Some(rest) = name.strip_prefix("USE_CONS_") {
                if let Ok(i) = rest.parse::<usize>() {
                    sel_vtok[v] = tok_off["consumables"] + i;
                }
            } else if let Some(rest) = name.strip_prefix("PICK_")
                && let Ok(i) = rest.parse::<usize>()
            {
                sel_vtok[v] = tok_off["pack"] + i;
            }
        }
        let sel_verb_reorder_jokers = sel_verbs
            .iter()
            .position(|v| v == "REORDER_JOKERS")
            .unwrap_or(20);
        let jmove_mask: Vec<bool> = action_names
            .iter()
            .map(|a| JOKER_MOVES.iter().any(|p| a.starts_with(p)))
            .collect();

        let mut card_hand = vec![-1i64; (N_CENTER + 1) as usize];
        for (key, h) in [
            ("c_eris", 0i64),
            ("c_ceres", 1),
            ("c_planet_x", 2),
            ("c_neptune", 3),
            ("c_mars", 4),
            ("c_earth", 5),
            ("c_jupiter", 6),
            ("c_saturn", 7),
            ("c_venus", 8),
            ("c_uranus", 9),
            ("c_mercury", 10),
            ("c_pluto", 11),
        ] {
            let id = center_id(key)
                .ok_or_else(|| Error::Inference(format!("missing center {key} in ids.json")))?;
            card_hand[(id + 1) as usize] = h;
        }
        let id_of = |key: &str| -> Result<i64> {
            center_id(key)
                .map(|i| i + 1)
                .ok_or_else(|| Error::Inference(format!("missing center {key} in ids.json")))
        };
        let mod_centers = [
            id_of("j_four_fingers")?,
            id_of("j_shortcut")?,
            id_of("j_smeared")?,
        ];
        let todo_feature = id_of("j_todo_list")?;
        let wild_center = id_of("m_wild")?;
        let stone_center = id_of("m_stone")?;
        let c_base = id_of("c_base")?;

        let n_heads = cfg.heads;
        let d_head = d_model / n_heads;
        let mut layers = Vec::new();
        for i in 0..cfg.layers {
            let p = format!("enc.layers.{i}");
            layers.push(LayerMeta {
                in_proj_weight: format!("{p}.self_attn.in_proj_weight"),
                in_proj_bias: format!("{p}.self_attn.in_proj_bias"),
                out_proj: format!("{p}.self_attn.out_proj"),
                linear1: format!("{p}.linear1"),
                linear2: format!("{p}.linear2"),
                norm1: format!("{p}.norm1"),
                norm2: format!("{p}.norm2"),
            });
        }

        let n_glob_in = grp("scalars")?.2 + hl_rows * hl_cols + counts_cols + n_sel;
        let n_deck_hist = 16 * 6 + (N_CENTER as usize + 1) + 6 + 6 + 2;

        // Validate every tensor shape derived from the validated config.
        let expected =
            expected_tensor_shapes(&cfg, n_glob_in, n_deck_hist, n_glob, n_ctx, n_sel_verbs)?;
        for (name, shape) in &expected {
            let dims = weights
                .get(name)
                .ok_or_else(|| Error::Inference(format!("missing tensor {name}")))?
                .dims()
                .to_vec();
            if &dims != shape {
                return Err(Error::Inference(format!(
                    "tensor {name} has shape {dims:?}, expected {shape:?} for policy config (d_model={}, layers={}, heads={})",
                    cfg.d_model, cfg.layers, cfg.heads
                )));
            }
        }
        for name in weights.keys() {
            if !expected.contains_key(name) {
                return Err(Error::Inference(format!(
                    "unexpected tensor {name} in model.safetensors for policy config"
                )));
            }
        }

        Ok(Self {
            cfg,
            schema,
            d_model,
            device,
            weights,
            embs,
            scalars_off,
            hand_levels_off,
            hand_off,
            deck_off,
            tags_off,
            counts_off,
            blind_tags_off,
            round_ctx_off,
            n_ctx,
            n_glob_in,
            n_deck_hist,
            action_names,
            sel_verbs,
            action_verb,
            action_is_card,
            action_tok_orig,
            action_glob_idx,
            sel_vmap,
            sel_ht: ht,
            sel_he: he,
            sel_vtok,
            sel_verb_reorder_jokers,
            jmove_mask,
            tok_off,
            card_gi,
            card_si,
            mod_centers,
            card_hand,
            todo_feature,
            wild_center,
            stone_center,
            c_base,
            layers,
            n_heads,
            d_head,
            value_centers,
        })
    }

    pub fn config(&self) -> &ModelConfig {
        &self.cfg
    }

    /// The action schema the weights were trained with.
    pub fn schema(&self) -> ActionSchema {
        self.schema
    }

    pub fn action_names(&self) -> &[String] {
        &self.action_names
    }

    pub fn sel_verbs(&self) -> &[String] {
        &self.sel_verbs
    }

    fn tensor(&self, name: &str) -> Result<&Tensor> {
        self.weights
            .get(name)
            .ok_or_else(|| Error::Inference(format!("missing tensor {name}")))
    }

    fn linear(&self, x: &Tensor, weight: &str, bias: Option<&str>) -> Result<Tensor> {
        let w = self.tensor(weight)?;
        let out = x.matmul(&w.t().map_err(inf)?).map_err(inf)?;
        match bias {
            Some(b) => {
                let b = self.tensor(b)?;
                out.broadcast_add(b).map_err(inf)
            }
            None => Ok(out),
        }
    }

    fn layer_norm(&self, x: &Tensor, name: &str) -> Result<Tensor> {
        let w = self.tensor(&format!("{name}.weight"))?;
        let b = self.tensor(&format!("{name}.bias"))?;
        let mean = x.mean_keepdim(candle_core::D::Minus1).map_err(inf)?;
        let xc = x.broadcast_sub(&mean).map_err(inf)?;
        let var = xc
            .sqr()
            .map_err(inf)?
            .mean_keepdim(candle_core::D::Minus1)
            .map_err(inf)?;
        let eps = Tensor::new(1e-5f32, &self.device).map_err(inf)?;
        let denom = var.broadcast_add(&eps).map_err(inf)?.sqrt().map_err(inf)?;
        let norm = xc.broadcast_div(&denom).map_err(inf)?;
        norm.broadcast_mul(w)
            .map_err(inf)?
            .broadcast_add(b)
            .map_err(inf)
    }

    fn linear_slice_vec(
        &self,
        input: &[f32],
        rows: usize,
        cols: usize,
        weight: &str,
        bias: Option<&str>,
    ) -> Result<Vec<f32>> {
        let t = Tensor::from_slice(input, (rows, cols), &self.device).map_err(inf)?;
        let out = self.linear(&t, weight, bias)?;
        out.flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)
    }

    /// Run the transformer + heads + greedy card picker on one decision.
    pub fn predict(&self, input: &PolicyInput) -> Result<PolicyOutput> {
        super::engine::validate_input(input)?;
        let schema = input.schema()?;
        if schema != self.schema {
            return Err(Error::Inference(format!(
                "input built for action schema {} but the model uses {}",
                schema.name(),
                self.schema.name()
            )));
        }
        let n_actions = self.action_names.len();
        let x = input.x();
        let fwd = self.forward(&x)?;

        // Greedy action with the masked distribution.
        let mask_bool: Vec<bool> = input.mask.iter().map(|&m| m != 0).collect();
        let m_jm: Vec<bool> = (0..n_actions)
            .map(|a| mask_bool[a] && self.jmove_mask[a])
            .collect();
        let m_other: Vec<bool> = (0..n_actions)
            .map(|a| mask_bool[a] && !self.jmove_mask[a])
            .collect();
        let any_jm = m_jm.iter().any(|&b| b);
        let gate = self.linear_slice_vec(
            &fwd.ro,
            1,
            self.d_model,
            "jmove_gate.weight",
            Some("jmove_gate.bias"),
        )?[0];
        let gate_l = if any_jm { gate } else { -1e9 };

        // lp_top over [other logits, gate]
        let mut top_logits = fwd.logits.clone();
        for a in 0..n_actions {
            if !m_other[a] {
                top_logits[a] = -1e9;
            }
        }
        let mut top_allowed = m_other.clone();
        top_allowed.push(true);
        top_logits.push(gate_l);
        let lp_top = log_softmax_masked(&top_logits, &top_allowed);
        let lp_sub = log_softmax_masked(&fwd.logits, &m_jm);

        let mut combined = vec![-1e9f32; n_actions];
        for a in 0..n_actions {
            let v = if self.jmove_mask[a] {
                lp_top[n_actions] + lp_sub[a]
            } else {
                lp_top[a]
            };
            if mask_bool[a] {
                combined[a] = v;
            }
        }
        let mut action = 0usize;
        let mut best = f32::NEG_INFINITY;
        for (a, &score) in combined.iter().enumerate() {
            if score > best {
                best = score;
                action = a;
            }
        }
        let action_logprob = combined[action];
        let action_prob = action_logprob.exp();

        // Card picks for selection verbs.
        let vi = self.sel_vmap[action];
        let mut picks = vec![-1i32; 5];
        if vi >= 0 {
            let v = vi as usize;
            let lo = input.specs[v * 3] as i64;
            let hi = input.specs[v * 3 + 1] as i64;
            let elig = input.specs[v * 3 + 2] as i64;
            if hi >= 0 {
                let tgt = self.sel_ht[v];
                picks = self.pick_cards(
                    &fwd.hand_h,
                    &fwd.sel_h,
                    &fwd.joker_h,
                    &fwd.hand_info,
                    v,
                    lo,
                    hi,
                    elig,
                    tgt,
                    &input.hctx,
                )?;
            }
        }

        Ok(PolicyOutput {
            action,
            picks,
            value: fwd.value,
            action_logprob,
            action_prob,
            logits: fwd.logits,
        })
    }

    fn forward(&self, x: &[f32]) -> Result<ForwardOutput> {
        let d = self.d_model;
        let obs = &x[..x.len() - N_SEL];
        let sel = &x[x.len() - N_SEL..];
        let sc = |i: usize| -> f32 { obs[self.scalars_off + i] };
        let sym = |v: f32| symlog(v);

        // --- glob MLP ---
        let mut glob_in = Vec::with_capacity(self.n_glob_in);
        for i in 0..48 {
            glob_in.push(sym(sc(i)));
        }
        for i in 0..60 {
            glob_in.push(sym(obs[self.hand_levels_off + i]));
        }
        for i in 0..10 {
            glob_in.push(sym(obs[self.counts_off + i]));
        }
        for &v in sel {
            glob_in.push(sym(v));
        }
        debug_assert_eq!(glob_in.len(), self.n_glob_in);
        let g0 = Tensor::from_slice(&glob_in, (1, self.n_glob_in), &self.device).map_err(inf)?;
        let h0 = self.linear(&g0, "glob.0.weight", Some("glob.0.bias"))?;
        // glob_ctx(round_ctx) = ZeroLinear(round_ctx)
        let rc = Tensor::from_slice(
            &obs[self.round_ctx_off..self.round_ctx_off + self.n_ctx],
            (1, self.n_ctx),
            &self.device,
        )
        .map_err(inf)?;
        let ctx = self.linear(&rc, "glob_ctx.weight", None)?;
        let h0 = h0.broadcast_add(&ctx).map_err(inf)?;
        let h1 = h0.gelu_erf().map_err(inf)?;
        let glob = self.linear(&h1, "glob.2.weight", Some("glob.2.bias"))?;
        let glob_v = glob
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;

        // --- blind embedding ---
        let emb = &self.embs;
        let mut blind_v = vec![0.0f32; d];
        let add_emb = |dst: &mut [f32], table: &[f32], idx: i64, rows: usize| {
            let r = emb.row(table, idx, rows);
            for k in 0..d {
                dst[k] += r[k];
            }
        };
        let trunc = |v: f32| -> i64 { v as i64 };
        add_emb(
            &mut blind_v,
            &emb.blind,
            trunc(sc(17)).clamp(0, N_BLIND),
            32,
        );
        add_emb(&mut blind_v, &emb.boss, trunc(sc(27)).clamp(0, N_BLIND), 32);
        let bt0 = trunc(obs[self.blind_tags_off]);
        let bt1 = trunc(obs[self.blind_tags_off + 1]);
        let bt2 = trunc(obs[self.blind_tags_off + 2]);
        add_emb(&mut blind_v, &emb.tag, bt0.clamp(0, N_TAG), 26);
        add_emb(&mut blind_v, &emb.tag, bt1.clamp(0, N_TAG), 26);
        add_emb(&mut blind_v, &emb.boss, bt2.clamp(0, N_BLIND), 32);
        add_emb(&mut blind_v, &emb.deck_emb, trunc(sc(38)).clamp(0, 19), 20);
        add_emb(&mut blind_v, &emb.stake_emb, trunc(sc(37)).clamp(0, 9), 10);

        // --- deck histogram embedding ---
        let deck_start = self.deck_off;
        let mut deck_hist = vec![0.0f32; self.n_deck_hist];
        let mut special = [false; 120];
        for i in 0..120 {
            let row =
                &obs[deck_start + i * N_CARD_FEATURES..deck_start + (i + 1) * N_CARD_FEATURES];
            let present = row[0] > 0.0;
            let ids: Vec<i64> = row.iter().map(|&v| v as i64).collect();
            let is_special = present && (ids[1] != self.c_base || ids[4] > 0 || ids[5] > 0);
            special[i] = is_special;
            if present && !is_special {
                let k0 = ids[2].clamp(0, 15) * 6 + ids[3].clamp(0, 5);
                let k1 = ids[1].clamp(0, N_CENTER) + 96;
                let k2 = ids[4].clamp(0, 5) + 96 + N_CENTER + 1;
                let k3 = ids[5].clamp(0, 5) + 96 + N_CENTER + 1 + 6;
                deck_hist[k0 as usize] += 1.0;
                deck_hist[k1 as usize] += 1.0;
                deck_hist[k2 as usize] += 1.0;
                deck_hist[k3 as usize] += 1.0;
                deck_hist[409] += 1.0;
                deck_hist[410] += sym(row[16]);
            }
        }
        for v in deck_hist.iter_mut() {
            *v /= 13.0;
        }
        let deck_in =
            Tensor::from_slice(&deck_hist, (1, self.n_deck_hist), &self.device).map_err(inf)?;
        let d0 = self.linear(&deck_in, "deck.0.weight", Some("deck.0.bias"))?;
        let d1 = d0.gelu_erf().map_err(inf)?;
        let deck_out = self.linear(&d1, "deck.2.weight", Some("deck.2.bias"))?;
        let deck_v = deck_out
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;

        // --- keep / order ---
        let hand_cards = &obs[self.hand_off..self.hand_off + 78 * N_CARD_FEATURES];
        let tags = &obs[self.tags_off..self.tags_off + 12 * 2];
        let deck_cards = &obs[self.deck_off..self.deck_off + 120 * N_CARD_FEATURES];
        let mut keep = vec![true; 4 + 78 + 12 + 120];
        for i in 0..78 {
            keep[4 + i] = hand_cards[i * N_CARD_FEATURES] > 0.0;
        }
        let mut tg = [0i64; 12];
        for i in 0..12 {
            tg[i] = tags[i * 2] as i64;
            keep[82 + i] = tg[i] > 0;
        }
        keep[94..94 + 120].copy_from_slice(&special);
        let order: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
        let l = order.len();
        let mut orig_to_seq = vec![0usize; keep.len()];
        for (seq, &orig) in order.iter().enumerate() {
            orig_to_seq[orig] = seq;
        }

        // --- tokens ---
        let mut seq: Vec<Vec<f32>> = Vec::with_capacity(l);
        seq.push(emb.readout[..d].to_vec());
        seq.push(glob_v);
        seq.push(blind_v);
        seq.push(deck_v);

        let mut num_inputs: Vec<f32> = Vec::new();
        let mut num_token_idx: Vec<usize> = Vec::new();

        let card_token = |seq: &mut Vec<Vec<f32>>,
                          row: &[f32],
                          ids: &[i64],
                          gi: i64,
                          si: i64,
                          num_inputs: &mut Vec<f32>,
                          num_idx: &mut Vec<usize>| {
            let mut tok = vec![0.0f32; d];
            let cid = ids[1].clamp(0, N_CENTER);
            add_to(&mut tok, emb.row(&emb.center, cid, 301));
            add_to(&mut tok, emb.row(&emb.rank, ids[2].clamp(0, 15), 16));
            add_to(&mut tok, emb.row(&emb.suit, ids[3].clamp(0, 5), 6));
            add_to(&mut tok, emb.row(&emb.edition, ids[4].clamp(0, 5), 6));
            add_to(&mut tok, emb.row(&emb.seal, ids[5].clamp(0, 5), 6));
            add_to(&mut tok, emb.row(&emb.group, gi, 11));
            add_to(&mut tok, emb.row(&emb.slot, si, 24));
            let h_id = if cid == self.todo_feature {
                ids[18] - 1
            } else {
                self.card_hand[cid as usize]
            };
            if h_id >= 0 {
                add_to(&mut tok, emb.row(&emb.hand_emb, h_id.clamp(0, 12), 13));
            }
            let idx = seq.len();
            seq.push(tok);
            num_idx.push(idx);
            for v in &row[6..39] {
                num_inputs.push(symlog(*v));
            }
        };

        for &orig in order.iter().skip(4) {
            let sub = orig - 4;
            if sub < 78 {
                let row = &hand_cards[sub * N_CARD_FEATURES..(sub + 1) * N_CARD_FEATURES];
                let ids: Vec<i64> = row.iter().map(|&v| v as i64).collect();
                card_token(
                    &mut seq,
                    row,
                    &ids,
                    self.card_gi[sub],
                    self.card_si[sub],
                    &mut num_inputs,
                    &mut num_token_idx,
                );
            } else if sub < 90 {
                let t_idx = sub - 78;
                let tag_id = tg[t_idx].clamp(0, N_TAG);
                let mut tok = vec![0.0f32; d];
                add_to(&mut tok, emb.row(&emb.tag, tag_id, 26));
                add_to(&mut tok, emb.row(&emb.group, 8, 11));
                seq.push(tok);
            } else {
                let di = sub - 90;
                let row = &deck_cards[di * N_CARD_FEATURES..(di + 1) * N_CARD_FEATURES];
                let ids: Vec<i64> = row.iter().map(|&v| v as i64).collect();
                let mut tok = vec![0.0f32; d];
                let cid = ids[1].clamp(0, N_CENTER);
                add_to(&mut tok, emb.row(&emb.center, cid, 301));
                add_to(&mut tok, emb.row(&emb.rank, ids[2].clamp(0, 15), 16));
                add_to(&mut tok, emb.row(&emb.suit, ids[3].clamp(0, 5), 6));
                add_to(&mut tok, emb.row(&emb.edition, ids[4].clamp(0, 5), 6));
                add_to(&mut tok, emb.row(&emb.seal, ids[5].clamp(0, 5), 6));
                add_to(&mut tok, emb.row(&emb.group, 9, 11));
                // card_si[clamp(c_idx, max=77)] with c_idx = 78 + di -> 77 -> slot 7
                add_to(&mut tok, emb.row(&emb.slot, self.card_si[77], 24));
                let h_id = if cid == self.todo_feature {
                    ids[18] - 1
                } else {
                    self.card_hand[cid as usize]
                };
                if h_id >= 0 {
                    add_to(&mut tok, emb.row(&emb.hand_emb, h_id.clamp(0, 12), 13));
                }
                let idx = seq.len();
                seq.push(tok);
                num_token_idx.push(idx);
                for v in &row[6..39] {
                    num_inputs.push(symlog(*v));
                }
            }
        }
        if !num_inputs.is_empty() {
            let rows = num_inputs.len() / 33;
            let num_out =
                self.linear_slice_vec(&num_inputs, rows, 33, "num.weight", Some("num.bias"))?;
            for (k, &idx) in num_token_idx.iter().enumerate() {
                add_slice(&mut seq[idx], &num_out[k * d..(k + 1) * d]);
            }
        }
        if seq.len() != l {
            return Err(Error::Inference(format!(
                "token construction produced {} tokens, expected {l}",
                seq.len()
            )));
        }

        // Flatten to Tensor (L, d).
        let mut flat = Vec::with_capacity(l * d);
        for t in &seq {
            flat.extend_from_slice(t);
        }
        let mut h = Tensor::from_vec(flat, (l, d), &self.device).map_err(inf)?;

        // --- transformer layers ---
        for meta in &self.layers {
            let norm1 = self.layer_norm(&h, &meta.norm1)?;
            let qkv = self.linear(&norm1, &meta.in_proj_weight, Some(&meta.in_proj_bias))?;
            let qkv_v = qkv
                .flatten_all()
                .map_err(inf)?
                .to_vec1::<f32>()
                .map_err(inf)?;
            let attn = self.attend(&qkv_v, l)?;
            let attn_t = Tensor::from_vec(attn, (l, d), &self.device).map_err(inf)?;
            let attn_out = self.linear(
                &attn_t,
                &format!("{}.weight", meta.out_proj),
                Some(&format!("{}.bias", meta.out_proj)),
            )?;
            h = h.add(&attn_out).map_err(inf)?;

            let norm2 = self.layer_norm(&h, &meta.norm2)?;
            let l1 = self.linear(
                &norm2,
                &format!("{}.weight", meta.linear1),
                Some(&format!("{}.bias", meta.linear1)),
            )?;
            let act = l1.relu().map_err(inf)?;
            let l2 = self.linear(
                &act,
                &format!("{}.weight", meta.linear2),
                Some(&format!("{}.bias", meta.linear2)),
            )?;
            h = h.add(&l2).map_err(inf)?;
        }
        h = self.layer_norm(&h, "norm")?;
        let h_vec = h
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let ro = h_vec[..d].to_vec();

        // --- action logits ---
        let verb_logits =
            self.linear_slice_vec(&h_vec, l, d, "verb_head.weight", Some("verb_head.bias"))?;
        let glob_logits =
            self.linear_slice_vec(&ro, 1, d, "glob_head.weight", Some("glob_head.bias"))?;
        let mut logits = vec![0.0f32; self.action_names.len()];
        for a in 0..logits.len() {
            let v = self.action_verb[a];
            if v >= 0 && self.action_is_card[a] {
                let tok_seq = orig_to_seq[self.action_tok_orig[a]];
                logits[a] = verb_logits[tok_seq * 11 + v as usize];
            } else {
                logits[a] = glob_logits[self.action_glob_idx[a] as usize];
            }
        }

        // --- value head ---
        let ro_t = Tensor::from_slice(&ro, (1, d), &self.device).map_err(inf)?;
        let v0 = self.linear(&ro_t, "v.0.weight", Some("v.0.bias"))?;
        let v1 = v0.gelu_erf().map_err(inf)?;
        let v2 = self.linear(&v1, "v.2.weight", Some("v.2.bias"))?;
        let v_vec = v2
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let value = if let Some(centers) = &self.value_centers {
            if centers.len() != v_vec.len() {
                return Err(Error::Inference(format!(
                    "value head produced {} logits, expected {} bins",
                    v_vec.len(),
                    centers.len()
                )));
            }
            let max = v_vec
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            let mut sum = 0.0f32;
            let mut weighted = 0.0f32;
            for (&logit, &center) in v_vec.iter().zip(centers) {
                let e = (logit - max).exp();
                sum += e;
                weighted += e * center;
            }
            weighted / sum
        } else {
            v_vec[0]
        };

        // --- extra outputs for the card picker ---
        let row_of = |orig: usize| -> &[f32] {
            let s = orig_to_seq[orig];
            &h_vec[s * d..(s + 1) * d]
        };
        let mut hand_h = Vec::with_capacity(MAX_HAND * d);
        for i in 0..MAX_HAND {
            hand_h.extend_from_slice(row_of(self.tok_off["hand"] + i));
        }
        let mut joker_h = Vec::with_capacity(20 * d);
        for i in 0..20 {
            joker_h.extend_from_slice(row_of(self.tok_off["jokers"] + i));
        }
        let mut sel_h = Vec::with_capacity(self.sel_vtok.len() * d);
        for &orig in &self.sel_vtok {
            sel_h.extend_from_slice(row_of(orig));
        }

        // hand_info: hand rows cols 1..3 truncated to i64; joker mods.
        let mut hf = [[0i64; 3]; MAX_HAND];
        for i in 0..MAX_HAND {
            let row = &obs[self.hand_off + i * N_CARD_FEATURES..];
            hf[i] = [row[1] as i64, row[2] as i64, row[3] as i64];
        }
        let jokers_off = group("jokers").map(|g| g.offset).unwrap_or(0);
        let mut mods = [false; 3];
        for i in 0..20 {
            let cid = obs[jokers_off + i * N_CARD_FEATURES + 1] as i64;
            for (m, &mc) in self.mod_centers.iter().enumerate() {
                if cid == mc {
                    mods[m] = true;
                }
            }
        }
        let hand_info = HandInfo { hf, mods };

        Ok(ForwardOutput {
            logits,
            value,
            ro,
            hand_h,
            sel_h,
            joker_h,
            hand_info,
        })
    }

    fn attend(&self, qkv: &[f32], l: usize) -> Result<Vec<f32>> {
        let d = self.d_model;
        let h = self.n_heads;
        let dh = self.d_head;
        let scale = (dh as f32).powf(-0.5);
        let mut out = vec![0.0f32; l * d];
        let mut scores = vec![0.0f32; l];
        for head in 0..h {
            let q_off = head * dh;
            let k_off = d + head * dh;
            let v_off = 2 * d + head * dh;
            for i in 0..l {
                let qbase = i * 3 * d;
                let mut max_s = f32::NEG_INFINITY;
                for (j, score) in scores.iter_mut().enumerate().take(l) {
                    let kbase = j * 3 * d;
                    let mut dot = 0.0f32;
                    for c in 0..dh {
                        dot += qkv[qbase + q_off + c] * qkv[kbase + k_off + c];
                    }
                    let s = dot * scale;
                    *score = s;
                    if s > max_s {
                        max_s = s;
                    }
                }
                let mut sum = 0.0f32;
                for s in scores.iter_mut() {
                    *s = (*s - max_s).exp();
                    sum += *s;
                }
                for s in scores.iter_mut() {
                    *s /= sum;
                }
                let obase = i * d + head * dh;
                for (j, &p) in scores.iter().enumerate().take(l) {
                    if p == 0.0 {
                        continue;
                    }
                    let vbase = j * 3 * d + v_off;
                    for c in 0..dh {
                        out[obase + c] += p * qkv[vbase + c];
                    }
                }
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_cards(
        &self,
        hand_h: &[f32],
        sel_h: &[f32],
        joker_h: &[f32],
        hand_info: &HandInfo,
        verb: usize,
        lo: i64,
        hi: i64,
        elig: i64,
        target: i64,
        hctx: &[i32],
    ) -> Result<Vec<i32>> {
        let d = self.d_model;
        let active = hi >= 0;
        let vh = &sel_h[verb * d..(verb + 1) * d];

        // q0 = sel_q(cat([vh, sel_verb(verb)]))
        let mut q_in = Vec::with_capacity(2 * d);
        q_in.extend_from_slice(vh);
        q_in.extend_from_slice(&self.embs.sel_verb[verb * d..(verb + 1) * d]);
        let q_h = self.linear_slice_vec(&q_in, 1, 2 * d, "sel_q.0.weight", Some("sel_q.0.bias"))?;
        let q_gelu = Tensor::from_slice(&q_h, (1, d), &self.device)
            .map_err(inf)?
            .gelu_erf()
            .map_err(inf)?;
        let q0 = self.linear(&q_gelu, "sel_q.2.weight", Some("sel_q.2.bias"))?;
        let mut q0 = q0
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;

        let mut tgt_emb_idx = -1i64;
        if (0..12).contains(&target) {
            tgt_emb_idx = target;
        }
        if tgt_emb_idx >= 0 {
            add_slice(&mut q0, self.embs.row(&self.embs.hand_emb, tgt_emb_idx, 13));
        }

        let is_joker = verb == self.sel_verb_reorder_jokers;
        // items_h: 24 x d
        let mut items_h = vec![0.0f32; MAX_HAND * d];
        if is_joker {
            items_h[..20 * d].copy_from_slice(&joker_h[..20 * d]);
        } else {
            items_h.copy_from_slice(hand_h);
        }
        let keys =
            self.linear_slice_vec(&items_h, MAX_HAND, d, "sel_k.weight", Some("sel_k.bias"))?;

        let mut ok = [false; MAX_HAND];
        for (i, cell) in ok.iter_mut().enumerate() {
            *cell = ((elig >> i) & 1) != 0;
        }
        let use_he = self.sel_he[verb];
        let scale = (d as f32).powf(-0.5);

        let prep = hand_select::prep_hand_info(
            &hand_info.hf,
            hand_info.mods,
            self.wild_center,
            self.stone_center,
        );
        let masker = HandMasker::new(hctx, target);
        let masker_active = masker.is_active();

        let mut chosen = [false; MAX_HAND];
        let mut count: i64 = 0;
        let mut cond = vec![0.0f32; d];
        let mut done = !active;
        let mut outs = vec![-1i32; 5];

        for (k, out_slot) in outs.iter_mut().enumerate() {
            let mut q = q0.clone();
            let cond_out =
                self.linear_slice_vec(&cond, 1, d, "sel_cond.weight", Some("sel_cond.bias"))?;
            add_slice(&mut q, &cond_out);
            if k == 0 {
                if use_he {
                    let he = self.embs.row(&self.embs.hand_emb, 12, 13);
                    add_slice(&mut q, he);
                }
            } else if use_he {
                let h_id = hand_select::eval_hand(&chosen, &prep) as i64;
                let he = self.embs.row(&self.embs.hand_emb, h_id, 13);
                add_slice(&mut q, he);
            }
            // lg[0..24] = keys * q, lg[24] = q . sel_stop
            let mut lg = vec![0.0f32; MAX_HAND + 1];
            for s in 0..MAX_HAND {
                let mut dot = 0.0f32;
                for c in 0..d {
                    dot += keys[s * d + c] * q[c];
                }
                lg[s] = dot * scale;
            }
            let mut stop_dot = 0.0f32;
            for c in 0..d {
                stop_dot += q[c] * self.embs.sel_stop[c];
            }
            lg[MAX_HAND] = stop_dot * scale;

            let mut allow = [false; MAX_HAND + 1];
            for s in 0..MAX_HAND {
                allow[s] = ok[s] && !chosen[s] && count < hi;
            }
            allow[MAX_HAND] = count >= lo;
            if masker_active {
                let (card_ok, stop_ok) = masker.card_stop(&chosen);
                allow[..MAX_HAND].copy_from_slice(&card_ok);
                allow[MAX_HAND] = stop_ok;
            }
            if done || !allow[..MAX_HAND].iter().any(|&b| b) {
                allow[MAX_HAND] = true;
            }
            let logp = log_softmax_masked(&lg, &allow);
            let mut c = 0usize;
            let mut best = f32::NEG_INFINITY;
            for (s, &lp) in logp.iter().enumerate() {
                if lp > best {
                    best = lp;
                    c = s;
                }
            }
            let live = !done;
            let is_card = live && c < MAX_HAND;
            *out_slot = if is_card { c as i32 } else { -1 };
            if k < 4 {
                if is_card {
                    chosen[c] = true;
                    count += 1;
                    add_slice(&mut cond, &items_h[c * d..(c + 1) * d]);
                } else if c == MAX_HAND {
                    done = true;
                }
            }
        }
        Ok(outs)
    }
}

struct HandInfo {
    hf: [[i64; 3]; MAX_HAND],
    mods: [bool; 3],
}

struct ForwardOutput {
    logits: Vec<f32>,
    value: f32,
    ro: Vec<f32>,
    hand_h: Vec<f32>,
    sel_h: Vec<f32>,
    joker_h: Vec<f32>,
    hand_info: HandInfo,
}

fn add_to(dst: &mut [f32], src: &[f32]) {
    for (a, b) in dst.iter_mut().zip(src) {
        *a += *b;
    }
}
fn add_slice(dst: &mut [f32], src: &[f32]) {
    for (a, b) in dst.iter_mut().zip(src) {
        *a += *b;
    }
}

#[allow(dead_code)]
fn _unused(_: &PolicyInput) {}

// Keep clippy aware that some upstream state fields are part of the ported spec.
#[allow(dead_code)]
fn _upstream_constants() -> (usize, usize, i32) {
    (OBS_GROUPS.len(), N_SEL, HCTX_FORCED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_config() -> ModelConfig {
        ModelConfig {
            arch: "policy".into(),
            d_model: 16,
            layers: 1,
            heads: 2,
            deck_emb: true,
            value_bins: 0,
            value_range: Some(vec![-2.0, 78.0]),
        }
    }

    fn base_config() -> ModelConfig {
        ModelConfig {
            arch: "policy".into(),
            d_model: 384,
            layers: 8,
            heads: 12,
            deck_emb: true,
            value_bins: 0,
            value_range: Some(vec![-2.0, 78.0]),
        }
    }

    fn tiny_shapes(cfg: &ModelConfig, schema: ActionSchema) -> HashMap<String, Vec<usize>> {
        // 131 of the actions choose a card, the others are global.
        let (n_glob, n_verbs) = (schema.n_actions() - 131, schema.n_sel_verbs());
        expected_tensor_shapes(cfg, 162, 411, n_glob, 79, n_verbs).unwrap()
    }

    fn tiny_tensors(cfg: &ModelConfig, schema: ActionSchema) -> Vec<u8> {
        let shapes = tiny_shapes(cfg, schema);
        let mut raw: Vec<(String, Vec<u8>)> = shapes
            .into_iter()
            .map(|(name, shape)| {
                let n: usize = shape.iter().product();
                let mut bytes = Vec::with_capacity(n * 4);
                for i in 0..n {
                    let v = (((i % 17) as f32) - 8.0) * 0.01;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                (name, bytes)
            })
            .collect();
        raw.sort_by(|a, b| a.0.cmp(&b.0));
        let shapes = tiny_shapes(cfg, schema);
        let views: Vec<(String, safetensors::tensor::TensorView<'_>)> = raw
            .iter()
            .map(|(name, bytes)| {
                let shape = shapes.get(name).unwrap().clone();
                (
                    name.clone(),
                    safetensors::tensor::TensorView::new(safetensors::Dtype::F32, shape, bytes)
                        .unwrap(),
                )
            })
            .collect();
        safetensors::serialize(views, None).unwrap()
    }

    #[test]
    fn rejects_invalid_configs_fail_closed() {
        let mut cfg = base_config();
        cfg.d_model = 385;
        let err = Policy::from_parts(cfg, ActionSchema::V1, &[])
            .err()
            .expect("config must be rejected")
            .to_string();
        assert!(err.contains("not divisible by heads"), "{err}");

        let mut cfg = base_config();
        cfg.d_model = 0;
        let err = Policy::from_parts(cfg, ActionSchema::V1, &[])
            .err()
            .expect("config must be rejected")
            .to_string();
        assert!(err.contains("invalid policy config"), "{err}");

        let mut cfg = base_config();
        cfg.deck_emb = false;
        let err = Policy::from_parts(cfg, ActionSchema::V1, &[])
            .err()
            .expect("config must be rejected")
            .to_string();
        assert!(err.contains("deck_emb=false"), "{err}");

        let mut cfg = base_config();
        cfg.value_bins = 3;
        cfg.value_range = None;
        let err = Policy::from_parts(cfg, ActionSchema::V1, &[])
            .err()
            .expect("config must be rejected")
            .to_string();
        assert!(err.contains("value_range"), "{err}");

        let mut cfg = base_config();
        cfg.value_bins = -1;
        let err = Policy::from_parts(cfg, ActionSchema::V1, &[])
            .err()
            .expect("config must be rejected")
            .to_string();
        assert!(err.contains("value_bins"), "{err}");
    }

    #[test]
    fn loads_and_runs_tiny_hl_gauss_value_head() {
        let mut cfg = tiny_config();
        cfg.value_bins = 4;
        cfg.value_range = Some(vec![-2.0, 78.0]);
        let bytes = tiny_tensors(&cfg, ActionSchema::V1);
        let policy = Policy::from_parts(cfg, ActionSchema::V1, &bytes)
            .expect("tiny HL-Gauss model loads");
        let input = blank_input(ActionSchema::V1);
        let out = policy.predict(&input).expect("HL-Gauss model predicts");
        assert_eq!(out.action, sim::balatro::ACT_SELECT_BLIND);
        assert!(out.value.is_finite());
        assert!((-2.0..=78.0).contains(&out.value));
    }

    fn fixture_input(row: &serde_json::Value) -> PolicyInput {
        use base64::Engine as _;
        let f32_vec = |b64: &str| -> Vec<f32> {
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .expect("base64")
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        };
        PolicyInput {
            obs: f32_vec(row["obs"].as_str().unwrap()),
            sel: f32_vec(row["sel"].as_str().unwrap()),
            mask: row["mask"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u8)
                .collect(),
            specs: row["specs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            hctx: row["hctx"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            reorder_may_matter: false,
        }
    }

    fn blank_input(schema: ActionSchema) -> PolicyInput {
        let mut mask = vec![0u8; schema.n_actions()];
        mask[sim::balatro::ACT_SELECT_BLIND] = 1;
        PolicyInput {
            obs: vec![0.0; sim::balatro::OBS_SIZE],
            sel: vec![0.0; sim::balatro::SEL_F],
            mask,
            specs: [0, -1, 0].repeat(schema.n_sel_verbs()),
            hctx: vec![0; sim::balatro::HS_CTX],
            reorder_may_matter: false,
        }
    }

    #[test]
    fn loads_and_runs_tiny_config_driven_model_of_every_action_schema() {
        let cfg = tiny_config();
        for schema in ActionSchema::ALL {
            let bytes = tiny_tensors(&cfg, schema);
            let policy = Policy::from_parts(cfg.clone(), schema, &bytes).expect("tiny model loads");
            assert_eq!(policy.config().d_model, 16);
            assert_eq!(policy.config().layers, 1);
            assert_eq!(policy.config().heads, 2);
            assert_eq!(policy.schema(), schema);
            assert_eq!(policy.action_names().len(), schema.n_actions());

            let out = policy
                .predict(&blank_input(schema))
                .expect("tiny model predicts");
            assert_eq!(out.action, sim::balatro::ACT_SELECT_BLIND);
            assert_eq!(out.logits.len(), schema.n_actions());
            assert!(out.value.is_finite());
            assert!(out.action_prob > 0.0 && out.action_prob <= 1.0);

            for other in ActionSchema::ALL.into_iter().filter(|&o| o != schema) {
                let err = policy.predict(&blank_input(other)).unwrap_err().to_string();
                assert!(err.contains("action schema"), "{err}");
                let err = Policy::from_parts(cfg.clone(), other, &bytes)
                    .err()
                    .expect("weights of another action schema must fail")
                    .to_string();
                assert!(err.contains("has shape"), "{err}");
            }
        }
    }

    #[test]
    fn hand_reorder_matches_torch_reference() {
        // First hands where REORDER_HAND is legal. Reference: the torch Policy
        // of action schema v2 with the weights of `tiny_tensors`, once with the
        // full mask and once with REORDER_HAND as the only legal action.
        let cfg = tiny_config();
        let bytes = tiny_tensors(&cfg, ActionSchema::V2);
        let policy = Policy::from_parts(cfg, ActionSchema::V2, &bytes).expect("tiny model loads");
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/data/parity/policy-v1/obs-v1/actions-v2/tiny_reference.jsonl"),
        )
        .expect("read the reference");
        let mut reordered = 0;
        for line in text.lines() {
            let row: serde_json::Value = serde_json::from_str(line).expect("fixture json");
            let input = fixture_input(&row);
            assert_eq!(input.schema().unwrap(), ActionSchema::V2);
            let out = policy.predict(&input).expect("tiny model predicts");
            assert_eq!(out.action as u64, row["ref_action"].as_u64().unwrap());
            assert_eq!(serde_json::json!(out.picks_clean()), row["ref_picks"]);
            let value = row["ref_value"].as_f64().unwrap() as f32;
            assert!((out.value - value).abs() < 1e-3, "value {}", out.value);
            reordered += usize::from(out.action == sim::balatro::ACT_REORDER_HAND);
        }
        assert!(reordered >= 4, "only {reordered} hand reorders");
    }

    #[test]
    fn tiny_config_matches_torch_reference() {
        // Reference generated by the upstream AnteZero torch Policy with the
        // same d=16/layers=1/heads=2 config and deterministic weight formula on
        // the first row of the committed v1 golden fixture.
        let cfg = tiny_config();
        let bytes = tiny_tensors(&cfg, ActionSchema::V1);
        let policy = Policy::from_parts(cfg, ActionSchema::V1, &bytes).expect("tiny model loads");
        let line = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl"),
        )
        .expect("read golden fixture")
        .lines()
        .next()
        .expect("first fixture row")
        .to_string();
        let row: serde_json::Value = serde_json::from_str(&line).expect("fixture json");
        let input = fixture_input(&row);
        let out = policy.predict(&input).expect("tiny model predicts");
        assert_eq!(out.action, 3);
        assert_eq!(out.picks_clean(), Vec::<i32>::new());
        assert!(
            (out.value - (-0.068_358_62)).abs() < 1e-3,
            "value {}",
            out.value
        );
    }

    #[test]
    fn rejects_tiny_model_with_wrong_tensor_shape() {
        let cfg = tiny_config();
        let shapes = tiny_shapes(&cfg, ActionSchema::V1);
        let mut raw: Vec<(String, Vec<u8>)> = shapes
            .iter()
            .map(|(name, shape)| {
                let mut shape = shape.clone();
                if name == "v.2.weight" {
                    shape = vec![1, 15];
                }
                let n: usize = shape.iter().product();
                (name.clone(), vec![0u8; n * 4])
            })
            .collect();
        raw.sort_by(|a, b| a.0.cmp(&b.0));
        let views: Vec<(String, safetensors::tensor::TensorView<'_>)> = raw
            .iter()
            .map(|(name, bytes)| {
                let mut shape = shapes.get(name).unwrap().clone();
                if name == "v.2.weight" {
                    shape = vec![1, 15];
                }
                (
                    name.clone(),
                    safetensors::tensor::TensorView::new(safetensors::Dtype::F32, shape, bytes)
                        .unwrap(),
                )
            })
            .collect();
        let bytes = safetensors::serialize(views, None).unwrap();
        let err = Policy::from_parts(cfg, ActionSchema::V1, &bytes)
            .err()
            .expect("wrong shape must fail")
            .to_string();
        assert!(err.contains("tensor v.2.weight"), "{err}");
        assert!(err.contains("expected"), "{err}");
    }
}
