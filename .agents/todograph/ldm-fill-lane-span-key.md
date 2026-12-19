---
id: ldm-fill-lane-span-key
description: "LDM fill lanes for the light rows' capture burst: the split counts concurrent fills, not their spans"
status: open
priority: 3
type: task
tags: [perf, encode, mt, stream, ldm]
created_at: 2026-12-10T09:46:36.749069295Z
updated_at: 2026-12-18T06:02:48.000000000Z
---
The lane count now divides the machine's cores over the fills running concurrently (R135), which resolves the light rows' six-job burst to three lanes each. What it still cannot see is how long each fill will run: the burst's three eligible fills are 8, 20 and 28 MiB, and a 32-core box under a six-job burst has room for three lanes on more fills than the formula grants at higher concurrency.

## Expected gain

The makespan job of textreal.fastest.stream-mt8 is the 8 MiB job at [20, 28) with a 20 MiB prefix, 47.1 ms of which the prefix is about 22 ms; its fill and the tail job's 28 MiB fill take the same three lanes. The cell reads 742 MiB/s against its own 951 MiB/s bulk-mt8 ceiling, so the split's remaining term is bounded by the prefix fill's volume rather than by its lane count.

## Blocker

Any span-aware form has to key on a quantity known before the fill runs, and the two candidates are both measured. A per-fill span key (grant more lanes to the longer fill) needs a reservation that inverts the current first-come split and would have to keep the byte contract, which is free because the lane count is position-pure. A per-burst reservation (the encoder publishing its worker count so `parallel_fill_lanes` can subtract the pool) needs the pool width plumbed into `ldm.rs`, which sees only the machine's cores today.

## Evidence

- `docs/src/dev/perf/mt-stream.md` (the LDM fill's core-keyed lane split)
- `docs/src/dev/negative/mt-stream.md` (the fixed fill-lease cap)

## Notes

The lane-ceiling sweep on the target cell reads 686 MiB/s at two lanes, 739 at three, 727 at five and 728 at eight, so the ceiling stays three; this item is about how many fills get them, not how many there are.
## Field-shape reading (R142)

At the l9 field shape the split is measured on the per-fill span: `parallel_fill_lanes` reads 3 lanes at up to 8 concurrent fills and 1 lane at 16 on this 32-thread box, and the LDM ingest's per-fill 25.1 to 59.8 ms at w8 to w16 is that 3-to-1 step (an isolated fill curve over the same strips repeats it, 28.5 to 76.7 ms, and the LDM's own 3-lane rate is 3.2 to 5.0 ms per 64 MiB fill at one and two fills). Flat lanes would put 16 fills times 3 lanes at 48 scanners on 32 threads and read the LDM ingest at about the 8-fill 25 ms per job, 8.8 percent of a 400.7 ms job and about 6 percent of the wall at the recorded 0.7 follow, provided the parses keep their cores. That displacement is the blocker this item already names, and it is unmeasured at the field shape: the R142 window carried two co-tenant lanes at load 5.9. Reopen with an idle box and a same-binary lane latch; the lane count is position-pure, so both dump ladders are the byte gate. Record in `docs/src/dev/negative/mt-stream.md` `### The l9 field cell's strip prefill memory bill (R142)`.
## Field-shape reading (R143)

The R142 reopen is answered on the field cell through the same-binary dev latch `ZSTDX_FILL_LANES=headroom|full|<n>` (`fill_lane_form`, landed). At w16 the stock form grants one lane per fill and `full` two: six position-balanced feed-mt16 rounds read 262.5 against 261.0 MiB/s medians, and the `job_trace` ladder reads the summed LDM span flat to worse (2529 against 2729 ms over 48 jobs) with the scan term falling 1681 to 1427 ms while the joiner's serial insert run grows 848 to 1302 ms (+53 percent). Three and four lanes read the same shape (2544 and 2619 ms LDM, insert runs 1230 and 1303), wall 1497/1544/1551/1496 ms medians. The cap is priced at w8: two lanes cost 11 percent of the per-job prefill (47.76 against 42.98 ms medians), four lanes are inside the spread, so the constant three is the knee. At w8 both forms resolve the cap, so the latch is inert on the light rows' armed fills; the serial arm reads dll100.best.stream-mt8 at 190.88 ms LDM against 160.70 stock, and dll100.fastest.stream-mt8 arms no LDM fill. The form is refused with mechanism and reopen conditions in docs/src/dev/negative/mt-stream.md `### The fill lane budget forms (R143)`; the reopen is a one-thread-per-core machine or a byte-legal insert-run shortening.
## The insert run is decomposed and its shortenings are priced (R143)

