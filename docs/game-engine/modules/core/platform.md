# Platform (`euc_platform`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_platform` (public API + desktop backends), `euc_platform_<console>` private backend crates (NDA repos), `euc_platform_crash` (out-of-process crash handler binary) |
| Depends on | [memory](memory.md), [math](math.md) |
| Used by | [runtime-kernel](runtime-kernel.md) (threads, timers, OS pump), [rhi](../rendering/rhi.md) (surfaces), [input](../gameplay/input.md) (raw input, haptics), [io-streaming](../assets/io-streaming.md) (file primitives), [scripting](../gameplay/scripting.md) (dynamic libraries), [diagnostics](diagnostics.md) (crash hooks, and the home-folder rule `home_dirs` and `home_to_tilde` for redaction, PLAT-35), [audio-engine](../audio/audio-engine.md) (`AudioDevice` output and microphone input), [transport](../networking/transport.md) (`NetSubmit` datagrams), [gameplay-framework](../gameplay/gameplay-framework.md) (save storage), [online-services](../networking/online-services.md) (store and console service primitives), editor and apps |
| Phase first needed | P1 (v1 desktop), raw high-poll by P3, first console by P5, v3 all platforms by P7 |
| Status | Design |

## Implementation status

**Done.** Window description and winit attributes, keyboard, mouse and gamepad events, a timer, and dynamic libraries. Gamepads came from gilrs inside this crate: discovery, hot-plug, buttons, sticks, triggers and dual-motor rumble (`HapticsCommand`); since PLAT-10 gilrs is the fallback behind `gamepads-gilrs` and SDL3 is the backend (below). `HapticsCommand` also carries trigger rumble (`TriggerRumble`) and adaptive trigger effects (`TriggerEffect` with a `PadTriggerEffect`: feedback, weapon or vibration) for backends that have them; the gilrs backend ignores both (INPUT-07). `RawInputKind::PadMotion` carries a pad's gyro and accelerometer sample for `euc_input`'s gyro look (INPUT-06); the SDL backend reports it (PLAT-10), and gilrs has no motion sensors. `RawInput` holds timestamped events (`RawInputEvent`, `now_ns`) in a ring sized by `plat.input_ring`, with device added and removed events, injection for tests and replay, and `drain_until`. winit events convert with `raw_from_window_event` and `raw_from_device_event`. Display settings (`DisplaySettings`) read `plat.window_mode`, `plat.monitor`, `plat.resolution` and `plat.refresh_hz`, list monitors and video modes, pick a mode, and apply to a window. `known_dir`, `read_file` and `write_atomic` give the save, config, cache and log folders and crash-safe writes. `DynLib::plugin_header` copies a library's C-layout `PluginHeader` static, and `DynLib::create_plugin` calls a Rust-ABI `fn() -> Box<T>` entry only once that header's magic, ABI version and build fingerprint equal the host's (SCRIPT-01); shadow copies are not built. Since SCRIPT-14 (done) the `PluginInstance` it returns leaks its library when dropped and unmaps it only in `PluginInstance::unload`, and `DynLib::is_loaded` asks the loader whether a library is mapped (`RTLD_NOLOAD`; Linux, Android and macOS).

**Done (server-safe features).** `winit` and the gamepad backends are optional behind the `window`, `gamepads` (SDL3, PLAT-10) and `gamepads-gilrs` (gilrs, macOS only since PLAT-11) features; `window` and `gamepads` are on by default. The workspace depends on `euc_platform` with default features off; `euc_client` and the studio turn `window` (and the client `gamepads` and, until PLAT-11, `gamepads-gilrs`) back on. Without `window`, every type stays (`DisplaySettings`, `MonitorInfo`, `KeyCode`, `RawInput`), and only the functions that touch a window go: `window_attributes`, `DisplaySettings::apply` and `window_attributes`, `monitors`, `KeyCode::from_winit` and the winit event conversions. Without `gamepads`, `RawInput` with `GamepadBackend::Native` runs headless and `backend_error` says the backend was not built; without `gamepads-gilrs`, the same holds for `GamepadBackend::Gilrs`. `xtask check-server` refuses `gilrs` and `sdl3-sys` in any server closure. So transport, gameplay and every other sim crate build without window or gamepad code (`xtask check-server`). The workspace takes winit with its default features off and lists them back except one: `wayland-csd-adwaita-notitle` replaces `wayland-csd-adwaita`, so Wayland client-side decorations keep their frame and buttons but draw no title text (mainly GNOME on Wayland; X11, Windows, macOS and compositors with server-side decorations are unchanged), and ab_glyph, the unmaintained ttf-parser (RUSTSEC-2026-0192) and its embedded OFL-1.1 font are not linked. A game or the studio that wants titled decorations turns on winit's `wayland-csd-adwaita` itself and carries the advisory in its own `deny.toml`.

**Done (portable UDP).** The portable `NetSubmit` path: `open_udp` binds a non-blocking `std` UDP socket (`UdpOptions` sets the TTL), and `PlatformUdp` sends and receives one datagram per call, reporting a full buffer as not sent and skipping Windows' ICMP `ConnectionReset` errors. Transport's `UdpIo` is built on it, so transport makes no socket calls itself.

**Done (batched UDP and socket options, PLAT-06, done).** `PlatformUdp::submit_datagrams(&[(SocketAddr, &[u8])])` sends datagrams in order and returns how many from the front went out (fewer means the send buffer filled; an error means the first could not be sent and nothing was). `poll_datagrams(&mut [DatagramBuf])` fills receive slots from the front without blocking and returns how many; a `DatagramBuf` has a fixed capacity, truncates longer datagrams and reports it (`truncated`, from `MSG_TRUNC` on Linux and `recvmsg`/`WSARecvFrom` flags through `socket2` elsewhere, so Windows' oversized-datagram error becomes a truncated datagram, for `recv_from` too). On Linux both use `sendmmsg`/`recvmmsg` in batches of 64 on the stack, so a call allocates nothing; elsewhere they make one `send_to`/`recv_from` per datagram with the same results. `open_udp` now builds the socket with `socket2` (MIT OR Apache-2.0, used only here), and `UdpOptions` adds `dual_stack` (an IPv6 socket that also carries IPv4; an IPv6 bind without it is IPv6-only on every OS, and IPv4 binds refuse it), `send_buffer` and `recv_buffer` in bytes, and `dscp` (0 to 63, set as `IP_TOS`, and `IPV6_TCLASS` on Linux, Android, macOS and FreeBSD; a dual-stack socket on Linux and Android sets both, since its IPv4 traffic takes the mark from `IP_TOS`). A dual-stack socket reports and addresses IPv4 peers as plain IPv4 addresses, mapping to and from `::ffff:a.b.c.d` itself. Tests: `batched_round_trip_loopback` (64 datagrams in order), `batches_longer_than_one_os_call_arrive_whole` (150), `falls_back_to_single_calls` (the portable path, run on every OS), `an_unsendable_datagram_stops_the_batch_at_its_index`, `long_datagrams_are_truncated_to_the_slot`, `options_reach_the_socket`, `bad_options_are_refused`, `dual_stack_sockets_talk_to_ipv4_peers_by_ipv4_address`, `ipv6_only_sockets_refuse_ipv4_peers` (both skip on machines without IPv6, unless `EUC_REQUIRE_IPV6=1`, and have not yet run on one) and `sockaddrs_round_trip_through_storage`. Transport does not use the batched calls yet (TRAN-02), and `UdpCaps`, `SocketId` and `DatagramOp` from the API sketch are not built: the socket is the handle, and GSO/GRO segment sizes wait for those backends.

**Done (crash handling).** `CrashHook::install(dir, build_id)` (PLAT-02) installs a panic hook and, on Unix, handlers for `SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE` and `SIGABRT` on an alternate signal stack. Each writes diagnostics' `CrashReport` JSON into `dir` (`report.json`, then `report-2.json` and on), with the signal number, the thread's name and the stack as return addresses; the panic report has the message and its location. Platform sits below diagnostics, so it writes the format itself and `tests/crash.rs` reads it back with diagnostics' reader. The signal path does not allocate, lock or use `fmt`: the report head, file names, scratch buffer and signal stack are made at install, and glibc's `backtrace` is warmed up there. After writing it restores the default action and raises the signal again, so the process still dies of it. One thread writes the report, the first into the handler: a thread that crashes while it is writing waits in the handler for that thread's raise to end the process, so the report is whole and the process dies of the signal the report names. The wait is bounded by `CONCURRENT_CRASH_WAIT_MS`, 5 s (a constant, not a setting), read once from `CLOCK_MONOTONIC`; past it the waiting thread raises its own signal, so a stuck writer cannot hang a crashed process. A second, different fault on the writing thread itself ends the process at once: every crash signal is blocked while the handler runs, so the kernel ends the process with a fault inside the handler rather than stacking a second handler frame on the signal stack, which on a thread with only the signal stack std made (8 KiB, a thread PLAT-20 did not guard) did not fit and died of `SIGSEGV` instead. Besides `backtrace`, the handler calls one more function POSIX does not list as async-signal-safe, `pthread_self`, which only reads the thread register on glibc, musl and macOS. The tests drive two threads into the handler through the `test-crash-gate` feature, which only dev-dependencies turn on and `xtask check-test-hooks` refuses in a normal build. `Watchdog` (PLAT-03) runs one platform thread that writes a `Hang` report, naming every thread's last zone from `mark_zone`, when the main thread has not called `check_in` for the timeout. It reports each stall once and the game keeps running; `Watchdog::with_clock` takes an injected clock for tests. Hang reports are written to `hang.json` to `hang-4.json`, never to a crash report's names, and a stall past that cap is only counted. The game client installs the hook and starts the watchdog from `plat.crash_handler` and `plat.hang_timeout_s` and checks in each frame; the kernel's loops call a `Heartbeat` each frame and networked tick and mark each phase's zone (PLAT-22, done). On Linux a report also names its modules: the executable (TELE-06), then every loaded shared library that has a GNU build-id, a game's plugins and the system's own (PLAT-17, done). Each has its file name without a folder, its GNU build-id read from the loaded image's `PT_NOTE`, its load bias (`dlpi_addr`) and the range of its executable segments. The list is gathered with `dl_iterate_phdr` at install, never in the signal handler, and built into the report's head. `refresh_crash_modules()` gathers it again and swaps in a new head through an atomic pointer; `DynLib` calls it after it loads and after it unloads a library. The handler reads the head with one acquire load and writes it straight to the file, then the body from its scratch buffer, so a long list cannot crowd out the frames; a replaced head is never freed, since a handler on another thread may be writing it, and a refresh that finds the same list keeps the head it has. A library loaded by code that does not call the refresh (a C library's own `dlopen`, a driver) is listed only after the next refresh; until then a frame inside it stays an absolute address. `gnu_build_id` is the note parser, and the packer reads files with the same one. macOS and Windows write no modules (PLAT-16, PLAT-15), and a Windows report's frames are absolute addresses from `RtlCaptureStackBackTrace` (PLAT-21), with no modules to map them (PLAT-15). `catch_expected` (RHI-30, done) is `catch_unwind` for a panic the caller may recover from: the panic hook holds that panic's report, `ExpectedPanic::recovered` drops it, and `resume` or a drop writes it, so a recovered GPU device loss is not counted as a crash. Under `panic = "abort"` the hook writes the report at once, since nothing can recover. A stack overflow is reported on every thread that has an alternate signal stack big enough for the handler (PLAT-20, done): `guard_current_thread()` gives the calling thread one of `CRASH_SIGNAL_STACK_BYTES` (64 KiB) below a `PROT_NONE` guard page, unless it already has an enabled one that big, and unmaps it when the thread ends; `spawn_guarded(builder, f)` starts a thread that calls it first, and `CrashHook::install` guards the installing thread the same way. Platform's pad, raw input and watchdog threads, IO's threads, RHI's PSO thread, UI's agent surface thread and audio's device callback (on its first call) are guarded; the kernel's job workers and play in editor's threads (KERN-42), transport's server IO threads (TRAN-39) and the MCP server's threads (MCP-39) start through `spawn_guarded` too (all three done). Under Miri `guard_current_thread` does nothing, since Miri delivers no signals (KERN-42). A thread made by foreign code has what its creator gave it: without the call, a fault other than an overflow is still reported, but an overflow cannot be delivered and the kernel ends the process of `SIGSEGV` with no report, so a game or library that owns such a thread calls `guard_current_thread` on it. On Windows both set a 64 KiB stack guarantee (`SetThreadStackGuarantee`) and record the thread's name for the report (PLAT-21).

**Built (the Windows crash handler, PLAT-21, done).** On Windows `CrashHook::install` also adds a vectored exception handler, first in line, and a C runtime `SIGABRT` handler. The handler writes a report for 14 fatal exception codes (access violation, in-page error, illegal and privileged instruction, stack overflow, integer and three floating-point traps, misalignment, array bounds, heap corruption, stack buffer overrun) with `"kind":{"Exception":code}` and passes every other code on, so unwinds and breakpoints never write one; `abort()` writes `{"Signal":22}`. Its own code allocates, locks and formats nothing: the buffers and UTF-16 report paths are made at install, the stack comes from `RtlCaptureStackBackTrace`, and the file is written with `CreateFileW` (`CREATE_NEW`) and `WriteFile`. The two-threads rule is the signal path's: the first thread in writes and passes the exception on, so the process dies of it; another waits up to `CONCURRENT_CRASH_WAIT_MS` and then ends the process with its own code. `guard_current_thread` there sets a 64 KiB stack guarantee (`SetThreadStackGuarantee`), so a stack overflow leaves the handler room, and records the thread's name for the report. A panic's report has a stack on Windows too. A vectored handler runs before a frame's `__try`, so a foreign library that handles its own access violation would get a false report; Worse, the first such report latches the handler's owner, so a later real crash on another thread waits `CONCURRENT_CRASH_WAIT_MS` and then calls `TerminateProcess`: a second handled first-chance exception ends a healthy process 5 s later. PLAT-29 moves the fatal codes to an unhandled-exception filter. `std::process::abort` and `__fastfail` raise nothing an in-process handler sees. Ollie ran the crash tests on x86_64 Windows on 2026-12-03 and all six passed; the exception path was reviewed (delegated, 2026-12-08): the handler allocates, locks and formats nothing of its own, but `CreateFileW` allocates its NT path from the process heap (PLAT-29).

