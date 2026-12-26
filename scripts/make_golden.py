#!/usr/bin/env python3
"""Run the upstream torch Policy on a generated input corpus.

Development-only: requires a checkout of upstream AnteZero at the pinned
commit, a Barlo `model.pt` and torch. Used to produce the golden parity
fixture; the shipped client never uses Python or torch.

    python scripts/make_golden.py --corpus corpus.jsonl --model model.pt \
        --antezero-repo ../antezero --out golden.jsonl
"""

from __future__ import annotations

import argparse
import base64
import json
import sys
import types
from pathlib import Path

import numpy as np
import torch


def make_straight_lut() -> np.ndarray:
    lut = np.zeros((4, 8192), dtype=np.uint16)
    for mode in range(4):
        need = 4 if (mode & 2) else 5
        can_skip = bool(mode & 1)
        for mask in range(8192):
            length = 0
            skipped = False
            straight = False
            for j in range(1, 15):
                slot = 14 if j == 1 else j
                if (mask >> (slot - 2)) & 1:
                    length += 1
                    skipped = False
                elif can_skip and not skipped and j != 14:
                    skipped = True
                else:
                    length = 0
                    skipped = False
                    if straight:
                        break
                if length >= need:
                    straight = True
            if straight:
                lut[mode, mask] = 0x8000
    return lut


def install_fake_antezero(antezero_repo: Path, n_actions: int) -> None:
    repo = antezero_repo.resolve()
    agent_src = repo / "agent" / "src"
    if not (agent_src / "antezero_agent" / "models" / "policy.py").is_file():
        raise SystemExit(f"not an AnteZero checkout: {repo}")

    # Stub the Rust extension module used by hand_select.straight_lut().
    sim_mod = types.ModuleType("antezero_sim")
    sim_mod.balatro_straight_lut = make_straight_lut
    sys.modules["antezero_sim"] = sim_mod

    pkg = types.ModuleType("antezero_agent")
    pkg.__path__ = [str(agent_src / "antezero_agent")]
    sys.modules["antezero_agent"] = pkg

    import importlib.util

    def load_mod(name: str, path: Path):
        spec = importlib.util.spec_from_file_location(name, path)
        mod = importlib.util.module_from_spec(spec)
        sys.modules[name] = mod
        assert spec.loader is not None
        spec.loader.exec_module(mod)
        return mod

    ids = json.loads((agent_src / "antezero_agent" / "ids.json").read_text())
    hands = ["Flush Five", "Flush House", "Five of a Kind", "Straight Flush", "Four of a Kind",
             "Full House", "Flush", "Straight", "Three of a Kind", "Two Pair", "Pair", "High Card"]
    play_hand_actions = ["PLAY_" + h.upper().replace(" ", "_") for h in hands if h != "High Card"]
    env = types.ModuleType("antezero_agent.env")
    env.IDS = ids
    env.HANDS = hands

    class Actions(list):
        pass

    J, C, S, V, B, P = 20, 10, 8, 4, 4, 8
    names = ["PLAY", "DISCARD", "SELECT_BLIND", "SKIP_BLIND", "REROLL_BOSS", "CASH_OUT", "END_SHOP", "REROLL"]
    names += [f"BUY_{i}" for i in range(S)] + [f"BUY_USE_{i}" for i in range(S)]
    names += [f"REDEEM_{i}" for i in range(V)] + [f"OPEN_{i}" for i in range(B)] + [f"PICK_{i}" for i in range(P)]
    names += ["SKIP_PACK"] + [f"SELL_JOKER_{i}" for i in range(J)] + [f"SELL_CONS_{i}" for i in range(C)]
    names += [f"USE_CONS_{i}" for i in range(C)] + [f"JOKER_RIGHT_{i}" for i in range(J - 1)]
    names += [f"JOKER_FRONT_{i}" for i in range(J)] + [f"JOKER_BACK_{i}" for i in range(J)]
    # Action schema v2 appends REORDER_HAND to the actions and the selection verbs.
    if n_actions not in (152, 153):
        raise SystemExit(f"unknown action schema with {n_actions} actions")
    v2 = ["REORDER_HAND"] if n_actions == 153 else []
    names += ["REORDER_JOKERS"] + play_hand_actions + v2
    env.ACTIONS = names
    env.PLAY_HAND_ACTIONS = play_hand_actions
    env.SEL_VERBS = (["PLAY", "DISCARD"] + [f"USE_CONS_{i}" for i in range(10)]
                     + [f"PICK_{i}" for i in range(8)] + ["REORDER_JOKERS"] + play_hand_actions + v2)
    env.N_SEL_VERBS = len(env.SEL_VERBS)
    env.SEL_FEATURES = tuple(["n_selected", "poker_hand", "level", "chips", "mult", "n_scoring",
                              "boss_disallows", "chips_needed"]
                             + [f"contains_{i}" for i in range(12)] + [f"scoring_{i}" for i in range(24)])
    sys.modules["antezero_agent.env"] = env

    speed = types.ModuleType("antezero_agent.speed")
    speed.bucket_plan = lambda *a, **k: []
    sys.modules["antezero_agent.speed"] = speed

    models_pkg = types.ModuleType("antezero_agent.models")
    models_pkg.__path__ = [str(agent_src / "antezero_agent" / "models")]
    sys.modules["antezero_agent.models"] = models_pkg

    pkg.env = env
    pkg.speed = speed
    pkg.models = models_pkg
    load_mod("antezero_agent.models.layers", agent_src / "antezero_agent" / "models" / "layers.py")
    hs = load_mod("antezero_agent.models.hand_select", agent_src / "antezero_agent" / "models" / "hand_select.py")
    models_pkg.hand_select = hs
    policy = load_mod("antezero_agent.models.policy", agent_src / "antezero_agent" / "models" / "policy.py")
    models_pkg.policy = policy
    pkg.models = models_pkg


