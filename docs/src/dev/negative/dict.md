# Falsified directions: dictionary trainer

The fixture is a systemd pool of 140 files from 512 B to 4 KiB, seeded splits into 86 train and 54 holdout files, 16 KiB dictionaries, and a referee summing per-file zstdx frames over the holdout. The CLI column means `zstd --train` v1.5.7 defaults: fastCover with steps=4, split 0.75, f=20 and d=8.

## K selection

### Scoring the k sweep elsewhere

Scoring the k sweep at level 3, 5, 9 or 12, or on the finalized dict instead of raw content, was falsified. C's optimizer scores `ZDICT_finalizeDictionary` output at level 3, yet the argmin-k was identical at every level and both forms across all 3 seeds. The internal 22-file metric's k ranking is level- and form-invariant; the candidate grid is what matters. Do not retry metric variants to move the pick.

### Compact k ladder

A compact 9-value k ladder from 200 to 2000 with 4 near-neighbors in 400-800 read raw regret against the dense-grid oracle of +854/+124/+643 B per seed, against the CLI's 5-value ladder of 50/537/1024/1511/2000 at +0/+124/+224. This is the winner's curse: an argmin over more and closer candidates chases the internal metric's noise harder. A coarse, well-separated ladder picks better despite seeing fewer options.

### Bucket hash as the frequency key

libzstd's f=20 bucket hash as frequency-table key gave content 73-154 B better on 2 of 3 seeds at matched k, because collisions act as approximate-match regularization, but the metric's picks got worse: +1954 B net over 3 seeds against exact hashing at the CLI ladder. Collision regularization and pick quality are separable. Revisit a bucket-keyed table with an exact-keyed metric, or a smoothed exact key, if the pick lottery is ever tamed.

## Table construction and statistics

### C's construction over our histograms

Splicing libzstd's `HUF_buildCTable_wksp`, `FSE_normalizeCount` and `FSE_writeNCount` over our dumped counts gave +22 to +94 B per referee cell worse than our in-tree normalize and serialize on the same histograms. The finalize gap was never construction, since ours is ahead at equal histograms; it was the stats-parse histograms, closed by the stats level and sample-set change in [encoding](../perf/encoding.md).

### Stats-parse level 3

C's `ZSTD_CLEVEL_DEFAULT` pin was tried as stats-parse level 3. Our level-3 row is the worst stats source on every seed: its dfast parse is about 30% denser than libzstd's (25.3 against 19.4 sequences per sample) and its tables cost +140-190 B per seed set against the level 4-12 plateau. C's default encodes libzstd's parse shape, not ours. The stats level is engine-relative; level 4 landed and the 4-12 plateau is flat within about 40 B.

### Stats from the training share only

Taking stats from the scoring split's training share only, mirroring C's `nbFinalizeSamples`, was 8-142 B worse per cell at every stats level than using every input sample. The 75/25 split exists to score the k sweep, and every sample is valid distribution evidence. The narrower set is less data.

### Constant K and sample shaping

`K_DEFAULT` at 1024 plus per-sample input shaping gave byte-identical stats on this fixture because dict content dominates the shape clamp; the C-shaped average-sample form was kept as the principled variant. Shape effects reappear only when sample sizes vary by orders of magnitude, not at 0.5 to 4 KiB.

## Allocation and layout

### Alloc-churn layout tax on dict paths

The trainer `train_formatted` on 1024 x 8 KiB json samples (8 MiB body, 2.1M-key k-mer table, 64 KiB dict, about 2.07 s per call) read 2.089 s solo against 2.065 s after encoder churn (-1.1%, inside noise), and 4 sequential in-process calls were flat. Pooled dict decode read 860/862/862 MiB/s solo/encoder-churn/train-churn; one-shot dict decode 411/410/402 MiB/s (worst -2.2%, inside band); one-shot dict encode 0.81/0.78/0.79 s per 512 KiB batch (churned runs 3-4% faster). There is no tax: the trainer's large allocations live one call, and both one-shot dict APIs reallocate per call (`EncDictionary::parse` per `compress_with`, a fresh `FrameDecoder` per `decompress_with`), so the frozen-layout mechanism cannot attach. The pooled decoder's hot set is cache-scale. Dict paths need no hugepage wiring.

## Chain walk width

### Disarming the x8 walk with the width

Disarming x8 chain walk with width at 32 MiB dict-ST over a 110 KiB formatted dict moved json -9 from 4,589,941 to 4,697,443 (+2.3%) and text -9 from 59,827 to 61,797 (+3.3%). Depth converts once width is stock; its only wall win was json -9 dict-ST at 86 against 13 MiB/s. Dilution was width 4 and min_match 4 alone. Deep walk is ratio-positive at every dict span, and its cost sits in the ST dict cell's documented 13-17 MiB/s class with dict-MT4 as the speed path at 117 MiB/s (x9.0).

