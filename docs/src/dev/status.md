# Status overview

This page states what the implementation can do today and how far it is from libzstd. It carries the capability table, the level ladder, the completeness estimates with their basis, the code layout, and the verification discipline each commit follows.

The snapshot is as of the 2026-12-09 release pass for v0.8.0. The branch goal from `AGENTS.md` is feature parity with upstream zstd and performance beyond it. Upstreaming is out of scope, and arbitrary unsafe code, SIMD and new instruction sets are allowed.

## Capability table

<!-- prettier-ignore -->
| Capability | Status |
|---|---|
| Bulk codec | yes |
| Streaming codec | yes |
| MT encoding | yes |
| MT decoding | yes |
| Frame checksum | yes |
| `zstdx::compat` | yes |
| Dictionaries | yes |
| Forced window log | yes |
| LDM | yes |
| Superblock and C FFI | yes |

Each section below states the behavior behind one row and links to the page that owns the detail.

## Compression levels

<!-- prettier-ignore -->
| Tier | Level | Matcher strategy | Window | Notes |
|---|---|---|---|---|
| Uncompressed | 0 | raw block | none | data stored inside a zstd frame |
| Fastest | 1 | fast, hash5 single-probe table | 768 KiB | row 2: fast H16/W20 |
| Fast | 3 | dfast, hash8 and hash5 dual-table single-probe | 2 MiB | row 4: dfast H18/C18 |
| Balanced | 9 | hash chain with lazy2 | 4 MiB | H21/C20, aliased beyond 1 MiB like libzstd cLog<wLog, depth 8 |
| Best | 13 | btlazy2 over the DUBT tree | 64 MiB | rows 13-15, W22/H22-23, O(1) fill and search-time batch sort |
| Opt | 17 | btopt, full port | 8 MiB | rows 16-17, W23/H22/C22 |
| Ultra | 19 | btultra and btultra2, full port | 8 MiB | rows 18-22, 2-pass first-block statistics |

The ladder has one parameter row per numeric level, modeled on libzstd's `clevels.h` large-source table. The rows live in `LEVEL_PARAMS` in `encoding/match_generator/params.rs`. `Level::from_zstd(n)` maps exactly, and negative levels clamp to 1. The named tiers alias representative rows.

The Fast tier also covers rows 5-12, which use the tagged row matcher with libzstd's own attempts. A narrow-head verdict cuts that budget, and those rows reach json at x1.19 to x1.29 with 4.8% to 16.4% fewer bytes. The Best tier rows 13-15 sit in libzstd's btlazy2 territory with C's exact S4, S5 and S6 ladder, and the O(1) fill plus search-time batch sort live in `dubt.rs` and date from 2026-09-14. The Opt tier uses the L17 row with the ring capped below libzstd's C23, which costs json 19.6% less time and 0.16% more dll bytes.

Ultra rows 20-22 widen to W24-26 with the ring capped at 24 and the hash at 22. The ring carries two u32 link slots per position, where libzstd's chainTable carries one. libzstd's own C27/H25 geometry lands near 640 MiB per encoder and rides every MT worker's pooled state, while the caps hold about 144 MiB. Libzstd runs C25-27/H23-25 u32 in the same rows.

Fastest keeps its 768 KiB window. A beyond-W21 expansion was measured as a loss, as recorded in [falsified directions](negative.md), and LDM covers the longer reach.

### Known-length adjustment

Known-length sources resize their row through a port of libzstd's `ZSTD_adjustCParams`: window at most srcLog, hash at most wlog+1, and chain or ring at most wlog. Bulk paths pass the exact size, streaming passes the pledge, and the CLI passes file metadata. Unknown sizes keep the row. The entry points are `Matcher::set_source_hint` and `FrameCompressor::set_size_hint`.

On adjusted bands from 64 KiB to 4 MiB of json and text, ratio is at parity with libzstd at every probed level, and chain rows are 5% to 15% denser. The 4 KiB band kept a fixed-overhead gap of about 40% on json at that measurement, from block and header entropy coding of tiny payloads. The small-literal huffman fix closed that ratio to ±1-5%. Small calls win on speed: 4 KiB at L19 takes 5.96 ms per call against 16.20 ms, process spawn included.

### Ladder measurements

The current rung-by-rung table ran 2026-12-14 on all 22 rungs across five payloads with `matrix --mode enc-st --full-ladder`, interleaved medians, and it is the ladder's reference: no rung is Pareto-dominated on all five payloads, and we are both denser and faster than libzstd on text 18-22, jsonreal 9/11/12/14/15 and json 9 and above. On four payloads the tightest dominated near-miss is level 8 against level 9, 1 to 2 percent of wall on textreal and jsonreal, so those two rungs keep their separate parameters.