def obs_groups():
    specs = [
        ("scalars", 1, 48), ("hand_levels", 12, 5), ("hand", 24, 39), ("jokers", 20, 39),
        ("consumables", 10, 39), ("shop", 8, 39), ("vouchers", 4, 39), ("boosters", 4, 39),
        ("pack", 8, 39), ("deck", 120, 39), ("tags", 12, 2), ("counts", 1, 10),
        ("blind_tags", 1, 3), ("stickers", 1, 150), ("hand_target", 1, 14), ("bounty", 1, 19),
        ("target", 1, 153), ("round_ctx", 1, 79),
    ]
    off = 0
    out = []
    for name, r, c in specs:
        out.append((name, off, r, c))
        off += r * c
    assert off == 8282, off
    return out


def f32(b64: str) -> np.ndarray:
    return np.frombuffer(base64.b64decode(b64), dtype="<f4").copy()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", required=True, type=Path)
    ap.add_argument("--model", required=True, type=Path)
    ap.add_argument("--antezero-repo", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--logits", action="store_true")
    args = ap.parse_args()
    rows = [json.loads(line) for line in args.corpus.read_text().splitlines() if line.strip()]
    install_fake_antezero(args.antezero_repo, len(rows[0]["mask"]))

    policy_mod = sys.modules["antezero_agent.models.policy"]
    Policy = policy_mod.Policy
    groups = obs_groups()
    ck = torch.load(args.model, map_location="cpu", weights_only=True)
    mc = ck["config"]
    model = Policy(groups, d=mc["d_model"], layers=mc["layers"], heads=mc["heads"],
                   deck_emb=mc["deck_emb"], value_bins=mc.get("value_bins", 0),
                   value_range=tuple(mc["value_range"]) if mc.get("value_bins", 0) else None)
    model.load_state_dict(ck["model"])
    model.eval()

    n = 0
    with args.out.open("w") as out_f:
        for row in rows:
            obs = f32(row["obs"])
            sel = f32(row["sel"])
            x = torch.from_numpy(np.concatenate([obs, sel])[None, :])
            mask = torch.from_numpy(np.asarray(row["mask"], dtype=np.uint8).astype(bool)[None, :])
            spec = torch.from_numpy(np.asarray(row["specs"], dtype=np.int32).reshape(-1, 3)[None, :, :]).long()
            hctx = np.asarray(row["hctx"], dtype=np.int32)[None, :]
            hctx_t = torch.from_numpy(hctx).long()
            with torch.no_grad():
                a, lp, val, pk, sp, pm = model.act(
                    x, mask, spec, hctx_t, hctx, amp=False, pick_fn=model.pick_cards, greedy=True
                )
                action = int(a[0].item())
                picks = [int(c) for c in pk[0].numpy().tolist() if int(c) >= 0]
                value = float(val[0].item())
                entry = {
                    **row,
                    "ref_action": action,
                    "ref_picks": picks,
                    "ref_value": value,
                    "ref_logprob": float(lp[0].item()),
                }
                if args.logits:
                    logits, _ = model(x)
                    logits_np = logits[0].float().numpy()
                    entry["ref_logits"] = base64.b64encode(logits_np.astype("<f4").tobytes()).decode()
            out_f.write(json.dumps(entry) + "\n")
            n += 1
            if n % 10 == 0:
                print(f"{n} states...", flush=True)
    print(f"wrote {n} golden states to {args.out}")


if __name__ == "__main__":
    main()
