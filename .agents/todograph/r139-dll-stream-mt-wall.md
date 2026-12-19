---
id: r139-dll-stream-mt-wall
description: "R139: dll100 stream-MT reads x1.49-1.85 at fastest and 1.30-1.63 at best against 0.92 bulk-st"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:44:04.651228847Z
updated_at: 2026-12-17T18:22:38.680296792Z
---
State: target. The DLL payloads lose their lead on the streaming MT schedule while the same rows stay ahead single-threaded:

- dll100.fastest.stream-mt8 x1.852 [1.64..2.04], second window 1.928
- dll100.fastest.stream-mt4 x1.487 [1.34..1.60], second window 1.368
- dll100.best.stream-mt8 x1.561 [1.53..1.58], second window 1.630
- dll100.best.stream-mt4 x1.304
- dll100.fastest.bulk-st x0.923, dll100.best.bulk-st x1.076
- dll32.fastest.stream-mt8 x1.403, stream-mt4 x1.156 with a 0.98..1.58 round range

The parameter is the MT stream grid on a 100 MB payload: the W26 window arms from the length, the fastest row's pledge grid is 12.5 MiB jobs at eight jobs while its open stream runs the banded capture lattice (`JobGrid::Capture`, ten jobs of 4 4 4 8 8 8 16 16 16 16 MiB), and the best row's 16 MiB BtLazy jobs give seven. The fastest row's open single wave at eight workers and the best row seven jobs on eight workers were the two weakest shapes.

Evidence: docs/src/dev/bench/r139-targets.md.


## R141-G: the open deep band's body step

The open-stream half of this item is landed. `JobGrid::Deep` now widens the body step to 17/16 of the pinned job size, anchored at the pinned size, so `dll100.best`'s 100 MB open stream cuts eight jobs instead of nine and `dll32` keeps its pinned lattice. `dll100.best.stream-mt8` 51 to 70.5 MiB/s and `stream-mt4` 43 to 66 (six-round medians), +38 and +53 percent, at +21,314 B (+0.109 percent) on the open frame; the second window `dll32` is flat. The uniform 8 MiB body split is refused (31 MiB/s against 52) and the unanchored step family is refused for splitting the 32 MiB class. Record: docs/src/dev/perf/mt-stream.md `## The deep band's open body step (R141)` and docs/src/dev/negative/mt-stream.md. Remaining on this item: the pledged stream and the bulk planner still run the pinned lattice (`mt-deep-head-ramp-bulk`), and the fastest row's eight-job lattice shares the w8 shape.

## R141-fast2: the fastest row's open capture lattice, refused

The open fastest stream does not run the pledge grid the parameter line above describes: with no declared length the fast capture arms at the 4 MiB far screen and cuts ten jobs of 4, 4, 4, 8, 8, 8, 16, 16, 16 and 16 MiB (`JobGrid::Capture`, bands of three doubling to the 16 MiB cap) at both worker counts. Every job cold-fills its clamped W26 window's LDM strip, 14.11 ms of per-job fixed cost at w8 (34.3 percent of the job) against 0.229 ms on the unarmed growing grid, and one body job sets both walls (`[52,68)` is 78.8 of 103.1 ms at w8 and 73.8 of 105.3 at w4). A sixteen-arm band/cap sweep finds no worker-independent constant that moves the w8 cell outside its session spread while the w4 cell wants the opposite granularity: the 8-job wide-cap arm reads +5.9 percent at w4 and -3.8 at w8 (and -22 percent on dll32), the 12 MiB caps +1 to +2 at w8 in one session and -3 in the second at -13 percent on w4. The cell sits at 94 percent of its own bulk-mt8 ceiling (1031 against 1099 MiB/s), and 2.53x zstdmt's cycles on the frame bound the schedule term. Record: docs/src/dev/perf/mt-stream.md `## The fastest row's open capture lattice (R141)`, docs/src/dev/negative/mt-stream.md, todograph `fastest-open-capture-grid`.
## R151 state (2026-12-15)

The dll stream cell improved without changing bytes. The LDM split batch shares its fingerprint batch and bucket prefetch (`0716e14a`): `dll100 fastest stream-mt8` reads 1.0593 mean and 1.0587 median over eight pairs, with instructions -2.8 percent and cycles -6.9. The LDM gear scan then fuses split staging inline and prefetches bucket cursors (`a1ffe258`): twelve pairs read 1.0306 mean and 1.0315 median, range 1.0039 to 1.0463; instructions fall 11.3 percent and cycles 1.7. The stream raw-block delivery also defers copies (`4973b3f6`): the random level-9 read shape moves 4202.8 to 6998.9 MiB/s, while the dll100 control stays within 0.5 percent. The target's original x1.30 to 1.85 range is closed by these landings.

The remaining `dll100 fastest` stream scaling is not the LDM body. R151-AT priced the 16-byte LDM candidate compare at 46 percent of `generate` cycles and refused both 15-line burst prefetch and a sliding 512-byte lookahead (mean 1.0054 slower on twelve pairs). R151-AX measured w1 637, w4 1299 and w8 1310 MiB/s; the `[52,68)` ticket is claimed at 15.1 ms and retires at 83.1 ms. A 12 MiB cold-fill cutoff reads 1276.5 against 1289.6 MiB/s (-1.0 percent), and extending to 52 MiB changes the frame by +4,792 bytes because removing a ticket moves a walk gap boundary through `win_base`. Reopen only with a walk-preserving form that moves the critical ticket's adoption cost off its parse path, or with an operator byte decision on the gap boundary.
R151 closed the LDM body and raw-delivery halves; remaining dll stream scaling is the critical ticket schedule recorded in the body.

