---
id: wholefn-feature-multiversion
description: "Whole-function BMI2+AVX2 multiversioning of the fast and dfast scans: the dfast row reads +0.7 to +1.5 percent, under the 2 percent bar"
status: done
priority: 3
type: task
tags: [perf, encode, matcher]
created_at: 2026-12-16T14:02:52Z
updated_at: 2026-12-16T14:02:52Z
done_at: 2026-12-16T14:02:52Z
---
Item: whole-function CPU feature multiversioning of the encoder scan bodies.

State: closed as a priced refusal at base `93349bc7`. Four hostings were built with a runtime `bmi2,avx2` dispatch per block around an `#[inline(always)]` body: `start_matching_fast`, `insert_covered_fast`, `compress_fastest` and `start_matching_dfast`. No hosting reaches the 2 percent wall bar.

`start_matching_fast` reads -0.34 percent instructions with +3.57 percent branches on `textreal.l1`, and its 3-round matrix reads 0.982 on `textreal.l1` and 0.987 on `text.l1` against flat controls. The covered fill is an outlined call whose feature body keeps the base size (`0x1a3` to `0x1a5`) and replaces `shr %cl` with equal-count `shrx`, while per-call dispatch costs 1.30 to 1.36 percent instructions. `compress_fastest` covers only its 5.3 KiB header body because scan, entropy and splitter sit in outlined callees. `start_matching_dfast` is the only positive row: a clean same-binary toggle reads +0.7 to +1.5 percent on the four fast cells and controls inside 0.6 percent, and six two-binary rounds give +1.4 percent on `dll100.fast` and `jsonreal.fast`, with the first session's +2.7 percent not reproducing. Adding AVX-512 lowers `dll100` and `jsonreal` instructions but raises `textreal` 0.72 percent.

Reopen: a byte-identical hosting that cuts at least 2 percent wall on `textreal.l3`, `jsonreal.l3` or `dll100.l3` with level-1 controls inside 1 percent, a hosting that folds the outlined emission and entropy callees into one feature body and cuts whole-cell instructions by at least 5 percent, or a host generation with multi-uop variable shifts in the scan body. The fast row reopens only with a feature-body form that removes the branch increase and layout loss.

Evidence: `docs/src/dev/negative/matchers.md` R153 lane 1. Artifacts: `/root/programs/fork/zstdx-targets/r153-wholefn/`.