The reopen above is answered for the joiner's serial insert run: it is two random streams over the same staged hit sequence, a read-modify-write of the byte round-robin cursor in a 64 KiB array plus one 8-byte store into the 8 MiB bucket table, and it covers the post-join tail only (a one-lane fill interleaves its inserts with its own scan and traces zero). Drop-one-stream arms read 310 ms for the cursor stream alone and 831 for the table stream alone against a stock 918 over the field cell's 48 jobs, so the two nearly add. Each table store costs 16.6 ns in-frame against the box's recorded 1.1 to 1.2 ns random-store rate at 16 threads, so the term is contention with the sixteen fills' scan lanes rather than the per-hit work. Five shortenings read flat to worse: round-robin dead stores trimmed 169 percent (each filtering pass costs the cursor stream's own 6.2 ns per hit), a cursor pass then a bare store pass 145, a bucket-range lane split 91 at three threads (byte-legal, because the cursors are per bucket, and it can only cover the post-join chunks), a cursor-line prefetch 98 and 101, and a non-temporal table store 102. Recorded in docs/src/dev/negative/mt-stream.md `### The l9 field fill's serial insert run (R143)`. Reopen on a machine with one hardware thread per core, or on a form that removes one of the two streams outright.
## R155 lane A reading (2026-12-17)

The fastest open capture's worker-ticketed prefix walk fill is not the seed/gate screen term: the walk fill lanes stay as landed, while `windowed_ldm_adopted` now skips the O(window) per-job seed scan (dll100 fastest stream-mt8 +5.35% w8, 1326 to 1401 MiB/s, -4.0% instructions, bytes +393 B). Moving all walk gap scans off the lock under a shared staged-scan form is refused (oversubscribes memory and cores beside the pump; docs/src/dev/negative/mt-stream.md). The span/lane key stays open as recorded.

R156 lane C (2026-12-18): the fastest-row open capture's shared gate probe and 4 MiB walk split landed on base `b39e9c2a`. The ticketed prefix walk accumulates the gate-probe table across block-aligned prefix-window gaps (`SharedGatePrefix`/`SharedGateGap`, installed by `windowed_ldm_adopted_shared`; the strip gate is skipped by `prefill_job_strip_chain_shared_gate`), with a single scan permit keeping the scans off the pump's posting cadence; sliding windows past the 64 MiB window keep the stock early-stopped replay (filtering the accumulated table measured 1.1 percent slower). `LdmState::fill_walk` honors the walk's lanes down to `WALK_PARALLEL_MIN = 4 MiB` without changing the stock `fill` dispatch. Locked position-balanced `prof enc-stream-read` A/B (10 pairs): `dll32` fastest stream-mt8 +12.3% median/+12.4% mean (1.096..1.155, 1220 to 1369 MiB/s), `dll100` fastest stream-mt8 +3.37%/+7.31% (one 1.51 co-tenant outlier; earlier 12-pair run 1.0316/1.0347, 1376 to 1421); controls inside the 2 percent bar (`json` 0.9803, `text` 0.9870, `skewed` 1.0060, `json` ST 0.9979, `text` ST 1.0021). Every frame is byte-identical (`emitframe --stream` dll32/dll100/dll400 l1/l3 w4/w8; full 98-frame bulk and 392-frame stream dumps diff empty). Gates: `mtcheck` corpus/big ALL OK, debug 692, release 687, no-default-features 354, paranoid 692, fmt clean. Record: docs/src/dev/perf/mt-stream.md `## The fast open capture's shared gate probe and 4 MiB walk split (R156 lane C)`.

R156 lane C closes the prefix walk's sub-8 MiB gap lane term (`fill_walk` down to 4 MiB, byte-identical); the concurrent light-row capture burst's span-aware lane reservation remains open as recorded.
