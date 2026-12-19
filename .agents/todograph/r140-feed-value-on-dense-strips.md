---
id: r140-feed-value-on-dense-strips
description: "Re-price the serial LDM feed against a dense MT strip: kept, it carries 3.4-12.6 percent bytes on dll opt rows for flat to faster wall"
status: done
priority: 2
type: task
tags: [perf, encode, mt, size]
created_at: 2026-12-12T16:45:36.632897338Z
updated_at: 2026-12-16T07:16:14.175575954Z
done_at: 2026-12-16T07:16:14.175575954Z
---
Current state: R152 re-priced the serial LDM feed against the dense MT strip on the pinned dll payloads (`bench/gen_big.sh pinned`: dll100 sha256 `ee6483c7b25dab5dd0515747d338d1f3d61d538405e05406e45c8933bbf2207b`, dll32 sha256 `21e5a1e3f9a45cdd3215700f5812c254a06e1575c1a51747074f283323408713`). The feed is not redundant and stays; no code is removed. Same-binary `set_ldm_feed_for_tests(false/true)` A/B with the dense strip in both arms: feed on/off frame bytes move 3.4 to 12.6 percent on the dll opt rows (dll100 l16-l19 w4 18,170,788 / 18,176,312 / 17,125,638 / 17,122,259 against 18,913,355 / 18,854,548 / 17,777,848 / 17,773,898; w8 18,281,963 / 18,266,736 / 17,140,703 / 17,136,957 against 19,970,723 / 19,122,946 / 17,944,168 / 17,940,319; dll32 l16-l19 4,202,792 / 4,182,280 / 3,927,358 / 3,926,501 against 4,808,307 / 4,332,284 / 4,066,005 / 4,065,099). Open matrix `enc-stream` cells never arm the feed (`resolve_opt_feed` returns Off when unpledged) and are byte-identical on/off; pledged streams match the bulk frames byte for byte and carry the same delta. textreal, jsonreal and the corpus five are byte-identical on/off; `ldm_head_parses`' 128-symbol alphabet bar rejects them. Locked same-binary position-balanced wall medians on/off: dll100 l17/l19 bulk and pledged 0.965 to 1.013, dll32 0.900 to 0.992, l16 0.886 to 0.932; controls open dll100 0.997, textreal 1.004, jsonreal 0.982. Recorded in docs/src/dev/perf/mt-stream.md `## The serial LDM feed's value under the dense strip (R152)`.

Next slice: none; close the item. The remaining opt-row wall premium belongs to the dense strip's fill descent volume (`r140-mt-strip-fill-descent-volume`), not the feed.
