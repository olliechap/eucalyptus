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

## Let players toggle or tap instead of holding

Mark each button action a player may hold another way with `.holdable()`
(`InputAction::button("aim").holdable()`): aim, sprint, crouch, "hold E to open". Leave it off
where holding is the feel of the game (a jump whose height follows the hold, fire, a dodge).
Nothing else changes in the game: it reads the same actions, and `Hold { secs }` triggers and
`held_secs` charges work under an assist.

| Need | Use |
|---|---|
| The player's default for every holdable action | The `input.access.hold_assist` row on the settings screen's Accessibility page: hold, press to toggle, or repeated presses; `input.access.repeat_press_secs` is how long a repeated-press hold lasts after each release |
| A choice per action on a controls page | `client.input.runtime.map.set_hold_assist(PLAYER, action, Some(HoldAssist::Toggle))` (`None` goes back to the default); `hold_assist(PLAYER, action)` reads what is in force. The choices are saved in the player's binding profile |
| Pausing drops a toggle | Nothing: opening a menu (`sample(true)`, or any context that consumes the action's controls) cancels a toggled action, and it stays off until the next press |
| Drop toggles on death, a cutscene or focus loss | `client.input.runtime.map.release_assists(PLAYER)`, from the game's own code or its `focus` hook; the actions read `Canceled` at the next sample |
| More time for taps, double taps and buffered presses | Nothing: `input.access.timing_leniency` (1 to 3) stretches `Tap`, `DoubleTap` and the input buffer's default window; a stretched tap never reaches a `Hold` on the same key |
| Whether an action is being held for the player | `map.assisted(PLAYER, action)`; frames sent to a server carry `InputFrameFlags::ACCESSIBILITY_TOGGLE` |

Slowing the game down is not an input setting: a single-player game that offers it sets its own
speed ([Slow motion and hit stop](time.md)). Swapping sticks, one-handed layouts (INPUT-21) and a second controller for a
helper (INPUT-22) are still to come.

## The mouse and clicks

| Need | Use |
|---|---|
| A mouse button as an action | `Control::MouseButton(MouseButton::Left)` (also `Right`, `Middle`), with any trigger above |
| The pointer in canvas pixels, through the canvas's scale and borders | `Client::cursor_canvas()`; `None` before the pointer moves over the window or when it is in the borders |
| The pointer in window pixels | `client.input.map().cursor(PLAYER)` |
| A canvas pixel as a world point | Add the camera's `origin_px` and divide by pixels per metre (top-down); `IsoProjection::screen_to_plane` (isometric) |
| Relative mouse look | `Client::capture_cursor(true)`, `Control::MouseDelta` |
| Showing "click to play" in a browser | `Client::mouse_look()`, below |

### Mouse look in a browser

A browser captures the mouse only as the player clicks or presses a key, lets it go on Esc, and may
refuse it altogether when the game sits inside another site's page. `Client::mouse_look()` says where
that stands, each frame:

| It says | Do |
|---|---|
| `MouseLook::Off` | Nothing: the game has not asked, such as in a menu |
| `MouseLook::Captured` | Nothing |
| `MouseLook::NeedsClick` | Show "click to play", and pause if the game is a solo one. The click itself captures the mouse |
| `MouseLook::Free` | Hide "click to play" and play on: the mouse stays visible and turns the view near the screen's edges. A small "the mouse can't be captured here" hint helps |

A free mouse turns the view through the same `Control::MouseDelta` and late latch, so the game's look
code, recordings and replays do not change. The player sets its speed with
`input.mouse.edge_look_speed` (0 turns it off). Every click still asks for the capture again. A page
that embeds the game lets it have the mouse with `allow="pointer-lock"` on its iframe, or
`sandbox="allow-pointer-lock"` where the frame is sandboxed.

Click-to-walk is `cursor_canvas` on a `Pressed` mouse action, then a path plan
([Movement](movement.md)). A click that lands on a menu belongs to the menu: while a menu screen
is open, sample with `menu_open = true` and the game's actions stay quiet ([UI](ui.md)).

## Rumble

A game keeps a `HapticCue` for each thing that rumbles and plays it with
`client.input.runtime.haptics.play_cue(PLAYER, cue, now_ns())`; `LowWarning` cues one as a value runs
low. The player's pads get it. A player on a phone's touch screen feels the same cue through the
phone's vibration, with nothing more to do (INPUT-23): the browsers on Android built on Chromium
have it, Safari and Firefox do not. A phone's motor is only on or off, so a weaker rumble is on for
less of the time; judge short, strong cues on a real phone. `input.haptics.vibration` scales both.

## Touch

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