The Best tier's job grid is one equal segment per worker rather than a pin, gated on three classes: the deep-LDM band, payloads under the far screen's 4 MiB span, and a `Dense` head whose far-screen sample fills the twin bar. It reads `textreal.best` 16 to 34.5 MiB/s at mt8 and 18 to 42.5 at mt16, `jsonreal.best` 43 to 139 and 45 to 125, `json.best` 71 to 377 and 73 to 474, at +0.4 percent or less size and with `text.best` and `dll100.best` pinned. The far sort's `SORT_AGE_CAP` holds the batch-sort descent at 2 MiB, which reads `dll100.best` bulk-mt8 1.530 to 1.084 of libzstd's wall at +0.06 percent size. See [mt-stream](perf/mt-stream.md) and [matchers](perf/matchers.md).

The first ladder A/B ran 2026-09-12 on 32 MiB json and text against the libzstd CLI at the same level. json is at parity or denser on every row except the dfast rows at +0.2% to +0.3% and the opt rows at +0.1% to +0.4%. Chain rows are 13% to 17% denser and rows 13-15 are 9% to 10% denser. text rows 1-8 are far denser through the window, rows 9-12 are 2.6% to 2.7% behind libzstd's row matcher, rows 13-16 are 0.4% to 5% denser, and rows 17-22 are 0.2% to 0.3% behind.

Two inversions are known. Our deep-chain rows 10-12 sit between our opt rows 13-16 on json, because the chain is strong there, and libzstd's own ladder inverts json levels 1 and 3 by 15% in the same direction. Greedy row 5 trails dfast row 4 on interleaved-random shapes, which mirrors libzstd's 1% to 5% inversion. All 22 levels across 5 corpora roundtrip through the libzstd CLI.

## Codec paths

### Bulk and streaming codecs

Bulk encoding is zero-copy and uses state pools, which are thread-local for ST and cross-thread shared through the stream leases for MT jobs. Decoding writes directly into the flat output. `compress_with` declares a `pledged_size` in the frame header, validated and byte-identical to the pledged stream, measured 2026-10-16, and the FFI one-shots ride it. Streaming output is byte-identical to bulk when no flush is issued. A forced window log through `InputShape::with_window_log` works on all paths, and blocks cap at the window per RFC 8878 Block_Maximum_Size. See [encoding](perf/encoding.md).

### MT encoding

Bulk uses overlap jobs and streaming uses bursts. `workers` above 1 engages the pool, and `no_std` reports `Unsupported`. See [mt-stream](perf/mt-stream.md).

The balanced row's plain-lattice bulk jobs build one shared reach strip from the calling thread (1f524b03) in place of the per-job fill. It buys 5.91 percent ratio on jsonreal.balanced.bulk-mt and reads 22 percent slower on text.balanced.mt8, tracked as todograph item `mt-shared-strip-cost`.

### MT decoding

