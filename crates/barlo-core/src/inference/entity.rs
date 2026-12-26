//! Entity-token policy family (AnteZero v0.2.0-compatible architecture).
//!
//! This module is model-family code, not model-specific code: the architecture
//! is selected by the manifest contract (`arch = entity-policy`, obs/action/env
//! schemas) and all dimensions/heads/layers/observation options come from the
//! model config. The same code runs any checkpoint exported under the same
//! contract family.
//!
//! Reference: upstream AnteZero `agent/src/antezero_agent/model.py` at v0.2.0
//! (MIT, commit 426c6ba49ebedb106caec86c920c8f729513422c).

use std::collections::HashMap;
use std::path::Path;

use candle_core::{Device, Tensor};
use serde::{Deserialize, Serialize};

use sim::card::HandSort;
use sim::obs::{
    self, GLOB_FLOAT, GLOB_INT, GLOB_VOCAB, MAX_HAND, MAX_OPS, MAX_TOKENS, OP_FLOAT, OP_ORDER_GAIN,
    ObsBuf, Op, OpKind, OpOptions, TOK_FLOAT, TOK_INT, TOK_VOCAB,
};
use sim::{Action, Game};

use super::decoder::{Card, FriendlyAction, OrderSlot, StateSummary};
use crate::autoplay::PlayAction;
use crate::compat::ModelManifest;
use crate::{Error, Result};

const N_CENTERS: usize = 335;
const FX_COLS: usize = 105;
const MAX_CARDS: usize = 5;
const MAX_DEST: usize = 32;

fn emb_row(table: &[f32], idx: i32, rows: usize, d: usize) -> &[f32] {
    let i = idx.clamp(0, rows as i32 - 1) as usize;
    &table[i * d..(i + 1) * d]
}

fn inf<E: std::fmt::Display>(e: E) -> Error {
    Error::Inference(e.to_string())
}

fn default_entity_arch() -> String {
    "entity-policy".into()
}

fn default_true() -> bool {
    true
}

fn default_ff_mult() -> usize {
    4
}

fn default_max_rearranges() -> u8 {
    obs::MAX_REARRANGES
}

fn default_play_candidates() -> usize {
    8
}

fn default_null_sorts() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntityConfig {
    #[serde(default = "default_entity_arch")]
    pub arch: String,
    pub d_model: usize,
    pub layers: usize,
    pub heads: usize,
    #[serde(default = "default_ff_mult")]
    pub ff_mult: usize,
    #[serde(default)]
    pub dropout: f32,
    #[serde(default = "default_play_candidates")]
    pub play_candidates: usize,
    #[serde(default)]
    pub allow_skip: bool,
    #[serde(default)]
    pub deck_tokens: bool,
    #[serde(default = "default_true")]
    pub build_previews: bool,
    #[serde(default = "default_true")]
    pub order_gain: bool,
    #[serde(default = "default_null_sorts")]
    pub null_sorts: bool,
    #[serde(default = "default_max_rearranges")]
    pub max_rearranges: u8,
}

/// One decision's exact entity observation and legal factored ops.
#[derive(Clone)]
pub struct EntityInput {
    pub tok_i: Vec<i32>,
    pub tok_f: Vec<f32>,
    pub glob_i: Vec<i32>,
    pub glob_f: Vec<f32>,
    pub ops: Vec<Op>,
    pub n_tokens: usize,
    pub n_hand: usize,
    pub game: Game,
}

impl EntityInput {
    pub fn from_dump(dump: &serde_json::Value, cfg: &EntityConfig) -> Result<Self> {
        let mut game = Game::from_dump(dump)?;
        if let Some(n) = dump
            .get("az")
            .and_then(|az| az.get("rearranges"))
            .and_then(|v| v.as_u64())
        {
            game.flow.rearranges = n.min(u64::from(u8::MAX)) as u8;
        }
        game.update_derived();
        let mut buf = ObsBuf::new();
        let layout = {
            let mut om = buf.as_mut();
            if cfg.build_previews {
                obs::encode_opts(&game, &mut om, cfg.deck_tokens)
            } else {
                obs::encode_with(&game, &mut om, cfg.deck_tokens, None)
            }
        };
        let mut ops: Vec<Op> = Vec::new();
        obs::ops(
            &game,
            &layout,
            OpOptions {
                candidates: cfg.play_candidates.min(obs::MAX_CANDIDATES),
                allow_skip: cfg.allow_skip,
                null_sorts: cfg.null_sorts,
                max_rearranges: cfg.max_rearranges,
            },
            &mut ops,
        );
        if cfg.order_gain {
            obs::order_gain(&game, &mut ops);
        }
        let n_tokens = layout.n_tokens.min(MAX_TOKENS);
        let n_hand = layout.hand.min(MAX_HAND);
        let input = Self {
            tok_i: buf.tok_i,
            tok_f: buf.tok_f,
            glob_i: buf.glob_i,
            glob_f: buf.glob_f,
            ops,
            n_tokens,
            n_hand,
            game,
        };
        input.validate()?;
        Ok(input)
    }

    pub fn validate(&self) -> Result<()> {
        if self.tok_i.len() != MAX_TOKENS * TOK_INT {
            return Err(Error::Inference(format!(
                "entity tok_i has {} entries, expected {}",
                self.tok_i.len(),
                MAX_TOKENS * TOK_INT
            )));
        }
        if self.tok_f.len() != MAX_TOKENS * TOK_FLOAT {
            return Err(Error::Inference(format!(
                "entity tok_f has {} entries, expected {}",
                self.tok_f.len(),
                MAX_TOKENS * TOK_FLOAT
            )));
        }
        if self.glob_i.len() != GLOB_INT {
            return Err(Error::Inference(format!(
                "entity glob_i has {} entries, expected {GLOB_INT}",
                self.glob_i.len()
            )));
        }
        if self.glob_f.len() != GLOB_FLOAT {
            return Err(Error::Inference(format!(
                "entity glob_f has {} entries, expected {GLOB_FLOAT}",
                self.glob_f.len()
            )));
        }
        if self.n_tokens > MAX_TOKENS {
            return Err(Error::Inference(format!(
                "entity n_tokens {} exceeds {MAX_TOKENS}",
                self.n_tokens
            )));
        }
        if self.n_hand > MAX_HAND {
            return Err(Error::Inference(format!(
                "entity n_hand {} exceeds {MAX_HAND}",
                self.n_hand
            )));
        }
        if self.ops.is_empty() || self.ops.len() > MAX_OPS {
            return Err(Error::Inference(format!(
                "entity has {} legal ops (expected 1..={MAX_OPS})",
                self.ops.len()
            )));
        }
        if self
            .tok_f
            .iter()
            .chain(self.glob_f.iter())
            .chain(self.ops.iter().flat_map(|o| o.feats.iter()))
            .any(|v| !v.is_finite())
        {
            return Err(Error::Inference(
                "entity observation contains a non-finite value".into(),
            ));
        }
        Ok(())
    }
}

