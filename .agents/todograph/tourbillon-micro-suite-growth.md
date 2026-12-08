---
id: tourbillon-micro-suite-growth
description: "extend the tourbillon micro bench: wider pair grid, pass.sh wiring, upstream ergonomics adoption"
status: done
priority: 3
type: task
created_at: 2026-12-01T18:03:56.105330791Z
updated_at: 2026-12-08T16:10:00Z
done_at: 2026-12-08T16:10:00.000000000Z
---
From the 2026-12-02 tourbillon-micro landing (docs/src/dev/bench/tourbillon.md). Closed 2026-12-08 except the growth points recorded at the end.

Wider pair grid: landed. The suite is 51 pairs plus 9 prefill micros (was 21 pairs). `dec` covers every shipped frame of the five core shapes and both real shapes (24 cells, was 4 zst3 cells): `json`/`text`/`skewed` at zst1/zst3/zst9/zst19, `random` and `zeros` at zst1/zst3/zst9, `jsonreal`/`textreal` at zst1/zst3/zst9. `enc` covers 4 MiB strips from the fastest to the best tier on json and text plus the opt tier on text, and the real-corpus strips at l1/l3/l9 (15 cells, was 5). `small` is unchanged. Plan-mismatch safety comes from the ids: they are stable across builds, the real-corpus cells register only when `bench/corpus/<shape>.raw` exists, and the absent shapes are named in one stderr warning so a run's coverage is its own pair table.

Priced and rejected: `enc/json/4m/l17` and `l19` (7 and 3 MiB/s, so a 4 MiB pass costs 1.1 s and 2.7 s per pair and the cell cannot reach the pair loop's 10 s cap with one pair per copy) and `enc/text/4m/l19` (0.43 s per pass; the one-pair-per-copy floor samples 6.9 s and the recorded attempt read inconclusive (cap) at 12 pairs).

Cost: the suite went from 25 s warm to about 110 s (about 150 s on a new fingerprint, which re-measures every solo arm): `dec` about 52 s, `enc` about 52 s, `small` about 5 s. A `dec` cell pays about 1.9 s of confirmation redraw, whose sixteen worker processes each re-run the roundtrip gate.

pass.sh wiring: landed as the `micro` section, last in the daily set. Record mode is the default and prints the pair table, the verdict counts and the harness exit code (1 on the recorded synthetic encode regressions) without failing the pass. Gating is a delta gate through `bench/micro_gate.py` (`record`/`gate`/`summary` over the run documents `-- --json` writes), keyed on host, harness version and binary fingerprint, with each cell's measured A/A width as its tolerance; `pass.sh micro --baseline FILE` fails the pass on movement, `--capture-baseline FILE` records one from three suite runs. Rationale: an absolute gate is red on the recorded state and carries no information, and the pair ratio cannot be compared across binaries because the arm layout is drawn at link time.

Copy-sensitive cells: priced, not all resolvable. The harness's doctrine holds: `inconclusive (placement)` and `inconclusive (unconfirmed)` are properties of the drawn layout, and a wider budget makes the gate stricter, not looser (`--confirm-draws 2` turned settled micro cells unconfirmed). What did resolve is the one-pair-per-copy shortcut: the `small` band and the `enc` strips now carry a floor of two pairs per layout copy, where `small/json/4k/l9` and `enc/text/4m/l3` settled at -9.4 and +3.3 percent instead of flipping. The rest is reported but not gateable through the band; the delta gate bounds it per cell instead. The SUITE's 1% noise band stays as it is: widening it would hide the sub-point cells (`dec/skewed/*`, `enc/*real/4m/l3`) whose A/A width is a fraction of a point.

Upstream ergonomics: `AbPairSpec::with_arm_names` is adopted, so the arms report as `<id>/zstdx` and `<id>/zstd`. `--no-ab` stays unused because every cell here is a pair.

Open growth points, in value order: `enc/json/4m/l17` and `l19` if the pair loop ever gets a per-pair cap above 10 s; a wall A/B for the decode cells at the sizes the real corpus actually hits (the real-corpus decode cells now exist, but their `jsonreal` readings sit at parity and stop at `inconclusive (placement)`); and the prefill micros, which are the cheapest cells in the suite and could take the real-corpus shapes.