**Done (text input and IME, PLAT-04).** `RawInputKind` carries typed text: `Char(char)` for each character a key press typed (after layout and dead keys; control characters stay key events), and `ImePreedit { id }` and `ImeCommit { id }` for the OS IME. Events stay small and `Copy`: an IME string lives in a side ring of the last `IME_TEXT_RING` (256) strings, read with `RawInput::ime_text(id)` and a preedit's cursor with `ime_cursor(id)`. `push_text`, `push_ime_preedit` and `push_ime_commit` add them; text is never motion, so a full ring never coalesces it away. With the `window` feature, `push_text_from_window_event` turns winit's key text and `Ime` events into them (leaving composition clears the preedit), and `set_text_input(window, on, area)` turns the IME on or off and places its candidate box beside the field. `euc_input` records text events (an IME event records its id, not the string) and gives them to no action.

**Done (raw input thread, PLAT-05, done).** `RawMouseThread` reads the mouse (motion, five buttons, both wheels) on a thread of its own, `euc-raw-input`, and hands events to the game through `event_ring`, a single-producer single-consumer ring of atomics, so the thread takes no lock the main thread holds; its event path allocates nothing either (the global allocator's leak sampling takes a lock), as `reading_allocates_nothing` checks, and the only step that allocates is evdev's hot-plug rescan every 2 s. `RawInput::pump` moves them into the main ring, where the overflow rules stay as they were. While the ring is full the thread keeps a backlog of its own (at most `BACKLOG_LIMIT`, 4,096, allocated once at full size), where motion merges into the newest queued motion of its control and presses never merge; its counters join `RawInput::stats`. Backends: Linux evdev opens every `/dev/input/event*` device with relative X and Y, switches it to `CLOCK_MONOTONIC` (`EVIOCSCLOCKID`; a device that refuses is left out), waits in `poll` on a poll set rebuilt only when a device comes or goes, sums motion up to each `SYN_REPORT`, on `SYN_DROPPED` discards the partial packet and at the next report reads the buttons back (`EVIOCGKEY`) so a release lost in the overflow is still sent (button events that read already took are skipped, since the state covers them), releases the buttons of a device that is unplugged, maps the kernel's event times onto `now_ns` and rescans every 2 s for hot-plug. Windows creates a message-only window registered for the mouse with `RIDEV_INPUTSINK`, waits in `MsgWaitForMultipleObjectsEx` with `MWMO_INPUTAVAILABLE`, reads with `GetRawInputBuffer`, then empties the thread's whole queue, reading any `WM_INPUT` in it with `GetRawInputData` before passing it on (so no packet is freed unread) and stamps each read with `now_ns` (`decode_raw_mouse` turns a packet into kinds, ignoring absolute motion), and joins MMCSS "Games". macOS has no backend yet. `plat.mouse_raw` (live, read when the client opens, so `restart`) turns the thread on (`RawInputDesc::raw_mouse`, `from_settings`; off by default in code, so headless runs start none). Where it cannot start, such as without permission to read `/dev/input`, `RawInput::mouse_backend` is `Window` and `raw_mouse_error` says why, and the client keeps using winit's events. The thread counts events only while the game owns the mouse: the cursor is captured (`set_mouse_captured`, which the client calls when it captures the cursor) and the window has focus (`set_window_focused`, which the client sets from `Window::has_focus` when it opens and on `WindowEvent::Focused` before the game's `focus`). When the game stops owning the mouse, what the thread already delivered goes into the ring, then a release for each button it left down; anything the thread hands over after that is dropped, so no press follows the release. Both backends read in the background, so without focus clicks in another app are dropped, not passed to the game. The client prints the active backend at start. While `raw_mouse_owns_mouse` is true, the client skips winit's mouse motion, button and wheel events, so none counts twice. Tests: `ring_never_coalesces_buttons` (200 seeded random bursts through an 8-slot ring with a slow consumer: every press arrives in order and the motion sum is kept), `ring_crosses_threads_in_order`, `ring_is_fifo_and_refuses_when_full`, `thread_reports_open_errors_and_delivers_events`, `evdev_reads_a_stream_on_the_raw_thread_with_its_event_times` (input events written into a pipe), `decoder_sums_motion_per_report_and_keeps_buttons_in_order`, `a_release_lost_in_an_overflow_is_sent_at_the_resync_and_unplugging_releases`, `losing_the_mouse_releases_the_buttons_the_thread_left_down`, `buttons_work_again_in_the_read_after_an_overflow`, `unplugging_a_device_releases_its_held_buttons`, `reading_allocates_nothing` (a counting allocator around pipe-fed reads that overflow the ring into the backlog), `the_evdev_ioctls_refuse_what_is_not_an_input_device`, `ioctl_numbers_match_the_kernel_headers`, `raw_mouse_packets_decode_in_order`, `raw_mouse_thread_feeds_the_ring_only_while_captured_and_focused` and `raw_mouse_reads_its_setting_and_reports_why_it_did_not_start`. The Windows backend is checked by compiling for `x86_64-pc-windows-msvc`, with its `RAWINPUT` layouts asserted at compile time, and has not been run. Limits: the keyboard stays on window events (focus and layout); evdev reads only relative-axis mice, so an absolute-only touchpad gives no mouse look while the cursor is captured; all mice are `DeviceId::MOUSE`; gamepads have a thread of their own since PLAT-10. The ring tests pass under Miri (a nightly toolchain, many-seeds over 8 schedules), run in review; the pinned toolchain has no Miri.

**Done (SDL3 gamepads and pad motion, PLAT-10, done).** Desktop gamepads come from SDL3 (`sdl3-sys` 0.7, SDL 3.4, Zlib), built from source with the joystick, HIDAPI and sensor subsystems only (`GamepadBackend::Native`, the `gamepads` feature; Linux and Windows). SDL owns each pad end to end: buttons, sticks, triggers, rumble and trigger rumble, and the gyro and accelerometer, with the SDL controller database's mappings. It runs on a thread of its own, `euc-pad-input` (MMCSS "Games" on Windows, joined through PLAT-05's helper), which is the only thread that calls SDL: it sets `SDL_HINT_JOYSTICK_THREAD` on Windows, calls `SDL_Init(SDL_INIT_GAMEPAD | SDL_INIT_SENSOR)`, pumps and drains SDL's whole event queue every 1 ms while a pad is open (every 50 ms otherwise), keeping the gamepad events and discarding the rest, and on shutdown stops every pad's motors, closes it and calls `SDL_Quit`. A process-wide flag allows one SDL backend per process; a second `Native` runs headless with "SDL gamepads are already open in this process". The thread hands the game `PadMsg`s (an event, a pad connected, a pad disconnected, by SDL instance) through its own `event_ring`, now generic over any `Copy` value, with a `RawSink`-style backlog and no ownership gate (pads deliver whatever has focus); a connecting pad's `DeviceDesc` goes on a `std::sync::mpsc` channel first. `RawInput::pump` drains it after the mouse thread's ring: it registers each pad with `connect`, so a reconnecting serial keeps its `DeviceId` (`SDL_GetGamepadSerial`, else the path, with the vendor and product), maps instances to devices, applies a disconnect after the pad's last events so the releases SDL sends on unplug arrive before `Removed`, and counts messages for unknown instances in `RingStats::dropped`. Sticks are -1 to 1 with up positive, triggers 0 to 1, button and stick times are SDL's event times by their age at the poll (each poll reads `SDL_GetTicksNS` and `now_ns` back to back). Motion: the gyro and accelerometer are turned on at connect where the pad has them (`DeviceInfo::motion`), and each gyro sample becomes one `PadMotion` with the accelerometer sample of the same device time in that poll, whichever SDL queued first, else the latest earlier one; SDL's units and axes are `PadMotion`'s. Sample times map the pad's `sensor_timestamp` onto SDL's clock by the smallest delivery offset of the last two seconds (two one-second buckets, restarted when the device clock goes back or jumps by over 100 ms; a pad without sensor times uses the event time), then onto `now_ns` by age, clamped strictly increasing per pad. Overflow (PLAT-D9): between merging motion and losing a press, the ring now drops the incoming device's oldest `PadMotion`, else the oldest in the ring, and an incoming `PadMotion` with none to give way is itself dropped, so a press is never lost for a sample (`RingStats::motion_dropped`); the ring and the pad backlog share one function for this order. `DeviceInfo::handheld` comes from a vendor and product table (the Steam Deck's built-in controls, `0x28DE:0x1205`; Steam Input's virtual pad, `0x28DE:0x11FF`, is `virtual_device` and not a handheld). Haptics go to the pad thread through a 64-command ring: `Rumble` and `TriggerRumble` become `SDL_RumbleGamepad` and `SDL_RumbleGamepadTriggers`, `Stop` both; `TriggerEffect` is accepted and logged, and is PLAT-12's. A full ring refuses the command with `PlatformError::Gamepad("haptics queue full")`, and it is not logged. gilrs moved behind `gamepads-gilrs` (`GamepadBackend::Gilrs`), and only the backend `RawInputDesc::gamepads` names starts; `RawInput::gamepad_backend` says which runs. `euc_client` builds both, asks for SDL, falls back to gilrs when SDL cannot start or is not built (macOS), and prints the backend at start. All SDL calls and the backend's `unsafe` are in `pad_sdl.rs`; the translation, pairing, clock, table and haptics mapping are pure Rust in `pad_map.rs`, tested without SDL. Tests: `pad_events_translate`, `gyro_and_accel_pair_into_one_sample`, `gyro_and_accel_pair_in_either_order`, `device_times_map_onto_now_ns` (100 ppm drift, a backwards device clock jump, and a 500 ppm slew over an hour within 1 ms), `a_zero_sensor_timestamp_uses_the_event_time`, `oldest_pad_motion_goes_before_any_press`, `pad_motion_never_coalesces`, `an_incoming_pad_motion_never_costs_a_press`, `unplug_releases_reach_the_game_before_removed`, `the_pad_backlog_keeps_presses`, `device_messages_are_never_lost`, `the_handheld_table_names_the_deck`, `a_full_haptics_ring_refuses_and_does_not_log`, `haptics_reach_the_pad_thread`, `haptics_map_to_sdl_arguments`, `one_backend_runs`, `a_second_native_backend_is_refused` and `sdl_starts_headless_on_linux` (SDL starts with no pads or display, and starts again after a clean shutdown); the tests that start SDL share one lock. Not yet: a run on a real pad (the person checks below), the Windows build (`sdl3-src`'s cmake needs an MSVC toolchain, so the Windows path is reviewed by reading), macOS (PLAT-13), adaptive trigger effects (PLAT-12), and removing gilrs (PLAT-11).

**Done (keys and pads on the input thread, PLAT-19, done).** Gamepads meet PLAT-19's goal through PLAT-10's pad thread (same `now_ns` timeline, presses never merge). Keys never coalesce in either ring: `ring_never_coalesces_keys` (the raw thread's ring and backlog) and `a_full_ring_merges_motion_and_keeps_key_order` (the game's ring). **Done (PLAT-32).** The game's ring never drops a key or button edge. When it is full with no motion to merge or drop, it drops the oldest key repeat (which changes no held state), else grows past its size (`RingStats::grown`), so no release is lost and no key is left held down. Only at `RING_GROWTH` (4) times its size does it drop its oldest event, counted in `dropped`. The pad thread's backlog keeps PLAT-10's rule (`a_full_ring_of_edges_keeps_every_release`, `a_full_ring_drops_repeats_then_grows_to_its_bound`). Keys still come from the window on every platform: Windows has no raw keyboard (no `RIDEV_INPUTSINK` for keys), and a Linux evdev keyboard waits on PLAT-31's measurement and conditions. Raw keys, when there are any, and the window's text and IME events are unordered relative to each other; nothing reads them as a pair (`euc_input` gives text to no action).

**Done (readiness waits and reuse-port, TRAN-02, done).** `PlatformUdp::wait_readable(timeout)` blocks until the socket is readable or the timeout passes, without receiving anything (`poll(2)` on Unix, `WSAPoll` on Windows, the timeout rounded up to whole milliseconds), for network IO threads only. `POLLIN`, `POLLERR` or `POLLHUP` counts as readable, so the next receive consumes a pending error (Windows reports an ICMP reset until it is read); a timeout or an interrupted wait is false. `UdpOptions::reuse_port` sets `SO_REUSEPORT` before bind on Linux and Android, where the kernel load-balances a group by 4-tuple, and fails with `Unsupported` elsewhere, since macOS and the BSDs send a port's traffic to one socket; `reuse_port_balances()` says which. `DatagramBuf::fill` writes a datagram into a slot, for in-memory IO and tests. `PlatformUdp::buffer_sizes()` reports the send and receive buffers the OS kept. `windows-sys` gains the `Win32_Networking_WinSock` feature. Tests: `wait_readable_wakes_for_a_datagram_and_times_out_without_one`, `reuse_port_lets_a_group_share_one_port` (one peer's datagrams land on one socket of the group, in order; `Unsupported` off Linux and Android) and `buffer_sizes_report_what_the_os_kept`. The Windows code is type-checked, not run. Transport starts its IO threads with `std::thread::Builder`; `spawn_thread` is not built. The crate's own UDP tests wait on `wait_readable` with a bounded count of waits, never on a wall-clock threshold (PLAT-28, done).

