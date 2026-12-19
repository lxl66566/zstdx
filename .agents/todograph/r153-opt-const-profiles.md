---
id: r153-opt-const-profiles
description: "R153: the opt/ultra rows' stock scan profiles land as const-generic Finder/run_once bodies; rows 17 and 19 clear the wall bar, ultra textreal.l19 residue stays under it"
status: done
priority: 2
type: task
tags: [perf, encode, matchers, opt, ultra]
created_at: 2026-12-16T19:04:50Z
updated_at: 2026-12-16T19:04:50Z
done_at: 2026-12-16T19:04:50Z
---

The R153 lane 14 landed compile-time `PROFILE` specializations for the stock opt ladder rows (levels 16-22) in `crates/zstdx/src/encoding/opt.rs`. `select_profile` dispatches once per block on the exact knob tuple, `ultra`, table/bt/hash3 lengths and the ST-only gates (`strip_top == 0 && strip_base == 0 && !dict_prefix`); the six profiles `OPT16`, `OPT17`, `ULTRA18`, `ULTRA19` (rows 19 and 20), `ULTRA21` and `ULTRA22` fold hash width, ring mask/positions, `mls`, `min_match`, `sufficient_len`, `nb_compares`, `insert_compares`, `hash3_log` and the strip crossing to literals through the `Finder` and `run_once_impl` const-generic bodies. Clamped, dictionary, small-source and MT strips keep the runtime profile.

Instruction cuts at the six stock rows: `textreal.l16` 4.11 percent, `l17` 4.02, `l18` 1.21, `l19` 1.16, `l20` 1.09, `l21` 1.02 and `l22` 1.02. The locked position-balanced wall A/B clears the 2 percent bar on `textreal.l17` (-2.71 percent median), `jsonreal.l17` (-3.00), `dll100.l17` (-2.98), `jsonreal.l19` (-2.24) and `dll100.l19` (-1.98, mean -1.95); `textreal.l19` reads -0.73 percent median. Controls `l1`/`l3`/`l6`/`l9`/`l13` and the clamped fallback cell stay inside 1.5 percent; the runtime fallback symbols are 0xbe4/0x6d4 against the base 0xbb6/0x694 (64 KiB l19 fallback +0.45 percent instructions, -1.5 percent wall; MT8 cells within 0.6 percent instructions). All 98 bulk frames, 392 stream frames and the 49-frame 16-22 bulk plus 196-frame stream twin diff empty; the 120-cell ratio sweep is identical; debug, release, paranoid and no-default test profiles pass.

Record: `docs/src/dev/perf/matchers.md` 'The opt and ultra rows' compile-time scan profiles (R153 lane 14)'. Artifacts: `/root/programs/fork/zstdx-targets/r153-optconst/`.

Residue and reopening conditions. The runtime fallback body is not byte-identical to the base symbol; its +0.45 percent instruction residue comes from the runtime monomorphization's register allocation on the profile helper expressions, and a branchless runtime accessor that keeps the profile literals folded without a conditional would remove it. The ultra rows keep `max_window` runtime because the LDM armed class sizes it from the source length, and the price kernel still takes `min_match` and reads `predef` at runtime; `price_set_avx2` is 11.3 percent of the `jsonreal.l19` cycles and `run_once`'s DP predef checks are live on normal blocks, so a profile-gated `predef = false` pricing path (`block_len > 8`) and a const-`min_match` kernel are the next instruction levers on the ultra cell. `textreal.l19` will need one of those to clear its 2 percent wall bar; any form must keep the `l17` gains and the six controls inside 1.5 percent and pass the 630-frame dump gate.
