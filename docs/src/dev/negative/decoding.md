# Falsified directions: decoding

Every entry here is backed by A/B data. If the premises change, such as the table structure, window, corpus or CPU, re-evaluation is allowed, but new decomposition evidence must come first. The differential-testing discipline is in [benchmarking methodology](../bench/methodology.md), and the rules are in the [index](../negative.md).

## MT decode and checksums

### Stage-A direct literal placement

The idea was to move the literals staging-to-output copy out of serial stage B by having stage A place each literal run at its final output position. Literal-run destinations are running sums of ll plus ml over the preceding sequences, all wire-known at stage-A time, so a scatter pass after the segment's entropy decode copies the runs staging to output in parallel, and stage B executes matches only. Engagement required a stable output region, which the fixed-slice entry (`decode_all_mt`, every dec-mt matrix cell) provides; a start table gave each worker its prefix-sum start once the earlier segments had published their staged sizes. The form decoding literals per run straight inside the entropy loop was rejected up front: the X1 4-stream decoder produces contiguous quarters, and per-run destinations break that form.

Correctness held everywhere, with the full paranoid, debug and release suites plus mtcheck over corpus and big, corrupt and the 45078-case parity sweep all green, because the design paid two structural taxes the staged executor escapes. A match's wildcopy overshoot lands on the next literal run's first bytes, and the staged executor's unconditional literal copy rewrites that dirt in address order as a free side effect. With literals pre-placed, that rewrite is gone, so the placed executor repaired the first 16 bytes of every run from staging, and the consumer capped its wild cap at the segment end so a segment's last match could stay clear of the next segment's pre-placed range. On top of the repair tax, the scatter is a second full pass over the literal bytes at run granularity, placed on the stage-A side that already shares the wall with execute on json and dll100.

The locked interleaved A/B, five then seven rounds across two sessions against base 432d1b5a, read:

| cell | base | placed | delta |
|---|---:|---:|---:|
| json.zst3 mt8 | 3126, 3135 | 2096, 1779 | -33 to -43% |
| json.zst3 mt16 | 3181, 3179 | 2040, 2023 | -36% |
| dll100.zst3 mt8 | 3001, 3009 | 1731, 1710 | -42% |
| dll100.zst3 mt16 | 3057, 3078 | 1719, 1709 | -44% |
| skewed.zst9 mt8 | 1056, 1039 | 649, 637 | -38% |
| skewed.zst9 mt16 | 1048, 1057 | 654, 630 | -38 to -40% |
| text.zst3 mt8, mt16 | 11686, 11688 | 11698, 11700 | flat |
| skewed.zst19 mt8, mt16 | 2397, 2409 | 2430, 2430 | flat |

The attribution on skewed.zst9 mt8, a 4000 ms budget with per-iteration medians of 30.3 against 51 ms and therefore 132 against 78 iterations, puts the placed stage-B executor at 118M cycles per iteration against the staged executor's 71M while copying fewer bytes, and the scatter itself at 62M cycles per iteration on the workers, about 1.24 cycles per literal byte, the short-run byte-copy rate. On json the whole-process instruction count fell 13 percent while the mt8 median fell 33, so the removed copies returned as scatter work and serial-stage stalls. Restart-poor skewed.zst9 also carried the scatter on its critical path, because its second segment could only scatter after the first segment's staging published the start.

The falsified premise is the pairing break, the same mechanism the flat-path entry under Memory layout records for single-thread decode: the staged literal copy is load-bearing as the wildcopy repair, and replacing it costs a per-sequence repair plus a parallel re-copy of the same bytes. The one variant left open, exact-tail match copies with no repair at all, buys clean placement at the 30 percent long-match copy tax the copy-kernel falsification already prices against text. Reopening needs a placement whose literal runs sit outside every wildcopy overshoot path.

### MT in-dst zone staging

The idea was the MT port of the ST in-dst literals staging: place each segment's staged literals inside the output buffer instead of the scratch staging vector, so stage B's literal copies read lines stage A just wrote and stage B's final writes for segment i+1 hit the lines segment i's zone warmed. The placement itself is sound, and the collision analysis that proved it is worth keeping: a zone for segment i sits at `anchor_i + 16` with `anchor_i` the sum of every predecessor's published exact span or its header bound plus this segment's own bound. The header bound, one `min(window, 128 KiB)` per compressed block, upper-bounds the span stage A later publishes by the same cap stage A itself enforces, so a worker can compute the anchor before any predecessor finishes, reading the published span when it is there and the bound otherwise. Folding the segment budget into the executor's wild limit makes every stage B store land below the next segment's cursor, which clears the zone above it, and a compare-and-swap watermark keeps concurrently reserved zones disjoint. The last segment, and every segment whose zone cannot fit the output region, falls back to scratch staging, the same tail fallback the ST gate has. The full implementation passed the paranoid, debug and release suites, mtcheck over corpus and big, the corrupt smoke and the 45078-case parity sweep with MT arms 2, 4 and 8, byte-identical by construction.

Engagement and the wall shapes it met: json.zst3 mt8 places about 14 zones staging about 1.2 MB per 32 MiB, because json averages 0.63 literals per sequence and its MT staging round-trip is dominated by the staged sequence vector, so the literal half the placement moves is about 4 percent of the bytes. dll100.zst3 places about 34 zones staging about 53 MB per 100 MiB, over half its output. text.zst3 places none, its segments sit below the 16 KiB literals floor. skewed.zst19 places none for the capacity reason: its two 16 MiB segments each carry about 14 MiB of literals, which cannot fit above the cursor pad inside a content-sized slice.

The locked interleaved A/B, four position-balanced rounds per side against base a64c38c0, read:

| cell | base | zones | delta |
|---|---:|---:|---:|
| json.zst3 mt8 | 3158 | 3091 | -2.1% |
| json.zst3 mt16 | 3208 | 3172 | -1.2% |
| dll100.zst3 mt8 | 3049 | 3049 | 0.0% |
| dll100.zst3 mt16 | 3123 | 3028 | -3.0% |
| skewed.zst19 mt8, mt16 | 2920 | 2919 | -0.1% |
| text.zst3 mt8, mt16 | 11818 to 11842 | 11753 to 11762 | -0.6 to -0.7% |

The attribution splits three ways. text places no zone at all and still loses 0.6 to 0.7 percent, which isolates a code-shape tax on the serial executor: sourcing the literal pointers through a per-block match on the zone and folding the budget end into the wild limit re-rolled `execute_blocks`, the same re-roll class the ST port avoided with the out-of-line twin. dll100 carries the mechanism over half its output bytes and reads 3 percent slower at mt16 while staying flat at mt8, so beyond the tax the placement's own effect is worker-count dependent and negative where staging runs furthest ahead: the zone stores leave dirty lines in the staging workers' private caches, and stage B's writes then pay cross-core ownership transfers where the scratch path pays write-allocate fills into lines the pooled staging buffer, reused across segments and calls, had kept cheap and local. The zone also replaces one reused staging buffer per worker slot with a virgin region per segment. json never had the literal-byte disease to cure, and skewed, the one shape that does, cannot fit its zones at all.

The falsified premise is the transfer of the ST mechanism: on ST the same core decodes the literals and then writes the output, so the staging warms exactly the lines the executor stores into. On MT the staging core and the executing core are different by design, and the warmth becomes a cross-core liability. Reopening needs the warmth to be same-core or cache-clean by construction, such as a stage A pinned to the consumer core, which the serial stage B design forbids, or a literal-byte-dominated wall with segments small enough to fit their zones, a combination the current corpus and the content-sized slice do not produce together.

### Tail prefetch of the next segment's staging

The idea was to overlap the consumer's first reads of segment i+1's staged streams with the executor's drain of segment i: entering each segment's final block fires a hook that peeks the next segment's slot without blocking and issues T0 prefetches over the first 16 KiB each of its staged sequences and literals. A peek at an empty slot skips, and a contended lock means a staging worker is still writing there. Correctness is free by construction, and mtcheck over corpus, the release and paranoid suites and clippy stayed green.

The locked interleaved A/B, two rounds per side against base 91191a7d, read:

| cell | base | prefetch | delta |
|---|---:|---:|---:|
| json.zst3 mt4 | 2941 | 3014 | +2.5% |
| json.zst3 mt8, mt16 | 3154, 3188 | 3184, 3201 | +1.0, +0.4% |
| json.zst9 mt4 to mt16 | 2909 to 3357 | 2912 to 3371 | within 0.5% |
| skewed.zst9 mt4 to mt16 | 1060 to 1062 | 1059 to 1060 | flat |
| dll100.zst3 mt4 to mt16 | 2840 to 3100 | 2854 to 3066 | +0.5 to -1.1% |

The one cell past 2 percent, json.zst3 mt4, read +0.9 on its adjacent round pair and sits inside that cell's 2571 to 2969 historical spread, while the untouched single-thread json control itself moved +1.5 in the same runs. The lever stays below every landing bar.

The falsified premise is a latency term in the stage-B wall that prefetch could hide. The padding probe the same day measured the wall as proportional to staged bytes moved (tables in [decoding](../perf/decoding.md)), and prefetch moves no bytes: the 16 KiB head warm-up covers 0.13 percent of json's 12.7 MB per-segment sequence stream, and the fill would draw on the same L3 bandwidth the executor and the staging workers already share. Reopening needs a staging source that sits in DRAM at consume time, so a real miss depth exists to pull forward; the current pool keeps staged segments one hop behind the consumer.

### Packed staged-sequence records

The idea was to shrink the staged record from the 12 B `Sequence` triple to 9 B, cutting the sequence stream the padding probe prices at 36 to 67 percent of stage B's round-trip by a quarter.

An 8 B record is impossible before any measurement. The staged offset needs the whole u32: both stage-B executors validate an offset against the frame position and never the declared window (`execute_blocks` and `exec_staged_end` in decoding/mt.rs), so a frame with more than 4 GiB of output makes every wire value up to OF code 31's 2^32-1 resolve legally. The window bounds, the 2^27+1 default and the 2^31 absolute ceiling behind `set_max_window_size`, would allow a narrower field only if validity tracked the window. ll tops at 131071 and ml at 131074, the last entries of the LL and ML code tables in sequence_section_decoder.rs, so the three fields need 17+18+32 = 67 bits and no 64-bit layout holds them.

The 9 B form packs of:32 | ll:17 | ml_lo:15 into one little-endian u64 and ml's top 3 bits into the ninth byte. Stage A pays the pack inside the staging decode loop, and the serial executor loop, the match-byte accounting and the piece validator unpack per record. The debug, release, no-default-features and paranoid suites, mtcheck over corpus and the full parity sweep stayed green, with wire-range checks on every pack under the paranoid profile's debug assertions.

The locked interleaved A/B, two rounds per side against base 91191a7d, read:

| cell | base | packed | delta |
|---|---:|---:|---:|
| json.zst3 mt4, mt8, mt16 | 2962, 3156, 3194 | 2871, 3022, 3028 | -3.1, -4.2, -5.2% |
| json.zst9 mt4, mt8, mt16 | 2908, 3289, 3350 | 2825, 3188, 3238 | -2.8, -3.1, -3.4% |
| skewed.zst9 mt4, mt8, mt16 | 1056, 1059, 1061 | 995, 998, 996 | -5.8, -5.8, -6.2% |
| dll100.zst3 mt4, mt8, mt16 | 2841, 3046, 3086 | 2774, 2943, 2998 | -2.4, -3.4, -2.9% |

The single-thread controls held within 0.7 percent, and a third packed-side round landed in the same band. Every mt cell loses beyond the 2 percent bar with both rounds consistent, so the record stays out of the tree.

The mechanism, read jointly with the padding probe: staged bytes are causal, since padding 12 to 24 B costs 8 to 14 percent wall at the implied stage-B bandwidth shares, and the 9 B cut buys that term back at about 2 to 4 percent. The unpack pays against it on the serial executor's critical path, one unaligned u64 load plus a shift-mask chain plus the ninth-byte merge per sequence where the flat form reads three aligned u32 fields, and the pack taxes stage A's own staging rate, which owns skewed's wall. The ALU term exceeds the bandwidth term on every cell, and skewed, whose bandwidth share is 0.12 to 0.15, loses most. Among the tried forms the flat 12 B aligned u32 triple is Pareto-optimal.

Reopening needs a form that cuts staged bytes with zero per-sequence ALU on the serial loop, such as a batched SIMD expansion of 9 B records into L1-local scratch that keeps the executor's aligned per-sequence loads and loop shape unchanged.

That form was built on 2026-11-04 and falsified in three shapes against base 7a275c84, locked and position-alternating. The expansion is an AVX-512 VBMI pass over 32-record batches (five 64 B window loads, six `vpermi2b` with lane-uniform `vpsrlv` and AND fixups) filling a `Sequence` scratch the executor then walks at the flat form's own loop shape; its measured cost is 0.5 to 2 percent of cycles. Stage A kept the base staging loop's store shape into a 16 B-stride worker-local flat buffer, with the pack as a separate per-block pass, scalar or vector (two masked `vpermi2b` per 8 records, OR-merging the shared byte 6).

The first readings, -11 to -17 percent on json and dll100 and -29 to -31 on skewed with flat single-thread controls, traced to an implementation pitfall rather than the mechanism: the packed staging entry called `SeqDecoder` without the BMI2 `target_feature` wrapper, so the staging loop compiled to the `%cl` shift form at +39 instructions per sequence. Any packed staging path must ride the same wrapper as `decode_sequences_into` did, and the wrapper needs `#[inline(always)]` on the body or it tail-jumps out of the feature context.

The repaired build's fixed-work instruction count on the skewed mtcheck workload read +3.8 percent, exactly the pack pass's own arithmetic, and the locked A/B still loses every mt cell, the best shape (vector pack, per-block expansion, single executor loop) at three to four rounds per side:

| cell | base | packed | delta |
|---|---:|---:|---:|
| json.zst3 mt4, mt8, mt16 | 2714-3188 | 2688-2886 | -0.9, -6.9, -9.5% |
| json.zst9 mt4, mt8, mt16 | 2920-3358 | 2606-3000 | -10.6 to -10.8% |
| skewed.zst9 mt4, mt8, mt16 | 1064-1066 | 904-918 | -13.9 to -15.0% |
| dll100.zst3 mt4, mt8, mt16 | 2776-3059 | 2498-2779 | -9.2 to -10.0% |

The single-thread controls held flat. The executor's inner loop disassembles to the same block structure as the flat form and its instruction count per decode is slightly below base, branch misses, dTLB and L1 misses are flat to better, and cycles per decode still rise about 50 percent on skewed: the loss is cycle-efficiency shaped, not instruction shaped. The bandwidth cut the padding probe priced never appears in any cell, stage A's flat write plus pack pass lengthens the staging phase restart-poor frames wait on, and no placement of the pack (in the decode sink, behind the loop, scalar, vector) and no expansion granularity (per 32, per block) recovered it. The representation side of the staged vector stays closed.

### NT-store staged writes above L3 scale

The idea was the research map's rider probe on the mid-epoch build: the staged set is write-once and read once by another core, so once it exceeds cache scale every temporal staged store pays a read-for-ownership nobody will ever read, and non-temporal stores delete that half of the write traffic. skewed.zst9's 75.1 MB and dll100.zst3's 93.3 MB staged sets clear a 32 MiB per-CCD L3, json.zst3's 26.7 MB fits and must keep temporal stores so the executor's reads stay cached.

The form measured on 2026-11-05: the pre-scan estimates each frame's staged set for free off the block headers it already parses (every compressed block's regenerated literals plus one 12 B record per sequence), a per-frame threshold arms the staged record stores above 32 MiB, and `ZSTDX_DEC_NT_STAGED=on|off` forces either arm for the A/B. The store form is three 4-byte `movnti` per record inside the staging decode loop, with an `sfence` on every segment exit including unwinds. Byte-identical by construction, since the store policy moves no byte and the fence drains the WC buffers before the slot publish: the paranoid, debug, release and no-default-features suites, mtcheck over corpus and big under both forced arms, a 200-round corrupt smoke on json and skewed under both arms, and the 45078-case parity sweep with MT arms 2, 4 and 8 under the forced and auto arms all ran clean, and a scan-estimate unit test pinned the estimate against exactly what staging wrote.

Two locked position-balanced interleaved A/B sessions, five rounds per side each at a 1000 ms per-cell budget, read medians of MiB/s:

| cell | temporal (s1 / s2) | nt (s1 / s2) | delta s1 / s2 |
|---|---:|---:|---:|
| skewed.zst9 mt8 | 1700 / 1688 | 1684 / 1683 | -0.9 / -0.3% |
| skewed.zst9 mt16 | 1727 / 1685 | 1680 / 1686 | -2.7 / +0.1% |
| dll100.zst3 mt8 | 3007 / 3049 | 2981 / 2990 | -0.9 / -1.9% |
| json.zst3 mt8 (forced off-threshold) | 3105 / 3155 | 3052 / 3082 | -1.7 / -2.3% |
| text.zst3 mt8 | 11697 / 11639 | 11679 / 11725 | -0.2 / +0.7% |
| skewed.zst19 mt8, mt16 | 6543, 6545 / 6495, 6523 | 6541, 6534 / 6512, 6514 | flat |

The single-thread controls held within 1.4 percent in the first session and 0.6 in the second. A third session that ran beside unlocked co-tenant build load (off medians depressed about 10 percent, spreads to 5.6) read the same direction larger on skewed, -2.6 and -5.6 percent, and is excluded from the table as a load artifact. No cell gained in any session: the qualifying skewed.zst9 read flat under both arms, the other qualifying cell dll100.zst3 lost 1 to 2 percent in both sessions, and the forced arm lost 1.7 to 2.3 percent on the L3-fitting json — the threshold's population belongs on temporal stores. The kill condition, no skewed gain under either arm, is met in both sessions, and the record stores stay temporal in the tree.

The mechanism, on the R96 wall attribution: skewed.zst9's mt8 wall is 70 percent serial execute plus a 3 to 4.5 ms first-batch staging tail, and the NT form pays on both terms. Temporal staged stores absorb into the writer's L1/L2 and leave dirty lines the execute reads back from the CCD's shared L3 — the same cross-core warmth the in-dst-zones entry priced, where the pooled scratch buffer's write-allocate fills stay cheap and local. NT stores bypass that absorption, so the staging tail's write stream runs at WC rate inside the critical path, and the execute then reads every staged byte from DRAM instead of the L3 window a backpressure-bounded set of recent segments occupies. The RFO the stores delete was mostly L3-served on the reused pooled buffer, so the saving never covers either cost. Reopening needs a form that keeps the execute's staged reads cache-served while cutting only true DRAM ownership traffic — the same cache-clean staging warmth edge the in-dst-zones entry names.

### Same-CCD staging affinity

The idea was the research map's last open MT-decode wildcard. The in-dst-zones falsification lost through cross-core ownership transfers and named cache-clean warmth as its reopen condition, and thread placement buys that warmth without touching buffer geometry: place the stage-A pool workers and the stage-B caller on one CCD, where Zen4 shares one 32 MiB L3 among eight cores, so json.zst3's 26.7 MB staged set fits the CCD L3 and the executor's staged reads share a cache with the workers that wrote the lines. dll100.zst3's 93 MB staged set does not fit and rides as the control. A codec library must not pin threads, so the probe ran as an opt-in knob on a throwaway build that was never landed.

The form measured on 2026-11-06: `ZSTDX_DEC_SAME_L3=1` pins the decode caller to its own L3 domain, the sysfs `shared_cpu_list` of the L3 behind the lowest CPU in the caller's mask, for the duration of `decode_parallel` and the frame-lane driver, saving and restoring the caller's mask around each call. The pin happens before the first pool lease, and a spawned thread inherits the spawner's mask, so the leased stage-A workers and the frame lanes land on the domain with the pool never learning about placement: a /proc sample inside a json.zst3 mt8 cell read all nine threads, the caller and eight workers, at mask 0-7,16-23 on this 16-core, 2-CCD box. mtcheck over corpus and big under the armed knob read ALL OK, so the probe decoded byte-identically; the piece executor rides `ZSTDX_MT_RAMP_BYTES` and stayed out of the probe.

Two locked position-balanced interleaved A/B sessions, five rounds per side each at a 1000 ms per-cell budget, the same binary with the env flipped, read medians of MiB/s:

| cell | plain (s1 / s2) | armed (s1 / s2) | delta s1 / s2 |
|---|---:|---:|---:|
| json.zst3 mt8 | 3045 / 3056 | 3051 / 3058 | -0.6 / +0.0% |
| json.zst3 mt16 | 3091 / 3093 | 3105 / 3102 | +0.5 / +0.3% |
| dll100.zst3 mt8 | 2927 / 2992 | 2923 / 2984 | -0.2 / +0.7% |
| skewed.zst9 mt8 | 1673 / 1657 | 1673 / 1667 | +0.0 / +0.5% |
| multi.zst3 mt8 | 8939 / 9324 | 8858 / 9378 | -0.9 / +0.5% |

Every single-thread control's pair-delta median held within 0.4 percent, json +0.2 and -0.1, dll100 -0.2 and +0.0, skewed +0.0 and -0.3, multi -0.2 and -0.1, with the individual pairs carrying the known st drift bands that the position-balanced medians cancel. The kill condition fires: no armed mt cell reached +2 percent in either session, the best reading being dll100.zst3 mt8 at +0.7 against -0.2 across the two, and the L3-fitting target json.zst3 stayed inside plus or minus 0.6 on both its cells. No control regressed beyond the noise band either.

The mechanism: the placement succeeded and bought nothing, because the two halves of the round-trip price the way they do without placement. The staged reads the lever targeted were already cache-served in the default arrangement — the NT-store entry's attribution: temporal staged stores leave dirty lines in the writer's CCD L3, and the cross-core read is a fabric snoop at near-L3 rates, not a DRAM access — so same-CCD placement only deletes an inter-CCD hop on snoops that were already cheap. What placement cannot create is residency: the concurrent streams, eight workers' staging writes plus the executor's 33.6 MB of output write-allocate fills on json alone, still evict the lines between each staging write and its staged read on one L3 exactly as they do across two, and arming additionally concentrates every stream into a single 32 MiB L3. The non-fitting regime moves nothing either, because lines already evicted to DRAM at consume time read at machine-shared DRAM bandwidth in both arrangements.

