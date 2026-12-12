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

_Round 2: built on `main` at `e7c870d`, at `review` (a person has not marked it done yet)._

| Need | Use |
|---|---|
| Taps and drags on a phone working as the mouse | Nothing: the first finger moves the cursor and presses the left button, so `cursor_canvas`, `euc_ui`'s pointer and click to walk work with touch. `client.input.pointer_kind()` says whether a mouse or a finger moved it last |
| Every finger, with ids | `RawInputKind::Touch { id, phase, x, y, primary }` in the raw events |
| On-screen controls: a floating stick, buttons, hold to charge, drag to aim | A `TouchLayout` given to `client.input.set_touch_layout`, bound as `Control::TouchStick(id)`, `TouchButton(id)` and `TouchAim(id)` like any other control |
| A stick and N buttons laid out for two thumbs | `euc_ui::thumb_layout(&ThumbLayout { buttons, scale, .. }, w, h)`; pass it to `set_touch_layout` again on resize |
| Drawing those controls | `euc_ui::TouchUi::new(ui, looks)` once, then `update(ui, &client.input.touch_view(), w, h)` each frame; `TouchButtonLook::aiming` for a drag-to-aim button. `TouchUi::new` adds its English strings only when the tree has no string tables; a game with its own calls `euc_ui::add_touch_strings` |
| Facing kept after the stick is let go | `TouchStickView::facing` in `touch_view()` |
| Labels that change with a mode (build mode, say) | `TouchUi::set_buttons(ui, looks)` relabels in place; no new screen (UI-24) |
| A button shown only in some states | `client.input.set_touch_button_hidden(TouchButtonId(i), true)`: it takes no fingers and is not drawn (INPUT-20) |
| Tap to walk as well as the stick | Bind `Control::TouchTap(TouchStickId(0))` with `Trigger::Pressed`: a quick touch on the stick that never pushed it (`input.touch_tap_secs`, 0.25 s); `touch_view().sticks[0].tap` is where (INPUT-20) |
| Thicker or thinner rings | `TouchOverlay { stroke-width: 3; }` in a style sheet (UI-26) |
| Touch controls in a 2D game without linking the UI | `euc_client::TouchCanvas::new(&canvas, looks)` once, then `paint(&mut frame, &client.input.touch_view(), client.size(), client.ui_scale())` after the game's quads; it draws the turn prompt too (KERN-48) |
| Asking the player to turn the phone | `TouchUi` shows a "turn your phone" prompt while the window is upright and touch is in use (`landscape`, on by default; `force_prompt` asks with no touch too); by hand, `euc_input::turn_to_landscape(width, height)` with `Client::size()` |
| No long-press menu, zoom or pull to refresh | Nothing: the page `xtask web` writes blocks them, and the client cancels the menu over the canvas |

Because the touch controls are bindings, rebinding, replays and the settings screen keep working,
and the game reads the same actions on a phone as on a keyboard. Give every `match` on
`Control` or `RawInputKind` a `_` arm: touch arrived as new variants.
