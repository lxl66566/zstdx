---
id: r135-text-l16-mt-ratio
description: text level 16 bulk-MT emitted 1,695,727 B against 576,621 B single-threaded; the strip's ring bound now fills the whole job strip at row 16
status: done
priority: 2
type: task
tags: [perf, encode, mt, ratio]
created_at: 2026-12-10T08:57:19.336440244Z
updated_at: 2026-12-10T18:40:00.000000000Z
---
## Census

`emitframe` on `bench/corpus/text.raw` at level 16 read 1,695,727 B at the default four workers against 576,621 B at one worker, a 2.94x self-gap; levels 15, 17 and 18 read 612,351 / 575,769 / 567,433 B single-threaded, and the four-worker frames at 15, 17, 18 and 19 read 612,463 / 575,811 / 567,459 / 566,507 B. The four-worker level-16 job size is 4,194,304 B against 8,388,608 B at levels 17-19. The quoted reference column was a mis-read: `zstd -16` reads 722,443 B at T1 and T4 on the corpus and 576,045 with `--long=26`, and 576,621 B is our own single-threaded frame. The gap reproduces at w8 and w16, shrinks with the job size (w2 1,041,763 B) and is absent on every other shape at that row (json +454 B, skewed -156 B, zeros and random identical, jsonreal -1.15%, textreal -0.35%, dll100 -0.15% after the landing).

## Cause

`text.raw` is one 2,932,084 B unit repeated 12 times. The non-ultra opt rows' lazy tree fill bounded the dense admission to `reach/2`, 2 MiB at row 16, so a job could not index the twin of its own first 0.93 MiB; `stmdiff` reads 573,419 sequences at 58 B average against the single-threaded frame's 196,502 at 170 B, with 24.7 MB at the exact period offset and 8.5 MB in 5-63 B fragments while the matched coverage differs by 0.10 MiB. The ring is keyed by the position's low bits and the strip's tail rewrites the head's slots, so the fill's natural bound is one ring (`1 << bt_log`, 4 MiB on rows 16-19).

## Lands

`opt_tree_strip` is `reach.min(1 << bt_log)` for the non-ultra opt rows. Row 16's 4 MiB strip equals its ring and is filled whole; rows 17-22 keep their bytes because their strips already held a ring in the previous half. text l16 mt4 1,695,727 to 576,716 B (-66.0%) at x0.82 wall, with jsonreal -1.15%, textreal -0.35% and dll100 -0.15%; json pays +454 B and x1.14 wall at the same row. `dump --all-levels`, the mt4 grid and `dump --stream --all-levels` stay byte-identical, and the suites are green at debug, release, no-default-features and paranoid. The census, the mechanism, the size table and the priced wall A/B are in `docs/src/dev/perf/mt-stream.md` under `## Row 16's MT strip coverage`.

## Reopen condition

The static one-ring bound is the interim form. A per-frame statistic (the R134 head-twin scan, `bt_domain_class`, is the existing cheap candidate) should key the bound: a json-class head keeps the stock half-reach strip while a tiled head takes the whole ring. Filed as todograph item `mt-strip-fill-bound-per-frame`, with the json row-16 cell's 14 percent wall cost as the bar.