Decoding is segment-parallel with a stage A worker pool and a serial stage B, and the stage-B executor runs the libzstd-shaped loop structure ported from the single-thread core. Ramp frames additionally get a piece-parallel stage B in `decoding/mt_pieces.rs`, which is env-paired with the encoder ramp and engaged by measured validation. On json.lvl3 at mt8 that reaches 3.2x over serial stage B at +0.00% size. Plain frames reach 1.82x the zstd stream reference on json at mt16, 1.90x on dll100 and 2.46x on skewed at mt8, from the 2026-11-30 release pass, the real payloads reach 1.44x on jsonreal and 1.98x on textreal at mt16, and the multi-frame lane budget scales the multi payloads at 2.60x to 3.18x single-thread at mt16. The remaining walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`). See [mt-stream](perf/mt-stream.md).

The piece verdict is consumed only after staging completes, because an over-pledged frame could otherwise engage pieces off a partial prefix and silently drop the divergence. A handcrafted-frame regression covers that case. The piece gate narrows the pledge through `usize::try_from`, which covers the 32-bit wrap class. A seeded MT mutation smoke and the `decode_mt` fuzz target check MT output against sequential output byte for byte.

A prepared (parsed) dictionary steers decode off the parallel fast path in the same way as a raw dictionary. The parallel fallback builds a fresh frame decoder, which once dropped the dictionary silently. `threads_with_prepared_dictionary_decode` covers it.

### Frame checksum

The checksum is optional on encode and can offload to a sidecar thread. Decode verifies it on every path. ST folds the compare into the trailer read, and MT absorbs it inline in stage B over the hot just-executed ranges. A mismatch reports `ChecksumMismatch`, matching libzstd. `DecoderOptions::verify_checksum(false)` opts a decoder out of the verification on every decode path — the xxh64 is never computed, only the trailer word is consumed — where libzstd offers only the experimental `ZSTD_d_forceIgnoreChecksum`; the CLI mirrors `zstd -d --no-check`, and the compat `Decompressor` carries it as `verify_checksum(bool)`. See [decoding](perf/decoding.md) and [encoding](perf/encoding.md).

### Compatibility layer

`zstdx::compat` covers the full non-experimental surface after a sweep against zstd 0.13.3 on 2026-10-19, re-audited on 2026-10-29 as the bulk parameter methods landed. Bulk paths pledge the frame content size, matching the libzstd one-shot, and empty input declares 0. `Compressor::set_compression_level` clears the dictionary, `set_dictionary` takes the level, and `Decompressor::set_dictionary` is present, all matching upstream semantics. The bulk types carry the zstd 0.13 parameter methods as well: `include_checksum`, `include_contentsize`, `window_log` and `multithread` on `Compressor`, `window_log_max` on `Decompressor` over the range gate shared with the stream side. A bulk context is job-shaped, so every setter applies to the next complete job, and the parameters survive a dictionary re-register; `include_contentsize(false)` degrades the bulk pledge to an input-shape hint exactly as the stream encoders do. `compat::dict` provides `EncoderDictionary::copy` and `DecoderDictionary::copy` with one shared parse per handle, and a failed parse replays as an error where zstd_safe panics. The `dict_builder`-gated trainers are `from_samples`, `from_continuous`, `from_sample_iterator` and `from_files`.

On the stream side, the read side has `with_dictionary`, `with_buffer`, `set_pledged_src_size` and `include_checksum`. Both sides have `window_log`, `include_contentsize` and `with_prepared_dictionary`. A pledge under `include_contentsize(false)` degrades to an input-shape hint. `write::Decoder::on_flush` exists, and `AutoFlushDecoder` flushes on drop, which is the zstd shape. `Encoder` and `Decoder` are re-exported at the root, and `upper_bound` answers `ZSTD_getFrameContentSize` semantics.

The option surface is complete for the non-experimental items. `include_dictid` exists on both stream sides and on `bulk::Compressor` over the new `EncoderOptions::include_dictid` flag. `long_distance_matching(bool)` maps onto `EncoderOptions::long_distance_matching(LdmMode)` with the enable and auto modes, because the upstream bool cannot express disable. `with_ref_prefix` exists on `write::Encoder` and `read::Decoder` as the raw-dictionary load. `set_target_cblock_size` stays excluded by the sub-block-splitting falsification, recorded in [negative](negative/entropy.md) and tracked as todograph item 18. The setter serves fixed-size transport chunks, which is a different axis from ratio, so its reopening condition is an explicit transport-chunk API rather than a ratio win. The compat level knob is an exact numeric mapping: a level value names the row of the same number, and the ladder is anchored on libzstd's strategy families, so `-mx9` keeps libzstd's `lazy2` class. The geometry inside a row is this crate's own, tabulated level by level in the [FFI streaming gap](bench/ffi-stream-gap.md) and anchored in the `zstdx::compat` module docs. Re-anchoring the ladder on libzstd's rows moves frame bytes by design, which makes it a parity decision the operator owns, not a compat gap.

Items that rest on `zstd_safe` are deliberately out: `stream::{raw,zio}`, `with_context`, `with_writer`, `with_encoder`, `set_parameter`, `context_mut`, and the experimental items. Prepared-dictionary decode is verified on every shape through bulk, read and write paths and through drop-flush, under a seeded corruption smoke. The `dict_builder`-off import lint is fixed. `Decompressor::set_dictionary`'s empty-slice detach note is exact: raw dictionaries detach, and id-keyed dictionaries stay reachable.

See the [user guide](../user.md) for the API tour and [comparison](comparison.md) for the design-level differences. `decoding::frame` is public for header inspection.

### Dictionaries

Decode handles formatted and raw-content dictionaries through `Dictionary::load`, and an id-0 dictionary applies to frames without a dictID. Encode covers all ST paths through `EncoderOptions::dictionary`, `FrameCompressor::set_dictionary`, the CLI `-D` flag and `--patch-from` with a raw-content reference under libzstd's refPrefix semantics. Frames interoperate in both directions.

A formatted dictionary loads its content as match history, seeds the entropy tables and declares its dictID. Headerless raw content acts as pure match history with default repcodes. Both match libzstd, and libzstd can decode the frames.

MT encode seeds the frame's first job from the dictionary exactly as the ST entries do, through `reset_with_dictionary` and a dedicated owned-window state kit. Later jobs keep the stock strip model like libzstd's zstdmt, with the CDict on job zero only and forceMaxWindow after. With a 110 KiB trained dictionary on 32 MiB json and text, dict-MT is within +12 to +29 B of dict-ST on text (+0.02% to +0.05%), +0.19% and +0.40% on json fastest at mt4 and mt8, and +0.01% on best. Walls for dict-ST to dict-MT4 are x3.0 to x8.1, and mt8 is x3.3 to x7.1 on json and x1.4 to x1.8 or x1.4 to x1.9 on text. Non-dict MT outputs are byte-identical in the st and mt4 all-levels dump differential against main.

At fast and balanced levels, the pre-existing dict-row parse dilution makes dict-ST lose to plain ST on 32 MiB homogeneous payloads, by +840 KB on json L9. Dict-MT confines that loss to job zero and comes out 2.1% and 12.4% smaller than dict-ST there.

Training produces raw content with a deterministic fastCover port: shuffled samples, sliding distinct-dmer scoring, and a k-sweep scored on a held-out split. It runs through `zstdx-bench train`. On the 3-seed fixture, content is ahead of `zstd --train` for every seed and level in raw form, and formatted totals are 1,862 B smaller across 7 of 12 cells, with seed-22 trailing 32 to 52 B per level. Formatted emission ships through `dict/finalize.rs`, the `ZDICT_finalizeDictionary` port, and `zstdx-bench train --formatted`.

Dict frames with a pledged payload of 16 KiB or less adopt libzstd's small clevels rows: chain at rows 4-8, measured 2026-09-21, and opt at rows 11-22, measured 2026-09-22, with fixture-tuned knobs. Holdout raw size lands within -2.7% to +2.9% by level, and formatted output is ahead everywhere. At lazy levels and above, dict frames run libzstd's exact three-way sequence-table selection, with holdout raw output 4 to 9 B smaller and within ±1.8%.

The width-4 dict-row semantics disarm above a 256 KiB span of payload plus dictionary, and the span key now rules every dict-row knob after the swap and unknown-arm holes were closed on 2026-09-23. The greedy -4 row's exact-once insert residue closed on 2026-11-05 (todo 6): the scan insert keys the searched position and the covered fill starts at the insert frontier, moving the row -412 to -501 B per cell with every other dict row byte-identical. The -11/-12 btopt-row attribution was falsified under same-dict pairing.

Review findings in this area are covered by tests. Stream-MT capture engagement once re-stamped a suppressed dictID on the armed fast-row header when `include_dictid(false)` met a dictionary, because re-serialization read the dictionary instead of the construction-time resolution. `dict_mt_capture_keeps_suppressed_dictid` covers it. The FFI streaming decoder once registered a ref'd dictionary by id only, so a dictIDFlag-suppressed frame decoded without it and failed with "Data corruption detected". It now registers the options-style null id, and `suppressed_dictid_stream_decodes_with_loaded_dict` covers it. The option tests had broken `--no-default-features` through `std::io::Write` imports where the encoder implements the crate's own io trait, and through an ungated workers arm. Both are fixed and the suite is re-gated.

Prepared-dictionary call economics closed as well. The parse resolves once per attachment. Pooled ST dictionary states restore a captured post-seed image of tables, filled trees and entropy, keyed to the dictionary identity, the level, the LDM mode and the payload size's seeding projection. Size-varying records inside one projection class stay on the hit path. See [encoding](perf/encoding.md).

### Long-distance matching

LDM arms on row 9, with W26, reach W22 and 9.75% smaller dll100 output. It also arms on windows of 32 MiB and more for frame-continuous paths and for bulk and streaming MT captures, which carry cross-job history. Whole-prefix strips cover windows in [32, 64) MiB, and windowed snapshot-ring jobs cover windows of 64 MiB and more. dll100-mt equals ST +0.17% at mt4 equal to mt8. The opt family uses optLdm, the lazy family uses the gap-parse, and both live in `encoding/ldm.rs`. See [matchers](perf/matchers.md).

### Small frames and C FFI

The superblock layout handles small-frame literals through `LitStreams`. Known-length frames of 64 KiB or less emit one-stream huffman literals sections, which measured 2026-10-01 saves 7 to 9 B on the small-payload 1K and 4K cells and lands several bytes ahead of libzstd, including its `--target-compressed-block-size` form. 32 MiB outputs stay byte-identical. Sub-block splitting was falsified for ratio, as recorded in [negative](negative/entropy.md) and [encoding](perf/encoding.md). preSplit is a screened port on the balanced chain row.

`crates/zstdx-ffi` builds `libzstd.so` and `libzstd.a` with the simple, context, streaming, reset, pledged, compress2, CDict, DDict, loadDictionary, getDictID, metadata, bounds, parameter-readback, cParams-helper, estimate, frame-walk, skippable, prefix-ref, advanced-constructor, `CCtx_params`-bag, refCDict, block-level decode, thread-pool re-attach and introspection entries. That is 136 of the 175 functions the header declares (139 exported symbols), with libzstd interop in both directions and a golden-grid parity gate. The C harness doubles as a reference-parity gate. See [ffi](ffi.md).

## Completeness against libzstd

These are subjective estimates used for targeting.

<!-- prettier-ignore -->
| Dimension | Estimate | Basis |
|---|---|---|
| decode features and correctness | ~90% | Spec compliance, dictionary decode, and corpus plus fuzz coverage. Parity rounds on 2026-10-23 swept entropy headers, sequence execution, literals tails and dictionary paths against libzstd. Decode window semantics match libzstd: streaming enforces the buffer generation model, one-shot decodes the whole history by design, and probes pin each decode path. See the [parity review](review/parity.md) and [window semantics review](review/winsem.md). |
| decode performance | at parity or ahead on json, text and skewed, dll100 about 95% | The 2026-11-30 release pass: x0.83 to 1.02 bulk and 0.88 to 1.04 stream on json, text and skewed, x0.94 to 1.01 on dll100, and the real axes at x0.97 to 1.04 on jsonreal and 0.87 to 0.96 on textreal. See [dec-gap](bench/dec-gap.md). |
| encode features | ~90% | The full 1-22 ladder, dictionary encode on ST and MT, formatted-dictionary training and emission, adjustable window, LDM, MT, streaming, preSplit on the chain row, small-frame superblock literals, and the 139-symbol C FFI. |
| encode speed | wins and losses split by tier | The ladder speed curve and the current per-tier x are below. |
| encode ratio | matched at every tier | The full-corpus ratio sweep measured 2026-11-30 is below, and the recorded real-corpus axes read +1.91% geo-mean. |
| API and ecosystem | ~85% | Bulk, streaming, the full non-experimental compat surface, and the CLI's zstd 1.5.7 core surface. The C FFI ships 136 of the 175 functions `libzstd` declares. The missing entries are the static-workspace, push-API, thread-pool constructors, block-level encode, deprecated and sequence-producer families, with recorded verdicts, and language bindings. |

### Encode speed measurements

The 2026-09-12 ladder speed curve on json 32 MiB ST through the CLI gives chain rows 137, 67 and 25 MiB/s at L6, L9 and L12 against libzstd's 423, 165 and 82, which is 0.25x to 0.33x. Opt rows give 7, 4 and 2 at L13, L17 and L19 against 54, 6 and 3, which is 0.13x at the btlazy2 slot and about 0.7x at btopt and above. Fastest and fast give 447 and 340 against 1118 and 812. Small calls win: 4 KiB at L19 takes 5.96 ms including spawn against 16.20 ms.

The 2026-12-09 release pass reads json tiers at x1.23, 1.05, 0.78, 0.46, 0.81 and 0.92, with fastest carrying the gated dense geometry and the balanced row reading a healthy in-pass 0.78 at 21% more ratio. The best row holds the store gate's 13.5% denser output: json.best reads 0.46 in-pass at 78 MiB/s on a cell whose layout wander spans 0.37 to 0.46 across three passes, skewed.best 0.02 at 545 MiB/s, and dll100.best 1.12 in its Dense class at 19,565,854 bytes. The opt-tier family's v0.7.1 gains hold: json opt and ultra read 0.81 and 0.92, and dll opt and ultra 0.86 and 0.94. Zeros reads x0.20 and 0.17 at fastest and fast. Dll reads x1.00, 0.98, 0.98, 1.12, 0.86 and 0.94, with 49.8% and 31.2% smaller output at fastest and fast and 12.9% to 16.6% smaller from balanced up. Bulk MT reads x1.04 on json.fastest and 1.09 on text.balanced at mt8, and ahead on every other recorded cell.

Every `x` from the 2026-12-09 pass on is the matrix's interleaved A/B duration ratio of zstdx over libzstd (`AbReport::print`), so x below 1 is a zstdx win and not a deficit, as it stands for the zeros rows. The 2026-09-12 CLI curve above states zstdx throughput as a fraction of libzstd's speed instead, which is the inverse scale.

The 2026-12-14 R146 census re-measured the whole ladder instead of the six tier rows and supersedes the mixed dates of the per-tier numbers above. At `--parallel 1` and 200 ms per side, levels 1, 3, 6, 9, 13, 17 and 19 on json, text, skewed, random, jsonreal, textreal and the 100 MB dll payload, plus one streaming textreal cell per level, read every row from 17 up as a win on every shape. The structured and real payloads lose at levels 1, 3 and 6 (bulk-st json x1.224/1.048/1.102, text 1.476/1.036/1.189, jsonreal 1.238/1.149/1.100, textreal 1.545/1.083/1.228, dll100 0.908/0.955/1.153), level 9 reads json x0.771, text x0.880, skewed x0.041, random x0.677, jsonreal x1.014, textreal x1.229 and dll100 x0.963, and the deep rows split (json.l13 x0.451, text.l13 x1.120, jsonreal.l13 x0.991, textreal.l13 x1.285, dll100.l13 x1.079). Ranked by wall, the two `textreal.l13` cells own 1.272 s of the census's 2.270 s deficit, 56 percent, and name the next target; the cell's floor is priced in [negative matchers](negative/matchers.md#the-prose-best-cell-at-the-r146-census), and the grid and the ranking are in [matchers](perf/matchers.md#the-r146-encode-speed-census).

Stream-mt8 keeps every json tier at or below x0.49 and wins five of six textreal and jsonreal fast-through-ultra rows, with jsonreal best at x0.81. On dll100, stream-mt8 is ahead at fast, opt and ultra at x0.48, 0.46 and 0.59. Fastest at x1.96, balanced at 1.06 and best at 1.59 carry the capture's 49.8%-smaller density and are not iso-ratio, tracked as todograph item 17. Json small payloads at l9 read x1.09, 0.95, 0.67 and 1.01 through the head verdict.

Landings since the 2026-11-30 pass fold into this record. The compare run's word prime (2026-12-07) cut textreal.best by 3.83 percent and jsonreal.best by 5.17, the tree descent's distance-domain resolve (2026-12-07) cut the same two cells by 2.29 and 3.32, and the fastest scan's entry-domain resolve (2026-12-07) moved jsonreal.fastest by +1.1 percent and textreal.fastest by +0.8 with the fast, balanced and opt controls flat, [matchers](perf/matchers.md). The pledged publisher's single-scan segment (2026-12-07) moved the dll400 l9 w16 write cell by +2.6 percent and dll100 l9 w16 by +2.8, [mt-stream](perf/mt-stream.md). The fastest row's word extension (2026-12-08) cut the backward extension to word steps for another +0.6 on jsonreal.fastest, and the tree rows' domain-class resolution (2026-12-08) bought textreal.best 1.58x wall for a priced +2.93 percent size, rows 14-15 at 1.80x and 2.02x, with dll100's best and opt rows at unchanged bytes reading 1.12 and 0.86. The Best rows' far-repeat tree domain took its measured 8 MiB knee (2026-12-10): jsonreal.best gains 13.7 percent of wall for a priced +4.22 percent size and reaches x1.007 against libzstd, rows 14-15 13.1 and 15.9 percent for +4.28 and +4.33, [matchers](perf/matchers.md).
The fastest row's hash probe fold (2026-12-10) resolves the accept bar's bytes inside the candidate compare and drops the bar's branch, moving textreal.fastest x1.7790 to 1.4975 and jsonreal.fastest x1.2930 to 1.2160 in the locked eight-round A/B at byte-identical frames, with text.fastest x1.6190 to 1.4550 and the fast, balanced, best and dll100 rows inside their spreads, [matchers](perf/matchers.md). R135 (2026-12-10) landed six changes: the fastest row's accept bar folded into the probe compare moves textreal.fastest x1.779 to 1.498 and jsonreal.fastest 1.293 to 1.216 at a 27.6 percent mispredict cut; the Best rows' far tree domain at its 8 MiB knee moves jsonreal.best 0.852 to 0.747 s for a priced +4.22 percent size and x1.213 to 1.007; the narrow-alphabet deep verdict reads skewed rows 16-22 as row 9 (7.3 to 20.0 s become 0.016 to 0.019 at denser frames), closing 5,440 ms of the roadmap's 9,194.6 ms wall gap; the opt rows' MT strip fill covers one ring, which moves text level 16 bulk-MT from 1,695,727 to 576,716 B at 0.82x wall; the LDM fill's lanes key on the concurrent fills, +8.4 to +20.7 percent on the light row's stream-mt8 cells; and the ultra seed parse's literal reserve fixes a heap corruption at levels 18-21 on short tail jobs. The ratio sweep reads +4.03 percent and [r135-audit](review/r135-audit.md) records the round's landings against the invariants. R136 (2026-12-10) is byte-neutral: the tree rows' entry admission collapsed to a one-sided floor, -6.0 percent whole-encode instructions and 2.2 to 3.1 percent on textreal.best and dll100.best, and the shared strip build fills snapshots only, which moves `text.balanced.mt8` x1.085 to x1.052; the dll100 odd-worker decode report was closed as not reproducible and the decode MT grids now walk the odd counts.

R140 (2026-12-13) took four wall and byte levers on the schedule. The incompressibility-gated runs' LDM fill now defers across a gated run, so `random.balanced.stream` reads x1.385 to x0.540 against libzstd at byte-identical output. The opt rows' MT strip admits every position and a job that adopted a strip seeds its prices, which moves `jsonreal.opt.stream-mt8` +3.22 to +1.82 percent, `textreal.opt` +2.76 to +1.19 and `textreal.ultra` +2.27 to +0.03, at 25 to 40 percent wall on the unpledged deep stream cells. The open deep-band stream's job grid ramps its head band, which moves `dll100.best.stream-mt8` 33 to 53 MiB/s and `dll32` 11 to 17 for 2,046 B. An MT job's strip table fill now waits for the job's first scan, which takes `random.balanced.stream-mt8` 415 to 2,727 MiB/s at the same bytes and removes 90.3 percent of that frame's instructions. The Best tier's body is closed for this geometry by five priced refusals, and the round's ranking, landings and gate are in [research](research.md) `## R140 round map`.

