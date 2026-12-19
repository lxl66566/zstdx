---
id: small-payload-plain-residue
description: "Plain small-payload encode residue: level-1 fast scan and covered fill, level-3 1K entropy, and the text-64K l9 tree parse stay above parity"
status: open
priority: 2
type: task
tags: [perf, encode, small-payload]
created_at: 2026-12-19T10:41:30.589679133Z
updated_at: 2026-12-19T12:33:00.052820Z
---
## Current state

R158 lane O re-measured the plain small-payload table at `45913a0f` and priced four level-1 fast scan and fill forms; all stayed under the 2% wall bar on the text-64K l1 cell and were reverted. The best byte-identical form (32-bit small-wide fold, repcode pair-word reuse, covered-fill duplicate skip) cut instructions 3.7%, branches 10.8% and fill Ir 8.7% but read text-64K l1 -1.25% wall (12 rounds) with controls inside 1.5% (json-64K +0.35%, text-64K l3 +0.26%, text-1K l3 +0.63%). The small-src H13 fast table cap moved text-16K/32K -4.11/-3.71% and json-64K -1.83% but left text-64K l1 at -0.09% and cost text-64K +1.72% bytes. Baseline `small` at `45913a0f` reads text l1 x1.510/1.438/1.740 at 1K/4K/64K, json l1 x1.017/1.261/1.325, level-3 text 1K/4K/64K x1.206/1.073/1.068, json 1K x1.114, and text l9 x1.398/1.240/2.104. Perf stat puts text-64K l1 at 2.97M instructions, 50k L1d load misses and 3.3k branch misses per call against libzstd's 1.92M, 23.6k and 566.

## Next slice

Reopen the text-64K l1 cell only with a form that clears 2% wall with controls inside 1.5%. The refused forms and numbers are in `docs/src/dev/negative/entropy.md` ("Small-wide fast scan and covered-fill forms (R158 lane O)") and `docs/src/dev/perf/encoding.md` ("Plain small-payload fast scan and fill pricing (R158 lane O)"). Artifacts under `/root/programs/fork/zstdx-targets/r158-o/`.

## R158 lane M

Screen early exits cut text 1K l9 by 17.9%, 4K by 20.8% and 64K by 7.5% with byte-identical frames; 2K/8K/16K l9 read -23.0/-18.8/-9.5%. Record: `docs/src/dev/perf/encoding.md`, "Plain small-payload screens and swap-row profiles (R158 lane M)".

## R158 lane O

Four level-1 fast scan and fill forms priced at `45913a0f`: control-flow simplification (-1.8% instructions, +0.04% wall), 32-bit small-wide fold with repcode word reuse (-1.5% instructions, -1.16% text-64K l1 wall over 24 rounds), the fold with covered-fill duplicate skip (-3.7% instructions, -1.25% text-64K l1 wall over 12 rounds, text-1K -1.63%, text-4K -1.19%, controls within 1.5%), and the small-src H13 fast table cap (text-16K/32K -4.11/-3.71%, text-64K l1 -0.09%, text-64K bytes +1.72%). All stayed under the 2% target and were reverted. Record: `docs/src/dev/perf/encoding.md`, "Plain small-payload fast scan and fill pricing (R158 lane O)", and `docs/src/dev/negative/entropy.md`.

## R158 lane M

Screen early exits cut text 1K l9 by 17.9%, 4K by 20.8% and 64K by 7.5% with byte-identical frames; 2K/8K/16K l9 read -23.0/-18.8/-9.5%. Record: `docs/src/dev/perf/encoding.md`, "Plain small-payload screens and swap-row profiles (R158 lane M)".