The falsified premise is the wildcard's pricing: the bandwidth-bound stage-B share of 0.21 to 0.40 was read as cross-core transfer cost that placement could delete, but the transfers the staged reads actually pay are fabric snoops, and the warmth the placement promises is the same warmth the NT-store and in-dst-zones entries already measured as not surviving the concurrent sweep. Reopening needs a wall term that prices at inter-CCD link bandwidth, such as a multi-socket or distant-cache topology where the snoop is not near-local, or a payload whose staged set fits the L3 while its competing sweeps do not. On this box the knob bought nothing, so it was not landed and the probe build stayed throwaway.

### Head-ramp segmentation for the first-batch staging tail

The idea was the R98 map's proposal 6. The R96 probe left the restart-poor mt walls with a first-batch staging tail, 1.9 to 4.5 ms of consumer wait behind the first lease's staging, and nothing prices the first cut at the target multiple, so the planner ramped its head: the first cut targeted a 128 KiB input floor, the target doubled per cut up to the regular segment size, every cut stayed on a block boundary with the mid-epoch priming handling each start, restart snaps kept their 1.5x rule against every ramped target, and sub-MT-floor inputs kept the plain grid so the piece-regime fallbacks never flipped engagement. The unit tests covered the ramped ladders, the snap edge cases and the fold-class priming, and staging stayed byte-identical by construction.

The probe ran first and named the mechanism the map predicted: the first-lease wait is staging latency. At skewed.zst9 mt8 the warm first-lease wait read 2358 µs at the 1.14 MiB first cut, 589 µs at a 256 KiB head and 214 µs at a 128 KiB head, with the pool component at 0 to 4 µs and the handoff at 2 to 6 µs, linear in staged bytes. Pool pre-warming had nothing to clear.

The kill came from what the wait does after the head. The consumer executes skewed.zst9 at about 2.4 GB/s of output, the recorded 13.7 ms execute sum, against a per-worker staging rate of about 1.0 GB/s, so it drains the ramped head in under half the time staging needs for the next regular segment and the wait relocates: at mt8 the per-call consumer wait stayed in the 1.0 to 2.7 ms band across both probe sessions against 2.4 to 2.5 ms unramped, distributed behind the first regular segments, and at mt16 the median wait sum grew from 1868 to 4084 µs, with the restart-snapped 3.4 MiB segment alone waiting a 3412 µs median against under 300 µs unramped. The head also moves the consumer's exec start from t+2.4 ms to t+0.3 ms, so the whole frame's execute runs under the staging workers' write traffic, and the ramped grid adds up to four segments of fixed machinery per wave. skewed.zst19, whose consumer executes at memcpy rate off literal-dominated staged bytes, never catches up and keeps the whole head saving: no ramped segment's median wait exceeds 300 µs, the first-lease wait fell from 895 to 336 µs at mt8 and the exec sum rose only 0.36 ms.

The locked position-balanced interleaved A/B, eight rounds per side at a 1000 ms per-cell budget against base 2cb271d2, read:

| cell | base | ramped | delta |
|---|---:|---:|---:|
| skewed.zst9 mt4, mt8, mt16 | 1645, 1727, 1709 | 1450, 1631, 1492 | -11.9, -5.6, -12.7% |
| skewed.zst19 mt4, mt8, mt16 | 6112, 6530, 6540 | 6394, 6741, 6632 | +4.6, +3.2, +1.4% |
| json.zst3 mt8 | 3135 | 3116 | -0.6% |
| dll100.zst3 mt8 | 3011 | 2985 | -0.9% |
| text.zst3 mt8 | 11692 | 11700 | +0.1% |

The json, dll100 and text controls held flat, and the single-thread controls held inside their bands, json, dll100 and text at +1.1, +1.3 and +0.3 percent, the skewed st cells reading the known bimodal drift whose base-side skewed.zst9 rounds spanned 901 to 979 MiB/s. The map's kill conditions fired together: mt16 loses to mt8 on the ramped grid, 1492 against 1631, and the skewed.zst9 cells lose far past the two percent bar at every worker count. The ramp was reverted; the probe build and the A/B binaries stayed throwaway.

The falsified premise is the first-lease reading of the tail. The tail is a first-wave rate term: it persists until the consumer's exec clock falls behind the staging pipeline's, so a head cut pays only on staging-latency-bound shapes, skewed.zst19's class, and converts to staging-write contention on exec-bound shapes, skewed.zst9's sequence-dominated traffic. Reopening needs a head that keeps the consumer from catching up, such as a mix- or worker-scaled ramp with its own probe, or a grid whose first regular segments shrink to the exec-staging crossover.

The row's registered reopen condition ran the same day as a per-frame pre-scan gate. The volumes the gate needs cost nothing to record, the scan already parsing every block's literals and sequence section headers: RestartProbe carries the regenerated-literals bytes and the sequence count, and a frame arms the ramp when its staged literals volume at least equals its staged sequence records at 12 B each, a staged-volume literals share of one half, on inputs over the MT floor only. The corpus prices the threshold with a wide gap: the armed side reads skewed.zst19 at a 0.989 share, 33.39 MB of literals against 30 817 sequences, and skewed.zst3 at 0.563, and the gated side reads json.zst19 at 0.256 max, dll100.zst3 at 0.232, json.zst3 and json.zst9 at 0.05, text at 0.032 to 0.072, skewed.zst9 at 0.027, and zeros and random at the floor. Unit tests covered the gate's shape and MT-floor separation and the ramped planner, the bulk and stream dump ladders read diff-empty against base a3878a1d, and mtcheck's corpus, big and corrupt ladders held; staging stayed byte-identical by construction.

The locked position-balanced interleaved A/B, eight rounds per side at a 1000 ms per-cell budget against base a3878a1d on a freshly built candidate, read:

| cell | base | gated | delta |
|---|---:|---:|---:|
| skewed.zst19 mt4, mt8, mt16 | 6146, 6525, 6526 | 6392, 6793, 6640 | +4.0, +4.1, +1.7% |
| skewed.zst3 mt4, mt8, mt16 | 2820, 2964, 2920 | 2888, 3029, 3024 | +2.4, +2.2, +3.6% |
| skewed.zst9 mt4, mt8, mt16 | 1628, 1714, 1704 | 1457, 1540, 1536 | -10.5, -10.1, -9.9% |
| json.zst3 mt8 | 3158 | 2942 | -6.9% |
| dll100.zst3 mt8 | 3022 | 2891 | -4.3% |
| text.zst3 mt8 | 11680 | 11700 | +0.2% |
| skewed.zst19 st | 2942 | 2872 | -2.3% |
| json.zst3, dll100.zst3, text.zst3 st | 2004, 1674, 11964 | 2020, 1688, 11967 | +0.8, +0.9, +0.0% |

The skewed st cells read the known bimodal drift, the base side spanning 903 to 980 MiB/s, and an earlier session on a since-rebuilt candidate read the same deltas within a point, so the pattern is stable across builds.

The gate's own arithmetic held: the armed class reproduced the head saving, skewed.zst19 at +4.0, +4.1 and +1.7 and skewed.zst3 at +2.2 to +3.6 percent, and the exec-bound class never armed, json, dll100 and skewed.zst9 keeping byte-identical segment plans. The kill came from the carrier. The gated-off cells lost anyway, skewed.zst9 at 10 percent at every worker count, json mt8 at 6.9 and dll100 mt8 at 4.3 percent, while the same shapes at one worker stayed flat, and perf on skewed.zst9 mt8 reads identical instruction counts per iteration, the raw totals tracking the completed iterations at 0.918 against the 0.90 throughput, with cycles per iteration up 11 percent: the same instruction stream stalling harder under the workers' shared memory contention. The bisect pins the carrier at the probe record itself: a variant holding only the two dead fields, gate and ramped planner removed, lost skewed.zst9 mt8 at -9.4 and json mt8 at -5.8 percent in a four-round-per-side locked A/B, the same cells the full extension lost at -10.1 and -6.9, so the layout tax is the RestartProbe growth, not the gate or the planner. The release codegen is single-CGU, so extending mt.rs re-lays-out the module's functions in the binary, and the staged loops' new placement costs the contended mt pipeline what the gate saves the armed class. The zst19 st cell is the ramp's own cost, not the layout's: the gate as built carries no worker term, so the armed class ramps at one worker too, where the extra segments' fixed machinery has no parallel fill behind it.

The falsified premise of the reopen is that a shape gate could fence the ramp's cost. The cost that fenced the landing is the extension's own code: two probe fields and a few lines of planner arithmetic re-price the contended staged loops 4 to 10 percent on this machine no matter what the gate arms, and no source-level mechanism holds binary placement. The tree reverted, and the reopen condition tightens: the scan-side volumes need a placement-neutral carrier, their own compilation unit at minimum, before the gate's arithmetic can be retested, and the gate needs the worker term so the armed class does not pay the ramp at one worker.

The tightened condition ran on 2026-11-05 and the ramp landed: the volumes accumulate at plan time off the block-header parse the pre-scan already runs, `RestartProbe` untouched, the gate carries the worker term, and the locked A/B held the armed gains with every gated-off cell and single-thread control flat, [decoding](../perf/decoding.md).

### Fixed-offset ramp at job starts

The idea was to suppress matches whose offset sits below a 4-64 KiB floor near MT job starts, so decode pieces never wait on near-boundary reads. The piece-pipeline ceiling stayed at about 1.0-1.14x at every floor. The binding constraint is a crossing read's depth below the cut, computed as `start - src`, and the offset does not matter. A piece can start a copy the moment its source range is published, and a deep source unblocks it regardless of the match's offset size. An offset floor suppresses the wrong set, namely large offsets whose sources are deep and harmless, and leaves shallow-depth reads untouched, where any offset with a source just below the cut qualifies. The depth-semantics ramp, where crossing reads must reach at least D below the job start, is what works. It is landed and env-gated, tracked as todograph item 1.

### Ramp gate only at probe acceptance

The idea was to emit the ramp gate only at probe-acceptance sites and let backward match extension run to the window floor. The executor-truth guarantee audit found shallow crossing reads at job starts whose probe was in-job, with ml 12-23 at depths 400-2200. Backward extension is a covert leak. It walks source and match back in lockstep at constant offset, so a match probed in-job extends its source across the job start at shallow depth without any probe seeing the crossing. All 9 extension points need the gate's floor, and the floor is piecewise. An in-job source must stop at the job start, because extension is contiguous and passing the boundary drags the source through the whole forbidden band, and an extension that dies inside the band emits an illegal read. An already-deep source extends freely because it only gets deeper. A uniform `start - D` floor both allows the illegal band for in-job sources and disables extension for deep ones.

### Piece watermarks for stage B

The idea was to cut staged output into pieces at block or segment boundaries, track per-segment produced watermarks, and gate pieces per sequence on the exact source range they read. The implementation included exact symbolic reachback analysis, repcode transform chains for piece init states, and an abort and error protocol, and its output was byte-correct. On 64 MiB solo json.zst3 the pieces ran concurrently but completed in a serial chain about 8.5 ms apart, each one piece of unblocked work. mt4 reached 1.23x against the serial-B design's 1.47x, a net regression, and skewed.zst9 reached 0.90x.

The data serializes stage B. A piece's progress at x needs every source of its executed prefix published, and the binding constraint is the shallowest crossing read. The first sequences after any cut read just a few hundred bytes below it, through nearest-match offsets and repcodes, so piece k starts only when piece k-1 is nearly complete. Piece starts stagger by about the minimum offset of 400 B, not by the window. Deepest-read-early cut selection cannot fix this, because shallow reads with offsets around 100-400 co-occur in every early prefix. The deepest read per piece is about the window at p50, json 2 MiB and skewed 4.1 MiB, but shallow first reads always accompany it. B-parallelism for typical match streams is closed unless the encoder guarantees a deep-offset ramp at cut points.

The premise was spent on 2026-09-16. The ramp landed, and the piece-parallel stage B landed with it under the env pair `ZSTDX_MT_RAMP_BYTES` with measured engagement, reaching json.lvl3 mt8 3.2x serial-B as recorded in [mt-stream](../perf/mt-stream.md). This entry's mechanism of arbitrary cuts with live per-sequence gating stays falsified for ramp-less frames. Staging-buffer pooling landed in `3c850d3`, the zero-sequence block fix in `6fdc531`, and wildcopy staged execution in `65e4b98`.

### Plain-frame stage-B piece splitting (R140)

The idea was to cut a plain frame's serial stage-B execute into pieces, because the execute is the mt wall's largest term while the pool spends most of the call idle. Two boundary sources were priced. (a) A cheap first pass over a segment's staged sequences that sums output positions and resolves repcodes, so every piece boundary and the deepest read crossing it are known before execution. (b) The block lattice, whose accumulated output offset is already exact in the staged plan: `BlockPlan::out()` is stage A's own per-block accounting, so publishing block boundaries costs nothing.

The decomposition first, json.zst3 (33.55 MB out, 6.32 MB compressed, 2.12M sequences) over the fixed-slice entry, checksummed, medians of 10 to 16 decodes from a throwaway probe build that timestamps the stage-B consumer loop:

| term, ms | mt8, 16 segments | mt16, 25 segments |
|---|---:|---:|
| wall | 10.4 | 10.4 |
| serial stage-B execute, sum | 7.6 | 7.7 |
| inline xxh64 absorb | 1.6 | 1.6 |
| staging wait, sum | 1.1 | 1.1 |
| stage A CPU, all workers | 14.4 | 19.8 |
| stage A span, first to last staged | 6.5 | 4.0 to 5.0 |

The controls read the same shape: text.zst3 mt8 sits at 11.8 ms with 8.5 of execute and 1.7 of wait, skewed.zst9 mt8 at 22.2 ms with 16.0 of execute and 3.5 of wait. The serial execute owns 73 percent of a plain json cell and every worker-visible lever on it is already fenced, so the two boundary sources were priced against the `piecepipe` scheduler, which models exact per-byte source dependencies, unlimited lanes and free fine-grained publication:

| cut | crossing reads | per-piece min crossing offset p10 / p50 / p90 | piece-parallel vs serial at 8 lanes |
|---|---:|---:|---:|
| json.zst3 128 KiB | 51.0% | 117 / 134 / 370 | 1.001x |
| json.zst3 256 KiB | 40.8% | 118 / 133 / 265 | 1.001x |
| json.zst3 1 MiB | 20.2% | 118 / 128 / 375 | 1.000x |
| json.zst3 2 MiB | 10.2% | 118 / 138 / 382 | 1.000x |
| text.zst3 2 MiB | 5.9% | 34 / 141 / 535 | 1.000x |
| skewed.zst9 2 MiB | 31.9% | 462 / 2456 / 3430 | 1.001x |

The ceiling is set by publication, and boundary knowledge does not enter it. A piece's first matches read 100 to 400 B below its start, and those bytes sit at the end of the predecessor's range, so the predecessor must execute nearly its whole piece before the successor's first sequence unblocks. The interval ceiling `s/(s-o_min)` therefore reads 1.000x at every cut size, and a smaller cut only raises the crossing fraction, 10.2 percent of json's sequences at 2 MiB against 51.0 percent at 128 KiB, while the shallowest crossing offset stays in the same band. Stage A keeps wire offsets, so variant (b) still needs variant (a)'s pass for the depths, and that pass measured 2.9 ms on json.zst3, 0.18 ms per 2 MiB segment and 7.3 cycles per sequence at the box's 5.3 GHz boost, 28 percent of the cell's 10.4 ms wall. Both variants thus end at a 1.000x ceiling with their own cost in front of it, and no form was built; the frames that do unchain are the ones whose encoder guaranteed a deep-offset ramp at the cuts, the landed and env-gated `ZSTDX_MT_RAMP_BYTES` plus `mt_pieces` pair whose default arming is the operator's ratio decision.

Reopening condition: an encoder-side deep-offset guarantee at decoder-chosen cuts, which is proposal 9's arming decision and not a decoder change, or a decoder-side form that executes a piece's opening few hundred bytes without the predecessor's output, priced against the 73 percent of the plain-frame wall the serial execute owns.

### Deep-level ramp and decoder-only piece decode (R151)

The ramp cannot reach levels 17 to 19. `arm_ramp` refuses `Strategy::BtLazy` and `Strategy::Opt`, and levels 13 to 22 select those strategies, so `ZSTDX_MT_RAMP_BYTES` panics at level 19. The ramp was re-priced on its armable levels against the same frame generator. At worker count 8 and D=2 MiB with a 4 MiB job lattice, skewed level 9 read 16,782,957 B against 16,785,662 B stock (-0.016%), skewed level 3 read 17,411,187 against 17,479,083 (-0.388%), and the ratio sweep stayed within about 1.5% on the json cells. Text balanced lost 24% bulk and stream bytes, so a default arm also needs a class screen.

The decode wall on those armed frames does not justify that ratio risk. Level-9 skewed, serial-B against piece decode, read 3041 against 3117 at single-thread, 6419 against 4663 at mt4, 5526 against 5171 at mt8 and 5066 against 4890 at mt16 MiB/s. Level-3 skewed read 723 against 731, 2426 against 2765, 2819 against 3068 and 2669 against 2998 MiB/s; the mt8 gain is about 9% on a level whose stock wall is already low and whose armed ratio move is class-dependent. Level 19 cannot enter this arm at all.

The decoder-only alternative was built on a plain frame with no ramp. Pieces tile staged blocks at 128 KiB, with repcode history resolved at every cut, engagement counted at runtime, and a serial fallback over already-staged segments. The piece-pipeline ceiling on stock skewed.zst19 is 1.937x at 128 KiB and 1.439x at 256 KiB, with 25.5% of sequences crossing a 128 KiB cut. The direct executor reads external sources final before a piece starts, so it cannot use the pipeline's simultaneous source production.

On the stock cells, checksummed medians in MiB/s were:

| cell | serial-B | piece |
|---|---:|---:|
| skewed.zst19 mt4 | 6280 to 6390 | 6116 |
| skewed.zst19 mt8 | 6680 to 6880 | 6045 |
| skewed.zst19 mt16 | 6440 to 6590 | 5847 |
| skewed.zst9 mt4 to mt16 | 1499 to 1602 | about 1100 to 1300 |
| text.zst19 mt8 | 7508 to 7521 | 9400 to 10067 |

With checksum verification disabled, skewed.zst19 serial-B read 9.26 to 9.58, 10.42 to 10.87 and 10.34 to 10.92 GiB/s at mt4, mt8 and mt16, while the piece executor read 6903, 7602 and 7086 MiB/s. The crossing reads hit the piece-start boundary with shallow sources, so a piece waits for its predecessor's whole final prefix; the piecepath also spends worker time on stage B that the serial path leaves on the caller. Text gains because its high ratio makes stage-A staging cheap and its crossing sources deep, but skewed regresses at every target worker count. Smaller pieces raise the crossing fraction; larger pieces lower the ceiling. The tree keeps serial stage B as the default for plain frames.

Reopening needs a piece executor that copies a match from source chunks as their watermark advances, with the caller and workers balanced so stage A does not starve, and measured byte-exact parity under the 1000-case sweep. It also needs a ratio-safe screen before any ramp default on levels below 13.

### Ramp-armed piece decode as the shipped default

The idea was the R100 map's proposal 9: default-arm the deep-offset ramp on the level-3-class rows at D equal to the row window behind the head-class distinct-bar screens — a bar between 102 and 108 arming dll and holding text, json arming on its own measured bar — so the idle piece executor engages by default through its own measured validation and every zstdx level-3-class frame decodes piece-parallel. The row carried the operator's st-mt byte-identity decision, the frame-continuous `arm_ramp` extension ramping bulk ST and the pledged streams at the virtual job lattice the size or pledge derives; it was never built, because the row died on its own gates by arithmetic on the base tree, measured on 2026-11-06 at 8fadcf9d with the env-paired machinery and no lever build.

The dll size bar was recorded against a corpus and a gate both superseded. The recorded +0.00 percent dll cell at D=2 MiB predates the dll32 regeneration from the current store and the prefix-LDM depth leak the R101 chain fixed, which had let ramp-band LDM candidates through and priced the old dll cost near zero, [shapes](../bench/shapes.md). The stock-versus-`ZSTDX_MT_RAMP_BYTES` ladder re-measured at level 3 mt4, D equal to the 2 MiB row window, checksummed frames:

| shape | stock B | ramped B | delta |
|---|---:|---:|---:|
| dll32 | 4,607,550 | 5,224,071 | +13.381% |
| dll100 | 21,112,417 | 21,283,062 | +0.808% |
| json | 6,333,603 | 6,288,045 | -0.719% |
| text | 100,775 | 506,977 | +403.078% |
| skewed | 17,472,901 | 17,444,473 | -0.163% |

The row's +0.05 percent build gate rejects dll32 at every depth, the shapes ladder reading +0.962 percent at D=512 KiB, [shapes](../bench/shapes.md), so the dll arm has no D to land at. Bars a future map cites must come from the tree the row will run on.

The distinct-density screen arms the catastrophic classes it was meant to exclude. The shape taxonomy reads snapshot at 255 distinct symbols — above dll32's 145 and every candidate bar — at +468.405 percent at D=2 MiB, the one-offset period-in-band class with no surviving alternatives; mixed_text reads 39 at the head, arms under json's own bar, and its -0.198 percent global localizes to a text-class tail at +3.846; and the held text band's interior, src 97, md 61, csv 43 and html 53, reads within 0.5 percent at every depth, so the bar predicts cost in neither direction, [shapes](../bench/shapes.md). The recorded replacement is the per-job twin-distance spectrum over the incoming history span with an arming bar on the twin mass inside the (0, D+J] band.

The decode-gain gate no longer prices the win. The armed json frame, level 3 mt4-produced at D=2 MiB and the default arm's own output class, decoded on the current tree, serial-B against the env-paired piece executor:

| cell | serial-B | pieces | ratio |
|---|---:|---:|---:|
| mt4 | 2960 | 3605 | 1.218x |
| mt8 | 3008 | 4318 | 1.435x |
| mt16 | 3069 | 5028 | 1.639x |

A five-round alternating re-check at mt4 read serial medians 2909 to 2959, one 2567 outlier, against piece medians 3433 to 3548, a 1.20x median ratio, under the row's 1.4x-at-every-arm bar. The September margins, mt4 at 2.4x and mt8 at 3.2x serial-B, collapsed under the R90 execute port and the R96/R99 planner gains, which landed on the serial-B side while the piece cell's staging-to-completion phase holds it at its September absolute of about 3600 MiB/s: the piece lever gains only what the serial floor has not already taken.