### Width 4 armed at every span

Keeping width 4 armed at every span was the landed form's residual: text -9 dict-ST read 59,827 against the armed build's 59,082 (+1.3%, still -0.4% against libzstd). Width 4 pays on text's 4-byte word vocabulary at any span while json needs it off above 256 KiB (-14 to -16%). A payload-shape key gating width 4 on a word-tiled head would spend a head screen on a non-hot path for one cell; recorded and not taken.

## Match-table attach outside fast/dfast

### Chain dual-state attach exact but slower than its copy

A scratch patch (`/root/programs/fork/zstdx-targets/r155-j/chain-attach-refused.patch`) kept H15/C15 dictionary heads and links read-only in the seed image's `Arc`, searched payload heads and links beside them, and reproduced single-tree slot aliasing exactly (payload link at absolute position shadows the same C15 slot; generation bias +1 because link cells store arbitrary heads including zero). The dual-state test and 20-cell spot check matched bytes at levels 4-8, but pinned-core 16 cross-binary A/B on 4 KiB json over the 110 KiB dict read L4 130.3 to 141.3 us (+8.8%), L5 121.4 to 134.8 (+11.1%), L6 168.8 to 191.2 (+13.3%), L7 168.4 to 190.4 (+12.9%), L8 623.5 to 691.1 (+11.2%). A branchless both-loads variant regressed +21 to +25% from touching the second 128 KiB table every probe. `perf record` puts the 256 KiB memmove at 3.3% of cycles at L4 and 0.8% at L8, so the copy ceiling cannot cover the dual lookup; the chain walk is a serial latency chain and the extra working set taxes every hop.

### Tree and row tables

`perf record` puts base copies at 18.1% of cycles at L9 (the 1 MiB cached DUBT fill, ~17 us inside the 92.8 us call), 2.4% at L13 and 3.6% at L19 of the 630 to 670 us opt calls (the earlier 1-2% estimate was low). A tree attach cannot take the chain's dual-table form: DUBT and opt searches traverse a mutable binary tree in candidate order; payload insertion rewrites shared child links and ring slots, and a frozen dictionary overlay cannot preserve order without replaying mutations. A rollback log would record every fill/sort child update in the hot descent. The row family has the same obstruction over per-row cycling heads. Both stay on the copied image; reopen with a candidate-order-preserving merge proof or a bounded mutation-log rollback whose write cost stays below the copy share (the L9 18% is the only copy-bound tree cell), or if a chain call's copy share rises past its dual-probe tax (smaller payload or shallower parse row). Fast and dfast keep their payload bars (8 KiB fast, 32 KiB dfast): their dual probe pays one stale-slot dictionary read per payload probe, regressing +2 to +4% on fast at 16 KiB and ~+7% on 64 KiB dfast text.

### Bounded mutation journal for tree restore

Lane L measured mutations on the 4 KiB json level 9 call over the 110 KiB formatted dictionary: 35,136 stores into the 1 MiB cached DUBT fill (131,072 `dubt_table` plus 131,072 `dubt_bt` entries across 3,276 fill positions at three stores each), 2,781 batch-sort descents, 814 searches, plus head and null links. `perf record` puts `__memmove_avx512_unaligned_erms` at 19.9 percent of cycles. Journaling every store needs the overwritten value and cell address, so 35,136 mutations write 280 KiB of journal and replay 35,136 random rollback stores while the hot descent pays a journal store per write. That does not sit below the 17 us copy share; opt and chain rows have lower copy ceilings (2.4-3.6% and 0.8-3.3%). Tree and row restore stays copied. Reopen only if a payload's mutation count falls well below the image cell count or the hot descent's per-mutation write path approaches zero cost.

## Reach probe on dictionary MT

### Arming the reach probe

Arming the reach probe on dictionary MT frames is falsified by construction. SHRINK's verdict is W12 at 4 KiB while dict history sits at distances up to dict_len (110 KiB standard), so every dict-distance match turns illegal frame-wide. The dict's seed, declared through dictID and paid in job zero's reset, is dead weight under the only non-Keep outcome. A faithful probe would also need both sides dict-seeded, because the keep donation rides borrowed-window pooled states that cannot host a dict prefix. Dictionary frames keep forced Keep on every MT path, ST dict entries never probe, and capture classes arm without it ([mt-stream](../perf/mt-stream.md)).
