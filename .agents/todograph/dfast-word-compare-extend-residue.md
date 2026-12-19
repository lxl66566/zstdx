---
id: dfast-word-compare-extend-residue
description: The dfast row's remaining branch misses sit on the long/short word-compare exits and the known-prefix extend boundary
status: open
priority: 3
type: task
tags: [perf, encode, matchers, fast-row]
created_at: 2026-12-18T13:24:08.587782103Z
updated_at: 2026-12-18T13:24:08.587782103Z
---
R156 lane S closed the probe admission and known-prefix extend items at base `2b5256b0`: the level-3 `jsonreal.fast` bulk-st cell moved x 1.1305 to 0.9780 and stream-st x 0.9705 to 0.8620 over six locked pairs, with the 98-frame bulk and 392-frame stream dumps and the 120-cell ratio sweep byte-identical. The scan's simulated mispredicts on the 1 MiB `jsonreal` callgrind cell fell from 133,644 to 68,149, split across parse_dfast 32,926, hash extends 19,787 and tables 5,522, while total instructions moved 10.146M to 10.072M. The remaining dfast wall is now close to libzstd on every measured level-3 cell, and the next branch share is the unavoidable data-dependent word-compare exit on the long and short probes plus the extend chunk boundary. The branchless 32-byte extend prime, the known-4 extend start, the deferred short lookup and the upgrade-probe select were all priced and refused in `docs/src/dev/negative/matchers.md` (R156 lane S). Reopen with a byte-identical form that lowers the long/short word-compare or extend-boundary mispredicts without raising the textreal pair-loop instructions or cycles, measured per event on 1 MiB `jsonreal` and `textreal` and on the correct level-3 cell ladder. Evidence: `docs/src/dev/perf/matchers.md` "The dfast probe schedule and known-prefix extend (R156 lane S)"; artifacts `/root/programs/fork/zstdx-targets/r156-s/`.