R141 (2026-12-13) closed the schedule's light-row tail and two deferred halves. An MT job's seed scan now rides its deferred table fill, which removes 46.1 percent of an all-raw 32 MiB frame's instructions and moves `random.balanced.stream-mt8` 5,382 to 5,554 MiB/s at byte-identical frames. The open deep band's body step widened to 17/16 of the pinned job size, which the gate re-measured at `dll100.best.stream-mt8` 51 to 69.5 MiB/s and `stream-mt4` 43 to 64 for +21,314 B, with dll32 flat. The Growing grid's finish tail splits four ways above the strip scale, which moves the FFI write-feed cell's l1 w8 wall 232.0 to 197.7 ms and l3 w8 252.6 to 241.0 for +0.03 to 0.12 percent frame bytes. The bit writer's published length and reserve baseline collapsed to one entry, which removes the reserve-against-len class at byte-identical output across both dumps. The row fill's block prefetch is byte-neutral and reads flat at the gate: `text.balanced.mt8` 619.5 to 626 MiB/s at x1.066 to 1.0575 over six position-balanced rounds a side, where the landing recorded x1.069 to 1.043. The round's gate, its field table and its five priced refusals are in [research](research.md) `## R141 round map`.

Three further landings closed the round after its gate. The chain strip fill now prefetches a hashed 64-position block's head and link lines, which reads the FFI write feed 285 to 290 MiB/s at mt16 and 250 to 254 at mt8 at byte-identical frames. The open capture's ten nested prefix LDM fills collapse into one `LdmPrefixWalk` plus eight table copies, so the prefix jobs' spans read 0.001 to 0.005 ms against 6.1 to 45.7 and the frame keeps its recorded 24,088,252 B. The deep rows' bulk lattice and the fastest row's open capture lattice are refused with their prices, the first because relocating the step function re-lays the stream core's code and taxes the open stream 16.2 percent, the second because its w8 arm's sign flips session to session.

