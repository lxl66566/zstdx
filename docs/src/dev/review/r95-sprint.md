# R95 encode sprint review

Scope: R93-R95 encode-side landings since 2026-10-31, read against HEAD and the encoder invariants. Two hygiene fixes landed; the rest is recorded for a later gate.

## Findings

1. Medium, fixed: the split sweep's window-floor guard disarmed the long compare on late ultra jobs. The guard mixed `win_base` into the absolute floor; the exact condition is `block_start.saturating_sub(max_window)`. On dll100 ultra the fix adds exactly six arm sites (the five seed-rewound first blocks of bulk jobs 8-12 and the stream path's job-one crossing). Locked A/B read the late ultra bulk jobs faster at the mt8 ceiling (29-31 to 30-33 MiB/s on dll100), stream-mt8 and dll32 flat, single-thread controls flat or faster; both dump ladders byte-identical.
2. Low: `run_ldm_feed` can poison its gate mutex if a panic lands inside the guarded region. No fallible operation sits there today; future work should recover through `PoisonError`.
3. Low, fixed: `update_tree` and `update_tree_strip` were copy-identical; they now share `Finder::fill_sweep::<LONG>` behind two one-line entries.
4. Low, fixed: the far admission tier had no pin; `strip_crossing_split_matches_stock` now covers both tier shapes.
5. Low, reported: `insert_bt1`'s trace cfg blocks duplicate the LONG compare-form branch; hoisting stays behind an Ir check.

## Verified without action

- Feed retain parity, panic protocol (poison park plus waiter wake, assembly drain before resume), unpledged deep-band staging rule, stepped finish drain's poison-wall pairing, `6798a254`'s NonZero offset narrowing, and the `45ca65a4`/`c707a272` WinPos conversions all hold.
- `900d2d96`'s pins serialize the process-global switch; `c2e2eff4`'s capture hook is feature- and env-gated and single-threaded only.
- R91-R93 sections in `perf/mt-stream.md` and R92/R95 entries in `negative/mt-stream.md` match the code; the two R95 kernel-carriage claims were corrected with the guard fix.

## Test gaps

- The stepped drain has no contract pin of its own (handoff with undelivered output, `close_empty` through the step path).
- The serial feed's panic path has no injection test.
- The strip admission stride size bar (+0.056% worst cell) lives only in dev sweeps; the split-sweep equality pin covers exactness.