pub struct EntityPolicy {
    cfg: EntityConfig,
    device: Device,
    weights: HashMap<String, Tensor>,
    tok_emb: Vec<Vec<f32>>,
    glob_emb: Vec<Vec<f32>>,
    fx: Vec<f32>,
    op_feat_gain_col: Vec<f32>,
    layers: usize,
    heads: usize,
    d_model: usize,
}

#[derive(Clone, Debug)]
pub struct EntityOutput {
    pub action: usize,
    pub cards: Vec<i32>,
    pub dest: Option<u8>,
    pub value: f32,
    pub action_logprob: f32,
    pub action_prob: f32,
    pub logits: Vec<f32>,
}

impl EntityOutput {
    pub fn picks_clean(&self) -> Vec<i32> {
        self.cards.iter().copied().filter(|&p| p >= 0).collect()
    }
}

fn expected_shapes(cfg: &EntityConfig) -> Result<HashMap<String, Vec<usize>>> {
    let d = cfg.d_model;
    if d == 0 || cfg.layers == 0 || cfg.heads == 0 || cfg.ff_mult == 0 {
        return Err(Error::Inference(
            "invalid entity policy config: dimensions must be positive".into(),
        ));
    }
    if !d.is_multiple_of(cfg.heads) {
        return Err(Error::Inference(format!(
            "invalid entity policy config: d_model={d} is not divisible by heads={}",
            cfg.heads
        )));
    }
    let ff = d
        .checked_mul(cfg.ff_mult)
        .ok_or_else(|| Error::Inference("entity ff_mult overflows".into()))?;
    let mut out = HashMap::new();
    let mut put = |name: String, shape: Vec<usize>| {
        out.insert(name, shape);
    };
    for (i, v) in TOK_VOCAB.iter().enumerate() {
        put(format!("tok_emb.{i}.weight"), vec![*v as usize, d]);
    }
    put("tok_lin.weight".into(), vec![d, TOK_FLOAT]);
    put("tok_lin.bias".into(), vec![d]);
    for (i, v) in GLOB_VOCAB.iter().enumerate() {
        put(format!("glob_emb.{i}.weight"), vec![*v as usize, d]);
    }
    put("glob_lin.weight".into(), vec![d, GLOB_FLOAT]);
    put("glob_lin.bias".into(), vec![d]);
    put("in_norm.weight".into(), vec![d]);
    put("in_norm.bias".into(), vec![d]);
    for i in 0..cfg.layers {
        let p = format!("encoder.layers.{i}");
        for (s, shape) in [
            ("self_attn.in_proj_weight", vec![3 * d, d]),
            ("self_attn.in_proj_bias", vec![3 * d]),
            ("self_attn.out_proj.weight", vec![d, d]),
            ("self_attn.out_proj.bias", vec![d]),
            ("linear1.weight", vec![ff, d]),
            ("linear1.bias", vec![ff]),
            ("linear2.weight", vec![d, ff]),
            ("linear2.bias", vec![d]),
            ("norm1.weight", vec![d]),
            ("norm1.bias", vec![d]),
            ("norm2.weight", vec![d]),
            ("norm2.bias", vec![d]),
        ] {
            put(format!("{p}.{s}"), shape);
        }
    }
    put("out_norm.weight".into(), vec![d]);
    put("out_norm.bias".into(), vec![d]);
    put("op_kind.weight".into(), vec![OpKind::COUNT as usize, d]);
    put("op_tgt.weight".into(), vec![d, d]);
    put("op_tgt.bias".into(), vec![d]);
    put("op_feat.weight".into(), vec![d, 5 + OP_FLOAT]);
    put("op_feat.bias".into(), vec![d]);
    put("op_cards.weight".into(), vec![d, d]);
    put("op_cards.bias".into(), vec![d]);
    put("op_score.0.weight".into(), vec![d, 2 * d]);
    put("op_score.0.bias".into(), vec![d]);
    put("op_score.2.weight".into(), vec![1, d]);
    put("op_score.2.bias".into(), vec![1]);
    put("ptr_q0.0.weight".into(), vec![d, 3 * d]);
    put("ptr_q0.0.bias".into(), vec![d]);
    put("ptr_q0.2.weight".into(), vec![d, d]);
    put("ptr_q0.2.bias".into(), vec![d]);
    put("ptr_k.weight".into(), vec![d, d]);
    put("ptr_k.bias".into(), vec![d]);
    put("ptr_upd.weight".into(), vec![d, d]);
    put("ptr_upd.bias".into(), vec![d]);
    put("ptr_norm.weight".into(), vec![d]);
    put("ptr_norm.bias".into(), vec![d]);
    put("ptr_stop.weight".into(), vec![1, d]);
    put("ptr_stop.bias".into(), vec![1]);
    put("dst_q.0.weight".into(), vec![d, 3 * d]);
    put("dst_q.0.bias".into(), vec![d]);
    put("dst_q.2.weight".into(), vec![d, d]);
    put("dst_q.2.bias".into(), vec![d]);
    put("dst_k.weight".into(), vec![d, d]);
    put("dst_k.bias".into(), vec![d]);
    put("dst_pos.weight".into(), vec![MAX_DEST, d]);
    put("value.0.weight".into(), vec![d, d]);
    put("value.0.bias".into(), vec![d]);
    put("value.2.weight".into(), vec![1, d]);
    put("value.2.bias".into(), vec![1]);
    put("fx".into(), vec![N_CENTERS, FX_COLS]);
    put("fx_lin.weight".into(), vec![d, FX_COLS]);
    Ok(out)
}

impl EntityPolicy {
    pub fn load(dir: &Path) -> Result<Self> {
        let model_json = std::fs::read(dir.join("model.json"))?;
        let manifest = ModelManifest::parse_bytes(&model_json)?;
        let cfg: EntityConfig = serde_json::from_value(manifest.config.clone())
            .map_err(|e| Error::Inference(format!("invalid entity model config: {e}")))?;
        let bytes = std::fs::read(dir.join("model.safetensors"))?;
        manifest.validate_safetensors(&bytes)?;
        Self::from_parts(cfg, &manifest, &bytes)
    }