R145 (2026-12-14) vectorised the uniform-run gate, which is 92.4 percent of a zeros-class frame's cycles. `encoding::util::is_uniform` compared four u64 words per 32 bytes and LLVM lowered the fold to four `cmp` plus four `jne`, 11 instructions and 5 branches per batch; it now runs one 64-byte AVX-512 mask compare per block, which moves zeros.fastest x0.204 to 0.161 and fast x0.176 to 0.137 over six interleaved position-balanced rounds a side at byte-identical frames, with every json, text and random control inside the host's spread, [matchers](perf/matchers.md). The duplicate `strip_is_uniform` gate collapsed into the same kernel.

### Encode ratio measurements

The 2026-12-09 release pass records the **+4.02%** geometric mean over the full-corpus `ratio` sweep on the regenerated `text.raw`, the figure the R133 correction quoted from a fresh corpus, so the record is reproducible from the tracked corpus. The recorded real axes read **+1.67%** geo-mean, jsonreal +3.49% and textreal -0.12%, the tree rows' domain class moving the four textreal.best cells by its priced +2.93 to +3.01 percent, and the far-repeat domain knee spending +4.22 to +4.33 percent of our own size on the jsonreal tree cells while jsonreal.best keeps 8.37 percent over zstd-13.

The text.best cells read +0.04% to +0.11% after the cold-head probe step, measured 2026-09-18, and the store gate's 81-byte giveback. The recorded losing residues are text.opt at -0.29% to -0.31%, json.opt st cells at -0.11% to -0.13%, json.fast mt at -0.12% to -0.14% and skewed.opt at -0.06%, which is a near-tie. text.balanced holds +1.65% to +1.71% from the cold-start DUBT head, and 4 KiB json sits at ±1-5%.