The decode-side routing half cannot be content-blind. The piece machinery runs stage A to completion before any execute, the serial path's lost A/B overlap, and mis-routed stock frames pay it: measured under the env override on stock frames at mt8, text.zst3 read 11771 to 8600 MiB/s, -27 percent, and skewed.zst3 read 3032 to 2038, -33 percent. A wire-side screen separates the corpus classes — the union of the literals Huffman tables' covered symbols over the first four Compressed-literals blocks reads json 40, text 102, skewed 16 and dll 256, with zeros and random carrying no Compressed-literals block at all — but the wire cannot identify producer arming, and same-content stock frames, json.zst9 or the libzstd-produced json.zst3 that the corpus and the matrix dec-mt cells decode, would route and pay the barrier.

Row closed. Reopening needs the recorded twin-distance spectrum as the screen, the size bars re-priced against the current dll32 at every D, and the decode-gain gate re-measured against the landing tree's serial-B cells, this page's ratio table the baseline.

R105 (2026-11-08) ran the reopen checklist's items at fd3c6741 and the row keeps its closed verdict. The screen landed as the twinspect probe, the per-job twin-distance spectrum with a 1.0 percent damage-share arming bar calibrated over the 14 shapes plus dll100, every measured verdict matching the recorded size table, [shapes](../bench/shapes.md). The dll ladder re-read dll32 at +0.962, +1.733 and +13.381 percent at D=512 KiB, 1 MiB and 2 MiB, the stock frame at 4,607,550 B reproducing exactly, and dll100 on its 12.5 MiB lattice at +0.128 and +0.808 percent, byte-exact against the table above; the +0.094 and +0.443 the shapes calibration records is the earlier store snapshot's property, [shapes](../bench/shapes.md). The +0.05 percent gate rejects the dll class at every depth.

The decode gate re-read the armed json frame over two rounds, both decode paths in the R102 measurement's frequency band: the frame reproduces at 6,288,045 B, the -0.719 percent stock delta, the piece engagement counter confirms the armed frame engages while stock frames stay serial, and the single-thread control is flat.

| cell | round 1 | round 2 | R102 baseline |
|---|---:|---:|---:|
| mt4 | 1.209x | 1.207x | 1.218x |
| mt8 | 1.436x | 1.453x | 1.435x |
| mt16 | 1.623x | 1.628x | 1.639x |

The two rounds agree within 1.5 percent on every cell. The gate's verdict holds: mt4 reads about 14 percent under the 1.4x-at-every-arm bar, mt8 sits marginal at 1.44 to 1.45 and mt16 clears, so the mt4 arm is the binding failure, outside the noise band and stable across the rounds. Reopening now needs a mechanism that lifts the mt4 arm to the gate plus the operator's ratio decision on the st-mt byte-identity choice, neither with a recorded candidate, [research](../research.md).

### Block-level parallelism and speculation on the serial stage-B execute (R152)

Recorded 2026-12-16 (R152). The idea was to cut a plain frame's serial stage-B execute at the decoded block lattice and run blocks in parallel or optimistically, deferring cross-block matches and replaying their dependent bytes once the source range publishes, instead of executing whole segments in order. A throwaway `blockdag` subcommand in the `seq_dump` bench build measured the block-level dependency structure on `skewed.zst9`, `json.zst3`, `dll100.zst3` and `textreal.zst3`. The probe decodes each frame through the flat path, records the frame's actual decoded block output spans, and gates every run by asserting that the spans tile the output and that every executed match's resolved source bytes equal the output bytes (`out[src..src+ml] == out[match_pos..match_pos+ml]`). Repcodes are resolved by the single-thread decode itself. For every block it reports the crossing match count, the source depth below the block start (`Bstart - src`), the distinct predecessor fan-in, the coarse block DAG waves and the strict block-parallel schedule under exact rate-1 per-byte publication at unlimited, w8 and w16 lanes, plus the transitive external-dependent byte closure and the external source bytes a block would need prefilled.

The crossing and schedule measurements, all four frames at their actual decoded blocks:

| frame | out B | blocks (p50 size) | seqs | crossing matches / direct match bytes | first crossing local pos p50 | per-block min depth p50 (max depth p50) | fan-in p50 | DAG longest path / max per wave | strict block speedup unlimited / w8 / w16 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| skewed.zst9 | 33,554,432 | 256 (131,072) | 6,087,540 | 90.8% / 85.4% | 0 B | 23 (4,131,974) B | 32 | 255 blocks / 1 | 1.015x / 1.015x / 1.015x |
| json.zst3 | 33,554,523 | 257 (131,072) | 2,118,081 | 51.0% / 42.4% | 1 B | 25 (1,961,859) B | 15 | 256 blocks / 1 | 1.001x / 1.001x / 1.001x |
| textreal.zst3 | 33,554,432 | 262 (131,072) | 3,416,508 | 39.4% / 34.1% | 0 B | 17 (1,938,593) B | 15 | 261 blocks / 1 | 1.002x / 1.002x / 1.002x |
| dll100.zst3 | 104,857,600 | 1,756 (49,152) | 6,011,584 | 25.2% / 35.3% | 1 B | 44 (1,285,154) B | 8 | 1,279 blocks / 22 | 1.323x / 1.280x / 1.310x |

Crossing source depth `Bstart - src` across crossing matches reads p50 552,256 B (skewed.zst9), 213,421 (json.zst3), 112,364 (textreal.zst3) and 78,321 (dll100.zst3), maxima 4.19 MB, 1.97 MB, 2.05 MB and 2.06 MB. The binding statistic is the shallowest crossing read per block: p50 17 to 44 B below the block start, and the first crossing match starts at local output position 0 or 1 on three frames. Each block therefore opens on a match reading the tail of its predecessor, and the strict schedule serializes almost exactly: unlimited lanes read 1.001x to 1.015x on the three 32 MiB frames and 1.323x on dll100.zst3, whose 49 KiB blocks leave 10 percent of blocks without a shallow crossing (`min depth` p90 1,737,975 B) and produce the only parallel speedup, 1.280x at w8 and 1.310x at w16. The coarse DAG's worker-capped maximum parallelism is 1 block at w8 and w16 on the three 32 MiB frames and 8 / 16 on dll100 (wave 0 holds 22 blocks, then 4, then 1 per wave).

Speculation and prefix/dictionary copies were priced on the same per-byte dependency closure:

| frame | external-dependent output bytes | depends on prev 7 / prev 15 blocks | external source bytes in producer dependent set | unique external source bytes per block p50 | outbound closure all / next p50 | sampled inbound global closure (bytes, earliest byte) |
|---|---:|---:|---:|---:|---:|---|
| skewed.zst9 | 93.3% | 65.4% / 88.7% | 92.7% | 110,306 | 63.5% / 12.7% | block 225: 1,316,361 B (10.0x block), earliest 30 |
| json.zst3 | 94.3% | 82.7% / 94.3% | 93.6% | 55,383 | 56.6% / 36.3% | block 225: 1,273,438 B (9.7x block), earliest 0 |
| textreal.zst3 | 81.6% | 79.0% / 81.6% | 87.3% | 42,024 | 46.1% / 29.5% | block 257: 689,848 B (5.3x block), earliest 18 |
| dll100.zst3 | 65.4% | 39.2% / 42.3% | 75.1% | 8,212 | 32.6% / 12.0% | block 1096: 277,464 B, earliest 20,900,671; block 1753: 272,193 B, earliest 89,099,945 |

A prefix or dictionary copy cannot advance the handoff: the unique external bytes a block reads are 8 to 110 KiB per block and the first required bytes sit in the predecessor's last few dozen bytes, so copying them waits on the same tail production. Deferred cross-block matches free little work to hide under the wait: 65.4 to 94.3 percent of each frame's output bytes depend transitively on earlier-block bytes, 75.1 to 93.6 percent of direct external source bytes lie in the producer block's own dependent set, and only 5.7 to 34.6 percent of output bytes are independent. Re-executing a block's external sources from the frame start reproduces an ancestor closure several blocks large: sampled inbound closures are 5.3x to 10.0x the block's own output on the 32 MiB frames, each reaching back to byte 0, 18 or 30 of the frame, and 272 to 277 KB on dll100 reaching back 20.9 to 89.1 MB. The probe's unlimited-per-match free-literal dependency oracle collapses to 7,890 / 213 / 11,877 / 883,359 ticks, which shows match dependencies alone do not bound the block schedule; work per lane plus the dependent closure above is the achievable block-parallel ceiling, and that ceiling stays below the 1.5x bar on every cell.

Verdict: refused, no code lands. The strict block-parallel ceiling is 1.001x to 1.323x at unlimited lanes and 1.001x to 1.310x at w16, with the restart-poor target skewed.zst9 at 1.015x, and both the prefix-copy and speculative re-execution forms pay an external ancestor closure several blocks deep. The protected probe build stays at `/root/programs/fork/zstdx-targets/r152-decdep/r152-blockdag.patch`, its measured binary at `r152-blockdag.zstdx-bench`, and the four probe logs and per-block CSVs under `out/` (`skewed.zst9.log`, `json.zst3.log`, `textreal.zst3.log`, `dll100.zst3.log` and `*.blocks.csv`, whose columns carry the per-block crossing count, min/max depth, fan-in, wave and dependency bytes). Reopening needs an encoder-side deep-offset guarantee at block cuts, already served by the env-gated ramp and `mt_pieces` path on armed level-3-class frames, or a decoder-side block executor with dependency metadata cheap enough to hide behind the work and a copy path that does not pay the overshoot repair tax on deferred matches; the measured closure and independent-work fractions rule out an unramped block-parallel or speculative form on this corpus.

### Checksum on a concurrent hasher thread

The idea was a dedicated hasher thread, with stage B submitting each executed segment range to it through a queue, condvar and lag cap, plus a drain before vector growth reallocs and an unwind guard. On json.zst3 mt4 at 32 MiB solo, the times were 15.4 ms with no hash, 16.9 ms with a serial post-pass and 21-23.5 ms with the concurrent hasher. Instructions were identical, cycles rose 14% and task-clock rose 15%. Skewed went from 46-49 to 43-46, and text was unchanged because the work hides fully. A sync-only variant with queue handoff and no byte reads matched no-hash exactly.

Concurrent placement is shape-dependent. On json the decode working set of input, staging and output is about 75 MiB and already thrashes the 32 MiB L3. The concurrent 32 MiB output read stream then runs at per-core DRAM speed of about 6.6 GB/s, about 5 ms of CPU instead of about 1.6 ms L3-warm, and it degrades the decoder's own miss profile with decode CPU up 6%. The hash lands in the wall one for one. The protocol itself is free. The landed form is an executor-side inline absorb of the hot just-written ranges, giving json 2029 against 1871 at mt4, skewed 756 against 695, and text flat.

### Parallel chunked xxh64

Parallel chunked xxh64 with a merge is impossible by construction. XXH64's spec merge through `mergeAccumulator` only folds the four lanes of one state during finalization. The round function `round(acc, lane) = rotl31(acc + lane·P2)·P1` is not affine in `acc`, because rotl and mod-2^64 addition do not commute, so a stream's state after concatenating chunks A and B cannot be reconstructed from independently hashed chunks. There is no exact parallel XXH64 merge. XXH3 has one, but frame checksums are XXH64.

### Single-threaded checksum absorb placement