    fn from_parts(cfg: EntityConfig, manifest: &ModelManifest, bytes: &[u8]) -> Result<Self> {
        let expected = expected_shapes(&cfg)?;
        for (name, shape) in &expected {
            let Some(spec) = manifest.tensors.get(name) else {
                return Err(Error::Inference(format!(
                    "model manifest is missing tensor `{name}` for entity-policy"
                )));
            };
            if &spec.shape != shape {
                return Err(Error::Inference(format!(
                    "tensor `{name}` shape {:?} does not match entity config expected {shape:?}",
                    spec.shape
                )));
            }
        }
        for name in manifest.tensors.keys() {
            if !expected.contains_key(name) {
                return Err(Error::Inference(format!(
                    "unexpected tensor `{name}` for entity-policy model"
                )));
            }
        }
        let st = safetensors::SafeTensors::deserialize(bytes)
            .map_err(|e| Error::Inference(format!("safetensors: {e}")))?;
        let device = Device::Cpu;
        let mut weights = HashMap::new();
        for (name, view) in st.tensors() {
            if view.dtype() != safetensors::Dtype::F32 {
                return Err(Error::Inference(format!(
                    "tensor `{name}` has unsupported dtype {:?}",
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
            let tensor = Tensor::from_vec(data, view.shape().to_vec(), &device).map_err(inf)?;
            weights.insert(name.to_string(), tensor);
        }
        let take = |name: &str| -> Result<Vec<f32>> {
            weights
                .get(name)
                .ok_or_else(|| Error::Inference(format!("missing tensor `{name}`")))?
                .flatten_all()
                .map_err(inf)?
                .to_vec1::<f32>()
                .map_err(inf)
        };
        let mut tok_emb = Vec::new();
        for (i, v) in TOK_VOCAB.iter().enumerate() {
            tok_emb.push(take(&format!("tok_emb.{i}.weight"))?);
            debug_assert_eq!(tok_emb[i].len(), *v as usize * cfg.d_model);
        }
        let mut glob_emb = Vec::new();
        for (i, v) in GLOB_VOCAB.iter().enumerate() {
            glob_emb.push(take(&format!("glob_emb.{i}.weight"))?);
            debug_assert_eq!(glob_emb[i].len(), *v as usize * cfg.d_model);
        }
        let fx = take("fx")?;
        let d = cfg.d_model;
        let op_feat_w = take("op_feat.weight")?;
        let gain_col = (0..d)
            .map(|r| op_feat_w[r * (5 + OP_FLOAT) + 5 + OP_ORDER_GAIN])
            .collect();
        Ok(Self {
            layers: cfg.layers,
            heads: cfg.heads,
            d_model: d,
            cfg,
            device,
            weights,
            tok_emb,
            glob_emb,
            fx,
            op_feat_gain_col: gain_col,
        })
    }

    pub fn config(&self) -> &EntityConfig {
        &self.cfg
    }

    fn tensor(&self, name: &str) -> Result<&Tensor> {
        self.weights
            .get(name)
            .ok_or_else(|| Error::Inference(format!("missing tensor `{name}`")))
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

    fn linear_vec(
        &self,
        input: &[f32],
        rows: usize,
        cols: usize,
        weight: &str,
        bias: Option<&str>,
    ) -> Result<Vec<f32>> {
        let t = Tensor::from_slice(input, (rows, cols), &self.device).map_err(inf)?;
        self.linear(&t, weight, bias)?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)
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

    fn layer_norm_vec(&self, x: &[f32], rows: usize, name: &str) -> Result<Vec<f32>> {
        let d = self.d_model;
        let t = Tensor::from_slice(x, (rows, d), &self.device).map_err(inf)?;
        self.layer_norm(&t, name)?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)
    }

    fn mlp(&self, input: &[f32], in_dim: usize, p: &str) -> Result<Vec<f32>> {
        let d = self.d_model;
        let h = self.linear_vec(
            input,
            1,
            in_dim,
            &format!("{p}.0.weight"),
            Some(&format!("{p}.0.bias")),
        )?;
        let act = Tensor::from_slice(&h, (1, d), &self.device)
            .map_err(inf)?
            .gelu_erf()
            .map_err(inf)?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        self.linear_vec(
            &act,
            1,
            d,
            &format!("{p}.2.weight"),
            Some(&format!("{p}.2.bias")),
        )
    }

    fn attend(&self, qkv: &[f32], l: usize, pad: &[bool]) -> Vec<f32> {
        let d = self.d_model;
        let h = self.heads;
        let dh = d / h;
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
                let mut any = false;
                for j in 0..l {
                    let s = if pad[j] {
                        f32::NEG_INFINITY
                    } else {
                        any = true;
                        let kbase = j * 3 * d;
                        let mut dot = 0.0f32;
                        for c in 0..dh {
                            dot += qkv[qbase + q_off + c] * qkv[kbase + k_off + c];
                        }
                        dot * scale
                    };
                    scores[j] = s;
                    if s > max_s {
                        max_s = s;
                    }
                }
                if !any {
                    continue;
                }
                let mut sum = 0.0f32;
                for s in scores.iter_mut() {
                    if s.is_finite() {
                        *s = (*s - max_s).exp();
                        sum += *s;
                    } else {
                        *s = 0.0;
                    }
                }
                if sum == 0.0 {
                    continue;
                }
                for s in scores.iter_mut() {
                    *s /= sum;
                }
                let obase = i * d + head * dh;
                for (j, &p) in scores.iter().enumerate() {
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
        out
    }

    /// Run the entity policy forward pass and greedy factored action decode.
    pub fn predict(&self, input: &EntityInput) -> Result<EntityOutput> {
        self.predict_masked(input, None)
    }

    /// Like [`Self::predict`], optionally excluding ops (for safe reorder
    /// suppression when the model would repeat a no-op action).
    pub fn predict_masked(
        &self,
        input: &EntityInput,
        blocked: Option<&[bool]>,
    ) -> Result<EntityOutput> {
        input.validate()?;
        let d = self.d_model;
        let t = input.n_tokens.max(MAX_HAND).max(1);

        // --- token embeddings ---
        let mut tf = vec![0.0f32; t * TOK_FLOAT];
        let mut fx_in = vec![0.0f32; t * FX_COLS];
        let mut tok_ids = vec![0i32; t * TOK_INT];
        for i in 0..t {
            let ti = &input.tok_i[i * TOK_INT..(i + 1) * TOK_INT];
            tok_ids[i * TOK_INT..(i + 1) * TOK_INT].copy_from_slice(ti);
            tf[i * TOK_FLOAT..(i + 1) * TOK_FLOAT]
                .copy_from_slice(&input.tok_f[i * TOK_FLOAT..(i + 1) * TOK_FLOAT]);
            let c = ti[1].clamp(0, N_CENTERS as i32 - 1) as usize;
            fx_in[i * FX_COLS..(i + 1) * FX_COLS]
                .copy_from_slice(&self.fx[c * FX_COLS..(c + 1) * FX_COLS]);
        }
        let mut tok = self.linear_vec(&tf, t, TOK_FLOAT, "tok_lin.weight", Some("tok_lin.bias"))?;
        let fx_out = {
            let t_fx = Tensor::from_slice(&fx_in, (t, FX_COLS), &self.device).map_err(inf)?;
            let w = self.tensor("fx_lin.weight")?;
            t_fx.matmul(&w.t().map_err(inf)?)
                .map_err(inf)?
                .flatten_all()
                .map_err(inf)?
                .to_vec1::<f32>()
                .map_err(inf)?
        };
        for (a, b) in tok.iter_mut().zip(fx_out.iter()) {
            *a += *b;
        }
        for i in 0..t {
            for k in 0..TOK_INT {
                let id = tok_ids[i * TOK_INT + k];
                let rows = TOK_VOCAB[k] as usize;
                let e = emb_row(&self.tok_emb[k], id, rows, d);
                for c in 0..d {
                    tok[i * d + c] += e[c];
                }
            }
        }

        // --- global / CLS token ---
        let gf: Vec<f32> = input
            .glob_f
            .iter()
            .map(|v| if *v == 0.0 { 0.0 } else { *v })
            .collect();
        let mut g =
            self.linear_vec(&gf, 1, GLOB_FLOAT, "glob_lin.weight", Some("glob_lin.bias"))?;
        for k in 0..GLOB_INT {
            let id = input.glob_i[k];
            let rows = GLOB_VOCAB[k] as usize;
            let e = emb_row(&self.glob_emb[k], id, rows, d);
            for c in 0..d {
                g[c] += e[c];
            }
        }

        // Sequence: [CLS, tokens...], padded tokens have zero input and are
        // masked as attention keys.
        let l = t + 1;
        let mut seq = vec![0.0f32; l * d];
        seq[..d].copy_from_slice(&g);
        seq[d..].copy_from_slice(&tok);
        let mut pad = vec![false; l];
        for (i, p) in pad.iter_mut().enumerate().skip(1) {
            *p = i > input.n_tokens;
        }
        let h0 = self.layer_norm_vec(&seq, l, "in_norm")?;
        let mut h = Tensor::from_slice(&h0, (l, d), &self.device).map_err(inf)?;
        for i in 0..self.layers {
            let p = format!("encoder.layers.{i}");
            let n1 = self.layer_norm(&h, &format!("{p}.norm1"))?;
            let qkv = self.linear(
                &n1,
                &format!("{p}.self_attn.in_proj_weight"),
                Some(&format!("{p}.self_attn.in_proj_bias")),
            )?;
            let qkv_v = qkv
                .flatten_all()
                .map_err(inf)?
                .to_vec1::<f32>()
                .map_err(inf)?;
            let attn = self.attend(&qkv_v, l, &pad);
            let attn_t = Tensor::from_vec(attn, (l, d), &self.device).map_err(inf)?;
            let out = self.linear(
                &attn_t,
                &format!("{p}.self_attn.out_proj.weight"),
                Some(&format!("{p}.self_attn.out_proj.bias")),
            )?;
            h = h.add(&out).map_err(inf)?;
            let n2 = self.layer_norm(&h, &format!("{p}.norm2"))?;
            let l1 = self.linear(
                &n2,
                &format!("{p}.linear1.weight"),
                Some(&format!("{p}.linear1.bias")),
            )?;
            let act = l1.gelu_erf().map_err(inf)?;
            let l2 = self.linear(
                &act,
                &format!("{p}.linear2.weight"),
                Some(&format!("{p}.linear2.bias")),
            )?;
            h = h.add(&l2).map_err(inf)?;
        }
        let h = self.layer_norm(&h, "out_norm")?;
        let hv = h
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let cls = &hv[..d];
        let token_row = |idx: usize| -> &[f32] {
            let i = idx.min(t.saturating_sub(1));
            &hv[(i + 1) * d..(i + 2) * d]
        };
        let mut hand_h = vec![0.0f32; MAX_HAND * d];
        for j in 0..MAX_HAND {
            if j < t {
                hand_h[j * d..(j + 1) * d].copy_from_slice(token_row(j));
            }
        }

        // --- op embeddings and logits ---
        let n_ops = input.ops.len();
        let mut op_e = vec![0.0f32; n_ops * d];
        let op_bits: Vec<(u32, u32)> = input
            .ops
            .iter()
            .map(|o| {
                let ints = o.ints();
                (ints[4] as u32, ints[5] as u32)
            })
            .collect();
        let mut op_feat_in = vec![0.0f32; n_ops * (5 + OP_FLOAT)];
        let mut op_tgt_h = vec![0.0f32; n_ops * d];
        let op_kind_table = self
            .tensor("op_kind.weight")?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let op_tgt_bias = self
            .tensor("op_tgt.bias")?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let op_cards_bias = self
            .tensor("op_cards.bias")?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let op_feat_bias = self
            .tensor("op_feat.bias")?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        for (i, op) in input.ops.iter().enumerate() {
            let ints = op.ints();
            let kind = ints[0].clamp(0, OpKind::COUNT - 1) as usize;
            let tgt = ints[1];
            if tgt >= 0 {
                let th = token_row(tgt as usize);
                op_tgt_h[i * d..(i + 1) * d].copy_from_slice(th);
            }
            let (allowed, required) = op_bits[i];
            let feats = [
                ints[2] as f32 / 5.0,
                ints[3] as f32 / 5.0,
                ints[6] as f32 / 10.0,
                allowed.count_ones() as f32 / 10.0,
                required.count_ones() as f32,
            ];
            let fi = i * (5 + OP_FLOAT);
            op_feat_in[fi..fi + 5].copy_from_slice(&feats);
            op_feat_in[fi + 5..fi + 5 + OP_FLOAT].copy_from_slice(&op.feats);
            let mut req_sum = vec![0.0f32; d];
            let mut req_n = 0usize;
            for j in 0..MAX_HAND {
                if (required >> j) & 1 != 0 {
                    req_n += 1;
                    for c in 0..d {
                        req_sum[c] += hand_h[j * d + c];
                    }
                }
            }
            let inv = 1.0 / (req_n.max(1) as f32);
            for v in &mut req_sum {
                *v *= inv;
            }
            let op_tgt_out =
                self.linear_vec(&op_tgt_h[i * d..(i + 1) * d], 1, d, "op_tgt.weight", None)?;
            let op_cards_out = self.linear_vec(&req_sum, 1, d, "op_cards.weight", None)?;
            let start = i * d;
            for c in 0..d {
                op_e[start + c] = op_kind_table[kind * d + c]
                    + op_tgt_out[c]
                    + op_tgt_bias[c]
                    + op_cards_out[c]
                    + op_cards_bias[c];
            }
        }
        let op_feat_out =
            self.linear_vec(&op_feat_in, n_ops, 5 + OP_FLOAT, "op_feat.weight", None)?;
        for i in 0..n_ops {
            for c in 0..d {
                op_e[i * d + c] += op_feat_out[i * d + c] + op_feat_bias[c];
            }
        }
        let mut op_score_in = vec![0.0f32; n_ops * 2 * d];
        for i in 0..n_ops {
            op_score_in[i * 2 * d..i * 2 * d + d].copy_from_slice(&op_e[i * d..(i + 1) * d]);
            op_score_in[i * 2 * d + d..(i + 1) * 2 * d].copy_from_slice(cls);
        }
        let h0s = self.linear_vec(
            &op_score_in,
            n_ops,
            2 * d,
            "op_score.0.weight",
            Some("op_score.0.bias"),
        )?;
        let act = Tensor::from_slice(&h0s, (n_ops, d), &self.device)
            .map_err(inf)?
            .gelu_erf()
            .map_err(inf)?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let mut logits =
            self.linear_vec(&act, n_ops, d, "op_score.2.weight", Some("op_score.2.bias"))?;
        // Select greedy op among unblocked legal ops.
        let mut op = 0usize;
        let mut best = f32::NEG_INFINITY;
        let mut found = false;
        for (i, &v) in logits.iter().enumerate() {
            if blocked.and_then(|b| b.get(i)).copied().unwrap_or(false) {
                continue;
            }
            if v > best {
                best = v;
                op = i;
                found = true;
            }
        }
        if !found {
            return Err(Error::Inference(
                "entity model has no unblocked legal op".into(),
            ));
        }
        let max_logit = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let sum_exp: f32 = logits.iter().map(|&v| (v - max_logit).exp()).sum();
        let action_prob = ((logits[op] - max_logit).exp()) / sum_exp.max(f32::MIN_POSITIVE);
        let action_logprob = action_prob.max(f32::MIN_POSITIVE).ln();

        // --- card pointer ---
        let op_row = &input.ops[op];
        let op_ints = op_row.ints();
        let (cmin, cmax) = (op_ints[2].max(0) as usize, op_ints[3].max(0) as usize);
        let allowed = op_ints[4] as u32;
        let required = op_ints[5] as u32;
        let mut picks: Vec<i32> = Vec::new();
        if cmax > 0 {
            let hand_valid: Vec<bool> = (0..MAX_HAND).map(|j| j < input.n_hand).collect();
            let mut cand: Vec<bool> = (0..MAX_HAND)
                .map(|j| ((allowed >> j) & 1 != 0) && ((required >> j) & 1 == 0) && hand_valid[j])
                .collect();
            let mut req_sum = vec![0.0f32; d];
            for j in 0..MAX_HAND {
                if (required >> j) & 1 != 0 {
                    for c in 0..d {
                        req_sum[c] += hand_h[j * d + c];
                    }
                }
            }
            let mut q_in = Vec::with_capacity(3 * d);
            q_in.extend_from_slice(cls);
            q_in.extend_from_slice(&op_e[op * d..(op + 1) * d]);
            q_in.extend_from_slice(&req_sum);
            let mut q = self.mlp(&q_in, 3 * d, "ptr_q0")?;
            let keys = self.linear_vec(&hand_h, MAX_HAND, d, "ptr_k.weight", Some("ptr_k.bias"))?;
            let mut count = required.count_ones() as usize;
            let mut last: i32 = -1;
            let mut active = true;
            let after: Vec<usize> = (0..MAX_HAND)
                .map(|j| (j + 1..MAX_HAND).filter(|&x| cand[x]).count())
                .collect();
            let _ = &mut cand;
            for _step in 0..MAX_CARDS {
                if !active {
                    break;
                }
                let can_card = count < cmax;
                let mut cmask = [false; MAX_HAND];
                for j in 0..MAX_HAND {
                    let feasible = count + 1 + after[j] >= cmin;
                    cmask[j] = cand[j] && (j as i32) > last && can_card && feasible;
                }
                let can_stop = count >= cmin;
                let decide = cmask.iter().any(|&b| b) || can_stop;
                if !decide {
                    break;
                }
                let nq = self.layer_norm_vec(&q, 1, "ptr_norm")?;
                let mut lg = [f32::NEG_INFINITY; MAX_HAND + 1];
                let scale = (d as f32).powf(-0.5);
                for j in 0..MAX_HAND {
                    if cmask[j] {
                        let mut dot = 0.0f32;
                        for c in 0..d {
                            dot += nq[c] * keys[j * d + c];
                        }
                        lg[j] = dot * scale;
                    }
                }
                if can_stop {
                    let stop =
                        self.linear_vec(&nq, 1, d, "ptr_stop.weight", Some("ptr_stop.bias"))?;
                    lg[MAX_HAND] = stop[0];
                }
                let mut idx = 0usize;
                let mut best = f32::NEG_INFINITY;
                for (j, &v) in lg.iter().enumerate() {
                    if v > best {
                        best = v;
                        idx = j;
                    }
                }
                let is_card = idx < MAX_HAND && cmask[idx];
                if is_card {
                    picks.push(idx as i32);
                    let upd = self.linear_vec(
                        &hand_h[idx * d..(idx + 1) * d],
                        1,
                        d,
                        "ptr_upd.weight",
                        Some("ptr_upd.bias"),
                    )?;
                    for c in 0..d {
                        q[c] += upd[c];
                    }
                    count += 1;
                    last = idx as i32;
                    // a card can only be selected once
                    cand[idx] = false;
                } else {
                    active = false;
                }
            }
        }

        // --- destination pointer ---
        let ndest = op_ints[6].max(0) as usize;
        let mut dest: Option<u8> = None;
        if ndest > 0 {
            let kind = op_ints[0];
            let is_hand = kind == OpKind::MoveHand.id();
            let start = if is_hand {
                0usize
            } else {
                (op_ints[1] - op_ints[7]).max(0) as usize
            };
            let frm = if is_hand {
                picks.first().copied().unwrap_or(-1).max(0) as usize
            } else {
                op_ints[7].max(0) as usize
            };
            let mut keys = vec![0.0f32; MAX_DEST * d];
            for pos in 0..MAX_DEST {
                let ti = (start + pos).min(t.saturating_sub(1));
                let src = token_row(ti);
                let k = self.linear_vec(src, 1, d, "dst_k.weight", Some("dst_k.bias"))?;
                let dpos = self
                    .tensor("dst_pos.weight")?
                    .narrow(0, pos, 1)
                    .map_err(inf)?
                    .flatten_all()
                    .map_err(inf)?
                    .to_vec1::<f32>()
                    .map_err(inf)?;
                for c in 0..d {
                    keys[pos * d + c] = k[c] + dpos[c];
                }
            }
            let src_idx = (start + frm).min(t.saturating_sub(1));
            let src = token_row(src_idx);
            let gain = op_row.feats[OP_ORDER_GAIN];
            let mut q_in = Vec::with_capacity(3 * d);
            q_in.extend_from_slice(cls);
            for c in 0..d {
                q_in.push(op_e[op * d + c] - gain * self.op_feat_gain_col[c]);
            }
            q_in.extend_from_slice(src);
            let q = self.mlp(&q_in, 3 * d, "dst_q")?;
            let scale = (d as f32).powf(-0.5);
            let mut best = f32::NEG_INFINITY;
            let mut best_i = 0usize;
            for pos in 0..MAX_DEST {
                if pos >= ndest || pos == frm {
                    continue;
                }
                let mut dot = 0.0f32;
                for c in 0..d {
                    dot += q[c] * keys[pos * d + c];
                }
                let v = dot * scale;
                if v > best {
                    best = v;
                    best_i = pos;
                }
            }
            dest = Some(best_i as u8);
        }

        // --- value head ---
        let v0 = self.linear_vec(cls, 1, d, "value.0.weight", Some("value.0.bias"))?;
        let act = Tensor::from_slice(&v0, (1, d), &self.device)
            .map_err(inf)?
            .gelu_erf()
            .map_err(inf)?
            .flatten_all()
            .map_err(inf)?
            .to_vec1::<f32>()
            .map_err(inf)?;
        let value = self.linear_vec(&act, 1, d, "value.2.weight", Some("value.2.bias"))?[0];
        // keep logits mutable for callers that inspect masking; all valid.
        let _ = &mut logits;
        Ok(EntityOutput {
            action: op,
            cards: picks,
            dest,
            value,
            action_logprob,
            action_prob,
            logits,
        })
    }
}

fn card_mask_bits(mask: u32) -> Vec<u16> {
    (0..32)
        .filter(|&i| (mask >> i) & 1 != 0)
        .map(|i| (i + 1) as u16)
        .collect()
}

/// Whether a sort action would leave the visible hand order unchanged.
pub(crate) fn sort_is_noop(input: &EntityInput, by: HandSort) -> bool {
    let cards = &input.game.areas.hand.cards;
    if cards.len() < 2 {
        return true;
    }
    cards
        .windows(2)
        .all(|pair| pair[0].nominal(by) >= pair[1].nominal(by))
}

/// Convert a simulator action into the client/mod action protocol.
pub fn play_action_from_sim(a: Action) -> PlayAction {
    match a {
        Action::SelectBlind => PlayAction::SelectBlind,
        Action::SkipBlind => PlayAction::SkipBlind,
        Action::RerollBoss => PlayAction::RerollBoss,
        Action::Play(m) => PlayAction::Play {
            cards: card_mask_bits(m.bits()),
        },
        Action::Discard(m) => PlayAction::Discard {
            cards: card_mask_bits(m.bits()),
        },
        Action::UseConsumable { index, targets } => PlayAction::UseConsumable {
            index: index as u16 + 1,
            cards: card_mask_bits(targets.bits()),
        },
        Action::SellJoker(i) => PlayAction::SellJoker {
            index: i as u16 + 1,
        },
        Action::SellConsumable(i) => PlayAction::SellConsumable {
            index: i as u16 + 1,
        },
        Action::MoveJoker { from, to } => PlayAction::MoveJoker {
            from: from as u16 + 1,
            to: to as u16 + 1,
        },
        Action::MoveHand { from, to } => PlayAction::MoveHand {
            from: from as u16 + 1,
            to: to as u16 + 1,
        },
        Action::SortHand(HandSort::Rank) => PlayAction::SortHand {
            by: crate::autoplay::HandSortBy::Rank,
        },
        Action::SortHand(HandSort::Suit) => PlayAction::SortHand {
            by: crate::autoplay::HandSortBy::Suit,
        },
        Action::BuyShopCard(i) => PlayAction::BuyShopCard {
            index: i as u16 + 1,
        },
        Action::BuyAndUse { index, targets } => PlayAction::BuyAndUse {
            index: index as u16 + 1,
            cards: card_mask_bits(targets.bits()),
        },
        Action::RedeemVoucher(i) => PlayAction::RedeemVoucher {
            index: i as u16 + 1,
        },
        Action::OpenBooster(i) => PlayAction::OpenBooster {
            index: i as u16 + 1,
        },
        Action::Reroll => PlayAction::RerollShop,
        Action::EndShop => PlayAction::EndShop,
        Action::CashOut => PlayAction::CashOut,
        Action::PickPackCard { index, targets } => PlayAction::PickPack {
            index: index as u16 + 1,
            cards: card_mask_bits(targets.bits()),
        },
        Action::SkipPack => PlayAction::SkipPack,
    }
}

fn hand_labels(summary: &StateSummary, mask: u32) -> Vec<String> {
    (0..32)
        .filter(|&i| (mask >> i) & 1 != 0)
        .filter_map(|i| summary.hand.get(i).map(|c| c.label.clone()))
        .collect()
}

fn action_label(
    op_kind: OpKind,
    index: usize,
    summary: &StateSummary,
    selected_mask: u32,
    dest: Option<u8>,
) -> String {
    let idx = index;
    let card_name = |list: &[Card], i: usize| {
        list.get(i)
            .map(|c| c.label.clone())
            .unwrap_or_else(|| "unknown card".to_string())
    };
    let cards = hand_labels(summary, selected_mask).join(" ");
    match op_kind {
        OpKind::SelectBlind => format!(
            "Select blind: {}",
            if summary.blind.is_empty() {
                "current"
            } else {
                &summary.blind
            }
        ),
        OpKind::SkipBlind => "Skip blind".into(),
        OpKind::RerollBoss => "Reroll boss".into(),
        OpKind::Play | OpKind::PlayTop => format!("Play {cards}").trim().to_string(),
        OpKind::Discard => format!("Discard {cards}").trim().to_string(),
        OpKind::Use => format!(
            "Use card: {}{}",
            card_name(&summary.consumables, idx),
            if cards.is_empty() {
                String::new()
            } else {
                format!(" on {cards}")
            }
        ),
        OpKind::SellJoker => format!("Sell joker: {}", card_name(&summary.jokers, idx)),
        OpKind::SellConsumable => format!("Sell card: {}", card_name(&summary.consumables, idx)),
        OpKind::Buy => format!("Buy shop card: {}", card_name(&summary.shop, idx)),
        OpKind::BuyAndUse => format!(
            "Buy & use: {}{}",
            card_name(&summary.shop, idx),
            if cards.is_empty() {
                String::new()
            } else {
                format!(" on {cards}")
            }
        ),
        OpKind::Redeem => format!("Redeem voucher: {}", card_name(&summary.vouchers, idx)),
        OpKind::Open => format!("Open booster: {}", card_name(&summary.boosters, idx)),
        OpKind::Reroll => "Reroll shop".into(),
        OpKind::EndShop => "Leave shop".into(),
        OpKind::CashOut => "Cash out".into(),
        OpKind::Pick => format!(
            "Pick: {}{}",
            card_name(&summary.pack, idx),
            if cards.is_empty() {
                String::new()
            } else {
                format!(" on {cards}")
            }
        ),
        OpKind::SkipPack => "Skip pack".into(),
        OpKind::MoveJoker => match (summary.jokers.get(idx), dest) {
            (Some(c), Some(to)) => {
                format!("Move joker {} to position {}", c.label, to as usize + 1)
            }
            _ => "Move joker".into(),
        },
        OpKind::SortRank => "Sort hand by rank".into(),
        OpKind::SortSuit => "Sort hand by suit".into(),
        OpKind::MoveHand => {
            if let Some(to) = dest {
                let from_label = (0..32)
                    .find(|&i| (selected_mask >> i) & 1 != 0)
                    .and_then(|i| summary.hand.get(i))
                    .map(|c| c.label.clone());
                if let Some(label) = from_label {
                    format!("Move {} to position {}", label, to as usize + 1)
                } else {
                    format!("Move hand card to position {}", to as usize + 1)
                }
            } else {
                "Move hand card".into()
            }
        }
    }
}

fn op_action_name(kind: OpKind, index: usize) -> String {
    match kind {
        OpKind::SelectBlind => "SELECT_BLIND".into(),
        OpKind::SkipBlind => "SKIP_BLIND".into(),
        OpKind::RerollBoss => "REROLL_BOSS".into(),
        OpKind::Play | OpKind::PlayTop => "PLAY".into(),
        OpKind::Discard => "DISCARD".into(),
        OpKind::Use => format!("USE_CONS_{index}"),
        OpKind::SellJoker => format!("SELL_JOKER_{index}"),
        OpKind::SellConsumable => format!("SELL_CONS_{index}"),
        OpKind::Buy => format!("BUY_{index}"),
        OpKind::BuyAndUse => format!("BUY_USE_{index}"),
        OpKind::Redeem => format!("REDEEM_{index}"),
        OpKind::Open => format!("OPEN_{index}"),
        OpKind::Reroll => "REROLL".into(),
        OpKind::EndShop => "END_SHOP".into(),
        OpKind::CashOut => "CASH_OUT".into(),
        OpKind::Pick => format!("PICK_{index}"),
        OpKind::SkipPack => "SKIP_PACK".into(),
        OpKind::MoveJoker => "MOVE_JOKER".into(),
        OpKind::SortRank => "SORT_RANK".into(),
        OpKind::SortSuit => "SORT_SUIT".into(),
        OpKind::MoveHand => "MOVE_HAND".into(),
    }
}

fn op_pick_area(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Play
        | OpKind::PlayTop
        | OpKind::Discard
        | OpKind::Use
        | OpKind::BuyAndUse
        | OpKind::Pick
        | OpKind::MoveHand => "hand",
        OpKind::MoveJoker => "jokers",
        _ => "none",
    }
}

fn op_action_type(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Play | OpKind::PlayTop => "play",
        OpKind::Discard => "discard",
        OpKind::Buy | OpKind::BuyAndUse | OpKind::Pick | OpKind::Open | OpKind::Redeem => "shop",
        _ => "other",
    }
}

pub fn decode_entity_action(
    input: &EntityInput,
    op_index: usize,
    out: &EntityOutput,
    summary: &StateSummary,
) -> Result<(FriendlyAction, PlayAction)> {
    let Some(op) = input.ops.get(op_index) else {
        return Err(Error::Inference(format!(
            "entity op index {op_index} outside {} legal ops",
            input.ops.len()
        )));
    };
    let ints = op.ints();
    let kind_id = ints[0];
    let kind = match kind_id {
        0 => OpKind::SelectBlind,
        1 => OpKind::SkipBlind,
        2 => OpKind::RerollBoss,
        3 => OpKind::Play,
        4 => OpKind::Discard,
        5 => OpKind::Use,
        6 => OpKind::SellJoker,
        7 => OpKind::SellConsumable,
        8 => OpKind::Buy,
        9 => OpKind::BuyAndUse,
        10 => OpKind::Redeem,
        11 => OpKind::Open,
        12 => OpKind::Reroll,
        13 => OpKind::EndShop,
        14 => OpKind::CashOut,
        15 => OpKind::Pick,
        16 => OpKind::SkipPack,
        17 => OpKind::MoveJoker,
        18 => OpKind::SortRank,
        19 => OpKind::SortSuit,
        20 => OpKind::MoveHand,
        21 => OpKind::PlayTop,
        _ => {
            return Err(Error::Inference(format!(
                "unknown entity op kind {kind_id}"
            )));
        }
    };
    let mut mask = sim::card::CardMask::EMPTY;
    for &p in &out.cards {
        if p < 0 || p >= MAX_HAND as i32 || p >= input.n_hand as i32 {
            return Err(Error::Inference(format!(
                "entity model picked card {p} outside hand of {}",
                input.n_hand
            )));
        }
        mask.insert(p as usize);
    }
    let dest = out.dest;
    let action = obs::decode(&input.game, op, mask, dest).ok_or_else(|| {
        Error::Inference(format!(
            "entity model selected an illegal action (op={kind:?}, index={})",
            ints[7]
        ))
    })?;
    let play = play_action_from_sim(action);
    let selected_mask = if let Some(cards) = op.cards {
        (mask & cards.allowed) | cards.required
    } else {
        mask
    }
    .bits();
    let index = ints[7].max(0) as usize;
    let action_name = op_action_name(kind, index);
    let picked = hand_labels(summary, selected_mask);
    let picks: Vec<i32> = (0..32).filter(|&i| (selected_mask >> i) & 1 != 0).collect();
    let mut order = Vec::new();
    if kind == OpKind::MoveJoker
        && let Some(to) = dest
    {
        let n = summary.jokers.len();
        if n > 1 && index < n {
            let mut perm: Vec<usize> = (0..n).collect();
            let j = perm.remove(index);
            perm.insert((to as usize).min(n - 1), j);
            order = perm
                .into_iter()
                .map(|i| OrderSlot {
                    from: i + 1,
                    label: summary
                        .jokers
                        .get(i)
                        .map(|c| c.label.clone())
                        .unwrap_or_default(),
                })
                .collect();
        }
    }
    let label = action_label(kind, index, summary, selected_mask, dest);
    Ok((
        FriendlyAction {
            action: action_name,
            picks,
            picked,
            label,
            action_type: op_action_type(kind).to_string(),
            pick_area: op_pick_area(kind).to_string(),
            order,
        },
        play,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use sim::Stake;
    use sim::data::Back;

    #[test]
    fn entity_config_shapes_cover_antzero_v020_checkpoint() {
        let cfg = EntityConfig {
            arch: "entity-policy".into(),
            d_model: 256,
            layers: 6,
            heads: 8,
            ff_mult: 4,
            dropout: 0.0,
            play_candidates: 8,
            allow_skip: false,
            deck_tokens: false,
            build_previews: true,
            order_gain: true,
            null_sorts: true,
            max_rearranges: 2,
        };
        let shapes = expected_shapes(&cfg).unwrap();
        assert_eq!(shapes.len(), 135);
        assert_eq!(shapes["fx"], vec![335, 105]);
        assert_eq!(shapes["fx_lin.weight"], vec![256, 105]);
        assert_eq!(
            shapes["encoder.layers.0.self_attn.in_proj_weight"],
            vec![768, 256]
        );
        assert_eq!(shapes["value.2.weight"], vec![1, 256]);
    }

    #[test]
    fn entity_input_honors_persisted_rearrange_count() {
        let cfg = EntityConfig {
            arch: "entity-policy".into(),
            d_model: 256,
            layers: 6,
            heads: 8,
            ff_mult: 4,
            dropout: 0.0,
            play_candidates: 8,
            allow_skip: false,
            deck_tokens: false,
            build_previews: true,
            order_gain: true,
            null_sorts: true,
            max_rearranges: 2,
        };
        let mut game = Game::new_run("REORDER1", Back::Red, Stake::White);
        game.inject(sim::inject::Inject::joker(sim::data::Joker::Joker));
        game.inject(sim::inject::Inject::joker(sim::data::Joker::GreedyJoker));
        game.step(Action::SelectBlind).unwrap();
        let mut dump = game.to_dump();
        let fresh = EntityInput::from_dump(&dump, &cfg).unwrap();
        assert!(
            fresh.ops.iter().any(|o| o.kind == OpKind::MoveJoker),
            "fresh hand should offer joker moves"
        );
        dump.as_object_mut()
            .unwrap()
            .insert("az".into(), serde_json::json!({"rearranges": 2}));
        let capped = EntityInput::from_dump(&dump, &cfg).unwrap();
        assert_eq!(capped.game.flow.rearranges, 2);
        assert!(
            !capped.ops.iter().any(|o| matches!(
                o.kind,
                OpKind::MoveJoker | OpKind::MoveHand | OpKind::SortRank | OpKind::SortSuit
            )),
            "capped rearranges should hide reorder ops"
        );
    }

    #[test]
    fn entity_input_builds_and_decodes_a_legal_action() {
        let cfg = EntityConfig {
            arch: "entity-policy".into(),
            d_model: 256,
            layers: 6,
            heads: 8,
            ff_mult: 4,
            dropout: 0.0,
            play_candidates: 8,
            allow_skip: false,
            deck_tokens: false,
            build_previews: true,
            order_gain: true,
            null_sorts: true,
            max_rearranges: 2,
        };
        let mut game = Game::new_run("ENTITY1", Back::Red, Stake::White);
        game.step(Action::SelectBlind).unwrap();
        let dump = game.to_dump();
        let input = EntityInput::from_dump(&dump, &cfg).unwrap();
        assert!(!input.ops.is_empty());
        assert!(input.n_hand > 0);
        let summary = StateSummary::control("selecting_hand", None);
        let play_i = input
            .ops
            .iter()
            .position(|o| matches!(o.kind, OpKind::Play | OpKind::PlayTop))
            .expect("play op");
        let op = &input.ops[play_i];
        let out = EntityOutput {
            action: play_i,
            cards: Vec::new(),
            dest: None,
            value: 0.0,
            action_logprob: 0.0,
            action_prob: 1.0,
            logits: vec![0.0; input.ops.len()],
        };
        let (friendly, play) = decode_entity_action(&input, play_i, &out, &summary).unwrap();
        assert_eq!(friendly.action, "PLAY");
        assert!(matches!(play, PlayAction::Play { .. }));
        let cards = match play {
            PlayAction::Play { cards } => cards,
            _ => unreachable!(),
        };
        assert!(!cards.is_empty());
        let _ = op;
        // Action conversion preserves the upstream 1-based mod payload.
        assert_eq!(
            play_action_from_sim(Action::SortHand(HandSort::Suit)),
            PlayAction::SortHand {
                by: crate::autoplay::HandSortBy::Suit
            }
        );
        assert_eq!(
            play_action_from_sim(Action::MoveHand { from: 0, to: 2 }),
            PlayAction::MoveHand { from: 1, to: 3 }
        );
        assert_eq!(
            play_action_from_sim(Action::MoveJoker { from: 1, to: 0 }),
            PlayAction::MoveJoker { from: 2, to: 1 }
        );
    }
}
