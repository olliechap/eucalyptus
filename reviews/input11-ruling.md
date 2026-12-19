# INPUT-11 ruling: accessibility layer

Decision Maker for Ollie (delegated while he is away), 2026-12-18.

Read at origin/main b737a86d0: AGENTS.md; build README "Rules for every work package"; the input build spec (INPUT-11, INPUT-15, INPUT-18 to INPUT-20, "Where the code stands") and the input spec (Implementation status, scope, What to build items 7 and 15, Contexts and consumption, Triggers and timing, Recording and replay, Data formats, Testing, Task slicing step 12, Human review, Design decisions); `input.settings.ron`; `euc_input` (`trigger.rs`, `map.rs` `evaluate`, `context.rs`, `rebind.rs` `BindingProfile` and presets, `assemble.rs`, `frame.rs` flags, `record.rs`, `modifier.rs` `InputTuning`, `runtime.rs`); `euc_platform` `set_window_focused`; `euc_settings` (`menu.rs` `Page::of`, `player.rs`, the one-handed option test in `tests/settings.rs`); SET-07; anti-cheat's validators; PR #1110's branch (UI-12 ruling point 11, `ui.screen_reader`). The highest input WP number on main and on every origin/claude/* branch is INPUT-20, so follow-ups start at INPUT-21.

What exists today: `InputFrameFlags::ACCESSIBILITY_TOGGLE` (bit 4) is on the wire and nothing sets it. Four `input.access.*` rows are declared and none is live (`repeat_press_hold`, `timing_leniency`, `stick_swap`, `copilot`). `input.bindings.preset` has a `one_handed` option at phase 5, greyed. Presets are `BindingProfile` overrides keyed by action name, which only a game knows. Platform's focus loss pushes timestamped releases into the ring and nothing else; `euc_input` never sees focus. There is no `Combo` or `Chord` trigger yet.

## Split

1. **INPUT-11 is split.** One PR cannot carry the hold and timing assists, two kinds of control remap and device merging and still be reviewable. Each of these changes how a mapper sample is evaluated, and the evaluate change below already needs careful review. INPUT-11 keeps hold-to-toggle, repeated presses, timing leniency, the per-action choices in the binding profile, the rows it reads and the frame flag. It becomes size M. One-handed layouts and stick swap go to INPUT-21. Copilot is in the spec's item 15 but was never in INPUT-11's scope line; it goes to INPUT-22. Replacement text for all three is at the end.

## Decisions for INPUT-11

2. **Per action, not per binding.** The player chooses an assist for each action ("toggle aim", "toggle sprint"), as the spec's item 15 says. A game marks which actions it allows assists on: `InputAction::holdable()` (a const builder, field `holdable: bool`, false by default). Only a `Button` action that is holdable can take an assist. Every binding of the action shares one latch, so a toggle turned on with Shift can be turned off with L3. Actions that are not holdable (jump with variable height, fire, dodge) never change. That keeps game feel the game's decision, while the player picks the assist.

3. **Where it runs: before triggers, after consumption.** Split `ActionMap::evaluate` into passes, with no extra allocation per sample (reuse buffers in `PlayerRuntime`). Pass 1 works out the live bindings and their readings. Today's blocking and claim rules already depend only on contexts and controls, never on trigger outcomes. Pass 2 updates each assisted action's latch from the physical edges of its live bindings, in timestamp order. Only bindings whose trigger is `Down` or `Hold` feed the latch. Pass 3 steps the triggers as today, but an assisted action's `Down` and `Hold` bindings get the latch's virtual `Edges` (actuated, `pressed_ns`, `released_ns`) instead of the physical ones. `Pressed`, `Released`, `Tap`, `DoubleTap`, `Pulse` and `Repeat` always see physical edges. Because the latch feeds the triggers, `Hold { secs }` ("hold E to open") fires under an assist, a charge's `held_secs` grows while latched, and modifiers and consumption are unchanged. With no assist in force, evaluate must give exactly today's states: every existing test passes unchanged.

4. **`HoldAssist::Toggle`.** Each physical press (a rising edge with its timestamp) of a live feeding binding flips the latch. Off to on gives a virtual press at that time; on to off gives a virtual release at that time. Physical releases are ignored. Two presses in one sample give a press and a release in that sample, which today's tap-inside rule already handles.

5. **`HoldAssist::RepeatedPress`.** The latch goes on at the first physical press. It stays on while any live feeding binding is down. After the last release at time `r`, it stays on until `r + W`, where `W` is `input.access.repeat_press_secs`. A press at or before `r + W` keeps it on. If none comes, the virtual release is stamped exactly `r + W` and delivered at the first sample with `now_ns >= r + W`, so it falls at the same real time at any tick or sample rate. Holding the button still works.

6. **Clearing.** A latch clears with a virtual release at `now_ns`, and the action reads `Canceled` (today's context-change rule), in these cases:
   - no binding of the action is live this sample, because its contexts were popped or a consuming context is above them;
   - the context whose binding latched it no longer provides one of the action's live bindings;
   - the assist in force for the action changes;
   - `ActionMap::release_assists(player)` was called; it takes effect at the next sample.

   Focus loss clears nothing in `euc_input`. Platform's synthetic releases are releases, so a toggle stays on and a repeated-press hold ends `W` later. A game that pauses on focus loss pushes its menu context, which clears every latch by the first rule. A game that wants more calls `release_assists` from the client's `focus` hook, or on death or a cutscene. This keeps every clear either an event in the recording or map state the replayer sets up, like contexts.

7. **Timing leniency (`L` = `input.access.timing_leniency`, 1 to 3).** At step time, `Tap { max_secs }` becomes `max_secs × L` and `DoubleTap { window_secs }` becomes `window_secs × L`. When a lenient tap's window would reach a `Hold` on the same control key in the same context, it is capped below the shortest such `Hold.secs`, so tap-or-hold pairs never both fire. `consume_buffered`'s default window (the action's `buffer_secs`, else `input.buffer_secs_default`) is scaled by `L`; a window the game passes explicitly is not. `Hold.secs` is not scaled: shorter holds would break tap-or-hold pairs, and toggle and repeated presses already serve players who cannot hold. `Pulse`, `Repeat` and modifiers are unchanged. `Combo` and `Chord` take `L` on their windows when they are built (a note in the spec). Change the row's help to "Multiplies the time allowed for taps, double taps and buffered presses."

8. **Slow-down is not input's.** Game speed is simulation time, and it cannot apply in networked play. A single-player game that offers it does so through its own sim rate. Neither INPUT-11 nor a follow-up covers it; the guide says so in one line.

9. **Recording: raw input, then transformed frames.** The assists run on the client inside the mapper, before `InputFrameAssembler::observe`. So `InputFrame` carries the transformed buttons and edges, and `InputFrameRecorder` (`.mrec` frames, version 2) records what simulation consumed. Replaying it is bit-identical by construction. The raw recording (`.mrec` raw, version 3) keeps physical events only. Like bindings, presets and contexts, the assist settings are map configuration the replayer sets, and the same configuration gives the same `ActionMap::digest` on every sample. No `.mrec` version moves, `INPUT_FRAME_VERSION` stays 3, and the pinned schema hash does not move. The wire format is unchanged, so the spec's wire-format human review is not triggered.

10. **The frame flag.** `InputFrameAssembler` sets `ACCESSIBILITY_TOGGLE` on a frame if, at any sample observed since the previous frame, a net button action's value came from a latch (`ActionMap::assisted`). Change its doc comment to "A hold assist (toggle or repeated presses) held a net button during this frame." The constant keeps its name and bit.

11. **Netcode and anti-cheat.** The transform is client-side, before `InputFrame`. Servers, prediction and rollback see and re-simulate only its result, and no server code runs it. No assist ever adds a press edge the player did not make:
    - a toggle makes one edge per press;
    - repeated presses turn many presses into one hold, so they lower the edge rate;
    - leniency only changes how the player's own presses are classed.

    So an assist gives nothing a player holding the button could not do. Fire-rate and movement envelopes stay in simulation. No validator reads the flag, exempts it or reports it (the `BOT` precedent). A turbo, where a hold makes presses, is not an engine assist. A game that wants one binds its own `Pulse`, and its fire-rate limits still hold. Accessibility is not difficulty (SET-D6), so no session lock or mode rule may pin or forbid the `input.access.*` rows. ACHT gets no new WP.

12. **Settings** (`input.settings.ron`; section "Accessibility", scope Game, player Profile, phase 5, spec "What to build"):
    - Replace `input.access.repeat_press_hold` (not live, read by nothing) with `input.access.hold_assist`. It is a Choice: `off` "Hold", `toggle` "Press to toggle" and `repeated_press` "Repeated presses". Default `off`, name "Hold actions", help "How holdable actions are held: by holding, by pressing once to start and again to stop, or by pressing repeatedly." Live.
    - New `input.access.repeat_press_secs`: Float 0.2 to 2.0, default 0.5, unit "s", name "Repeated press window", help "How long a hold lasts after each press when holds use repeated presses." Live.
    - `input.access.timing_leniency`: help as in point 7. Live.

    `stick_swap` and `copilot` stay without `live`. Key constants go in `euc_input` with the checked doc-comment form (`` /// `input.access.hold_assist` (live): … ``). `InputTuning` gains `access: AccessTuning { hold_assist, repeat_press_secs, timing_leniency }`, which `from_settings` reads, ignoring out-of-range values as the other rows do. `InputRuntime::apply_cvars` already feeds `set_default_tuning`, so the rows are read for every player.

13. **How the settings rows reach players.** `euc_settings` needs no code. `Page::of` already puts `input.access.*` on the Accessibility page, `ENGINE_SETTINGS` already includes `input.settings.ron`, and live rows show on their own. INPUT-11 runs `euc_settings`'s tests and updates any that list the Accessibility page's rows from the full catalogue. The per-action choices are not rows. They live in the binding profile (point 14), and drawing them is SET-07's job: the PR adds to SET-07's scope "and a per-action hold assist choice for each holdable action (INPUT-11's `ActionMap::set_hold_assist`, kept in the binding profile)".

14. **Binding profile.** `BindingProfile` gains `#[serde(default)] accessibility: AccessibilityProfile { actions: Vec<ActionAssist { action: String, assist: HoldAssist }> }`. `BINDING_PROFILE_VERSION` becomes 2, and a version 1 document reads with no choices. `profile()` writes the player's choices sorted by action name. `apply_profile` applies them and returns an unknown or non-holdable action's name among the names it skipped. `HoldAssist` serialises as `off`, `toggle` and `repeated_press`.

15. **UI-12 (PR #1110).** Unrelated: no dependency in either direction and no ordering. `ui.screen_reader` is a Machine row read by the client window; screen-reader requests enter `UiFrameInput`, never `ActionMap` or `InputFrame`. That ruling's point 11 assigns copilot and one-handed layouts to INPUT-11. Under this split they stay in the input module (INPUT-21 and INPUT-22), so #1110 needs no change.

## INPUT-11 replacement text

**Scope.** Hold assists and timing leniency (`reviews/input11-ruling.md`). A holdable button action can be toggled or held by repeated presses, per action, with a player default. Tap, double-tap and buffer windows stretch by a leniency factor. Assisted frames carry `ACCESSIBILITY_TOGGLE`. One-handed layouts and stick swap are INPUT-21; copilot is INPUT-22. P5, M, depends on INPUT-08 (done), status todo.

**Change.** `euc_input`: new `src/access.rs` (`HoldAssist`, the latch, `AccessTuning`, the key constants); `map.rs` (evaluate in passes, the API); `action.rs` (`holdable`); `trigger.rs` (`Trigger::lenient(l, hold_cap)`); `rebind.rs` (profile); `modifier.rs` (`InputTuning.access`); `assemble.rs` (flag); `frame.rs` (doc comment). The struct literals of `InputAction` in `euc_gameplay/tests/framework.rs` gain `holdable: false`. `input.settings.ron`; the docs in point 17.

**API.**
```rust
pub enum HoldAssist { Off, Toggle, RepeatedPress }            // Default Off; serde snake_case
impl InputAction { pub const fn holdable(self) -> Self; }     // field `pub holdable: bool`
pub struct AccessTuning { pub hold_assist: HoldAssist, pub repeat_press_secs: f32, pub timing_leniency: f32 }
impl ActionMap {
    pub fn set_hold_assist(&mut self, player: PlayerSlot, action: ActionId, assist: Option<HoldAssist>) -> bool; // None: the player's default; false if unknown or not holdable
    pub fn hold_assist(&self, player: PlayerSlot, action: ActionId) -> HoldAssist;  // in force
    pub fn assisted(&self, player: PlayerSlot, action: ActionId) -> bool;           // value held by a latch now
    pub fn release_assists(&mut self, player: PlayerSlot);                          // clears at the next sample
}
pub struct AccessibilityProfile { pub actions: Vec<ActionAssist> }
pub struct ActionAssist { pub action: String, pub assist: HoldAssist }
pub const HOLD_ASSIST_KEY: &str; pub const REPEAT_PRESS_SECS_KEY: &str; pub const TIMING_LENIENCY_KEY: &str;
```

**Tests.**
- `access.rs` units:
  - `toggle_latches_on_one_press_and_clears_on_the_next`
  - `repeated_presses_hold_until_the_window_after_the_last_release`
  - `the_repeated_press_release_is_stamped_at_release_plus_window`
  - `leniency_scales_tap_double_tap_and_buffer_windows`
  - `a_lenient_tap_never_reaches_a_hold_on_the_same_control`
- `tests/access.rs`:
  - `assists_fire_at_the_same_real_time_at_any_rate` (toggle, repeated presses and `Hold { secs: 0.4 }` under repeated presses, sampled at 30, 60 and 128 Hz)
  - `two_bindings_share_one_toggle`
  - `only_holdable_button_actions_take_an_assist`
  - `a_consuming_context_cancels_a_toggle`
  - `focus_loss_releases_do_not_clear_a_toggle`
  - `release_assists_clears_at_the_next_sample`
  - `a_charge_grows_under_a_toggle`
  - `assisted_frames_carry_the_accessibility_flag` (and unassisted frames do not; codec round trip)
  - `raw_replay_with_assists_is_bit_identical` (digest equal every sample over two replays)
  - `frame_recording_of_assisted_play_replays_exactly` (encode, decode, `diff` is none)
- `rebind.rs`: `binding_profile_round_trips_hold_assists` (RON and JSON; a version 1 document reads; an unknown action is skipped).
- `modifier.rs`: `access_rows_read_from_settings`.

The existing mapper, replay and `schema_hash_is_pinned` tests pass unchanged.

**Done when.**
- `cargo test -p euc_input -p euc_gameplay -p euc_settings`
- clippy, native and wasm32
- `cargo run -p xtask -- check-settings` and `check-server`
- `cargo run -p xtask -- ci`

No new crate.

**Review.**
- With no assist in force, the states match today's bit for bit.
- No assist adds an edge.
- Nothing runs on a server.
- The evaluate passes allocate no more per sample than today.

**Still open** (carried at review, not a condition of review). Person check: toggle and repeated presses on a pad and a keyboard (aim, sprint, a 1 s hold), and the defaults of the two new rows.

## Docs in the same PR

16. **Spec and progress.** Input spec Implementation status: a "Done (hold and timing assists, INPUT-11)" paragraph, with "Still to do" naming INPUT-21 and INPUT-22. Add a design decision row: "INPUT-D9: Hold assists and leniency run in the client's mapper before `InputFrame`; frames carry the result and `ACCESSIBILITY_TOGGLE`; servers never run them. Rejected: a server-side transform (the server would need the player's settings, and replays would need two inputs)." The build spec's "Where the code stands" and Missing line, and `progress.md`'s input row.

17. **Guide and the other docs.**
    - `docs/guide/input.md` gains "Let players toggle or tap instead of holding": `holdable()`, the rows, `set_hold_assist` for a controls page, pausing clears toggles, `release_assists`, and slow-down being the game's.
    - The make-a-game skill's input step names `holdable()` if it lists action declarations.
    - SET-07's scope gets the line in point 13.
    - Do not mark any Open section Decided. The implementer sets INPUT-11 to `review`, no further; a person marks it done.

## Follow-ups (file in the same PR, after INPUT-20)

18. **INPUT-21 Control remaps: stick swap and one-handed layouts** (P5, M, depends on INPUT-11 and INPUT-08, todo).
    - *Scope.* `ControlRemap`, as data (RON) naming only controls, never actions: control pairs, plus an optional layer of pairs that applies while a shift control is held. A shift tapped alone (released within 0.25 s with nothing else pressed) passes through as its own press and release. It is applied when `PlayerControls` reads a binding's control, per player (`ActionMap::set_control_remap(player, Option<ControlRemap>)`).
    - *Built-in, generic engine data.* `ControlRemap::stick_swap()` swaps the sticks, their axes and L3/R3; each player's dead zone stays with the physical stick. `ControlRemap::one_handed(Hand::Left)` uses the left shoulder as the shift, and under it the left stick reads as the right, the d-pad as the face buttons, LT as RT, L3 as R3 and LB as RB. `Hand::Right` mirrors that.
    - *Glyphs.* `InputGlyphs` shows the physical control that reaches the bound one.
    - *Settings.* `input.access.stick_swap` becomes live. New `input.access.one_handed` (Choice off, left or right; live). The `one_handed` option leaves `input.bindings.preset`, because a preset names actions and only a game can ship one; a game's own one-handed binding presets are registered under its own names. Update the option test in `euc_settings/tests/settings.rs`.
    - *Recording.* Raw recordings and frames work as in point 9.
    - *Tests.* `stick_swap_moves_and_looks_with_the_other_stick`, `the_one_handed_layer_applies_only_while_shift_is_held`, `a_lone_shift_tap_is_its_own_press`, `glyphs_follow_the_remap`.

19. **INPUT-22 Copilot: two devices, one player** (P5, M, depends on INPUT-11, todo).
    - *Scope.* `DeviceManager::set_copilot(player, Option<DeviceId>)` routes a second device's events to the player. A button is down while either device holds it; each stick or axis takes the larger magnitude, as claims across bindings already do. Haptics play on both pads. The last device kind follows the most recent input.
    - *Settings.* `input.access.copilot` becomes live. It must not clash with INPUT-12's split-screen join-on-press: a copilot device is never offered a new slot.
    - *Recording.* As in point 9.
    - *Tests.* `copilot_merges_buttons_and_the_larger_stick`, `a_copilot_device_does_not_join_as_a_player`, `haptics_reach_both_pads`.

20. **Must-nots.**
    - Do not mark any Open section Decided.
    - Status goes no further than review.
    - Add no new crate; none is needed, so there is no licence check.
    - Put no game action names in engine presets.
    - No assist may make a press the player did not make.