**Done (kernel drop counts and granted buffers, TRAN-27, done).** Rules: reviews/tran27-plan-review.md. `PlatformUdp::os_dropped()` is the socket's kernel drop count since it was opened, from `getsockopt(SOL_SOCKET, SO_MEMINFO)`'s `SK_MEMINFO_DROPS` (a full receive buffer, UDP memory pressure or a bad checksum), exact at the call, a burst's tail included; the kernel's wrapping 32-bit value is widened to u64 by a compare-and-swap on each read. `os_queued_bytes()` is the receive queue's kernel allocation (`SK_MEMINFO_RMEM_ALLOC`). Both are `Some` on Linux and Android and `None` on Windows, macOS and the BSDs, and on MIPS and SPARC, whose option numbers differ (`SO_MEMINFO` is defined here as 55, since `libc` exports it on neither OS). The one `unsafe` `getsockopt` reads into a stack array and the array is used only if the kernel filled it up to the drop count. The receive path (`recvmmsg`) is unchanged. `granted_buffer_sizes()` halves Linux's and Android's reported sizes so they compare with the request. Under the `test-net` feature, enabled only from dev-dependencies, `force_recv_buffer` sets `SO_RCVBUFFORCE` for benches. Tests: `kernel_drops_are_counted_per_socket_before_any_read` (an 8 KB buffer flooded with 2,000 datagrams: the count before any read equals sent minus received), `the_drop_count_widens_across_a_wrap`, `meminfo_is_read_only_when_the_kernel_filled_the_drop_count` (lengths 0, 4, 32, 36 and 40), `granted_buffer_sizes_are_comparable_with_the_request`, `a_forced_buffer_is_granted_or_refused`, and the ignored `bench_datagrams_per_buffer` (832 kernel bytes a small datagram on the test host, so a granted 2 MB holds 5,041).

**Done (save load with quarantine, PLAT-14, done).** `load_or_quarantine(path, parse)` reads a small save written with `write_atomic` and returns `Loaded::Read`, `Missing`, or `Quarantined` after renaming a file that does not parse to `<name>.bad`, so a player starts fresh and the broken file stays. The format is the caller's.

**Done (gilrs off Linux and Windows, PLAT-11).** gilrs is a macOS-only dependency of this crate until SDL runs there (PLAT-13); Linux and Windows builds link none and have no fallback, so SDL failing leaves gamepads off with its reason. The manual pad check PLAT-10 asked for did not run: Ollie has no gamepad and decided on 2026-11-13 to assume it is fine, so the SDL backend's behaviour on a real pad is still unverified. `libudev-dev` stays a Linux build requirement, now for SDL's device discovery.

**Done (a stop flag on SIGINT and SIGTERM, MCP-23).** `install_stop_signals()` installs handlers for `SIGINT` and `SIGTERM` (with `SA_RESTART`) that only store the signal's number in an atomic, and `stop_requested()` returns it as a `StopSignal` (`Interrupt` or `Terminate`, `number()` 2 or 15), so a long-running tool such as `net-soak` can close what it started and exit itself. Nothing else runs in the handler. On Windows it returns `PlatformError::Unsupported` with a message that says so, and the caller refuses to run. Tests in `tests/crash.rs`: `a_stop_signal_sets_the_flag`, and `a_crash_is_still_reported_with_the_stop_flag_installed` (a child that installs both the crash hook and the stop flag, then segfaults, still writes its crash report).

**Done (save size cap, PLAT-23, done).** `load_or_quarantine` reads at most `MAX_SAVE_BYTES` (16 MiB): a larger save is set aside as `.bad` unread, with the size as its reason, so a huge or corrupt file in the save folder cannot exhaust memory on every launch.

**Built (read queue, IO-07, done).** `ReadQueue` is the async half of the `PlatformFs` sketch for io-streaming: `submit_reads` of `ReadOp`s (an `Arc<File>`, offset, length, an owned buffer and a tag), `poll_completions` and `wait_completions` into `ReadCompletion`s, and `cancel` of reads not yet on the device. Backends: io_uring on Linux x86_64 and aarch64 (`reads_uring.rs`, raw `libc` syscalls, one ring per queue, `IORING_OP_READV`, no `SQPOLL`) and a portable one running positional reads on the polling thread; neither starts a thread. `ReadBackendChoice` (`Auto`, `Portable`, `Native`) and `native_available()` (probed once: setup, then a no-op through `io_uring_enter`). Short device reads are continued to the length or end of file, errors are OS error numbers, and dropping a queue waits for the reads on the device. Buffers are owned `Vec`s, not pinned page-aligned ones: unbuffered (direct) IO and registered buffers are not used yet. IOCP is IO-18; the blocking `PlatformFs` (`open`, `map`, `watch`) is not built.

**Done (crash and hang reports without the home folder, PLAT-30, done).** A panic report's message, and a hang report's message and frames, are written with the player's home folder (`HOME`, or `USERPROFILE` on Windows) as `~`, whole folder names only (`home_to_tilde`, `home_dir`); module names were already file names without folders, and signal and exception reports carry addresses. Telemetry's `CrashUpload::from_report` redacts the message (home folder, IP and email addresses, through diagnostics' `redact_text`) before it cuts it to `MAX_MESSAGE`, and redacts frames that are not module offsets; `from_report_full_message` is the opt-in that keeps the message as written. Hang reports upload the same way. `minimal` still sends no message. Tests: `a_panic_report_writes_the_home_folder_as_a_tilde`, `home_folders_become_a_tilde`, telemetry's `an_upload_carries_no_home_path_address_or_email`.

**Built (one home-folder rule, PLAT-35, done).** `home_dirs()` is the one home-folder rule for platform's crash and hang reports and diagnostics' redaction (and through it telemetry's crash uploads): `HOME` elsewhere; on Windows `USERPROFILE` then `HOME`, each also in its other spelling (`/c/Users/jo` for `C:\Users\jo` and the reverse), so an MSYS or Git Bash `HOME` does not miss the drive form. A root or empty value is left out and no form is listed twice (ASCII case aside on Windows). `home_dirs_from(windows, home, userprofile)` is the rule with the environment given; `home_to_tilde(text, homes)` takes the list, the longer home first where two start at the same place. `home_dir` is gone from both crates; diagnostics re-exports `home_dirs`, and its own copy of `home_to_tilde` and the capture log's plain replace both use platform's. Test: `windows_reads_both_home_variables_in_both_forms`, which runs on every host since the rule is pure; reading the real variables on a Windows runner is carried to VER-23.

**Done (the running-test record, VER-59, done).** `running_test::enter(name)` and `enter_this_thread()` record a running test in a fixed static table (64 slots, atomics, no allocation); on Unix the first record installs a fatal-signal hook that names the live tests on standard error with `write(2)` and chains to the action it replaced, and `CrashHook`'s handler writes the same lines (once per process) before its report. `euc_rhi`'s test devices, `euc_client`'s `Client::headless_for_test` and `euc_verify_harness`'s `#[euc_test]` use it; the faulting thread, the install race and Windows are VER-68.

**Built (clipboard, power and thermal, PLAT-07, review).** `Clipboard` (`clipboard.rs`, the `window` feature, arboard 3.7 with default features off) gets and sets text: `open()` fails cleanly without a display, `in_memory()` is the fallback, and in a browser `set_text` calls the page's `navigator.clipboard.writeText` (reading there is PLAT-42). `euc_client`'s `ClipboardSync` keeps the UI tree's clipboard and the system's in step: it reads the system clipboard only on the paste shortcut and writes when the tree's copy changes. `PowerMonitor` (`power.rs`) reports `PowerState { on_battery, battery_pct, saver }` and `ThermalState { Nominal, Fair, Serious, Critical }` as `PowerEvent`s on a change, reading the OS at most every `plat.power_poll_s` seconds: sysfs power supplies and thermal trip points on Linux, `GetSystemPowerStatus` on Windows, defaults elsewhere; `inject_power` and `inject_thermal` pin a value for headless tests. These are the types `PlatformEvent::Power` and `Thermal` will carry; the client polls each frame and logs changes. Ruling: `reviews/plat07-ruling.md`.

**Built (the screen-reader tree and bridge, UI-12, review).** Ruling: reviews/ui12-ruling.md. `a11y` holds the accessibility tree as plain data, built with no feature: `A11yNodeId`, `A11yRole` (moved here from `euc_ui_core`, with `Window` for the root), `AccessibilityNode` (id, role, name and label, value, range, checked, disabled, modal, live, bounds, actions and children), `A11yRect`, `A11yRange`, `A11yLive`, `A11yActions`, `A11yAction`, `A11yRequest` and `A11yUpdate`; the UI builds it (`euc_ui_core`'s `UiTree::accessibility_tree` and `A11yTracker`). The `accessibility` feature (`window` plus AccessKit: `accesskit` 0.25, MIT OR Apache-2.0, and `accesskit_winit` 0.34, Apache-2.0, without its defaults, on Windows, macOS and Linux) adds `to_accesskit` (an `A11yUpdate` as an AccessKit `TreeUpdate`, with the role mapping in the ui-runtime spec, the window's title naming an unlabelled root, the language on the root, and the toolkit on a full update) and `request_from_accesskit` (click, focus, increment, decrement, a numeric set-value and scroll-into-view; anything else, a non-finite value or another tree is `None`), on every target, so Linux tests run them. `ScreenReaderBridge` (with `window`) wraps AccessKit's adapter with direct handlers: activation raises a full-tree request and marks it active, actions are converted and queued behind a mutex, deactivation clears active; `new(event_loop, window, title)` must run before the window first shows, `inactive()` is the bridge to nothing, and `window_event`, `is_active`, `take_full_request`, `update` (`update_if_active`) and `take_requests` complete it. `ScreenReaderBridge::SUPPORTED` is true on Windows, macOS and Linux with the feature; elsewhere (the browser, and without the feature) the bridge is the same type and does nothing, so callers carry no `cfg`. `deny.toml` wraps `accesskit` and its adapters to this crate, and `xtask check-server` refuses `accesskit` in any server closure. Tests (`tests/a11y.rs`, feature `accessibility`): `updates_build_a_valid_accesskit_tree` and `partial_updates_apply` feed the conversion to `accesskit_consumer::Tree`, which panics on a malformed tree, and `requests_convert_from_accesskit`. The adapter code is checked by `cargo check -p euc_platform --no-default-features --features window,accessibility` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`, and has not run against a screen reader (UI-12's person checks).

**Built (the player's languages, UI-36, review).** `preferred_locales()` (`locale.rs`) gives the system's preferred languages as BCP-47 tags, most preferred first and each once: through `sys-locale` 0.3 with the `window` feature (Windows display languages, macOS preferred languages, `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` on Linux), and `navigator.languages` in a browser. A build without `window`, such as a server, gets an empty list and links no `sys-locale`; `check-server` and `deny.toml` hold that. `euc_ui` matches the list against a game's string tables. It is the first part of System settings (locale); the rest is not built. Ruling: `reviews/p5/parallel-batching-ruling.md`.

**Built (speech, UI-31, review).** Ruling: reviews/ui31-ruling.md. `speech` is menu narration's voice. The hook is plain and always built: `Utterance` (text, language, interrupt), `SpeechParams`, the `SpeechBackend` trait a console or game implements, `Speech` (a backend or nothing) and `screen_reader_running()`. No call blocks, fails or panics; blank text is dropped and text is cut at 1,000 characters on a word. The `speech` feature adds `Speech::system()`: SAPI 5 on Windows (the `windows` crate), `AVSpeechSynthesizer` on macOS (`objc2-avf-audio`), speech-dispatcher on Linux by its text protocol (SSIP) over its Unix socket with `std` alone, and the page's `speechSynthesis` in a browser. All of those crates were in the lock already. Windows and Linux speak on one `euc-speech` thread that exists only while a system voice does, behind a queue of eight: an interrupt clears it, a full queue drops its oldest, and a drop waits 200 ms at most. A voice that cannot start logs one warning. Untrusted text is escaped for each voice: XML for SAPI; for SSIP, dots at a line's start doubled, the text sent only after the server says it is reading data, and names and language tags reduced to letters, digits, `-` and `_`. `screen_reader_running` reads `SPI_GETSCREENREADER` on Windows (Narrator does not set it) and VoiceOver's state on macOS with `speech`; it is false on Linux and in a browser. TCP speech-dispatcher addresses are not supported. The SSIP tests run against a fake server; the Windows, macOS and browser voices are compiled and linted for their targets only, and none has been heard.

**Built (screen readers on Linux, UI-28, review).** Ruling: reviews/ui28-ruling.md. On Linux `accessibility` turns on AccessKit's Unix adapter (`accesskit_unix`, AT-SPI over D-Bus) with its `async-io` backend. It runs three threads that sleep while no screen reader is in use (README §8.2), and none with `ui.screen_reader` off. Its runtime is the one exception to "no async runtime in a client": `xtask check-server` passes `async-executor` and `async-io` only for a client crate and only when every path goes through `accesskit_unix` (`RUNTIME_EXCEPTIONS`), and `deny.toml` wraps each crate of the D-Bus stack to its parents there and denies the `tokio` backends. With no session bus the adapter's thread ends and the bridge stays inactive. Make one bridge for the window's life: AccessKit does not free a dropped adapter (AccessKit#877). `tests/a11y_linux.rs` (`no_session_bus_is_harmless`, `#[ignore]`: it needs a display and `dbus-run-session`) opens a window with a bridge with no bus, and with a bus that has no screen reader.

**Still to do.** GSO/GRO, `io_uring` and RIO datagram backends, IOCP file reads (IO-18), the macOS IOHID raw mouse, a Linux raw keyboard if PLAT-31's measurement shows a gain (never on Windows), a Windows run of the raw input thread at 1 kHz, file dialogs (PLAT-40), paste in a browser (PLAT-42), screen readers in the browser (UI-29), the fatal codes in an unhandled-exception filter instead of the vectored handler (PLAT-29) and the out-of-process handler that writes minidumps, crash hooks from other modules (so reports carry no log tail yet), power on macOS, Android and in a browser (PLAT-41), `PlatformEvent` itself, the virtual file system mounts, and console backends. The gilrs fallback needs `libudev` on Linux to build (only with the `gamepads-gilrs` feature) until PLAT-11 removes it; SDL needs cmake. Person checks for PLAT-10: a DualSense or Switch Pro gyro on Windows and on Linux (motion turns the view, buttons and rumble work, unplug and replug keep the device id); Steam Deck built-in controls report motion and `handheld`, recording whether Steam Input was off for the game; unplugging a pad while a button is held sends the release (Linux and Windows).

**Done (browser build, PLAT-24, done).** On `wasm32-unknown-unknown` the crate builds without sockets, dynamic libraries or the raw mouse and pad threads. `time` re-exports `web-time`'s `Instant` and `SystemTime` (std's own on native, the page's `performance.now()` and `Date.now()` in a browser), for client code that measures real time. Storage keeps each file as one entry in the page's local storage, keyed by its path under `known_dir`'s `/<app>/<folder>`: `read_file`, `write_atomic` (one `setItem`, so atomic) and `load_or_quarantine` (a damaged entry moves to `<path>.bad`) keep their signatures, so settings and saves persist in a browser with no change to their callers.

**Built (gamepads in a browser, PLAT-25, done).** On wasm32 with the `gamepads` feature, `GamepadBackend::Native` is the page's Gamepad API, polled once a frame in `RawInput::pump` on the page's one thread: pads with the standard mapping only (others are left out), buttons, triggers (0 to 1) and sticks (up positive) as the SDL backend reports them, `Added` and `Removed` with a vanished pad's held controls released before its `Removed`, event times from the pad's `timestamp` on the `now_ns` timeline, and a serial of its slot and id so a pad replugged into the same slot keeps its `DeviceId`. Rumble plays `dual-rumble` on the pad's `vibrationActuator` where the browser has one (`DeviceInfo::rumble` says so), and `Stop` resets it; trigger rumble and trigger effects do nothing there; nothing waits on the browser's promise. No motion. Chrome lists a pad only after one of its buttons is pressed.

**Done (the page, PLAT-26, done).** `canvas_drawing_size(css, ratio, max_side)` is the size a canvas or window draws at: its CSS size times the device pixel ratio, rounded, scaled down evenly (keeping its shape) so neither side passes the GPU's largest texture, at least 1 by 1; `window_drawing_size` applies it to a window (in a browser, to the canvas's `getBoundingClientRect` and `devicePixelRatio`), and the client sizes its view, swapchain and cursor by it. `page::PageRequests` keeps the fullscreen and pointer lock a game wants against what the page holds: a browser grants both only during a player's gesture, so what it refused is asked for again at the next click, touch or key press (Escape is none), pointer lock first, and a fullscreen the player left with Esc is not. On wasm32 `page::set_fullscreen`, `is_fullscreen`, `set_pointer_lock` and `pointer_locked` reach the browser and catch a refusal, so the console stays clean; the client's `capture_cursor` and new `set_fullscreen` go through them in a browser. There the client also mutes a hidden tab's sound at once and restarts its frame clock when the tab comes back. winit already keeps the page's keys (Tab, F5, arrows) from the browser while the canvas has focus.

**Built (fewer pixels on a phone, PLAT-44, review).** `plat.max_pixel_ratio` (no limit by default, 1.75 at Phone) is the most pixels a point a 3D game's page draws its canvas at; the browser enlarges it to its box. `window_drawing_size` takes the limit, `Client::scale_factor` and `ui_scale` follow it, and the cursor and fingers are moved onto the smaller drawing. A game with no 3D world and a native window are not limited.

**Built (saves in IndexedDB, PLAT-27, done).** In a browser the files live in IndexedDB (database `euc`, store `files`, keyed by path, values as bytes) behind a copy in memory, so the same calls stay synchronous. `open_web_storage(done)` opens it through browser events, loads every file, moves local storage's `euc:` entries (an earlier build's files) in, and calls `done`; the client's wasm32 `run` starts the game from that callback, and where IndexedDB cannot open, `done` gets `WebStorage::LocalStorage` and the PLAT-24 local-storage path stays. What a save promises there: `write_atomic` returns once the copy in memory holds the data, and its transaction (`durability: "strict"`) commits afterwards; the write is atomic and survives a reload once that transaction completes. Files still in flight when the page is hidden (`pagehide`), or whose transaction aborted, go into local storage synchronously, as far as it has room, and the next start moves them into IndexedDB; such a journal entry is removed only once a transaction as new as it has completed, so it never undoes a later save. A tab or browser crash before a transaction completes keeps the previous save. The open path is hardened (PLAT-34, done): the wait for IndexedDB is bounded by a timer (`OPEN_TIMEOUT_MS`, 10 s), after which the game starts on local storage and a late `success` closes the database and changes nothing; a `blocked` open is an error with its reason; on `versionchange` the database is closed, and after that or its `close` event every write goes to local storage with one warning, for the next start to move in; and the start warns once, naming the local-storage `euc:` entries that do not decode, which stay in place. One window is stated in `storage.rs` rather than closed: a crash after a newer transaction commits but before its `complete` event runs can bring back an older journal entry's value. A generation with each value would close it.