The row was the MT inline absorb's ST analogue: absorb each block's output the moment its body returns, while the bytes are cache-hot, instead of one pass over the whole frame at the end. The premise inverted before any build: all three single-threaded decode paths already absorb per block (`decode_frame_flat`, `decode_blocks_flat` and `decode_from_to` in `decoding/frame_decoder.rs` call `hash_bytes` on the block's output span right after the block body, dating to the flat-slice path of 2026-09-07), so the candidate is the landed form and the whole-frame pass the row expected does not exist in the tree.

The four placements were priced on 2026-12-08 (R133 lane H). The landed per-block pass reads 23.0M instructions per jsonreal.zst1 decode over one call per block, 0.686 Ir/B, and one constant 1.6 ms of wall per 32 MiB of output on every shape (checksummed against `--no-verify`, eight position-balanced interleaved rounds of `files`: jsonreal.zst1 2989 against 3508 MiB/s, jsonreal.zst3 3076/3630, json.zst1 2320/2630, json.zst3 2048/2281, text.zst1 8706/15385, text.zst3 11940/29749, dll100.zst1 1515/1637, dll100.zst3 1736/1898). A whole-frame end pass was built on the tree and lost 0.3 to 1.0 percent on jsonreal.zst1/zst3, json.zst3, text.zst3 and dll100.zst3 in eight position-balanced rounds at byte-identical output. A 32 KiB chunk granularity is the per-block form: a replay of the in-tree kernel over 32 MiB (best of 20 runs each) prices one whole-frame call at 1.600 ms, 118 KiB blocks at 1.605, an unaligned block length at 1.606, an L1-resident 16 KiB span at 1.620 and an L2-resident 118 KiB span at 1.583. A fold into the executor's literal and match write sites, the only placement that would make every read L1-hot, costs 8.2 ms per 32 MiB at jsonreal.zst1's census of 856K sequences at 35.6 match and 3.5 literal bytes per sequence, 5.1 times the per-block pass, because each call carries about 20 cycles of framing against those 39-byte spans.

The falsified premise is that the pass's cost is its memory side. Callgrind's cache model on jsonreal.zst1 bulk reads 521K D1 load misses per decode, 99.3 percent of the frame's 524K output lines, but 72 last-level misses, and the kernel replay runs at the same rate L1-resident as streaming (1.620 against 1.605 ms per 32 MiB): the absorb is bound by the xxh64 spec's two integer multiplies per lane, 16 per 64-byte iteration at about 16 cycles, and a probe copy of the loop with both lane multiplies dropped reads 0.61 ms per 32 MiB. No placement removes that work, and the reference pays the same kernel (23.1M instructions against its 32.5M, 8.5M cycles against 8.7M).

The MT inline absorb avoids double counting by construction, and the same discipline binds any write-site fold: `StreamingChecksum::absorb_executed` absorbs the executed output range of one segment, in segment order, after `execute_segment` returned and with the ranges disjoint; matches read earlier output and are never part of an absorbed range. A fold inside the executor must hash the sequence's stores (its literal run then its match run) and never a match source, or a byte copied N times would be absorbed N times.

Reopening condition: a checksum kernel that removes one of the spec's two multiplies per lane (the spec-exactness gate admits none, and the AVX-512 core is already falsified above), or a corpus whose literal and match runs average hundreds of bytes per call, where the write-site fold's framing cost would fall under the 1.6 ms it chases. The ST absorb's wall share on a slow decode is 8 to 18 percent and on a text-class decode 77 to 149 percent, which is where a kernel-level lever would have to land; placement cannot reach it.

## Fused loop structure

The batch and pipeline entries below were measured on the batched-read loop that the libzstd-shaped loop replaced on 2026-11-02. They split decode from execution, which the new loop keeps fused like libzstd, so they stay closed until a decomposition of the new loop says otherwise.

### Single pieces of libzstd's loop

From 2026-09 to 2026-10, four pieces of libzstd's sequence loop were landed one at a time on the batched-read loop, and each was recorded as falsified. The unconditional literal copy16 cut skewed misses by 62% and cost text 9.3%. libzstd's `ZSTD_seqSymbol` field-per-load entry cut 15.1 instructions per sequence while IPC fell about 1:1. Register-resident repcodes read json -2% and skewed +8% to 11%. libzstd's wildcopy issue order shrank the copy half and grew the decode half by spills. Every piece re-rolled register allocation inside one saturated loop and lost to the text-stream placement gate.

The whole structure, ported at once on 2026-11-02, won every dense shape by 14% to 51% with text ahead as well, as recorded in [dec-gap](../bench/dec-gap.md). The piece verdicts are withdrawn. A piece's loss inside a register-saturated loop says nothing about a structure that changes the live set as a whole.

### Batch processing split

Splitting the fused loop into decode-batch and exec-batch dual loops, in 3 variants, lost 15 to 21%. The intermediate Vec round-trip is not the bottleneck. Batch buffering breaks LLVM register residency and loses the fused out-of-order overlap.

### Two-stage batch pipeline

A two-stage batch pipeline with batch 16 and codegen fully on target gave cycles +9-15% and misses +14-30%. The interleaved decode and exec branch stream inside the fused loop carries the TAGE and BTB load, and splitting it into two pure streams destroys history correlation.

### Eight-deep sequence ring pipeline

The idea was libzstd's `ZSTD_decompressSequencesLong` model, with decode-ahead into an in-memory ring, match-source prefetch through a decode-side output cursor, and offset resolution moved to decode time. Two variants were built, an 8-slot store-after-exec and a 16-slot store-first so no decoded value crosses the exec body. The results were json.zst3 1380 to 1105-1231, or -11 to -20%, skewed.zst3 -4 to -9%, text.zst3 -1 to -4%, dll100.zst19 1350 to 1162-1233, and dll100.zst9 1536 to 1366-1433. The prefetch alone lost 5% on every shape, including far-match W19 dll streams. Zen4's hardware prefetchers and memory-level parallelism already hide the source-load latency, so two exact-address prefetches per sequence cost about 5% even 8 deep.

### Wide decode body in the staging loops

The idea was one window read serving the add-bits and the transitions, shared between the flat executor and the staging pass that `SeqDecoder::next` drives. Three shapes were built: a two-phase split body, an out-pointer result with a cursor-derived last-sequence flag, and a loop-local state direct call. The staging-loop codegen showed mid-loop pushes rising from 0 to 11, stack traffic from 35 to 102 operations, and bzhi gone. json mt2 on pinned dedicated cores read 1786 to 1195, or -33%, and SMT siblings 1491 to 628, or -58%. The staging loops carry their own output cursor, so a six-widths-six-bases live set spills there, and `decode_step` keeps the two-read split body.

## Branching and state layout

### Three FSE states in one word

Packing 3 FSE states into one u32 or u64 regresses. The pack and unpack land on the serial FSE chain and cost more than the spills they save.

### Bit-container forms

Two forms were measured on the batched-read loop. Carrying the raw container, so the read count folds the consumed offset and the reload is a pointer retreat plus a plain load, cut json instructions 2.1% and won json, dll and skewed by 1% to 4%, but lost text 3% to 5% wall reproducibly. A single bit cursor `u = N−57` replacing the `(ip, consumed)` pair read flat instructions and lost text about 3%. The raw-container form is libzstd's own reader, so on the libzstd-shaped loop the premise changed and the form is reopenable.

## Copy and hash kernels

### BMI2 conversion of the X2 4-stream loop

The premise was re-opened on 2026-11-02 because skewed.zst1 and skewed.zst19 decode is dominated by the X2 loop. The BMI2 instantiation cut the loop's instructions 9.9% on 1 MiB of skewed.zst1 literals, 6.90M to 6.22M Ir, by dropping the `%cl` staging move every lookup pays in the baseline form. Wall clock stayed flat within noise on every cell: the loop is bound by the four per-stream load-to-shift chains, and the staging move renames for free. The instruction cut stays landed, and further X2 instruction-diet work carries the same floor.

### Three-load X2 entry form under LLVM

libzstd's huf_decompress_amd64.S reads each X2 entry as three loads, the u16 pair value, the shift byte and the length byte, so the shift feeds shlx straight off its load and the per-stream chain is one cycle shorter than the packed-u32 read with its extract shift. The port kept the loads split under LLVM, and the stream cells isolated the form because the in-place block body of the same build touches only the bulk path: skewed.zst19 stream lost 3.6% and skewed.zst1 stream 2.4%, so the two extra loads per lookup cost more than the cycle they save. Reverted; the one-load form with its longer chain is the faster Rust shape. The verdict binds the compiler, not the shape: the 2026-11-04 decomposition showed the loop issue-bound at about 4.5 IPC, so the chain was never the lever, and the inline-asm stretch that later adopted the three-load shape won on instruction count, not chain length (see [perf/decoding](../perf/decoding.md)). The falsified part is asking LLVM for the three-load form.

### BMI2 conversion of the X1 4-stream loop

BMI2 conversion of the 4-stream X1 loop cut instructions 12.7% but cost json and skewed 2-3%. Front-end and code-layout effects eat the gains, and this loop at 1.42 cycles per symbol is at the theoretical limit.

### Copy-loop 32-byte pairing

A copy-loop 32-byte pairing rework with AVX2 copy32 dropped misses hard, json by 22%, but wall clock regressed. Halving misses is not a time benefit, and json-class workloads are not miss-dominated.

### Hand-rolled copy_inline

A hand-rolled `copy_inline` on the large-copy corpus moved memmove from 33% to 1.15% with zero end-to-end gain. Large copies are bandwidth-bound necessary work, which does not conflict with wildcopy succeeding on small-copy corpora.

### AVX-512 xxhash core

An AVX-512 vpmullq vector core for xxhash came out worse. The vpmullq latency of about 4 cycles breaks the serial chain, and twox's 4 chains already hug the scalar machine limit. The right answer is 8-chain scalar interleaving.

### Literal chunk schedules for the ST executor

The long-match falsification below binds about 112 KB tile matches at the about 10 B/c per-core L3 bandwidth ceiling. The ST executor's per-run literal copies on skewed.zst19 sit in another regime: 30.8K runs averaging 1084 B read 4.0 B/c on our loop against 14.2 B/c for libzstd's 16-byte chunk schedule at equal whole-decode instruction counts, so the binding resource was the output buffer's write-allocate fill stream, set up by staging literals in a separate buffer, and neither the loop schedule nor copy bandwidth could move it. A replay of the recorded run list put the landed 1x16 loop, libzstd's 2x16 wildcopy schedule, a capped 2x16 form, 32-byte chunk forms, memcpy fast paths and an AVX2 kernel all inside 44 to 59 ps/B. The tile-copy verdicts do not transfer to this site: no kernel can win while the fills bind. The falsified premise moved with the staging placement, which landed as in-dst staging through [dec-gap](../bench/dec-gap.md), and the fill-bound loop readings above predate it.

A 2x16 per-iteration literal chunk schedule, with the 15-byte overshoot discipline kept, was then measured in situ on the fill-bound build: skewed.zst19 gained about 3 percent and json.zst3 lost 4.5 percent wall at plus 0.99G instructions per 30 rounds, about 15 instructions per sequence, because the changed loop body re-rolled the fused loop's register allocation. After the in-dst staging landed, the loop no longer binds on skewed-class frames and the 1x16 form stayed. Reopening the schedule needs a shape whose literal copy stays instruction-bound after the staging move.

### Long-match wide-copy kernels

The long-match wide-copy kernels were re-evaluated under the long-match premise from [dec-gap](../bench/dec-gap.md). The earlier AVX2 copy32 and copy-loop pairing rows used json premises, and the new premise is text.zst3's 151 average 112 KB tile matches at offsets 256K-2M, which are 94% of match bytes. The candidates were libzstd's first-16-peel plus 2x16B per iteration overshoot schedule, 2x16B per iteration and 4x16B per iteration exact-backward-tail, AVX2 256-bit chunks, AVX-512 512-bit chunks, libc memcpy per match, and NT streaming stores at 16, 32 and 64 B with aligned peel. The kernels were replayed on the recorded executed-match trace over a frame-sized buffer, one kernel per process, in 4 interleaved rounds measured in ps/B over the offset-at-least-32 domain. The current 16B loop read 23.0, the libzstd schedule 22.2, or -3.5% copy-only and about -0.8% decode, the exact-tail variants 30.2-30.5, AVX2 48.3, AVX-512 32.0, memcpy 27.7, and NT 157-162, about 7x, where movntdq also needs a 16B-aligned destination and faults when unaligned. In situ the loop holds IPC 3.57 at about 10 B/cycle, the per-core L3 ceiling for the 2.3 MiB streaming window, while the issue ceiling would be about 21 B/cycle.

The long-match copy loop is bandwidth-bound at its ceiling, not latency or issue bound. No kernel converts into decode time, and the copy-tail family stays closed under the long-match premise.

### The length-specialized match-copy dispatch

The idea was to skip the wide kernel for short matches, since a match is at least 3 bytes and at most 16 bytes are copied per chunk: a peeled first chunk would let every match of 16 bytes or less run one unconditional 16-byte store with no loop entry. The copy *census* ([dec-gap](../bench/dec-gap.md)) puts that class at 9.6 to 12.9 percent of jsonreal's match bytes and 15.7 to 19.4 percent of its match trips, and at 82.4 percent of textreal.zst3's bytes and 88.1 of its trips, so the ceiling of any such form is the loop entry's 1 to 3 instructions per short match.

Two forms were built, both output byte-identical by construction (the same chunks are written; the wildcopy overshoot discipline is unchanged). The first peels the first chunk inside `wildcopy_match`'s wide arm and keeps the loop for the rest, the literal runs' own shape. The second confines the peeled arm to the streaming instantiations through the existing `HEADROOM` const generic, so the bulk instantiation's source path stays untouched. The instruments were the locked position-balanced interleaved `dec-st` A/B (eight rounds per side at 500 ms per cell over jsonreal and textreal, twice) and an interleaved fixed-iteration `perf stat` A/B at ten decodes per cell.

The unconfined form's signs split by caller shape and reproduce: bulk reads -0.41 to -2.78 percent ours against base, stream +1.65 to +3.71. At instruction level it pays +1.52 to +2.12 percent more instructions on the bulk instantiations and -1.93 to -4.05 fewer on the streaming ones, with the cycles tracking them (+0.31 to +1.18 percent bulk, -2.00 to -3.90 stream): the diff is a register-roll difference between monomorphizations of one function, not a cheaper kernel. The confined form makes that concrete, because its bulk source path is base's: bulk instructions come back identical (0.03 to 0.10 percent) while bulk cycles still read +0.38 to +2.77 percent, an identical-code control that prices the build-to-build placement band at up to 2.8 percent on these cells. With that control in place the confined form's streaming cells read +1.59 to +3.09 percent *slower* with +1.28 to +1.57 percent more instructions, so the unconfined form's streaming win belonged to the joint roll.

Reopening needs a short-match form that removes instructions from the instantiation it targets. The peeled arm does not: the store count, the load count and the trip count are the same, and the only removable work is the loop entry, which the same-instantiation instruction counts here show it does not remove.

### The zero-copy streaming hand-off

The idea was to eliminate the streaming drain's copy by letting the consumer read the executor's completed span in place: the streaming buffer's pending span `[start, end)` is contiguous inside the active generation, and a `BufRead`-shaped consumer could take `&buf[start..end]` and advance `start` at its next call. The generation lifetime does allow it, and this is the invariant a future form would rely on: the older generation is only retired inside `ensure_block_space_inner`, whose wrap gate fires only on a fully handed-out buffer (`start == end`), so every reader's cursor sits at or above `prev_origin` at every swap and the retired generation never holds a span a consumer is still reading.

The blocking fact is the consumer contract, not the ring. `StreamingDecoder` implements `io::Read`, so the bytes must be written into the caller's slice by definition, and the same is true of the FFI's `ZSTD_decompressStream`, whose whole contract is a caller-supplied output buffer. A slice hand-off is additive API surface that no timed cell reads: the matrix's stream cells are `Read` cells on both sides, and the reference pays the same copy. The census prices what the lever could reach: the drain copy is 3.0 to 5.0 percent of a stream decode's cycles on both sides, our excess over the reference is 2.7M instructions per 32 MiB (1.2 percent of the cell, from the R127 decomposition), and the wrapped-generation class, the other copy the drain form would have to leave alone, is 0.9 to 2.9 percent of the cycles. Not built; reopening needs a caller shape that reads a slice, which the field caller and the matrix cells do not.

### The distance-specialized overlap adjustment

The idea was to bound the overlap-adjustment copies statically: they exist only while the source and destination overlap, so a form that keyed the kernel off a per-block or per-segment distance class could drop the `overlap_copy8` adjustment and the 8-byte kernel's branch entirely for the classes that never reach them. The census refutes the premise on both real shapes: sub-16 *distance* matches are 687, 792 and 767 sequences on jsonreal zst1/zst3/zst9 (10.4, 9.4 and 9.9 KB, 0.03 percent of match bytes) in 1,518, 1,436 and 1,496 trips, and 2,596 sequences (17.6 KB, 0.06 percent) in 3,060 trips on textreal.zst3. Priced at the class's own work — the four-byte store sequence, the two table lookups and the 8-byte chunk loop — the whole class is 0.01 to 0.02 percent of a decode, and the selector a distance-specialized form would add costs a branch per match. No form was built.

## Table builds and entropy

### Further X2 and X1 Huffman loop work

Further X2 and X1 Huffman loop optimization was declared closed at about 0.75 cycles per byte, the same order as libzstd's hand-written asm, with no conventional path for SIMD bit-serial Huffman. The closure overstated the floor: the Rust X2 body ran 243 instructions per iteration against the reference asm loop's about 200 at equal IPC, so the loop was issue-bound and the instruction count was a real lever. The 2026-11-04 inline-asm stretch cut skewed l1 Ir 14.5 percent and closed the loop's share of the skewed.zst19 bulk gap, as recorded in [dec-gap](../bench/dec-gap.md). The X1 half of the closure stands: the X1 loop's BMI2 conversion lost 2 to 3 percent below, and it holds 1.42 cycles per symbol at the theoretical limit.

### Further FSE table-build work

Further FSE table-build optimization is closed. After the build moved from 4.9% to 1.9%, every individual item is below 4%.

The spread's shape was re-examined under the 2026-11-03 dll100 miss attribution, which left the FSE sequence builds at 0.26M misses per decode against libzstd's 0.17M for the same algorithm. The data-dependent trip counts are not a lever: the position sequence the spread walks is the wire format's own table layout, so any regrouping changes the decoded table. The low-probability arm's slice-width division, 7.8% of `build_decoding_table`'s samples, became a shift because `num_state_slices` is a power of two by construction, and a division-reference test pins every spread constant. The remaining excess is the wider store domain and the baseline pass: the spread stores one symbol byte into an 8-byte entry where libzstd writes a 4-byte one, and a second pass over the table computes the baselines the decode loop's multiply-add entry form consumes. Merging the passes or narrowing the entry would re-roll the sequence decode loops' contracts, the family the falsifications above close.

The closure's share premise no longer holds on the current tree. The R106 decomposition put callgrind Ir on both sides of the dll100 decode band: the sequence table machinery reads 94.7M Ir per decode at 54.4K per block against the reference's 41.6M at 23.8K, the Huffman rebuild chain 54.9M at 46.6K per build against about 17.8M at 15.3K, the wire work equal at 3,903 against 3,928 table rebuilds and 1,178 against 1,043 X1 rebuilds, and the combined cycle excess prices at about 5.5 percent of the dll100 decode wall against the miss-lump total of about 1.4, [research](../research.md). `build_decoding_table` alone reads 4.91 percent of samples, and the merge-or-narrow sentence above carried no measured A/B, so the family reopens under the index's own rule, new decomposition evidence first; the proposals and their gates are the R106 shortlist, [research](../research.md).

### Repeat-description table cache

A per-decoder cache of recently built entropy tables, keyed on the description bytes and the table kind so a repeat description reuses the built table, was falsified at its premise: the descriptions do not repeat inside a frame. A throwaway build instrumented every rebuild site of the one-shot single-threaded path, hashed the description bytes each rebuild consumed with the table kind and its accuracy log or table log, and counted per frame how many rebuilds receive a description byte-identical to an earlier one of the same kind.

- dll100.zst3 re-describes all three sequence tables in every one of its 1756 blocks, 3928 explicit descriptions and zero Repeat-mode streams, and only 123 of its 4028 rebuilds (3.1 percent) repeat an earlier description of the same stream, LL 51 of 1339, OF 32 of 1350 and ML 40 of 1339. Its 1178 X1 Huffman rebuilds repeat 5 times, 0.4 percent. The deeper levels use the wire's own reuse, 91/139/145 and 86/184/129 Repeat-mode streams at zst9 and zst19, and still read 3.0 and 2.7 percent repeats over their explicit descriptions.
- The repeats also sit far apart: an LRU of 32 entries catches 26, 12 and 26 of the dll100.zst3 LL, OF and ML repeats, and most land 64 or more blocks after their twin, so a small cache keeps only a fraction of an already small share.
- The only class with a large repeat share is the weights FSE table that decodes a Huffman description, 289 of 1178 on dll100.zst3 and 200 of 229 on json.zst3, but it holds at most 64 entries, costs about 3K Ir per build and is 0.3 percent of the frame, so its reuse buys 0.07 percent and the Huffman description above it repeats 5 times.
- The ceiling over the whole frame is 123 sequence rebuilds at 17.9K Ir plus 5 Huffman rebuilds at 44.1K Ir, 2.42M of the frame's 1187.1M instructions, 0.20 percent of the instructions and about 0.1 percent of the wall against the 5.5 percent band the table machinery owns. json.zst3 reads 0.10 percent and the best shape the census found, skewed.zst3 with 23.4 percent of its sequence rebuilds repeating, reads 1.0 percent of its own Ir outside the dll band. The census table is on the [dec-gap](../bench/dec-gap.md) page.

The probe stopped at the premise, before the lookup-cost gate: the cache would have had to pay a key computation and a table copy per rebuild, and the falsification class where a lookup that always misses still costs its placement never had to be measured. What the census leaves is the per-block build itself, 3928 distinct descriptions over 1756 blocks, which is the wire's own work rather than repeated work; a cache cannot remove it, and the R106 shortlist's fused packed build and X1 rebuild diet remain the measured levers on that cost.

Reopening condition: a frame whose descriptions repeat above the band's bar, such as a corpus or level whose encoder cycles a small table vocabulary inside a frame, measured by the same census over the single-threaded path. The wire's own table reuse is not that case: a Repeat-mode stream already skips its rebuild and a predefined block installs its table behind the existing flag.

### The fused packed sequence-table build

The single-pass fusion was falsified R107 (2026-11-08), and the reopening landed the same day in the reference's two-pass shape. Proposal 13's single-pass fused build was probed first and lost its bars. The merged form is bit-exact by construction and was proven so before the A/B: the fused spread writes each FSE state's `ZSTD_seqSymbol`-shaped u64 slot directly, folding the code's (base value, additional bits) in, and a dual-path equivalence test compared it against the two-stage form (`Entry` table plus the pack pass, kept as the test reference) over 150 pseudo-random normalized distributions, six hand-built spread classes — single symbol, power-of-two split, `-1` symbols at both ends, interior dead symbols, a full single-state alphabet and a wide alphabet — and the three RFC default tables, both built from probabilities and parsed back from their `write_ncount` descriptions, at identical consumed byte counts. That gate passed on the probe build and is not the reason the lever lost.

The measurement is a full `dll100.zst3` streaming decode under callgrind, base and probe built from the same source with the same harness. The decode reads 2,781,458,085 against 2,754,849,819 Ir, −0.96 percent. The delete side is real and accounts for all of it: the pack pass and `SeqDecoder::new`'s packing glue carry 43.8M Ir on the base side and disappear, and the `Entry` table's zero-fill goes with them, `__memset_avx2_unaligned_erms` reading 48.5M against 34.8M. The fusion side gives most of it back: the base's spread-plus-baseline build pass reads 103.6M and the fused spread-plus-fill pass reads 134.1M, 29 percent more per entry. Writing the packed u64 straight out of the fill pass costs the `codes[symbol]` lookup, the spread multiply-adds and a 64-bit store per entry, where the base's `Entry` pass wrote three narrow fields and left the code lookup to the pass it paid for anyway; the pack pass was not pure excess, and the reference's split works because its final pass reuses the `baseValue` field it spread the symbol byte into instead of a packed 8-byte slot. Total table-build chain: 147.4M to 134.6M.

The A/B also fired the control bar. On the 1 MiB corpus cells random and zeros read +4.43 percent Ir at every level, and the attribution puts the whole delta in `FrameDecoderState::new`'s state moves, four 12.5 KB `__memcpy_avx_unaligned_erms` arcs against the base's two, on frames that build no FSE sequence table at all: only `FSEScratch`'s three seq-valid bools were removed, the frame-state layout shifted and the move count followed. json reads −1.02 to −0.08, text −0.37 to +0.01 and skewed −0.78 to +0.93 percent on the same sweep, and the dll 1 MiB cells read −1.02 at l1, −0.97 at l3, −0.73 at l9 and −0.72 at l19.

Killed on two of its own conditions: the dll100 gain lands under the 2 percent bar at 0.96 percent Ir, and a control regresses past 2 percent. Reopening needs a fill pass that does not carry the code fold, which means either a packed slot the spread can stage the symbol in without a second store, or a spread that lands the final entry in one pass; the equivalence gate above is the proof obligation any such form inherits.

Landed R107 (2026-11-08) as the reference's two-pass build. `build_packed_table` drops the `Entry` intermediate entirely: the first pass spreads each state's symbol into the packed slot's `base` field with the table's own position walk, `ZSTD_buildFSETable`'s `baseValue` staging, and the second walks the slots, reads the symbol back out of the field it just wrote, computes `base_line` and `num_bits` from the hoisted spread constants, folds the `codes[symbol]` lookup in and completes the entry with one store. `pack_seq_table`, the `Entry` zero fill and `FSETable::build_decoding_table`'s call on the sequence path all leave the frame; the stream tables now read their description through the new `FSETable::read_description`, which leaves the distribution and the spread constants in place without materialising the `Entry` view, and predefined mode installs through `set_distribution`. `FSETable` and its `Entry` view stay for the Huffman-weights consumer.

The reference's split dodges the 29 percent give-back because the first pass carries only the spread: the code lookup, the spread multiply-adds and the 64-bit store all sit in the second pass, which is not the pass that walks the position sequence. Function attribution on the same full `dll100.zst3` streaming decode put the build at 110.08M plus the now-outlined `hoist_spread_info` at 12.15M against the base's 107.87M spread-plus-baseline pass, 2 to 3 percent per entry over the base's build rather than 29, while the pack pass and `SeqDecoder::new`'s glue fell 43.81M to 0.56M and `__memset_avx2_unaligned_erms` 48.50M to 35.01M. The table-build chain reads 167.0M to 137.9M and the whole decode 2,781,496,177 to 2,742,330,731 Ir, −1.41 percent against the reopening's 1.5 percent bar. The gungraun decode cells read −1.96 percent at dll l1, −1.83 at l3, −1.51 at l9 and −1.40 at l19, json −1.78 to −2.22, text −1.71 to −1.86, skewed −0.96 to −1.68, and random and zeros flat or −0.11 percent: no `FrameDecoderState` or `FSEScratch` field moved, so the state-move regression that killed the single-pass attempt did not recur.

The same dual-path equivalence test gates the landed form, now with `entry_walk_packed` as the reference, and it requires the probabilities-only and description-parsed tables to match it as well, with the `Entry` view asserted empty on both. The residue is the outlined `hoist_spread_info`, 12.15M Ir the base paid inside its own spread loop, so the two-pass form still reads 2 to 3 percent more per entry than the base's build pass; the reopening is folding the hoist back into the spread loop or staging what it produces in registers.


### The per-block entropy rebuild diet

The R127 decomposition left five per-build rates as todo 44's residue, 1.41x for the two-pass sequence FSE build, 2.0 to 2.2x for the post-diet X2 fill, 1.5 to 1.7x for the X1 fill, 2.1x for the weights-FSE decode and 3.5x for the NCount description parse, and the reopening condition was a build-side diet that lands them inside the recorded bands without reopening the fenced classes: the single-pass fused sequence build, the X1 BMI2 loop, the batched sequence decode, the keyed description cache, the four-symbol Huffman tier and the entry narrowing.

R130 dieted them and re-priced both sides with the same driver: the sequence build 1.41x to 1.26x, the X2 fill 2.23x to 1.85x, the weights-FSE decode 1.94x to 1.45x and the parse 3.07x to 2.05x, with the X1 fill's 1.59x untouched, on jsonreal.zst1; dll100.zst3 reads the same sequence-build ratio before the diet, 1.42x, which the record's "dll100 reads 1.1x" clause had wrong, so the residue is shape-independent per-slot volume rather than table geometry. What landed: the X1 and X2 fills write through spare capacity behind the Kraft equality instead of zero-filling the table first, the NCount reader is a 64-bit window in `FSE_readNCount_body`'s shape with the generic forward `BitReader` deleted, the X2 wide-span fill writes four 64-bit stores per iteration instead of doubling a seeded prefix through memcpy, and the sequence spread stores through a raw cursor with the code pair read unchecked behind the reader's symbol cap. The Kraft equality is the load-bearing invariant of the spare-capacity write: both fills accumulate their rank spans against the table size under `debug_assert!` before publishing the length, so a rank census that does not tile the table fails in debug builds instead of exposing uninitialized entries. The tables and the wall A/B are on the [dec-gap](../bench/dec-gap.md) page.

The fences hold. No form here reopens the single-pass fusion: both sequence passes stay, the code fold still sits in the pass that walks the position sequence, and nothing stages the symbol in a slot the second pass does not read back. The entry stays 8 bytes, the X1 and X2 loop bodies are untouched, the description cache stays dead at its census and no four-symbol tier or batch decode was built. Reopening condition: a form that removes per-slot indexing volume without reopening those classes, which for the spread means a staging field narrower than the packed slot and for the X2 fill a class-pair loop that hoists the span-length dispatch out of the per-symbol iteration. The cycle side does not follow the instructions: the diet's 6.6M instructions per jsonreal.zst1 decode and 17M per dll100.zst3 decode bought about 3 percent on jsonreal.zst1 bulk and stayed flat on every streaming cell, so the band's cycle-side residue is latency bound and a further instruction diet has to name where its cycles are. That reading did not survive the two probes below it: the R131 cycle-share split reads the chains as volume-proportional, and the R133 per-site miss and stall attribution puts their whole memory bill at 3.6 L3 misses per block against 87.6K instructions of issue work, so no latency term exists to hide.

The X2 half of that reopening condition ran as R131: the fill's class-pair loop now hoists the span width's dispatch out of the per-second-symbol iteration (`fill_x2_pair_span2` for the dominant width two, `fill_x2_pair_span_dyn` otherwise), the reference's `HUF_fillDTableX2ForWeight` `switch`, instead of one `fill_x2_span` match per second symbol. It is a pure store-shape change behind the same `x2_fill_matches_reference` gate, and it cuts the fill from 24.0K to 14.2K Ir per build on jsonreal.zst1, -2.36M instructions and -1.3 percent of the frame; the tables, the wall A/B and the corpus-stream placement tax are on the [dec-gap](../bench/dec-gap.md) page and in [negative mt-stream](mt-stream.md). The sequence spread's half of the condition, a symbol-staging field narrower than the packed slot, stays open.

The X1 half ran in the same round: `fill_decode_tables` dispatches its rank span's store width once per rank rather than once per symbol, the reference's `switch (length)` shape, 6,589 to 4,852 Ir per build on jsonreal.zst1 against libzstd's 4,160, byte-identical behind `rank_grouped_fill_matches_scatter`'s mixed-span set. The fences hold: the entry stays the 16-bit packed `(symbol << 8) | num_bits`, the X1 decode loop body is untouched, no BMI2 conversion, no batched or four-symbol decode, and nothing re-rolls the sequence decode loops. What the landing leaves is the counting-sort placement pass, 12 Ir per placed symbol and 52 percent of the fill after it: a read of `rank_next[bits]` bounded against the twelve-entry census array, a write into `sorted[slot]` bounded against the 256-symbol bucket, and a read-modify-write cursor per symbol. Reopening condition: that placement pass through an unchecked cursor behind the format's 11-bit weight cap and the 256-symbol bucket, a per-symbol indexing form that dodges every fence above. The cycle side is not measurable at this size: the fill is 0.036 percent of jsonreal.zst1's bulk instructions, so the locked `dec-st` A/B reads every cell inside +/-1.4 percent with the textreal controls inside +/-0.3, and the gungraun decode cells move only where a 1 MiB corpus cell builds an X1 table, text l3 -0.027 and text l9 -0.038 percent, every other cell bit-flat. The tables are on the [dec-gap](../bench/dec-gap.md) page.


### Description-ahead block table prefetch

The idea was to overlap the per-block entropy rebuild with the block execution, a route libzstd's serial build-then-execute chain never walks. Every compressed block's literals and sequence descriptions are self-delimiting and their position depends only on the previous block's section sizes, so a producer can build a window of upcoming blocks' tables without executing a match. Two forms were named: a same-thread ring that builds block i+1 before block i executes, and a second thread that publishes a ready ring while the executor runs.

The same-thread form was built on the one-shot flat slice path and is falsified at -1.7 to -2.6 percent. `PrefetchedBlock` (a `HuffmanScratch` plus a `FSEScratch` in the decoder scratch) carries the next block's built tables and the description lengths their builds consumed; `decompress_block_flat_slice` takes the slot, the body parse skips the descriptions and seeks the bitstreams past the recorded lengths, and `decompress_frame_flat`'s loop fills the slot for block i+1 at the end of block i. Blocks whose sequence streams are Predefined, RLE or Repeat, whose literals section is Raw, RLE or Treeless, or whose tables would inherit the running chain's state keep the inline rebuild and its error positions, so jsonreal.zst1/3/9 take the prefetched path fully and every corpus frame stays byte-identical. The locked position-balanced A/B on the bulk cell (four alternating rounds per side, 300 ms per cell, medians) reads jsonreal.zst3 3091 to 3014.5 MiB/s (-2.5 percent), json.zst3 2071 to 2017 (-2.6) and textreal.zst3 1646.5 to 1618 (-1.7), with no cell gaining.

The falsified premise is that hoisting the builds in program order creates overlap. It cannot: the block body's execute loop runs for hundreds of thousands of instructions, far past any reorder window, so the pass moves the same serial work and adds a duplicate section-header parse on top. The R131 attribution prices the prize and the reason it stayed small: the chains carry 12.60 to 13.71 percent of a jsonreal.zst1 decode's cycles against 12.59 to 13.23 percent of its instructions (0.95 to 1.09 cycles/Ir, so volume-proportional), and their L1-load-miss density is 0.39 to 0.48 of the frame's, while the miss-heavy shares sit in the executor (69 percent) and the streaming drain copy (56 percent). The tables and the per-site split are on the [dec-gap](../bench/dec-gap.md) page.

Reopening condition: a prefetch that runs off the executing thread and does not hand the tables across cores. The single-thread hoist is closed above; a second-thread producer must first clear the ownership-transfer class the R130 in-dst zone entry measured, because the consumer reads its block's whole packed slot set, 10 KB of sequence slots plus the Huffman table, out of the producer's core, and that cost sits against a prize of at most the chain's 12.6 to 14.0 percent cycle share. A sequence-granularity interleave inside the fused loop, the one placement that could hide the builds without a second thread, has to keep the loop's register allocation, the fence that closed every loop-structure probe.

### Cross-block software-pipelined rebuild

The idea was to overlap the per-block entropy rebuild with the previous block's decode by restructuring the frame loop, rather than by hoisting one block's build in program order as the description-ahead form did: the producer-side work (literals header parse, weights description, Huffman table, three sequence tables) would run while the executor still walks block i's sequences, so the two are independent instruction streams inside one thread's window.

The R133 attribution prices the prize at the chain's own stall cycles and no more: the rebuild sites carry 4.0 percent of the decode's frontend-stall samples and about 10 percent of its no-retire-other class against 12.6 percent of its cycles, so the part of the chain that any overlap can hide is under 1.4 percent of decode cycles, and the rest of its 24.9M instructions per jsonreal.zst1 decode is issue work that must still be issued. The three positions are then each closed. Program-order hoisting is measured at -1.7 to -2.6 percent on three real cells with no cell gaining, because the block body runs for hundreds of thousands of instructions, far past any reorder window, so the same serial work moves and the pass adds a duplicate section-header parse. A sequence-granularity interleave inside the fused loop has to keep the loop's register allocation, the fence that has closed every loop-structure probe in this record, and its resumable state is three 512-slot spreads plus the Huffman fill's 2,048 entries. An off-thread producer needs the per-block table handoff across cores, 12 KiB of packed sequence slots plus the Huffman table per block over 284 blocks, the ownership-transfer class the in-dst zone entry priced as negative and the NT-store staging entry re-priced.

Reopening condition: a form that removes the chain's issue cycles rather than hiding its stalls, or a producer arrangement whose tables stay on the consumer's core, neither of which the current record prices positively.

### One-pass table build with a narrow staging field

The registered reopening condition of the R130 diet was a form that removes per-slot indexing volume without reopening the fenced classes, which for the spread means a staging field narrower than the packed slot: pass one could write each state's symbol into a byte array instead of into the packed slot's `base` field, and pass two would read one byte and write the whole slot rather than reading a field back out of the slot it is about to complete.

The R133 per-build split prices it: `build_packed_table` reads 14,252 Ir per table against `ZSTD_buildFSETable_body`'s 11,273, x1.26, over 512 slots, so 27.8 Ir per slot. Narrowing the staging field replaces the second pass' field extraction, a shift and a mask, with one byte load, one to two instructions of those 27.8 per slot: 0.5K to 1.0K per build, 3 to 7 percent of the site, and 0.05 to 0.1 percent of a jsonreal decode, under the build-to-build placement band the mt-stream page records. The single-pass fusion that would remove the second pass entirely is the R107 falsification at -0.96 percent on a full dll100 decode: folding the code lookup into the pass that walks the position sequence gives back 29 percent per entry, because that pass is what pays for the fold today.

Reopening condition: a staging field that also removes the second pass, not merely narrows it, and that is not the fused form above.

### Next-block description prefetch

The idea was to warm the next block's description bytes before the section parse reads them. Their address is the cheapest in the frame: block i+1's description starts at the block cursor plus the three-byte header plus the header's own content size, known the moment block i's header is parsed, with no dependency on any decode state, so one prefetch instruction per block covers the whole descriptor set.

The measurement closes it on both ends. The prize: the entire rebuild chain takes 24.6 L1 load misses and 3.6 L3 misses per block on jsonreal.zst1, of which the description bytes themselves are about 1.2 L3 misses, because a block re-describes one Huffman tree and three sequence tables in 100 to 200 bytes, two or three lines, and those lines arrive in the same sequential block-body fetch the section parse reads. Hiding 1.2 L3 misses per block saves at most 360 cycles of the 29K cycles the chain spends per block, 1.2 percent of the chain and 0.15 percent of the decode. The distance: one block body is 118 KiB of output and 15 KiB of compressed input on jsonreal.zst1 and 128 KiB of output on textreal.zst3, and the prefetched line has to survive the block that consumes it, so any placement that keeps the address dependency-free is a whole block, about 29K cycles, ahead of its use, three orders of magnitude past the DRAM latency it would hide and past the residency of the level it lands in for the wider shapes. The address being cheap does not make the placement useful.

Reopening condition: a frame whose description set is a large share of its per-block misses, i.e. block bodies small enough that a line prefetched one block ahead survives the block, measured on a corpus that does not currently exist in the set.

### The weights-FSE decode loop in the reference's shape

The R131 lane K split left the weights-FSE decode loop as the largest residue of the two above-parity sites: `read_weights` reads 12,875 Ir per weights build against libzstd's `HUF_readStats` 8,032, and inside it the loop that decodes the weights from the two interleaved FSE streams holds 8,649 Ir against the reference's 2,773, while the NCount parse holds 2,325 against 1,275 and the table build 1,901 against 976. The loop was rewritten in `FSE_decompress_usingDTable_generic`'s shape: the output leaves `Vec::push` for a spare-capacity cursor, `decode_symbol` and `update_state` fold into one `Entry` load, and the termination test decrements a register instead of recomputing `bits_remaining`'s three fields per symbol. The form is byte-identical by construction, the symbol order, the final-state collection and the exhaustion points are unchanged, and it cuts the site 13,343 to 10,034 Ir per build on jsonreal.zst1 bulk at unchanged build counts (1,114 weights builds, 4,474 NCount parses, 154 X1 fills) and the four-decode profile 747.1M to 743.4M.

It loses the wall. The locked position-balanced `dec-st` A/B (six interleaved rounds, 700 ms per cell, medians) reads jsonreal zst1/zst3/zst9 bulk -0.41/-0.74/-0.60 and stream -0.84/-0.68/-0.43 percent, every cell slower, on a candidate whose output `files` verifies byte for byte. The site is 1.3 percent of a jsonreal decode, so the 25 percent per-build cut is 0.5 percent of the frame and the inlined loop's new body moves the caller's layout by more than that, the placement class already recorded here for the X2 fill and the fused loop. Reopening condition: the same cut carrying a form that leaves the caller's placement alone, either as a `#[inline(never)]` body with its own codegen unit and a measured call boundary, or bundled with a chain-wide change that prices above the placement band.

### Batched zero-run scan in the NCount reader

The reference's `FSE_readNCount_body` counts the run of `0b11` repeat codes in one shot, `ZSTD_countTrailingZeros32(~bitStream | highbit) >> 1`, where this port walks the run two bits at a time. Porting the scan onto the 64-bit window, capped at the pairs the description still holds so past-end padding never reads as a code, measured +8.2 percent on the parse site (2,464 to 2,666 Ir per parse on jsonreal.zst1 bulk) and was dropped: the real frames' zero runs are one to three codes, where the trailing-zero scan and its cap cost more than the walk. Reopening condition: a frame or corpus whose descriptions carry long zero runs, measured by the same per-parse arc cost before the scan is rebuilt.

### The NCount window's unaligned load

`NCountWindow`'s `load_window` built its 8-byte window by `copy_from_slice` on every refill, which is 19 `__memcpy_avx_unaligned_erms` calls per parse and 23.0K per jsonreal decode; as an unaligned 8-byte load with the zero-padded copy left to the tail, the reference's `MEM_readLE32` shape, it cuts the parse 2,464 to 2,055 Ir per parse (-16.6 percent) and those calls to 1.2K per decode. It is byte-identical and buys no wall: the locked A/B reads bulk +0.25/-0.13/-0.08 and stream -1.07/-0.89/-1.00 percent on jsonreal zst1/zst3/zst9. The site is 1.4 percent of the frame and the cut 0.25 percent of it. Reopening condition: the same load shape inside a reader that also removes the per-refill branch, priced with a bulk and a stream cell in one A/B, since neither half clears the placement band alone.

### The sequence and Huffman table-build diet (R154 lane L)

R154 lane L built one byte-identical per-decode diet across the sequence and Huffman table-build fronts and refused it below the 2 percent wall bar. The sequence half replaces `build_packed_table`'s per-slot occurrence arithmetic: a static table holds the `(base_line, num_bits)` pair of every reachable running FSE state for accuracy logs 5 through 9 in the entry's own bit layout, and the LL, ML and OF code pairs are packed into the entry's upper fields at compile time. Pass two becomes one occurrence load, one code load, an OR and a store, about 9 instructions per slot against 26; wider accuracy logs keep the arithmetic fallback. A no-negative spread branch skips the top-slot check when the distribution has no `-1` symbols. The Huffman half fuses the `bit_ranks` census into the bits fill loop and hoists the X2 span dispatch out of both the single-symbol class loop and the dynamic class-pair loop (spans 1, 4, 8 and wider). The previously falsified weights-decode loop and NCount load shapes stay untouched. An unaligned 128-bit store form of the X2 pair fills measured no instruction cut, +0.06 percent on jsonreal, and was dropped.

Per `perf stat` over five decodes of the bulk and streaming cells, base against candidate: jsonreal.zst1 stream/bulk Ir -4.05/-4.06 percent, cycles -1.87/-1.23; textreal.zst3 Ir -1.64/-1.63 percent, cycles -1.92/-1.54; dll100.zst3 Ir -2.31/-2.30 percent, cycles -2.27 and +4.64 on the noisy bulk draw. Branch misses stayed within +0.5 to +1.9 percent. Callgrind on the jsonreal.zst1 streaming pair read `build_packed_table` 24.3M to 12.6M Ir over two decodes for the sequence half alone.

The locked position-balanced `dec-st` A/B ran eight alternating invocations (four pairs) of `matrix --mode dec-st --shape jsonreal,textreal --level 1,3,9 --file bench/big/dll100.zst3 --budget-ms 200 --parallel 1`, medians in MiB/s:

<!-- prettier-ignore -->
| cell | base | candidate | delta |
|---|---:|---:|---:|
| dll100.zst3.bulk | 1774.5 | 1792.0 | +0.99% |
| dll100.zst3.stream | 1769.5 | 1811.5 | +2.37% |
| jsonreal.zst1.bulk | 2985.0 | 3041.0 | +1.88% |
| jsonreal.zst1.stream | 3004.0 | 3073.0 | +2.30% |
| jsonreal.zst3.bulk | 2957.5 | 3020.5 | +2.13% |
| jsonreal.zst3.stream | 3115.0 | 3189.0 | +2.38% |
| jsonreal.zst9.bulk | 2958.0 | 2974.5 | +0.56% |
| jsonreal.zst9.stream | 3445.0 | 3510.0 | +1.89% |
| textreal.zst1.bulk | 1826.0 | 1856.5 | +1.67% |
| textreal.zst1.stream | 1796.0 | 1837.5 | +2.31% |
| textreal.zst3.bulk | 1566.0 | 1583.0 | +1.09% |
| textreal.zst3.stream | 1660.5 | 1684.0 | +1.42% |
| textreal.zst9.bulk | 1705.0 | 1722.0 | +1.00% |
| textreal.zst9.stream | 1683.5 | 1708.0 | +1.46% |

Every reference-side x moved within 0.02, so the box stayed stable. The zst9 bulk cell carries a wide pair spread, -6.55 to +14.54 percent, and an earlier eight-invocation session read it +2.85 percent. The diet clears 2 percent on jsonreal.zst1 stream, jsonreal.zst3 bulk and stream and dll100 stream, and misses the bar on jsonreal.zst9 and dll100 bulk and textreal zst3 and zst9 at 1.0 to 1.5 percent. A four-round control session over `json,text,skewed` at levels 1, 3 and 9 read -1.03 to +4.37 percent, with three cells inside +/-1 percent on the low side and no systematic regression.

The gates are byte-identical and green: the debug library suite runs 656 tests, `mtcheck` over `bench/corpus` and `bench/big` reports ALL OK, and the candidate was built from `5a3dd9dc`. It did not land on its own; the tree at the lane L record stayed at `5a3dd9dc`. Patch and binaries stay under `/root/programs/fork/zstdx-targets/r154-l/`: `r154-l-table-build-diet.patch`, `zstdx-bench-base`, `zstdx-bench-final`, `ab4/`, `ab3-tr/`, `ab-ctrl/` and `perf-final.log`.

Reopen condition: a byte-identical per-decode form that cuts roughly another 2 percent of frame instructions on `textreal.zst3`/`zst9` or `dll100.zst3.bulk`. The textreal cells bound any per-build diet there: their rebuild chain holds about 3.5 percent of frame instructions against an 85 percent executor share, and this diet leaves pass one's spread near 3.9M Ir per jsonreal decode and the Huffman chain near 10M Ir per textreal decode. The remaining candidate is a description-keyed table cache across frames, which must first price its exact-byte key cost, cold-decode regression and pooled-table poison before its repeated-frame hit ceiling counts.

R154 lane O met the reopen by building that description-keyed cache across frames and landing it combined with this diet against base 25baa6ca. The cache mechanism, the combined A/B and the gates are in [decoding](../perf/decoding.md#entropy-table-cache) and [dec-gap](../bench/dec-gap.md#the-r154-description-keyed-table-cache-and-table-build-diet). The standalone diet stays below the bar on its own.

## Memory layout and allocation

### Writing literals directly into the flat output

Writing literals directly into the flat output fails its premise. Literals and matches interleave in the output, so a contiguous layout cannot no-op. Direct writing only saves the staging, not the number of writes.

### MADV_HUGEPAGE

`madvise(MADV_HUGEPAGE)` was within noise on THP=always. It was re-evaluated and landed on 2026-09-12 on the THP=madvise bench machine, scoped to the stream-mt accumulate buffer, saving about 3 ms per 32 MiB of 4 KiB first-touch faults and moving solo text.fastest from 2464 to 3706. The original falsification's premise was THP=always, where the kernel maps huge pages regardless. On THP=madvise machines the advice is load-bearing for densely touched burst-scale buffers, so it stays scoped per buffer and is not a global policy.

### Page dispersity on the decode side

The question was whether the same-process page dispersity mechanism seen on 2026-09-29 also taxes decode. In that mechanism a pooled core's big buffers are reallocated onto scattered PFNs by a large alloc and free churn predecessor, and the layout then stays frozen for the whole cell. The churn was one Best or L13 plus one Fast or L3 bulk pass on the same 32 MiB raw in-process, reproducing the pooled slice core's L13 to L3 `resize_tables` transition. Cells ran matrix-identical in fresh processes, with 3 interleaved reps and per-rep order alternation, and the harness's own in-pass state was mined separately through full dec-st runs against single-shape runs.

The driver read bulk json.zst19 -0.6%, json.zst3 +0.2%, skewed.zst19 +0.5% and text.zst19 +0.8%, with stream cells within plus or minus 0.4%, against an encoder reference effect of -25%. The harness in-pass state against single-shape runs read zst19 bulk -1.0/-2.4/-0.5% for json, text and skewed, with stream within plus or minus 0.4%. The out buffer, the only big pooled hot buffer at 32 MiB, had a contiguous-PFN-pair ratio of 0.04-0.36 across runs in both states with no speed correlation, at 2035-2188 MiB/s. Steady-state dTLB load misses were 46-51 ppm of instructions in both states at identical 287M instructions per iteration, against the encoder reference's +62% misses per iteration.

Decode is insensitive to dispersity, not merely unexposed. The flat path's output writes are a sequential stream and match sources sit in the cache-resident recent window, so no loop's cost scales with the out buffer's PFN layout. The encoder differs because its 128 KiB staged-to-win copies run over table and window regions and take 38.8% of cycles in its collapsed state. The pooled decoder's window-scale ring reserve is never touched on the dict-free flat path, with 2 of 513 pages present in the VMA scan. The streaming cell and the one-shot APIs re-allocate per call, so the frozen-layout mechanism cannot attach there at all, and `matrix --mode all` runs dec-st first, so no encoder-churn-then-decode sequencing exists in the harness. No decode-side hugepage wiring is warranted.

## Dispatch and CPU tiers

### AVX2 constant threaded dispatch

AVX2 constant threaded dispatch with 8 instantiations is feasible but regresses. The nested `target_feature` pattern works, and the codegen risk is high.

### AVX2 intermediate tier for decode dispatch

The idea was an AVX2 intermediate tier for the three BMI2 gates: the flat executor, the two-pass sequence decode, and the MT segment decode. The premise was that mid-tier AVX2-only CPUs fall to scalar and lose the decode lead. Forced-scalar against BMI2 on Zen4, same binary, position-balanced over 8 rounds through `ZSTDX_DEC_SIMD_TIER`, read json.zst3/19 -6.7/-7.3%, dll100.zst3/9 -5.6/-6.3% and skewed.zst3 -3.9% stream wall, while text.zst3/19 read -1.9/-1.3% and skewed.zst19 -0.4% because the copy-bound cells are flat. Perf stat on json.zst3 read scalar +18.0% instructions at IPC 3.83 against 3.49, or +7.4% cycles, and the gap is pure variable-shift instruction volume. The bmi2 instantiations emit shlx, shrx and bzhi only, with zero pdep or pext, so they are Zen1 and Zen2 microcode-safe. The default-path canary of base against override build read plus or minus 0.0-0.7%, with no codegen interference.

No such CPU exists. The decode wide gate is BMI2, and AVX2 and BMI2 shipped in the same silicon generations, Haswell in 2013 and Zen in 2017. No later x86 part separates them, and Intel's AVX-cut Celeron and Pentium lines drop AVX2 as well. Every AVX2-capable machine already runs the BMI2 tier, and the scalar fallback population of pre-Haswell and pre-Zen parts has no AVX2 to exploit. AVX2 also has no scalar variable-shift instruction, and batching through vpsrlvq and vpsllvq is the falsified batch and packing class above. Even a synthetic AVX2-without-BMI2 CPUID from QEMU surgery has nothing to select. The decode lead on mid-tier CPUs is protected by the existing BMI2 tier, and wide-copy AVX2 kernels for the decode copies were falsified separately. Tiers are forceable through `ZSTDX_DEC_SIMD_TIER=scalar|bmi2`, where unset means detect and an invalid value panics, and the files, mtcheck and corrupt gates pass under both forced tiers.

## Real-corpus decode axes

### The textreal decode lever

The idea was to close the real-corpus decode axis the 2026-11-30 release record carries as `x0.87 to 0.96 on textreal`, read as a deficit. The 2026-12-13 R141 round re-measured the six cells at cell scale with the [dec-gap](../bench/dec-gap.md) method and the x notation turned out to be the matrix's own, our time over the reference time, so those numbers are a lead: textreal decodes 14 to 17 percent faster than the shipped reference at zst3/zst9 and 5 to 7 at zst1, on both paths.

The measurement is a throwaway two-implementation driver carrying the matrix's two cell shapes, the reused-decoder bulk decode against `ZSTD_decompressDCtx` and the 64 KiB-pull streaming decode against `ZSTD_decompressStream`, with libzstd 1.5.7 built twice from the reference checkout, gcc 16.2 and clang 18.1.8 at `-O3`. Six position-alternated rounds of four decodes a side, medians in MiB/s:

<!-- prettier-ignore -->
| cell | zstdx | 1.5.7 gcc | x | 1.5.7 clang | x |
|---|---:|---:|---:|---:|---:|
| textreal.zst1 bulk | 1803 | 1681 | 0.932 | 1719 | 0.954 |
| textreal.zst1 stream | 1720 | 1643 | 0.955 | 1680 | 0.977 |
| textreal.zst3 bulk | 1578 | 1368 | 0.867 | 1453 | 0.921 |
| textreal.zst3 stream | 1495 | 1298 | 0.868 | 1386 | 0.927 |
| textreal.zst9 bulk | 1644 | 1408 | 0.856 | 1501 | 0.964 |
| textreal.zst9 stream | 1486 | 1308 | 0.880 | 1448 | 0.974 |

The matrix's reference is a gcc build and reproduces the 1.5.7 gcc column, within 3.6 percent on every cell, so the two columns price the backend. The same-backend lead is 2 to 5 percent at zst1 and 3 to 9 at zst3/zst9, and `perf stat` on the same cells reads 0.856 to 0.983 of the clang build's cycles at 1.007 to 1.086 of its instructions, IPC 4.0 to 4.6 against 3.3 to 4.0. We are ahead on the axis with instructions to spare, and the profile names no region whose measured excess covers a 2 percent landing bar.

The region split, callgrind at one and three iterations with per-function 3-minus-1 diffs, names the fused executor at 65 to 85 percent of the frame and at instruction parity with the reference (415.5M against 412.9M at zst3 bulk), the two literal loops at their recorded parities, the checksum absorb 30 percent below the reference (23.1M against 32.5M, 0.688 against 0.970 Ir/B), and two our-side excesses that are already priced classes: the per-block rebuild chain at 1.48 to 1.53x, 23.7 to 26.0M against 15.3 to 17.0M instructions, and the streaming cells' drain copy at +7.8 to 13.8M and wrapped-generation match copy at +2.3 to 16.2M, both the two-generation model's own cost. The tables are in [dec-gap](../bench/dec-gap.md).

Every candidate the round priced is fenced. A loop change is the register-roll class, and the executor already retires 4.40 IPC against 3.93. The rebuild chain is todo 44's residue, whose whole diet history lands under the placement band: the R107 single-pass fusion reads -0.96 percent Ir on a dll100 decode and fails a control at +4.43, the R131 lane K weights-loop and NCount rewrites cut their sites 25 and 16.6 percent and read -0.4 to -1.1 percent at the matrix, and the X2 class-pair form landed and left the site at 14.2K per build. The drain copy is contractual (`StreamingDecoder` is `io::Read` and the FFI writes a caller buffer), so the slice hand-off is additive surface no timed cell reads, and the copy-kernel family is falsified as a family.

Reopening condition: a corpus or compiler on which a textreal cell trails the same-backend reference, which none of the six does; a per-block rebuild form whose instruction cut converts on the wall rather than only in Ir; or a drain form that removes the copy under the existing `io::Read` contract.

The round's contrast row names the next target. jsonreal measures x0.998 to 1.015 bulk and x1.014 to 1.042 stream against the gcc build, and x1.003 to 1.022 and x1.031 to x1.046 against the clang one, so jsonreal is the only real axis with a deficit, its stream cells the largest at 1.4 to 4.6 percent, and it stays where the [jsonreal band](../bench/dec-gap.md) put it: the per-block entropy rebuild machinery amortized over a 42 percent cheaper frame, with the keyed cache, the description-ahead hoist and the off-thread producer all falsified above.

### The jsonreal streaming band's wrap instantiation (R142)

The R142 re-measurement reproduces jsonreal's streaming deficit and prices it in the streaming path alone: bulk straddles parity in both reference-compiler columns, while all six stream cells trail at x1.008 to 1.057 with no round reversing. `perf stat` reads 6.1 to 6.6 percent more instructions on the stream cells at 0.997 to 1.006 on bulk, and the callgrind split puts the whole excess in the fused executor's multi-generation instantiation: 123.04M against the same loop's 115.32M on bulk at zst1, with the reference's streaming instantiation flat against its bulk. The wrapped match copy (2.2 to 6.1M) and the drain (33.6M on both sides) are the two-generation model's own terms, and the reader entry stages each compressed block body into `block_content_buffer`, one compressed-frame copy the reference's pointer-shaped input never pays.

Three byte-exact forms were built on the fused loop and all are refused. (a) Outlining the wrapped step so the loop carries only `prefix_start` (`exec_wrapped_source`, the window check moved out of the hot loop) cuts the executor to 115.46M, exactly the bulk loop's own cost and -3.3 percent of the frame's instructions, while the bulk cells read +4.7 percent instructions (967.60M against 927.86M over five decodes of zst1): the new function re-lays the shared loop, so the form was refused on that control before a wall A/B. (b) The same shape without a new function, the floor derived inside `copy_wrapped_match` and the exact path from `virt_base`, reads -1.5 percent stream instructions at +0.5 percent on bulk and -2.2 to -2.9 percent wall on the three stream cells at -2.0 to -2.9 percent on bulk. (c) The floor derived lazily inside the hot loop's wrapped branch reads +2.0 percent instructions, the same register re-roll class the fused-loop probes above record. All three are byte-identical by construction and passed the release suites, and none was committed.

The one form that removes real memory traffic without touching the fused loop is the reader entry's zero fill: `decompress_block_flat` sized the body staging buffer with `Vec::resize(n, 0)` and then `read_exact` overwrote every byte, so the streaming cell paid a full compressed-frame zero fill (0.6M valgrind instructions, 4.3 MB of stores at zst1) beside the copy. Writing through spare capacity and publishing the length behind `read_exact` removes it, and two locked position-balanced six-round A/B sessions read +0.6 to +1.6 percent on the three stream cells with the identical-code bulk control flat at -0.5 to +0.1, then +0.3 to +0.7 with the bulk control at -0.5 to -2.3, so the reading sits inside the build-to-build placement band and the form was reverted.

Reopening condition: one of the three forms converting outside the placement band, i.e. a wrap instantiation whose cold-path state costs the loop nothing without an outlined call per wrapped match, a wrapped-copy kernel whose call cost reaches the spill work it saves, or a streaming entry that hands the block body over as a slice, which the orphan rules bar for a generic `Read` source and which would take a source-typed constructor. The re-measurement method and the tables are in [dec-gap](../bench/dec-gap.md) `### The R142 streaming re-measurement and the wrap instantiation`.


### The wrap instantiation re-measured against the placement band (R143)

The 2026-12-14 R143 lane rebuilt the R142 arms against one fresh base build in one session and measured the band they were refused on, on a box shared with four other lanes. An identical-source rebuild of the same commit moves the instruction count by 0.00005 percent over five decodes, and its wall per-round medians span 0.996 to 1.021 with single-round ratios 0.92 to 1.12, so on this box a wall claim below about 2 percent on a median is unresolvable.

Three instantiations of the fused loop were built on the base tree, all byte-identical by construction. (a) and (b) converge here: a loop carrying only `prefix_start` with the out-of-line exact path taking `virt_base` removes 40 to 45 percent of the multi-generation excess (the executor reads 120.07M against 123.04M at zst1 stream, 125.69 against 128.83 at zst3 and 110.18 against 112.76 at zst9) at +0.06 to +0.08 percent bulk instructions, while the same shape rebuilding the exact path's generation base from `prefix_start` removes 84 to 90 percent of the excess (118.29, 124.03 and 108.91M) at +0.9 to +1.0 percent bulk. The walls do not follow: the `virt_base` form reads 0.2 to 1.5 percent slower on the stream cells and 1.5 to 3.3 percent slower on bulk, and the rebuilt form reads 0.6 to 1.4 percent faster on stream at 1.2 to 1.5 percent slower on bulk, both inside the band and neither sign consistent with its instructions. A third form, one instantiation with the never-wrapped dispatch removed so both paths run the multi-generation loop, reads +5.5 to +6.2 percent bulk and +2.7 to +3.2 percent stream instructions. Every bulk-side cost is a placement draw against identical hot-loop source, 115.32M, 115.48M and 117.03M at zst1 bulk for the three arms. No form converts and no executor change landed.

The lazy in-branch mapping reproduces its +2.0 percent instruction class at +2.0 to +2.3 and this time converts to wall at -4.7 to -5.4 percent on the three stream cells at flat bulk and flat bulk instructions, so it is refused on its own control. The staging buffer's zero fill is 0.01 percent of the frame, not the compressed frame R142 priced: `Vec::resize(n, 0)` writes only the blocks whose body grew over the previous block's, about 0.7 MB of stores per frame, and its wall stays inside the band at +0.5 to +1.4 percent.

The two remaining terms are priced separately. The wrapped match copy reads 2.18, 4.88 and 6.11M instructions, 0.9 to 2.9 percent of the stream frame, over 27,125, 65,564 and 82,217 wrapped sequences, 74 to 80 instructions per wrapped sequence and 28 per 16-byte copy trip against the in-generation loop's 2. The class is short-match heavy, and at zst1 more than a third of its sequences carry under 16 match bytes, so the call and its classification dominate and a kernel cannot reach the price. The staging copy is the reader entry's one compressed-frame `read_exact` into `block_content_buffer`, 4.3, 3.7 and 3.2M instructions at the drain's own 1.0 Ir/B, 1.8, 1.6 and 1.5 percent of the frame.

Reopening condition: unchanged from the R142 entry, and now banded: a wrap instantiation whose whole-frame stream cut clears the 2 percent wall band, which the `virt_base` form's 1.55 to 1.71 percent instruction cut does not, a wrapped-copy kernel that reaches the 74 to 80 instructions per wrapped sequence the call already costs, or a streaming entry that hands the block body over as a slice. The tables are in [dec-gap](../bench/dec-gap.md) `### The R143 re-measurement of the wrap instantiation and the placement band`.

### The lazy in-branch mapping's wall win did not reproduce (R143)

The R143 lane's worktree left the tree, so the form was rebuilt from the record: keep `prefix_start`, drop the eager generation floor, folded base and window start, and derive them inside the hot loop's wrapped branch. Three arrangements were built on one base tree and priced with `perf stat -e instructions:u` over five decodes a side and position-balanced wall sessions under `flock -x`.

Deriving the floor in the branch with the exact path taking `virt_base` reads +0.00 percent bulk and -0.16 percent stream instructions at jsonreal zst1/zst3/zst9, and its wall is flat: two sessions read jsonreal.zst1 bulk +3.0 and +3.5 percent, zst1 stream -0.1 and -0.7, zst3 stream +4.9 and +0.8, zst9 stream -2.5 and +0.9 percent, with the json, text, skewed and dll100 stream controls at -0.6, -0.3, -1.0 and -0.6 percent. The other reading, +1.99/+2.02/+1.75 percent stream instructions at +2.87/+3.14/+3.10 percent bulk, is the closest fingerprint to the recorded class, and its wall is a uniform re-roll instead of a stream win: jsonreal zst1/zst3/zst9 stream -1.1/-3.8/-1.9, its zst1 bulk -4.9, and the json, text, skewed and dll100 stream controls at -4.1, -4.0, -2.9 and -4.4 percent. Rewriting the window start as `out_base - virt_base + view.prev_origin` reads -3.65/-3.67/-3.33 percent stream instructions at +1.81/+1.94/+1.86 percent bulk, so the compiler hoists every loop-invariant spelling; the recorded stream class belongs to the extra live `seg_a_end` that the wrapped branch and the exact path's argument keep, which is the uniform re-roll.

The recorded +0.00 percent bulk at +2.2 percent stream confines the edit to the wrapped instantiation, and no reconstruction from the prose leaves the never-wrapped instantiation's codegen intact: every spelling that adds the stream class also adds 2.9 to 3.1 percent on bulk, and every spelling that keeps bulk flat reads flat on stream. In these arrangements the control the original refusal fired on is the whole matrix. Reopening condition: the measured form's exact patch, or a spelling that reads +2.2 percent stream instructions at flat bulk, then a wall session that prices its control.

### The rebuilt instantiation on the literal-heavy axes (R145)

R143 priced the rebuilt instantiation on jsonreal only. The 2026-12-14 R145 lane rebuilt its spelling against one base build and wall-priced it where the term is three to five times larger: textreal's 3.42M sequences and dll100.zst3's 6.01M carry a 8.5 to 9.0 instructions-per-sequence multi-generation tax, +29.0M of textreal.zst3's 530.3M stream-frame instructions and +41.9M of its whole stream-minus-bulk gap, against jsonreal's 7.72M. The form keeps only `prefix_start` in the hot loop, moves the wrapped-source window check into the cold `copy_wrapped_match` (whose generic walk already reports the identical reach) and rebuilds `virtual_start` and `folded_base` inside `exec_sequence_end` from `prefix_start` and `view`. It is byte-exact by construction and reproduces R143's jsonreal arm at -2.34 percent stream instructions against the recorded -2.46.

It cuts 2.2 to 2.9 percent of the streaming frame's instructions on all five frames, 48 to 60 percent of the tax, and loses the wall: the twelve position-alternated rounds of six per binary, run twice in one session, read +0.1 to +1.0 percent on nine of the ten stream cells against -0.2 to -2.4 percent on all ten bulk cells, with both sessions agreeing on every sign; the tenth stream cell, dll100.zst3.stream, reads -0.90 then +0.06 percent. The literal-heavy instruction cut does not reach those cells' wall at all, textreal.zst3.stream taking -2.85 percent instructions for +0.13 and +0.27 percent wall, so the stream cell on the real axes is not bound by this loop's instruction volume. The bulk-side cost is R143's placement draw, now with the real axes' seven bulk cells inside it. The diff and the binary it was measured as are `/root/programs/fork/zstdx-targets/r145-d/r145-decstream-rebuilt.patch` and `.../zstdx-bench-cand`, with the base build beside them as `.../zstdx-bench-base`; the tables are in [dec-gap](../bench/dec-gap.md) `### The R145 rebuilt instantiation on the literal-heavy real axes`.

Reopening condition: a form that removes the multi-generation state without re-rolling the never-wrapped instantiation, which every spelling so far pays 1.9 to 2.8 percent instructions and 0.2 to 2.4 percent wall for, or a streaming cell whose wall follows its instruction count on the literal-heavy axes.

### The wrapped copy's cold placement is a two-instantiation draw (R146)

jsonreal's streaming band is 1.3 to 3.6 percent of wall on the real axes while its bulk cells straddle parity, and the 2026-12-14 R146 lane priced where the excess sits with `perf stat` and `perf record` on jsonreal.stream at zst3 and at a generated zst13, one side per process and no calibration decode. The band is instruction-side at parity IPC: 195.19M instructions and 60.33M cycles against 191.49M and 59.03M at zst3, 173.88M and 55.58M against 170.02M and 54.44M at zst13, with page faults at parity and branch misses +0.06 and +0.07M, under 1 percent of the frame. The lane newly names a branch-stream term: we retire 23.46M and 20.58M branch instructions against the reference's 17.73M and 15.44M, +32 to +33 percent, while retiring 2.0M fewer non-branch instructions, so the whole net +3.7M is the branch stream. The cycle shares put our fused executor at 55.79 against 60.00 percent, the checksum at 16.28 against 15.81, the output copy at 5.38 against 7.33, the FSE build at 6.37 against 5.31, the X2 literal loop at 5.88 against 1.05 and the wrapped-generation copy at 2.34.

The wrapped copy is reached on 3.2 to 10.5 percent of sequences, so its `#[cold]` placement is wrong for this shape. Removing the attribute is byte-identical and cuts 5.22M and 3.56M stream instructions, -2.66 and -2.05 percent, but adds 7.48M and 6.51M to the bulk frame, +4.14 and +4.07 percent, at identical hot-loop source: the attribute on the out-of-line callee changes the shared generic loop's codegen for both monomorphizations. A position-balanced `flock -x` session confirms the draw on the wall: four alternating rounds a side read jsonreal.zst13.stream +0.48, textreal.zst13.stream +0.55 and dll100.zst3.stream +1.63 percent, all inside the 2 percent band, against jsonreal.zst13.bulk +1.59, textreal.zst13.bulk -2.42 and dll100.zst3.bulk -4.19 percent. The form is refused on the wall and on its bulk instruction control. The diff and the binary it was measured as are `/root/programs/fork/zstdx-targets/r146-j/r146-j-decwrap-nocold.patch` and `.../zstdx-bench-cand`, with the base build beside them as `.../zstdx-bench-base`; the tables are in [dec-gap](../bench/dec-gap.md) `### The R146 streaming attribution: instruction and branch terms`.

Reopening condition: a symbol split of the +5.7M branch instructions at a sampling period that resolves the fused loop, then a form that removes branches there without moving the never-wrapped instantiation's codegen; or a wall session that prices a wrapped-copy placement form whose bulk instruction count stays within the 2 percent band.

### The X2 literal term is a symbol split (R147)

R146's cycle table put the X2 literal loop at 5.88 percent of our jsonreal streaming frame against the reference's 1.05, which by ratio would be a loop-structure difference. The 2026-12-14 R147 lane re-read it with matched binaries and the same one-side-per-process driver and it is an attribution artifact: the reference's literal decode is the hand-written amd64 asm pair `HUF_decompress4X1_usingDTable_internal_fast_asm_loop`/`HUF_decompress4X2_usingDTable_internal_fast_asm_loop`, which `perf record -e cycles:u -F 6000` leaves in a raw-address bucket (`[unknown]` in `perf script -F ip,sym`), 2.25 percent of cycles resolving into the 4X1 loop's range and 2.86 into the 4X2 one's at zst3 and 5.1 in total at zst13 against the process's `MMAP2` text base, while `HUF_readDTableX2_wksp` at 1.05 percent is the double-symbol table build. Counted whole, the literal decode loops read 6.89 percent of our cycles against 6.68 at zst3 and 5.1 against 5.7 at zst13, with the X2 loop at 3.64 percent (2.29 fast plus 1.35 tail) against 3.77 (2.86 asm plus 0.91 wrapper), and their instructions are at parity: the X2 loop reads 7.05M against 7.50M per decode at zst3, the X1 loop 4.99M against 4.26M.

The branch count names the same refusal. Callgrind `--branch-sim=yes` at three decodes a side gives, per jsonreal.zst3 stream decode: fused executor 15.26M Bc against 12.81M, wrapped match copy 0.50M against inline, literal X1 loop 49,800 against 37,461, literal X2 loop 44,459 against 83,475, literal X2 tail 210,726 against the reference's in-wrapper tail, section table selection 445,626 against folded readers, and 19.47M against 15.77M for the process once the libc `memcpy` loop's simulated branches are excluded. The per-block rates are 437 branches per X1 section against 329, and 1,636 per X2 section against 535. The long-literal path is symmetric in the fused executor: one branch on `ll > 16` plus one per 16-byte wildcopy trip on both sides over `copydump`'s 906,934 runs, 947,341 literal trips and 40,407 wildcopy trips.

The two named loop-shape candidates are also closed by the same counts. The literals' bounds test is the per-sequence gate in both loops, `i_lit_end > lit_end || o_match_end > oend_w` against the reference's `UNLIKELY` trip, and neither `copy16` nor `wildcopy16` tests anything inside the copy; the RLE literal case is one match on the section type per block, `decode_literals` at 4,961 branches and 48,122 instructions per decode, 0.02 and 0.03 percent of the frame.

No form lands. The literal decode contributes 0.18M of the 3.70M conditional-branch excess, 5.0 percent, inside a 1.010 cycle band, and its largest term, the X2 tail, is 0.58 percent of the frame's instructions; the excess is the fused executor's per-sequence edges (+2.45M at instruction parity, 128.83M against 128.66M) and the streaming-only wrapped copy (+0.50M), the classes R142, R143 and R145 refused on their own controls. The measurement files, driver source and binaries are `/root/programs/fork/zstdx-targets/r146-l/{cg3-zx.out,cg3-ref.out,build-driver,driver}`, with the cycle and branch `perf.data` files beside them; the tables are in [dec-gap](../bench/dec-gap.md) `### The R147 literal-loop census: the X2 share is a symbol split`.

Reopening condition: a symbol split that resolves the out-of-line wrapped copy and the fused loop separately on the hardware branch event, then a form that removes executor branches without moving the never-wrapped instantiation's codegen; or a streaming entry that hands the block body over as a slice. Reference literal loops are priced through their `[unknown]` sample bucket, never through the table-build symbols.

### The branchless length dispatch re-rolls the fused loop (R149)

The executor's two length add-bits gates are the only per-sequence conditional branches that do not select a structural alternative: `if ml_bits > 0` and `if ll_bits > 0` each guard a read of the same field's width. libzstd pays the same two gates and the R148 per-test census reads them at identical dynamic counts, so removing them would put our branch count below the reference's for the first time. The 2026-12-15 R149 lane built two branchless spellings against one base build: the masked `read_bits` form, whose `wrapping_shr(64 - 0)` wraps to a shift by zero and whose zero-width mask is 0, and a two-32-bit-shift form, `((*win >> 32) >> (32 - n))`, exact for every `n` in 0..31 without a mask. Both are byte-identical: `dump --all-levels` and `dump --stream --all-levels` diff empty against the base build's 98 and 392 frames, `parity --cases 1000 --mt 2,4` reports 0 hard divergences, and `mtcheck` reads ALL OK on `bench/corpus` and `bench/big`.

The second spelling removes the most branches and loses the wall by the most. Per jsonreal.zst3 bulk decode, three decodes a process with `perf stat` in one four-event group: 175.31M instructions, 58.08M cycles and 20.31M branch instructions at base; 209.53M, 66.15M and 18.49M for the masked form; 195.89M, 63.48M and 17.59M for the two-shift form. The branch-per-byte ratios of 0.088 and 0.084 sit below the reference's 0.090, but the forms add 20.6 and 34.2M retired instructions per decode, 11.4 to 18.9 per sequence over a substitution that should cost two: the unconditional read keeps the bit window live across both fields, so the BMI2 loop's register roll changes and the branch is cheaper than the dataflow that replaces it. The locked position-balanced `dec-st` session, twelve alternated rounds of six a side at 200 ms cells, prices the second spelling at -7.47 percent jsonreal.zst3.bulk, -10.34 stream, -13.91 textreal.zst3.bulk, -15.97 stream, -12.56/15.79 json, -12.50/15.92 text, -7.40/7.48 skewed and -8.89/10.60 dll100, with -6.22 and -9.42 on the zst1 real cells and the reference columns inside 0.6 percent on every cell. A branch reduction at falling IPC is the opposite of the R146 premise, so neither form lands. The source and diff are `/root/programs/fork/zstdx-targets/r147-ds/sequence_execution.branchless.rs` and `r147-ds-branchless-addbits.patch`, with the binaries `zstdx-bench-base` and `zstdx-bench-cand` beside them; the tables are in [dec-gap](../bench/dec-gap.md) `### The R149 hardware branch census and the refused branchless add-bits`.

The repcode arm split refuses on the R148 arithmetic before a build: its `offset == 0` rejection and repcode select are 117,989 conditional branches, 0.2 percent of the frame, and the class alternates every 1.16 sequences so a separate tight loop pays the selecting branch at its boundary. The fused copy-and-advance iteration is already the base from R148.

Reopening condition: a spelling that removes the two gates at flat `win`/`consumed` liveness, i.e. whose whole-loop register allocation keeps the base build's retired-instruction count, then the 2 percent wall band; or a hardware-event split that puts the 13 to 21 percent branch excess on a term other than the executor's per-sequence edges and the copy.

### The block-granular stage A to B handoff (R151)

The R151 lane opened the first-batch tail directly: publish each completed 128 KiB block of a segment with release semantics so stage B executes the current segment block by block while stage A stages the rest. A per-segment feed carries each block's plan and staged literals and sequences; the producer waits for the consumer's acknowledgement before growing or reusing a staging buffer, and the consumer appends the zero tail per compressed block and absorbs the segment's checksum after the loop. The candidate was byte-exact on `mtcheck` over `bench/corpus` and `bench/big` at workers 2, 4, 8 and 16, parity `--cases 1000 --mt 2,4,8,16` read 0 hard divergences, `smoke.sh decode_mt 60 8` replayed 1252 seeds and fuzzed clean, and all four test suites passed.

Eight position-balanced interleaved rounds at a 500 ms cell budget, against main `c3f77ed6`, do not move the target wall:

| cell | base MiB/s | candidate MiB/s | paired median |
|---|---:|---:|---:|
| skewed.zst9 st | 1012 | 929 | -8.25% |
| skewed.zst9 mt4 | 1538 | 1622 | +7.79% |
| skewed.zst9 mt8 | 1739 | 1772 | -1.16% |
| skewed.zst9 mt16 | 1654 | 1798 | +1.41% |
| skewed.zst19 mt4 | 6283 | 6592 | +4.38% |
| skewed.zst19 mt8 | 6679 | 6640 | -1.02% |
| skewed.zst19 mt16 | 6609 | 6512 | -1.71% |

The skewed.zst9 mt8 wall stays near 18.5 ms against the 14 to 16 ms target, and mt16 stays near 19 ms. The mt4 cells gain about 4 to 7 percent, with json.zst3, text.zst3 and dll100.zst3 at +6.91, +5.72 and +4.37 percent, while multi.zst3 loses 3.64 percent; at mt8 those controls read +0.81, +2.50, -0.55 and +1.29 percent, and at mt16 +0.06, +0.15, -1.91 and +0.79 percent. Temporary instrumentation read a first-block wait of 0.04 to 0.18 ms and a summed consumer wait of 0.2 to 3.6 ms on skewed.zst9 mt8, so the first-batch wait had moved off the critical path while the block-serialized execute and the shared staging buffers held the wall. The single-thread skewed.zst9 control then loses 8.25 percent at identical single-thread source, the single-CGU layout tax a `mt.rs` extension pays here.

`piecepipe --depth 0` prices the decoder-side stage-B split at uniform piece cuts, with the emitframe job sizes at eight workers, 4 MiB on skewed.zst9 and 8 MiB on skewed.zst19:

| frame | 128 KiB | 256 KiB | 512 KiB | emitframe job |
|---|---:|---:|---:|---:|
| skewed.zst9 | 1.015x | 1.008x | 1.004x | 1.000x (4 MiB) |
| skewed.zst19 | 1.937x | 1.439x | 1.198x | 1.008x (8 MiB) |

Skewed.zst9 carries 90.8, 84.0 and 72.3 percent crossing sequences at the three cuts, so piece-parallel stage B has no room there. Skewed.zst19's 1.94x bound at 128 KiB and 1.44x at 256 KiB remain available to a piece-DAG executor, with 25.5 and 24.4 percent crossing sequences.

Reopening condition: a handoff that keeps the whole-segment execute shape and keeps producer writes off the consumer's staging lines, and moves skewed.zst9 mt8 to at most 16.5 ms with the single-thread control inside 2 percent; or a stage-B piece DAG on skewed.zst19 that survives the per-piece handoff cost at the 128 or 256 KiB cut. Skewed.zst9's piece ceiling closes the piece-DAG route on that frame.

### The slice-source streaming entry and the staging copy hardware price (R153)

Recorded 2026-12-16 (R153). The idea was a source-typed streaming decoder that hands each compressed block body to the decode as a sub-slice of the input, removing the generic `Read` entry's per-block copy into `block_content_buffer`, its zero-fill tails and its staging allocation. A borrowed `SliceDecoder<'a>` and an owning `OwnedDecoder` over `OwnedSource` were built on base `b57c8dcd` with the `read::Decoder` pump shape, the same `DecoderOptions`, multi-frame and skippable traversal, `single_frame`, checksum and dictionary behavior, and a new `FrameDecoder::decode_blocks_slice` that routes the flat path to the existing `decompress_block_flat_slice`. The ring fallback and all reader entries stayed untouched.

Correctness held: the parity tests matched `read::Decoder` on concatenated and skippable frames at 1 to 64 KiB pulls, every prefix and sampled xor mutations of a checksummed frame, raw multi-block truncations at 1 to 128 KiB, checksum verification on and off, a tiny window limit, dictionary frames with and without the dictionary, all three `OwnedSource` arms, and the `json.zst1`, `json.zst3`, `text.zst3`, `jsonreal.zst3`, `textreal.zst1`, `multi.zst3` and `dll100.zst3` corpus and big frames including a 3/5 truncation. The six debug tests, the two no-default-features tests and the six release tests passed. The driver verified byte-equal output against the raw counterpart on every timed frame.

The wall method was a throwaway driver carrying five sides in one process: `zx-read` (`stream::read::Decoder<&[u8]>`), `zx-slice` (`SliceDecoder`), `zx-owned` (`OwnedDecoder` with a shared `OwnedSource`), `zx-streaming` (`decoding::StreamingDecoder`, the matrix cell's entry) and `zstd` (`zstd::stream::read::Decoder`). Each side ran 150 ms cells at 64 KiB pulls with the side order rotated every round. `jsonreal.zst3` and `textreal` ran twelve rounds, the other cells eight. Medians in MiB/s and the paired per-round median deltas:

<!-- prettier-ignore -->
| cell | zx-read | zx-slice | slice vs read | slice vs zstd | owned vs slice |
|---|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 2890 | 2906 | +0.57% | -0.62% | -0.21% |
| jsonreal.zst3 | 2894 | 2902 | +0.27% | +0.81% | -0.53% |
| jsonreal.zst9 | 3160 | 3182 | +0.69% | +0.64% | -0.79% |
| textreal.zst1 | 1718 | 1756 | +2.21% | +6.88% | -0.52% |
| textreal.zst3 | 1512 | 1530 | +1.20% | +16.33% | -0.79% |
| textreal.zst9 | 1508 | 1524 | +1.11% | +15.00% | -1.02% |
| dll100.zst3 | 1691 | 1707 | +0.97% | +4.87% | -0.58% |
| dll100.zst9 | 2053 | 2070 | +0.79% | +4.96% | -0.75% |
| json.zst3 | 1893 | 1909 | +0.86% | +9.61% | -0.84% |
| text.zst3 | 1694 | 1716 | +1.26% | +13.69% | -1.06% |
| skewed.zst1 | 4727 | 4951 | +4.74% | +75.87% | -0.72% |
| skewed.zst3 | 1824 | 1867 | +2.36% | +24.26% | -0.77% |
| skewed.zst9 | 837 | 846 | +1.11% | +18.06% | -0.73% |

The hardware instruction attribution names the staging copy's real price. `perf stat` over thirteen decodes a side (one warmup plus twelve) reads 191.33M instructions and 21.51M branches per jsonreal.zst3 decode for `zx-read` against 191.12M and 21.49M for `zx-slice`, which is -0.216M instructions (-0.113%) and -0.023M branches. On textreal.zst1 the same split reads 391.75M against 391.04M instructions (-0.708M, -0.181%) and -0.065M branches, and dll100.zst3 reads 1143.70M against 1141.69M (-2.011M, -0.176%) with -0.208M branches. Across the twelve measured frames the per-decode cut runs 0.048 to 0.067 instructions per compressed input byte, 0.10 to 0.51 percent of the frame's instructions. R142 and R143's 4.3, 3.7 and 3.2M instructions at jsonreal zst1/3/9 are valgrind's byte-loop memcpy accounting at 1.0 Ir/B, while the hardware copy is one vector load and store per 16 to 32 bytes.

Cycles were not stable across processes on this box, and the copy-heavy cells carry them: skewed.zst1 reads 38.22M cycles per decode for `zx-read` against 36.34M for `zx-slice` (-4.9%) at the +4.7% wall, while jsonreal.zst3 stays flat inside the process-to-process band at 60.0M cycles and +0.3 to +0.8% wall. The staging buffer zero fill and per-stream allocation disappear with the copy. Page faults reach parity after the first decode in a process, 10,443 against 10,427 over 41 decodes of jsonreal.zst3. `zx-streaming` reads -0.5 to +0.0 percent against `zx-read`, so the matrix entry's pump cadence is not the cause. The wall converts only where the compressed input is large against a short decode: skewed.zst1 carries 16.8 MB of compressed input at 4.7 GB/s, skewed.zst3 17.5 MB, textreal.zst1 13.7 MB at 1.7 GB/s. On jsonreal (3.2 to 4.3 MB compressed at 2.9 GB/s) the source copy stays under 1 percent of wall, and the remaining streaming-only terms are the output drain copy, the wrapped match copy and the multi-generation executor instantiation, all outside the source path.

Verdict: refused, no code lands. The entry is byte-exact and clears the 2 percent wall band only on the copy-heavy skewed.zst1 (+4.74%), skewed.zst3 (+2.36%) and textreal.zst1 (+2.21%) cells. The named jsonreal zst1/3/9 (+0.3 to +0.8%), dll100 zst3/9 (+0.8 to +1.0%), textreal zst3/9 (+1.1 to +1.2%) and json/text (+0.5 to +1.3%) target cells stay inside the box's placement band, so the entry stays additive surface no default cell reads. The candidate patch, driver source and binary, wall logs and `perf stat` table stay at `/root/programs/fork/zstdx-targets/r153-slicedec/`.

Reopening condition: the source-staging clause is closed for the jsonreal band at the hardware price above. A slice handoff for the matrix's streaming cells needs a copy-heavy use case or a source-typed entry paired with a cut in the output-model terms (drain, wrapped copy or multi-generation instantiation) that lifts jsonreal to 2 percent wall. The parent item's wrap-instantiation and wrapped-copy reopen conditions stay unchanged.

### Repcode speculation across stage-B segments (R153 lane 11)

Recorded 2026-12-16 (R153 lane 11). The idea was to lift the serial stage-B execute by speculating each staged segment's initial repcode triple, executing ready segments in parallel into scratch and re-executing a segment when the guessed triple disagrees with the true carried history. Stage A already resolves the entropy tables and keeps wire offsets, and `execute_blocks` in `decoding/mt.rs` resolves `of` values 1..3 against `offset_hist` and carries the triple across segments, so the carried repcode history is the only per-sequence cross-segment state stage B adds.

A throwaway `repcode_boundary_probe` test on base `448fa09b` ran the real MT segment plan (`scan` at workers 4, 8 and 16) over `skewed.zst9`, `skewed.zst19`, `skewed.zst3`, `json.zst3/9/19`, `text.zst3/9/19`, `dll100.zst3`, `jsonreal.zst3`, `textreal.zst3` and `multi.zst3`. It staged every segment through `decode_segment`, walked the staged sequences with the executor's exact repcode transitions to record each segment's entering and leaving triple, tainted the three rep slots to measure whether segment output and leaving triple depend on the entering triple, verified every segment's bytes against the raw frame through `execute_segment`, timed warm serial execute on the staged plan, and ran the R140 `piecepipe` rate-1 per-byte publication schedule over the MT segments' exact output spans. Baseline wall cells came from `zstdx-bench files --budget-ms 500 --threads 4,8,16` under the exclusive machine lock. The probe patch, binary and logs stay at `/root/programs/fork/zstdx-targets/r153-repcode/` (`r153-repcode-probe.patch`, `r153-repcode-probe.zstdx-test`, `rep_probe.log`, `files_wall.log`).

At eight workers the repcode census reads:

| frame | segs | seqs | rep seqs | rep match bytes | output-sensitive segs / share | first taint pos p50 | end-independent segs | suffix predictor | reset-triple hit |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| skewed.zst9 | 15 | 6,087,540 | 331 (0.005%) | 0.004% | 0 / 0.0% | - | 15/15 | 15/15, max 3, 40 ns | 6.7% |
| skewed.zst19 | 19 | 30,817 | 111 (0.360%) | 0.002% | 1 / 0.8% | 111 | 19/19 | 18/19, max 4, 50 ns | 5.3% |
| skewed.zst3 | 16 | 1,632,099 | 425 (0.026%) | 0.005% | 0 / 0.0% | - | 16/16 | 16/16, max 3, 41 ns | 6.2% |
| json.zst3 | 16 | 2,118,081 | 273,067 (12.892%) | 15.14% | 4 / 24.6% | 1 | 16/16 | 16/16, max 3, 40 ns | 6.2% |
| json.zst9 | 10 | 1,714,851 | 177,718 (10.363%) | 10.65% | 0 / 0.0% | - | 10/10 | 10/10, max 4, 30 ns | 10.0% |
| json.zst19 | 13 | 1,119,650 | 404,454 (36.123%) | 22.53% | 3 / 19.9% | 3 | 13/13 | 12/13, max 8, 50 ns | 7.7% |
| text.zst3 | 16 | 2,754,810 | 92,621 (3.362%) | 3.78% | 3 / 18.8% | 1 | 16/16 | 15/16, max 4, 40 ns | 6.2% |
| text.zst9 | 4 | 319,914 | 8,209 (2.566%) | 85.59% | 1 / 45.7% | 1 | 4/4 | 4/4, max 133, 90 ns | 25.0% |
| text.zst19 | 3 | 198,550 | 4,631 (2.332%) | 90.89% | 1 / 91.0% | 131,072 | 2/3 | 2/3, max 3, 20 ns | 33.3% |
| dll100.zst3 | 16 | 6,011,584 | 1,829,125 (30.427%) | 41.09% | 7 / 37.8% | 1 | 16/16 | 16/16, max 9, 50 ns | 6.2% |
| jsonreal.zst3 | 15 | 906,934 | 117,989 (13.010%) | 18.94% | 12 / 78.5% | 1 | 15/15 | 14/15, max 9, 50 ns | 6.7% |
| textreal.zst3 | 16 | 3,416,508 | 75,995 (2.224%) | 3.54% | 2 / 13.0% | 1 | 16/16 | 15/16, max 5, 40 ns | 6.2% |
| multi.zst3 | 23 | 880,826 | 63,399 (7.198%) | 33.42% | 2 / 51.6% | 70 | 23/23 | 23/23, max 15, 60 ns | 26.1% |

Boundary triples repeat on no segment after a frame's first segment: every segment's entering triple differs from the previous segment's in all three components, so a literal continuation guess hits 0 percent and the reset triple hits only frame starts (3.1 to 33.3 percent, one per frame). The leaving triple is independent of the entering triple on 573 of 576 segments (99.48 percent), and a suffix starting at the third-last real-offset sequence reproduces the exact leaving triple on 557 of 576 segments (96.70 percent), with 3 to 15 suffix sequences on twelve frames and 133 on `text.zst9`, at 20 to 90 ns per frame. A serial full-chain resolution pass costs 2.53 ms on `skewed.zst9` and 7.63 ms on `dll100.zst3` by comparison. Exact segment-start rep triples are therefore effectively free from the staged sequences, while a wrong static guess invalidates whole segments on the repcode-heavy frames: the first tainted match sits at relative byte 1 to 3 (p50) on `json`, `text`, `dll100` and `jsonreal`, so output-sensitive segments cover 13 to 91 percent of output there. On `skewed.zst9` no segment is output-sensitive and repcodes cover 0.005 percent of sequences and 0.004 percent of match bytes, so the carried state does not explain that frame's serial floor.

The segment-parallel execute ceiling is set by output history. Every MT segment after a frame's first opens with a crossing match at relative output position 0 to 14 (p50 0 or 1 on ten frames) reading predecessor tail bytes at depth p50 6 to 82 B on the sequence-heavy frames and 1,846 to 48,500 B on `skewed.zst19` and `text.zst19`, with minimum depths of 1 to 23 B. The `piecepipe` schedule with exact rate-1 per-byte publication on the MT segment spans reads 1.0000x to 1.0011x on every sequence-heavy frame at every worker count, 1.0213x/1.0490x/1.0875x on `skewed.zst19` at w4/w8/w16, 1.0957x on `text.zst19`, and 2.0x on `multi.zst3` across its frame lanes, work R98 already schedules.

| cell | baseline MiB/s | baseline wall ms | probe warm serial execute ms | segment-parallel execute ceiling | wall saving upper bound |
|---|---:|---:|---:|---:|---:|
| skewed.zst9 mt4 | 1588 | 20.15 | 13.07 | 1.0004x | 0.005 ms / 0.03% |
| skewed.zst9 mt8 | 1654 | 19.35 | 18.64 | 1.0009x | 0.017 ms / 0.09% |
| skewed.zst9 mt16 | 1786 | 17.92 | 19.33 | 1.0016x | 0.031 ms / 0.17% |
| skewed.zst19 mt4 | 7026 | 4.55 | 1.92 | 1.0213x | 0.040 ms / 0.88% |
| skewed.zst19 mt8 | 7245 | 4.42 | 1.96 | 1.0490x | 0.091 ms / 2.07% |
| skewed.zst19 mt16 | 6872 | 4.66 | 1.92 | 1.0875x | 0.155 ms / 3.32% |
| json.zst3 mt8 | 3249 | 9.85 | 7.53 | 1.0001x | 0.001 ms / 0.01% |
| text.zst3 mt8 | 2894 | 11.06 | 7.50 | 1.0001x | 0.001 ms / 0.01% |
| text.zst19 mt8 | 7409 | 4.32 | 1.85 | 1.0957x | 0.162 ms / 3.75% |
| dll100.zst3 mt8 | 3098 | 32.28 | 21.74 | 1.0001x | 0.002 ms / 0.01% |
| jsonreal.zst3 mt8 | 4591 | 6.97 | 4.37 | 1.0011x | 0.005 ms / 0.07% |
| textreal.zst3 mt8 | 2777 | 11.52 | 7.67 | 1.0001x | 0.001 ms / 0.01% |

The probe warm serial execute spans come from the test binary's placement and move across worker counts; the ceiling ratios are timing-independent and the wall saving column applies each ratio to that execute span while assuming zero synchronization, zero memory contention and a free exact rep seed. `skewed.zst9` caps at 0.03 to 0.17 percent wall at every arm, twenty times under the 2 percent gate. `skewed.zst19` reaches a 2.07 and 3.32 percent ideal bound at mt8 and mt16, and `text.zst19` 3.75 percent, but R151 measured the actual decoder-only piece executor losing to serial on `skewed.zst19` at every arm (6,280 to 6,390 against 6,116 MiB/s at mt4, 6,680 to 6,880 against 6,045 at mt8, 6,440 to 6,590 against 5,847 at mt16); the 1.09x segment-cut ceiling at w16 is also far below the 1.94x uniform 128 KiB ceiling R151 priced, and the lane's target requires 2 percent on `skewed.zst9` as well, which the ceiling denies by two orders of magnitude.

This mechanism differs from the refused forms above: it speculates only the repcode seed and leaves the MT segmentation, pooled staging buffer, 12 B staged sequence record, output write ownership and whole-segment execute shape untouched, so it does not reopen in-dst staging, packed staged records, piece watermarks, the R140 plain-frame piece split, the R151 decoder-only piece executor or the R152 block-level speculation. It dies on the output-history dependency those entries measured: after exact repcode seeding, crossing reads into predecessor tails still serialize the segments.

Verdict: refused, no code lands. Repcode state is rare on the restart-poor target and already recoverable locally from the staged suffix; output history caps the execute gain at 0.17 percent wall on `skewed.zst9` even with unlimited rate-1 lanes and a free rep seed. Reopening needs an encoder-side deep-offset guarantee at MT segment cuts (the env-gated ramp plus `mt_pieces` already covers armed level-3-class frames, with the operator's ratio decision) or a decoder-side executor with live per-byte source publication that survives the first-crossing stall and the per-piece handoff cost; repcode seed prediction alone has no path to the 2 percent gate.

### The wrapped fast path and outlined instantiation at the streaming wall (R154)

Recorded 2026-12-17 (R154). The idea was to cut the two streaming-only terms R142 and R143 left open in the fused executor: the multi-generation instantiation's live-set spills and the `copy_wrapped_match` call on every matched source in the previous generation. The form routes the wrapped case (`view.origin != 0`) to a copy of the flat loop compiled as its own `#[target_feature(enable = "bmi2")] #[inline(never)]` function, carries `prefix_start` only in that loop and derives `virtual_start` and `folded_base` at the cold call sites, and inlines the previous generation's non-straddling fast path (`d >= ml && offset + ml <= seg_a_end`) ahead of `copy_wrapped_match`, which stays for straddling and active-overwritten sources. The shared `execute_decoded_flat_inner` and the `execute_decoded_flat_bmi2` wrapper keep their source, so the never-wrapped instantiation's machine code is unchanged. This differs from the R142 outlined-step form and the R143/R145 live-set forms, which re-laid the shared loop and paid their bulk controls 1.9 to 4.7 percent instructions.

The instruction and branch streams move: `zstdx-bench prof dec` at five iterations plus its calibration decode reads, per decode, 190.998M against 185.750M instructions (-2.75 percent) and 21.488M against 19.930M branch instructions (-7.25 percent) on jsonreal.zst3, with 1.51 to 3.54 percent instructions and 6.56 to 7.56 percent branches cut across jsonreal.zst1/3/9, textreal.zst3 and dll100.zst3. The `prof dec-bulk` control on jsonreal.zst3 reads 880,046,836 against 880,061,511 instructions over five decodes (+0.002 percent). The wall refuses the cut on every session: six position-balanced rounds a side on jsonreal read every stream cell between -1.14 and +0.36 percent and six rounds on the mixed real cells read -1.65 to +0.76 percent, with bulk controls in -0.28 to +0.80 percent. `perf record -F 8000 -e cycles:u` shows `copy_wrapped_match` falling from 5.9 percent of samples to below 1 percent, while the total cycle count stays inside the session band, so the removed call's cycles overlap the remaining memory copy and the cell stays at its memory-side floor at this residual scale.

The form is byte-identical: `tierdiff` 32 files and 96 cells ALL OK, `mtcheck` on `bench/corpus` and `bench/big` ALL OK, `parity --cases 2000 --mt 2,4` reports 0 hard divergences with 37 oneshot-asymmetry and 16 block-cap cases, and the default and paranoid `zstdx` test suites pass (652 lib tests each plus integrations and doctests). No code lands. The measured patch, both binaries and the logs stay under `/root/programs/fork/zstdx-targets/r154-c/` (`r154-c-wrapped-fastpath-outline.patch`, `zstdx-bench-base`, `zstdx-bench-cand`, `ab-*.log`, `jr2-*.log`), and the tables are in [dec-gap](../bench/dec-gap.md#the-r154-wrapped-fast-path-and-outlined-instantiation).

Reopening needs a streaming output model that removes the wrapped branch and copy from the hot loop rather than reducing their per-call cost, such as a contiguous window layout where the previous generation sits physically below the active generation without a wrap copy. A form on the existing two-generation mapping is bounded by the measured conversion above: a 2.75 percent instruction and 7.25 percent branch cut in the wrapped path did not move any stream cell past the 2 percent wall band.

R154 lane D closed the reopening with a streaming output model that removes the wrapped branch and copy from the hot loop: a Linux mirrored ring maps the output window's physical pages four times back to back, advances logical output positions monotonically across the wrap, and runs the never-wrapped executor instantiation through the generation-pair reach floor, with the two-generation `Vec` layout kept for larger-than-6-MiB windows, never-wrapping frames and other targets. The locked `dec-st` A/B reads +3.93 to +12.26 percent on the six jsonreal/textreal stream cells and +3.99 on dll100.zst3.stream at flat bulk controls, with byte-identical streaming hashes, parity and all four test suites; the measurements, limits and gates are in [dec-gap](../bench/dec-gap.md#the-r154-mirrored-ring-output-window).

### The large-window mirror ring and hugepage-backed output (R154 lane I)

Recorded 2026-12-17 (R154 lane I). The idea was to extend the Linux mirrored ring to the 8 MiB-window frames the 6 MiB period cap excludes, or to back the excluded two-generation `Vec` storage with hugepages, so the `skewed.zst19.stream` cell stops losing its TLB reach.

The uncapped four-copy ring. Raising `MIRROR_MAX_PERIOD` past the 8.65 MiB period lets the existing 6 MiB-capped ring serve `json.zst19`, `text.zst19` and `skewed.zst19`. The locked position-balanced `dec-st` A/B, eight alternating invocations at 150 ms cells, read `json.zst19.stream` +5.78 percent and `text.zst19.stream` +1.18 at `skewed.zst19.stream` -4.72, with bulk controls in -0.26 to +0.06 and the zeros controls flat. The working set is the whole 8 MiB window: two virtual copies of the 8.65 MiB period touch 4161 pages across a decode, above the core's L2 TLB reach, and the source copy's pages carry no write-stream warmth.

The monotonic mapping. A second form mapped each period copy at the next virtual address inside a reserved span, so every source already mapped exactly the virtual pages the writer had passed (`r154-i-mono.patch`). Back-to-back `prof dec` at twenty iterations read +5 percent on `skewed.zst19`, but the interleaved cell read -5.27 percent; `perf stat` put the cause on compulsory walks, `ls_l1_d_tlb_miss.all_l2_miss` 131,981 against 182,931 over eleven decodes, because a 32 MiB frame touches 8192 unique virtual pages where the `Vec` layout reuses 2113. It costs more than the two-copy layout on this class.

The hugepage forms. Shmem THP is `never` on the corpus box, so `memfd` pages fault as 4 KiB pages and `MADV_HUGEPAGE` does not change them. `MADV_COLLAPSE` succeeds after the pages are populated on a 2 MiB-aligned period, and takes 2.8 ms for a 10 MiB period, which is above the cell's whole TLB price before any decode work. `MADV_HUGEPAGE` advice on the `Vec` buffer's page-aligned capacity before its zero fill (`r154-i-adv.patch`) cut the same L2 TLB miss count from 131,981 to 75,290 over eleven `prof dec` decodes; the same-binary environment A/B on that fixed build read `json.zst19.stream` +0.94, `text.zst19.stream` +0.15 and `skewed.zst19.stream` -0.14 percent, and `dll100.zst19.stream` read -0.60 against the base binary. The earlier differentiated-build readings of `skewed.zst19.stream` +4 percent and `skewed.zst19.bulk` +4 percent were binary placement; the same-binary arm cancels both, and the TLB miss cut converts to about a point of `prof dec` time at most. Pooled aligned `HugeBuf` variants (`r154-i-vecpool-experiment.patch`) were slower in the interleaved cell, `skewed.zst19.stream` -3.4 to -7.2 percent, because skipping the fresh zero fill removes the cache warmth the reference round evicts from the output buffer; restoring the zero fill left +0.6 to +1.2 on the same cells and no cell past the bar.

Verdict: refused, no output-model code lands. Patches, binaries and logs stay under `/root/programs/fork/zstdx-targets/r154-i/` (`r154-i-mono.patch`, `r154-i-vecpool-experiment.patch`, `r154-i-adv.patch`, `zstdx-bench-{base,uncapped,mono,thp,hugepool-env,adv-env}`, `ab19-*`, `am1-*`, `aenv1-*`, `ahp*-*`); the summary sits in [dec-gap](../bench/dec-gap.md#the-r154-mirrored-ring-output-window). The spine's audit made the Linux alias pin choose its expected byte relation by the ring mapping probe, added an 8 MiB-window Vec-layout unit test, and released the ring pool from the test memory gate. Reopening needs fault-time hugepage backing for the aliased mapping, such as a hugetlb pool or shmem THP enabled so two virtual copies of an 8 MiB window need about ten TLB entries, or a layout whose working virtual reach stays inside the roughly 6 MiB L2 TLB reach; a three-copy layout still touches two copies and cannot shrink the window's 2048 pages. The TLB term alone does not clear the bar: a 43 percent L2 TLB miss cut left the interleaved wall flat, so a reopened form needs a wall-priced mechanism.

### Live-publication stage-B piece execution on deep frames (R156 lane N)

Recorded 2026-12-18 (R156 lane N). The idea was to reopen the decoder-only piece executor along the condition R151 and R153 lane 11 named: cut the staged blocks of a plain deep frame into 128 or 256 KiB pieces, resolve the repcode history at every cut, run pieces on worker threads that publish a per-piece output watermark as they write, and let a crossing match wait only for its own source range plus the 32-byte wildcopy slack rather than the predecessor's whole prefix. A shallow crossing read near a piece boundary could then start as soon as the producer watermark reached it. The form also needs a caller and worker budget split that keeps stage A from starving, and its executor stays in a new module so the serial and SIMD codegen keep their layout.

A throwaway `piece_probe` test module in `decoding/mt.rs` (`mt_piece_probe.rs`, `cfg(test)` only) measured the form on the current tree. It staged the real MT segment plan through `decode_segment`, walked the staged sequences with `do_offset_history` to record each piece's entering repcode triple and crossing depths, executed the pieces on a barrier pool with release/acquire per-piece watermarks and a per-crossing wait, and verified the whole frame byte for byte against the raw counterpart on every measured cell. The probe patch, test binary and logs stay at `/root/programs/fork/zstdx-targets/r156-n/` (`r156n-live-piece-probe.patch`, `r156n-piece-probe.zstdx-test`, `r156n-decomp.log`, `r156n-piecepipe.log`, `r156n-live-matrix-serialfirst.log`, `r156n-live-matrix2.log`, `r156n-live-iso.log`, `r156n-live-w1.log`, `r156n-dump1.log`, `r156n-base-files.log`).

`piecepipe` on the current tree reads the same ceilings R151 recorded for `skewed.zst19` and a higher one on `text.zst19`. On `skewed.zst19` (33.55 MB out, 30,817 sequences) 128 KiB cuts give 256 pieces, 7,852 crossing reads (25.5 percent), per-piece minimum crossing offset p10 720, p50 70,958 and p90 231,151 B, and 1.937x unlimited, 1.847x at w4, 1.937x at w8 and w16, 1.439x at 256 KiB and 1.198x at 512 KiB. On `text.zst19` (198,550 sequences) 128 KiB cuts give 256 pieces, 68,816 crossing reads (34.7 percent), per-piece minimum crossing offset 2,932,084 B at p10 through p90, and 8.770x unlimited, 3.204x at w4, 5.233x at w8, 7.554x at w16, 6.994x at 256 KiB and 6.623x at 512 KiB.

The probe decomposition on the same tree, medians of eight warm decodes from the release test binary (times in ms, `mt wall` checksummed against the same call with verification off):

<!-- prettier-ignore -->
| frame | workers | segments / blocks | sequences | staged literals B | stage A serial CPU | stage A parallel wall | serial execute | mt no verify | mt wall | absorb delta |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| skewed.zst19 | 4 | 12 / 256 | 30,817 | 33,391,544 | 5.015 | 2.206 | 2.275 | 2.973 | 4.786 | 1.813 |
| skewed.zst19 | 8 | 19 / 256 | 30,817 | 33,391,656 | 5.057 | 1.446 | 2.235 | 2.957 | 4.443 | 1.486 |
| skewed.zst19 | 16 | 35 / 256 | 30,817 | 33,391,912 | 5.082 | 1.384 | 2.231 | 2.985 | 4.739 | 1.755 |
| text.zst19 | 4 | 3 / 279 | 198,550 | 40,842 | 1.050 | 1.107 | 1.775 | 2.771 | 4.425 | 1.653 |
| text.zst19 | 8 | 3 / 279 | 198,550 | 40,842 | 1.033 | 1.152 | 1.871 | 2.804 | 4.651 | 1.846 |
| text.zst19 | 16 | 3 / 279 | 198,550 | 40,842 | 1.549 | 0.956 | 1.807 | 2.625 | 4.975 | 2.350 |

`skewed.zst19` stages 33.39 MB of literals over the whole 33.55 MB frame, so its stage-B execute is a 16-byte-chunk literal copy from staging to output; its stage A costs 5.06 ms of serial CPU and 1.45 ms of wall at eight workers, and the serial MT path hides that staging under the caller's 2.2 ms execute plus 1.5 to 1.8 ms absorb. `text.zst19` stages 41 KB of literals and 198,550 sequences over three segments, so its stage A is 1.0 ms of serial CPU and its 1.8 ms execute is match-copy and sequence work.

The live-piece execute on `skewed.zst19` at 128 KiB cuts reads 1.924 to 2.012 ms at w8 for 4 to 64 KiB chunks across the two locked sessions, against a 1.96 to 2.32 ms serial execute, a paired median of 0.994 to 1.142, and 1.755 to 1.772 ms for the zero-wait control (paired 1.419 to 1.448). At w4 the live median is 1.913 to 1.998 ms (paired 1.052 to 1.180) and at w16 2.006 to 2.043 ms (paired 1.061 to 1.092), with zero-wait medians 1.750 to 1.797 ms and 1.781 to 1.873 ms. The zero-wait control bounds the parallel literal copy at 1.14x to 1.60x of the one-core execute across sessions because eight threads saturate the memory path; the per-sequence publication variant (chunk 0, two stores per sequence) raises the live median to 2.443 to 2.504 ms, and 1 KiB chunks read 2.241 to 2.597 ms. The 256 KiB cut reads 2.170 to 2.246 ms live against 0.973 to 1.116 paired with zero-wait 1.527 to 1.553 ms. Each decode carries 7,852 crossing waits, with 238K to 262K spin iterations at w4, 671K to 1.04M at w8 and 1.92M to 2.07M at w16, and a maximum single-piece spin count of 5,667 to 15,535. The probe's 128 KiB crossing depths on `skewed.zst19` read p10 148, p50 18,654 and p90 164,767 B below the piece start, with a minimum of 9 and maximum per-piece minimum of 433,843 B; a chunked watermark rounds every shallow tail source up to the next chunk boundary or the piece end. On the 256 KiB cut the probe reads 7,513 crossings, depths p10 217, p50 8,674 and p90 77,890 B, 754K to 1.13M spins at w8, and 0.973 to 1.116 paired live.

On `text.zst19` the live wait chain dominates. At w8 every chunk size loses to the serial execute: chunk 0 reads 7.728 to 10.080 ms (paired 0.242 to 0.262), 1 KiB 3.109 to 3.435 ms (paired 0.802 to 0.844), 4 KiB 3.086 to 3.240 ms (paired 0.702 to 0.851), 16 KiB 2.423 to 3.515 ms (paired 0.752 to 1.084), and 64 KiB 2.989 to 3.156 ms (paired 0.704 to 0.897), while the zero-wait control reads 0.736 to 0.848 ms (paired 2.605 to 2.940). w4 reads 3.121 to 3.282 ms live (paired 0.704 to 0.837) against 1.159 to 1.330 ms zero-wait, and w16 reads 3.440 to 3.725 ms live (paired 0.574 to 0.797) against 0.571 to 0.613 ms zero-wait. The 256 KiB cut reads 1.830 to 3.351 ms live (paired 0.905 to 1.047) against 0.763 to 0.935 ms zero-wait. The wait count is 68,436 per decode, with 527K to 1.72M spins at w4 and w8, 3.5M to 4.5M at w16 and 5.2M to 6.9M at chunk 0, and the single-thread control of the live loop reads 2.657 to 2.761 ms against a 1.783 to 1.830 ms serial execute (paired 0.66 to 0.67), so the per-crossing wait path itself costs 0.88 ms on this sequence-heavy shape. A profiled round of the chunked form shows why: pieces 9 through 22, covering the first 2.9 MB of output, carry 3,126 to 4,029 crossing sequences each at minimum depths of 1 to 263 B, while the remaining pieces carry one crossing read each at a 2,932,084 B depth. Piece 22 starts at 1,824 us and ends at 2,707 us in the profiled round, so the dense startup prefix serializes the live waits even where the deep tail is independent.

The stage-first arithmetic is already above the baseline wall. Staging the frame to completion and then running the live pieces costs stage A wall plus live execute plus absorb: on `skewed.zst19` at w8 the 4 KiB to 64 KiB chunks read 1.446 + 1.924 to 2.012 + 1.486 to 1.813 = 4.86 to 5.27 ms against the probe's 4.443 ms checksummed wall, at w4 2.206 + 1.913 to 1.998 + 1.813 = 5.93 to 6.02 ms against 4.786 ms, and at w16 1.384 + 2.006 to 2.043 + 1.755 = 5.15 to 5.18 ms against 4.739 ms. On `text.zst19` at w8 the same chunks read 1.033 to 1.152 + 2.423 to 3.515 + 1.846 = 5.30 to 6.51 ms against 4.651 ms, and chunk 0 reaches 10.7 ms. Overlapping stage A with piece execution does not recover the difference: the serial path already hides the 5.06 ms of stage-A CPU under the caller's execute, and moving stage B onto the same worker budget adds the live wait spins (0.24M to 4.5M iterations) and the duplicate staged-literal read to the workers stage A needs, so a balanced split loses worker capacity rather than gaining it.

Error and checksum semantics stay a serial floor. The probe's release/acquire watermarks and repcode-cut resolution kept output byte-exact on every measured cell, and a production form could pre-validate resolved offsets in the repcode walk and fall back to the serial executor over the staged segments for the exact error order. The frame xxh64 absorb cannot split across out-of-order pieces; the ordered 1.6 ms absorb stays a serial floor on this placement. The probe compiles under `cfg(test)` and touches no production path, so the serial, SIMD and single-thread controls are unchanged by construction; any landed executor in its own compilation unit still faces the R151 placement question, where an `mt.rs` extension cost the single-thread `skewed.zst9` control 8.25 percent.

Verdict: refused, no code lands. Live per-byte and chunked publication reduces the crossing wait to the source range, and the measured execute gain on `skewed.zst19` stays inside the 0.2 to 0.4 ms memory-bandwidth margin while the measured spinning, publication-store and startup costs exceed it on `text.zst19` and lose the stage-A overlap on both frames. The probe patch, binary and logs stay under `/root/programs/fork/zstdx-targets/r156-n/`; the architecture facts are in [decoding](../perf/decoding.md). Reopening needs an encoder-side deep-offset guarantee at decoder cuts, or a waiting piece that hands its worker to stage A without spinning or parking (work-stealing across piece waits) together with a copy path that approaches the one-core literal streaming ceiling on `skewed.zst19`; the target cells also require `text.zst19` to clear the same 2 percent wall bar with the single-thread controls inside 2 percent, which the dense startup prefix measured above denies to the per-crossing wait form.

### The block-granular stage A to B handoff reopen (R156 lane X)

Recorded 2026-12-18 (R156 lane X). The lane reopened the R151 handoff along its recorded condition: keep the whole-segment execute shape, keep producer writes off the consumer's staging lines, and move `skewed.zst9` mt8 to at most 16.5 ms with the single-thread control inside 2 percent. Two forms were built on base `d95b5201` in a new `decoding/mt_handoff.rs` module declared last in `decoding/mod.rs`, with a `LeaseJob::Handoff` pool lease and visibility-only edits in `mt.rs`. Stage A stages one scanned block at a time into its own pooled staging buffer with the same literal, sequence and error handling as `decode_segment`, and publishes the owned block to its segment's feed through a release ready counter and a mutex-protected queue. Producer writes land only in unpublished buffers. Stage B consumes the blocks of each segment in order, carries the repcode history and checksum absorb per segment, and waits the segment's staging out before returning an error, so a staging error keeps precedence over a target or execute error in the same segment. The fixed-target `decode_all_mt` single-frame serial path routes here; the growing-target entry, the frame lanes and the piece executor keep their existing paths.

The `cfg(test)` block-handoff probe first priced the current tree. `skewed.zst9` carries 256 blocks; at mt8 the 15-segment plan has a 16-block segment 0, a 48-block restart-snapped segment 5 and 13 further segments. The probe staged the plan in 28.95 ms of serial CPU and 7.67 ms of parallel wall: segment 0's blocks completed one every 0.10 to 0.16 ms with the last at 2.38 ms, the 48-block segment 5 ended at 7.50 ms, and warm whole-segment execute summed 13.40 ms with 1.59 ms absorb. An ideal in-loop handoff simulation with zero synchronization cost saved 0.85 to 1.1 ms of wall over the whole-segment schedule. The candidate's first form called the existing `execute_blocks` per block; the second added `execute_fed_segment` to the carrier with the compressed block loop shape and its per-block wait between blocks, which removed the per-block re-entry cost and recovered the `dll100` controls. The measured form is the second one.

The locked position-balanced interleaved A/B ran six alternating pairs per side at a 200 ms cell budget, `flock -x /tmp/myflock.lock`, `files --threads 4,8,16` over `skewed.zst9`, `skewed.zst19`, `json.zst3`, `text.zst3` and `dll100.zst3`, medians in MiB/s. The base and candidate columns are the six-run medians and the paired median is the per-round candidate/base ratio:

<!-- prettier-ignore -->
| cell | base | candidate | delta | paired median |
|---|---:|---:|---:|---:|
| skewed.zst9 st | 942 | 959 | +1.80% | 1.016 |
| skewed.zst9 mt4 | 1405 | 1847 | +31.46% | 1.284 |
| skewed.zst9 mt8 | 1691 | 1884 | +11.38% | 1.084 |
| skewed.zst9 mt16 | 1627 | 1834 | +12.69% | 1.134 |
| skewed.zst19 st | 4404 | 4397 | -0.16% | 0.997 |
| skewed.zst19 mt4 | 6992 | 7727 | +10.51% | 1.109 |
| skewed.zst19 mt8 | 7038 | 7457 | +5.95% | 1.050 |
| skewed.zst19 mt16 | 6786 | 6867 | +1.20% | 1.003 |
| json.zst3 st | 2085 | 2048 | -1.80% | 0.968 |
| json.zst3 mt4 | 3066 | 3420 | +11.54% | 1.119 |
| json.zst3 mt8 | 3316 | 3430 | +3.44% | 1.035 |
| json.zst3 mt16 | 3338 | 3392 | +1.59% | 1.025 |
| text.zst3 st | 1974 | 1981 | +0.38% | 1.003 |
| text.zst3 mt4 | 2510 | 3110 | +23.93% | 1.181 |
| text.zst3 mt8 | 3036 | 3124 | +2.90% | 1.024 |
| text.zst3 mt16 | 3072 | 2782 | -9.43% | 0.915 |
| dll100.zst3 st | 1872 | 1870 | -0.11% | 0.998 |
| dll100.zst3 mt4 | 2900 | 2938 | +1.31% | 1.010 |
| dll100.zst3 mt8 | 3088 | 3002 | -2.79% | 0.962 |
| dll100.zst3 mt16 | 3154 | 3071 | -2.63% | 0.967 |

The candidate's `skewed.zst9` mt8 median reads 16.99 ms, its mt4 17.33 ms and its mt16 17.45 ms, against the 16.5 ms target. A core-pinned 0-7 session read candidate mt8 at 1938 to 1963 MiB/s against base 1857 to 1874, with a repeat pinned session at 1860 to 1900, so the machine's placement band brackets the target and the unpinned required A/B misses it. The single-thread controls stay inside 2 percent on all five frames. The controls also locate the residue: the handoff gains on the shapes whose first-segment staging gates the consumer, and pays its per-block feed cost where staging was already cheap, with `text.zst3` mt16 at -9.43 percent and `dll100.zst3` mt8 and mt16 at -2.79 and -2.63 percent.

The candidate is byte-exact: every measured `files` cell compares its output with the raw counterpart at workers 4, 8 and 16, `mtcheck bench/corpus` and `mtcheck bench/big` read ALL OK, and `parity --cases 1000 --mt 2,4,8,16` reports 0 hard divergences with 15 oneshot-asymmetry and 14 block-cap cases.

Verdict: refused, no code lands. The separate-buffer feed and the placement-neutral carrier are correct and move the target cells, and the candidate stops at the execute-plus-absorb floor. Its pinned no-verify mt8 wall reads 2092 to 2134 MiB/s, 15.0 to 15.3 ms, and the checksummed arm adds 1.6 to 1.9 ms of serial absorb, so the 16.5 ms target sits at the no-wait floor before any feed overhead. The per-block feed cost also fails the 2 percent control bar on `text.zst3` mt16 and `dll100.zst3` mt8 and mt16. The patch, binaries and logs stay under `/root/programs/fork/zstdx-targets/r156-x/` (`r156x-block-handoff.patch`, `zstdx-bench-base`, `zstdx-bench-cand`, `ab-cand3-6p.log`, `ab-cand3-pin07-*.log`, `parity-1000-cand3.log`, `mtcheck-*.log`, `probe*.log`). Reopening needs a handoff that delivers staged blocks into the existing whole-segment executor without per-block buffer hand-off and re-entry cost on staging-cheap shapes, plus a smaller first-segment cut or faster first-segment staging to remove the 2.4 ms segment-0 gate, and a checksum placement that hides or shrinks the 1.6 to 1.9 ms serial absorb.
