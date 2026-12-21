# PLAT-07 ruling: clipboard, power and thermal (file dialogs split out)

Decision Maker for Ollie (delegated while he is away), 2026-12-18. Recorded by the implementer.

**Split.** PLAT-07 is the clipboard and power and thermal. File dialogs are PLAT-40.

## 1. Clipboard

- `arboard` 3.7 (MIT OR Apache-2.0), `default-features = false` (no image support, no
  `wayland-data-control`: Wayland goes through XWayland's bridge), optional, turned on by
  `window = ["dep:winit", "dep:arboard"]`, native only. Its new transitive licences are already
  allowed (x11rb, clipboard-win BSL-1.0, objc2-app-kit).
- deny.toml: `{ crate = "arboard", wrappers = ["euc_platform"] }`. `xtask` server check: `arboard` in
  `FORBIDDEN`, with a refusal test. AGENTS.md: "Clipboard is decided: arboard, default features
  off, only through `euc_platform`'s `window` feature."
- API (`clipboard.rs`, synchronous, text only): `Clipboard::open() -> Result<Clipboard,
  PlatformError>` (no display: `Err(PlatformError::Clipboard(String))`, never a panic);
  `Clipboard::in_memory()`; `get_text(&mut self) -> Result<Option<String>, PlatformError>`;
  `set_text(&mut self, &str) -> Result<(), PlatformError>`. Keep one alive for the session.
- Client: `euc_client` syncs `UiTree`'s clipboard: reads the OS clipboard into the tree only on
  the paste shortcut, writes to the OS when `tree.clipboard()` changes; falls back to `in_memory`
  and logs once when `open` fails.
- Browser: `set_text` calls `navigator.clipboard.writeText` without waiting; a rejection is
  logged once; `get_text` returns `Ok(None)`. `js_sys::Reflect` if web-sys has `Clipboard` only
  under unstable APIs; never turn the unstable cfg on. Reading is PLAT-42.

## 2. File dialogs: PLAT-40 (P5, M, depends on PLAT-07)

`rfd` 0.18 (MIT), default features off, `xdg-portal` on Linux (only `pollster`, no runtime); never
gtk3/gtk4. Non-blocking `FileDialogs::request(FileDialogRequest) -> DialogTicket` and
`poll() -> Option<(DialogTicket, Option<PathBuf>)>`; a guarded worker on Windows and Linux, the
main thread through rfd's async dialog on macOS; in a browser `<input type=file>` (bytes, not a
path) and saving as a download. Confirm with `cargo tree` that no async runtime comes in.

## 3. Power and thermal (`power.rs`)

- `PowerState { on_battery: bool, battery_pct: Option<u8>, saver: bool }`;
  `ThermalState { Nominal, Fair, Serious, Critical }` (Nominal where the OS says nothing);
  `PowerEvent { Power(PowerState), Thermal(ThermalState) }`. These are what the spec sketch's
  `PlatformEvent::Power/Thermal` will carry; `PlatformEvent` is not built now.
- `PowerMonitor`: `new(poll_s)`, `headless()`, `power_state()`, `thermal_state()`,
  `poll(now_ns, &mut Vec<PowerEvent>)` (reads the OS at most every `poll_s`, an event only on a
  change), `inject_power`, `inject_thermal` (hold until `release_injection()`; the same value
  again sends no event).
- Readers, no crates (`battery` is unmaintained; `starship-battery` adds nothing): Linux sysfs
  under an injectable root (`/sys/class/power_supply`: online Mains is AC, a Discharging battery
  without AC is battery, `battery_pct` energy-weighted; thermal zones against trip points:
  at or above `critical` Critical, at or above `hot` or `passive` Serious, within 5 °C of `passive`
  Fair). Windows: `GetSystemPowerStatus` (`Win32_System_Power`), one `unsafe` call with a SAFETY
  comment, and a pure `decode_power_status`; thermal Nominal. macOS, Android, browser: defaults
  (PLAT-41).
- Client: polls each frame and logs changes. Reactions belong to post-upscaling or the client.

## 4. Settings

`plat.power_poll_s`: `Int(min: 1, max: 60)`, default 5, unit "s", scope Game, section "System",
`live: true`. No clipboard setting.

## 5. Tests

Clipboard: `in_memory_clipboard_round_trips`, `clipboard_without_a_display_fails_cleanly` (a
child process without DISPLAY or WAYLAND_DISPLAY), `os_clipboard_round_trips` (skips without a
display, saying so), an xtask refusal test. Power: `headless_injects_thermal_serious` (one event,
a repeat none), `injection_pins_until_released`, `poll_respects_the_interval`, sysfs fixtures
`ac_and_charging`, `discharging_two_batteries`, `desktop_without_battery`,
`thermal_trips_map_to_states`, `windows_power_status_decodes` (ACLineStatus 0, 1, 255; percent
255 is None; the saver flag), a settings test. Person check: copy and paste both ways with
another app on Windows, Linux X11, Linux GNOME Wayland and macOS.

## 6. Follow-ups

PLAT-40 file dialogs; PLAT-41 (P5, M) macOS thermal state, low power mode and IOPS, Windows power
notifications, Android, the browser Battery API; PLAT-42 (P5, S, depends on PLAT-07 and PLAT-26)
paste in a browser through the page's `paste` event.

Update Implementation status, `progress.md`, the build spec's "Missing" line, `CONTRIBUTING.md`.
