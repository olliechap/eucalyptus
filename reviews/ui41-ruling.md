# UI-41, UI-42 and UI-43 ruling: floating numbers, keyframe animations, counters and reels

Decision Maker (delegated), 2026-12-23.

Read: the three WPs as filed, the ui-runtime spec and settings file, `euc_ui_core` and `euc_ui`, and
`Client::update_ui`. Build all three, with the corrections below. UI-44 (template parts, `ForEach`,
`If`) stays an outline, so the feedback entry on interface sequences is closed only in part.

1. **UI-41, merging.** Approved. A hit joins a live number of the same target and look group; the
   higher index in `looks` wins, so a critical keeps its look. The rise goes on from where it was
   and is capped. The guide tells games to pass a steady point on the target, and to use `follow`.
   The sum is kept unrounded; an amount that is not finite is ignored; a look out of range, or an
   empty list, uses the default. A message need not use `n`.
2. **UI-41, the pool.** "Oldest" is the number longest since its last hit. `set_max` drops the
   oldest when lowered, and storage grows only when the cap rises. `ui.numbers.max` (0 to 256, 64)
   is approved. `occluded` anchors at the point before the rise, works only on
   `ScreenLayer::World`, and does nothing on WebGL2; both are documented.
3. **UI-42, keyframes.** Shorthand words in any order, `linear` by default, `none` clears; `var()`
   works; `extend` merges keyframes and the later wins; `animation` is not inherited. A hidden
   element's animations stop with no report and start again when it shows. An end is reported for a
   disabled element, not for a removed one.
4. **Reduced motion.** Approved: movement is left out, colour and opacity keep their time so a
   sequence still ends, infinite animations do not play. The guide says an element's own style must
   be its resting place.
5. **`Client::update_ui` advances the tree.** Approved, on the frame's real time, unless the game
   called `advance` since the last update; `advance(0.0)` counts. This is a behaviour change:
   transitions now move in games that never called `advance`. A tree driven by `UiTree::update`
   directly still needs the call.
6. **UI-43.** `spin`, so the same item can win twice. A counter's box is measured with its widest
   digit and kept through a count; `jump` reports nothing. New items during a spin land it at once
   when `stop` is still an item. A screen reader reads a reel only once it stops, and a counter's
   end value. The game picks the winner; the engine draws no lots.
7. **Enums.** `UiAction` and `HudData` become `#[non_exhaustive]`, so the next variant breaks no
   game.
8. **`opacity` fades everything under an element** (part of UI-42). Approved: a banner that fades
   must take its text with it. Descendants' draw commands are multiplied by their ancestors'
   opacity in `emit`; layout, hit testing, focus and `UiTree::style` are unchanged. This is a
   behaviour change for a game that set `opacity` on a parent. It is not CSS group opacity: where
   children overlap, the lower one shows through. A `Material` quad fades only when its graph uses
   vertex alpha. Drawing a faded group off screen is a separate WP, only if a game needs it.

Not checked in this ruling: any game's repository, the studio, GPU cost, and what WebGL2 draws.

## Pictures

Same day, after looking at each: `counter.png`, `floating_numbers.png` and `reel.png` are approved.
The first `floating_numbers.png` was sent back: the theme's 3 px shadow blur was cut off square
round each glyph, so it is now 2 px. The reel's middle mark became two short ticks, so it does not
cross out the item it stops on. Not looked at: a vertical reel, a landed reel, other GPUs, WebGL2.

## Code pin rows

`engine/ci/code-pins/allow.ron` (protected) gains three `call-only` rows, each approved after reading
the function and its callers: `PopDesc::with_settings`, `NumberPops::show` and `anim.rs`'s `follow`
call their closure during the call and keep nothing of it.
