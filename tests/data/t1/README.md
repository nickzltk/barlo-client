# T1 real-game regression fixtures

Small real-game dumps from the Linux/Proton T1 session (2026-12-22), plus
synthetic decoder tests in `crates/barlo-core/tests/observation.rs` and
`crates/barlo-core/src/inference/decoder.rs`.

- `shop_2_jokers.json` — shop with 2 jokers (`reorder_may_matter = false`).
- `standard_pack.json` — Standard pack after one pick (`pack_choices = 1`,
  `last_tarot_planet = c_judgement` → "Judgement").
- `standard_pack_choices2.json` — Mega Standard pack with 2 picks left.
- `hand_duo_mystic.json` — hand select with Duo + Mystic Summit
  (`reorder_may_matter = true`).
- `face_down_wheel.json` — The Wheel face-down hand card (masked as `?`).

Synthetic decoder cases cover Cerulean Bell forced cards, Death
(`copy #source → #target`), stone cards (`Stone` only), and Blueprint/Brainstorm
copy-target hints.
