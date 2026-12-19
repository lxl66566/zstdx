# Summary

[Introduction](intro.md)

---

# For Users

- [User guide](user.md)

---

# Development Records

- [Status overview](dev/status.md)
- [Research map](dev/research.md)
- [Testing](dev/testing.md)

## Performance Comparisons

- [Performance snapshot](dev/bench/snapshot.md)
- [Bench matrix](dev/bench/matrix.md)
- [Benchmark methodology](dev/bench/methodology.md)
- [Tourbillon micro bench](dev/bench/tourbillon.md)
- [Decode gap against libzstd](dev/bench/dec-gap.md)
- [Encode dll100 gap against libzstd](dev/bench/enc-dll-gap.md)
- [Pinned dll payload](dev/bench/dll-payload.md)
- [FFI streaming gap against libzstd](dev/bench/ffi-stream-gap.md)
- [R115 probe record: LDM insert staging](dev/bench/probe-r115.md)
- [Shape taxonomy validation for the encode-side ramp](dev/bench/shapes.md)
- [R139 encode targets](dev/bench/r139-targets.md)
- [R155 post-round census](dev/bench/r155-census.md)

## Upstream Comparison

- [Comparison with official zstd](dev/comparison.md)
- [C FFI](dev/ffi.md)

## Performance Work

- [Decoding path](dev/perf/decoding.md)
- [Encoding path](dev/perf/encoding.md)
- [Matchers and compression levels](dev/perf/matchers.md)
- [Multithreading and streaming](dev/perf/mt-stream.md)

## Review Records

- [FSE core review](dev/review/fse.md)
- [Huffman coder review](dev/review/huff0.md)
- [Block layer review](dev/review/blocks.md)
- [Decode error paths](dev/review/parity.md)
- [Decode core cleanups](dev/review/declean.md)
- [Sequence-loop port review](dev/review/decloop.md)
- [Stage-A pool review](dev/review/decpool.md)
- [Decode parity differential](dev/review/diffbench.md)
- [Bench harness review](dev/review/benchharness.md)
- [Peripheral review](dev/review/periph.md)
- [Dictionary-frame decode parity](dev/review/dictparity.md)
- [FFI parity](dev/review/ffiparity.md)
- [CLI parity](dev/review/cliparity.md)
- [Encoder edges](dev/review/encparity.md)
- [Encode-path hardening](dev/review/hardening.md)
- [Decode-path walls](dev/review/decode-walls.md)
- [mzstd decode-side review](dev/review/mzstd-dec.md)
- [Optimal parser review](dev/review/opt.md)
- [Window semantics](dev/review/winsem.md)
- [MT job machinery review](dev/review/mtjobs.md)
- [R95 encode sprint review](dev/review/r95-sprint.md)
- [R95 decode sprint review](dev/review/r95-dec-sprint.md)
- [R98 review: NT feed, owned source, stepped drain, mid-epoch staging](dev/review/r98-review.md)
- [R100 MT/streaming machinery review](dev/review/r100-mt-review.md)
- [R131 review: the engine landings against the invariants](dev/review/r131-invariants.md)
- [R132 lane C: the retired release's page size and the DUBT null link](dev/review/r132-edges.md)
- [R132 review: the round's engine landings against the invariants](dev/review/r132-invariants.md)
- [R135 audit: the round's perf landings against the invariants](dev/review/r135-audit.md)
- [R150 audit: decode-side poison coverage](dev/review/r150-audit.md)
- [R152 audit: dfast selectAddr admission and compare-step census](dev/review/r152-audit.md)
- [R152 audit lane 18: reach-band shared row strip prefix snapshots](dev/review/r152-audit2.md)
- [R154 audit: the merged landings and the round regression gates](dev/review/r154-audit.md)
- [R155 audit: the merged landings and the round integration gates](dev/review/r155-audit.md)
- [R156-R157 audit: the landed changes and the integration gates](dev/review/r156-r157-audit.md)
- [R158 audit: the merged landings and the integration gates](dev/review/r158-audit.md)
- [R158 emit audit: the shared sequence and literal writers](dev/review/r158-emit-audit.md)
- [R158 lane V audit: the shared entropy table-build fold](dev/review/r158-v-entropy-audit.md)
- [R158 LDM split audit: the shared per-frame split cache](dev/review/r158-ldm-split-audit.md)
- [R158 lane AD audit: the AVX2 length-4 uniform literal lane kernel](dev/review/r158-simd-flat-audit.md)
- [R158 dictionary profile audit: the seed tail cache, small-dict opt rows and level 9 BtLazy](dev/review/r158-dict-profile-audit.md)

## Falsified Directions

- [Falsified directions](dev/negative.md)
  - [Decoding](dev/negative/decoding.md)
  - [Encoding matchers](dev/negative/matchers.md)
  - [Entropy, checksum and misc](dev/negative/entropy.md)
  - [Dictionary trainer](dev/negative/dict.md)
  - [MT and streaming](dev/negative/mt-stream.md)

## Pitfalls

- [Decoding pitfalls](dev/pitfalls/decoding.md)
  - [Block and buffer safety](dev/pitfalls/decoding/blocks.md)
  - [Streaming and multi-frame semantics](dev/pitfalls/decoding/streaming.md)
  - [MT decoding](dev/pitfalls/decoding/mt.md)
  - [Profiling and attribution](dev/pitfalls/decoding/profiling.md)
  - [Divergences from libzstd](dev/pitfalls/decoding/divergences.md)
- [Encoding pitfalls](dev/pitfalls/encoding.md)
  - [Frame format](dev/pitfalls/encoding/frame.md)
  - [Matcher](dev/pitfalls/encoding/matcher.md)
  - [Entropy coding and bitstream](dev/pitfalls/encoding/entropy.md)
  - [Memory safety](dev/pitfalls/encoding/memory-safety.md)
  - [Checksums and streaming](dev/pitfalls/encoding/streaming.md)
  - [Dictionary trainer](dev/pitfalls/encoding/trainer.md)
  - [Guard and codegen follow-ups](dev/pitfalls/encoding/codegen.md)
  - [Measurement and tooling](dev/pitfalls/encoding/measurement.md)
- [Workflow pitfalls](dev/pitfalls/workflow.md)
  - [Research strategy](dev/pitfalls/workflow/research.md)
  - [Measurement noise and criteria](dev/pitfalls/workflow/measurement.md)
  - [Benchmark tooling](dev/pitfalls/workflow/bench-tooling.md)
  - [Fuzz campaign](dev/pitfalls/workflow/fuzzing.md)
  - [Build and cargo](dev/pitfalls/workflow/build.md)
  - [Profiling and attribution](dev/pitfalls/workflow/profiling.md)
  - [Toolchain and environment](dev/pitfalls/workflow/toolchain.md)
  - [Corpus and reproducibility](dev/pitfalls/workflow/corpus.md)
  - [Editing tools](dev/pitfalls/workflow/editing.md)
