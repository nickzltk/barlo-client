//! Card-pick legality masks and poker-hand helpers, ported from upstream
//! AnteZero's `models/hand_select.py` and `models/policy.py` (MIT).

use std::sync::OnceLock;

use sim::balatro::straight_lut;

pub const MAX_HAND: usize = 24;
pub const HS_ANY: i64 = 12;
pub const INF: f32 = 64.0;

struct StraightTables {
    /// Minimal rank sets of each straight mode, sorted ascending.
    mins: [Vec<u16>; 4],
}

fn tables() -> &'static StraightTables {
    static TABLES: OnceLock<StraightTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let lut = straight_lut();
        let mut mins: [Vec<u16>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for mode in 0..4 {
            for x in 0..8192usize {
                if (lut[mode][x] & 0x8000) == 0 {
                    continue;
                }
                let mut minimal = true;
                for b in 0..13 {
                    if ((x >> b) & 1) != 0 && (lut[mode][x & !(1usize << b)] & 0x8000) != 0 {
                        minimal = false;
                        break;
                    }
                }
                if minimal {
                    mins[mode].push(x as u16);
                }
            }
        }
        StraightTables { mins }
    })
}

/// Per-mode minimal straight sets with their rank bit matrices.
struct StraightMode {
    mt: Vec<u16>,
    mbits: Vec<f32>, // [m * 13 + r]
    mbt: Vec<f32>,   // [r * m_len + m]
    sizes: Vec<f32>,
}

fn mode_tables(mode: usize) -> StraightMode {
    let mt = tables().mins[mode].clone();
    let m = mt.len();
    let mut mbits = vec![0.0f32; m * 13];
    let mut mbt = vec![0.0f32; 13 * m];
    let mut sizes = vec![0.0f32; m];
    for (j, &x) in mt.iter().enumerate() {
        let mut size = 0.0f32;
        for r in 0..13 {
            if ((x >> r) & 1) != 0 {
                mbits[j * 13 + r] = 1.0;
                mbt[r * m + j] = 1.0;
                size += 1.0;
            }
        }
        sizes[j] = size;
    }
    StraightMode {
        mt,
        mbits,
        mbt,
        sizes,
    }
}

/// The exact hand legality masks for a declared-hand play at one pick step.
pub struct HandMasker {
    active: bool,
    present: [bool; MAX_HAND],
    forced: [bool; MAX_HAND],
    slot: [[usize; 9]; MAX_HAND],
    // spec
    k: f32,
    ka: f32,
    kb: f32,
    any_on: bool,
    lo: f32,
    budget: f32,
    need: f32,
    // tables from init (from the hand's cards, not the picks)
    kpen: Vec<f32>, // 5*13
    apen: Vec<f32>,
    bpen: Vec<f32>,
    spen: [f32; 4],
    anypen: f32,
    straight: StraightMode,
    mbase: Vec<f32>, // 5 * M
    fbase: Vec<f32>, // M
    fpen: [f32; 4],
    suited_present: Vec<bool>, // 4 * 13 (suits 1..4)
}

const HAND_SPEC: [(i64, bool, i64, i64); 14] = [
    (0, true, 5, 0),  // Flush Five
    (1, true, 3, 2),  // Flush House
    (0, false, 5, 0), // Five of a Kind
    (3, true, 0, 0),  // Straight Flush
    (0, false, 4, 0), // Four of a Kind
    (1, false, 3, 2), // Full House
    (2, false, 0, 0), // Flush
    (3, false, 0, 0), // Straight
    (0, false, 3, 0), // Three of a Kind
    (1, false, 2, 2), // Two Pair
    (0, false, 2, 0), // Pair
    (4, false, 0, 0), // High Card / any play
    (4, false, 0, 0), // HS_ANY
    (4, false, 0, 0), // inactive
];

