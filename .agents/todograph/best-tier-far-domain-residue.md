---
id: best-tier-far-domain-residue
description: The Best tier's far class sits at the 8 MiB knee; the residual axes are the far head table and the byte-identical body set
status: open
priority: 2
type: task
tags: [encode, matchers, tree-rows]
created_at: 2026-12-10T09:24:17.001885801Z
updated_at: 2026-12-10T09:24:17.001885801Z
---
R135 lane B took rows 13-15's far repeat class from the stock 16 MiB geometry to the measured 8 MiB knee (docs/src/dev/perf/matchers.md, 'The Best tier's far-repeat tree domain at the 8 MiB knee'). jsonreal.best gains 13.7 percent of wall for +4.22 percent size and reaches x1.007 against libzstd at level 13; rows 14-15 read 13.1 and 15.9 percent for +4.28 and +4.33. The class's remaining axes, each with its recorded price in docs/src/dev/negative/matchers.md ('The Best tier's tree-domain candidates after the class rule'):

- The 4 MiB point below the knee: 0.752 of the stock wall for 9.93 points of size on jsonreal. Refused as a lane decision because jsonreal is the only shape that resolves the far-repeat bar, so taking it collapses the class into the Dense fallthrough and leaves R134's head statistic without an input that changes a verdict. Settling it is an operator decision, not a lane's.
- The far class's head table: 2^22 buckets, 16 MiB, four buckets per 8 MiB-domain position. A smaller head log moves which positions collide, so it is a second ratio trade with no measured frontier.
- The byte-identical body set, all under the 3 percent cell bar: the fill's paired-slot store (about 1 percent), the find_best descent's dead ring prune (0.37 percent plus branches), its second block-end test (0.7 percent), the full-to-rep0 probe diet (up to 1.3 percent, moves bytes).

Reopen the lane-class work when a tree form serves the same candidate set from a smaller footprint at byte identity, or when a far-class frontier point below the knee is authorized.