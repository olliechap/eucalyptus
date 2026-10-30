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
- PLAT-05 (review): `RawMouseThread`, the mouse on its own thread through a lock-free ring
  (`raw_mouse.rs`), with Linux evdev and Windows Raw Input backends and a winit fallback.
- PLAT-06 (review): batched `submit_datagrams`/`poll_datagrams` (`sendmmsg`/`recvmmsg` on Linux,
  one call per datagram elsewhere) and dual stack, buffer sizes and DSCP in `UdpOptions`, through
  `socket2`.
- **Missing:** clipboard, file dialogs, macOS raw mouse, raw keyboard, GSO/GRO, `io_uring`, RIO,
  `SO_REUSEPORT`, power and thermal events, VFS mounts, consoles.
  Settings: 13 keys, 6 live.

## Work packages

### PLAT-01 `window` and `gamepads` features

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | — | review |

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
- `cargo tree -p euc_transport -e normal -i winit` and `-i gilrs` print nothing.
- `cargo tree -p euc_ecs -e normal`, `-p euc_physics`, `-p euc_nav` show none of `winit`, `gilrs`,
  `wgpu`, `cpal`.
- `cargo build --workspace` and `cargo test --workspace` still work.
- `cargo run -p xtask -- ci`.

**Review.** No `#[cfg(feature)]` that hides a whole subsystem a client needs; features gate only the
external dependency boundary (RFC-002 R7). The client and studio behave exactly as before.

### PLAT-02 In-process crash handler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | DIAG-02 | review |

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
with an alternate stack on Unix and a vectored exception handler on Windows. Pre-allocate every
buffer at install.

**Tests.** `crash_in_child_writes_report` (spawn the test binary as a child with an env var that makes
it segfault; the parent checks the report file); `panic_writes_report`.

**Done when.** Tests pass on Linux here and on Windows on Ollie's machine; `cargo run -p xtask -- ci`.

**Review.** A person reviews the signal path (module spec). No allocation, lock or formatting in the
handler.

Still open:
- The Windows half of Steps is agent work to build first: the vectored exception handler, a stack on
  Windows, and Windows cases in `tests/crash.rs`, which is `cfg(unix)` today (platform spec, Still
  to do). On Windows only the panic hook installs now, with an empty stack.
- Person check: once that is built, on Ollie's Windows machine, run `cargo test -p euc_platform
  --test crash`: an access violation and a panic in a child process each write one report that
  diagnostics' reader accepts, and the child still dies of the crash. A Windows run before then
  passes without testing a crash. Record the machine and the result here.
- Person check: a person reviews the signal path in `src/crash.rs`, as the platform spec's Human
  review required asks for the crash handler. From the handler's entry to the re-raise there is no
  allocation, lock or `fmt`, and only async-signal-safe calls. Every buffer and the alternate stack
  are made at install, and the default action is restored before the signal is raised again. A
  delegated reviewer's review can give it, as Ollie accepted for TRAN-01's wire format. Record the
  reviewer and the verdict here.

### PLAT-03 Hang watchdog

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | PLAT-02 | review |

**Goal.** If the main thread does not check in for `plat.hang_timeout_ms`, a watchdog thread writes a
hang report with every thread's last zone.

**API.** `pub struct Watchdog; impl Watchdog { pub fn start(timeout_ms: u32) -> Self; pub fn check_in(&self); }`

**Tests.** `watchdog_fires_after_timeout` (injected clock), `check_in_resets`.

**Settings.** The watchdog timeout key (add it if `platform.settings.ron` lacks one) is live when read.

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** The watchdog is one of README §8.2's allowed threads; say so in a comment.

### PLAT-04 Text input and IME

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | PLAT-01 | review |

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

### PLAT-05 Raw input thread and raw mouse on every OS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | PLAT-01 | review |

**Goal.** A dedicated input thread reads raw mouse and keyboard at device rate (up to 8 kHz) with
timestamps on the same clock as `now_ns`, so aim feels the same at any frame rate.

**Read first.** Module spec task slicing step 6, invariants 2 to 4.

**Steps.** Windows Raw Input on a message-only window first, then Linux evdev, then macOS IOHID.
Fall back to winit device events where a backend is missing, and report which is active.

**Tests.** `ring_never_coalesces_buttons` (property test with injected bursts); a manual check on
Ollie's Windows machine that a 1 kHz mouse fills the ring at about 1,000 events a second.

**Done when.** `cargo test -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** The input thread takes no lock the main thread holds.

**Built.** `RawMouseThread` (`raw_mouse.rs`) runs `euc-raw-input`. It hands events over through
`event_ring`, a lock-free single-producer single-consumer ring, so the thread takes no lock the
main thread holds, and its event path allocates nothing. It keeps a backlog of its own, allocated
once, while the ring is full; motion coalesces there and presses never do. Backends:
- Linux evdev, with the kernel's `CLOCK_MONOTONIC` event times mapped onto `now_ns`, and the
  buttons read back after `SYN_DROPPED` so a lost release is still sent.
- Windows Raw Input on a message-only window, stamped at read with `now_ns`, in MMCSS "Games".
  It compiles for `x86_64-pc-windows-msvc` but has not been run.
- Elsewhere, and wherever a backend cannot open, the client stays on winit device events, and
  `RawInput::mouse_backend` and `raw_mouse_error` report it.

`plat.mouse_raw` is now live (read at start, `restart: true`). The thread counts only while the
cursor is captured and the window has focus, and the client then skips winit's mouse events.
Still open:
- Person check: the manual 1 kHz check on Ollie's Windows machine, comparing press and release
  counts;
- macOS IOHID;
- raw keyboard;
- gamepads on the thread.

### PLAT-06 Batched UDP and socket options

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | review |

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
  `WSARecvFrom` filling in the byte count when it fails with `WSAEMSGSIZE`.
- For TRAN-02: the OS may round or cap buffer sizes (Linux doubles and clamps them), so making
  `net.socket_buffer_kb` live may need the effective sizes read back.

### PLAT-07 Clipboard, file dialogs, power and thermal events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PLAT-01 | todo |

**Scope.** Runtime clipboard and file dialogs behind the `window` feature; power and thermal state
with headless injection (`ThermalState::Serious`).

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
| P3b | L | PLAT-05, INPUT-06 | todo |

**Scope.** A backend that pushes `RawInputKind::PadMotion` for DualSense/DS4, Switch Pro/Joy-Con
and Steam Deck, through SDL3 (zlib) or hidapi, decided in the WP under the licence rules, with
gilrs kept for buttons and sticks or replaced. Per-sample device timestamps mapped to `now_ns`. On
ring overflow, the device's oldest `PadMotion` goes before any press (PLAT-D9). Handheld detection
for `GyroLook::handheld`. Turns the five motion rows (`input.gyro.mode`, `sensitivity`,
`aim_only`, `space`, `auto_calibrate`) live.

**Spec.** Platform "What to build" item 6 (gamepads), and input "Gyro".

## Module rules for implementers

1. `pump_events` returns within its budget and never blocks on the OS queue.
2. The input thread does not take a lock the main thread holds.
3. `RawInputEvent.t_ns` and `now_ns` share one monotonic clock.
4. On ring overflow, motion may coalesce; buttons, keys and touch phases may not.
5. Crash-hook callbacks do not allocate, lock or format strings.
6. The public API exposes no `winit`, `libloading` or OS handle type except through `SurfaceHandle`.
