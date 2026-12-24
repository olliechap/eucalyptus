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

6. **Two pull requests.** (Amended below.) RHI-48 first (code, test, its docs), then VER-76 with VER-77's filing, the golden, the allow-list line and this ruling. Each passes `xtask ci --affected --test-jobs 4` on its final tree.

The WPs stay at `review`. The owner may overrule the golden.

## Addendum, 2026-12-24 (Decision Maker, delegated; read-only)

1. **`Answer.future` as `host-only` in `engine/ci/code-pins/allow.ron`: accept, edit approved.** Its only non-test user is `Settling`, with wgpu's own error-scope futures; the class and `pending_max` do not change. Condition: `Answer`'s doc comment says it holds only the RHI's own wgpu futures and that any other use re-judges the row.
2. **A gate whose last steps ran from a cut pipeline: reject.** `engine/ci/` is part of the check itself, so the change needs every crate's tests. Run `ci --affected --test-jobs 4` once on the final commit. Point 6 is amended: the two pull requests may be one, with separate commits, gated once.
3. **MCP-44 and MCP-45 in the same pull request: accept with conditions,** as their own commit. MCP-44 is no breach of the rule on limits: the budget cuts the step short and is not what those tests judge. Its 2,400-tick steps assert `truncated == false`. MCP-45 keeps the reason of a refusal or a crash when a signal has come too, and its wait for the gateway sees the signal.

After the addendum, main brought its own MCP-44 (the batch 4 ruling's point 6) with the same fix for the same tests. Main's version is kept; this branch adds only the proof of the cause and the budget of one unit test.

## VER-77 and the golden, 2026-12-24 (Decision Maker, delegated; read-only, FLIP recomputed)

1. **Cause and fixture: accept.** `Client::draw` warms the off-screen view, not the window's: 33 such frames left 7 of window history at frame 40. Turning RHI-46 and REND-61 off restored the first picture (0.0013), and two runs with different pacing are byte-identical. No game bug is hidden: a game's window starts like a camera cut, and the fixture uses the camera-cut calls. The old second picture's cause is inferred; VER-77 says so. The run on `40b28e248` is waived.
2. **Golden: accept, limits unchanged.** FLIP against VER-49's is 0.0179, against the first approval 0.0081. This is no retake to the other picture: the fixture changed, with its cause shown.
3. **Before merge: accept with conditions.** VER-77 keeps its five-run test: three more runs on the final tree, all within mean 0.003 of each other; if one is not, stop, no retake. The page logs the reset frame. The spec's "holds renderer frame 40" is fixed. Then the full `ci --affected --test-jobs 4` on the final commit.