Against the zstd crate, dll best, opt and ultra are 12.9%, 16.1% and 16.6% smaller. The far-class floor lift on opt rows and the row-9 gap-parse LDM consumer, measured 2026-09-24, put dll100 balanced, opt and ultra 1.9%, 4.5% and 1.4% denser than `zstd -9/-17/-19 --long=26`. See [matchers](perf/matchers.md).

### API and ecosystem detail

The CLI covers levels 1-22, `-D`, and the audited zstd 1.5.7 flag surface: `--long`, `--[no-]check` and `-C`, `--stream-size`, `--size-hint`, `-M` with its `--memlimit` aliases, `--filelist`, `--single-thread`, `--[no-]progress`, `--no-dictID`, `--[no-]content-size`, `--exclude-compressed`, `--output-dir-flat`, `--auto-threads`, `--` end-of-flags, last-wins repeated value flags, and `-l/--list` with zstd 1.5.7's byte-identical column layout and error categories. The R75 audit classified every remaining reference flag: identity flags parse as no-ops where behavior is identical by construction (`-n`, `--[no-]asyncio`, `--[no-]mmap-dict`, `--format=zstd`), and every knob without engine support rejects loudly with its reason (`--sparse`, `--rsyncable`, `--[no-]compress-literals`, `--[no-]row-match-finder`, `--target-compressed-block-size`, `--zstd=`, `--max`, `--trace`, `--show-default-cparams`, `--priority=rt`, `-s#`, `-S`, `-p`, `-P#`, `--output-dir-mirror`, and `--ignore-errors` with zstd 1.5.7's own diagnostic because that version removed it). The full table is in [cliparity](review/cliparity.md).

