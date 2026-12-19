---
id: small-payload-plain-residue
description: "Plain small-payload encode residue: level-1 fast scan and covered fill, level-3 1K entropy, and the text-64K l9 tree parse stay above parity"
status: open
priority: 2
type: task
tags: [perf, encode, small-payload]
created_at: 2026-12-19T10:41:30.589679133Z
updated_at: 2026-12-19T10:41:30.589679133Z
---
## Current state

R158 lane M landed the plain small-src head-screen early exits and the swap-row compile-time profiles. The interleaved `small` bench reads text l9 x1.397/1.268/2.097 at 1K/4K/64K against x1.772/1.591/2.273 on the base run. Level-1 json 4K/64K read x1.272/1.321 and text 1K/4K/64K read x1.540/1.473/1.669; level-3 text 1K reads x1.218 and json 1K x1.125; level-1 text 1024K reads x1.272. Perf records put level-1 cells on `start_matching_fast` plus `insert_covered_fast` (text-64K 52.3% and 24.0%, json-64K 49.9% and 22.0%), level-3 text-64K on the dfast scan (71.3%), and 1K entropy on `build_lengths_weights_into` (14-17%).

## Next slice

A byte-identical cut in the level-1 fast scan or covered fill for the 1K-64K wide class, or a small-source dfast path that clears 2% wall on the text-64K level-1 cell with controls inside 1.5%. The small-wide fast const-log reroll is refused in `docs/src/dev/negative/entropy.md`. Artifacts under `/root/programs/fork/zstdx-targets/r158-m/`.

## R158 lane M

Screen early exits cut text 1K l9 by 17.9%, 4K by 20.8% and 64K by 7.5% with byte-identical frames; 2K/8K/16K l9 read -23.0/-18.8/-9.5%. Record: `docs/src/dev/perf/encoding.md`, "Plain small-payload screens and swap-row profiles (R158 lane M)".