fn spec_for(target: i64) -> (i64, bool, f32, f32, f32, bool, bool) {
    let active = target >= 0;
    let idx = if active { target as usize } else { 13 };
    let (f, suited, r2, r3) = HAND_SPEC[idx.min(13)];
    let k = if f == 0 {
        r2 as f32
    } else if f == 1 && r2 == 2 {
        4.0
    } else {
        0.0
    };
    let ka = if f == 1 { r2 as f32 } else { 0.0 };
    let kb = if f == 1 { r3 as f32 } else { 0.0 };
    let kind_on = f == 0 || (f == 1 && ka == 2.0);
    let any_on = f == 4;
    (f, suited, k, ka, kb, kind_on, any_on)
}

fn pen(ok: bool) -> f32 {
    if ok { 0.0 } else { INF }
}

impl HandMasker {
    /// Build per-pick state from the observation's hand context (`HS_CTX=32`
    /// ints) and the declared-hand target.
    pub fn new(hctx: &[i32], target: i64) -> Self {
        let active = target >= 0;
        let (f, suited, k, ka, kb, kind_on, any_on) = spec_for(target);
        let flags = hctx.get(25).copied().unwrap_or(0);
        let ff = flags & 1;
        let sc = (flags >> 1) & 1;
        let need = (5 - ff) as f32;
        let lo = hctx.get(28).copied().unwrap_or(0) as f32;
        let budget = hctx.get(29).copied().unwrap_or(0) as f32;

        let mut present = [false; MAX_HAND];
        let mut forced = [false; MAX_HAND];
        let mut r_idx = [13usize; MAX_HAND];
        let mut has = [false; MAX_HAND];
        let mut sb = [[false; 4]; MAX_HAND];
        let mut cards = [0i32; MAX_HAND];
        for i in 0..MAX_HAND {
            let c = hctx.get(i).copied().unwrap_or(0);
            cards[i] = c;
            present[i] = ((c >> 10) & 1) != 0;
            let rank = c & 15;
            has[i] = present[i] && rank >= 2;
            r_idx[i] = if has[i] {
                ((rank - 2) as usize).min(12)
            } else {
                13
            };
            forced[i] = ((c >> 9) & 1) != 0 && present[i];
            for (s, cell) in sb[i].iter_mut().enumerate() {
                *cell = ((c >> (4 + s)) & 1) != 0 && present[i];
            }
        }

        let mut inch = [[false; MAX_HAND]; 5];
        for i in 0..MAX_HAND {
            inch[0][i] = has[i];
            for s in 0..4 {
                inch[1 + s][i] = sb[i][s] && has[i];
            }
        }

        let mut slot = [[69usize; 9]; MAX_HAND];
        for i in 0..MAX_HAND {
            for ch in 0..5 {
                if inch[ch][i] {
                    slot[i][ch] = ch * 13 + r_idx[i].min(12);
                }
            }
            for s in 0..4 {
                if sb[i][s] {
                    slot[i][5 + s] = 65 + s;
                }
            }
        }

        let mut tot = [0.0f32; 70];
        for i in 0..MAX_HAND {
            if present[i] {
                for u in 0..9 {
                    tot[slot[i][u]] += 1.0;
                }
            }
        }
        let mut tot_ch = vec![0.0f32; 65];
        tot_ch.copy_from_slice(&tot[..65]);
        let stot = [tot[65], tot[66], tot[67], tot[68]];

        let mut chan = [false; 5];
        chan[0] = true;
        if suited {
            for c in chan.iter_mut() {
                *c = !*c;
            }
        }

        let mut kpen = vec![INF; 65];
        let mut apen = vec![INF; 65];
        let mut bpen = vec![INF; 65];
        let g_on = |ch: usize| chan[ch] && f == 1;
        for ch in 0..5 {
            for r in 0..13 {
                let val = tot_ch[ch * 13 + r];
                let idx = ch * 13 + r;
                if val >= k && chan[ch] && kind_on {
                    kpen[idx] = 0.0;
                }
                if val >= ka && g_on(ch) {
                    apen[idx] = 0.0;
                }
                if val >= kb && g_on(ch) {
                    bpen[idx] = 0.0;
                }
            }
        }
        let mut spen = [INF; 4];
        for s in 0..4 {
            if stot[s] >= need && f == 2 {
                spen[s] = 0.0;
            }
        }
        let anypen = if any_on { 0.0 } else { INF };

        let mode = (ff * 2 + sc) as usize;
        let straight = mode_tables(mode.min(3));
        let m = straight.mt.len();

        // have[ch] = bit set of ranks with tot > 0 in channel ch.
        let mut have = [0u16; 5];
        for ch in 0..5 {
            let mut bits = 0u16;
            for r in 0..13 {
                if tot_ch[ch * 13 + r] > 0.0 {
                    bits |= 1 << r;
                }
            }
            have[ch] = bits;
        }
        let mut mfeas = vec![[false; 5]; m];
        for j in 0..m {
            for ch in 0..5 {
                mfeas[j][ch] = (straight.mt[j] & !have[ch]) == 0;
            }
        }
        let flush_too = f == 3 && suited;
        let straight_only = f == 3 && !suited;
        let mut mbase = vec![INF; 5 * m];
        for ch in 0..5 {
            for j in 0..m {
                let ok = mfeas[j][ch] && chan[ch] && straight_only;
                mbase[ch * m + j] = straight.sizes[j] + pen(ok);
            }
        }
        let mut fbase = vec![INF; m];
        for j in 0..m {
            fbase[j] = straight.sizes[j] + pen(mfeas[j][0] && flush_too);
        }
        let mut fpen = [INF; 4];
        for s in 0..4 {
            if stot[s] >= need && flush_too {
                fpen[s] = 0.0;
            }
        }
        let mut suited_present = vec![false; 4 * 13];
        for s in 0..4 {
            for r in 0..13 {
                // self.suited = self.tot[:, 1:] > 0
                suited_present[s * 13 + r] = tot_ch[(1 + s) * 13 + r] > 0.0;
            }
        }

        Self {
            active,
            present,
            forced,
            slot,
            k,
            ka,
            kb,
            any_on,
            lo,
            budget,
            need,
            kpen,
            apen,
            bpen,
            spen,
            anypen,
            straight,
            mbase,
            fbase,
            fpen,
            suited_present,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// `(card_ok[24], stop_ok)` after the picks `chosen[24]`.
    pub fn card_stop(&self, chosen: &[bool; MAX_HAND]) -> ([bool; MAX_HAND], bool) {
        let mut p = [false; MAX_HAND];
        for i in 0..MAX_HAND {
            p[i] = chosen[i] || self.forced[i];
        }
        let mut cnt_all = [0.0f32; 70];
        let mut n = 0.0f32;
        for i in 0..MAX_HAND {
            if p[i] {
                n += 1.0;
                for u in 0..9 {
                    cnt_all[self.slot[i][u]] += 1.0;
                }
            }
        }
        let cnt = &cnt_all[..65];
        let lack = [
            (self.need - cnt_all[65]).max(0.0),
            (self.need - cnt_all[66]).max(0.0),
            (self.need - cnt_all[67]).max(0.0),
            (self.need - cnt_all[68]).max(0.0),
        ];
        let r1 = self.budget - n;
        let r = r1;

        // d = clamp(k - cnt, 0) + kpen
        let mut d = vec![0.0f32; 65];
        let mut use_mask = [false; 65];
        let mut cost = INF;
        for i in 0..65 {
            d[i] = (self.k - cnt[i]).max(0.0) + self.kpen[i];
            if d[i] < cost {
                cost = d[i];
            }
            use_mask[i] = d[i] <= r;
        }

        let mut da = vec![0.0f32; 65];
        let mut db = vec![0.0f32; 65];
        for i in 0..65 {
            da[i] = (self.ka - cnt[i]).max(0.0) + self.apen[i];
            db[i] = (self.kb - cnt[i]).max(0.0) + self.bpen[i];
        }

        // topk(2, largest=False) over the 13 ranks of each channel.
        let mut va = [0.0f32; 5];
        let mut ia = [0usize; 5];
        let mut vb = [0.0f32; 5];
        let mut ib = [0usize; 5];
        for ch in 0..5 {
            let base = ch * 13;
            let (v0, i0, v1, _i1) = topk2_smallest(&da[base..base + 13]);
            va[ch] = v0;
            ia[ch] = i0;
            let (w0, j0, w1, _j1) = topk2_smallest(&db[base..base + 13]);
            vb[ch] = w0;
            ib[ch] = j0;
            let _ = (v1, w1, j0);
        }
        let mut min_cost = INF;
        for ch in 0..5 {
            for rr in 0..13 {
                let oa = if rr == ia[ch] {
                    // va[1] (second smallest)
                    let base = ch * 13;
                    let (_v0, _i0, v1, _i1) = topk2_smallest(&da[base..base + 13]);
                    v1
                } else {
                    va[ch]
                };
                let ob = if rr == ib[ch] {
                    let base = ch * 13;
                    let (_w0, _j0, w1, _j1) = topk2_smallest(&db[base..base + 13]);
                    w1
                } else {
                    vb[ch]
                };
                let c = da[ch * 13 + rr] + ob;
                if c < min_cost {
                    min_cost = c;
                }
                let v1 = (da[ch * 13 + rr] - 1.0).max(0.0) + ob;
                let v2 = (db[ch * 13 + rr] - 1.0).max(0.0) + oa;
                if v1.min(v2) <= r - 1.0 {
                    use_mask[ch * 13 + rr] = true;
                }
            }
        }
        cost = cost.min(min_cost);

        // Straight cost/mask.
        let m = self.straight.mt.len();
        let mut present_rank = [false; 13];
        for rr in 0..13 {
            present_rank[rr] = cnt[rr] > 0.0;
        }
        let mut dm = vec![0.0f32; 5 * m];
        for ch in 0..5 {
            for j in 0..m {
                let mut present = 0.0f32;
                for rr in 0..13 {
                    if cnt[ch * 13 + rr] > 0.0 {
                        present += self.straight.mbt[rr * m + j];
                    }
                }
                dm[ch * m + j] = self.mbase[ch * m + j] - present;
                if dm[ch * m + j] < cost {
                    cost = dm[ch * m + j];
                }
            }
        }
        for ch in 0..5 {
            for rr in 0..13 {
                if cnt[ch * 13 + rr] != 0.0 {
                    continue;
                }
                let mut ok = false;
                for j in 0..m {
                    if dm[ch * m + j] <= r {
                        // (dm<=r) @ mbits > 0
                        if self.straight.mbits[j * 13 + rr] > 0.0 {
                            ok = true;
                            break;
                        }
                    }
                }
                if ok {
                    use_mask[ch * 13 + rr] = true;
                }
            }
        }

        let mut ds = [0.0f32; 4];
        for s in 0..4 {
            ds[s] = lack[s] + self.spen[s];
            if ds[s] < cost {
                cost = ds[s];
            }
        }
        let none_cost = if n == 0.0 { 1.0 } else { 0.0 } + self.anypen;
        if none_cost < cost {
            cost = none_cost;
        }

        // Straight flush completion cost per suit and minimal straight.
        let mut spare = vec![0.0f32; 4 * m];
        for s in 0..4 {
            for j in 0..m {
                let mut count = 0.0f32;
                for rr in 0..13 {
                    if !present_rank[rr] && self.suited_present[s * 13 + rr] {
                        count += self.straight.mbt[rr * m + j];
                    }
                }
                spare[s * m + j] = count - lack[s];
            }
        }
        let mut absent = [false; 13];
        for rr in 0..13 {
            absent[rr] = !present_rank[rr];
        }
        // fbase - ((~absent) @ mbT): count ranks of each straight already present in picks.
        let mut fbase_rem = vec![0.0f32; m];
        for j in 0..m {
            let mut present = 0.0f32;
            for rr in 0..13 {
                if !absent[rr] {
                    present += self.straight.mbt[rr * m + j];
                }
            }
            fbase_rem[j] = self.fbase[j] - present;
        }
        let mut df = vec![0.0f32; 4 * m];
        for s in 0..4 {
            for j in 0..m {
                let v = fbase_rem[j] + (-spare[s * m + j]).max(0.0) + self.fpen[s];
                df[s * m + j] = v;
                if v < cost {
                    cost = v;
                }
            }
        }
        let fits = |s: usize, j: usize| df[s * m + j] <= r;

        // ranks(sets)[s][rr] = ((sets @ mbits) > 0) & absent[rr]
        let ranks_for = |pred: &dyn Fn(usize, usize) -> bool| -> Vec<[bool; 13]> {
            let mut out = vec![[false; 13]; 4];
            for (s, row) in out.iter_mut().enumerate() {
                for rr in 0..13 {
                    if absent[rr] {
                        let mut any = false;
                        for j in 0..m {
                            if pred(s, j) && self.straight.mbits[j * 13 + rr] > 0.0 {
                                any = true;
                                break;
                            }
                        }
                        row[rr] = any;
                    }
                }
            }
            out
        };
        let r_fits = ranks_for(&|s, j| fits(s, j));
        for s in 0..4 {
            for rr in 0..13 {
                // use[:, 1:] |= ranks(fits)
                if r_fits[s][rr] {
                    use_mask[(1 + s) * 13 + rr] = true;
                }
            }
        }
        let r_spos = ranks_for(&|s, j| fits(s, j) && spare[s * m + j] > 0.0);
        let r_sneg = ranks_for(&|s, j| fits(s, j) && spare[s * m + j] <= 0.0);
        for rr in 0..13 {
            let mut ok = false;
            for s in 0..4 {
                if r_spos[s][rr] || (r_sneg[s][rr] && !self.suited_present[s * 13 + rr]) {
                    ok = true;
                    break;
                }
            }
            // use[:, 0] |= (...).any(1)
            if ok {
                use_mask[rr] = true;
            }
        }

        // us: 70 slots: 0..65 use_mask, 65..69 ds<=r1 | (fits & spare<0).any(2), 69 = false.
        let mut us = [false; 70];
        us[..65].copy_from_slice(&use_mask);
        for s in 0..4 {
            let mut any = ds[s] <= r1;
            if !any {
                for j in 0..m {
                    if fits(s, j) && spare[s * m + j] < 0.0 {
                        any = true;
                        break;
                    }
                }
            }
            us[65 + s] = any;
        }
        us[69] = false;

        let free = cost <= r1 - 1.0 || self.any_on;
        let mut card_ok = [false; MAX_HAND];
        for i in 0..MAX_HAND {
            let mut hit = false;
            for u in 0..9 {
                if us[self.slot[i][u]] {
                    hit = true;
                    break;
                }
            }
            card_ok[i] = self.present[i] && !p[i] && r1 >= 1.0 && (free || (cost <= r1 && hit));
        }
        let stop_ok = cost == 0.0 && n >= self.lo && r1 >= 0.0;
        (card_ok, stop_ok)
    }
}

fn topk2_smallest(v: &[f32]) -> (f32, usize, f32, usize) {
    let mut best = f32::INFINITY;
    let mut best_i = 0usize;
    let mut second = f32::INFINITY;
    let mut second_i = 0usize;
    for (i, &x) in v.iter().enumerate() {
        if x < best {
            second = best;
            second_i = best_i;
            best = x;
            best_i = i;
        } else if x < second {
            second = x;
            second_i = i;
        }
    }
    (best, best_i, second, second_i)
}

// ---------------------------------------------------------------------------
// Hand evaluation for the picker's `hand_emb` input
// ---------------------------------------------------------------------------

pub struct EvalPrep {
    pub r_idx: [i64; MAX_HAND],
    pub s_idx: [i64; MAX_HAND],
    pub wild: [bool; MAX_HAND],
    pub need: i64,
    pub ff_sc: usize,
}

/// Per-hand-card fields prepared for `eval_hand`: `hf` holds the three
/// observation columns (center_id, rank, suit) of the 24 hand rows; `mods`
/// are the Four Fingers / Shortcut / Smeared flags.
pub fn prep_hand_info(
    hf: &[[i64; 3]; MAX_HAND],
    mods: [bool; 3],
    wild_center: i64,
    stone_center: i64,
) -> EvalPrep {
    let ff = mods[0];
    let shortcut = mods[1];
    let smeared = mods[2];
    let mut r_idx = [0i64; MAX_HAND];
    let mut s_idx = [0i64; MAX_HAND];
    let mut wild = [false; MAX_HAND];
    for i in 0..MAX_HAND {
        let center = hf[i][0];
        let rank = hf[i][1].clamp(0, 15);
        let mut suit = hf[i][2].clamp(0, 4);
        let is_wild = center == wild_center;
        let is_stone = center == stone_center;
        wild[i] = is_wild;
        r_idx[i] = if is_stone { 0 } else { rank };
        if smeared {
            suit = if suit == 2 || suit == 4 {
                2
            } else if suit == 1 || suit == 3 {
                1
            } else {
                suit
            };
        }
        s_idx[i] = if is_stone || is_wild { 0 } else { suit };
    }
    EvalPrep {
        r_idx,
        s_idx,
        wild,
        need: if ff { 4 } else { 5 },
        ff_sc: (ff as usize) * 2 + (shortcut as usize),
    }
}

fn hand_lut_value(n_pos: usize, m1: usize, m2: usize, st: usize, fl: usize) -> usize {
    let mut h = if n_pos != 0 { 11 } else { 12 };
    let conds: [(bool, usize); 11] = [
        (m1 >= 2, 10),
        (m1 == 2 && m2 == 2, 9),
        (m1 >= 3, 8),
        (st == 1, 7),
        (fl == 1, 6),
        (m1 == 3 && m2 == 2, 5),
        (m1 >= 4, 4),
        (st == 1 && fl == 1, 3),
        (m1 == 5, 2),
        (m1 == 3 && m2 == 2 && fl == 1, 1),
        (m1 == 5 && fl == 1, 0),
    ];
    for (cond, k) in conds {
        if cond {
            h = k;
        }
    }
    h
}

/// The hand id (0 Flush Five .. 12 High Card) formed by the cards chosen so
/// far. Mirrors `Policy._eval_hand`.
pub fn eval_hand(chosen: &[bool; MAX_HAND], prep: &EvalPrep) -> usize {
    let mut cr = [0i64; 16];
    let mut cs = [0i64; 5];
    let mut any = false;
    for i in 0..MAX_HAND {
        if chosen[i] {
            any = true;
            cr[prep.r_idx[i] as usize] += 1;
            cs[prep.s_idx[i] as usize] += 1;
        }
    }
    cr[0] = 0;
    // topk(2) of cr
    let mut m1 = 0i64;
    let mut m2 = 0i64;
    for &v in &cr {
        if v > m1 {
            m2 = m1;
            m1 = v;
        } else if v > m2 {
            m2 = v;
        }
    }
    m1 = m1.min(5);
    m2 = m2.min(5);
    let wild_chosen: i64 = (0..MAX_HAND).filter(|&i| chosen[i] && prep.wild[i]).count() as i64;
    let max_suit = cs[1..5].iter().copied().max().unwrap_or(0);
    let flush = (max_suit + wild_chosen) >= prep.need;
    let mut rmask = 0usize;
    for (r, &count) in cr.iter().enumerate().take(15).skip(2) {
        if count > 0 {
            rmask |= 1usize << (r - 2);
        }
    }
    let lut = straight_lut();
    let straight = (lut[prep.ff_sc][rmask] & 0x8000) != 0;
    hand_lut_value(
        any as usize,
        m1 as usize,
        m2 as usize,
        straight as usize,
        flush as usize,
    )
}
