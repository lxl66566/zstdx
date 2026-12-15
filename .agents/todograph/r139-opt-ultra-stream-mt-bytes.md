---
id: r139-opt-ultra-stream-mt-bytes
description: "R139: opt/ultra stream-MT emit 1.68-3.22% more bytes at a four-job 8 MiB grid, the largest byte deficits"
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream, size]
created_at: 2026-12-11T16:41:28.553487546Z
updated_at: 2026-12-12T16:55:09.514646181Z
done_at: 2026-12-12T16:55:09.514646181Z
---
Current state: landed. The deficit was two row-level parse choices paid once per MT job, not the job geometry. First, the strip fill admitted one position in four (R91's `STRIP_ADMIT_STRIDE` wall lever), so every MT job body parsed against a strip tree four times sparser than the frame-continuous parse's dense inserts; the fill now admits every position. Second, the non-ultra opt rows started each job's prices from the baseline tables, the near-offset/ll0 basin the ultra rows seed away from; a job that adopted a strip now seeds on both weight models. The five target cells read jsonreal.opt mt8 2,841,222 to 2,802,742 (+3.22 to +1.82 percent against libzstd), jsonreal.opt mt4 2,803,165 to 2,779,681 (+1.84 to +0.99), textreal.opt mt8 9,601,091 to 9,453,783 (+2.76 to +1.19), textreal.opt mt4 9,500,246 to 9,432,527 (+1.68 to +0.96) and textreal.ultra mt8 9,319,545 to 9,115,421 (+2.27 to +0.03). The schedule term against our own single-threaded frame falls 75 to 98 percent. The wall price is 25 to 30 percent of the unpledged deep stream cells, 7 to 24 on the corpus opt cells and nothing on bulk-mt. Moved set: every opt-family stream-MT cell, -1.87 to +0.028 percent, single-threaded frames byte-identical; the 120-cell geo-mean stays +4.03. Recorded in docs/src/dev/perf/mt-stream.md, the partial-span dials in docs/src/dev/negative/mt-stream.md.

Next slice: the remaining 44,059 B (jsonreal.opt w8) and 43,394 (textreal.opt w8) sit in each job's first 4 MiB band and survive both mechanisms; see opt-row-job-head-residue. The serial LDM feed's own value under a dense strip is re-priced by r140-feed-value-on-dense-strips.
