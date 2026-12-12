# Input

All input goes through `euc_input` actions. Never read keys, mouse buttons or browser events
yourself: actions give you rebinding, pads, replays (`--record`, `--replay`) and the settings
screen's binding page for free.

## Actions and contexts

Declare each action once (`InputAction::button`, `axis1d`, `axis2d`), bind controls to it in an
`InputContext` with a priority, and hand both to the client in `ClientDesc::input`
(`euc_client::InputDesc`). Each frame call `client.input.sample(menu_open)`, then read
`client.input.map()`: `pressed`, `triggered`, `state`, `axis1d`, `axis2d`, always with
`euc_client::PLAYER` for a one-player game. Contexts can also be RON (`ContextDef`).

| Need | Use |
|---|---|
| WASD, arrows, a D-pad as one 2D value | `Control::Composite2D`; a stick is `Control::PadStick(Side::Left)` with `Modifier::PlayerStick` (the player's dead zone) |
| Fire once on press, or on release | `Trigger::Pressed`, `Trigger::Released` |
| Held | `Trigger::Down` |
| Hold to fire after a time, tap, double tap | `Trigger::Hold { secs }`, `Tap { max_secs }`, `DoubleTap { window_secs }` |
| Repeat while held (a menu cursor, auto-fire) | `Trigger::Repeat { delay_secs, interval_secs }`, `Trigger::Pulse { interval_secs }` |
| How long a button has been held (charge a throw) | `ActionMap::state(..).held_secs` |
| Quit | `euc_client::QUIT` |

Input's y axis points up. A top-down map's y usually points down: negate it, as the starter does.

## The mouse and clicks

| Need | Use |
|---|---|
| A mouse button as an action | `Control::MouseButton(MouseButton::Left)` (also `Right`, `Middle`), with any trigger above |
| The pointer in canvas pixels, through the canvas's scale and borders | `Client::cursor_canvas()`; `None` before the pointer moves over the window or when it is in the borders |
| The pointer in window pixels | `client.input.map().cursor(PLAYER)` |
| A canvas pixel as a world point | Add the camera's `origin_px` and divide by pixels per metre (top-down); `IsoProjection::screen_to_plane` (isometric) |
| Relative mouse look | `Client::capture_cursor(true)`, `Control::MouseDelta` |

Click-to-walk is `cursor_canvas` on a `Pressed` mouse action, then a path plan
([Movement](movement.md)). A click that lands on a menu belongs to the menu: while a menu screen
is open, sample with `menu_open = true` and the game's actions stay quiet ([UI](ui.md)).

## Touch

Touch is planned for P4w and not built yet. Check each work package's status at your pin
(`docs/game-engine/build/`) before writing a touch layer of your own:

- PLAT-37: the first finger moves the cursor and presses the primary button, so
  `cursor_canvas`, `euc_ui`'s pointer and click-to-walk work with touch and no game code.
- INPUT-19 (filed in round 2, PR #1045): touch controls for phones: a floating stick, on-screen
  buttons with hold and drag-to-aim, and a "turn your phone" prompt.
- PLAT-38 (filed in round 2, PR #1045): no context menu or long-press menu over the canvas, and a
  "page hidden" hook that pauses sound and the clock.

If you must write your own meanwhile, keep it in one module (or one page script) behind the
same actions, so it can be swapped for the engine's when it lands, and say so in your feedback.