Multithreaded compression of a regular input file of 1 MiB or more feeds the encoder through a read-only mmap into `read::OwnedEncoder`, the zero-copy source, instead of the buffered-reader pump. Interleaved CLI A/B (2026-11, 8 rounds/side, medians, dll100/dll32 at `-T8`) measures 1.5x to 1.7x at levels 1 and 3 and 1.06x at level 19 on a warm page cache, and about 1.09x cold, where the page-in dominates. The feed declines to the reader path for stdin, non-regular or small files, `-T1`, `--adapt` and visible progress, and the frame bytes are byte-identical either way.

`--train` emits formatted dictionaries through the `dict_builder` passthrough feature, with interop round trips both directions and zstd's small-corpus warning pair: DiB's level-2 lines plus `COVER_warnOnSmallCorpus` over the trainer's dmer count, byte-identical.

`--patch-from` provides diff mode. The reference goes through the `-D` load path as raw content, the window is the next power of two above the source clamped to 10-27 per fileio.c, the decode bound is raised to the reference, and the flag implies `--ultra`. It interops with libzstd in both directions.

`--adapt` is the fileio.c adaptation engine translated from per-MT-job frame-progression counters to per-chunk phase timings. It runs 8 MiB chunk frames with ±1 steps, using the reference's 9/8 output-bound and 33/32 encode-bound thresholds, a bare input-bound compare and a 1/6 s refresh gate. `min=` and `max=` parse per parseAdaptParameters with the engine's 1-22 defaults, and the starting level clamps per zstdcli.c. It works with any `-T`, because re-leveling is per frame. `-vv` traces the decisions. The multi-frame output lists under `-l` and interops both directions.