R155 lane D (2026-12-17): the open best-row scheduler residue is closed. Open btlazy streams on a twin-dense Dense head now re-grid from Growing to the same pinned `Fixed(btlazy_job_size(strip))` grid bulk and pledged cut, and the open deep band resolves to that pinned grid too: the R141 `JobGrid::Deep` 17/16 body ramp is removed because the pinned payload (`dll100.raw` fingerprint `5ef484e5138aa800`) reads the uniform pin faster and denser (R150 measured 1468 ms pinned against 1524 ms ramped at w8, and R155 confirms it on the streaming cells). Locked position-balanced `prof enc-stream-read` A/B, base/final ratio: `text.best` w8 +18.5% median (1.11..1.22, n=8), w4 +12.3%, w16 +50.7%, l14 +11.1% and l15 +12.0%; `dll100.best` w8 +4.0% median / +3.5% mean (n=6), `dll32.best` w8 +69.1% median (n=6; w4 +62%, w16 +56.7% auxiliary), `dll400.best` w8 +7.3% (n=2). Bytes: `text` w8 620,928 to 620,812 (-116 B), `dll100` w8 19,585,695 to 19,565,943 (-19,752 B, -0.101%), `dll32` 4,229,585 to 4,230,551 (+966 B, +0.023%), `dll400` 73,140,835 to 73,056,824 (-0.115%); the open frames now equal the pledged/bulk frames apart from the header. Gates: 98-frame bulk dump diff-empty; `dump --stream --levels 13,14,15 --workers 4,8` 84 frames each move only `text.raw.stream-mt{4,8}.l{13,14,15}.zst`; w16 moved set and dll frames checked by emitframe; `mtcheck` corpus/big ALL OK; debug 669, release 664, no-default 352, paranoid 669 green (one recorded LDM sampler flake passed alone and rerun green); clippy and fmt clean. Record: docs/src/dev/perf/mt-stream.md `## The open btlazy stream's pinned grids (R155 lane D)`. Remaining on this item: the dll best body compare volume (`r146-dll100-best-body-wall`) and the fastest-row critical ticket.

## R155 lane A state (2026-12-17)

Fastest-row dll stream cell gained without a schedule change: `windowed_ldm_adopted` skips the per-job O(window) seed scan on the armed open capture (the shared LDM prefix walk already indexes the far class). Locked A/B: dll100 fastest stream-mt8 +5.35% (1326 to 1401 MiB/s, range 1.048..1.058; matrix x medians 1.478 to 1.418), w4 +4.02%, dll400 w8 +7.55%, dll32 w8 +2.13%, dll100 l3 w8 +4.07%; bytes +0.0016% dll100, +0.00065% dll400, +0.0072% dll32; corpus bulk/stream dump ladders diff empty. The remaining fastest-row capture residue is the gate replay (~1.15 ms/job; skipping it breaks far-only fixtures) plus the R141/R151 lattice reopen. Record in docs/src/dev/perf/mt-stream.md.

R155 lane G (2026-12-17): the open opt/ultra stream cells moved on both axes. Content-keyed open grid pin on the sparse-wide tiled class: `text.ultra` w8 +19.4% median, w16 +53.5%, w4 +4.0%; `text.opt` w8 +5.0%, w16 +15.3%, w4 +0.1%; `text.l16` w8 +16.3%, `text.l18` w8 +28.6%, bytes denser. Open dense-binary serial LDM feed: `dll32.opt` w8 +10.7% at -15.50% bytes, `dll32.ultra` w8 +4.3%/-15.60% and w4 +7.8%/-3.66%; `dll100.opt` w8 +5.0% at -13.46%, w4 +4.5%; `dll100.ultra` w8 flat at -13.73% bytes, w4 +2.0% at -13.68%. The R138 open-frame byte gap on dll is closed on these cells (open dll100 ultra 19,296,191 -> 16,646,292 B). Remaining dll ultra w8 wall is the body compare volume (`r146-dll100-best-body-wall`) and the open feed's near-band gap (`r155-g-open-opt-feed-near-guard`). Record: docs/src/dev/perf/mt-stream.md `## The open opt rows' pinned tiled grid and dense-binary feed (R155 lane G)`.

R155 lane L post-merge census (2026-12-18): base `e1cb1c68`, merged `f58e66fd`, `matrix --mode enc-stream --mt-workers 8 --parallel 1 --budget-ms 200` reads `dll32.fastest.stream-mt8` x1.478 [1.309..2.536] n=6 (1190 vs 1577 MiB/s; 5,434,162 B, -67.38%), `dll100.fastest.stream-mt8` x1.347 [1.190..2.479] n=3 (1378 vs 1640; 24,083,853 B, -49.76%) and `dll100.best.stream-mt8` x1.093 [1.074..1.112] n=2 (75 vs 82; 19,579,126 B, -16.78%). The rest of the dll stream-mt8 grid is ahead: dll32.best 0.844, dll32.opt 0.469, dll32.ultra 0.714, dll100.opt 0.631, dll100.ultra 0.891; bulk-st dll cells read 0.526-0.907 (dll100.best 0.907). Remaining: the fastest gate replay and capture lattice, and the dll100 best body compare volume. Record: docs/src/dev/bench/r155-census.md.
