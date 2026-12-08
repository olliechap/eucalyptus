# Retro-review: PLAT-25 (opencode commit 4f0a6188b)

Reviewer: senior reviewer for the Decision Maker, 2026-12-08. Verdict and edits:
`reviews/done-sweep/opencode-ruling.md` row 2.

## Scope

- **Commit.** 4f0a6188b "PLAT-25 Gamepads in a browser". It was a direct commit to main
  ("Harness: opencode") with no PR and no review at merge. It is listed in
  `reviews/direct-commits.ron` (entry at :71 to :76, `review: None`).
- **Files.**
  - `euc_platform/src/pad_web_map.rs` (new, 492 lines)
  - `euc_platform/src/pad_web.rs` (new, 201 lines)
  - `euc_platform/src/input.rs` (+122)
  - `euc_platform/src/lib.rs` (+6)
  - `euc_platform/Cargo.toml` (web-sys features only)
  - `euc_client/src/client.rs` (+7)
  - the platform build spec, the platform module spec and `progress.md`
- **Read at.** origin/main 6964c53d. `pad_web.rs` and `pad_web_map.rs` are unchanged since the
  commit.
- **Base ci.** The full ci at 356e91b5 ("ci ok", no skips).
- **Spec.** `platform.md`:1350. Done when: `cargo test -p euc_platform`; `cargo clippy -p
  euc_platform --all-targets -- -D warnings`; `cargo clippy -p euc_platform --target
  wasm32-unknown-unknown -- -D warnings`; `cargo clippy -p euc_client --no-default-features
  --target wasm32-unknown-unknown -- -D warnings`; `cargo run -p xtask -- ci`.

## Done-when

| Item | Evidence | Met |
|---|---|---|
| `cargo test -p euc_platform` | Base ci L8904 (`web_pads_feed_the_ring_and_device_events`) and L8941 to L8946 (all six `pad_web_map::tests`), passed again in the debug-info run (L18223, L18260 and after) | yes |
| clippy `--all-targets` | ci "clippy" step | yes |
| clippy `euc_platform` for wasm32 | ci "clippy browser crates wasm32" (L24020): `Checking euc_platform` at L24065, `Finished` with no warning | yes |
| clippy 2D client for wasm32 | ci "clippy 2d client wasm32" (L14). `euc_client` always turns on `euc_platform/gamepads` (its Cargo.toml:93), so `pad_web.rs` is compiled there | yes |
| `xtask ci` | Base ci, "ci ok" | yes |

## Correctness

- **The native paths are unchanged**, as the Review line asks.
  - The SDL arm of `RawInput::new` is now `#[cfg(not(all(feature = "gamepads", target_arch =
    "wasm32")))]` and is otherwise identical.
  - `pump_pads`, gilrs and headless are untouched.
  - The web pump is a separate `pump_web_pads`, compiled only on wasm32 with `gamepads`.
  - In `client.rs`, the wasm32 `Native` arm reports nothing. `Headless` with an error now
    reports on every target. On native targets it already did, because the old guard was
    `!wasm32`.
- **Mapping** (`STANDARD_BUTTONS`, `STANDARD_TRIGGERS`, `STANDARD_AXES`) matches step 2 and the
  W3C standard layout:
  - buttons 0 to 3 are the face buttons;
  - buttons 6 and 7 are the triggers, read as axes from `value`, clamped 0..1;
  - button 16 is Guide;
  - sticks are clamped -1..1, with Y negated so up is positive.
  Only pads whose `mapping` is `standard` and that are `connected` are read.
- **Releases come before `Removed`.** A vanished pad first diffs against an all-rest snapshot,
  so every held button is released and every off-centre axis goes to 0. Those events are stamped
  `max(read_ns, last_t_ns)`, and `Disconnected` follows. In `input.rs`, `apply_web_pad` removes
  the device after its events, so they stay in the ring under the old `DeviceId`. Both tests
  check this.
- **Timeline.**
  - `event_time` maps the pad's `timestamp` through `PollClock`. Here `sdl_now` is
    `performance.now()` in ns.
  - The result is clamped to the read time and raised to the pad's last event time, so times
    never go back per pad.
  - A timestamp of 0, a negative one or a non-finite one uses the read time.
  This matches step 3.
- **No blocking.**
  - `poll` makes one `getGamepads()` call a frame.
  - Rumble goes through `Reflect` to `playEffect` or `reset`.
  - The returned promise gets one shared thread-local no-op `catch`, and nothing waits on it.
  - `WebPads` holds no `JsValue`, so `RawInput` stays `Send`.
  - The thread-local `Closure` lives as long as the thread, which is meant.
- **`Send`/borrow safety.** `pump_web_pads` takes `web_pads` out of `self`, applies the
  messages, and puts it back. It keeps no borrow across `apply_web_pad`.
- **Device identity.** The serial is `web:<index>:<id>`, so a pad replugged into the same slot
  gets the same `DeviceId`; the test checks this. The name is the browser's `id`, or "Gamepad"
  when that is empty.

## Security and privacy

- No unsafe code, no network access and no secrets.
- The pad's `id` string (vendor and product) becomes the device name and serial, as SDL's do on
  desktop. Nothing new reaches telemetry.
- Rumble values are clamped before they reach the page.

## Layers and licences

- No new crate. Only web-sys features were added: `Gamepad`, `GamepadButton`,
  `GamepadMappingType`, `Navigator` and `Performance`. web-sys is already a dependency, under
  MIT OR Apache-2.0.
- `Cargo.lock` is unchanged and so is `deny.toml`.
- No layer edge was added; `euc_client` → `euc_platform` already exists.
- No protected path was touched.

## Tests

- **Native.** The seven tests the spec names exist and pass. `pad_web_map` compiles under
  `cfg(test)` on native targets, so its logic is tested without a browser.
- **Browser glue.** `pad_web.rs` is checked only by wasm32 clippy. The spec accepts this, and a
  real pad in a browser is its person check.

## Findings

None blocking. These are notes for a later web-input WP; none is filed on its own.

- **N1.** A trigger `value` that is NaN passes through `clamp` as NaN. Since `NaN != NaN`, that
  would send an axis event every frame. Sticks already map non-finite values to 0; triggers
  should too. Browsers give finite values, so this is defensive only.
- **N2.** If `take_desc` finds no description for a `Connected` pad, `apply_web_pad` drops it
  and counts it in `stats.dropped`, as `pump_pads` does for SDL. The mapper still holds the pad as known, so it never sends a
  new `Connected` and every later event from it is dropped until the pad is replugged. This
  cannot happen today, because the description is taken from the same `getGamepads()` list in
  the same poll. It is worth a comment, or resetting the mapper's entry.
- **N3.** A different pad that takes the same slot between two polls (one frame) is not seen as
  a new device. This is not physically likely.

## Result

Clear. The code meets the Done-when and the Review line. The person check (a real pad in Chrome
and Firefox) is carried to VER-23.