**Done (thread CPU clock, KERN-24, done).** `time::thread_cpu_ns()` is the calling thread's CPU time in nanoseconds: `clock_gettime(CLOCK_THREAD_CPUTIME_ID)` on Linux, Android, macOS and iOS, `GetThreadTimes` (kernel plus user) on Windows, `None` elsewhere (a browser). The kernel's server loop measures a tick's busy time with it.

**Built (held input released on focus loss, UI-17, done).** `RawInput` tracks every key and mouse button pushed as down; `set_window_focused(false)` pushes a release for each still down, once (buttons the raw input thread left down are released first, so none twice), so a key or button whose release went to another app does not stick for the UI or the action map.

**Built (a library's address span, SCRIPT-31, done).** `DynLib::image_range(symbol)` and `PluginInstance::image_range` give the span of the loaded image that holds an exported symbol: on Linux the `dl_iterate_phdr` record one of whose `PT_LOAD` segments holds it, from its lowest to its highest `PT_LOAD` (the crash handler's module walk, which now also records every `PT_LOAD`); on Windows `GetModuleHandleExW` and `K32GetModuleInformation`; `None` on macOS and under Miri. `create_plugin` also calls a link symbol, `fn(&'static L)` (`PluginSymbols::link`), with a value the caller passes, after the checks and before `create`, and refuses a library without it (SCRIPT-31: the host's code pin registry). `PluginInstance::into_library` drops the plugin value and returns a `PluginLibrary`, which leaks on a plain drop and unmaps only in its `unsafe fn unload`, so a host can check something between the two.

**Built (a seed from the system's entropy, PLAT-36, done).** `entropy_seed()` gives 64 bits from the OS source, or in a browser from `crypto.getRandomValues` (getrandom with `wasm_js` on wasm32), and falls back to the time mixed with a process counter rather than panic; `try_entropy_seed()` returns the error. It seeds a run outside the fixed tick; sim code draws from seeded `euc_math` streams.

**Built (touch as the pointer, PLAT-37, done).** `RawInputKind::Touch { id, phase, x, y, primary }` (`TouchPhase`: `Started`, `Moved`, `Ended`, `Cancelled`) carries every finger from winit's `WindowEvent::Touch` on `DeviceId::MOUSE`, in physical window pixels. `RawInput::push` makes the first finger down while none is the pointer (`primary`): its moves also become `MousePosition` and its touch a left press and release, so the cursor, `euc_ui`'s pointer and a game's tap-to-move work with a finger. Other fingers are reported but are not the pointer until it lifts. Losing focus cancels fingers still down. `RawInput::pointer_kind()` (`PointerKind::Mouse` or `Touch`) is what moved the cursor last. Recordings carry touches; the client sets `touch-action: none` on its canvas.

**Built (page hidden and the context menu, PLAT-38, done).** `page::PageEvent` (`Hidden`, `Shown`) and `PagePause`, the bookkeeping that says when a web game is paused (repeats ignored; the clock's `frame_dt` is 0 while paused). On wasm32 `PageWatch` turns `visibilitychange`, `pagehide` and `pageshow` into `PageEvent`s, queued and with a wake callback since a hidden page runs no frames, and cancels `contextmenu` over the canvas unless asked to let the browser's menu open. The client pauses its sound output and holds its frame clock while hidden (`ClientDesc::pause_when_hidden`, on by default) and restarts the clock when shown, so the hidden time is never caught up; `Client::page_hidden()` says whether the page is hidden.

**Done (landscape held in fullscreen, PLAT-39, done).** `ClientDesc::lock_landscape`: on wasm32 the page's `screen.orientation.lock("landscape")` as it enters fullscreen and `unlock()` as it leaves (`page::LandscapeLock`, `page::PageOrientation`); a refusal, a throw or a browser without the API (Safari on iPhone) is caught and logged once, and the game's turn-the-phone prompt stays the fallback. Native builds are unchanged.

**Built (mouse look when the mouse cannot be captured, PLAT-43, review).** `page::PageRequests::mouse_look` tells a game how the mouse turns its view: `MouseLook::Off`, `Captured`, `NeedsClick` or `Free`. A pointer lock refused outside a gesture says nothing; one refused during a gesture means `Free`, unless the page held the lock in the last 2 s (browsers refuse one for a little over a second after Esc). Each gesture still asks, and a grant gives `Captured` again. Refusals are heard from the request's promise, from the document's `pointerlockerror`, from a throw and from a browser without the call (Safari on iPhone), once each (`page::take_lock_refused`). Natively a window system that neither locks nor confines the cursor is `Free` too, asked again at each click and for the first frames the window has focus. `Client::mouse_look()` is what a game reads; the cursor stays visible unless it is really captured, and a free one turns the view near the screen's edges (`euc_input::EdgeLook`) while the window has focus, the cursor is over it and the player's last device is not a pad.

**Built (a phone's vibration, INPUT-23, review).** `RawInput::vibrate(pattern_ms)` calls the page's `navigator.vibrate` where there is one and keeps the last 64 patterns in `sent_vibrations`; natively it only keeps them.

**Built (stores while the game runs, PLAT-46, review).** `PlatformServices` with `LocalStore` on every platform, and `steam::SteamStore` behind the `steam` feature: achievements, cloud files, scores and the overlay. Tested against a fake library only; never run against Steam. **`PadMake`** (PLAT-45, review) says who made a pad.

**Built (a log file, PLAT-49, and stop signals, PLAT-48, review).** `report!` sends what the engine reports to stderr, to `<program>.log` in the logs folder and to `ClientDesc::log_hook`. SDL no longer catches SIGTERM and SIGINT, so both end a Linux game that has gamepads.

**Built (more of a store, PLAT-50, review).** `post_score_with` keeps up to 64 whole numbers with a player's best score, `declare_board` lets the store make a board when it is first used, and `open_overlay` opens an app's store page, the achievements or the friends list. Tested against the fake library only, as PLAT-46.

**Built (scores inside Steam's limit, PLAT-51, review).** Steam takes 10 scores in 10 minutes, so `SteamStore` keeps the rest and sends them when it may; `scores_waiting()` says how many wait and how long. The calls were compared with published bindings of the SDK, and never run against Steam.

**Built (held buttons after a page, PLAT-52, and input on time in Wine, PLAT-53, review).** When the raw input owns the mouse again it presses each button that is still down, except one that came with the click that gave the window focus. `fetch_input` asks Windows for waiting input once a frame, because Wine otherwise holds it back while frames follow each other at once.

**Built (finding and joining through a store, PLAT-47, PLAT-54 and PLAT-55, review).** `PlatformServices` gains tickets, add-on checks, presence, lobbies, invites and a search for servers, with their types in `euc_platform::joining`; `steam::SteamServer` (the `steam-server` feature) is Steam for a dedicated server: sign-in, listing, messages and ticket checks; `LocalTown` stands in for the store in one process. `euc_direct_join` (ONLN-34) joins players with them. Tested against a fake library only; never run against Steam. Ruling: `reviews/steam-joining-ruling.md`. Guide: [Find and join a game](../../../guide/joining.md).

## Purpose and scope

`euc_platform` is the only place in Eucalyptus that talks to the operating system (graphics APIs
aside, which belong to [rhi](../rendering/rhi.md)). It gives the rest of the engine one portable
interface for windows and swapchain surfaces, raw input devices, high-resolution time, threads and
core topology, file system primitives, dynamic library loading, crash capture, and power/thermal
state, across Windows, Linux (including Steam Deck-class handhelds), macOS and console backends.

Responsiveness starts here. Competitive input latency in 150-participant sessions needs raw mouse input at 1–8 kHz polling
with per-event hardware-close timestamps, gamepad reads off the main thread, and no OS message
queue stalls. GTA-scale streaming needs file primitives that go straight to the fastest OS paths.
Agents need the platform layer to be boring and identical everywhere, so everything above it can
be tested headless on Linux CI.

**In scope**

- `Platform` singleton: init/shutdown, OS event pump, capability queries, app lifecycle (focus, suspend/resume on consoles and handhelds).
- Windows: create/destroy, fullscreen modes (exclusive, borderless), DPI scaling, multi-monitor, cursor capture/confinement, IME and text input events, drag-and-drop.
- `SurfaceHandle`: raw window/display handles for [rhi](../rendering/rhi.md) swapchain creation.
- Raw input: keyboard (scan codes + key codes), mouse (raw deltas, high polling rate, absolute position), gamepads (XInput, DualSense/DualShock HID, Switch Pro, generic HID), touch and pen; `DeviceId` and hot-plug.
- Haptics output (`HapticsCommand`): rumble, HD haptics, adaptive triggers, light bars.
- High-resolution monotonic clock, precise sleep-until, timer resolution control.
- Threads and topology primitives: create named threads with stack size, affinity, priority/QoS class; CPU topology (P/E cores, cache groups); FP environment setup hook.
- File system primitives (`PlatformFs`): open/read/write with OS-native async handles (IOCP, io_uring, kqueue/dispatch), memory-mapped files, directory enumeration, file watching (for hot reload), user/save/cache directory locations.
- Save storage: the user save folder on PC, the platform save container and cloud sync on consoles and stores, committed atomically through `write_atomic`.
- Store and console service primitives per backend: sign-in token, achievement unlock, entitlement check, presence text.
- OS device and socket primitives (PLAT-D8): `AudioDevice` output and microphone input streams, and `NetSubmit` batched UDP datagrams.
- Dynamic libraries (`DynLib`): load, symbol lookup, unload; shadow-copy loading so a DLL can be rebuilt while loaded.
- Crash handling (`CrashHook`): signal/SEH handlers, minidump writing via an out-of-process handler, crash hooks registered by other modules.
- Power and thermal state: battery, AC, thermal throttling level, OS game-mode hints.
- OS memory notifications forwarded to [memory](memory.md).
- Misc: clipboard, message boxes for fatal errors, OS locale, system accessibility settings (reduced motion, high contrast, text scale).

**Out of scope (owned elsewhere)**

- Action mapping, dead zones, aim assist, input timestamps per tick: [input](../gameplay/input.md) (consumes `RawInputEvent`).
- IO scheduling, priorities, package format, decompression: [io-streaming](../assets/io-streaming.md) (built on `PlatformFs` async primitives).
- Swapchain creation, present modes, GPU devices: [rhi](../rendering/rhi.md) (consumes `SurfaceHandle`).
- The mixer, voices, DSP and what runs on the audio thread: [audio-engine](../audio/audio-engine.md). Platform owns only the `AudioDevice` primitive (PLAT-D8).
- Job scheduling and worker threads: [runtime-kernel](runtime-kernel.md) (uses platform thread primitives).
- Crash report upload and symbol server: [telemetry-liveops](../build-ops/telemetry-liveops.md); crash report content: [diagnostics](diagnostics.md) (`CrashReport`).
- Connections, reliability, encryption and the network IO threads: [transport](../networking/transport.md). Platform owns only the `NetSubmit` datagram primitive (PLAT-D8).
- Accounts, catalogues and server checks (achievement and entitlement definitions, cross-platform linking, the UGC catalogue): [online-services](../networking/online-services.md); packaging: [packaging-deployment](../build-ops/packaging-deployment.md).

## What to build

1. **`Platform` core**: init with `PlatformDesc`, backend selection at compile time (`cfg(target_os)`, console features), capability report (`PlatformCaps`), lifecycle events (focus, suspend, resume, low-power, quit request).
2. **Event pump**: `pump_events()` on the main thread drains OS messages into a lock-free `PlatformEvent` queue; never blocks; bounded time per call (stops after 2 ms and resumes next frame) to protect frame pacing.
3. **Windows**: `Window` create/destroy/resize/move, modes (windowed, borderless fullscreen, exclusive fullscreen), DPI and scale-factor events, monitor enumeration with refresh rates and HDR capability, cursor visibility/confinement/relative mode, IME composition events, file drop, minimum frame latency hints.
4. **`SurfaceHandle`**: raw display + window handles (`raw-window-handle` compatible) and console surface tokens; lifetime tied to the window with explicit invalidation events (surface lost on minimise/resume).
5. **Raw input thread**: dedicated high-priority thread (on platforms where input arrives via OS messages, a hidden message-only window) that reads the raw mouse (Windows Raw Input with `RIDEV_INPUTSINK` buffering via `GetRawInputBuffer`; Linux evdev/libinput; macOS IOHID/GameController) and pushes timestamped `RawInputEvent`s into a ring. The keyboard is not read there on Windows: `RIDEV_INPUTSINK` and `RIDEV_EXINPUTSINK` would deliver keys typed into other apps, so no keyboard is ever registered with either, and Windows keys stay on window messages (`reviews/p4m-plat19-plan-ruling.md`). A Linux evdev keyboard is a player opt-in only if PLAT-31's measurement shows a gain.
6. **Gamepads**: XInput and Windows.Gaming.Input on Windows, evdev/SDL-class mappings on Linux, GameController on macOS, HID drivers for DualSense (including adaptive triggers and HD haptics) and Switch Pro; gamepad state polled at up to 1 kHz on the input thread; mapping database for generic HID pads.
7. **`DeviceId` registry**: stable IDs per device for the session, reconnect matching by serial/path, hot-plug events, per-player assignment hints for split-screen.
8. **Haptics (`HapticsCommand`)**: rumble (dual motor), trigger rumble, HD haptics (audio-rate waveforms on DualSense), adaptive trigger effects (resistance, weapon, vibration), light bar/player LEDs; command queue consumed by the input thread.
9. **Clock and timers**: `now_ns()` from the best monotonic source (QPC, `CLOCK_MONOTONIC_RAW`/`clock_gettime`, `mach_continuous_time`), calibrated so raw input timestamps and engine time share one timeline; `sleep_until(ns)` using high-resolution waitable timers on Windows and `clock_nanosleep` on Linux with spin finish.
10. **Thread primitives**: `spawn_thread(desc)` with name, stack size, affinity mask, priority class (`RealTime`, `High`, `Normal`, `Low`) and QoS mapping (Windows MMCSS "Games"/"Pro Audio", macOS QoS classes, Linux `SCHED_FIFO` when permitted); `CpuTopology` with P/E core and L3 group detection.
11. **`PlatformFs`**: file open/read/write/stat, async read submission (`submit_reads`) using IOCP/io_uring/dispatch IO with completion polling, unbuffered/direct IO flags, memory mapping, directory listing, atomic file replace (saves), well-known directories, file watching (ReadDirectoryChangesW, inotify, FSEvents) with debouncing.
12. **`DynLib`**: load with shadow copy (copy to a temp path first so the original can be rebuilt), `symbol<T>` lookup, explicit unload with a "no live references" contract checked by [scripting](../gameplay/scripting.md), PDB/debug-info handling so debuggers and profilers resolve symbols after reload.
13. **Crash handling (`CrashHook`)**: in-process handlers (SEH vectored handler, POSIX signals on an alternate stack, Mach exception ports) that hand off to an out-of-process handler (`euc_platform_crash`) which writes the minidump; `CrashHook` callbacks registered by other modules add annotations (current tick, map, last `BudgetReport`) via a pre-allocated buffer; hang detector watchdog thread.
14. **Power and thermal**: battery/AC, thermal state (nominal, fair, serious, critical), OS game-mode and performance-mode hints, per-platform callbacks; feeds dynamic quality in [post-upscaling](../rendering/post-upscaling.md) and the frame cap.
15. **System settings**: locale, reduced-motion, high-contrast, text scale, colour-blind OS filters (where exposed) for [ui-runtime](../gameplay/ui-runtime.md).
16. **Headless backend**: no windows, synthetic input injection, deterministic fake clock option; used by servers, CI and agents.
17. **Agent surface**: list windows/monitors/devices, inject raw input, simulate device hot-plug, focus loss, suspend/resume and thermal states; trigger test crashes in sandboxes.
18. **Conformance suite**: one test suite run against every backend (desktop, headless, each console) so behaviour is identical.
19. **Save storage**: `KnownDir::Saves` on PC; the platform save container on consoles and stores, with its cloud sync; every commit goes through `write_atomic` so a crash leaves the previous save. Callers ([gameplay-framework](../gameplay/gameplay-framework.md) `SaveGame`, [player-settings](../gameplay/player-settings.md)) pass bytes; they never see the container.
20. **Store and console services**: per backend, a sign-in token, achievement unlock, entitlement check and presence text, behind one portable API. Definitions and server checks stay in [online-services](../networking/online-services.md).

## How it works

### Backend structure

```text
euc_platform (public API, portable types)
 ├── backend/windows   Win32 + Raw Input + XInput/WGI + IOCP + SEH
 ├── backend/linux     Wayland (X11 fallback) + evdev/libinput + io_uring (epoll fallback) + signals
 ├── backend/macos     AppKit + IOHID/GameController + dispatch IO + Mach exceptions
 ├── backend/headless  no windows, injected input, fake or real clock
 └── backend/<console> in private crates euc_platform_<console>, same trait, NDA SDKs
```

Each backend implements one internal `Backend` trait; the public `Platform` type dispatches
statically (one backend per build target, no dynamic dispatch on hot paths). Desktop v1 uses
`winit` for windows and events behind this trait; input, timing, file IO and crash handling are
in-house from the start because they are latency- or reliability-critical.

### Threads owned by platform

| Thread | Priority | Job |
|---|---|---|
| Main (owned by kernel, pumped here) | High | OS message pump for windows; must stay responsive |
| Raw input (`euc-raw-input`) | High / MMCSS "Games" | Raw mouse (later keyboard) reads and timestamps |
| Pad input (`euc-pad-input`, PLAT-10) | High / MMCSS "Games" | SDL3 gamepad and motion-sensor reads, timestamps, haptics output |
| File watcher | Low | Debounced change notifications (dev builds only) |
| Crash watchdog | Low | Hang detection (main thread heartbeat) |
| Out-of-process crash handler | Separate process | Writes minidumps when the game crashes |

These are the platform exceptions to the "all parallel work is kernel jobs" rule (README §8.2).

### Input path and timestamps

```mermaid
sequenceDiagram
    participant HW as Mouse / pad (1-8 kHz)
    participant OS as OS driver
    participant IT as Raw input thread
    participant RB as RawInputEvent ring (SPSC)
    participant IN as euc_input (InputSample phase)
    HW->>OS: report
    OS->>IT: raw event (WM_INPUT buffer / evdev / IOHID)
    IT->>IT: timestamp = OS event time mapped to engine clock
    IT->>RB: push RawInputEvent {device, kind, value, t_ns}
    IN->>RB: drain all events up to sample deadline
    IN->>IN: build InputFrame with sub-tick timestamps
```

- **Timestamps**: where the OS provides an event time (evdev `input_event.time`, IOHID
  timestamps), it is converted to the engine clock; on Windows Raw Input (no per-event timestamp)
  the input thread stamps at read time with `QueryPerformanceCounter`, reading in a tight
  `GetRawInputBuffer` loop woken by `MsgWaitForMultipleObjects`, which keeps error under ~0.1 ms.
- **Ring**: single-producer single-consumer ring of 16,384 events (enough for 2 s of 8 kHz mouse
  input); on overflow the oldest motion events are coalesced, never button events. The game's
  ring grows rather than drop a key or button edge, up to four times its size (PLAT-32).
- **Why a dedicated thread**: if the main thread is busy for 5 ms, a main-thread-only design either
  loses sub-frame ordering or delays input by a frame. The input thread keeps sample times true so
  [input](../gameplay/input.md) and netcode can place shots at the correct sub-tick time.
- **Gamepads** are polled (XInput, HID reports) at the device's rate up to 1 kHz on their own thread,
  `euc-pad-input` (PLAT-10); state changes become events.

### Clock

`now_ns()` returns nanoseconds on one monotonic timeline shared by input timestamps, the kernel's
`EngineTime`, latency markers and audio clock correlation. On Windows QPC frequency is read once;
on Linux `CLOCK_MONOTONIC` is used (not `_RAW`, which is slower via vDSO on some kernels; drift vs
`_RAW` is irrelevant at frame scales). `sleep_until` uses a hybrid strategy: OS high-resolution
timer to ~0.5 ms before the deadline, then spin with `pause`/`yield` instructions. The kernel's
pacer and server tick loop depend on this for their jitter budgets.

### File system primitives

`PlatformFs` exposes two levels:

1. **Simple blocking API** for tools, config and saves (never called on the main thread or from
   `Tick` systems; a debug check asserts this).
2. **Async submission API** used by [io-streaming](../assets/io-streaming.md): `submit_reads(&[ReadOp])`
   queues reads into the OS queue (io_uring SQEs, IOCP overlapped reads, dispatch IO) and
   `poll_completions(&mut Vec<Completion>)` drains results without blocking. Buffers are provided
   by the caller (pinned, page-aligned for unbuffered IO). Priorities, deadlines and decompression are
   above this layer. GPU-direct paths (DirectStorage-class) are exposed as an optional capability
   (`PlatformCaps::gpu_direct_io`) with a handle io-streaming passes to [rhi](../rendering/rhi.md).

Saves use atomic replace (write temp, fsync, rename / `ReplaceFileW`) so a crash never corrupts a save. On consoles and stores `write_atomic` under `KnownDir::Saves` commits into the platform save container, which owns cloud sync.

### Dynamic libraries and hot reload

`DynLib::load_shadowed(path)` copies the library (and its PDB on Windows, with the PDB path in the
binary patched or the copy named uniquely) into `cache/hot/<n>/`, then loads the copy. The build
can overwrite the original while the copy is loaded. [scripting](../gameplay/scripting.md) owns the
reload protocol (snapshot state, unload, load, restore); platform guarantees that `unload` happens
only when the `DynLib` value and every `Symbol` borrowed from it are dropped (enforced by lifetimes).

### Crash handling

```text
 game process                                     crash handler process (euc_platform_crash)
 ┌──────────────────────────────────────┐        ┌────────────────────────────────────┐
 │ SEH / signal / Mach handler          │  pipe  │ waits on shared event               │
 │  1. write annotations from CrashHooks│ ─────► │ 2. suspends game, writes minidump   │
 │     into preallocated 64 KB buffer   │        │ 3. writes annotations + log tail    │
 │  3. wait (≤ 10 s) then terminate     │        │ 4. hands file to telemetry uploader │
 └──────────────────────────────────────┘        └────────────────────────────────────┘
```

- Out-of-process dumping (Crashpad/Breakpad design) is robust when the crashing process's heap is
  corrupted. The in-process part does no allocation and takes no locks.
- `CrashHook`s are registered at startup and write into a pre-sized annotation buffer; they must be
  async-signal-safe (plain copies of pre-formatted data). [diagnostics](diagnostics.md) uses this to
  attach the last log lines, current tick and memory report; it owns `CrashReport` assembly.
- A watchdog thread checks the main thread heartbeat (updated each frame by the kernel); no
  heartbeat for 10 s (configurable) produces a hang dump without killing the process.

### Power and thermal

Backends poll or subscribe to OS power/thermal state (Windows power notifications, Linux
`/sys/class/power_supply` and thermal zones, macOS `ProcessInfo.thermalState`, console SDK
callbacks) and publish `PlatformEvent::Power`/`Thermal`. The engine reacts above this layer:
frame cap and dynamic resolution lower on `Serious`, background streaming throttles on battery.

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Platform ----------
pub struct Platform { /* backend state */ }

pub struct PlatformDesc {
    pub app_name: &'static str,
    pub headless: bool,
    pub crash_handler: CrashHandlerMode,   // OutOfProcess, InProcess, Disabled
    pub raw_input: bool,                   // false for servers
}

impl Platform {
    pub fn init(desc: PlatformDesc) -> Result<Platform, PlatformError>;
    pub fn caps(&self) -> &PlatformCaps;
    /// Main thread only. Bounded: returns after at most `budget` even if events remain.
    pub fn pump_events(&mut self, budget: Duration, out: &mut Vec<PlatformEvent>);
    pub fn now_ns(&self) -> u64;
    pub fn sleep_until(&self, deadline_ns: u64);
    pub fn cpu_topology(&self) -> &CpuTopology;
    pub fn spawn_thread(&self, desc: ThreadDesc, f: impl FnOnce() + Send + 'static) -> Result<ThreadHandle, PlatformError>;
    pub fn set_current_thread_affinity(&self, mask: CoreMask) -> Result<(), PlatformError>;
    pub fn fs(&self) -> &PlatformFs;
    pub fn input(&self) -> &RawInput;
    pub fn create_window(&mut self, desc: WindowDesc) -> Result<Window, PlatformError>;
    pub fn monitors(&self) -> Vec<MonitorInfo>;
    pub fn power_state(&self) -> PowerState;
    pub fn system_settings(&self) -> SystemSettings;
    pub fn accessibility_hints(&self) -> AccessibilityHints;
    pub fn register_crash_hook(&self, hook: CrashHook) -> CrashHookId;
    pub fn heartbeat(&self);                // called by the kernel each frame
}

pub struct PlatformCaps {
    pub os: OsKind, pub os_version: String,
    pub raw_mouse: bool, pub max_mouse_poll_hz: u32,
    pub async_io: AsyncIoKind,             // IoUring, Iocp, Dispatch, Epoll, Console
    pub gpu_direct_io: bool,
    pub large_pages: bool,
    pub hdr_display: bool, pub vrr_display: bool,
    pub haptics: HapticsCaps,
}

/// OS hints. `None` means the platform does not say. [Player settings](../gameplay/player-settings.md) reads this once, at first profile create.
pub struct AccessibilityHints {
    pub reduced_motion: Option<bool>,
    pub high_contrast: Option<bool>,
}

pub enum PlatformEvent {
    Window { window: WindowId, event: WindowEvent },
    DeviceAdded(DeviceInfo), DeviceRemoved(DeviceId),
    Lifecycle(LifecycleEvent),             // FocusGained, FocusLost, Suspend, Resume, QuitRequested
    Power(PowerState), Thermal(ThermalState),
    Memory(OsMemorySignal),                // forwarded to MemorySystem::os_signal by the kernel
    FileChanged { path: PathBuf, kind: FileChangeKind },
    Text { window: WindowId, text: SmallString },   // IME / text input
}

// ---------- Windows and surfaces ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WindowId(u32);

pub struct WindowDesc {
    pub title: String, pub size: UVec2, pub mode: WindowMode,
    pub resizable: bool, pub monitor: Option<MonitorId>,
}
pub enum WindowMode { Windowed, BorderlessFullscreen, ExclusiveFullscreen { refresh_mhz: u32 } }

pub struct Window { /* id, backend handle */ }

impl Window {
    pub fn id(&self) -> WindowId;
    pub fn surface(&self) -> SurfaceHandle;
    pub fn inner_size(&self) -> UVec2;            // physical pixels
    pub fn scale_factor(&self) -> f32;
    pub fn set_mode(&mut self, mode: WindowMode) -> Result<(), PlatformError>;
    pub fn set_cursor(&mut self, mode: CursorMode);  // Visible, Hidden, Confined, Relative
    pub fn set_title(&mut self, title: &str);
    pub fn set_ime_allowed(&mut self, allowed: bool);
}

/// Raw handles for swapchain creation. Invalid after `WindowEvent::SurfaceLost`.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceHandle { /* raw display handle, raw window handle, generation */ }
impl SurfaceHandle {
    pub fn raw_display(&self) -> RawDisplayHandle;
    pub fn raw_window(&self) -> RawWindowHandle;
    pub fn generation(&self) -> u32;
}

// ---------- Raw input ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DeviceId(u32);

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    /// True when the OS or Steam Input already presents a remapped virtual pad.
    /// Callers sample this device only, not the HID underneath it.
    pub virtual_device: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct RawInputEvent {
    pub device: DeviceId,
    pub t_ns: u64,                   // engine clock timeline
    pub kind: RawInputKind,
}

#[derive(Clone, Copy, Debug)]
pub enum RawInputKind {
    Key { scan: ScanCode, key: KeyCode, pressed: bool, repeat: bool },
    MouseMove { dx: i32, dy: i32 },               // raw counts, no OS acceleration
    MouseButton { button: MouseButton, pressed: bool },
    MouseWheel { dx: f32, dy: f32 },
    PadButton { button: PadButton, pressed: bool },
    PadAxis { axis: PadAxis, value: f32 },        // raw, no dead zone applied
    PadMotion { gyro: Vec3, accel: Vec3 },
    Touch { id: u32, phase: TouchPhase, pos: Vec2, pressure: f32 },
}

pub struct RawInput { /* ring consumer, device registry */ }
impl RawInput {
    /// Drains events with t_ns <= deadline into `out`, in timestamp order.
    pub fn drain_until(&self, deadline_ns: u64, out: &mut Vec<RawInputEvent>);
    pub fn devices(&self) -> Vec<DeviceInfo>;
    pub fn send_haptics(&self, device: DeviceId, cmd: HapticsCommand) -> Result<(), PlatformError>;
    /// Headless/test only.
    pub fn inject(&self, events: &[RawInputEvent]);
}

#[derive(Clone, Debug)]
pub enum HapticsCommand {
    Rumble { low: f32, high: f32, duration_ms: u32 },
    TriggerRumble { left: f32, right: f32, duration_ms: u32 },
    AdaptiveTrigger { trigger: Trigger, effect: TriggerEffect },   // Off, Resistance, Weapon, Vibration
    HdWaveform { samples: Arc<[i8]>, sample_rate: u32 },
    LightBar { rgb: [u8; 3] },
    Stop,
}

// ---------- Threads ----------
pub struct ThreadDesc { pub name: &'static str, pub stack_bytes: usize, pub priority: ThreadPriority, pub affinity: Option<CoreMask> }
pub enum ThreadPriority { RealTime, High, Normal, Low }
pub struct CpuTopology { pub cores: Vec<CoreInfo>, pub l3_groups: Vec<CoreMask> }
pub struct CoreInfo { pub id: u16, pub kind: CoreKind, pub smt_sibling: Option<u16> }  // Performance, Efficiency

// ---------- File system ----------
pub struct PlatformFs { /* async queue, watchers */ }

impl PlatformFs {
    pub fn open(&self, path: &Path, mode: OpenMode) -> Result<FileHandle, PlatformError>;
    pub fn read_at(&self, f: &FileHandle, offset: u64, buf: &mut [u8]) -> Result<usize, PlatformError>;
    pub fn write_atomic(&self, path: &Path, data: &[u8]) -> Result<(), PlatformError>;
    pub fn map(&self, f: &FileHandle) -> Result<MappedFile, PlatformError>;
    pub fn submit_reads(&self, ops: &[ReadOp]) -> Result<(), PlatformError>;
    pub fn poll_completions(&self, out: &mut Vec<Completion>);
    pub fn watch(&self, dir: &Path, recursive: bool) -> Result<WatchId, PlatformError>;
    pub fn known_dir(&self, dir: KnownDir) -> PathBuf;   // Saves, Screenshots, Cache, Config, Logs, Temp
}

// ---------- Store and console services (per backend) ----------
/// One per process, used from one thread, pumped once a frame. `LocalStore` serves achievements,
/// cloud files and scores with no store; `steam::SteamStore` (the `steam` feature) serves them on Steam.
pub trait PlatformServices {
    fn kind(&self) -> StoreKind;
    fn player_name(&self) -> String;
    fn pump(&mut self, out: &mut Vec<ServiceEvent>);       // answers, and the overlay opening and closing
    fn unlock_achievement(&mut self, name: &str) -> Result<(), ServiceError>;
    fn has_achievement(&mut self, name: &str) -> Result<bool, ServiceError>;
    fn clear_achievement(&mut self, name: &str) -> Result<(), ServiceError>;
    fn write_cloud_file(&mut self, name: &str, data: &[u8]) -> Result<(), ServiceError>;
    fn read_cloud_file(&mut self, name: &str) -> Result<Option<Vec<u8>>, ServiceError>;
    fn delete_cloud_file(&mut self, name: &str) -> Result<bool, ServiceError>;
    fn post_score(&mut self, board: &str, score: i32) -> Result<ServiceRequest, ServiceError>;
    fn read_scores(&mut self, board: &str, page: ScorePage) -> Result<ServiceRequest, ServiceError>;
    fn sign_in_token(&mut self, service: &str) -> Result<ServiceRequest, ServiceError>;   // for an online service
    fn session_ticket(&mut self, server: StoreId) -> Result<ServiceRequest, ServiceError>; // for one game server
    fn take_back_ticket(&mut self, request: ServiceRequest);
    fn player_id(&self) -> Result<StoreId, ServiceError>;
    fn check_entitlement(&mut self, id: &str) -> Result<bool, ServiceError>;
    fn set_presence(&mut self, text: &str) -> Result<(), ServiceError>;
    fn set_joinable(&mut self, server: Option<JoinTarget>) -> Result<(), ServiceError>;
    fn find_servers(&mut self, query: &ServerQuery) -> Result<ServiceRequest, ServiceError>;
    fn messages(&mut self) -> Option<&mut dyn StoreMessages>;
    // and lobbies: make, join, leave, find, members, data, open, server, invite (PLAT-47)
}

pub struct ReadOp { pub file: FileId, pub offset: u64, pub len: u32, pub buf: IoBuffer, pub user: u64 }
pub struct Completion { pub user: u64, pub result: Result<u32, IoErrorKind> }

// ---------- Dynamic libraries ----------
pub struct DynLib { /* handle, shadow path */ }
impl DynLib {
    pub fn load_shadowed(path: &Path) -> Result<DynLib, PlatformError>;
    /// The symbol borrows the library; unload is impossible while any Symbol is alive.
    pub unsafe fn symbol<'l, T: Copy>(&'l self, name: &CStr) -> Result<Symbol<'l, T>, PlatformError>;
    pub fn unload(self) -> Result<(), PlatformError>;
}

// ---------- Crash hooks ----------
/// Called from the crash handler context: must be async-signal-safe (no alloc, no locks).
pub struct CrashHook { pub name: &'static str, pub write: fn(&mut CrashAnnotationWriter) }
pub struct CrashAnnotationWriter { /* preallocated buffer cursor */ }
impl CrashAnnotationWriter { pub fn put(&mut self, key: &str, value: &[u8]); }

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum PlatformError {
    #[error("platform feature unsupported on this backend: {0}")]
    Unsupported(&'static str),
    #[error("window creation failed: {0}")]
    Window(String),
    #[error("io error on {path:?}: {kind:?}")]
    Io { path: Option<PathBuf>, kind: IoErrorKind },
    #[error("device {0:?} disconnected")]
    DeviceGone(DeviceId),
    #[error("dynamic library error: {0}")]
    DynLib(String),
    #[error("os error {code}: {message}")]
    Os { code: i32, message: String },
}
```

## Data formats and schemas

Platform keeps almost no authored content. What it does persist is small, versioned, and boring on purpose.

- **HID map** (`.mmap`, RON, cooked to a sorted table): `{vid, pid, name, buttons: [PadButton], axes: [{axis, min, max, invert}]}`. Generic pads hit this table; first-party pads (XInput, DualSense, Switch Pro) do not. Agents edit the RON; the cooked table is what the input thread binary-searches.
- **Crash annotation buffer** (in the game process, 64 KB, preallocated): packed `{key_len u8, key, value_len u16, value}` records, no pointers. The out-of-process handler copies it next to the minidump. [diagnostics](diagnostics.md) owns the `CrashReport` JSON; we only own the bytes and the dump file.
- **Minidump directory** `crashes/<session_id_hex>/`: `crash.dmp` (ours), `annotations.bin` (the buffer), then whatever diagnostics and rhi drop beside it. Upload is [telemetry-liveops](../build-ops/telemetry-liveops.md).
- **Headless clock script** (tests only, RON): `{start_ns, steps: [{advance_ns, events: [RawInputEvent]}]}`. When `PlatformDesc::headless` and the fake clock are on, `now_ns` and `pump_events` follow the script and nothing else.
- **Known-dir layout**: `Saves`, `Screenshots`, `Cache`, `Config`, `Logs`, `Temp` resolved per OS (Windows Known Folders, XDG, macOS Library). `Saves` maps to the platform save container on consoles and stores. Saves go through `write_atomic` only.

**CVars** (prefix `plat.`). Registering them needs [reflection](reflection.md); that edge is an interface request below, same shape as the kernel's.

| CVar | Default | Notes |
|---|---|---|
| `plat.pump_budget_ms` | 2.0 | `pump_events` returns after this even if the OS queue is not empty |
| `plat.input_ring` | 16384 | Events. Motion coalesces on overflow; buttons never do |
| `plat.sleep_spin_us` | 500 | Spin window at the end of `sleep_until` |
| `plat.mouse_raw` | true | OS acceleration off. Input's `input.mouse_raw` does not replace this |
| `plat.crash_handler` | `out_of_process` | `in_process` only for debuggers; `off` in some CI jobs |
| `plat.watch_files` | true in dev, false in shipping | File-watcher thread |
| `plat.game_mode` | true | OS game-mode / efficiency hints |
| `plat.fake_clock` | false | Headless tests force it on |

No network messages. Datagram bytes, if the transport request below is accepted, are opaque buffers. This crate does not define a packet format.

## Integration points

| Module | Platform consumes | Platform provides |
|---|---|---|
| [memory](memory.md) | `MemTag::Platform`, `MemoryBudget` | `PlatformEvent::Memory` (`OsMemorySignal`) for `MemorySystem::os_signal` |
| [math](math.md) | `Vec2`, `Vec3` | — |
| [runtime-kernel](runtime-kernel.md) | — (kernel depends on us) | `now_ns`, `sleep_until`, `cpu_topology`, `spawn_thread`, `pump_events`, `heartbeat` |
| [diagnostics](diagnostics.md) | — (they depend on us for the hook) | `CrashHook`, the 64 KB annotation buffer, minidump file |
| [reflection](reflection.md) | `CVar<T>` once the edge below is accepted | `PlatformCaps`, `PowerState`, `SystemSettings` as reflected snapshots |
| [rhi](../rendering/rhi.md) | — | `SurfaceHandle`, resize / HDR / surface-lost events, `CrashHook` slot for GPU notes |
| [input](../gameplay/input.md) | — | `RawInputEvent` (timestamped), `DeviceId`, `HapticsCommand`, focus events |
| [io-streaming](../assets/io-streaming.md) | — | `PlatformFs` open, `submit_reads`, `poll_completions`, direct-IO flags, `gpu_direct_io` cap, `known_dir` for its screenshots and cache write mounts. All OS IO paths live here; io-streaming has no backend crate of its own |
| [scripting](../gameplay/scripting.md) | — | `DynLib::load_shadowed` / `unload`, debounced `FileChanged` |
| [audio-engine](../audio/audio-engine.md) | — | `AudioDevice` output and microphone input streams, device-change events, `ThreadPriority::RealTime` |
| [transport](../networking/transport.md) | — | `NetSubmit`: `open_udp` with `UdpOptions`, `submit_datagrams`, `poll_datagrams`, GSO/GRO segment size; `spawn_thread` for its IO threads. Not a protocol |
| [ui-runtime](../gameplay/ui-runtime.md) | — | `SystemSettings` (locale, reduced motion, text scale, high contrast) |
| [post-upscaling](../rendering/post-upscaling.md) | — | `PowerState` and `ThermalState` for the frame cap and dynamic resolution |
| editor-shell (studio) | — | Multi-window, DPI, file drop, IME |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | Minidump path. They upload it |
| [gameplay-framework](../gameplay/gameplay-framework.md) | — | `write_atomic` and `KnownDir::Saves` (save storage, platform container and cloud sync) |
| [online-services](../networking/online-services.md) | — | `PlatformServices`: sign-in token, achievement unlock, entitlement check, presence text |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` under `tools` | `plat.*` commands |

**Interface requests**

- **Kernel → platform (peer L0)**: [runtime-kernel](runtime-kernel.md) already asked for this edge. Accepted. Platform does not depend on the kernel, so there is no cycle. `PumpOs` is `pump_events`.
- **Diagnostics → platform (peer L0)**: [diagnostics](diagnostics.md) asked to call `CrashHook`. Accepted. We store opaque bytes; we do not depend on diagnostics.
- **Platform → reflection (peer L0)**: `#[cvar]` lives in `euc_reflect`. Same request the kernel made. Reflection does not depend on us.
- **Input**: `RawInputEvent.t_ns` is the engine clock (`now_ns`), which the kernel's `TickClock` also reads, so no second conversion is required. `RawInputKind::PadMotion` is the gyro and accelerometer sample they asked for.
- **Audio output and microphone input** (PLAT-D8): [audio-engine](../audio/audio-engine.md) needs enumerate / open / callback / hot-plug for output, an input stream for microphone capture, plus a real-time priority (`ThreadPriority::RealTime` mapped to MMCSS "Pro Audio", Linux `SCHED_FIFO` via rtkit when permitted, macOS time-constraint threads). Accepted shape, implemented beside the existing thread API, not inside the mixer:

```rust
pub struct AudioDeviceInfo { pub name: String, pub sample_rate: u32, pub channels: u16 }
pub struct AudioDeviceDesc { pub sample_rate: u32, pub buffer_frames: u32, pub channels: u16 }
pub struct AudioDevice { /* backend voice */ }
impl Platform {
    pub fn audio_devices(&self) -> Vec<AudioDeviceInfo>;
    pub fn open_audio(&self, desc: AudioDeviceDesc, cb: AudioCallback) -> Result<AudioDevice, PlatformError>;
    pub fn audio_inputs(&self) -> Vec<AudioDeviceInfo>;
    /// Microphone. Fails with `Unsupported` where the OS denies capture permission.
    pub fn open_audio_input(&self, desc: AudioDeviceDesc, cb: AudioInputCallback) -> Result<AudioDevice, PlatformError>;
}
/// Invoked on the audio RT thread. `out` is interleaved f32. Must not allocate or lock.
pub type AudioCallback = Box<dyn FnMut(&mut [f32]) + Send>;
/// Invoked on the audio RT thread with captured PCM. `input` is interleaved f32. Must not allocate or lock.
pub type AudioInputCallback = Box<dyn FnMut(&[f32]) + Send>;
```

- **Batched datagrams** (transport asked for UDP submission inside this crate): accepted only as an OS primitive. `Connection`, reliability, and encryption stay in [transport](../networking/transport.md). v1 of that primitive is P3, with io_uring / IOCP / RIO. Transport's request for socket options and the GSO/GRO segment size is accepted: `open_udp` takes `UdpOptions`, and `DatagramOp` carries a segment size.

```rust
pub struct SocketId(pub u32);
pub struct UdpOptions {
    pub dual_stack: bool,                 // IPv6 socket that also accepts IPv4
    pub reuse_port: bool,                 // SO_REUSEPORT load-balancing group (Linux, Android); Unsupported elsewhere
    pub dscp: Option<u8>,                 // e.g. EF (46) for game traffic where allowed
    pub send_buffer_bytes: Option<u32>,
    pub recv_buffer_bytes: Option<u32>,
}
/// `gso_segment` > 0 sends `buf` as equal datagrams of that size (UDP GSO); receive completions
/// report the GRO segment size the same way. 0 means one datagram.
pub struct DatagramOp { pub socket: SocketId, pub addr: std::net::SocketAddr, pub buf: IoBuffer, pub gso_segment: u16, pub user: u64 }
impl Platform {
    pub fn open_udp(&self, bind: SocketAddr, opts: UdpOptions) -> Result<SocketId, PlatformError>;
    pub fn udp_caps(&self) -> UdpCaps;    // gso, gro, reuse_port, max_gso_segments
    pub fn submit_datagrams(&self, ops: &[DatagramOp]) -> Result<(), PlatformError>;
    pub fn poll_datagrams(&self, out: &mut Vec<Completion>);
}
```

- **`AgentSurface` below L6**: same `euc_agent_surface` + `tools` exception [engine-mcp](../ai-tooling/engine-mcp.md) already requested. No dependency on `euc_engine_mcp`.

## Performance budgets

Measured on the console-baseline reference (README §2.1) unless a row says otherwise. Benches live in `euc_platform/benches` and are CI gates on a fixed runner. The README frame is 16.6 ms at 60 fps and 8.3 ms at 120 fps; the OS pump must not be the thing that misses it.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `pump_events`, empty queue | ≤ 0.02 ms | 0.05 ms | `bench_pump_idle` |
| `pump_events` returns by its budget under a flooded queue | ≤ 2.0 ms | 2.5 ms | `bench_pump_flood` with `plat.pump_budget_ms = 2` |
| `now_ns` | ≤ 20 ns | 50 ns | `bench_now` |
| `sleep_until` jitter, 8.3 ms period, p99 | ≤ 0.15 ms | 0.40 ms | `bench_pacer` |
| Raw-mouse timestamp error vs a loopback HID fixture (Windows) | ≤ 0.1 ms | 0.3 ms | lab fixture, not CI; CI uses the headless script |
| Drain 1,024 input events | ≤ 15 µs | 40 µs | `bench_drain` |
| `submit_reads` of 64 ops | ≤ 20 µs | 50 µs | `bench_io_submit` |
| `poll_completions` of 64 | ≤ 10 µs | 30 µs | `bench_io_poll` |
| Crash-hook writes into the 64 KB buffer | no alloc, ≤ 0.05 ms | 0.1 ms | `bench_crash_hook` in a fake signal context |
| Shadow-load a 4 MB dylib | ≤ 50 ms | 150 ms | `bench_dylib` (part of the README < 2 s code-reload budget) |
| Input-thread CPU at 8 kHz mouse | ≤ 1% of one core | 3% | Tracy `euc.platform.input` |
| `MemTag::Platform` peak, shipping | ≤ 4 MB | 8 MB | budget report |

Input-to-photon (≤ 25 ms competitive, README §2.3) is a kernel and rhi budget. Our contribution is the timestamp error row and a pump that cannot stall the main thread past 2 ms. A regression that pushes idle pump over 0.05 ms blocks merge.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `winit` | 0.30.x (verify at implementation time) | 1 | Desktop window and event-loop bootstrap behind `Backend` | Pump is not budget-capped; raw input and timers are not its job; API churn | v1 only, and never for the input thread or the clock. Replace the window backend in-house when `bench_pump_flood` misses, or by P5 when console surfaces must share one trait without a desktop event loop. Why: P1 needs windows on three OSes; P3 needs a pump we can stop at 2 ms |
| `raw-window-handle` | 0.6.x | 0 | `SurfaceHandle` interchange with rhi | None | Keep |
| `windows` | latest stable | 0 | Win32, Raw Input, XInput, IOCP | Large crate; compile time | Keep, features trimmed |
| `rustix` | latest stable | 0 | Linux syscalls (evdev, timerfd, io_uring setup) | No hybrid-core topology | Keep. Topology parsing is ours |
| `libc` | latest stable | 0 | What rustix does not cover | Unsafe | Keep inside backends |
| `objc2` | latest stable | 0 | AppKit, IOHID, dispatch | — | Keep |
| `libloading` | latest stable | 0 | `dlopen` / `LoadLibrary` under `DynLib` | No shadow copy | Keep. Shadow path is ours |
| `gilrs` | latest stable | 0 | Mapping-table reference for generic HID, not the runtime | Weak adaptive-trigger and gyro support | macOS only since PLAT-11, until PLAT-13. |
| SDL3 (`sdl3-sys`, Zlib; HIDAPI inside it under its BSD-3-Clause option) | 3.4.x | 0 | Desktop gamepads: buttons, sticks, rumble, trigger effects, gyro and accelerometer, mappings | A C library with its own internal lock; thread affinity differs per OS | Joystick, HIDAPI and sensor subsystems only, built from source. Replace a pad with an in-house HID driver if it misses the polling or timestamp budget |
| `minidump-writer` (Rust) | latest stable | 1 | v1 out-of-process minidump on desktop | Not a console SDK | Crashpad (BSD-3-Clause, C++) is the design reference, not a link dependency. Consoles use the platform SDK writer inside `euc_platform_<console>`. Why: an in-process `dbghelp` call dies with a corrupted heap |
| `notify` | latest stable | 1 | Dev file watching on day one | Debounce and the watcher thread are easy to get wrong | Replace with ReadDirectoryChangesW / inotify / FSEvents directly by v2. Shipping builds do not watch |
| `socket2` | latest stable | 0 | Socket options only, inside `open_udp` | Not a protocol stack | Keep if `NetSubmit` lands. Transport must not open sockets itself |
| `io-uring` (Rust crate) | latest stable | 1 | Linux submission for files and, later, datagrams | Unsafe, kernel-version skew | Wrap in the Linux backend. Epoll fallback when the kernel is too old. Flagged because transport asked for this wrap to live here |

Licences: MIT, Apache-2.0, BSD-3-Clause (`rustix`, Crashpad-as-reference), or Zlib (SDL3). No GPL in the process. `winit` and `libloading` stay behind our types so a replacement does not touch callers.

## Everything needed to be fully operational

- **Desktop backends** for Windows, Linux (Wayland, X11 fallback), and macOS, plus the headless backend on every CI image.
- **Privilege notes**, documented in the crate `AGENT.md`: Windows MMCSS "Games" and "Pro Audio"; Linux real-time priority via rtkit or `CAP_SYS_NICE` (CI containers grant it or the RT benches skip with a hard failure only on the bare-metal runner); macOS time-constraint threads.
- **HID lab**: one 8 kHz mouse, one Xbox-class pad, one DualSense, one Switch Pro, one generic HID pad. Timestamp and haptics rows that need hardware are lab gates, not PR gates.
- **Steam Deck-class handheld** in the lab by P3 (VRR, 40 Hz mode, thermal). Not a separate backend; it is Linux plus a power/thermal profile.
- **Console devkits** under NDA, private `euc_platform_<console>` crates, first title at P5. Certification checklists stay in [packaging-deployment](../build-ops/packaging-deployment.md).
- **Crash handler binary** `euc_platform_crash`, signed with the game, started by the parent, tested by a child process that faults on purpose.
- **Symbol paths** for the dump (build system). Upload is telemetry.
- **IME corpus**: composition sequences for at least English, Japanese, and a right-to-left locale, used by the editor text fields.
- **Docs**: rustdoc on every public type; `AGENT.md` with the invariants below.

### Definition of done (v1, P1)

- [ ] Headless backend runs the conformance suite on Linux CI with the fake clock.
- [ ] Windows and Linux create a window, hand a `SurfaceHandle` to a stub, and pump within 2 ms.
- [ ] Keyboard and mouse events arrive timestamped; buttons survive a flooded ring.
- [ ] `now_ns` and `sleep_until` meet the hard limits on the CI runner.
- [ ] `spawn_thread` sets name, stack, and affinity; topology reports P/E when the OS does.
- [ ] Blocking `PlatformFs` plus `write_atomic` (kill the process mid-save in a test; the previous file remains).
- [ ] In-process crash hook copies annotations with no allocation. Out-of-process dump is allowed to land in v1.x if the handler binary slips; it is required before P2.
- [ ] `unsafe` only inside backend modules; every block has a `// SAFETY:` comment.
- [ ] The P1 game never calls Win32, evdev, or AppKit outside this crate.

v2 (P3) adds the raw-input thread at 8 kHz, gamepads and haptics, async `submit_reads`, shadow `DynLib`, and the out-of-process handler on all three desktops. First console backend is P5. v3 (P7) is every shipping platform, including handheld thermal profiles and `gpu_direct_io` where the OS has it.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Ring coalescing (motion drops, buttons kept), fake-clock script, atomic replace, `SurfaceHandle` generation bump on surface-lost | 100% of those cases |
| Property | Random inject/drain sequences: drained timestamps are sorted, no button event is lost unless the ring is smaller than the button count | 10k cases |
| Conformance | One suite, three desktops + headless: create window (skip on headless), inject key, read it back, sleep 8 ms, write a file | Identical assertions; pixel output is not this crate's problem |
| Clock | `bench_now`, `bench_pacer` | Hard limits in the budget table |
| IO | `submit_reads` / `poll_completions` against a temp file, including a short read and a missing file | Exact byte counts; errors are `Io`, not panics |
| Crash | Child process writes a known annotation and raises SIGSEGV / a fast-fail | Dump exists, annotation bytes match, parent survives |
| Dynlib | Load a fixture dylib, resolve a symbol, drop it, overwrite the source path, load again | Second load sees the new symbol |
| Fuzz | Path and mode arguments to `open` / `watch` | 1 CPU-hour per night, zero crashes |
| Perf | Budget table | Hard limits block merge; > 5% regression vs baseline blocks merge |
| Soak | 1 hour headless pump at 120 Hz with scripted input | RSS flat after warm-up (±1 MB); zero watchdog dumps |
| Unsafe | Miri on the ring and the annotation cursor; FFI backends are reviewed, not Miri-clean by magic | Miri clean on those two modules |

A backend that cannot run a row (console without the devkit on CI) documents the skip and runs it on the lab kit before that backend is marked shipping.

## Implementing with AI

### Task slicing (in order)

1. **API skeleton and headless backend**: types from the API sketch, fake clock, inject. Gate: conformance suite on headless, `forbid` remains off only where a backend module exists.
2. **Clock and `sleep_until`** on Windows and Linux. Gate: `bench_now`, `bench_pacer`.
3. **Threads and topology**. Gate: affinity unit test, named threads visible to Tracy later.
4. **Windows and Linux windows** behind `winit`, `SurfaceHandle`, pump budget. Gate: `bench_pump_idle`, `bench_pump_flood`.
5. **macOS window backend**. Gate: same conformance subset on a macOS runner.
6. **Raw input thread** (Windows Raw Input, then evdev, then IOHID) and the ring. Gate: property test; lab timestamp row when hardware exists.
7. **Gamepads, `.mmap`, haptics**. Gate: inject plus one lab pad.
8. **`PlatformFs` blocking, then `submit_reads`**. Gate: atomic-replace kill test, IO bench.
9. **`DynLib` shadow load**. Gate: reload fixture.
10. **Crash hook and `euc_platform_crash`**. Gate: child-process crash test. Human reviews the signal path.
11. **Power, thermal, system settings**. Gate: headless can inject `ThermalState::Serious`.
12. **`AudioDevice` (output and microphone input) and `NetSubmit`** to the signatures above. Not P1.
13. **Agent surface**. Gate: contract tests for inject, hot-plug, and thermal.
14. **Save storage and store services** per console or store backend. Gate: kill-mid-save test on each container; services return `Unsupported` on a desktop without a store.

### Context to give agents

This doc's How it works and API sketch, the kernel's thread and clock expectations, and `AGENT.md`. For task 6, the input doc's timestamp request verbatim. For task 10, the diagnostics crash-hook contract (no alloc, no locks). Do not give them the transport protocol spec; datagrams are opaque.

### Invariants to put in every prompt

1. `pump_events` returns within its budget and never blocks on the OS queue.
2. The input thread does not take a lock the main thread holds.
3. `RawInputEvent.t_ns` and `now_ns` share one monotonic clock.
4. On ring overflow, motion may coalesce; button, key, and touch-phase events may not.
5. Crash-hook callbacks do not allocate, lock, or format strings.
6. No protocol, reliability, or encryption code in this crate.
7. Public API exposes no `winit`, `libloading`, or OS handle type except through `SurfaceHandle`.
8. Every `unsafe` block has a `// SAFETY:` comment. Rings and the annotation cursor have a Miri test.

### Known traps for agents

- Reading input on the main thread "for simplicity" and breaking sub-tick timestamps.
- Calling `std::fs` from a backend that is supposed to go through `PlatformFs` (io-streaming then cannot see the async queue).
- Using `Instant` from `std` instead of `now_ns`, which splits the timeline.
- Allocating in the crash path because a `Vec` was convenient.
- Treating Wayland and X11 as one backend without a fallback when a runner has no Wayland socket.
- "Fixing" a late pump by raising `plat.pump_budget_ms` in the bench.

### Human review required

Any `unsafe` outside the existing backend modules, the crash handler, real-time priority policy, the `AudioDevice` callback contract, and `NetSubmit`. Relaxing a pump or timestamp budget needs a human even when CI is red.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `plat.`. Reads need `world.read`. Inject, hot-plug, lifecycle and thermal need `world.write` and are audited. `crash_test` needs `session.manage`, is audited, and is refused unless the session is headless.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `plat.caps` | — | `PlatformCaps` JSON | None |
| `plat.list_windows` | — | `[{id, size, mode, scale}]` | None |
| `plat.list_monitors` | — | `[MonitorInfo]` | None |
| `plat.list_devices` | — | `[DeviceInfo]` | None |
| `plat.now` | — | `{t_ns}` | None |
| `plat.inject` | `{events: [RawInputEvent]}` | `{queued}` | Headless or dev only; pushes the input ring |
| `plat.hotplug` | `{add \| remove, device}` | `{device_id}` | Simulates connect or disconnect |
| `plat.lifecycle` | `{event}` | `{ok}` | Injects focus, suspend, resume, or quit |
| `plat.thermal` | `{state}` | `{ok}` | Injects a thermal and power state |
| `plat.crash_test` | `{annotation}` | `{dump_path}` | Headless only; spawns the faulting child |

Invariants exposed as `plat.invariants`: the eight items above.

## Evolution path

Roadmap §4 marks desktop v1 at P1, gamepads at P2, raw high-poll at P3, the first console backend at P5, and v3 (all shipping platforms) at P7. The header matches that table. The P3 row below is the raw high-poll bar, not all-platform v3.

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1 | Headless, Windows, Linux windows, keyboard and mouse, clock, threads, blocking FS, crash hook | P2 needs pads; pump budget missed |
| v1.x | P2 | Gamepads, `.mmap`, basic rumble, macOS backend on the editor | The P3 mission needs sub-frame mouse timestamps |
| ↑ | P3 | Raw-input thread, 8 kHz, haptics including adaptive triggers, async IO, shadow `DynLib`, out-of-process dumps on three desktops. This is the raw high-poll bar, not a v2 stamp | A console title is scheduled (P5), or `winit` misses the pump budget |
| v2.x | P5–P6 | First `euc_platform_<console>` with its save container and store services, Steam Deck thermal profile, `NetSubmit` on the server OS, `AudioDevice` native backends | Cert failures or a missing `gpu_direct_io` path on the flagship target |
| v3 | P7 | Every shipping platform on the in-house window/input/IO backends, GPU-direct IO where the OS has it, crash dumps the platform SDK accepts | — (10-year target) |

## Risks and open questions

- **`winit` on the pump.** Mitigation: budget test from P1; the trait lets us delete it without touching callers.
- **Wayland versus X11.** Mitigation: Wayland first, X11 fallback, conformance skips only when the runner has neither (headless still runs).
- **Linux real-time priority** is often denied in containers. Mitigation: benches that need it run on the bare-metal class; others skip with a recorded reason, not a green lie.
- **Windows Raw Input has no hardware timestamp.** Mitigation: the tight `GetRawInputBuffer` loop in How it works; the 0.3 ms hard limit is a lab gate.
- **Console code cannot live in this public repo.** Mitigation: private backend crates, same `Backend` trait, conformance suite as the contract.
- **io_uring on older kernels.** Mitigation: epoll fallback and a cap bit so io-streaming does not assume submission queues.
- **Exclusive fullscreen** still hitches on some drivers. Mitigation: borderless is the default; exclusive is opt-in per monitor and tested in the lab before a competitive playlist enables it.
- **Settled by PLAT-D8**: `AudioDevice` (output and microphone input) and `NetSubmit` are thin OS primitives here. Audio does not use `cpal` directly and transport does not open its own sockets.
- **Proposed**: no new module. Private console crates are backends of this one.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| PLAT-D1 | One backend per target, static dispatch | Hot paths (pump, clock, input) cannot pay a vtable | A runtime plugin per OS |
| PLAT-D2 | Dedicated raw-input thread and an SPSC ring | Main-thread stalls must not smear sub-tick timestamps | Pumping input only inside `pump_events` |
| PLAT-D3 | Out-of-process minidump | A corrupted heap must still produce a dump | In-process `dbghelp` only |
| PLAT-D4 | `winit` for v1 windows; clock, input, FS, and crash are in-house immediately | Those four miss their budgets inside a general event loop | Adopting SDL (zlib, but a second event model) or winit for input |
| PLAT-D5 | Headless is a backend with a fake clock | CI and agents need identical behaviour and deterministic time | `#[cfg]` scattered through every call |
| PLAT-D6 | One monotonic clock for input, kernel, and audio correlation | Latency math falls apart with two timelines | `std::Instant` plus a conversion that drifts |
| PLAT-D7 | Kernel may depend on platform; platform does not depend on the kernel | Threads and the pump have to live somewhere below the job system | Kernel calling Win32 itself |
| PLAT-D8 | `AudioDevice` (output and input) and `NetSubmit` are OS primitives only | Audio's mixer and transport's protocol are higher layers; putting them here would invert L0 | Leaving sockets and devices as ad-hoc `unsafe` in L2 |
| PLAT-D9 | Overflow coalesces motion and keeps buttons | Lost clicks are bugs; lost intermediate deltas are not | Dropping the newest event, including key-up |
| PLAT-D10 | `unsafe` only in backends, each with `// SAFETY:` and a Miri test where the code is pure Rust | README §7.3 allows this crate and nowhere else in L0 except memory, ECS, and kernel | A safe wrapper that hides a blocking pump |

PLAT-D4: **Resolution (delegated review, 2026-11-01).** Desktop gamepads use SDL3's joystick, HIDAPI and
sensor subsystems only, inside `euc_platform`'s `gamepads` backend (reviews/p3b-crates-tran04-decision.md).
SDL has no window, video, audio or main-loop role, so PLAT-D4's rejection of SDL as a second event
model stands. Tier 0 until `bench`/lab rows show SDL cannot meet the input thread's polling or
timestamp budget for a first-party pad; then that pad gets an in-house HID driver, with SDL's Zlib
drivers as the reference.

