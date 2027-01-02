# Platform build spec (`euc_platform`)

| | |
|---|---|
| Module spec | [core/platform.md](../../modules/core/platform.md) |
| Crates | `euc_platform` (L0); `euc_platform_crash` is specified, not built |
| Level now | v1 with gamepads and portable UDP |
| Next level | features that keep servers window-free (M0), crash handling and text input (M1), raw input thread (P3a), batched UDP (P3b) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 3,576 lines, 40 tests: `display.rs` (display settings, monitors, modes), `input.rs` (`RawInput`
  ring, `RawInputEvent`, `now_ns`), `gamepad.rs` (gilrs `NativePads`, rumble), `keys.rs`,
  `winit_input.rs` (winit event conversion), `storage.rs` (`known_dir`, `write_atomic`), `net.rs`
  (`open_udp`, `PlatformUdp`), `lib.rs` (`WindowDesc`, `DynLib`, `Timer`).
- **`winit` and `gilrs` are unconditional dependencies.** Every crate that depends on
  `euc_platform`, including `euc_input`, `euc_transport` and `euc_gameplay`, therefore pulls window
  and gamepad code into a dedicated server build (`cargo tree -p euc_transport -e normal`). README
  §7.1 rule 5 forbids this; nothing checks it yet (BUILD-02 adds the check).
- PLAT-04 (review): `Char`, `ImePreedit` and `ImeCommit` raw input with an IME string side ring,
  `push_text_from_window_event` and `set_text_input`.
- PLAT-05 (done): `RawMouseThread`, the mouse on its own thread through a lock-free ring
  (`raw_mouse.rs`), with Linux evdev and Windows Raw Input backends and a winit fallback.
- PLAT-06 (done): batched `submit_datagrams`/`poll_datagrams` (`sendmmsg`/`recvmmsg` on Linux,
  one call per datagram elsewhere) and dual stack, buffer sizes and DSCP in `UdpOptions`, through
  `socket2`.
- PLAT-10 (review): SDL3 gamepads with motion on their own thread, `euc-pad-input` (`pad_sdl.rs`,
  with the pure-Rust half in `pad_map.rs`); gilrs (`gamepad.rs`) is the `gamepads-gilrs` fallback.
- For TRAN-02 (review): `PlatformUdp::wait_readable` (`poll(2)`, `WSAPoll`; errors and hang-ups
  count as readable), `UdpOptions::reuse_port` (a `SO_REUSEPORT` load-balancing group on Linux and
  Android, `Unsupported` elsewhere; `reuse_port_balances()`), `PlatformUdp::buffer_sizes` and
  `DatagramBuf::fill`.
- PLAT-20 (done): `guard_current_thread` and `spawn_guarded` in `crash.rs` give a thread a
  guarded 64 KiB alternate signal stack, so a stack overflow there writes a crash report.
- PLAT-17 (done): on Linux a crash report lists every loaded shared library with a build-id
  as a module; `refresh_crash_modules` (called by `DynLib`) gathers the list again.
- For IO-07 (done): `ReadQueue` (`reads.rs`, `reads_uring.rs`), batched file reads on io_uring
  on Linux or positional reads elsewhere, with `submit_reads`, `poll_completions`,
  `wait_completions` and `cancel`; IOCP is IO-18.
- PLAT-07 (review): `Clipboard` (`clipboard.rs`, arboard behind `window`, the page's
  `writeText` in a browser, an in-memory fallback) and `PowerMonitor` (`power.rs`, sysfs on Linux,
  `GetSystemPowerStatus` on Windows, headless injection).
- **Missing:** file dialogs (PLAT-40), macOS, Android and browser power (PLAT-41), paste in a
  browser (PLAT-42), macOS raw mouse, raw keyboard, GSO/GRO, `io_uring` datagrams, RIO,
  VFS mounts, consoles.
  Settings: 14 keys, 7 live.

## Work packages

### PLAT-01 `window` and `gamepads` features

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | — | done |

**Goal.** `euc_platform` builds without `winit` or `gilrs` when its `window` and `gamepads` features
are off, and the sim and network crates turn them off.

**Read first.** README §7.1 rule 5; `Cargo.toml` and the modules above; the direction review's R3 row.

**Change.**
- `euc_platform/Cargo.toml`: `winit` and `gilrs` become optional;
  `[features] default = ["window", "gamepads"]`, `window = ["dep:winit"]`, `gamepads = ["dep:gilrs"]`.
- Gate `display.rs`, `winit_input.rs`, the winit parts of `keys.rs` and `lib.rs` behind `window`,
  and `gamepad.rs` (and gilrs use in `input.rs`) behind `gamepads`. `RawInput`, `now_ns`, storage,
  net, `DynLib` and `Timer` stay unconditional.
