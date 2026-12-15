---
id: r146-l9-row-search-dumpgate
description: Dump-gate, level-9 Ir arm and the named-cell walls for the landed row-bookkeeping cut.
status: cancelled
priority: 1
type: task
tags: [r146, level9, row-search, gate]
created_at: 2026-12-14T14:54:27.164261586Z
updated_at: 2026-12-14T14:56:26.891336909Z
---
The R146 l9search lane landed a byte-identical row-search change in `crates/zstdx/src/encoding/match_generator/parse_row.rs` (base 141552bf): the head-mask rotation runs as a 16/32-bit `rotate_right` instead of the shift-or-mask (8.0 Ir/search at level 9), and the window base pointer is hoisted out of the phase-1 collection loop. Whole-program Ir on the 8 MiB `textreal` prefix, level 6: 1,367,150,737 to 1,359,731,677 (-0.54 percent), frame checksum identical.

What did not run, because another lane held `flock -x /tmp/myflock.lock` for the whole lane window:

1. The batched byte gate: one `flock -s` hold running `dump <dir> --all-levels --parallel 2` (98 frames) and `dump <dir> --stream --all-levels --parallel 2` (392 frames), `diff -r` empty against a base binary built from 141552bf.
2. The level-9 Ir arm of the pair above (`prof enc 9 1` under callgrind on the same prefix).
3. Every wall number on the named cells (textreal.l9 bulk and stream, text.l9 bulk and stream, jsonreal.l9, dll100.l9 bulk and mt8, controls textreal.l6 and textreal.l3), which item `textreal-l9-row-search-handoff` still needs.

The change's byte identity rests on the rotate's field-width equivalence (the mask holds exactly one bit per row entry, so the 16/32-bit rotate is the same permutation as the shift-or-mask and `head` 0 is the identity in both) and on the identical `prof enc` frame checksums at levels 6 and 9 on the 8 MiB prefix; run the dump gate before merge.

Cancelled the same session: the level-9 Ir arm did run once the lock freed (2,065,762,625 to 2,076,182,427, +0.50 percent) and the code change was withdrawn, so no dump gate is owed for it. Branch commit 5a708aa3 is docs-only.