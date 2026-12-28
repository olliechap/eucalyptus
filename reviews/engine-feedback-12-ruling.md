# Engine feedback 12 ruling: the faster card, held buttons, input in Wine, single dots and steady marks

Decision Maker (delegated), Claude Opus 5.6, 2026-12-28. Not the owner's. Made by reading the code; the tests and
measurements are the implementer's.

**1. RHI-59** stands at `review`. After the API asked for, software last and OpenGL last, a separate card goes before
built-in graphics. `--adapter` or `ClientDesc::adapter` names a card and goes before the API choice. A laptop uses more
battery for it, and a preset saved on the built-in chip stays. `done` needs a laptop with two cards.

**2. PLAT-52** stands at `review`. Capturing the mouse again presses the buttons still down. Focus coming back does not,
and a button that was down at that moment is left out until it is let go, however soon the game captures the mouse.
`done` needs real Windows. Linux has a unit test only.

**3. PLAT-53** stands at `review`. The client asks Windows for waiting input, without waiting, before each frame it asks
for. `done` needs a run in Proton and one on real Windows.

**4. POST-47** stands at `review`. Fewer single dots on uncovered ground is worth a mean FLIP about 3% worse in the scene
made for it. Bounds: 0.05% of pixels at half scale and 0.016% at 0.67. The feedback entry stays open until the game has
looked at its own picture.

**5. POST-48** stands at `review`. The engine gives steady marks in a texture of their own, made only while a feature
reads it. Ids and depth keep no steady version. Bounds, on a 96 by 64 picture:

| Test | Full size | Half size |
|---|---|---|
| Changes over 16 still frames | 8 | 16 |
| Pixels unlike the settled marks, 8 frames after a change | 4 | 36 |
| The same, after 64 frames | 2 | 4 |
| Of those, further than one pixel from an edge | 0 | 0 |

`done` needs its time on a real GPU, and a person to look at an outline on a still page.

**6. RHI-56 and RHI-51 stay `todo`.** Keeping the newer compiler's shaders needs new `unsafe` calls and hands a driver
code that nothing here can run. RHI-56 waits for RHI-54's run on real Windows and for RHI-51. **POST-46** stays `todo`:
nothing new was found.

**7. Protected edits.** `engine/crates/rendering/euc_rhi/src/device.rs` is approved for RHI-59's order and its comments.
`engine/ci/web-storage-targets.ron` is approved as `web-storage --update` writes it, for the `post.marks` pipeline, the
tests that compile it and the header. Any other pipeline added or removed needs a new ruling.
