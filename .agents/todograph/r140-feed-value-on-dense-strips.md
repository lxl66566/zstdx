---
id: r140-feed-value-on-dense-strips
description: "Re-price the serial LDM feed against a dense MT strip: the tiling fixture's 10 percent margin is gone"
status: open
priority: 2
type: task
tags: [perf, encode, mt, size]
created_at: 2026-12-12T16:45:36.632897338Z
updated_at: 2026-12-12T16:55:17.66822171Z
---
Current state: the R140 dense strip indexes the far class that the serial LDM feed (R92) publishes, so the feed's own fixture loses its bar. opt_serial_ldm_feed_carries_far_repeats required the feed to beat the stock jobs by 10 percent; the fixture now reads feed 5,063,404 B against stock 5,063,591 (187 B), and the test asserted the weaker direction with that record. The armed dll cells keep their bytes under the dense strip (dll100.ultra bulk-mt8 16,704,483 to 16,648,204 B, stream-mt8 19,371,298 to 19,296,191), so the feed's arming is not harmful there, but its marginal value was never re-measured with a dense strip.

Next slice: run set_ldm_feed_for_tests(false/true) as a same-binary A/B on the dll-class heads at bulk-mt4/8 and stream-mt4/8 and price the feed's frame bytes and wall under the dense strip; if the feed is redundant, its machinery (the serial pass, the gate replay, the per-job span copy) is dead weight on every far-armed cell.