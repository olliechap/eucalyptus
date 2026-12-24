# VER-76, VER-77, RHI-48 ruling

Decision Maker (delegated), 2026-12-24. Diff, logs and pictures read, FLIP recomputed; no builds, tests or smokes run by the ruling.

1. **Retake `web_3d.png`, limits unchanged: accept with conditions.** The step is at #1138: its first parent scores 0.0070, #1138 0.0185. Both settled pictures miss the old golden (0.0171, 0.0194), so run noise does not explain it. The change was accepted, so there is nothing to fix. VER-49's rule gains this case: a ruled drawing change, with old and new FLIP recorded. LGT-56's and LGT-57's shares were not separated; say so.
   - No logged run passes against this golden on the final tree. Before merge, `xtask web-3d` passes twice there, figures recorded.

2. **Two pictures: accept for now.** The gap (0.0083) fails closed. The new golden is the right one: 6 of 9 pinned frame-40 shots land on it, and it is nearer the old. Conditions:
   - VER-76 records the 6 to 3 split.
   - VER-77 first runs the pinned fixture on `40b28e248`: nothing shows whether #1138 brought the split. If it did, it is a renderer bug.
   - Until VER-77 is done, a failure is never answered by a retake to the other picture or wider limits.

3. **Fixture and `frame_check_pending`: accept with one fix.** `Client::render` can return without drawing (renderer unsettled, no swapchain image). The fixture would still set `checked` and `held`, the check would stay pending, and it would never render again until the 420 s limit. Set both only if `renderer.frame()` advanced; otherwise try again next frame. VER-62 stays open for the native side.

4. **RHI-48: accept (protected path, approved here for the architect).** Each answer is kept, never polled again after it is ready, and errors still reach `settle_compiled`. The logs confirm 3 of 21 hung before, 0 of 42 after. The unit test covers `Answer`, not `poll_settling`; the browser runs cover that. Name those runs in the WP.

5. **Allow-list line:** "The 3D web smoke's golden (VER-49, retaken by VER-76), approved by delegated review (`reviews/ver76-ruling.md`); `xtask web-3d` compares its SwiftShader WebGPU shot against it by FLIP".

6. **Two pull requests.** RHI-48 first (code, test, its docs), then VER-76 with VER-77's filing, the golden, the allow-list line and this ruling. Each passes `xtask ci --affected --test-jobs 4` on its final tree.

The WPs stay at `review`. The owner may overrule the golden.