Pass-through decode is controlled by `--pass-through` and `--no-pass-through`, and defaults on with `-f` to stdout. It applies gzip `-df` semantics over a fileio-style frame-granular decode loop, which also brought skippable-only streams to zstd's clean exit 0 and the foreign-format magic refusals to their exact lines.

`-b#` is a `benchzstd.c` port with the `BMK_benchTimedFn` timing core, byte-identical result lines, `-i/-e/-B/--split/-bd`, and a byte-identical `lorem.c` synthetic corpus for the no-FILES case. Level 0 maps to the engine's raw-store level 0. The `-i0` budget takes benchfn.c's run_ms clamp, so a zero budget reports its first measured round instead of spinning to the half-second floor. `--patch-from` under `-b` is ignored, matching the reference, which aliases the patch reference into dictFileName only after the bench dispatch.

See the [user guide](../user.md) for flags and options.

## Code structure

<!-- prettier-ignore -->
| Module | Contents |
|---|---|
| `bit_io/` | bit readers and writers: reverse bit reader `BitReader`, `BitWriter` |
| `blocks/` | block-level parsing |
| `decoding/` | decoder: frame, block, literals and sequence decoding, `sequence_execution.rs` for fused execution, `flat_buffer.rs` for the streaming flat window, `ringbuffer.rs` for the dictionary path, `mt.rs` for segment-parallel decode |
| `encoding/` | encoder: `frame_compressor.rs`, `match_generator/` with the driver in `mod.rs`, strategy loops in `parse_*.rs` and the level ladder in `params.rs`, `opt.rs`, `levels/fastest.rs`, `mt.rs` for bulk MT, `async_checksum.rs` for the sidecar checksum, `block_enc/compressed.rs` for entropy-coded blocks, `seq_codes.rs` |
| `fse/`, `huff0/` | entropy codecs |
| `xxh64.rs` | in-tree checksum, shared by encode and decode, with zero external runtime dependencies |
| `bulk.rs`, `stream/` | one-shot and streaming APIs, with `encoder_core.rs` and `encoder_mt.rs` plus `mt_pool.rs` worker leases |
| `compat/` | zstd-crate compat layer |
| `dict/` | raw-content dictionary training and the fastCover port, behind the `dict_builder` feature |
| `level.rs`, `options.rs` | level values and encode and decode options |

## Verification per commit

Each commit is atomic with a single-line message, formatted with `cargo fmt`, and passes debug, release and no-default-feature tests. It also passes a full-corpus interop roundtrip against the libzstd CLI, a corruption smoke test with zero panics, and the dump differential checks that use deterministic output as a regression probe. Decoder-touching changes add the decode parity differential, `zstdx-bench parity`, which runs the craft-and-mutate corpus against the zstd CLI and exits nonzero on divergence. Performance work uses back-to-back same-machine A/B reruns through `git stash`. Details and counterexamples live in [engineering and benchmarking methodology](pitfalls/workflow/measurement.md).

The [comparison page](comparison.md) is a design-level A/B record with design reasoning and code-symbol indices across both trees. It is not a current-state snapshot. The authoritative capability and gap assessment is this page.
