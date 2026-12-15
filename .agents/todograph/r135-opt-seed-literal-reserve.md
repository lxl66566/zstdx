---
id: r135-opt-seed-literal-reserve
description: The ultra seed parse staged literals past the block reserve; each staging parse now reserves its own span
status: done
priority: 1
type: task
tags: [memory-safety, encode, mt, opt]
created_at: 2026-12-10T12:47:11.066015599Z
updated_at: 2026-12-10T12:47:11.069679299Z
done_at: 2026-12-10T12:47:11.069679299Z
---
The btultra2 job-boundary seed parse in `opt::run_block` reuses the block's `literals` buffer, whose reserve is `[anchor, block_end)`. A tail job's first block can be shorter than `SEED_SPAN` (128 KiB), so `push_seq_packed`'s 8-byte store ran past the allocation. Repro: `emitframe bench/corpus/json.raw --level 19 --workers 8` (a 91-byte tail), or any tail of 9..131071 bytes past an 8 MiB job at workers >= 2.

Landed: `run_block` reserves `seed_end - seed_start + 8` before the seed parse, pinned by `ultra_seed_parse_reserves_its_literal_span`. Gates: bulk and stream `dump --all-levels` and the mt4 grid byte-identical against 3797f2ac, the level 17-22 x workers 4/8/16 x five-shape emitframe grid clean, parity --cases 2000, mtcheck corpus and big, the four suites and the encode fuzz smoke.

Rule for future parses over the block staging buffer: the reserve is a per-parse-site contract, so a second parse over a wider span restates it.
