---
id: r147-ramp2-scan-waste
description: "The post-ramp scan waste is inherent: the emit-selected position is already faulted and the block tail is flat"
status: done
priority: 2
type: decision
created_at: 2026-12-14T17:57:08.745314389Z
updated_at: 2026-12-14T19:08:02.110591792Z
done_at: 2026-12-14T19:08:02.110591792Z
---
R147 ramp2 measured the two follow-ups the post-ramp landing left. The ramp fault's waste (2.6-7.7 percent of steps) is the store-gate pass on a grown ramp; the emit path already faults its own selected position with the pre-emit `start + ml` pair, and the new `emit_ext` census term puts the residual at 0.3-1.3 percent of emissions on prose and 7.1-7.7 on the jsonreal cells, so a third pair on every emit is dominated. The block tail is 0.1-0.2 percent of steps within 256 B of the segment end and its store-gate pass rate equals the body's (17.1-44.8 against 17.4-45.8), so a boundary suppression removes miss-path pairs on an unmeasurable population. The boundary rule itself cannot prefetch the next block's first row: those bytes are not in the window while the tail is scanned. Reopen only on a gate-outcome predictor readable at the loop top, which is the dependence that makes the scan serial.