- `engine/Cargo.toml` `[workspace.dependencies]`: `euc_platform = { path = …, default-features = false }`;
  every crate that needs a window or pads (client, editor, input's device layer, UI if it does) asks
  for the feature in its own `Cargo.toml`.
- `euc_input`: add `[features] default = ["devices"]`, `devices = ["euc_platform/window",
  "euc_platform/gamepads"]`, gating only the code that talks to devices; `euc_transport` and
  `euc_gameplay` depend on `euc_input` with `default-features = false` (and add the feature back in
  `euc_gameplay` only if its non-sim code needs it; prefer moving that code).

**Tests.** `cargo build -p euc_platform --no-default-features` compiles; the existing tests pass with
default features.

**Settings.** None.

**Done when.**
- `cargo run -p xtask -- check-server` passes: `euc_transport`, `euc_ecs`, `euc_physics` and
  `euc_nav` are `shared` crates, so it holds each free of `winit`, `gilrs`, `wgpu` and `cpal` on
  every target (the `cargo tree -i` form exits 101 when the package is absent).
- `cargo build --workspace` and `cargo test --workspace` still work.
- `cargo run -p xtask -- ci`.

**Review.** No `#[cfg(feature)]` that hides a whole subsystem a client needs; features gate only the
external dependency boundary (RFC-002 R7). The client and studio behave exactly as before.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A1; record `reviews/done-sweep/PLAT-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"; `cargo build -p euc_platform --no-default-features` in `ci-logs/done-sweep/extra-b2a.log`, exit 0). Every dependency is `done`.

### PLAT-02 In-process crash handler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | DIAG-02 | done |

**Goal.** A crash (panic, segfault, access violation, abort) writes diagnostics' `CrashReport` with
the crash tail and a stack, without allocating in the handler.

**Read first.** Module spec task slicing step 10 and invariant 5; `euc_diagnostics::copy_crash_tail`.

**API.**

```rust
pub struct CrashHook { /* installed once */ }
impl CrashHook {
    pub fn install(dir: std::path::PathBuf, build_id: &'static str) -> Result<Self, PlatformError>;
}
```

**Steps.** Panic hook first; then signal handlers (`SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE`, `SIGABRT`)
with an alternate stack on Unix. Pre-allocate every buffer at install. The Windows half (a vectored
exception handler) is PLAT-21.

**Tests.** `crash_in_child_writes_report` (spawn the test binary as a child with an env var that makes
it segfault; the parent checks the report file); `panic_writes_report`.

**Done when.** Tests pass on Linux here; `cargo run -p xtask -- ci`. The Windows half and its person
check on Ollie's machine moved to PLAT-21 (Decision Maker ruling on PR #538,
`reviews/plat02-plat05-pr538-review.md` Q13, 2026-11-20).

**Review.** A person reviews the signal path (module spec). No allocation, lock or formatting in the
handler.

**Built (two threads crashing together).** The first thread into the signal handler owns the
report. A thread that crashes while it writes waits in the handler, up to
`CONCURRENT_CRASH_WAIT_MS` (5 s), for the owner's raise to end the process, then ends it itself; a
second fault on the owner raises at once. The wait uses `clock_gettime(CLOCK_MONOTONIC)` and
`nanosleep` only. Tests in `tests/crash.rs`, driven through the `test-crash-gate` feature (dev
builds only, refused in a normal build by `xtask check-test-hooks`) with no timing dependence:
`a_second_crashing_thread_waits_for_the_first_threads_report`,
`a_stuck_first_thread_cannot_hang_the_process` and
`a_fault_inside_the_handler_ends_the_process_at_once`; in `src/crash.rs`,
`the_first_thread_in_owns_the_report_and_only_it_is_nested` and
`the_wait_deadline_counts_whole_milliseconds`. Every crash child in `tests/crash.rs` is waited for
at most 30 s, so a handler that never ends the process fails the test instead of hanging ci.
Checked for the macOS target with `cargo check` only; the macOS tests have never run.

- Person check (delegated, Decision Maker, 2026-11-20): signal path reviewed for async-signal-safety, met: no
  allocation, no lock, no allocating format; glibc backtrace warmed at install is the one documented
  exception; the concurrent-crash wait (batch5-ruling-b B3a) is a must-fix in the same WP; fixed in
  #538.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): the Unix half, on `reviews/plat02-plat05-pr538-review.md` Q1 to Q13 and the Decision Maker's split ruling (PLAT-21 owns the Windows half and Ollie's person check); merged in #538 (8f673b4e), with its logs `ci-logs/plat02-plat05-ci-10252cba.log`, `ci-logs/plat02-plat05-dbg-10252cba.log`, `ci-logs/plat02-plat05-targeted-4a2ab21a.log`, `ci-logs/plat02-plat05-mutants-4a2ab21a.log`, and main's full ci after the merge, `ci-logs/done-sweep/main-ci-c645b541.log`. Every dependency is `done`.

### PLAT-03 Hang watchdog

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | PLAT-02 | done |

**Goal.** If the main thread does not check in for `plat.hang_timeout_ms`, a watchdog thread writes a
hang report with every thread's last zone.

**API.** `pub struct Watchdog; impl Watchdog { pub fn start(timeout_ms: u32) -> Self; pub fn check_in(&self); }`

**Tests.** `watchdog_fires_after_timeout` (injected clock), `check_in_resets`.

**Settings.** The watchdog timeout key (add it if `platform.settings.ron` lacks one) is live when read.

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** The watchdog is one of README §8.2's allowed threads; say so in a comment.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-b.md` B4, with PLAT-22 filed (B5); record `reviews/done-sweep/PLAT-03.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### PLAT-04 Text input and IME

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | PLAT-01 | done |

**Goal.** Raw input carries committed text and IME composition events, and a window can turn text
input on and off and place the IME candidate box.

**API.**

```rust
pub enum RawInputKind { /* existing */ Char(char), ImePreedit { id: u32 }, ImeCommit { id: u32 } }
impl RawInput { pub fn ime_text(&self, id: u32) -> Option<&str>; } // side ring for long strings
pub fn set_text_input(window: &winit::window::Window, on: bool, area: Option<(i32, i32, u32, u32)>); // `window` feature
```

`RawInputEvent` stays small and `Copy`: single characters inline, IME strings in a side ring the
event points into by id.

**Tests.** `text_events_round_trip_through_ring`, `ime_commit_reaches_drain`.

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** The ring's no-coalescing rule for key events applies to text.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B1, with the architect's sign-off (delegated) for its `euc_platform` change; record `reviews/done-sweep/PLAT-04.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### PLAT-05 Raw input thread and raw mouse on every OS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | PLAT-01 | done |

**Goal** (narrowed by delegated review, Decision Maker, 2026-11-22, `reviews/done-sweep/batch23-ruling-a.md` addendum D1). A dedicated input thread reads raw mouse input at device rate (up to 8 kHz) on
Linux (evdev) and Windows (Raw Input), timestamped on the same clock as `now_ns`, so aim feels the
same at any frame rate. On other platforms, or when a backend cannot open, the client uses winit
device events and reports the active backend (`RawInput::mouse_backend`).

**Read first.** Module spec task slicing step 6, invariants 2 to 4.

**Steps.** Windows Raw Input on a message-only window first, then Linux evdev. macOS IOHID is
PLAT-18; raw keyboard and gamepads on the thread are PLAT-19. Fall back to winit device events where a backend is missing, and report which is active.

**Tests.** `ring_never_coalesces_buttons` (property test with injected bursts); a run on Ollie's
Windows machine that a 1 kHz mouse fills the ring at about 1,000 events a second (the Person check
below).

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** The input thread takes no lock the main thread holds.

**Built.** `RawMouseThread` (`raw_mouse.rs`) runs `euc-raw-input`. It hands events over through
`event_ring`, a lock-free single-producer single-consumer ring, so the thread takes no lock the
main thread holds, and its event path allocates nothing. It keeps a backlog of its own, allocated
once, while the ring is full; motion coalesces there and presses never do. Backends:
- Linux evdev, with the kernel's `CLOCK_MONOTONIC` event times mapped onto `now_ns`, and the
  buttons read back after `SYN_DROPPED` so a lost release is still sent.
- Windows Raw Input on a message-only window, stamped at read with `now_ns`, in MMCSS "Games".
  It compiles for `x86_64-pc-windows-msvc`, and ran on Windows in the person check below.
- Elsewhere, and wherever a backend cannot open, the client stays on winit device events, and
  `RawInput::mouse_backend` and `raw_mouse_error` report it.

`plat.mouse_raw` is now live (read at start, `restart: true`). The thread counts only while the
cursor is captured and the window has focus, and the client then skips winit's mouse events.
Still open:
- Person check: on Ollie's Windows machine with a 1 kHz mouse, run
  `cargo run --release -p euc_platform --example raw_mouse_rate -- --secs 15`, move the mouse and
  click each button; it prints `PASS` when the median rate is at least 900 events a second and
  presses equal releases for every button. Paste `raw_mouse_rate.log` here. Linux evdev is covered
  by the tests.
  Done (Ollie, 2026-12-01, a Surface Pro with Windows; both runs in full in
  `evidence/plat05-ollie-2026-12-01/raw_mouse_rate-surface-pro.txt` in the project files), two
  runs, both `PASS` on the `raw_input` backend:
  - Run 1: peak 996/s, median 986/s over 13 moving seconds; gaps min 0.149 ms, median 0.999 ms,
    max 34.171 ms; Left 2 presses and 2 releases (only Left pressed); ring 0 coalesced, 0
    dropped.
  - Run 2, every button: peak 997/s, median 979/s over 10 moving seconds; gaps median 0.999 ms,
    max 20.465 ms; Left, Right, Middle, Back and Forward 1 press and 1 release each; ring 0
    coalesced, 0 dropped.
- Moved out (narrowed by delegated review, Decision Maker, 2026-11-22, `reviews/done-sweep/batch23-ruling-a.md` addendum D1): macOS IOHID is PLAT-18; raw keyboard and gamepads on the thread are PLAT-19.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 2 and Q1: Ollie's two Windows `raw_input` runs (#909) close its last check; record `reviews/done-sweep/PLAT-05-b34.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### PLAT-06 Batched UDP and socket options

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** Servers send and receive many datagrams per call (`sendmmsg`/`recvmmsg` on Linux), with
dual-stack sockets, buffer sizes and DSCP in `UdpOptions`.

**API.**

```rust
impl PlatformUdp {
    pub fn submit_datagrams(&self, out: &[(std::net::SocketAddr, &[u8])]) -> std::io::Result<usize>;
    pub fn poll_datagrams(&self, bufs: &mut [DatagramBuf]) -> std::io::Result<usize>;
}
pub struct UdpOptions { /* existing */ pub dual_stack: bool, pub send_buffer: Option<usize>, pub recv_buffer: Option<usize>, pub dscp: Option<u8> }
```

**Tests.** `batched_round_trip_loopback` (64 datagrams), `falls_back_to_single_calls` on other OSes.

**Done when.** `cargo test -p euc_platform -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** Transport still makes no socket calls itself.

**Built.** `submit_datagrams` and `poll_datagrams` in `net.rs`: `sendmmsg`/`recvmmsg` on Linux in
stack batches of 64, one call per datagram elsewhere (`recvmsg`/`WSARecvFrom` through `socket2`, so
truncation is reported the same way). `DatagramBuf::truncated` says a datagram was cut to the slot.
`UdpOptions` adds `dual_stack`, `send_buffer`, `recv_buffer` and `dscp`; a dual-stack socket on
Linux and Android also sets `IP_TOS`, so its IPv4 traffic carries the mark. `socket2` is wrapped by
`euc_platform` only (`deny.toml`). The IPv6 tests skip on a machine without IPv6, and
`EUC_REQUIRE_IPV6=1` makes them fail instead.

Still open:
- Person check: a person runs `EUC_REQUIRE_IPV6=1 cargo test -p euc_platform net::` on a machine
  with IPv6, on
  Windows and on macOS. The build machine has no IPv6, so the dual-stack mapping and the IPv6
  address path have not run against a real kernel, and the Windows and macOS fallback has only been
  compiled.
- Person check: the Windows check also confirms the length reported for a cut datagram, which
  relies on
  `WSARecvFrom` filling in the byte count when it fails with `WSAEMSGSIZE`. It and the macOS run
  also confirm `PlatformUdp::os_dropped()` is `None` there (TRAN-27).
- For TRAN-02: the OS may round or cap buffer sizes (Linux doubles and clamps them), so making
  `net.socket_buffer_kb` live may need the effective sizes read back.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`. Its `Person check:` bullets
under Still open stay open as follow-ups.

### PLAT-07 Clipboard, power and thermal events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PLAT-01 | review |

**Scope.** Runtime clipboard behind the `window` feature; power and thermal state with headless
injection (`ThermalState::Serious`). File dialogs moved to PLAT-40.

**Ruling.** `reviews/plat07-ruling.md` (Decision Maker for Ollie, 2026-12-18): file dialogs split to
PLAT-40; the clipboard is `arboard` 3.7 with default features off (no image data, no
`wayland-data-control`: Wayland goes through XWayland), optional under `window`, native only, a
wrapper of `euc_platform` in `deny.toml` and refused in servers by `xtask check-server`; power and
thermal read sysfs on Linux and `GetSystemPowerStatus` on Windows with no crate; macOS, Android
and browser power are PLAT-41; paste in a browser is PLAT-42; one setting, `plat.power_poll_s`.

**Built.**
- `Clipboard` (`clipboard.rs`): `open()` (no display is `Err(PlatformError::Clipboard)`, never a
  panic), `in_memory()`, `get_text`, `set_text`, text only. In a browser `set_text` calls
  `navigator.clipboard.writeText` without waiting and logs a refusal once; `get_text` is `None`.
- `PowerMonitor` (`power.rs`): `PowerState { on_battery, battery_pct, saver }`,
  `ThermalState { Nominal, Fair, Serious, Critical }`, `PowerEvent`; `poll(now_ns, &mut events)`
  reads the OS at most every `plat.power_poll_s` seconds and sends an event only on a change;
  `inject_power` and `inject_thermal` hold a value until `release_injection`. Linux reads
  `/sys/class/power_supply` (energy-weighted percent over every battery) and thermal zones against
  their trip points (`sysfs(root, poll_s)` takes another root for tests); Windows decodes
  `GetSystemPowerStatus` (`decode_power_status`); elsewhere the defaults (on mains, Nominal).
  These are the types the spec sketch's `PlatformEvent::Power` and `Thermal` will carry.
- `euc_client`: `ClipboardSync` reads the OS clipboard into the UI tree only on the paste shortcut
  and writes the tree's clipboard to the OS when it changes; an offscreen client, or one whose
  `open` fails (logged once), uses the in-memory clipboard. The client polls power each frame,
  logs changes and exposes `power()`, `power_mut()` and `power_events()`.

**Tests.** `in_memory_clipboard_round_trips`, `clipboard_without_a_display_fails_cleanly` (a child
process without `DISPLAY` or `WAYLAND_DISPLAY`), `os_clipboard_round_trips` (skips without a
display, saying so), xtask's `a_shared_crate_with_the_clipboard_is_refused`, euc_client's
`the_tree_and_the_system_clipboard_stay_in_step`; power: `headless_injects_thermal_serious`,
`injection_pins_until_released`, `poll_respects_the_interval`, sysfs fixtures `ac_and_charging`,
`discharging_two_batteries`, `desktop_without_battery`, `thermal_trips_map_to_states`, and
`windows_power_status_decodes`, `power_poll_s_reads_and_clamps`.

**Still open.** Person check: copy and paste both ways with another app on Windows, Linux X11,
Linux GNOME Wayland and macOS; a laptop unplugged on Linux and Windows logs the change.

**Spec.** Task slicing step 11.

### PLAT-08 First console backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | PLAT-05 | blocked: decision (needs a devkit and NDA) |

**Scope.** `euc_platform_<console>` in a private repository: window, input, save container and store
services. Needs a devkit and an NDA, so it stays blocked until Ollie has one.

**Spec.** Task slicing step 14; [Evolution path](../../modules/core/platform.md#evolution-path) v2.x.

### PLAT-09 v3 every shipping platform

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | PLAT-08 | todo |

**Scope.** In-house window, input and IO backends on every shipping platform; GPU-direct IO where the
OS has it; crash dumps the platform SDKs accept.

**Spec.** [Evolution path](../../modules/core/platform.md#evolution-path) v3.

### PLAT-10 Pad motion sensors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PLAT-05, INPUT-06 | done |

**Goal.** Desktop gamepads come from SDL3. One `euc_platform` backend owns each pad end to end:
buttons, sticks, triggers, rumble and motion. DualSense/DS4, Switch Pro/Joy-Con and Steam Deck
pads push `RawInputKind::PadMotion` with per-sample device times mapped onto `now_ns`, and a
handheld's built-in pad says so, which turns on `input.gyro.mode` automatic. gilrs stays only as a
fallback feature until Ollie's manual pad check passes.

**Read first.**
- Platform spec: "What to build" item 6 (gamepads), "Raw input thread" (ring, thread, gamepads),
  "Threads owned by platform", PLAT-D4 and PLAT-D9, and the starting-points table.
- Input spec: "Gyro", and INPUT-06's Done paragraph (`PadMotion`'s units, axes and timestamps).
- `reviews/p3b-crates-tran04-decision.md`, "PLAT-10" (SDL3 approved, its conditions, the
  `Cargo.toml` entry, the `deny.toml` rules, and the PLAT-D4 Resolution note).
- `reviews/p3b-review-deps-decision.md` §5 and §6 (provisional chain, one producer per ring,
  person checks), and `reviews/plat10-expansion-review.md` (this expansion's review).
- Code: `euc_platform/src/input.rs` (`RawInput`, `push`, `make_room`, `pump`, `send_haptics`,
  `DeviceDesc`/`DeviceInfo`, `GamepadBackend`), `raw_mouse.rs` (`event_ring`, `RawSink`,
  `RawMouseThread`: the pattern to follow), `gamepad.rs` and `gamepad_off.rs` (the gilrs backend
  and its stub), `euc_client/src/input.rs` (which backend the client asks for),
  `euc_input/src/gyro.rs` (`GyroLook::handheld`), `euc_input/src/runtime.rs` (device events),
  `euc_input/src/record.rs` (`.mrec` device records).
- `sdl3-sys` 0.7.2 (SDL 3.4.18): `SDL_gamepad.h`, `SDL_sensor.h`, `SDL_events.h`
  (`SDL_GamepadSensorEvent.sensor_timestamp`), `SDL_hints.h` (`SDL_HINT_JOYSTICK_THREAD`).

**Decisions made in this expansion.**
1. **One producer per ring: pads get a thread and a ring of their own.** This is option 2 of the
   ruling's two. A new thread, `euc-pad-input`, owns SDL, and hands events to the game through
   its own ring and a `RawSink`-style backlog. `event_ring` becomes generic,
   `event_ring::<T: Copy>(capacity)`, used for the mouse ring, the pad ring (`PadMsg`) and the
   haptics ring. Its existing tests, including the Miri run, cover all three. `RawInput::pump`
   drains the pad ring into the main ring after the mouse thread's ring.

   The pad ring carries a crate-private `Copy` message, `PadMsg { Event { pad: u32, t_ns: u64,
   kind: RawInputKind }, Connected { pad: u32 }, Disconnected { pad: u32 } }`, where `pad` is the
   SDL instance id. A connecting pad's `DeviceDesc` is sent on a `std::sync::mpsc` channel (pad
   thread to main) before its `Connected` is pushed, and `pump` receives it when it pops that
   `Connected`. `pump` calls `RawInput::connect` (so `DeviceId`s, and the same id for a
   reconnecting serial, stay allocated in one place) and keeps an instance-to-`DeviceId` map. It
   applies `Disconnected` after the device's last events, so the releases SDL sends on unplug
   arrive before `Removed`. Messages for an instance `pump` does not know are dropped and counted.
   No `Mutex` is shared with the main thread (module rule 2): the channel is std's lock-free one,
   and it is used only on connect.

   The reasons for a thread of its own:
   - PLAT-05's Windows thread has never run (its 1 kHz check is open). Putting pads on it would
     make that unverified path carry every pad on Windows (deps ruling §5, "Load").
   - The mouse thread exists only while `plat.mouse_raw` is on and its backend opens. Pads must
     work either way.
   - SDL must make every call on one thread, and needs a steady poll (below). The mouse thread
     blocks in `poll`/`GetMessage` on its own sources.
   - The platform spec's thread table changes: the "Raw input" row becomes two rows of the same
     class, `euc-raw-input` (mouse, later keyboard) and `euc-pad-input` (pads, haptics output),
     both "High / MMCSS Games": the pad thread joins MMCSS like `euc-raw-input`.
     PLAT-05's "gamepads on the thread" item is closed by this decision, not by merging threads.
     Merging them later is possible once both are verified.
2. **Threads per OS.** SDL is initialised and called on exactly one thread, and the main thread
   never calls SDL. SDL treats the thread that initialises its events subsystem as the thread that
   pumps them (`SDL_EventsThreadID` in `SDL.c`), so `euc-pad-input` is SDL's main thread in this
   process. At most one SDL pad backend runs per process: a process-wide `AtomicBool` is taken
   before `SDL_Init` and released after `SDL_Quit`, both on `euc-pad-input`. A second `RawInput`
   asking for `Native` while it is held gets `backend_error` "SDL gamepads are already open in
   this process" and runs headless. `SDL_Init` takes exactly `SDL_INIT_GAMEPAD | SDL_INIT_SENSOR`.
   `SDL_HINT_JOYSTICK_RAWINPUT` stays at its default (off).
   - **Linux:** `euc-pad-input`. The crates review's probe showed `SDL_Init(GAMEPAD | SENSOR)` and
     `SDL_UpdateGamepads` working on a spawned thread.
   - **Windows:** `euc-pad-input`, with `SDL_HINT_JOYSTICK_THREAD = "1"` set before `SDL_Init`:
     SDL 3.4's default, set explicitly: device detection and raw-input messages run on SDL's own
     helper thread, which our thread never calls into. HIDAPI and XInput pads are read when our
     thread pumps. Compile-checked only (below).
   - **macOS:** not in this WP. `sdl3-sys` is a dependency only for
     `cfg(any(target_os = "linux", windows))`. On macOS, `GamepadBackend::Native` reports "the SDL
     backend is not built on macOS (PLAT-13)", and `euc_client` falls back to `Gilrs` there
     (decision 9). SDL on macOS, including where it must be pumped, is PLAT-13.
3. **Poll.** The pad thread pumps SDL and drains its events every 1 ms while at least one pad is
   open, sleeping with `std::thread::sleep` until the next millisecond. Rust's sleep uses a
   high-resolution timer on Windows 10 1803 and later, and the thread never calls
   `timeBeginPeriod`. With no pad open, it wakes every 50 ms for hot-plug and the stop flag. Each
   poll drains every SDL event in the queue (`SDL_PeepEvents` over `SDL_EVENT_FIRST..=SDL_EVENT_LAST`
   into a fixed stack buffer, repeated until empty), keeps the gamepad and gamepad-sensor events,
   and discards the rest, so SDL's queue never fills with joystick events nobody reads. No setting:
   the rate is the spec's.
4. **Motion samples.** On connect, `SDL_SetGamepadSensorEnabled` turns on `SDL_SENSOR_GYRO` and
   `SDL_SENSOR_ACCEL` where the pad has them. SDL reports them as separate events with the same
   `sensor_timestamp`; a `PadMotion` is pushed for each gyro sample, carrying the accelerometer
   sample of equal `sensor_timestamp` in the same poll, whichever SDL queued first, and only
   otherwise the latest earlier one. SDL3's units and axes are `PadMotion`'s already (rad/s,
   m/s², +X right, +Y up out of the face, +Z towards the player), so values pass through.
   Joy-Con pairs report as one pad, as SDL combines them.
5. **Timestamps.** `PadMotion.t_ns` maps the device clock onto `now_ns`:
   - SDL times (`timestamp`, from `SDL_GetTicksNS`) map onto `now_ns` by age: each poll reads
     `SDL_GetTicksNS()` and `now_ns()` back to back, and an SDL time `t` becomes
     `read_ns − (sdl_now − t)`, saturating. SDL's ticks are `CLOCK_MONOTONIC_RAW` on Linux while
     `now_ns` is `CLOCK_MONOTONIC`, which NTP slews, so no fixed offset is kept.
   - Per pad connection, the offset from `sensor_timestamp` to SDL time is the smallest
     `timestamp − sensor_timestamp` over the last 2 s, kept as the minima of two 1 s buckets
     (`min(previous, current)`, rotated each second), so it follows drift, allocates nothing, and
     favours the sample with the least delivery delay. The estimate restarts from the current
     sample when `sensor_timestamp` does not increase or the sample's offset exceeds the estimate
     by more than 100 ms (a device reset or clock jump), and a new connection starts a new
     estimate.
   - `MotionClock` takes the poll's `(sdl_now, read_ns)` pair as an argument, so the tests use
     fake clocks.
   - Each sample's time is then clamped to at most its read time and to strictly after the
     device's previous sample, as `PadMotion` requires.
   - A pad whose `sensor_timestamp` is 0 uses the event `timestamp`.
   - Buttons, sticks and triggers use the event `timestamp`.
6. **Overflow (PLAT-D9).** `make_room` gains a step between merging motion and losing a press:
   the oldest `PadMotion` of the incoming event's device goes, else the oldest `PadMotion` in the
   ring. If there is none and the incoming event is itself a `PadMotion`, the incoming sample is
   dropped. A press is never lost to make room for a `PadMotion`. Each loss counts in
   `RingStats::motion_dropped`. `PadMotion` still never coalesces. The ring and the pad thread's
   backlog choose what to lose through one crate-private function over a
   `VecDeque<RawInputEvent>`, so the order cannot differ between them. The pad sink does not use
   the mouse's ownership gate: pads deliver whatever has focus, as gilrs does today.
   `RawInput::stats()` adds the pad backlog's counters, as it does the mouse's.
7. **Handheld.** A pad is a handheld's built-in controls when its USB vendor and product are in a
   table in the backend. The table starts with the Steam Deck (Valve `0x28DE:0x1205`); others are
   added when a person verifies one. The table is a crate-private function
   `pad_kind(vendor: u16, product: u16)`, which answers both questions below.
   `DeviceInfo::handheld` carries it. In automatic mode a `PadMotion` sample turns the view only
   when its own device is a handheld: `GyroLook` keeps the flag per pad from device events, and
   `GyroLook::handheld` stays as an override the game may set
   (`gyro_on(self.handheld || pad.handheld)`). A docked handheld's built-in controls therefore do
   not turn gyro on for an external pad. Steam Input's virtual pad (`0x28DE:0x11FF`) is
   `virtual_device` and not a handheld. It sends no motion; Steam Input must be off for the game
   for the built-in gyro to reach it.
8. **Haptics.** `send_haptics` queues the command to the pad thread through a second SPSC ring
   (main → pad thread), so the main thread never calls SDL. The pad thread runs `Rumble`
   (`SDL_RumbleGamepad`), `TriggerRumble` (`SDL_RumbleGamepadTriggers`) and `Stop`.
   `TriggerEffect` (DualSense adaptive triggers through `SDL_SendGamepadEffect`) needs the
   DualSense effect report and is left to a follow-up WP, PLAT-12. It is accepted and logged as
   today, and `sent_haptics` still records it. `HapticsCommand` gains `Copy`. The command ring
   holds 64 commands (a constant, not a setting) of `(pad: u32, HapticsCommand)`. `send_haptics`
   maps the `DeviceId` to its SDL instance on the main thread. A simulated device sends nothing and
   is still logged, as today. When the ring is full, `send_haptics` returns
   `PlatformError::Gamepad("haptics queue full")` and the command is not added to
   `sent_haptics`. The pad thread drains the ring on every poll, including idle wakes. On
   disconnect and at shutdown it sends `Stop` to every open pad before closing it and calling
   `SDL_Quit`.
9. **Backends and features.**
   - `gamepads` becomes the SDL backend (`GamepadBackend::Native`).
   - gilrs moves to a new `gamepads-gilrs` feature with `GamepadBackend::Gilrs`. Only one backend
     runs at a time: `RawInput::new` opens the one `RawInputDesc::gamepads` names.
   - `euc_client` turns on `gamepads` and, until PLAT-11, `gamepads-gilrs`, and asks for
     `Native`. It falls back to `Gilrs` when SDL fails to start or is not built for the OS (macOS);
     `RawInput::gamepad_backend` and `backend_error` say which runs and why, and the client prints
     it at start.
   - Follow-up WP PLAT-11 (P3b, S, depends on PLAT-10) runs after the manual pad check passes on
     Windows and Linux: it removes gilrs and `gamepads-gilrs` from Windows and Linux builds and
     `libudev-dev` from CONTRIBUTING, keeps gilrs as a macOS-only dependency until PLAT-13, and
     sets `live: true` on the five gyro rows.
   - PLAT-12 (P4, S, depends on PLAT-10 and INPUT-07) adds DualSense adaptive trigger effects.
     PLAT-13 (P4, M, depends on PLAT-10) is SDL on macOS.

**Change.**
- `engine/Cargo.toml`: the ruling's `sdl3-sys` entry, word for word.
- `engine/deny.toml`: the ruling's two wrapper rules and the `sdl3-sys` `bans.features` rule.
- `engine/xtask/src/server.rs`: add `"sdl3-sys"` to `FORBIDDEN`.
- `euc_platform/Cargo.toml`: `gamepads = ["dep:sdl3-sys"]` with `sdl3-sys` declared under
  `[target.'cfg(any(target_os = "linux", windows))'.dependencies]`, and
  `gamepads-gilrs = ["dep:gilrs"]`; the default stays `["window", "gamepads"]`.
- New `euc_platform/src/pad_sdl.rs`: the SDL backend and the `euc-pad-input` thread. All of the
  crate's new `unsafe` is here, each FFI call with a `// SAFETY:` comment.
- New `euc_platform/src/pad_map.rs`: the pure-Rust part, with no SDL types. `SdlPadEvent` (what
  the backend reads, as plain Rust values), the translator to `RawInputKind`, the gyro and accel
  pairing, `MotionClock` (decision 5), `pad_kind`, and haptics commands to SDL calls.
- `raw_mouse.rs`: `event_ring` generic over `T: Copy`; the shared eviction function.
- `gamepad.rs` becomes the `gamepads-gilrs` backend; `gamepad_off.rs` covers neither feature.
- `input.rs`: `GamepadBackend::Gilrs`, the pad ring and `PadMsg` handling in `pump`,
  `make_room`'s new step, `RingStats::motion_dropped`, `DeviceDesc`/`DeviceInfo` `motion` and
  `handheld`, `gamepad_backend()`, `HapticsCommand: Copy`, haptics through the command ring.
- `euc_client/src/input.rs`: the fallback in decision 9.
- `euc_input`: `GyroLook` keeps a handheld flag per pad from device events (decision 7);
  `record.rs` writes the two new device flags under `.mrec` version 3 (2 is the frame recording
  version). `MREC_VERSION` becomes 3, and a version 3 device record replaces the `virtual_device`
  and `rumble` bytes with one flags byte (bit 0 virtual, bit 1 rumble, bit 2 motion, bit 3
  handheld; other bits are refused as malformed). Versions 1 and 2 still read with the old record
  and both new flags false.
- Docs: the platform spec (Implementation status, the thread table, the PLAT-D4 Resolution note
  under Design decisions, the SDL3 starting-points row and the gilrs row's last column, both as
  the ruling gives them, and the "Gamepads" bullet under "Input path and timestamps" changed from
  "on the same thread" to "on their own thread, `euc-pad-input` (PLAT-10)"), the input spec's
  gyro paragraph and its `.mrec` lines ("Raw `.mrec` version 1 recordings still read" and the
  data-formats line), this WP's `Built`, PLAT-11, PLAT-12 and PLAT-13 as outline WPs, AGENTS.md's SDL3 sentence and README rule 6's SDL3 words (the ruling's
  text), `CONTRIBUTING.md` (gilrs is the fallback; `libudev-dev` stays until PLAT-11), and
  `progress.md`.

**API.**

```rust
// euc_platform
pub enum GamepadBackend {
    Headless,
    /// SDL3: joystick, HIDAPI and sensor subsystems (the `gamepads` feature).
    Native,
    /// gilrs, buttons and sticks only, no motion (the `gamepads-gilrs` feature). Removed by PLAT-11.
    Gilrs,
}

pub struct DeviceDesc {
    // ... existing fields ...
    /// The pad reports `PadMotion`.
    pub motion: bool,
    /// A handheld's built-in controls (Steam Deck), for `input.gyro.mode` automatic.
    pub handheld: bool,
}
pub struct DeviceInfo {
    // ... existing fields ...
    pub motion: bool,
    pub handheld: bool,
}

pub struct RingStats {
    pub coalesced: u64,
    pub dropped: u64,
    /// `PadMotion` samples dropped to make room for presses (PLAT-D9).
    pub motion_dropped: u64,
}

impl RawInput {
    /// The gamepad backend that is running, `Headless` when none started.
    pub fn gamepad_backend(&self) -> GamepadBackend;
}
```

Everything SDL-specific (`pad_sdl`, `pad_map`, `MotionClock`, the thread type) is private to the
crate.

**Steps.**
1. Dependencies, `deny.toml` and `FORBIDDEN` first. Confirm `cargo deny check` passes and that
   `check-server` refuses a fixture that adds `sdl3-sys` to a shared crate.
2. `pad_map.rs` with its tests, driven by plain `SdlPadEvent` values and fake clocks: no SDL, no
   device.
3. The ring step for PLAT-D9 in `make_room` and the pad backlog, with the injected-burst tests.
4. `pad_sdl.rs`: init with the hints, the 1 ms loop, connect and disconnect with stable serials
   (`SDL_GetGamepadSerial`, else the path and vendor/product), sensors on connect, the haptics
   command ring, and a clean `SDL_Quit` on the thread when `RawInput` drops. Linux first.
5. Move gilrs behind `gamepads-gilrs`, then `GamepadBackend::Gilrs` and the client fallback.
6. `euc_input`: the per-pad handheld flag, and `.mrec` version 3.
7. Windows: run `cargo check -p euc_platform --target x86_64-pc-windows-msvc`. If `sdl3-src`'s
   cmake build cannot run from Linux, say so in the PR and `Built`; the Windows path is then
   reviewed by reading only, as the deps ruling allows. Do not install an MSVC toolchain or
   Windows SDK by any route that accepts Microsoft's licence terms (such as `cargo-xwin`); that
   acceptance is a person's.
8. Docs and settings last.

**Tests.** No test needs a device, SDL or the Windows message-only window.
- `pad_events_translate`: buttons, sticks, triggers and D-pad from `SdlPadEvent`s become the right
  `RawInputKind`s with their event times.
- `gyro_and_accel_pair_into_one_sample`: one `PadMotion` per gyro sample, with the latest accel at
  or before it; accel alone pushes nothing.
- `gyro_and_accel_pair_in_either_order`: a report whose gyro is queued before its accel still
  pairs with that report's accel.
- `device_times_map_onto_now_ns`: a fake device clock with a fixed delivery delay plus jitter maps
  to strictly increasing `t_ns` no later than read time, and the offset follows a 100 ppm drift;
  after a backwards jump of `sensor_timestamp`, times stay within 2 ms of the true time, with no
  run of 1 ns steps; under a 500 ppm slew between the fake SDL clock and `now_ns` over an hour,
  the error stays under 1 ms.
- `a_zero_sensor_timestamp_uses_the_event_time`.
- `oldest_pad_motion_goes_before_any_press`: a ring full of one device's `PadMotion` and presses;
  a new press removes that device's oldest `PadMotion`, never a press; with no `PadMotion` left, a
  press is lost as before. `motion_dropped` counts it.
- `pad_motion_never_coalesces`: a full ring of `PadMotion` and an incoming `PadMotion` keeps every
  sample's rate intact (the oldest goes).
- `an_incoming_pad_motion_never_costs_a_press`: a ring of presses only plus an incoming
  `PadMotion`: every press stays, `motion_dropped` is 1.
- `unplug_releases_reach_the_game_before_removed`: scripted `PadMsg`s (press, unplug, the
  releases, then `Removed`) arrive in that order.
- `the_pad_backlog_keeps_presses`: the pad thread's backlog under an injected burst while the ring
  is full; property test like PLAT-05's `ring_never_coalesces_buttons`.
- `the_handheld_table_names_the_deck`: `pad_kind` says `0x28DE:0x1205` is a handheld, Steam's
  virtual pad `0x28DE:0x11FF` is virtual and not a handheld, and an Xbox pad is neither.
- `a_full_haptics_ring_refuses_and_does_not_log`: the 65th queued command returns
  `PlatformError::Gamepad("haptics queue full")` and is not in `sent_haptics`.
- `haptics_reach_the_pad_thread`: `send_haptics` puts each command on the command ring in order,
  and the mapping gives `SDL_RumbleGamepad` and `SDL_RumbleGamepadTriggers` arguments (strength
  0–1 to 0–0xFFFF, duration in ms).
- `one_backend_runs`: with both features built, `Native` never starts gilrs and `Gilrs` never
  starts SDL (checked through the backend each reports, headless CI having no pads).
- `sdl_starts_headless_on_linux`: SDL initialises on `euc-pad-input` in CI with no pads and no
  display, reports no devices, and shuts down cleanly.
- `a_second_native_backend_is_refused`: a second `Native` `RawInput` while one is open runs
  headless with "SDL gamepads are already open in this process".
- Tests that start SDL (`sdl_starts_headless_on_linux`, `native_backend_starts_or_reports_why_not`,
  `one_backend_runs`, `a_second_native_backend_is_refused`) hold one test-wide lock.
- `euc_input`: `automatic_gyro_follows_the_pad_that_moves` (a Deck pad and a desk pad both
  connected: the Deck's motion turns the view and the desk pad's does not, and the Deck's
  `Removed` clears its flag), `version_3_round_trips_the_device_flags`, and
  `old_recordings_read_without_the_flags` (decodes a version 1 file and a version 2 raw-flag file,
  built byte by byte in the test).
- `xtask`: `a_shared_crate_with_sdl3_is_refused` in the server check.

**Settings.** None added. The five motion rows in `input.settings.ron` (`input.gyro.mode`,
`sensitivity`, `aim_only`, `space`, `auto_calibrate`) stay without `live: true`. The engine now
reads them on a backend that reports motion, but no motion backend is verified until the person
check below passes (deps ruling §6). The `//` comment above each of the five rows and the input
spec's gyro paragraph say so. Player-facing `help` is unchanged. PLAT-11 turns them live with the
check.

**Done when.**
- `cargo test -p euc_platform`, `cargo test -p euc_platform --no-default-features`,
  `cargo test -p euc_platform --no-default-features --features gamepads-gilrs`,
  `cargo test -p euc_platform --features gamepads,gamepads-gilrs` (the `one_backend_runs` build),
  `cargo test -p euc_input`;
- `cargo deny check` (installed, not skipped), `cargo run -p xtask -- check-server`,
  `cargo run -p xtask -- check-deps`;
- `cargo run -p xtask -- ci`;
- the PR and `Built` carry `Provisional on: PLAT-05 (done), INPUT-06 (review)` and these
  Still open bullets:
  - Person check: a DualSense or Switch Pro gyro on Windows and on Linux (motion turns the view,
    buttons and rumble work, unplug and replug keep the device id), next to PLAT-05's 1 kHz check
    so both run in one sitting;
  - Person check: Steam Deck built-in controls report motion and `handheld`, recording whether
    Steam Input was off for the game or the game ran outside Steam;
  - Person check: unplugging a pad while a button is held sends the release (Linux and Windows),
    in the same sitting;
  - macOS stays on gilrs (PLAT-13);
  - adaptive trigger effects (PLAT-12).

**Review.**
- One producer per ring: the pad thread writes only its own ring, and the main thread only the
  haptics command ring.
- No SDL call outside `pad_sdl.rs`, and none outside the pad thread.
- `pad_sdl.rs` has no `cfg(windows)` code except setting the hint and joining MMCSS "Games"
  through PLAT-05's existing helper, so the Linux build compiles every other line the Windows
  build runs.
- Every `unsafe` block is in `pad_sdl.rs` with a `// SAFETY:` comment.
- The `sdl3-sys` features are exactly the ruling's, and no system SDL can be linked.
- PLAT-D9 holds: presses and releases are never lost while any `PadMotion` remains.
- The PR claims nothing about Windows or macOS beyond what was built.

**Built.** Provisional on: PLAT-05 (done), INPUT-06 (done).
- `sdl3-sys` 0.7.2 (SDL 3.4.18) with the ruling's features, under
  `cfg(any(target_os = "linux", windows))`; the ruling's `deny.toml` wrapper and feature rules;
  `sdl3-sys` in `FORBIDDEN`, with `a_shared_crate_with_sdl3_is_refused`.
- `pad_sdl.rs`: `euc-pad-input` owns SDL from `SDL_Init(GAMEPAD | SENSOR)` to `SDL_Quit`, one owner
  per process; polls every 1 ms with a pad open, 50 ms without; drains SDL's whole queue and keeps
  the gamepad events; opens pads with their sensors on; runs haptics from the 64-command ring;
  stops every pad's motors before closing it. On Windows it sets `SDL_HINT_JOYSTICK_THREAD` and
  joins MMCSS "Games" through `MmcssGames`, now shared with the raw input thread.
- `pad_map.rs`: `SdlPadEvent`, `PadMapper` (translation, gyro and accel pairing in either order),
  `MotionClock` (two one-second minimum buckets, restart on a backward or 100 ms jump, mapped by
  age), `pad_kind`, `haptics_call`, and `PadMsg`, `PadSink` and `PadLink` (the ring, the backlog and
  the haptics ring).
- `input.rs`: `GamepadBackend::Gilrs`, `gamepad_backend()`, `PadMsg` handling in `pump`,
  `DeviceDesc`/`DeviceInfo` `motion` and `handheld`, `RingStats::motion_dropped`, `HapticsCommand:
  Copy`, and `make_room_in`, the one overflow order for the ring and the pad backlog.
- `event_ring` is generic over `T: Copy + Send`.
- `euc_client` builds both backends, falls back to gilrs and prints which runs.
- `euc_input`: `GyroLook::device_event` keeps the handheld flag per pad; `.mrec` version 3.
- Windows: `cargo check -p euc_platform --target x86_64-pc-windows-msvc --no-default-features
  --features window` passes, which covers `MmcssGames` and the raw input thread's use of it. With
  `gamepads`, `sdl3-src`'s build script stops ("GNU compiler is not supported for this target"):
  building SDL for MSVC needs an MSVC toolchain and Windows SDK, which are not installed and are not
  for an agent to install. The SDL path's Windows lines (the hint and the MMCSS join) are reviewed
  by reading; everything else in `pad_sdl.rs` is the code the Linux build runs.
- Review follow-ups (reviews/plat10-pr284-review.md notes 1, 2, 4 and 6): a motion clock restart
  drops the kept accelerometer sample, so later gyro samples never carry a stale or zero one
  (`a_clock_restart_drops_the_kept_accel`); the client picks its gamepad backend before it starts
  the raw input thread once (`RawInput::start_raw_mouse`); text nits.

Still open:
- Carried to VER-23 (batch48-ruling-b.md B2). A DualSense or Switch Pro gyro on Windows and on Linux (motion turns the view,
  buttons and rumble work, unplug and replug keep the device id), next to PLAT-05's 1 kHz check so
  both run in one sitting.
- Carried to VER-23 (batch48-ruling-b.md B2). Steam Deck built-in controls report motion and `handheld`, recording whether
  Steam Input was off for the game or the game ran outside Steam.
- Carried to VER-23 (batch48-ruling-b.md B2). Unplugging a pad while a button is held sends the release (Linux and Windows), in
  the same sitting.
- Met: PLAT-05's 1 kHz check (Ollie, 2026-12-01, evidence/plat05-ollie-2026-12-01; batch34-ruling.md row 2).
- macOS stays on gilrs (PLAT-13).
- Adaptive trigger effects (PLAT-12).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-b.md` B2; record `reviews/done-sweep/PLAT-10.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `plat10-pr284-review.md`; feature runs in `ci-logs/sweep2/extra-b48.log`; pad checks carried to VER-23). Every dependency is `done`.

### PLAT-11 Remove gilrs on Windows and Linux

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PLAT-10 | done |

**Scope.** Runs after PLAT-10's manual pad check passes on Windows and Linux. Removes gilrs and
`gamepads-gilrs` from Windows and Linux builds and `libudev-dev` from CONTRIBUTING, keeps gilrs as a
macOS-only dependency until PLAT-13, and sets `live: true` on the five gyro rows
(`input.gyro.mode`, `sensitivity`, `aim_only`, `space`, `auto_calibrate`).

**Spec.** `reviews/plat10-expansion-review.md` ruling 6.

**Built.** Provisional on: PLAT-10 (done). gilrs is a dependency of `euc_platform` under
`cfg(target_os = "macos")` only, so no Linux or Windows build links it; the `gamepads-gilrs`
feature keeps its name and turns on nothing there, and `src/gamepad.rs` is built only on macOS.
`GamepadBackend::Gilrs` on Linux or Windows runs nothing and `backend_error` says gilrs is macOS
only. The client falls back to gilrs only on macOS; elsewhere SDL failing leaves gamepads off with
SDL's reason. The five gyro rows are live. An xtask test reads the workspace metadata and fails if
gilrs is a dependency of any crate but `euc_platform`, or outside the macOS target.

- **The manual pad check did not run.** Ollie, 2026-11-13: "I don't have a gamepad so assume it
  is fine." This WP goes ahead on that decision, not on a passed hardware test. PLAT-10's three
  Person check bullets (a DualSense or Switch Pro gyro on Windows and Linux, the Steam Deck, the
  unplug release) stay open for whoever next has a pad; they are carried to VER-23 (batch48-ruling-b C3, batch49-ruling-b B4).
- **`libudev-dev` stays in CONTRIBUTING, with a new reason.** SDL3's build turns on its udev
  support only when `libudev.h` is present (`SDL_LIBUDEV`, `HAVE_LIBUDEV_H` in this build's
  `SDL_build_config.h`), and it finds and hot-plugs pads through it. Dropping the package would
  build SDL without it, silently. This departs from the scope line above and from ruling 6.
- The macOS path is not compiled by this change's checks: no macOS target is installed here.
  The code under the new `cfg` is unchanged. The macOS compile is carried to VER-23 (batch49-ruling-b B4).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B4: MARK WITH CARRY (VER-23); record `reviews/done-sweep/PLAT-11.md`, built in #417 (`43aebde2`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Reviewed in `reviews/plat11-pr417-review.md`; its two departures from the Scope confirmed (delegated architect); the real-pad checks, now with the five gyro rows, and the macOS compile are carried to VER-23. Every dependency is `done`.

### PLAT-12 DualSense adaptive trigger effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-10, INPUT-07 | todo |

**Scope.** `HapticsCommand::TriggerEffect` through `SDL_SendGamepadEffect`, which takes the
DualSense's own effect report: its byte layout, with tests of its own. Until then the command is
accepted and logged, as today.

**Spec.** `reviews/plat10-expansion-review.md` ruling 6.

### PLAT-13 SDL gamepads on macOS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PLAT-10 | todo |

**Scope.** The SDL backend on macOS: which thread pumps it (a spawned thread if IOKit and
GameController hot-plug work there, otherwise inside `pump_events` within `plat.pump_budget_ms`
keeping SDL's sample times), built and run on a Mac, then gilrs removed from macOS. Person check: a
DualSense or Switch Pro gyro on macOS.

**Spec.** Platform "Threads owned by platform", PLAT-D2; `reviews/plat10-expansion-review.md` ruling 2.

### PLAT-14 Load a save or set it aside

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | — | done |

**Scope.** A small game's profile is saved with `write_atomic` into `known_dir(app,
KnownDir::Saves)`, both of which exist; what a game still writes by hand is the load: a missing
file is a first run, and a file that does not parse should be kept aside, not overwritten by the
next save. Add `load_or_quarantine(path, parse)` returning `Loaded::{Read, Missing,
Quarantined}`, with the format (RON and its version field) left to the caller, so the crate takes
no serde dependency. Tests: missing, read, a broken file moved to `.bad`, a second broken file
replacing the first.

**Spec.** The platform spec's file system section; `storage.rs`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_platform storage`; `cargo run -p xtask -- ci`.

**Built (review).** `load_or_quarantine<T, E: Display>(path, parse: impl FnOnce(&[u8]) ->
Result<T, E>) -> Result<Loaded<T>, PlatformError>` and `Loaded<T>` (with `or_else`) in
`storage.rs`. A parse failure renames the file to its name plus `.bad`, replacing an older one,
and returns the parse error as `reason`; read and rename errors other than a missing file are
returned. Exported from the crate root beside `known_dir` and `write_atomic`.

Test (`storage.rs`): `a_save_that_does_not_parse_is_set_aside`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-a.md` A4, with PLAT-23 filed and the Done when line added; record `reviews/done-sweep/PLAT-14.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### PLAT-15 Windows stack capture and modules

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PLAT-02 | todo |

**Scope.** A Windows crash report has no frames: `stack()` returns an empty list off Unix, so a
Windows playtest crash cannot be read. Capture the stack in the Windows handler and write the
executable's module entry (file name, id, size) as the Linux hook does
(reviews/tele06-plan-review.md, question 6).

**Spec.** Module spec, crash handling.

### PLAT-16 macOS modules in crash reports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-02 | todo |

**Scope.** The macOS crash hook writes `modules: []`. Fill it from the dyld image list (the
Mach-O UUID as the id), so macOS frames can be rebased and symbolicated (TELE-19).

**Spec.** Module spec, crash handling.

### PLAT-17 Shared libraries in crash report modules

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-02 | done |

**Goal.** A crash report lists every loaded image that has a GNU build-id, not only the
executable: the game's plugin libraries, the engine's own shared libraries and the system's
(`libc`, the GPU driver), each by file name only, with its build-id, load bias and executable
range. A frame inside any of them is rebased to that module, so symbolication finds the right
table and debuginfo by build-id. Today such a frame stays an absolute address and is never
named.

**Read first.** Module spec: Crash handling (the signal path's rules, invariant 5). PLAT-02 and
PLAT-20 above, with their Built paragraphs. `euc_platform/src/crash.rs`: `State::new` (the
report's head, built at install), `modules` (`executable`, the `dl_iterate_phdr` visitor),
`write_report` in the `unix` module (what the signal path touches), the panic and hang reports.
`euc_platform/src/lib.rs` `DynLib` (the engine's `dlopen`, which `euc_script` loads plugins
through). `euc_diagnostics/src/symbols.rs` (`CrashModule`, `rebase`, `symbolicate_located`) and
`euc_telemetry/src/crash.rs` (`CrashUpload::from_report`, `MAX_MODULES`, `SymbolIndex::locate`,
TELE-20's line lookup by module). `euc_package/src/symbols.rs` (`symbolicate_report`, and how the
packer publishes and strips the executable) and `tests/symbols.rs`.

**Change.** `euc_platform`: `src/crash.rs` (the module list, the head behind an atomic pointer,
the refresh, the signal path writing the head and the body apart), `src/lib.rs` (`DynLib`
refreshes after it loads and after it unloads; the export), `tests/crash.rs` (the shared library
tests). `euc_diagnostics`: `rebase_used` in `src/symbols.rs`. `euc_telemetry`: an upload names
only the modules its frames point into (`src/crash.rs`). `euc_package`: one assertion in
`tests/symbols.rs` that pinned a report to one module; no change to its code (the packing side is
PKG-26).

**API.**

```rust
// euc_platform
/// Reads the loaded images again and makes the installed crash hook's reports list them. Called
/// by `DynLib::open` and when a `DynLib` is dropped; a loader the engine does not own calls it
/// after `dlopen` or `dlclose`. Does nothing when no hook is installed, or off Linux.
pub fn refresh_crash_modules();

// euc_diagnostics::symbols
/// `rebase`, listing only the modules a frame points into, in the order the frames first
/// reach them.
pub fn rebase_used(frames: &[String], modules: &[CrashModule]) -> (Vec<ModuleRef>, Vec<String>);
```

**Steps.**
1. The list: one `dl_iterate_phdr` walk over every image. For each, the GNU build-id from its
   `PT_NOTE` segments, its bias (`dlpi_addr`) and the range of its executable `PT_LOAD`
   segments. The name is the part of `dlpi_name` after the last `/`; the executable (the first
   image, whose `dlpi_name` is empty) keeps the name from `current_exe`. An image with no
   build-id or no executable segment is left out. The executable stays first, so a report's
   `modules[0]` is still the executable.
2. When: at install, as TELE-06 already does, never in the signal handler (`dl_iterate_phdr`
   takes the loader's lock and is not async-signal-safe). The list is built into the report's
   head, as today.
3. The head lives behind an `AtomicPtr`: `refresh_crash_modules` builds a new head outside the
   handler, under a mutex that only refreshes take, and swaps it in. The old head is never
   freed, because a handler on another thread may be copying it; a refresh that finds the same
   list keeps the current head and leaks nothing, so a steady process leaks nothing and each
   real change leaks one head (a few KiB).
4. `DynLib::open` refreshes after it loads, and dropping a `DynLib` refreshes after it unloads,
   so a game plugin is listed while it is mapped and its range is not left behind for another
   library to be rebased against.
5. The signal path writes the head and the body with two runs of `write` instead of copying the
   head into the 8 KiB scratch first, so a long module list cannot crowd out the frames. It
   reads the head pointer once with an acquire load; nothing else changes in the handler.
6. What a library loaded after the last refresh gets, by a loader that does not call
   `refresh_crash_modules` (a C library's own `dlopen`, a driver's): it is not listed, and a
   frame inside it stays an absolute address, as every shared-library frame was before. Said in
   the crate doc and the module spec.
7. The reader side already picks the module per frame: `rebase` finds the module whose range
   holds each address, and `symbolicate_located` and ingest's TELE-20 line lookup load the
   table and debuginfo of each module by build-id. Two changes: an upload names only the
   modules its frames point into (`rebase_used`), so the 64-module cap cannot drop a module a
   frame needs and an upload does not carry the list of a player's system libraries; and tests
   pin a frame in a second module being named from that module's table.
8. macOS (dyld's image list, Mach-O UUIDs) is PLAT-16 and Windows (PE debug directory) is
   PLAT-15 and PLAT-21: `refresh_crash_modules` does nothing there.
9. Packaging: the packer neither publishes nor strips runtime shared libraries in a shipping
   pack (TELE-06 PR review). That is PKG-26 in the packaging build spec, for the packaging
   owner.

**Tests.**
- `tests/crash.rs`, each a child process as PLAT-02's are, with a test cdylib built in the test
  by `rustc` (a generic name, `libcrashfixture.so`, built with a build-id, in a temp folder):
  - `a_crash_in_a_shared_library_names_its_module_and_rebases_its_frame`: the hook is installed,
    then the library is opened through `DynLib` and its function writes through a bad pointer.
    The report lists a module named `libcrashfixture.so` with the build-id read from the file,
    and the faulting frame rebases (`rebase`) to that module, at an offset inside the fixture
    function (the offset of its symbol read through `dladdr` in the parent).
  - `module_names_carry_no_folder`: in the same report, no module name holds a `/`, the
    library was opened by an absolute path, and the executable is first.
  - `a_library_opened_behind_the_hooks_back_is_listed_after_a_refresh`: opened with `dlopen`
    directly, it is not listed and its frame stays an address; with `refresh_crash_modules`
    after it, it is listed.
- `euc_diagnostics` `symbols.rs`: `an_upload_lists_only_the_modules_its_frames_use`.
- `euc_telemetry` `crash.rs`: a frame in a second module is named from that module's table, and
  an upload from a report of three modules, two of them hit, lists two.

**Settings.** None. The handler reads no settings, and the list has no knob.

**Done when.** The tests pass on Linux here; the macOS target checks (`cargo check`); the
module spec's crash section, Implementation status and `progress.md` say what is listed and
what a library loaded behind the engine's back gets; `cargo run -p xtask -- ci`.

**Review.** A person reads the head swap (the acquire load in the handler, the leaked heads)
and the new `unsafe` (`dl_iterate_phdr` over every image, the two-part `write`).

**Built (review).** In `euc_platform/src/crash.rs`, `modules::loaded()` walks every image with
`dl_iterate_phdr` and keeps each one that has a GNU build-id and an executable segment, named by
the part of `dlpi_name` after its last `/` (the executable, whose loader name is empty, by
`current_exe`'s file name), in the loader's order, so the executable stays `modules[0]`. The
report's head is a leaked `Vec` behind an `AtomicPtr` in `State`, built at install from a fixed
prefix (build id, session) and the list. `refresh_crash_modules()` (exported) builds it again
under a mutex only refreshes take and swaps it in with a release store, unless the bytes are the
same. `DynLib::open` refreshes after loading; `DynLib` gains a `Drop` that unloads and then
refreshes (its library is a `ManuallyDrop` field). The signal path loads the head once with an
acquire load and writes it straight to the report file, then the body from the 8 KiB scratch,
through `write_all` (`write` alone). The panic and hang reports read the head the same way.
`euc_diagnostics::symbols::rebase_used(frames, modules, max)` rebases against the modules the
frames point into only, numbered in the order the frames first reach them; `euc_telemetry`'s
`CrashUpload::from_report` uses it with `MAX_MODULES`, so an upload names only the libraries its
stack touched. Symbolication and TELE-20's line lookup already chose the table and the debuginfo
per frame by its module's build-id; a test now pins that for a second module.

Choices. A snapshot plus a refresh, not a walk in the handler: `dl_iterate_phdr` takes the
loader's lock, which a crash inside `dlopen` would hold. Refreshing in `DynLib` covers what the
engine loads (game plugins through `euc_script`); glibc has no load callback a library can hook
without `LD_AUDIT`, so a foreign `dlopen` is covered by the public call, and until then its frames
stay addresses, as every library's frames were before. Old heads are leaked rather than freed,
because freeing would need the handler to take a reference count; a refresh that changes nothing
leaks nothing, so the cost is one head (about 130 bytes a module) per real load or unload. Every
image with a build-id is listed, system libraries too: a frame in `libc` or a GPU driver is named
when its symbols are in a store, and a report stays on the device. The upload is narrowed instead
(`rebase_used`), so the server is not sent the list of a player's system libraries and the
64-module cap cannot drop a module a frame needs. Writing the head apart from the body keeps the
handler's buffer fixed at 8 KiB however many libraries are loaded.

Tests: in `tests/crash.rs`, with a cdylib built in the test by `rustc` (`libcrashfixture.so`,
`-Wl,--build-id`, under a folder named like a user's), each a child process:
`a_crash_in_a_shared_library_names_its_module_and_rebases_its_frame` (opened through `DynLib`
after install; the module has the file's build-id, and a frame rebases into the function at the
offset `dladdr` gives in the parent), `module_names_carry_no_folder` (no name holds a `/` or the
folder, the executable is first), and
`a_library_opened_behind_the_hooks_back_is_listed_after_a_refresh` (a raw `dlopen` is not listed
and its frame stays an address; with `refresh_crash_modules` it is listed).
`the_report_names_the_executable_without_its_folder` no longer pins one module. In
`euc_diagnostics`, `an_upload_lists_only_the_modules_its_frames_use`; in `euc_telemetry`,
`a_frame_in_a_shared_library_is_named_from_its_own_table`. `euc_package/tests/symbols.rs`
pinned a report to one module; that one assertion is gone (the executable is still checked as
`modules[0]`), and no packaging code changed. Run: `cargo test` of `euc_platform`,
`euc_diagnostics`, `euc_telemetry` and `euc_package --test symbols`, clippy with `-D warnings`,
`cargo check -p euc_platform --no-default-features --lib` for `x86_64-apple-darwin` and
`wasm32-unknown-unknown`, and `xtask ci`. Miri: not run on the new `unsafe`; it is FFI
(`dl_iterate_phdr`, `write`, and in the tests `dlopen`, `dlsym`, `dladdr`), which Miri does not
model. The pointer swap is ordinary atomics on leaked boxes.

Provisional on: nothing (PLAT-02 is `done`).

Still open:
- Packaging: the packer neither publishes nor strips the runtime shared libraries in a shipping
  pack, so a frame in a game's own `.so` is rebased but has no table in the store. That is
  PKG-26 in the packaging build spec, for the packaging owner.
- macOS (dyld's image list and Mach-O UUIDs) is PLAT-16, and Windows (each loaded PE's
  CodeView id) is PLAT-15 and PLAT-21: `refresh_crash_modules` does nothing there.
- A library loaded by code that does not call `refresh_crash_modules` is listed only after the
  next refresh. `LD_AUDIT` or a `dlopen` interposer could close that; neither is worth its
  weight yet.
- System libraries' symbols: a frame in `libc` or a driver rebases, but nothing publishes those
  tables; a store could take them from a distribution's debuginfod later.
- Person check (delegated, Decision Maker, 2026-11-29): read and sound, reviews/done-sweep/batch33-ruling.md P6 (`reviews/done-sweep/retro-b33-prs.md`). Read the head swap (the acquire load in `write_report`, the release store and
  the leaked heads in `refresh_crash_modules`), `write_all`, and the `unsafe` in the
  `dl_iterate_phdr` visitor (every image's name, program headers and note segments).
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch33-ruling.md P6. The one-line change to `euc_package/tests/symbols.rs` (another agent's crate),
  made so main's ci stays green.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 6, with `reviews/done-sweep/retro-b33-prs.md` (every `unsafe` line read, sound); its checks decided (P6); the macOS `cargo check` passes at f176a02d (`extra-b33.log` L1289); record `reviews/done-sweep/PLAT-17.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### PLAT-20 Crash reports for stack overflows on every thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-02 | done |

**Goal.** A stack overflow on any thread the engine starts writes a crash report, as one on the
thread that installed the hook does. The crash hook registers its 64 KiB alternate signal stack
only for the thread that installs it. Other threads rely on the alternate stack Rust's standard
library gives the threads it spawns (`SIGSTKSZ`, 8 KiB on x86-64 Linux), which glibc's
`backtrace` can run off, and a thread made by foreign code (a C library, an audio driver) has
none, so an overflow there ends the process with no report
(reviews/done-sweep/batch5-ruling-b.md, P11 N1). Off the P3b to P4 gate.

**Read first.** Module spec: Crash handling, task slicing step 13, invariant 5. PLAT-02 above and
its Built and Done paragraphs. `euc_platform/src/crash.rs` (the `unix` module: `install`,
`Scratch`, `handle`) and `tests/crash.rs` (the child-process pattern, `run_child_bounded`).
Where the engine starts threads: the kernel's job workers (`euc_kernel/src/lib.rs`) and play in
editor (`pie.rs`, `pie/game.rs`); IO (`euc_io/src/sched.rs`); audio's device callback
(`euc_audio/src/device.rs`, a thread cpal makes); the PSO compile thread
(`euc_rhi/src/pipeline.rs`); platform's own pad, raw input and watchdog threads; the UI agent
surface (`euc_ui/src/agent_surface.rs`); transport's server IO (`euc_transport/src/server_io.rs`);
the MCP server's threads (`euc_engine_mcp`).

**Change.** `euc_platform`: `src/crash.rs` (the guarded stack, the two public calls, `install`
using them, the doc), `src/lib.rs` (exports), `tests/crash.rs` (the overflow tests; the
copied-executable test retries `ETXTBSY`); its own threads in `src/pad_sdl.rs`,
`src/raw_mouse.rs` and `src/watchdog.rs` start through `spawn_guarded` or call
`guard_current_thread` first. Callers that are not another agent's: `euc_io/src/sched.rs`,
`euc_rhi/src/pipeline.rs`, `euc_ui/src/agent_surface.rs` call `guard_current_thread` first; `euc_audio/src/device.rs` calls `guard_current_thread` on the
callback's first run. `euc_io` and `euc_audio` gain a direct `euc_platform` dependency
(L1 and L2 on L0; both already reach it through `euc_kernel`). The kernel, transport, MCP and
online crates are left to their owners (Still open).

**API.**

```rust
/// The alternate signal stack every guarded thread gets: the handler's frames and glibc's
/// unwinder, with room to spare.
pub const CRASH_SIGNAL_STACK_BYTES: usize = 64 * 1024;

/// Gives the calling thread an alternate signal stack of `CRASH_SIGNAL_STACK_BYTES` below a
/// guard page, unless it already has one at least that big. Freed when the thread ends. Cheap
/// to call again. Works with or without an installed `CrashHook`. A no-op off Unix.
pub fn guard_current_thread() -> Result<(), PlatformError>;

/// `builder.spawn(f)`, with `guard_current_thread` called first on the new thread.
pub fn spawn_guarded<F, T>(builder: std::thread::Builder, f: F)
    -> std::io::Result<std::thread::JoinHandle<T>>
where F: FnOnce() -> T + Send + 'static, T: Send + 'static;
```

**Steps.**
1. The stack: one `mmap` of a guard page plus `CRASH_SIGNAL_STACK_BYTES`, the guard page
   `PROT_NONE` (`mprotect`), so an overflow of the signal stack itself faults instead of
   writing over memory. Pages are only committed as the handler touches them, so an idle
   thread costs address space, not memory.
2. `guard_current_thread`: read the thread's alternate stack (`sigaltstack(NULL, &old)`). Keep
   it if it is enabled and at least `CRASH_SIGNAL_STACK_BYTES` (macOS's `SIGSTKSZ` is
   128 KiB, so std's threads there already qualify). Otherwise map ours and set it. A
   thread-local owns it; its destructor disables the alternate stack if it is still ours and
   unmaps it. Running on the alternate stack (`SS_ONSTACK`) it changes nothing.
3. `CrashHook::install` sets the installing thread's stack through the same call, so the
   boxed stack in `Scratch` (which had no guard page) goes.
4. Std's own alternate stack on a thread it spawns stays mapped until std frees it at thread
   end; std disables the current alternate stack then, before thread-local destructors run,
   so ours is unmapped after it is out of use.
5. The signal handler is not changed: it still allocates nothing, and all `guard_current_thread`
   work happens on the thread before any fault.
6. Engine threads: every call site in Change starts through `spawn_guarded`; the audio
   callback guards once (a thread-local flag) since cpal makes that thread.
7. Foreign threads: a thread the engine did not start has whatever its creator gave it. With
   no alternate stack, a fault that is not an overflow is still reported (the handler runs on
   the thread's own stack); an overflow cannot be delivered, and the kernel ends the process
   with `SIGSEGV` and no report. A game or library that owns such a thread calls
   `guard_current_thread` on it. This is said in the crate doc and the module spec.
8. Windows is PLAT-21: there a stack overflow is `EXCEPTION_STACK_OVERFLOW` and the handler
   needs `SetThreadStackGuarantee`, not an alternate stack. Both calls are no-ops there.

**Tests.** In `tests/crash.rs`, each a child process as PLAT-02's are:
- `a_stack_overflow_on_a_guarded_thread_is_reported`: the hook is installed on the main thread;
  a thread from `spawn_guarded` recurses until its stack overflows; the child dies of `SIGSEGV`
  and the report names that thread with frames.
- `a_stack_overflow_on_a_foreign_thread_that_guards_itself_is_reported`: a thread made with
  `pthread_create` (no Rust runtime set-up) calls `guard_current_thread` and overflows;
  reported.
- `a_stack_overflow_on_an_unguarded_foreign_thread_ends_the_process_without_a_report`: the same
  thread without the call: the child dies of `SIGSEGV` and no report is written. This pins what
  a foreign thread gets, so a change to it is seen.
- In `src/crash.rs`: `guarding_a_thread_twice_keeps_one_stack` (the second call keeps the
  first stack), `a_big_enough_stack_is_kept` (a thread's own stack of at least the size is not
  replaced; disabled or smaller ones are), and
  `a_guarded_threads_stack_is_unmapped_when_it_ends` (the stack is the current one while the
  thread runs, and its `Drop` unmapped it once the thread ended, read from a test-only record
  of unmapped mappings rather than probing the address, which another test could map again).
- The copied-executable test retries `ETXTBSY` (another test's child can hold the copy's write
  descriptor between fork and exec), which was the known flake.

**Settings.** None. The stack size is a constant: the handler reads no settings, and a thread
is guarded before any could be read.

**Done when.** The tests pass on Linux here; the macOS target checks (`cargo check`); the
module spec's crash section and Implementation status and `progress.md` say what foreign
threads get; `cargo run -p xtask -- ci`.

**Review.** A person reads the `unsafe` in the stack set-up and teardown (`mmap`, `mprotect`,
`sigaltstack`, `munmap`), and the order against std's own teardown in step 4.

**Built.** `guard_current_thread()`, `spawn_guarded(builder, f)` and
`CRASH_SIGNAL_STACK_BYTES` (64 KiB) in `euc_platform/src/crash.rs`, exported from the crate root.
The stack is one anonymous `mmap` of a page plus 64 KiB with the low page `PROT_NONE`, owned by
a thread-local whose `Drop` disables it if it is still the thread's current alternate stack (and
leaks it rather than unmap it if the thread is running on it) and then unmaps it.
`CrashHook::install` now guards the installing thread the same way; the boxed, unguarded stack
in the handler's scratch is gone. The signal handler is unchanged. Engine threads guarded: the
pad, raw input and watchdog threads (platform), the IO threads (`euc_io`), the PSO compile
thread (`euc_rhi`), the UI agent surface thread (`euc_ui`), and audio's device callback, which
guards on its first call through a flag in the closure, since cpal makes that thread
(`euc_audio`). `euc_io` and `euc_audio` now depend on `euc_platform` directly (L1 and L2 on L0;
both already reached it through `euc_kernel`, so no layer rule changes). The copied-executable
crash test retries `ETXTBSY`, the known flake under load: another test's child can hold the
copy's write descriptor between its fork and exec.

Choices. A call each thread makes, not a process-wide hook: POSIX has no thread-creation
callback, and the threads that matter most are made by code the engine does not own, so the
same public call serves engine threads, a game's own and a C library's. The size stays 64 KiB,
PLAT-02's, as a constant: the handler reads no settings and the pages are committed only when
touched. A thread that already has an enabled alternate stack of at least that size keeps it
(std's on macOS, where `SIGSTKSZ` is 128 KiB). Std's 8 KiB stack on Linux threads is replaced:
in the test here the handler fit in it, but glibc's unwinder on a deep or optimised stack is not
bounded, and 64 KiB is what PLAT-02 sized the handler for. Guarding a thread costs one
`sigaltstack` read and, the first time, an `mmap` and `mprotect`, never anything in the handler.
Failure to map leaves the thread running without the stack, as before.

What a foreign thread gets, pinned by a test: without the call, a fault other than an overflow
is still reported (the handler runs on the thread's own stack), but an overflow cannot be
delivered, and the kernel ends the process of `SIGSEGV` with no report.

Tests: in `tests/crash.rs`, `a_stack_overflow_on_a_guarded_thread_is_reported`,
`a_stack_overflow_on_a_foreign_thread_that_guards_itself_is_reported` and
`a_stack_overflow_on_an_unguarded_foreign_thread_ends_the_process_without_a_report` (a
`pthread_create` thread); in `src/crash.rs`, `guarding_a_thread_twice_keeps_one_stack`,
`a_big_enough_stack_is_kept` and `a_guarded_threads_stack_is_unmapped_when_it_ends`. Run:
`cargo test -p euc_platform -p euc_io`, clippy with `-D warnings` on the five crates touched
(with `euc_audio/device`), `cargo check -p euc_platform --no-default-features --target
x86_64-apple-darwin --lib` (the macOS tests cannot be cross-checked here: mimalloc's C build
needs a macOS compiler), and `xtask ci`. Miri: not run on the new `unsafe`; it is all FFI
(`mmap`, `mprotect`, `sigaltstack`, `munmap`), which Miri does not model.

Provisional on: nothing (PLAT-02 is `done`).

Still open:
- Threads in crates another agent owns: filed as KERN-42 (job workers, play in editor), TRAN-39 (server IO) and MCP-39 (the MCP server's threads) (batch 47 ruling A1).
- Tools and services that do not link platform (`euc_telemetry`'s local ingest, `xtask`, the
  cook's scoped threads in `euc_ddc`, `euc_world_cook`, `euc_terrain_cook`) are not guarded; a
  stack overflow there ends the tool without a report, which is no worse than a tool's panic.
- Windows: PLAT-21 (done) puts `SetThreadStackGuarantee` behind the same call.
- macOS: carried to VER-23 (`cargo check --all-targets` and the crash tests on a Mac).
- Person check (delegated, Decision Maker, 2026-12-08, security and architect): met; the `unsafe` in `SignalStack::map`, its `Drop` and `guard_current_thread`, and the order against std's teardown, read and approved, with the two `euc_rhi/src/pipeline.rs` lines (`reviews/done-sweep/batch47-ruling-a.md` A1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-a.md` A1: MARK WITH CARRY (VER-23) and FILING (KERN-42, TRAN-39, MCP-39); record `reviews/done-sweep/PLAT-20.md`, built in #788 (`95a3ff9f`), merged tree = #788's head 56eba1b3, retro-read; on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### PLAT-21 Crash handler on Windows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | PLAT-02 | done |

**Goal.** PLAT-02's Windows half, split out by the Decision Maker's ruling on PR #538
(`reviews/plat02-plat05-pr538-review.md` Q13, 2026-11-20). An access violation or abort on Windows
writes diagnostics' `CrashReport` with a stack, without allocating in the handler, as the signal
path does on Unix. On Windows only the panic hook installs today, with an empty stack.

**Steps.** A vectored exception handler, a stack for it, buffers made at install, and the same
two-threads rule as the signal path (the first thread in owns the report; another waits, bounded,
then ends the process). Windows cases in `tests/crash.rs`, which is `cfg(unix)` today.

**Done when.** `cargo run -p xtask -- ci`. Person check: on Ollie's Windows machine, run
`cargo test -p euc_platform --test crash`: an access violation and a panic in a child process each
write one report that diagnostics' reader accepts, and the child still dies of the crash. A Windows
run before the handler is built passes without testing a crash. Record the machine and the result
here.

**Review.** A person reviews the exception path: no allocation, lock or formatting in the handler.

**Spec.** Module spec, crash handling.

**Built.** On Windows `CrashHook::install` adds a vectored exception handler (first in line) and a
C runtime `SIGABRT` handler (`euc_platform/src/crash.rs`, `mod windows`). The handler acts on 14
fatal codes (access violation, in-page error, illegal and privileged instruction, stack overflow,
integer divide and overflow, misalignment, array bounds, three floating-point traps, heap
corruption and stack buffer overrun) and passes every other code on untouched, so a Rust or C++
unwind, a breakpoint and a debugger's notice never write a report. Like the signal path it
allocates, locks and formats nothing in the handler: the report's head, the report paths (as
NUL-terminated UTF-16), a scratch buffer and a frame array are made at install; the handler
copies bytes, writes digits by hand and calls only kernel32 functions that take no heap lock
(`GetCurrentThreadId`, `RtlCaptureStackBackTrace`, warmed up at install, `GetSystemTimeAsFileTime`,
`CreateFileW` with `CREATE_NEW`, `WriteFile`, `CloseHandle`, and `GetTickCount64`, `Sleep` and
`TerminateProcess` for a waiting thread). The report's kind is `{"Exception": code}` (diagnostics'
`CrashKind::Exception`) or `{"Signal": 22}` for `abort()`. The two-threads rule is the signal
path's, now shared (`enter`, `Entry` and the `Scratch` buffers moved out of `mod unix`): the first
thread in writes the report and passes the exception on, so the process dies of it with its code
as the exit code; another thread waits up to `CONCURRENT_CRASH_WAIT_MS`, then ends the process
with its own code; a fault on the writing thread inside the handler passes on at once. "A stack
for it": `guard_current_thread` on Windows calls `SetThreadStackGuarantee` for
`CRASH_SIGNAL_STACK_BYTES` (64 KiB), so a stack overflow leaves the handler room, and records the
thread's name in a const thread-local the handler reads. A panic's report now has a stack on
Windows too. Tests: `tests/crash.rs` now includes `tests/crash/unix.rs` (the old file, unchanged
but for the panic location's file name) and `tests/crash/windows.rs`:
`an_access_violation_writes_a_report_and_the_child_dies_of_it` (exit code `0xC0000005`, kind
`Exception(0xC0000005)`, thread `crashing`, frames), `a_panic_writes_a_report_with_a_stack` and
`a_c_abort_writes_a_report_and_the_child_still_aborts` (exit code 3, `Signal(22)`). Checked here:
`cargo clippy -p euc_platform --target x86_64-pc-windows-msvc --no-default-features --features
test-crash-gate --lib` with `-D warnings`, and the Windows test file against a stand-in for
diagnostics' reader (the dev-dependencies' C builds need a Windows SDK); the Linux crash tests
pass. Not run here: any Windows test, so the person check below stands.

First Windows run (Ollie's Surface Pro, x86_64 Windows, 2026-12-03, at 56e57616): 5 of 6 passed.
The access violation and the C abort wrote their reports and their children died of them.
`a_panic_writes_a_report_with_a_stack` failed on its own assertion that the child exits with
an error: a panic ends only the thread it is on, which the child joins, so the hook writes the
report and the process exits 0, as on Unix, whose test never checked the status. The test now
checks the report alone, plus the panic's location in `crash/windows.rs`, as the Unix test
does. Second run (the same machine, at pre-rebase ddf99e4c, which is bd98c3c5f here): all 6 passed.

What the handler cannot see, recorded in the module's docs: a vectored handler runs before a
frame's own `__try`, so a foreign library that handles its own access violation would get a
report for a crash that never happened (move these codes to an unhandled-exception filter if one
does); `std::process::abort` and `__fastfail` end the process without raising anything an
in-process handler sees, so a `panic = "abort"` build is reported by the panic hook only.

Still open:
- (Met: Ollie ran it on his Surface Pro, x86_64 Windows, MSVC, 2026-12-03. His first run, at pre-rebase 56e57616, passed 5 of 6, and the panic test's status check was the test's bug. His second, at pre-rebase ddf99e4c, which is this PR's bd98c3c5f, passed 6 of 6. The crate and its tests are unchanged since; the KERN-36 euc_kernel change from main is the only difference in the test binary. Evidence: `evidence/plat21-ollie-2026-12-03/crash-tests-surface-pro.txt`, from his messages cmsg_01LTfZgig7JEGHXLqUk7Vi14M61DfQmC5NqmDJfKcoCmTs and cmsg_01LTfZgig7JEGHXLqUk7Vi14J2ZEmx1J9wkuZPcvbaiYKb. Confirmed, delegated qa-lead, Decision Maker, 2026-12-03, reviews/pr916-review.md Addendum: qa-lead. This line was written into the file by the implementer in #916 (first in 5334e21f, then in the qa-lead's words), not by Ollie; the run output was re-read from his own message, delegated review, Decision Maker, 2026-12-08, batch38-ruling-b R8.) Person check: on Ollie's Windows machine, run `cargo test -p euc_platform --test crash`: the
  access violation, the panic and the C abort in a child each write one report diagnostics'
  reader accepts, and the child still dies of the access violation and the abort. Record the
  machine and the result here.
- (Delegated, Decision Maker, 2026-12-08: met, batch38-ruling-b R8; E1, `CreateFileW` allocates from the process heap, filed into PLAT-29 step 5.) Person check: the exception path's review: no allocation, lock or formatting in the handler.
  Record with it (#916 review S1, `reviews/pr916-review.md`): the handler is a vectored one, so it
  sees first-chance exceptions before any `__try` or SEH frame. A fatal code that a foreign
  library (a GPU driver, an anti-virus hook) raises and handles itself writes a false report and
  latches the owner; a later real crash on another thread then takes the lost path, waits
  `CONCURRENT_CRASH_WAIT_MS` (5 s) and calls `TerminateProcess`, so a second handled first-chance
  exception kills a healthy process. PLAT-29 is the fix.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R8, #916 (`eba85dd1`) read on main; Ollie's Windows run (evidence/plat21-ollie-2026-12-03/) confirmed; the exception-path review met here, with E1 filed into PLAT-29; a Windows cross-clippy of `euc_platform` clean at 356e91b5; record `reviews/done-sweep/PLAT-21.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### PLAT-22 Wire the crash hook and hang watchdog into the client and kernel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-03 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PLAT-03 done ruling (`reviews/done-sweep/batch16-ruling-b.md` B5). Nothing calls
`Watchdog::start`, `check_in`, `mark_zone` or `CrashHook::install`. The kernel calls `check_in` each
frame and `mark_zone` at its frame phases; `plat.hang_timeout_s` and `plat.crash_handler` become
live. Hang reports get their own names or a cap, so repeated stalls (a debugger break) never take a
crash report's `report*.json` slot.

**Tests.** A child's hang report, read back with diagnostics' reader, names each marked thread's
zone; stalls past the cap leave a crash report's slot free.

**Spec.** [platform.md](../../modules/core/platform.md) (crash and hang reports).

**Built (review).** The client starts crash handling and the kernel's loops carry a heartbeat.
`AppDesc` reads `plat.crash_handler` (`CrashHandler::OutOfProcess`, `InProcess` or `Off`) and
`plat.hang_timeout_s` (1 to 300 s, default 10) through `read_crash_settings`, from
`from_settings` and, for a game, from its `config/platform.ron` in `from_game_config`; both
settings are now `live`. `euc_client`, when it has a crash folder (not offscreen, not in a
browser) and the handler is not `off`, installs `CrashHook` into `euc_diagnostics::crash_dir` of
its logs folder with `EUC_BUILD_ID` (or `dev`), starts a `Watchdog` at the timeout, and checks in
at every `end_frame`, marking `client.end_frame`; a second client in the process finds the hook
installed and starts no watchdog. Until a separate crash process exists, `out_of_process` installs
the same in-process handler. The kernel takes no platform types (it does not link
`euc_platform`): `App::set_heartbeat` takes a `Heartbeat` (`check_in`, `mark_zone`), and every
frame of `step_frames` and every networked tick (`step_net_ticks`, `run_server`) checks in, with
each phase marking its zone first (`FramePhase::zone`: `kernel.tick` and so on);
`App::crash_settings` hands a server binary the two values. `mark_zone` now allocates only on a
thread's first call, so the loops stay allocation-free. Hang reports have names of their own,
`hang.json` to `hang-4.json` (`HANG_REPORT_NAMES`); a stall past the cap is counted, not written,
so repeated stalls never take a crash report's `report*.json` slot. Tests: `euc_platform`
`tests/crash/unix.rs` `hang_reports_name_each_zone_and_never_take_a_crash_reports_slot` (a child
marks two threads, stalls six times and then panics; diagnostics' reader finds four hang reports
naming both zones and the panic at `report.json`); `euc_kernel`
`app_desc_reads_the_crash_settings`, `frames_and_net_ticks_check_in_with_the_watchdog` and
`a_games_platform_config_sets_the_crash_rows`.

Still open:
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch38-ruling-b R2.) Person check: the client's start-up path has no automated test, since it needs a window. Run
  a windowed game, break in a debugger past `plat.hang_timeout_s`, and find `hang.json` in the
  logs folder's `crashes/<session>/`.
- Filed as PLAT-33 (batch38-ruling-b R2, N2): the default `out_of_process` is not a live option.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R2, #927 (`b524dbd6`) read on main against the #927 post-merge review (L2 filed as PLAT-30, #931); the windowed check carried to VER-23; PLAT-33 filed; record `reviews/done-sweep/PLAT-22.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### PLAT-23 load_or_quarantine caps the save it reads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | PLAT-14 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PLAT-14 done ruling (`reviews/done-sweep/batch21-ruling-a.md` A4, F2). `fs::read(path)`
reads a save of any size whole, so a corrupt or huge file in the save folder exhausts memory on
every launch instead of being set aside. Check the file's length (or read with `take`) against a
cap, for example 16 MiB or a `max_bytes` argument, and quarantine an oversized file with that
reason.

**Tests.** A file over the cap is set aside as `.bad` without being read whole.

**Spec.** [platform.md](../../modules/core/platform.md) (storage).

**Built.** `load_or_quarantine` opens the save and reads at most `MAX_SAVE_BYTES` (16 MiB) plus one byte through `Read::take`; a larger file is set aside as `.bad` with the reason "the save is larger than 16777216 bytes", never read whole and never parsed. Test: `storage::tests::an_oversized_save_is_set_aside_unread` (a 64-byte cap in the test; at the cap it still reads).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row PLAT-23; record `reviews/done-sweep/PLAT-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PLAT-24 A browser build of the 2D client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** A 2D game built on the engine runs in a browser: `wasm32-unknown-unknown` through
wasm-bindgen, drawing with WebGL2, playing sound through Web Audio, reading the keyboard and
mouse from the page, and keeping its settings and saves in the page's local storage. Asked for by
a game in its own repository that wanted to be playable on the web.

**Spec.** [platform.md](../../modules/core/platform.md) (storage, clock),
[runtime-kernel.md](../../modules/core/runtime-kernel.md) (game client),
[rhi.md](../../modules/rendering/rhi.md) (backends).

**Built (review).** `euc_platform::time` re-exports `web-time`'s `Instant` and `SystemTime`,
std's own on native and the page's clocks in a browser, and the client crates that read real
time use them, since std's panic there. On wasm32 `known_dir`, `read_file`, `write_atomic` and
`load_or_quarantine` keep each file as one local-storage entry keyed by its path (`storage_web.rs`;
text as is, other bytes as base64), so `PlayerSettings` and a game's saves persist with no change
to the game; sockets and `DynLib` are native only. `euc_client::run` starts the game on the page's
`<canvas id="euc-canvas">` (or a new one) with winit's `spawn_app` and returns, frames come from
the browser's animation frames, and errors and panics go to the console. The RHI picks WebGL2
there: wgpu-core's futures are ready when made, so device creation and the blocking error scopes
work on the page's one thread, and `GpuScene` gets an empty layout on a device without storage
buffers, so a 2D renderer opens. mimalloc, Tracy, the IO threads and the process id are left out
of the browser build. `xtask ci` runs clippy on the 2D client for wasm32, which
`rust-toolchain.toml` installs.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-B.md P-PLAT-24. Open a game's web build in Chrome, Firefox and Safari; it draws, takes the keyboard
  and mouse, plays sound after the first click, and a save survives a reload.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #598 retro-reviewed and its protected `euc_memory`, `euc_rhi` and `pre-merge.ron` changes approved (A6, `reviews/done-sweep/retro-PLAT-24.md`; S1 filed as MEM-19); carry: the three-browser check to VER-23; record `reviews/done-sweep/PLAT-24.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### PLAT-25 Gamepads in a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24 | done |

Moved from P4 to P4w on 2026-11-27 ([web-play.md](../../web-play.md)).

**Scope.** In a browser build, read pads through the page's Gamepad API
(`navigator.getGamepads()`, polled each frame) into `RawInput` as the SDL backend does, with the
standard mapping, connect and disconnect events and dual-motor rumble where the browser has it.

**Goal.** On wasm32 with the `gamepads` feature, `GamepadBackend::Native` reads the page's pads
through the Gamepad API, polled in `RawInput::pump`: buttons, sticks and triggers as the SDL
backend reports them, `Added` and `Removed` device events with the releases of a pad's held
controls before its `Removed`, and dual-motor rumble through the pad's `vibrationActuator` where
the browser has one. Desktop backends are unchanged.

**Read first.** [platform.md](../../modules/core/platform.md) (input, and the PLAT-10 and PLAT-24
implementation status); `euc_platform/src/input.rs` (`RawInput::new`, `pump`, `pump_pads`,
`send_haptics`), `pad_map.rs` (`PollClock`, `axis_value`, `haptics_call`), `gamepad_off.rs`;
`euc_client/src/input.rs` and the backend report in `client.rs`; the W3C Gamepad spec's standard
mapping (buttons 0 to 16, axes 0 to 3).

**Change.**
- `euc_platform/src/pad_web_map.rs` (new, pure Rust, compiled on wasm32 with `gamepads` and in
  native tests): `WebPadSnapshot` (one pad's state as plain values), `WebPadMapper` (diffs each
  poll against the last into connects, events and disconnects), the standard mapping table and
  `web_haptics` (what a `HapticsCommand` asks of the actuator).
- `euc_platform/src/pad_web.rs` (new, wasm32 with `gamepads`): `WebPads`, which reads
  `navigator.getGamepads()` into snapshots, describes a new pad, and plays rumble.
- `euc_platform/src/input.rs`: on wasm32 with `gamepads`, `Native` starts `WebPads` instead of
  SDL; `pump` polls it; `send_haptics` sends to it. Native code paths stay as they are.
- `euc_platform/src/lib.rs`, `Cargo.toml`: the modules, and web-sys's `Navigator`, `Gamepad`,
  `GamepadButton`, `GamepadMappingType` and `Performance` features.
- `euc_client/src/client.rs`: the backend report names the browser's Gamepad API on wasm32 and
  reports why pads are off there too.

**API.** No new public items. `GamepadBackend::Native`'s doc says it is the Gamepad API in a
browser.

**Steps.**
1. A pad is read only when its `mapping` is `"standard"`; one without it is left out (its button
   layout is unknown), as if not plugged in. Its device id is the Gamepad API's `index`; its
   serial `web:<index>:<id>`, so a pad replugged into the same slot gets its old `DeviceId`; its
   name the browser's `id`; `rumble` is true when it has a `vibrationActuator` whose `effects`
   (or older `type`) offers `dual-rumble`; no motion, not handheld, not virtual.
2. Standard mapping: buttons 0 to 3 South, East, West, North; 4 and 5 the shoulders; 6 and 7 the
   triggers, read as `LeftTrigger` and `RightTrigger` axes from their `value` (0 to 1); 8 Select,
   9 Start, 10 and 11 the stick clicks, 12 to 15 the D-pad, 16 Guide (absent on some pads, read
   as released). Axes 0 to 3 are the sticks, Y negated so up is positive, clamped to -1..1. Other
   buttons and axes are ignored.
3. `WebPadMapper::poll(snapshots, clock, out)`: a known pad missing from this poll first releases
   every held button and returns every non-zero axis to 0, at the poll's read time, then
   disconnects; a new pad connects, then reports what differs from all released and centred; a
   known pad reports each button and axis that changed since the last poll, buttons first, then
   triggers, then sticks. Event times are the snapshot's `timestamp` (the page's
   `performance.now()` clock) mapped onto `now_ns` with `PollClock` (`sdl_now` is
   `performance.now()` there), never after the read and never before the pad's previous event; a
   pad with no timestamp uses the read time.
4. `WebPads::start` checks that `navigator.getGamepads` can be called (a permissions policy can
   forbid it) and fails with the reason otherwise, so `RawInput` runs headless and says why.
   `poll` reads the pads once and allocates nothing per frame for pads it already knows beyond
   what the browser's calls return; a pad's `id` is read only when it connects.
5. Rumble: `Rumble` plays `dual-rumble` (`strongMagnitude` the low motor, `weakMagnitude` the
   high, `duration`); a rumble of zero strength or duration, and `Stop`, call `reset()`;
   `TriggerRumble` and `TriggerEffect` ask nothing. The actuator is reached through `Reflect`
   (web-sys marks it unstable), the returned promise gets one shared no-op `catch`, so a refused
   effect never logs an unhandled rejection, and nothing waits on it.
6. Chrome lists a pad only after a button on it is pressed while the page is open; that is the
   browser's rule and the pad then connects on the next poll.

**Tests.** In `pad_web_map.rs`, native:
- `standard_mapping_reaches_every_control`: each standard button and the two trigger values and
  four axes produce the expected `RawInputKind`, sticks with up positive.
- `a_new_pad_connects_then_reports_its_held_controls`: the first poll of a pad holding South and
  the left trigger gives `Connected`, then a South press and a trigger axis, at the mapped time.
- `only_changes_are_reported`: an unchanged second poll reports nothing; a released button and a
  moved stick report one event each.
- `a_pad_that_goes_releases_what_it_held_before_it_disconnects`: releases and centred axes come
  before `Disconnected`, at the read time.
- `event_times_follow_the_pads_timestamp_and_never_go_back`: times map through the poll clock,
  are clamped to the read, and stay in order per pad; a zero timestamp uses the read time.
- `rumble_maps_to_dual_rumble_or_reset`: `Rumble`, zero rumble, `Stop`, `TriggerRumble`,
  `TriggerEffect`.
In `input.rs`, native: `web_pads_feed_the_ring_and_device_events` drives `RawInput`'s web-pad
message handling with scripted messages: a pad's `Added`, its events under its `DeviceId`, its
`Removed` after its last events, and the same `DeviceId` when its serial reconnects.
The browser glue is checked by `cargo clippy -p euc_platform --target wasm32-unknown-unknown` and
the 2D client's wasm32 clippy; a real pad in a browser is a person check.

**Settings.** None.

**Done when.** `cargo test -p euc_platform`; `cargo clippy -p euc_platform --all-targets -- -D
warnings`; `cargo clippy -p euc_platform --target wasm32-unknown-unknown -- -D warnings`;
`cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** No change to the SDL, gilrs or headless paths; the poll does not block or wait on a
promise; releases come before `Removed`; event times stay on the `now_ns` timeline.

**Spec.** [platform.md](../../modules/core/platform.md) (input).

**Built.** On wasm32 with `gamepads`, `RawInput::new` with `GamepadBackend::Native`
starts `WebPads` (`pad_web.rs`) instead of SDL, failing headless with the reason when the page
may not call `navigator.getGamepads()`; `pump` polls it once a frame and applies its messages
(`apply_web_pad`, beside the untouched `pump_pads`), and `send_haptics` plays `dual-rumble` or
`reset()` on the pad's `vibrationActuator` through `Reflect`, with one thread-local no-op `catch`
on the promise and no wait. `WebPadMapper` (`pad_web_map.rs`) reads only pads with the standard
mapping and turns each poll into the SDL backend's `PadMsg`s: connects, changed buttons, triggers
(from buttons 6 and 7) and sticks (Y up), the releases of a vanished pad before its
`Disconnected`, times from the pad's `timestamp` through `PollClock`. A pad's serial is
`web:<index>:<id>`; `WebPads` holds no JavaScript value, so `RawInput` stays `Send`. The client
says nothing on the console while browser pads work, and reports why when they are off. Tests:
`pad_web_map::tests::{standard_mapping_reaches_every_control,
a_new_pad_connects_then_reports_its_held_controls, only_changes_are_reported,
a_pad_that_goes_releases_what_it_held_before_it_disconnects,
event_times_follow_the_pads_timestamp_and_never_go_back, rumble_maps_to_dual_rumble_or_reset}`
and `input::tests::web_pads_feed_the_ring_and_device_events`. Not run: the browser glue with a
real pad (no pad on this machine, and no wasm test runner in the workspace). Provisional on:
PLAT-24.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): carried, reviews/done-sweep/opencode-ruling.md P1. Person check: in desktop Chrome and Firefox, a standard pad (Xbox or DualSense) in a game's
  web build appears after its first button press, moves and presses as on desktop (sticks up is
  up, triggers 0 to 1), rumbles in Chrome, and unplugging it while a button is held releases the
  button before the pad is removed. (Carried to VER-23, opencode-ruling.md P1.)

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/opencode-ruling.md` row 2, on the retro-review `reviews/retro-opencode-PLAT-25.md` of the opencode commit 4f0a6188b (no PR; listed in `reviews/direct-commits.ron`); on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### PLAT-18 Raw mouse on macOS (IOHID)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | PLAT-05 | todo |

**Goal.** Off the P3b → P4 gate. Filed when PLAT-05 was narrowed (`reviews/done-sweep/batch23-ruling-a.md` addendum D1). The raw input
thread reads the mouse through IOHID on macOS, at device rate, timestamped on the `now_ns` clock,
and `RawInput::mouse_backend` reports `iohid`; winit device events stay the fallback.

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

Still open:
- Person check: on a Mac, `cargo run --release -p euc_platform --example raw_mouse_rate -- --secs 15`
  reports backend `iohid`, with presses equal to releases for every button. If no Mac is
  available, carry it to VER-20.

**Spec.** [platform.md](../../modules/core/platform.md) (input).

### PLAT-19 Raw keyboard and gamepads on the input thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PLAT-05 | done |

**Goal.** Off the P3b → P4 gate. Filed when PLAT-05 was narrowed (`reviews/done-sweep/batch23-ruling-a.md` addendum D1). The raw
input thread also reads the keyboard and gamepads, through the same ring, with the same
timestamps, and never coalesces key or button changes.

**Done when.** A test like `ring_never_coalesces_keys` shows that key-down and key-up order
survives a full ring; `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Spec.** [platform.md](../../modules/core/platform.md) (input).

**Built.** Narrowed to S by its plan ruling (`reviews/p4m-plat19-plan-ruling.md`, a
security person check under the delegation); the raw keyboard reader moved to PLAT-31.
- *Gamepads (Q1).* Met by PLAT-10, with no new code: pads run on `euc-pad-input`, the one thread
  that calls SDL, and reach the game's ring in `RawInput::pump` on the same `now_ns` timeline,
  with presses that never merge (`pad_motion_never_coalesces`, `the_pad_backlog_keeps_presses`).
  Moving them onto the raw mouse thread would break PLAT-10's one-thread rule.
- *Keys never coalesce.* `ring_never_coalesces_keys` (200 seeded random bursts of presses,
  repeats and releases between motion, through the raw thread's 8-slot ring and backlog with a
  slow consumer: every key event arrives in order, the motion's sum is kept, nothing is dropped)
  and `a_full_ring_merges_motion_and_keeps_key_order` (the game's ring: a full ring merges
  motion and keeps every key event in order). The rule holds for any future key reader, which
  hands keys over the same way.
- *Found: the game's ring can drop a key edge.* When the ring is full and holds no motion to
  merge or drop, PLAT-D9 drops its oldest event, which can be a key or button press or release;
  a lost release leaves a key held down. `a_full_ring_of_key_edges_drops_the_oldest_and_counts_it`
  pinned that rule, and PLAT-32 (done) now keeps every edge.
- *Windows (ruling Q2).* No raw keyboard on Windows: `RIDEV_INPUTSINK` (and
  `RIDEV_EXINPUTSINK`) delivers keys typed into other apps, and a message-only window has no
  foreground-only registration. The module spec's design item 5 now says so.
- *Text and keys (Q4).* Documented as unordered relative to each other.

Provisional on: PLAT-05 (done).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B4; record `reviews/done-sweep/PLAT-19.md`.

### PLAT-31 A Linux raw keyboard, if its timing gain is measured

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | PLAT-19 | todo |

**Goal.** Filed by PLAT-19's plan ruling (`reviews/p4m-plat19-plan-ruling.md`). Key times from
the device's clock on Linux (evdev), as a player opt-in, only if they are worth a
keylogger-class reader.

**M0, a person check, first.** On real Linux hardware, under X11 and under Wayland, at 60 and
144 fps: the error of a key event's time as the engine sees it today (the window path, stamped
at pump) against the evdev event time, and the delivery delay to the game, as the median and the
99th percentile. Proceed only if the median error is over 2 ms, or a named genre (rhythm,
fighting) needs the sub-frame order; otherwise close this WP as not needed. Context, not
evidence: with one poll a frame the window path's wait alone would be about half a frame
(about 8 ms at 60 fps, 3.5 ms at 144), less where the event loop wakes mid-frame. The cloud
container that built PLAT-19 has no input devices, so it could not measure.

**If M0 passes**, the ruling's K1 to K8 bind:
- K1: keyboard fds open only while the game is focused and responsive, closed at once on focus
  loss; while gated, bytes are read and discarded undecoded, with one aggregate counter;
  nothing about a dropped key reaches the ring, backlog, stats, logs, diagnostics, crash
  reports, telemetry or agent tools.
- K2: keys are admitted only while focused, the main thread has pumped within
  `KEYBOARD_ALIVE_MS` (100 ms, at most 250) and the player opted in; `Focused(false)` clears the
  flag first; refocus syncs held keys with `EVIOCGKEY` and sends no presses.
- K3: `plat.keyboard_raw`, Toggle, default false, a player setting, `restart`; a game's own
  saved true is refused or ignored; help text names the background read, the `input` group,
  and that it bypasses OS remapping and on-screen keyboards.
- K4: never ask a player to join `input` or run as root; unopenable devices mean `Window` with
  a plain reason.
- K5: only devices with `EV_KEY` and the letter keys; rejected nodes are remembered.
- K6: off in tools builds and headless sessions; agent tools and captures see only admitted
  keys; no device identity reaches telemetry or crash reports.
- K7: window keys the raw thread did not see still count (on-screen keyboards, remappers,
  Sticky Keys).
- K8: `unfocused_keys_are_never_decoded`, `a_stalled_main_thread_closes_the_gate`,
  `refocus_sends_no_presses_for_held_keys`, `keyboard_raw_is_off_unless_the_player_chose_it`
  and the K7 test.

No Windows raw keyboard in any case (PLAT-19's ruling).

**Spec.** [platform.md](../../modules/core/platform.md) (input).

**Review.** Security: a person's review of the plan and the reader (the ruling's person check).

### PLAT-32 The game's input ring never drops a key or button edge

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PLAT-19 | done |

**Goal.** Found while building PLAT-19. When `RawInput`'s ring is full, `make_room_in` merges or
drops motion first, but once only edges are left PLAT-D9 drops the oldest event, which can be a
key or mouse or pad button press or release (`a_full_ring_of_key_edges_drops_the_oldest_and_counts_it`
pins it today). **A lost release leaves a key or button held down** until the player presses it
again: a stuck key, a character that keeps walking or firing. A lost press is a missed input.
The raw thread's own ring and backlog already keep every press (PLAT-05, PLAT-10).

**Work.**
- Keep the order of making room: merge an older motion into a later one of the same control,
  merge the incoming motion, drop the oldest `PadMotion` (counted in `motion_dropped`).
- When only edges remain, never drop one: grow the ring (bounded, with the growth counted in
  `RingStats`), or coalesce a press and its later release of the same control into one tap
  that a reader still sees as a press then a release. Pick one in the plan, and say what happens
  at the growth bound.
- Update PLAT-D9 and the `RingStats` docs to match.

**Done when.**
- A test fills the ring with key and button edges past its size and asserts that every release
  arrives, in order after its press, and that `dropped` stays 0.
- `a_full_ring_of_key_edges_drops_the_oldest_and_counts_it` is replaced by that test, and
  `a_full_ring_merges_motion_and_keeps_key_order` still passes.

**Built.** Growth, not taps: a tap would still lose the time between press and
release, and growth loses nothing.
- `make_room_in` takes `Edges`: the pad thread's backlog passes `Drop` (unchanged, PLAT-10); the
  game's ring passes `Keep`, and step 4 then removes nothing and returns `Room::OnlyEdges`.
- `RawInput::make_room` then drops the oldest **key repeat** (`repeat: true`, which changes no
  held state; counted in `coalesced`), else lets the ring grow past its size, counted in the new
  `RingStats::grown`; `drain_until` shrinks it back.
- The bound: `RING_GROWTH` (4) times the ring's size (`plat.input_ring`, 16,384 by default).
  Only there is the oldest event dropped and counted in `dropped`. A ring that far past its size
  is input the game has not drained for many frames; the bound keeps a stalled game's memory
  finite.
- PLAT-D9's rule ("lost clicks are bugs") is kept, and now holds for edges too.
- Allocation: growth allocates. It happens on the thread that owns `RawInput` (the main thread,
  in `push` from window events and `pump`), never on the raw input or pad threads, whose rings
  and backlogs are unchanged. `drain_until` now drains in place (`retain`), so a ring that never
  overflows allocates nothing in steady state, and a ring that grew shrinks back to its size
  once the burst drains (`a_ring_that_never_overflows_allocates_nothing`, Linux, with the
  crate's counting allocator).
- Seen by a game: `RawInput::stats()` returns `grown` and `dropped` (with `coalesced` and
  `motion_dropped`), and the client's `Input::raw` is public, so a game or a diagnostics page
  reads them there.
- Tests:
  - `a_full_ring_of_edges_keeps_every_release` (8 slots, 20 key and button presses and releases:
    all arrive in order, `dropped` 0, `grown` 12) replaces
    `a_full_ring_of_key_edges_drops_the_oldest_and_counts_it`;
  - `a_full_ring_drops_repeats_then_grows_to_its_bound`;
  - `a_ring_that_never_overflows_allocates_nothing`;
  - `overflow_coalesces_motion_and_keeps_buttons` and the pad-sample test now assert growth
    where they asserted a drop;
  - `a_full_ring_merges_motion_and_keeps_key_order` passes unchanged.

**Spec.** [platform.md](../../modules/core/platform.md) (input, PLAT-D9).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 10: MARK (retro read done here); record `reviews/done-sweep/PLAT-32.md`; built in #949 (4fba11d0); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Retro read in the ruling (no PR review named #949).

### PLAT-33 `plat.crash_handler`'s default is an option the engine has

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PLAT-22 | todo |

**Goal.** Filed by the PLAT-22 done ruling (`reviews/done-sweep/batch38-ruling-b.md` R2, N2). Since
PLAT-22, `plat.crash_handler` is live. Its default, `out_of_process`, is a phase 2 option with no
`live: true` of its own, which settings.md §6 greys out and `settings_set` refuses. The engine
accepts it and installs the in-process handler, and its help text says a separate process still
writes a dump when the heap is corrupt, which no build does yet.

**Scope.**
- Until a separate crash process exists, make what a game ships with true. Either the default
  becomes `in_process`, or `out_of_process` stays the default and its help says that it runs
  in process for now. A person picks at review, since players see it.
- `xtask check-settings` refuses a live setting whose default is a choice option that is not
  live, unless the entry says why in a comment the check reads.

**Tests.** A check-settings fixture with a live setting whose default option is not live fails;
the engine's settings files pass.

**Done when.** `cargo run -p xtask -- check-settings`, `cargo test -p xtask`, and
`cargo run -p xtask -- ci`.

**Spec.** [platform.md](../../modules/core/platform.md) (crash handling), settings.md §6.

### PLAT-34 A browser's IndexedDB that never answers, is upgraded or is closed does not stop the game

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-27 | done |

**Goal.** Filed by `reviews/done-sweep/opencode-ruling.md` F1, from PLAT-27's retro-review
(`reviews/retro-opencode-PLAT-27.md` N1, N2, N3 and N5). A browser build always starts its
game, and keeps its saves, whatever the page's IndexedDB does.

**Work.**
- `open_web_storage` waits on `indexedDB.open` with no bound, and the game starts only from
  `done`. Add a bounded wait, set with a timer and not a loop. When it runs out, call
  `done(LocalStorage { reason })`. A late `success` closes the database and changes nothing.
- Handle `blocked` on the open request as an error, with its reason. Close the database on
  `versionchange`. On the database's `close` event, send the remaining writes to local storage
  with one warning, not one warning per write.
- At start, warn once and name the local-storage `euc:` entries that do not decode. Leave them
  in place.
- Decide in the plan, then build: when a journal entry is older than a later transaction that
  committed just before a crash, either store a generation with each value and journal entry
  so that the start reads the newer one, or state this window in `storage.rs`'s promise.

**Done when.** `cargo test -p euc_platform`; `cargo clippy -p euc_platform --target
wasm32-unknown-unknown -- -D warnings`; `cargo run -p xtask -- ci`. A test for each item where
the logic can be pure Rust; for the glue, a wasm test if ci's `wasm tests` runner has
IndexedDB, otherwise a person check carried to VER-23.

**Spec.** [platform.md](../../modules/core/platform.md) (storage).

**Built.**
- `open_web_storage` sets a timer (`OPEN_TIMEOUT_MS`, 10 s, in `storage_web_files.rs`); the
  first of `success`, `error`, `blocked` and the timer decides the open (`OpenRace`). When the
  timer wins, `done` gets `LocalStorage { reason }`; a later `success`, or a load that finishes
  after it, closes the database and starts nothing.
- `blocked` is an error naming another tab. On `versionchange` the database is closed; after
  that or its `close` event, `Indexed::close` warns once, journals what is in flight, and each
  later write goes straight to local storage (`closed`), for the next start to move in.
- At start, one warning names the `euc:` entries that do not decode (`undecodable`); they are
  left in place.
- The journal-generation question, decided here: the window is stated in `storage.rs`'s promise
  (a crash after a newer transaction commits but before its `complete` event runs brings back the
  older journal value), not closed. Closing it needs a generation stored with each value and
  journal entry, and a format change for saves already in browsers.
- The local-storage codec moved to `storage_web_files.rs`, so it is tested natively.
- Tests, native: undecodable entries are named; the open is decided once; writes after a close
  all reach the journal and the next start moves them in. The browser glue has no wasm test
  (ci's runner is node, with no IndexedDB): a person check carried to VER-23 (a slow, blocked
  and upgraded open in Chrome), in VER-23's list (verification.md; batch-p4w-1020-ruling row 2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 2: MARK WITH CARRY (VER-23: the slow, blocked and upgraded open in Chrome); built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.

### PLAT-35 One home-folder rule for platform and diagnostics, with both Windows forms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-30 | done |

**Goal.** Filed by the batch 47 done-sweep ruling (`reviews/done-sweep/batch47-ruling-b.md` B5), from #937's review (F2 and L1). Platform and diagnostics each have a `home_to_tilde` and a `home_dir`. Make one of each the source for both. On Windows read both `USERPROFILE` and `HOME`, so an MSYS `HOME` of the `/c/Users/<name>` form does not miss `C:\Users\<name>`.

**Done when.** A test covers both forms on Windows (carried to VER-23 if no Windows runner has it); `cargo test -p euc_platform -p euc_diagnostics -p euc_telemetry`; `cargo run -p xtask -- ci`.

**Spec.** [platform.md](../../modules/core/platform.md) (crash handling), [diagnostics.md](../../modules/core/diagnostics.md).

**Built.** In #990 (with BUILD-40). `euc_platform::home_dirs()` and the pure
`home_dirs_from(windows, home, userprofile)` are the one rule: elsewhere `HOME`; on Windows
`USERPROFILE`, then `HOME`, each also in its other spelling (`/c/Users/jo` and `C:\Users\jo`),
trailing separators dropped, a root or empty value left out, and no form listed twice (ASCII
case aside). `home_to_tilde(text, homes)` takes the list, longest match first, whole names only.
Platform's crash and hang reports, diagnostics' `redact_text` and capture log (whole names
only now), and through them telemetry's crash uploads use it; diagnostics' own `home_dir` and
`home_to_tilde` are gone and it re-exports `home_dirs`. `engine/layers.ron` gains the peer
`("euc_diagnostics", "euc_platform")`. Test: `crash::tests::windows_reads_both_home_variables_in_both_forms`.

Still open:
- Person check: PLAT-35: on Windows, the real `USERPROFILE` and `HOME`, carried to VER-23
  (verification.md; sweep-all-b-ruling row 6).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 6: MARK WITH CARRY (VER-23: the real `HOME` and `USERPROFILE` on Windows); built in #990 (`e6254bda2`); the `layers.ron` peer `(euc_diagnostics, euc_platform)` approved (architect, delegated) and the crash-handler review given in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### PLAT-26 The page: canvas size, fullscreen, pointer lock and hidden tabs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | PLAT-24, VER-31 | done |

**Goal.** A browser game behaves like a window: the canvas's drawing size follows its CSS size
times `devicePixelRatio` and the surface resizes with it; fullscreen and pointer lock (for mouse
look) are entered on a player's gesture through `euc_platform`'s window calls; a hidden tab stops
the tick clock from catching up when it comes back and suspends sound; the page's keys (F5, Tab,
arrow scrolling) are kept from the browser while the canvas has focus.

**Where it stands.** PLAT-24 opens the client on the page's canvas through winit 0.30, whose web
backend already does part of this: it measures the canvas with a `ResizeObserver` on
`devicePixelContentBox` (CSS size times the ratio, in device pixels) and sends `Resized`, sends
`Occluded` on `visibilitychange`, and with `with_prevent_default(true)` (which the client sets)
cancels the browser's default action for keys, pointer and wheel events on the canvas and focuses
it on a click. wgpu sets the canvas's `width` and `height` when it configures the surface. What is
missing: the client sizes the view by the window's inner size while the swapchain clamps each side
to the device's texture limit on its own, so a canvas past the limit draws stretched;
`capture_cursor` asks winit for pointer lock, which a browser refuses outside a gesture (and
winit leaves the refusal's promise unhandled, so the console logs an error), and nothing asks
again; a game cannot ask for fullscreen; and a hidden tab plays on (the mixer's focus mute is sent
only on the next frame, which a hidden tab never draws) and its first frame back is one long step.

**Read first.** [web-play.md](../../web-play.md); the module spec's "Windows and surfaces" API
sketch; `euc_platform/src/lib.rs` (`window_attributes`), `display.rs` (`DisplaySettings::apply`);
`euc_client/src/client.rs` (`Client::open`, `size`, `resize`, `push_input`, `capture_cursor`,
`cursor_captured`, `apply_display`, `begin_frame`), `run.rs` (`Runner::window_event`), `web.rs`;
`xtask/src/web.rs` (`smoke`) and `xtask/fixtures/web_2d`; winit 0.30's
`platform_impl/web/web_sys/{canvas,resize_scaling,fullscreen}.rs`.

**Change.**
- `euc_platform/src/lib.rs`: the size rule, `canvas_drawing_size`, on every target, and
  `window_drawing_size` with the `window` feature.
- `euc_platform/src/page.rs` (new, `pub mod page`): `PageRequests` and `GestureAsk`, the pure
  bookkeeping of what the game wants and what to ask the browser for on a gesture, on every
  target so its tests run natively; on wasm32 with `window`, the browser calls `set_fullscreen`,
  `is_fullscreen`, `set_pointer_lock` and `pointer_locked`, which catch a refusal so the console
  stays clean.
- `euc_platform/Cargo.toml`: web-sys features `Document`, `DomRect`, `Element`,
  `HtmlCanvasElement`.
- `euc_client/src/client.rs`: `size` and `resize` use the rule against the device's
  `max_texture_dimension_2d`; window cursor positions are scaled to the drawing size when it was
  fitted; `set_fullscreen` and `fullscreen`; on wasm32 `capture_cursor` and `set_fullscreen` go
  through `PageRequests` and `euc_platform::page`, `cursor_captured` is true only while the
  browser holds the lock, `apply_display` maps the window mode to page fullscreen (a browser has
  no monitors or resolutions), `begin_frame` notes a fullscreen the browser ended, and
  `page_gesture` and `page_hidden` (crate-private) answer the runner.
- `euc_client/src/run.rs`: on wasm32, a mouse press or a key press other than Escape is a gesture
  (`page_gesture`), and `Occluded` is `page_hidden`.
- `xtask/src/web.rs` and `xtask/fixtures/web_2d`: the smoke checks the canvas's drawing size at
  two viewport sizes (960 by 540 at ratio 1, 640 by 480 at ratio 2) and the marker at both, that
  Tab leaves focus on the canvas, and that a click gives the fixture the pointer lock it asked for
  at start (extends VER-31's smoke and fixture).

**API.**

```rust
// euc_platform
/// The drawing size of a canvas or window, in device pixels: its CSS (logical) size times the
/// device pixel ratio, rounded; scaled down evenly, keeping its shape, so neither side passes
/// `max_side`; each side at least 1. A ratio that is not finite and positive counts as 1.
pub fn canvas_drawing_size(css: [f64; 2], ratio: f64, max_side: u32) -> [u32; 2];
/// `canvas_drawing_size` of the window's logical inner size and scale factor (in a browser, the
/// canvas's CSS box from `getBoundingClientRect` and `devicePixelRatio`).
#[cfg(feature = "window")]
pub fn window_drawing_size(window: &winit::window::Window, max_side: u32) -> [u32; 2];

pub mod page {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct GestureAsk { pub pointer_lock: bool, pub fullscreen: bool }
    #[derive(Clone, Debug, Default)]
    pub struct PageRequests { /* private */ }
    impl PageRequests {
        pub fn set_fullscreen(&mut self, on: bool);
        pub fn set_pointer_lock(&mut self, on: bool);
        pub fn fullscreen(&self) -> bool;
        pub fn pointer_lock(&self) -> bool;
        /// The page's fullscreen now: one the browser ended (the player pressed Esc) is no
        /// longer wanted.
        pub fn observe_fullscreen(&mut self, now: bool);
        /// During a gesture, given what the page holds now: what to ask the browser for.
        pub fn gesture(&mut self, fullscreen_now: bool, locked_now: bool) -> GestureAsk;
    }
    // wasm32 with the `window` feature
    pub fn set_fullscreen(window: &Window, on: bool);
    pub fn is_fullscreen(window: &Window) -> bool;
    pub fn set_pointer_lock(window: &Window, on: bool);
    pub fn pointer_locked(window: &Window) -> bool;
}

// euc_client
impl Client {
    /// Borderless fullscreen, or back to the window; in a browser the canvas fills the screen,
    /// granted during a player's gesture (asked again at the next one until then).
    pub fn set_fullscreen(&mut self, on: bool);
    pub fn fullscreen(&self) -> bool;
}
```

**Steps.**
1. The size rule and its tests. `Client::size` returns `window_drawing_size(window, max)` and
   `Client::resize(w, h)` resizes the swapchain to the rule's size of `w` by `h`, so the view and
   the swapchain agree; `push_input` scales a window `MousePosition` by the fitted drawing size
   over the unfitted one when they differ, so `cursor_canvas` and the UI stay right. In a browser
   the CSS size is the canvas's `getBoundingClientRect`, not winit's device-pixel measure, which
   stays at the CSS size where Chromium only emulates the ratio (as the smoke does), and the
   swapchain follows the size each frame, since a ratio change need not resize the canvas.
2. `PageRequests`: a want that changes resets what was seen; `observe_fullscreen(false)` after a
   seen fullscreen drops the want; `gesture` asks for each wanted thing the page does not hold.
   Pointer lock is asked before fullscreen, since entering fullscreen uses up the gesture.
3. The browser calls: `requestPointerLock` through a wasm-bindgen binding that catches the
   promise it returns (older browsers return nothing), `exitPointerLock`,
   `document.pointerLockElement`; fullscreen through winit (`set_fullscreen`, which already
   catches its refusal).
4. The client on wasm32: `capture_cursor` records the want and asks at once (it works when the
   call follows a gesture closely, as Chrome keeps a gesture usable for a few seconds);
   `page_gesture` asks again for what the page lacks; Escape is no gesture, so the key that let
   the lock go never takes it back.
5. Hidden tabs: `page_hidden(true)` mutes the mixer's master whatever `snd.mute_unfocused` says
   and sends it at once (`AudioEngine::update`), since no frame runs while hidden;
   `page_hidden(false)` restarts the frame clock, so the next frame's `dt` is one target step, and
   puts the player's mix and the window's focus back. The AudioContext itself keeps running
   silent; pausing the device is AUD-19's.
6. Keys: no new code; winit's `prevent_default` already cancels the browser's action for every
   key on the focused canvas. The smoke proves it for Tab (F5 and the arrows are browser actions a
   headless browser does not take, so they are a person's check).
7. The smoke and the fixture, then docs.

**Tests.**
- `euc_platform` unit tests: `drawing_size_is_the_css_size_times_the_ratio` (ratio 1, 2 and 1.5
  with a fractional CSS size), `drawing_size_fits_the_texture_limit_keeping_its_shape` (wide, tall
  and both at the limit), `drawing_size_is_at_least_one_pixel` (an empty canvas, a ratio of 0,
  NaN or negative, a limit of 0); `a_request_before_a_gesture_is_asked_at_the_next_one`,
  `fullscreen_the_player_left_is_not_asked_again`,
  `a_lost_pointer_lock_is_asked_again_at_the_next_gesture`, `nothing_held_is_asked_again`.
- `euc_client` unit test `window_cursor_positions_follow_a_fitted_drawing_size`.
- `xtask` unit test `the_drawing_size_check_takes_the_css_size_times_the_ratio`; the smoke
  (`cargo run -p xtask -- web --smoke`) at two viewport sizes, with Tab and the pointer lock.

**Settings.** None.

**Done when.** `cargo test -p euc_platform`; `cargo test -p euc_client --lib`;
`cargo test -p xtask`; `cargo clippy -p euc_platform --target wasm32-unknown-unknown -- -D
warnings`; `cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown --
-D warnings`; `cargo run -p xtask -- web --smoke` passes and saves both screenshots;
`cargo run -p xtask -- ci`.

**Review.** The size rule keeps the shape and never returns 0; the view, the swapchain and the
cursor agree on one size; no browser call runs outside wasm32; a refused lock or fullscreen logs
nothing; Escape never takes the lock back; a hidden tab's mute does not overwrite the player's
`snd.mute_unfocused`.

**Spec.** [platform.md](../../modules/core/platform.md) (window, input).

**Built (review).** `euc_platform::canvas_drawing_size` (CSS size times the ratio, rounded,
scaled down evenly to the texture limit, at least 1 by 1) and `window_drawing_size` (in a
browser, of the canvas's `getBoundingClientRect` and `devicePixelRatio`); `euc_platform::page`
with `PageRequests`/`GestureAsk` and, on wasm32, `set_fullscreen`, `is_fullscreen`,
`set_pointer_lock` (its own `requestPointerLock` binding, whose promise is caught) and
`pointer_locked`. The client sizes its view, swapchain (at open, on resize, and each frame in a
browser) and window cursor by the rule; adds `Client::set_fullscreen` and `fullscreen` (native:
borderless on the current monitor); in a browser `capture_cursor` and `set_fullscreen` ask at
once and again at the next mouse press, touch end or non-Escape key press (`web::is_gesture`,
`Client::page_gesture`), `cursor_captured` is true only while the page holds the lock,
`apply_display` maps the window mode to page fullscreen, and `Occluded` mutes the mixer's master
at once (`Client::page_hidden`, the player's `snd.mute_unfocused` left as it is) and on return
restarts the frame clock. Keys: winit's `prevent_default` already keeps them from the browser.
The smoke (VER-31's, extended; the fixture now asks for mouse look at start) focuses and fronts
its headless page (Chromium refuses pointer lock otherwise), checks Tab leaves focus on the
canvas, that a gesture gave the fixture the pointer lock, and at 960 by 540 at ratio 1 and 640 by
480 at ratio 2 the canvas's drawing size and the marker, saving `shot.png` and
`shot-640x480@2x.png`. Tests: `tests::drawing_size_is_the_css_size_times_the_ratio`,
`drawing_size_fits_the_texture_limit_keeping_its_shape`, `drawing_size_is_at_least_one_pixel`,
`page::tests::a_request_before_a_gesture_is_asked_at_the_next_one`,
`fullscreen_the_player_left_is_not_asked_again`,
`a_lost_pointer_lock_is_asked_again_at_the_next_gesture`, `nothing_held_is_asked_again`
(euc_platform); `client::tests::window_cursor_positions_follow_a_fitted_drawing_size`
(euc_client); `web::tests::the_drawing_size_check_takes_the_css_size_times_the_ratio` (xtask);
`cargo run -p xtask -- web --smoke` passed on Windows in Playwright's Chromium. Not run here:
`cargo run -p xtask -- ci` (Windows cannot; the coordinator runs it on Linux). The AudioContext
keeps running, silent, while hidden; suspending the device belongs with AUD-19's device control.
Provisional on: PLAT-24, VER-31.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. In desktop Chrome, a game that asks for mouse look locks the pointer on the first
  click, Esc lets it go and the next click takes it back; a fullscreen button enters fullscreen
  and Esc leaves it for good; F5, Tab and the arrows do nothing to the page while the canvas has
  focus; switching tabs silences the game and coming back does not jump it forward; zooming the
  page (Ctrl and +) keeps the canvas sharp.
- Person check (carried from PLAT-24; delegated, Decision Maker, 2026-11-29: already on VER-23, reviews/done-sweep/batch32-ruling.md row 12): Chrome, Firefox and Safari.
- Person check (carried from VER-31; delegated, Decision Maker, 2026-11-29: VER-36, reviews/done-sweep/batch32-ruling.md row 12): the fixture's golden and the `browser smoke` step. The
  fixture draws the same first screenshot as before; the second one (`shot-640x480@2x.png`) has
  no golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 12 and Q1: `reviews/done-sweep/retro-PLAT-26.md` approve; carry: the desktop Chrome checklist to VER-23 (P1); record `reviews/done-sweep/PLAT-26.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### PLAT-27 Saves in IndexedDB

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24 | done |

**Scope.** Local storage holds about 5 MB a site and stores bytes as base64. Keep files in
IndexedDB, written through on `write_atomic`, with an in-memory copy loaded before the game starts
so reads stay synchronous; move what an earlier build left in local storage on first run. An IndexedDB transaction commits
after `write_atomic` returns, so a browser cannot keep the native promise that a returned write
survives a crash: state what a save promises there (it survives a reload once the transaction
completes, which the page waits for on `pagehide` where it can), and test a reload straight
after a save.

**Goal.** In a browser build, `read_file`, `write_atomic` and `load_or_quarantine` keep their
signatures and stay synchronous, but the files live in IndexedDB (database `euc`, object store
`files`, keyed by the path, values as bytes) behind an in-memory copy the client loads before the
game starts. A save survives a reload once its transaction completes, and one still in flight when
the page is hidden survives through a local-storage journal; native storage is unchanged.

**Read first.** [platform.md](../../modules/core/platform.md) (storage, save storage, and the
PLAT-24 implementation status); `euc_platform/src/storage.rs` and `storage_web.rs`;
`euc_client/src/run.rs` (the wasm32 `run`) and `web.rs`.

**Change.**
- `euc_platform/src/storage_web_files.rs` (new, pure Rust, compiled on wasm32 and in native
  tests): `WebFiles`, the in-memory copy and the bookkeeping of transactions in flight and of
  journal entries. It decides what each call writes; it touches no browser API, so its tests run
  natively.
- `euc_platform/src/storage_web.rs`: the backend state on the page's one thread (local storage
  before or without IndexedDB, as PLAT-24 built it; IndexedDB once opened), `open_web_storage`,
  the IndexedDB requests and transactions through event callbacks, and the `pagehide` journal.
- `euc_platform/src/storage.rs`, `lib.rs`: export `open_web_storage` and `WebStorage` on wasm32.
- `euc_platform/Cargo.toml`: the web-sys features for IndexedDB, events and the console.
- `euc_client/src/run.rs`: the wasm32 `run` opens web storage first and starts the event loop in
  its callback.

**API.**
```rust
// euc_platform, wasm32 only.
/// Where a browser build keeps its files.
pub enum WebStorage {
    IndexedDb,
    /// IndexedDB could not be opened; files stay in local storage, as PLAT-24 kept them.
    LocalStorage { reason: String },
}
/// Opens IndexedDB, loads every file into memory, moves local storage's `euc:` entries into it,
/// and then calls `done`. Never blocks: `done` runs from a later browser event (or at once when
/// IndexedDB is missing). Storage calls before `done` go to local storage.
pub fn open_web_storage(done: impl FnOnce(WebStorage) + 'static);
```

**Steps.**
1. `WebFiles` holds `files: BTreeMap<String, Vec<u8>>`, `pending: BTreeMap<String, u64>` (each
   key's newest transaction not yet complete), the transactions in flight by sequence number with
   their keys, and `journaled: BTreeMap<String, u64>` (keys with a local-storage entry, each with
   the transaction that writes the same value). `load(stored, journal)` starts from IndexedDB's
   entries with local storage's on top, and returns the transaction that moves the journal's keys
   into IndexedDB. `write` and `quarantine` change the copy and return a transaction naming the
   keys it touches; the page issues it at once with each key's current value (or a delete).
   `complete(seq)` clears the keys whose newest transaction it was and returns the journal
   entries to remove; `fail(seq)` leaves its keys pending. `page_hide()` returns, for each pending
   key, the journal entry to set (its bytes) or remove (a pending delete).
2. A journal entry is the PLAT-24 local-storage entry (`euc:<path>`, `t` text or `b` base64), so an
   earlier build's entries and the journal move into IndexedDB by one path on the next start. A
   journal entry is removed only once a transaction as new as its value has completed
   (transactions on one store complete in the order they were made), so an older journal never
   undoes a later save, and a write that has not completed never loses the copy before it.
3. Readwrite transactions ask for `durability: "strict"` (set through `Reflect`, since web-sys
   marks transaction options unstable; browsers without it ignore the argument) and call
   `commit()` once their requests are made. One `complete` and one `abort` callback, made once,
   serve every transaction: the transaction carries its sequence number as a property. An abort
   (a full quota) warns on the console; the key stays pending, so the next `pagehide` journals it.
4. `open_web_storage`: `indexedDB.open("euc", 1)` (`upgradeneeded` creates the store), then one
   readonly transaction with `getAllKeys` and `getAll`; when it completes, read local storage's
   `euc:` entries, build `WebFiles`, issue the move transaction, add the `pagehide` listener and
   call `done(IndexedDb)`. Any failure on the way calls `done(LocalStorage { reason })` and the
   PLAT-24 path stays. Nothing waits in a loop: every step runs from a browser event.
5. The wasm32 `run` checks `offscreen` at once, then calls `open_web_storage` and, in its callback,
   warns on the console when it fell back to local storage, makes the event loop and spawns the
   app; errors there go to the console, as the app's do. `run` still returns at once.
6. What a save promises in a browser goes in `storage.rs`'s module docs and the module spec's
   implementation status: `write_atomic` returns once the copy in memory holds the data; the write
   is atomic (an IndexedDB transaction applies whole or not at all) and survives a reload once its
   transaction completes; if the page is hidden first (`pagehide`: reload, navigation, closing the
   tab), the data goes into local storage synchronously and the next start moves it into IndexedDB,
   as far as local storage has room. A browser or tab crash before the transaction completes keeps
   the previous save.

**Tests.** In `storage_web_files.rs`, native:
- `a_reload_straight_after_a_save_keeps_it`: a write whose transaction has not completed, then
  `page_hide`; a new `WebFiles` loaded from what IndexedDB held and the journal reads the save, and
  its move transaction names the key.
- `a_completed_save_needs_no_journal`: a completed write journals nothing on `page_hide`, and a
  reload from IndexedDB alone reads it.
- `an_older_journal_never_undoes_a_later_save`: journal v2 with v3 in flight: a reload reads v2,
  never v1; v2's completion removes the journal, a later journal of v3 goes with v3's
  completion; an aborted v4's journal stays until a newer v5 completes.
- `an_earlier_builds_local_storage_moves_in`: local-storage entries over IndexedDB's win, are
  marked journaled and are removed only when the move transaction completes.
- `a_failed_write_stays_pending_for_the_journal`: after `fail`, `page_hide` still journals it.
- `quarantine_moves_the_entry_in_one_transaction`: the copy has `<path>.bad` and no `<path>`, and a
  pending quarantine at `page_hide` removes the path's journal entry and journals the `.bad`.
The browser glue is checked by `cargo clippy -p euc_platform --target wasm32-unknown-unknown` and
the 2D client's wasm32 clippy; a run in a browser is a person check.

**Settings.** None.

**Done when.** `cargo test -p euc_platform`; `cargo clippy -p euc_platform --all-targets -- -D
warnings`; `cargo clippy -p euc_platform --target wasm32-unknown-unknown -- -D warnings`;
`cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** Native storage code is untouched; no busy wait or blocking call on the page; the
journal rule (removed only once a transaction as new as its value completes) holds in the code,
not only in the tests; the promise stated in the docs matches what the code does.

**Spec.** [platform.md](../../modules/core/platform.md) (storage).

**Built.** On wasm32, `open_web_storage` opens IndexedDB (`euc`, store `files`) through
request and transaction events, reads every file with `getAllKeys` and `getAll` in one readonly
transaction, lays local storage's `euc:` entries on top, switches `read_file`, `write_atomic` and
`load_or_quarantine` to the copy in memory (`WebFiles`, `storage_web_files.rs`), issues the
transaction that moves those entries in, and listens for `pagehide`; then it calls `done`. Each
write or quarantine is one readwrite transaction with `durability: "strict"` and `commit()`, its
sequence number on the transaction for one shared `complete` and one `abort` callback; an abort or
a transaction that cannot start warns on the console and journals the files in flight at once.
Where IndexedDB cannot open, `done` gets `WebStorage::LocalStorage { reason }` and PLAT-24's local
storage path stays, unchanged. The wasm32 `euc_client::run` opens web storage first and spawns the
event loop in its callback (a fallback warns on the console); `run` still returns at once. Nothing
waits in a loop. Native storage code is unchanged. What a save promises in a browser is in
`storage.rs`'s module docs and the module spec. Tests (native, on `WebFiles`):
`a_reload_straight_after_a_save_keeps_it`, `a_completed_save_needs_no_journal`,
`an_older_journal_never_undoes_a_later_save`, `an_earlier_builds_local_storage_moves_in`,
`a_failed_write_stays_pending_for_the_journal`, `quarantine_moves_the_entry_in_one_transaction`.
Two tabs of one game each keep their own copy, and the last to write a file wins, as with any
single-writer save. Run once by hand in headless Chrome on Windows, through a throwaway page
outside the repository that called these functions (there is no wasm test runner in the
workspace): an earlier build's local-storage entries (text and base64) were read, moved into
IndexedDB and gone from local storage; six saves each followed at once by `location.reload()`
each read back after the reload; a quarantine followed at once by a reload left `.bad` and no
original; a write followed by a `pagehide` event journaled the file and its completion removed
the journal. `cargo clippy -p euc_platform --target wasm32-unknown-unknown --tests` fails on test code PLAT-24
left native-only (`storage.rs`'s file tests, `lib.rs`'s `DynLib` test, `time.rs`). Provisional on:
PLAT-24.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): carried, reviews/done-sweep/opencode-ruling.md P1. Person check: in desktop Chrome, Firefox and Safari, a game's web build saves, reloads straight
  after (F5) and keeps the save; a build from before PLAT-27 that left saves in local storage keeps them after the update
  (DevTools shows them in IndexedDB `euc`/`files` and gone from local storage); with IndexedDB
  blocked (site data blocked in settings), the console warns and saves fall back to local storage. (Carried to VER-23, opencode-ruling.md P1.)
- Filed PLAT-34 (opencode-ruling.md F1): an IndexedDB that never answers, is upgraded or is closed does not stop the game.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/opencode-ruling.md` row 3, on the retro-review `reviews/retro-opencode-PLAT-27.md` of the opencode commit 82285123f (no PR; listed in `reviews/direct-commits.ron`); on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d). Every dependency is `done`. Filed PLAT-34 (F1). Carried to VER-23: see its Person-check lines.

### PLAT-28 The UDP tests wait on readiness, not the wall clock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | VER-29 | done |

**Goal.** Filed by VER-29 (`reviews/p4m-b14-plan-ruling.md`, Q3 and V4) from VER-26's inventory
([bench-wall-time-asserts.md](../ai-tooling/bench-wall-time-asserts.md)). Three waits in
`euc_platform/src/net.rs`'s tests (lines 875, 894 and 1049 in the inventory; `wait_for`,
`poll_all` and `long_datagrams_are_truncated_to_the_slot` at 924, 943 and 1098 on 97f8c069) spin
with `yield_now` until datagrams arrive and fail after 5 s of wall time. A wall-clock threshold in a
unit test breaks README rule 11, and a slow or loaded machine fails them for no fault. Replace each
with a readiness signal (block on the socket's readiness with a bounded timeout, as the IO thread's
`poll(2)` or `epoll` does) or a bounded poll count, not a longer timeout, so the tests fail on a
datagram that never comes and never on a machine's speed.

**Tests.** The same tests pass with the waits replaced; none reads `Instant` for a threshold.

**Built.** The three waits in `net.rs`'s tests block on the socket's readiness instead of spinning against the wall clock: `wait_for`, `poll_all` and `long_datagrams_are_truncated_to_the_slot` try to receive, and while the datagrams they want have not all come, call `PlatformUdp::wait_readable` (`poll(2)` or `WSAPoll`), at most `MAX_WAITS` (64) times. A wait returns as soon as the socket is readable; its 10 s timeout (`HANG_GUARD`) only stops a datagram that never comes hanging the run, and a helper that runs out of waits fails with the count it got. No test in the file reads `Instant` any more. Provisional on: VER-29 (done). Tests: the same tests, unchanged in what they check (`cargo test -p euc_platform`).

**Spec.** [platform.md](../../modules/core/platform.md) (networking sockets).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-a.md` A4: MARK; record `reviews/done-sweep/PLAT-28.md`, built in #928 (`01d3b665`), approved in `reviews/p4m-pr928-review.md` (4c12b1be), merged tree = final head 31e2b4e3 (`ci-logs/p4m/batch4-31e2b4e3-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### PLAT-29 The Windows crash handler sees only unhandled exceptions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PLAT-21 | todo |

**Goal.** Filed by the #916 review (`reviews/pr916-review.md` S1, C1). PLAT-21's handler is a
vectored exception handler, first in line, so it runs on first-chance exceptions before any
`__try` or SEH frame. A fatal code that a foreign library (a GPU driver, an anti-virus hook)
raises and handles itself writes a false report and latches the handler's owner. A later real
crash on another thread then takes the lost path: it waits `CONCURRENT_CRASH_WAIT_MS` (5 s) and
calls `TerminateProcess`, so a second handled first-chance exception ends a healthy process.

**Steps.**
1. Move the 14 fatal codes to `SetUnhandledExceptionFilter`, which sees only exceptions no frame
   handled. Keep the previous filter and call it after the report.
2. Keep the vectored handler for `STATUS_STACK_OVERFLOW` only, with the existing
   `SetThreadStackGuarantee`, since a filter may not get the stack to run on after an overflow.
3. Check that a debugger attached still sees the exception first, and that the C runtime's
   `SIGABRT` path is unchanged.
4. Update the module spec's crash paragraph and PLAT-21's notes.
5. Open the report without the process heap (`reviews/done-sweep/batch38-ruling-b.md` R8, E1).
   `CreateFileW` converts the DOS path to an NT path in a buffer it allocates from the process
   heap, so a crash in the heap (`STATUS_HEAP_CORRUPTION`, or a fault while a thread holds the
   heap lock) can fault again or wait inside the handler. Make each report path's NT form
   (`\??\` and the absolute path) as a `UNICODE_STRING` at install and open it with
   `NtCreateFile` (`FILE_CREATE`), or show on Windows that the open the handler makes does not
   call `RtlAllocateHeap` (a breakpoint under a debugger), and record which. Correct "take no
   heap lock" in PLAT-21's Built paragraph and the module spec to match, and note there that
   `STATUS_HEAP_CORRUPTION` and `STATUS_STACK_BUFFER_OVERRUN` normally arrive by `__fastfail`,
   which no in-process handler sees (E2).

**Tests.** In `tests/crash/windows.rs`, a child that raises an access violation and handles it
itself (a small C fixture with `__try`/`__except`, built by the test's build script) writes no
report and goes on; a real access violation on another thread after it still writes exactly one
report, and the child dies of it. The existing three Windows tests pass unchanged.

**Done when.** The tests above pass on Windows (a person runs them), and the exception-path review
of PLAT-21 reads the new path, including step 5's choice.

Still open:
- Person check: a person runs `cargo test -p euc_platform --features test-crash-gate --test crash`
  on Windows and records the result.

**Spec.** [platform.md](../../modules/core/platform.md) (crash handling).

### PLAT-30 Crash and hang reports redact local paths and panic text

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-22 | done |

**Goal.** Filed by the #927 post-merge review (`reviews/p4-pr927-postmerge-review.md`, L2).
Since PLAT-22, the client writes crash reports and hang reports (`hang.json` to `hang-4.json`) on
every crash and stall. They hold:
- the loaded-module list, with full paths that can contain the OS user name;
- the panic message verbatim, which can hold whatever the game formatted into it.

The review found no upload path in #927. Telemetry's `CrashUpload::from_report`, though, already
uploads under full consent. It carries the report's `message` truncated to `MAX_MESSAGE` but not
otherwise redacted. Only `CrashUpload::minimal` (TELE-14) clears the message. Modules travel as
build ids, not paths.

**Scope.**
- In the reports platform writes, redact home-directory prefixes to `~` in module paths and frames.
- Reduce panic text to its shape before it leaves the device:
  - it goes through diagnostics' DIAG-13 redaction, which replaces IP and email values by their shape;
  - DIAG-13 keeps paths, so home prefixes get the `~` pass too;
  - the full message is opt-in.
- `CrashUpload::from_report` redacts the uploaded `message` before it truncates it to `MAX_MESSAGE`, never after, so a cut cannot leave part of an address showing.
- Do the same for hang reports, under the consent telemetry already checks.

**Done when.**
- Tests show that:
  - a report written under a home directory holds `~` and not the user name;
  - a panic whose message holds a home path, an IPv4 address and an email at `example.test`, pushed through `from_report`, leaves none of the three in the upload;
  - an address that straddles `MAX_MESSAGE` is redacted whole, not cut;
  - `minimal` is unchanged.
- `cargo test -p euc_platform`, `-p euc_diagnostics` and `-p euc_telemetry`, and `cargo run -p xtask -- ci`, pass.

**Review.** Owned by security and privacy: it decides what leaves a player's machine.

**Spec.** [platform.md](../../modules/core/platform.md) (crash handling), DIAG-13, TELE-14.

**Built.** Platform writes a panic report's message and a hang report's message and frames with the home folder as `~` (`home_dir`, `home_to_tilde`: whole folder names, ASCII case ignored on Windows). Module names were already file names, and signal and exception reports carry only addresses and fixed texts, so nothing else held a path. Diagnostics gains `redact_text` (the home pass, then DIAG-13's shape redaction) and makes `home_dir` public. Telemetry's `CrashUpload::from_report` (and `from_report_with_home`) redacts the message before cutting it to `MAX_MESSAGE`, and redacts frames that are not module offsets; `from_report_full_message` is the opt-in full message. Hang reports are `CrashReport`s and upload the same way. `minimal` is unchanged: it still clears the message and session. Tests: `tests/crash.rs` `a_panic_report_writes_the_home_folder_as_a_tilde`, the unit test `home_folders_become_a_tilde`, and telemetry's `an_upload_carries_no_home_path_address_or_email` (a home path, an IPv4 address and an `example.test` email; an address across the cut redacted whole; the full message opt-in; `minimal` as before).

Still open:
- When `from_report_full_message` is wired to a player choice, it needs its own consent flag, stated in the telemetry spec; it is not wired today (#937 review).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B5; record `reviews/done-sweep/PLAT-30.md`. Filed PLAT-35.

### PLAT-36 A seed from the system's entropy on every platform

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | PLAT-24 | done |

**Goal.** A game seeds a new run from the system's randomness with one call that works the same
on desktop and in the browser (`crypto.getRandomValues`), then keeps every draw on its seeded
`euc_math` streams. Asked for by a game that found no entropy source on wasm32.

**Read first.** `euc_platform`'s `lib.rs`; `euc_transport`'s `Cargo.toml` (getrandom with
`wasm_js` on wasm32 only); the determinism rule (README rule 7).

**Change.** `euc_platform/src/lib.rs` (or a new `entropy.rs`), `euc_platform/Cargo.toml`.

**API.**

```rust
pub fn entropy_seed() -> u64;
pub fn try_entropy_seed() -> Result<u64, EntropyError>;
```

**Steps.** `getrandom` (already in the workspace, MIT OR Apache-2.0) with `wasm_js` on wasm32
only. `entropy_seed` falls back to the time since the epoch mixed with a process counter when the
system source fails, and never panics. Its docs say it is for seeding a run outside the fixed
tick and must never be called from sim code.

**Tests.** `two_seeds_differ`; `try_entropy_seed_works_on_this_platform`; a `wasm_bindgen_test`
in the browser tests.

**Settings.** None.

**Done when.** `cargo test -p euc_platform`, the wasm tests, clippy (native and wasm32), fmt and
cargo-deny.

**Review.** No new crate; the function is not reachable from a sim crate's tick.

**Built.** As above, in `entropy.rs`. Tests: `two_seeds_differ`,
`try_entropy_seed_works_on_this_platform` and `two_fallback_seeds_differ`. The first two are
also `wasm_bindgen_test`s: `euc_platform` joins `xtask wasm-test`'s crates and both are in its
`REQUIRED` list, so they run on wasm32 in node, where getrandom reaches `crypto.getRandomValues`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 1: MARK; built in #1042 (`60ac98aa4`); no PR review: retro read and the platform review of the entropy source in the ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### PLAT-37 Touch as the pointer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24 | done |

**Goal.** On a phone or tablet, in the browser or natively, the first finger moves the cursor
and presses the primary mouse button, so `Client::cursor_canvas`, `euc_ui`'s pointer and a
game's tap-to-move work with touch and no game code. Asked for by a game whose every action had
to work by pointer, and which wrote its own page bridge for taps.

**Read first.** `winit_input.rs`, `euc_client`'s `input.rs` and `cursor_canvas`; `euc_input`'s
controls.

**Change.** `euc_platform/src/winit_input.rs`, `euc_client/src/input.rs`, and the canvas set up in
`euc_client/src/web.rs` (or the page `xtask web` writes) for `touch-action: none`.

**API.**

```rust
pub enum PointerKind { Mouse, Touch }
pub enum TouchPhase { Started, Moved, Ended, Cancelled }
pub enum RawInputKind { /* as now */ Touch { id: u64, phase: TouchPhase, x: f32, y: f32, primary: bool } }
impl RawInput { pub fn pointer_kind(&self) -> PointerKind; } // the kind that moved the cursor last
```

**Steps.** `WindowEvent::Touch` becomes a `RawInputKind::Touch` on `DeviceId::MOUSE`, every
finger with its id, so INPUT-19 can read several at once. `RawInput::push` makes the first finger
down the pointer: cursor to its position, then a left press; moved: cursor; ended or cancelled:
left release. Other fingers are not the pointer until the first lifts. A mouse event switches the
kind back. The page's canvas gets `touch-action: none` so the browser does not scroll or zoom
instead.

**Tests.** `a_tap_presses_and_releases_at_its_position`; `a_second_finger_is_ignored`;
`a_cancelled_touch_releases`; `mouse_after_touch_switches_the_kind`.

**Settings.** None.

**Done when.** `cargo test -p euc_platform -p euc_client`, clippy (native and wasm32), fmt, and
`xtask web --smoke`.

**Review.** No gesture recognition (pinch, long press): that is a later WP if a game asks.

**Built.** As above, with one change to the API: the emulation lives in `RawInput::push`
rather than in the window-event conversion, so every finger stays in the ring as a
`RawInputKind::Touch { id, phase, x, y, primary }` (INPUT-19 reads them) and anything pushed
by hand or replayed behaves the same. `raw_from_window_event` turns `WindowEvent::Touch` into one
(physical window pixels, like the cursor). `push` sets `primary` on the first finger down while
none is, and pushes that finger's position as `MousePosition` and its touch as a left press and
release: the touch first when it starts or moves, last when it lifts, so a reader can tell which
mouse events a finger made. A move or lift of a finger never seen down is kept but is never the
pointer. Losing focus cancels every finger still down (and so releases the press), as UI-17 does
for keys. `RawInput::pointer_kind` (and `euc_client::Input::pointer_kind`) is `Touch` from the
primary finger's first event until a mouse's motion, button or wheel. `Client::push_input` fits
a finger's position to the drawing size as it does the cursor's, so `Client::cursor_canvas` and
`euc_ui`'s pointer work with a finger. The client sets `touch-action: none` on the canvas it
takes (`web::take_touch`), and the page `xtask web` writes has it in its style too. Recordings
carry touches (`.mrec` event kind 11). Tests (`winit_input.rs`):
`a_tap_presses_and_releases_at_its_position`, `a_second_finger_is_ignored`,
`a_cancelled_touch_releases` (and focus loss), `mouse_after_touch_switches_the_kind`; the `.mrec`
round trip and fuzz corpus have a touch.

Still open:
- `xtask web --smoke` passed in the done sweep's base (sweep2-b-ruling row 2).
- Person check (carried to VER-23; sweep2-b-ruling row 2): a tap on the canvas on a real phone,
  and on a Windows touch screen, where the OS's promoted mouse events may also switch the
  pointer back to the mouse after each lift (see the VER-23 line).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 2: MARK WITH CARRY (VER-23: a tap on a real phone, and a Windows touch screen); built in #1045 (`e7c870d2f`); no PR review: retro read in the ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### PLAT-38 Page hidden, and no context menu over the canvas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24 | done |

**Goal.** A web game goes quiet and stops its clock when its tab is hidden, and resumes when it
is shown, with no game code; and right-click over the canvas reaches the game instead of the
browser's menu. Asked for by a game whose sound kept playing in a hidden tab and which binds a
right-button hold.

**Read first.** `euc_platform/src/page.rs`, `euc_client/src/web.rs`, the client's frame clock and
audio pause.

**Change.** `page.rs`, `web.rs`.

**API.**

```rust
pub enum PageEvent { Hidden, Shown }
pub struct PagePause; // new(pause_when_hidden), apply(PageEvent) -> Option<PageEvent>, paused(), frame_dt(dt)
pub struct PageWatch; // wasm32: start(canvas, context_menu, wake) -> Option<Self>, take() -> Vec<PageEvent>
impl Client { pub fn page_hidden(&self) -> bool; }
pub struct ClientDesc { /* as now */ pub pause_when_hidden: bool, pub canvas_context_menu: bool }
impl AudioEngine { pub fn set_output_paused(&mut self, paused: bool) -> Result<(), AudioError>; }
```

**Steps.** `visibilitychange` and `pagehide` raise `PageEvent`s; with `pause_when_hidden` (on by
default) the client pauses the audio engine and holds the tick clock while hidden, and the first
frame after shown does not catch up the hidden time. `contextmenu` on the canvas is cancelled
unless `canvas_context_menu`.

**Tests.** `hidden_pauses_audio_and_the_clock` (a fake page in node); `shown_does_not_catch_up`;
`the_context_menu_is_cancelled_over_the_canvas`.

**Settings.** None.

**Done when.** `cargo test -p euc_client`, the wasm tests, clippy (wasm32), fmt and `xtask web --smoke`.

**Review.** Native builds unchanged.

**Built.** `page.rs` has `PageEvent`, `PagePause` (the bookkeeping: repeats ignored,
`paused()` only with pausing on, `frame_dt` 0 while paused) and, on wasm32, `PageWatch`: the
document's `visibilitychange` (by `document.hidden`), the window's `pagehide` and `pageshow` (not
while still hidden) queue `PageEvent`s and call a `wake` callback; a `contextmenu` listener on the
canvas, in the capture phase, cancels the menu, or with `canvas_context_menu` stops the event
reaching winit's own listener (which would cancel it) so the browser shows its menu. Its listeners
go when it is dropped. The web runner makes a `PageWatch` once the game is made, with an
`EventLoopProxy` as `wake`, and applies the events in `user_event`, at once, since a hidden page
runs no animation frames; it no longer takes winit's `Occluded`, which also fires when the canvas
is merely scrolled out of view. A page opened in a background tab starts hidden. The client's
rule is `page_actions` (pure, tested natively): hidden mutes at once (as before) and, with
`pause_when_hidden`, pauses the sound output; shown undoes both and restarts the frame pacer,
and `begin_frame` takes `PagePause::frame_dt`, so the clock holds while hidden and the first frame
back is one step. Pausing the output needed `AudioEngine::set_output_paused` in `euc_audio`
(cpal's `pause`/`play`, which suspends and resumes a browser's audio context; nothing for an
engine without a device): a small addition outside the WP's named files. Tests:
`hidden_pauses_audio_and_the_clock` and `shown_does_not_catch_up` (`euc_client`, natively, on the
client's rule and frame pacer), `page_events_change_the_pause_once` (`euc_platform`), and the
browser tests `page::web_tests::hidden_and_shown_raise_page_events` and
`page::web_tests::the_context_menu_is_cancelled_over_the_canvas` on stand-in event targets in
node, both in `xtask wasm-test`'s `REQUIRED`.

Still open:
- `xtask web --smoke` passed in the done sweep's base (sweep2-b-ruling row 3).
- Person check (carried to VER-23; sweep2-b-ruling row 3): switching tabs in real desktop
  browsers (sound stops and comes back where it was, no jump in the game), a phone's home
  screen, and a right-button hold on the canvas; `set_output_paused` meets a real output there.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 3: MARK WITH CARRY (VER-23: hidden tabs and the right button in real desktop browsers, a phone's home screen); built in #1045 (`e7c870d2f`); no PR review: retro read in the ruling; its code-pin rows signed off (qa-lead, delegated); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### PLAT-39 A phone page keeps landscape in fullscreen

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | INPUT-19, PLAT-26 | done |

**Goal.** Filed by `reviews/done-sweep/sweep2-b-ruling.md` row 4 (INPUT-19), from INPUT-19's and
UI-23's Still open lists: a game played in a phone's browser that wants landscape asks the player
to turn the phone (UI-23's prompt) but cannot hold the screen there, so the page turns back when
the phone tips. Browsers allow `screen.orientation.lock` only while the page is fullscreen, which
the client already asks for on the player's gesture (PLAT-26). The prompt is drawn by `TouchUi`
or, in a 2D game without the UI, by `TouchCanvas`.

**Scope.**
- `ClientDesc::lock_landscape` (off by default): on wasm32, when the page enters fullscreen,
  `screen.orientation.lock("landscape")`; when it leaves, `unlock()`. A refusal or a browser
  without the API (Safari on iPhone) is caught and logged once, and the prompt stays the fallback.
- Native builds unchanged.

**Tests.** In node with a stand-in `screen.orientation` (as PLAT-38's page tests): fullscreen
locks, leaving unlocks, a rejected lock is caught and not retried every frame, a missing API is
skipped; all in `xtask wasm-test`'s `REQUIRED`.

**Done when.** The wasm tests, clippy wasm32, fmt and `xtask web --smoke`. Person check (VER-23):
on an Android phone in Chrome, fullscreen holds landscape when the phone is turned upright.

**Spec.** [platform.md](../../modules/core/platform.md) (the page); INPUT-19, UI-23, PLAT-26.

**Built.** As scoped. `euc_platform::page` gains `LandscapeLock` (bookkeeping on every target: `Lock` as the page enters fullscreen, `Unlock` as it leaves, nothing between, so a refused lock is asked again only at the next entry; off, it never asks) and, on wasm32, `PageOrientation`, which asks the page's `screen.orientation` (or a stand-in): `lock("landscape")` with the returned promise's rejection caught, a `lock` that throws caught, and a page without `screen`, `orientation` or `lock` skipped; each case logs one console warning for the page's life, and `unlock()` is called when there is one. `ClientDesc::lock_landscape` (off by default) builds it, and the client feeds it the page's fullscreen each frame beside `PageRequests::observe_fullscreen`; a native window ignores it. Tests: `page::tests::landscape_is_locked_in_fullscreen_and_unlocked_after` and `a_game_that_wants_no_landscape_asks_nothing` natively, and in node, in `xtask wasm-test`'s `REQUIRED`: `page::web_tests::fullscreen_locks_landscape_and_leaving_unlocks`, `a_refused_lock_is_caught_and_not_asked_every_frame` (a rejecting and a throwing `lock`, one warning) and `a_page_without_the_api_is_skipped` (no target, an object without `lock`, node's own page). `wasm-test ok: 40 tests passed`. The person check stays VER-23's, on an Android phone in Chrome; the touch page (VER-60) sets `lock_landscape`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 2: MARK WITH CARRY (VER-23: fullscreen holds landscape on an Android phone in Chrome; one warning and the prompt on an iPhone); built in #1060 (`23d3de38e`), reviewed in `reviews/p4w-pr1060-review.md` (APPROVE at `90c344ce7`, C1 to C7 met); in the base, `wasm-test ok: 40 tests` with the three node tests, the wasm32 clippy, fmt and the browser smoke (`xtask web --smoke`, WebGPU and WebGL2 against `web_2d.png`) pass; on main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the determinism step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0); main has since moved only by #1062 and #1068, which the ruling's base section covers, and the marking's gate ran the docs readers. Every dependency is `done`.

## Module rules for implementers

1. `pump_events` returns within its budget and never blocks on the OS queue.
2. The input thread does not take a lock the main thread holds.
3. `RawInputEvent.t_ns` and `now_ns` share one monotonic clock.
4. On ring overflow, motion may coalesce; buttons, keys and touch phases may not.
5. Crash-hook callbacks do not allocate, lock or format strings.
6. The public API exposes no `winit`, `libloading` or OS handle type except through `SurfaceHandle`.

### PLAT-40 File dialogs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PLAT-07 | todo |

**Goal.** Split from PLAT-07 by `reviews/plat07-ruling.md`. Open and save file dialogs that never
block the frame.

**Scope.** `rfd` 0.18 (MIT), default features off, `xdg-portal` on Linux (only `pollster`, no
async runtime; never gtk3 or gtk4), behind `window`, a wrapper of `euc_platform` and refused in
servers. `FileDialogs::request(FileDialogRequest) -> DialogTicket` and
`poll() -> Option<(DialogTicket, Option<PathBuf>)>`: a guarded worker thread on Windows and Linux,
the main thread through rfd's async dialog on macOS; in a browser an `<input type=file>` that gives
bytes, not a path, and saving as a download. Confirm with `cargo tree` that no async runtime
comes in; record the licence decision in AGENTS.md.

**Tests.** A request and a cancelled dialog poll back without blocking (a stand-in backend); the
server check refuses `rfd`; person check of an open and a save on each desktop.

### PLAT-41 Power and thermal on macOS, Android and in a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PLAT-07 | todo |

**Goal.** Filed by `reviews/plat07-ruling.md`. PLAT-07 reads power on Linux and Windows only.

**Scope.** macOS `NSProcessInfo.thermalState`, low power mode and IOPS power sources; Windows power
notifications instead of polling; Android's thermal status and battery; the browser's Battery API
where it exists. Same `PowerState`, `ThermalState` and `PowerEvent`.

**Tests.** Each decoder as a pure function, as `decode_power_status`; person checks on each device.

### PLAT-42 Paste in a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PLAT-07, PLAT-26 | todo |

**Goal.** Filed by `reviews/plat07-ruling.md`. In a browser `Clipboard::get_text` returns nothing,
since `navigator.clipboard.readText` asks the player each time.

**Scope.** Read the page's `paste` event on the canvas and hand its text to the client's
`ClipboardSync` as the paste shortcut's text.

**Tests.** In node with a stand-in `paste` event (as PLAT-38's page tests).

### PLAT-43 Mouse look when the mouse cannot be captured

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PLAT-26, INPUT-04 | review |

**Goal.** Filed from game feedback (round 2, entry 29). When a browser refuses the pointer lock (a
game inside another site's page, most often), the player looks around with a free mouse that turns
the view near the screen's edge, and the game knows, so it can show "click to play".

**Read first.** `euc_platform/src/page.rs` (`PageRequests`, `set_pointer_lock`);
`euc_client/src/client.rs` (`capture_cursor`, `cursor_captured`, `page_gesture`);
`euc_input/src/mouse.rs`.

**Change.** `euc_platform` (`page.rs`), `euc_input` (`src/edge_look.rs`), `euc_client` (`Client`,
`run.rs`), `input.settings.ron`, `docs/guide/input.md`.

**API.**

```rust
pub enum MouseLook { Off, Captured, NeedsClick, Free }
impl Client { pub fn mouse_look(&self) -> MouseLook; }
pub struct EdgeLook { pub edge: f32, pub deg_per_s: f32 }
impl EdgeLook { pub fn turn(&self, cursor: [f32; 2], size: [f32; 2]) -> [f32; 2]; }
```

**Tests.** A refusal before any click is `NeedsClick`, one during a click is `Free`; a lock granted
later is `Captured` again; refusals in the 2 s after Esc stay `NeedsClick`; the turn is 0 in the
middle, full at the edge and the same whatever the frame rate or the sensitivity; the refusal reaches
the page's bookkeeping in node, with and without a promise; replays of an edge look match.

**Settings.** `input.mouse.edge_look_speed` (degrees a second; 0 is off).

**Done when.** `cargo test -p euc_platform -p euc_input -p euc_client`; `xtask wasm-test`; `xtask ci`.

**Review.** A captured mouse behaves as before.

**Built (review).** As specified. A refused lock is heard once however many ways the browser says it,
and a browser without `requestPointerLock` no longer throws out of the click. The free cursor turns
nothing once it leaves the canvas, since the page then no longer knows where it is, and nothing for
a player whose last device is a pad. The Decision Maker approved this behaviour, the 2 s wait and the
setting's range and default.

Person check:

- A game in another site's iframe without `allow="pointer-lock"`, in Chrome, Firefox and Safari: the
  first click turns the mouse free, and the default edge speed is comfortable.

### PLAT-44 A 3D page draws fewer pixels on a phone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PLAT-26, SET-20 | review |

**Goal.** A phone's screen has two to three and a half pixels a point, and every pass at the canvas's
full size (glow, smoothing, tone mapping, the interface) pays for all of them. On a Pixel 6 the test
town took 44 ms a frame at 1080 by 2008 and 13 ms at half that on each side. Let a page draw its
canvas smaller and have the browser enlarge it.

**Built (review).**
- `plat.max_pixel_ratio`: the most pixels a point a 3D page draws at; 0, the default, is no limit, and
  Phone's is 1.75. `capped_pixel_ratio` applies it and `window_drawing_size` takes it.
- The client applies it only where it has a 3D world: a game with none keeps every pixel for its text
  and pixel art. A game with both (`ClientDesc::two_d_with_world`) is limited, and can set it to 0. It does nothing outside a browser, where a swapchain must match its window.
- `Client::scale_factor` and `ui_scale` follow it, so text and controls keep their size, and the
  cursor and fingers are moved onto the smaller drawing as they are for a canvas fitted to the GPU's
  largest texture.

**Tests.** `euc_platform`'s `a_pixel_ratio_is_capped_only_above_the_cap`; the phone page (VER-75) in a
browser.

**Measured on a Pixel 6** (Ollie, 2026-12-24; 412 by 915 points at 2.625, 90 Hz):

| Limit | Render scale | Canvas | Frames a second | Median ms | Slowest 5% ms |
|---|---|---|---|---|---|
| None | 0.5 | 1080 x 2008 | 23.5 | 44.2 | 44.7 |
| 1.75 | 0.5 | 720 x 1339 | 45.7 | 22.1 | 22.8 |
| 1.75 | 0.5, a later run | 720 x 1339 | 42.2 | 22.2 | 33.3 |
| 1.75 | 0.6 | 720 x 1339 | 36.8 | 22.4 | 33.4 |
| 2 | 0.5 | 823 x 1530 | 38.0 | 22.3 | 33.3 |
| 1.5 | 0.67 | 617 x 1147 | 40.9 | 22.2 | 33.4 |

**Decided (the Decision Maker, 2026-12-24, not Ollie).** 1.75 with render scale 0.5: the fastest
of these, and close to the unlimited picture. It gave 42 to 46 frames a second over two runs, evenly
paced in the first and with about one frame in seven a refresh late in the second. Why they differ is not
known; heat was not measured. The values were kept after the second run. Ollie noticed no blur on the phone. The
rules above stand.

**Before `done`.** An iPhone measured at 1.75 and 2: it has 3 pixels a point, so the value is
provisional there.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-45 Who made a pad

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-10 | review |

**Goal.** From a game's feedback list, entry 15. See INPUT-25.

**Built (review).** `PadMake` (`Xbox`, `PlayStation`, `Nintendo`, `Steam`, `Generic`) on `DeviceInfo::make`, from
SDL's vendor id, or from the name where only a name is given, as in a browser.

**Before `done`.** Real pads of each make, wired and wireless, and one behind Steam Input, which presents
itself as an Xbox pad.

**Tests.** `a_pads_make_is_told_by_its_name_or_its_vendor` in `euc_platform`.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-46 Stores while the game runs: a local stand-in and Steam

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | PLAT-02 | review |

**Goal.** From a game's feedback list, entry 1. Nothing talked to Steam while a game ran.

**Built (review).**
- `PlatformServices`, one trait: achievements, cloud files, a leaderboard's scores, the player's name, and
  news. `pump` is called once a frame and hands back `ServiceEvent`s, the overlay opening and closing among
  them. The game decides whether to pause.
- `LocalStore`, the stand-in, on every platform. It keeps its files outside the saves folder, and nothing in
  it is sent to Steam later.
- `steam::SteamStore`, behind the `steam` feature, off by default, 64-bit Windows, Linux and macOS. It opens
  the library Valve ships, which the game's developer puts beside the executable. Nothing of Valve's is in
  this repository. A missing library, client or licence, another version or another app id is a
  `ServiceError`, never a panic.
- `xtask check-server` refuses the feature in a shared or server crate.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** `reviews/plat46-steam-ruling.md`.

**Tests.** `services.rs`'s unit tests, and `tests/steam.rs` over a fake library the test builds. Tested against
a fake library only; never run against Steam. The callback ids, the packing of Steam's answers and which SDK
releases carry the interface versions named in `steam::SUPPORTED` come from public sources that Valve's own
pages do not confirm.

**Still open:**
- Person check: with app id 480 and the real library on Windows, Linux and macOS: start, unlock an
  achievement, write and read a cloud file, post and read a score, open and close the overlay, and start
  with Steam closed. Record SDK version and results.
- Person check: review of the Steam module's `unsafe` and declarations (platform and packaging specs, Human
  review required).

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-47 A store's tickets, add-ons, presence, lobbies and invites

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | PLAT-46 | review |

**Goal.** Players of an online game find each other through the store: they gather in a lobby, invite friends, press
"Join game", and prove who they are to a server or a service.

**Built (review).** `euc_platform::joining` holds what stores speak of, and `PlatformServices` gains the calls.
- Two calls where the outline had one: `session_ticket(server)`, good for one game server, and
  `sign_in_token(service)`, for an online service. Both answer later, and `take_back_ticket` ends one.
- `check_entitlement`, `set_presence`, `set_joinable`, `player_id`, and lobbies: make, join, find, leave, data,
  open or closed, members, invite, and the server to play on.
- `JoinTarget` is a server's id and address, with one text form that an invite carries. `JoinAsk::from_args` reads an
  invite from the command line. An invite is news; the engine never joins by itself.
- What strangers wrote is cut to length and stripped of control characters. Store ids and tickets never show in `Debug`.
- `messages()` is the store's small encrypted messages to and from a server.
- `LocalStore::in_town` with `LocalTown`, a stand-in for the store's servers, tickets and messages in one process. It
  has no lobbies.

**Tests.** `joining.rs`, `services.rs`, and `tests/steam.rs` over the fake library. Tested against a fake library only;
never run against Steam.

**Decided (the Decision Maker).** `reviews/steam-joining-ruling.md`.

**Still open.** Person checks, with PLAT-46's: with a real app id, invite a friend to a lobby, press "Join game" with the
game running and closed, own and not own an add-on, and read the presence text on a friend's list. Confirm with Valve's
terms or support that these messages are encrypted and name their sender truly.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-48 Ctrl-C and SIGTERM end a game that has SDL gamepads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-11 | review |

**Goal.** Entry 29. On Linux, a game built with the `gamepads` feature kept running after SIGTERM, and so after Ctrl-C.

**How it was seen** (2026-12-25, `f1cc84a3a` with PR 1186, Mesa's software Vulkan under Xvfb). `timeout 25 third_person`
sent SIGTERM at 25 s. The game was still drawing 290 s later and ended only on SIGKILL.

**Cause.** `SDL_Init` on the pad thread put handlers on both signals, which turn them into SDL's own quit event. The
engine never acts on that event.

**Built (review).** `SDL_HINT_NO_SIGNAL_HANDLERS` is set before `SDL_Init`, so both signals end the process as they do
without gamepads. The other choice was to pass SDL's quit event on as the window's close request. The hint was chosen
because it makes the two builds behave alike; a game that must save first can handle the signals itself.

**Tests.** `stop_signals_end_a_process_with_pads`: a child process with the pad thread running ends on SIGTERM and on
SIGINT.

**Later.** Check macOS too once PLAT-13 runs SDL there.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-49 What the engine reports is kept in a file

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | PLAT-01 | review |

**Goal.** Entry 26. A Windows release build has no console, so everything the engine said on stderr was lost.

**Built (review).**
- `euc_platform::report!` writes one line to stderr, to the run's file and to the game's hook. The client, the renderer,
  materials, terrain, packages and file reads use it where they used `eprintln!`.
- A window keeps the lines in `<program>.log` in the player's logs folder, or in `diag.log_dir`, which is now read. The
  file of the last run that reported something stays beside it as `<program>.previous.log`. A panic and the error a game ends with are written too. A run
  that reports nothing writes no file, and a file stops at 4 MB. `ClientDesc::log_file` turns it off.
- `ClientDesc::log_hook` hands each line to the game.
- A page and a screenshot run write no file.

**Tests.** `report.rs`'s unit tests: the file, the kept previous run, the hook, a full file.

**Before `done`.** A Windows release build started from Explorer, with a report in its file.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-50 Details with a score, boards made by the game, and the overlay's pages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-46 | review |

**Goal.** From a game's feedback list, what entry 1 still asked for: a run's details with its score, a board for each
day, and opening the store page.

**Built (review).**
- `post_score_with(board, score, details)`: up to 64 whole numbers (`MAX_SCORE_DETAILS`), kept with the player's best
  score and read back in `ScoreEntry::details`. More is `ServiceError::TooManyDetails`.
- `declare_board(board, order, display)`: the store makes a board it doesn't have when the board is first used, so a
  daily board needs no visit to the Steamworks site. `ScoreDisplay` says whether a score is a number, seconds or
  milliseconds. A board that exists keeps its own order.
- `open_overlay(OverlayPage)`: an app's store page, the achievements or the friends list. It says `Refused` when
  the overlay is not running, so the game can open a web page itself, and `Unsupported` in `LocalStore`.

**Limits.** Steam shows a board made this way on the community pages only once it has a Community Name on the
Steamworks site. Steam takes 10 scores in 10 minutes from one player: PLAT-51.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-7-ruling.md`.

**Tests.** `services.rs`'s unit tests, and `tests/steam.rs` over the fake library. Never run against Steam. Valve's
pages name the store flag but not its value; the engine passes 0 for "do not add to the cart".

**Before `done`.** PLAT-46's person check, with these three calls added.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-51 Scores inside Steam's limit, and the calls checked against its bindings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-50 | review |

**Goal.** What entry 1 still asked for: whether the calls match Valve's current library, and its limit on how often a
player can send scores.

**Built (review).**
- [Steam takes 10 scores in 10 minutes, one at a time](https://partner.steamgames.com/doc/api/ISteamUserStats). The
  eleventh now waits in `SteamStore` and goes when it may, in any 10 minutes, while the game pumps.
- `PlatformServices::scores_waiting()` gives how many wait and how long the next one has to.

**Checked by reading (2026-12-26).** The SDK's newest release is
[1.65, of 2026-07-23](https://steamcommunity.com/groups/steamworks/announcements/detail/678504885369439021). The bindings
generated from an SDK, [`steamworks-sys` 0.13.0](https://docs.rs/steamworks-sys/0.13.0), have all five versioned accessors
the engine calls, the same `InitFlat` results, the same score upload and the 4-byte packing on Linux. Valve's
[API overview](https://partner.steamgames.com/doc/sdk/api) says a client keeps answering older interface versions.

**Not checked.** That SDK 1.65's library still exports those accessors (one without them is refused by name at the
start), the packing on Windows, the store flag 0, and anything against Steam itself.

**Limits.** A score that still waits when the game closes is not sent; the game keeps it until it is answered. The
count starts again with the game, so Steam may refuse a score posted soon after a restart.

**Tests.** `scores_past_steams_limit_wait_their_turn`, over the fake library.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-8-ruling.md`.

**Before `done`.** PLAT-46's person check, with the SDK's current library, and 12 scores posted in a row.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-52 A held mouse button comes back when the mouse is captured again

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-05 | review |

**Goal.** From a game's feedback list, entry 44. A game lets the mouse go to show a page. A button held through it stayed up after
the page closed, until it was pressed again.

**Built (review).** The raw mouse thread keeps which buttons are down, from its own events on Linux and from Windows itself
(`GetAsyncKeyState`) there. When the raw input owns the mouse again, `RawInput` sends a press for each button that is still
down. Events that waited in the thread from before are dropped, so nothing is pressed twice.

A click that brings the window forward is not a shot. Buttons that are down as focus comes back are left out until each was
let go, also when the game captures the mouse in the same moment.

**Tests.** `capturing_the_mouse_again_presses_what_is_still_held`, the focus click included. By hand in Wine 9: a held button is
let go when the mouse is, pressed again when it is captured, and let go at the end.

**Limits.** On Linux only the unit test has run, not a real mouse. On Windows it has only run in Wine. Pages have a
different path, and carried on by themselves already.

**Decided (the Decision Maker, 2026-12-28, not Ollie).** `reviews/engine-feedback-12-ruling.md`.

**Before `done`.** On real Windows: hold both buttons, open and close a page, and both go on; click another window and back, and the click does not shoot.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-53 Input on time in Wine at a low frame rate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-05 | review |

**Goal.** From a game's feedback list, entry 45. In Wine, at 1 to 3 frames a second, mouse and keys came 10 to 20 seconds late.

**Cause.** Wine only fetches new input when a program's message queue is empty or after 200 messages. A client asks for the next
frame at once, so its queue always holds a paint message and never runs empty.

**Built (review).** `fetch_input()`, called once a frame before the next one is asked for. On Windows it asks for waiting input
without waiting (`MsgWaitForMultipleObjectsEx`, zero timeout), which makes Wine fetch it. Elsewhere it does nothing.

**Measured** (Wine 9, about 3 frames a second, 10 clicks). Before: none arrived in 25 seconds. After: all ten, each
within a frame, 10 to 278 ms.

**Limits.** No automatic test: it needs Wine and a window. Proton and real Windows are untried.

**Decided (the Decision Maker, 2026-12-28, not Ollie).** `reviews/engine-feedback-12-ruling.md`.

**Before `done`.** One run in Proton and one on real Windows, each with keys and clicks at a low frame rate.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-54 Steam for a dedicated server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | PLAT-47 | review |

**Goal.** A dedicated server that is known to Steam, listed there, and able to check its players' tickets.

**Built (review).** `steam::SteamServer`, behind the `steam-server` feature: sign in without a name or with the operator's
account token, the listing, messages (`StoreMessages`) and ticket checks (`TicketChecks`). It shares the unsafe layer with
`SteamStore` and nothing else. `xtask check-server` still refuses `steam` in a server, now also when another feature turns it
on. It is for a server's own process: one Steam in a process.

**Tests.** `tests/steam.rs` over the fake library. Never run against Steam.

**Decided (the Decision Maker).** `reviews/steam-joining-ruling.md`.

**Still open.** Person checks: with a real app id, start with and without an account token; see the server in the list; a
ticket passes, a ticket for another server does not, and closing the player's game says so. Review of the `unsafe` code.

**Spec.** [platform.md](../../modules/core/platform.md).

### PLAT-55 The store's list of servers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-47 | review |

**Goal.** A game's own server browser over Steam's list.

**Built (review).** `PlatformServices::find_servers`: the internet or the local network, by map, tags, room and players,
handed over in parts with each one's ping, at most 5,000. Steam's list wants a C++ object to call back; the engine gives it
one whose methods do nothing, and reads the list by asking once a pump.

**Tests.** `tests/steam.rs` over the fake library. Never run against Steam.

**Still open.** Person checks: the do-nothing object on Windows, Linux and macOS; whether a server with a closed query
port is listed. Favourites, history and a friends' list are not built.

**Spec.** [platform.md](../../modules/core/platform.md).
