---
id: opt-emit-fill-skip
description: Opt/ultra emitted-match fill skip landed (R155 lane K); row/chain/fast long-match fills refused
status: open
priority: 2
type: task
tags: [perf, encode, matchers, opt]
created_at: 2026-12-17T19:14:55.687518795Z
updated_at: 2026-12-18T05:56:16.000000000Z
---
Current state: R155 lane K landed the opt/ultra emitted-match fill skip at `opt.rs`'s `run_once_impl`; the row/chain/fast families were refused.

R155 lane K (2026-12-17), base `803b8ef2`: `opt::run_once_impl` advances `finder.next_update` to `max(next_update, win_base + match_end - 8)` after every emitted sequence over `LONG_MATCH_EMIT_SKIP = 64`. Base fill inserts to candidate: `jsonreal.l17` 19,138,582 to 7,510,033 (-60.8%), `jsonreal.l19` 4,552,609 to 117,672 (-97.4%), `dll100.l17` 28,883,017 to 17,862,895 (-38.2%), `dll100.l19` 4,478,168 to 89,468 (-98.0%), `text.l17` 1,484,177 to 1,119,004 (-24.6%), `textreal.l17` 14,015,309 to 12,769,105 (-8.9%). Locked position-balanced A/B against base: `jsonreal.l17` -40.84%, `jsonreal.l19` -15.47%, `dll100.l17` -17.25%, `dll100.l19` -7.40%, `text.l17` -10.07%, `textreal.l17` -3.18%, `json.l17` +0.26% (bytes identical), controls flat (`dll100.l13` +0.12%, `text.l9` +0.20%, `text.l6` -0.05%, `text.l1` +0.00%). Deterministic byte deltas: `jsonreal.opt` st +52,645 B (+1.908%), mt +31,678 (+1.140%); `jsonreal.ultra` st +13,899 (+0.528%), mt +7,912 (+0.301%); `text.opt` +1,915 (+0.333%); `text.ultra` +176 (+0.031%); `textreal.opt` st +4,232 (+0.045%); `textreal.ultra` st +404 (+0.004%); `dll100.opt` +71,320 (+0.410%); `dll100.ultra` +25,137 (+0.152%); `json`, `skewed`, `random`, `zeros` identical. The 56-cell opt/ultra ratio sweep with libzstd moves the geo-mean -0.01% to -0.18%; the recorded 120-cell +4.02% scales to +4.01%; `text.opt` moves from -0.68% to -1.01% against zstd-17 (already sparser), `jsonreal.opt` from -0.25% to -2.12%, and `jsonreal.ultra` stream-st from +0.05% to -0.48% (the one parity flip, priced against its -15.5% wall). Gates: tests 675 debug / 670 release / 352 no-default / 675 paranoid, fmt clean, `mtcheck bench/corpus` ALL OK, l17/l19 bulk (6 of 14 frames) and stream (24 of 56 frames) dumps move only jsonreal/text/textreal, all changed frames decode byte-exact, off-tier l16/l18/l20-22 xor checks clean.

Record: `docs/src/dev/perf/matchers.md` 'The optimal finder's emitted-match fill skip (R155 lane K)'. Row/chain/fast interior-fill refusal and reopen: `docs/src/dev/negative/matchers.md` 'R155 lane K: the row, chain and fast-family interior fills refused for the long-match emit skip'.

Next slice: the ratio trade is the operator's call on `jsonreal.opt`/`text.opt` and the `jsonreal.ultra` parity flip; a smaller threshold class (e.g. tier-specific T) would need its own ratio sweep. The row/chain families reopen only on a covered-fill form that lowers cycles (R151's textreal.l6 full-fill ablation bounds a 384+ skip at 2.9% cycles) or a `dll100.l9` fill-ablation showing more than 2% cycles; the MT opt strip fill remains `r154-t-opt-strip-profile-flat`.

R156 lane B (2026-12-18), base `b39e9c2a`: the skip condition split probe shows the byte cost sits in the non-repcode and offset>match-length matches while the wall gain needs them: repcode-only skip recovers 46,257 B on jsonreal l17 bulk-ST (2,811,332 -> 2,765,075 B) at +55.4 percent wall (`prof enc 17 1`), and sparse interior re-insert anchors at stride 32 recover 19,550 B for +9.8 percent wall. Both refused; record in docs/src/dev/negative/matchers.md, 'R156 lane B: the opt fill depth, interior anchors and skip splits refused'.
