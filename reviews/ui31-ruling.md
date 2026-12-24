# UI-31 ruling: menu narration

Decision Maker for Ollie (delegated), 2026-12-23. **Model: this ruling was made by Claude Opus 5.6 (`claude-opus-5-6`).** Ollie's instruction names Opus 5.5 at high effort; this session could not select that model, and I cannot see or confirm the effort level I ran at.

Read at origin/main `8e78c65`: AGENTS.md; build README rules, §7.2, §7.3, §8.2; UI-12, UI-28 to UI-37; reviews/ui12-ruling.md and ui11-ruling.md; the ui-runtime spec and settings; `euc_platform::a11y`; `euc_ui_core` (`a11y.rs`, `tree/a11y.rs`, `loc/`); `euc_ui` (`hud.rs`, `driver.rs`, `UiSettings`); `euc_client` (`update_ui`, `apply_settings`); `deny.toml`. The Windows, macOS and browser calls below were type-checked today in throwaway crates for `x86_64-pc-windows-msvc`, `aarch64-apple-darwin` and `wasm32-unknown-unknown`. None has been heard.

**Decision: build it now, once UI-35 and UI-36 have merged. The engine ships the hook and a system voice on Windows, macOS, Linux and the browser. No crate is new to `Cargo.lock`, no licence is new, and nothing here needs Ollie.**

## Rulings

1. **Scope.** P5, size **L** (was M), one PR, depends on UI-12 and UI-36 (for file order only). It builds: the narrator (what to say), the speech hook, four system voices, three live settings, client wiring, tests with no audio and no OS. Shipping only the hook is rejected: a `live: true` setting that says nothing in every game would be a false promise.

2. **Routes.**

   | Platform | Route | Crate |
   |---|---|---|
   | Windows | SAPI 5 (`ISpVoice`), which plays through the default device itself | `windows` 0.62 (MIT OR Apache-2.0), features `Win32_Media_Speech`, `Win32_System_Com`; `windows-sys` gains `Win32_Globalization` |
   | macOS | `AVSpeechSynthesizer` | `objc2` 0.6 (MIT), `objc2-foundation`, `objc2-avf-audio`, `objc2-app-kit` 0.3 (Zlib OR Apache-2.0 OR MIT) |
   | Linux | speech-dispatcher, spoken to directly in its text protocol (SSIP) over its Unix socket | none; `std` only |
   | Browser | the page's `speechSynthesis` | `web-sys`, features `SpeechSynthesis`, `SpeechSynthesisUtterance`, `SpeechSynthesisVoice` |
   | Consoles, tests, a game's own voice | a `SpeechBackend` the caller supplies | none |

   Every version is the one already in the lock (`windows` 0.62.2, `objc2-*` 0.3.2). Do not take `windows` 0.101: it would be a second copy.
   - Rejected: the `tts` crate (0.26.3, July 2024), which links the C library `libspeechd`, brings the old `objc` and `windows` 0.58, and has had no release for 17 months; `speech-dispatcher` (same C library, 2022); `ssip-client` (2024), a dependency for about 150 lines; WinRT's synthesizer, which returns a stream we would have to play. SAPI's limit, accepted: some languages ship only newer "OneCore" voices, which SAPI does not list. Say so in the guide.

3. **Placement.** No new crate, no `layers.ron` change.
   - `euc_platform::speech` (L0): the hook's plain data and trait, always compiled; system voices behind a new feature `speech`, one file each (`speech/{mod,windows,macos,ssip,web}.rs`). `speech` is not a default feature. It needs no `window`.
   - `euc_ui_core::narration` (L4): the narrator. No feature, no OS, no new dependency.
   - `euc_client` (L5): turns on `euc_platform/speech` on every target, browser included.
   - `euc_platform` alone names the `windows` and `objc2*` crates directly; put them in `[workspace.dependencies]` with a comment. No `deny.toml` ban: many third-party crates reach them.

4. **The hook (binding), `euc_platform::speech`.**
   ```rust
   pub struct Utterance { pub text: String, pub language: String, pub interrupt: bool }
   pub struct SpeechParams { pub rate_percent: u16, pub volume_percent: u8 } // 100, 100
   pub trait SpeechBackend: 'static {
       fn speak(&mut self, utterance: &Utterance);
       fn stop(&mut self);
       fn set_params(&mut self, params: SpeechParams);
   }
   pub struct Speech { /* Box<dyn SpeechBackend> or nothing */ }
   impl Speech {
       pub const SUPPORTED: bool;            // `speech` on Windows, macOS, Linux or wasm32
       pub fn system() -> Self;              // the OS's voice; inactive where not SUPPORTED
       pub fn inactive() -> Self;            // Default
       pub fn with_backend(backend: Box<dyn SpeechBackend>) -> Self;
       pub fn is_inactive(&self) -> bool;
       pub fn speak(&mut self, utterance: &Utterance);
       pub fn stop(&mut self);
       pub fn set_params(&mut self, params: SpeechParams);
   }
   pub fn screen_reader_running() -> bool;
   ```
   No call blocks, returns an error or panics. A voice that cannot start logs one warning and then does nothing. Empty or whitespace text is dropped. `Speech::speak` cuts text at 1,000 characters on a word boundary.

5. **Threads.** Windows and Linux run on one `euc-speech` thread, started by `Speech::system()` and joined on drop, blocked on a bounded channel (8). It exists only while narration is on. COM must not run on winit's thread (which is already a single-threaded apartment), and the Linux socket blocks. An `interrupt` utterance clears what is queued first; when the queue is full the oldest non-interrupting one goes. The join waits at most 200 ms, then detaches. macOS and the browser are called on the main thread, where both APIs are asynchronous. README §8.2 gains a row: "Speech | `euc_platform` | Only while menu narration is on; blocked otherwise". This is a thread, not an async runtime.

6. **Each voice.**
   - **Windows.** On the thread: `CoInitializeEx(COINIT_MULTITHREADED)`, `CoCreateInstance(&SpVoice)`, `Speak(SPF_ASYNC | SPF_IS_XML)`, with `SPF_PURGEBEFORESPEAK` to interrupt; `stop` is an empty purge. Text is XML-escaped (`& < > " '`) inside `<lang langid="HEX">`, the id from `LocaleNameToLCID` (low 16 bits); 0 or 0x1000 omits the tag. Rate is `round(10 * log3(percent / 100))` clamped to -10..=10; volume is 0..=100.
   - **macOS.** `voiceWithLanguage` (the system default when `None`), rate `0.5 * p/100` up to 100% and `0.5 + 0.5 * (p-100)/200` above, volume `v/100`. Interrupt is `stopSpeakingAtBoundary(Immediate)`.
   - **Linux.** Socket: `$SPEECHD_ADDRESS` when it is `unix_socket:<path>` or `unix:<path>`, else `$XDG_RUNTIME_DIR/speech-dispatcher/speechd.sock`. If the connect fails, run `speech-dispatcher --spawn` once (no shell, output discarded) and retry for up to 2 s. Lines end CRLF. Send `SET self CLIENT_NAME <user>:<program>:narration` (each part reduced to `[A-Za-z0-9_-]`), `SET self LANGUAGE <tag>`, `SET self RATE <n>`, `SET self VOLUME <n>` and `SET self PRIORITY message`; then `SPEAK`, the text, and a lone `.`, doubling any leading dot. Interrupt is `CANCEL self`. Read each reply to its last line (`NNN ` rather than `NNN-`), with a 2 s read timeout and a 4 KiB line cap; a code of 300 or more is logged once. A dropped socket reconnects once per utterance. Rate: `(p-100)/2` above 100%, `(p-100)*2` below, clamped to ±100. Volume: `v*2 - 100`. TCP addresses are not supported.
   - **Browser.** `cancel()` to interrupt, then `speak()` with `lang`, `rate = p/100`, `volume = v/100`, and the first voice whose `localService` is true and whose `lang` matches (the page's default when none does). Browsers refuse speech until the player has clicked or pressed a key; a refusal is silent.

7. **The narrator (binding), `euc_ui_core::narration`.**
   ```rust
   pub struct MenuNarrator;
   impl MenuNarrator {
       pub fn new() -> Self;
       pub fn reset(&mut self);
       pub fn update(&mut self, tree: &UiTree) -> Vec<Utterance>;
   }
   pub const NARRATION_STRINGS: [(&str, &str); N];
   pub fn add_narration_strings(table: &mut StringTable) -> Result<(), UiError>;
   ```
   It reads `UiTree::accessibility_tree`, builds nothing and allocates nothing while `a11y_revision` holds, and keeps its own state: it does not share the bridge's `A11yTracker`, because `update` consumes changes. `A11yTracker`'s behaviour does not change.

   In one update, in this order:
   1. **A new screen** (the `Screen` node holding the focus, or the last modal if nothing has focus, differs from last time): its label, interrupting. If it is modal, the labels of its `Text` nodes before its first focusable node follow, so "Quit? Unsaved progress is lost." is heard.
   2. **A new focus**: the focused node's phrase. It interrupts unless step 1 spoke.
   3. **The same focus with a new value, checked state or label**: only the value, state or label, interrupting. A `TextField` is never re-read as the player types.
   4. **Live regions** (`live` not `Off`) that are new or whose label or value changed, label not empty: polite ones queue, assertive ones interrupt. Those already there at the first update after `new` or `reset` are not spoken.

   **Subtitles are never narrated**: the line is already being spoken. `Widget::spoken(&self) -> bool` (default false; `Subtitle` returns true) fills a new `AccessibilityNode::spoken: bool`. Screen readers are not affected and `to_accesskit` ignores it. Toasts are narrated, in play as well as in menus.

8. **Phrases** are MessageFormat 2 messages in the UI's language, with these ids and English text:

   | Id | English |
   |---|---|
   | `narration.button` | `{$label}, button` |
   | `narration.on`, `narration.off` | `{$label}, on`; `{$label}, off` |
   | `narration.state_on`, `narration.state_off` | `on`; `off` |
   | `narration.slider` | `{$label}, slider, {$value}` |
   | `narration.choice`, `narration.meter` | `{$label}, {$value}` |
   | `narration.field`, `narration.field_empty` | `{$label}, text field, {$value}`; `{$label}, text field, empty` |
   | `narration.list` | `{$label}, list` |
   | `narration.percent` | `{$percent :integer}%` |

   Anything else speaks its label. `$value` is the node's `value`, or, when it has only a range, `narration.percent` of its place in the range. An id with no entry in any of the game's tables speaks the built-in English and is **not** reported by `take_missing`; a game that adds the ids is checked like any other key. `Utterance::language` is `A11yUpdate::language`; a phrase that fell back to built-in English still uses it, so a game that ships other languages should translate these ids. The pseudo-locale is not applied to the built-in phrases.

9. **With a screen reader.** `Client` asks `screen_reader_running()` only when the narrator has something to say; if it is true, that output is dropped and any speech is stopped.
   - Windows: `SystemParametersInfoW(SPI_GETSCREENREADER)`, which NVDA and JAWS set. macOS: `NSWorkspace.isVoiceOverEnabled`. Linux and the browser: always false (a page cannot tell; asking on Linux needs D-Bus, UI-28).
   - `ScreenReaderBridge::is_active()` is **not** used: on Windows any UI Automation client activates it, not only a screen reader, and it would silence a player who asked for narration.
   - Microsoft documents that Narrator does not set that flag, so Narrator and menu narration can both speak. Narration is off by default and turned on by hand; the setting's help says to use one.

10. **Client wiring.** `Client` gains `narrator: MenuNarrator` and `speech: Speech` (inactive at first), and `pub fn set_speech(&mut self, speech: Speech)` for a console's or game's own voice.
    - `apply_settings` reads the three keys. Turning `ui.narration` on makes `Speech::system()` (unless `set_speech` gave one) and resets the narrator, so the current screen is spoken at once. Turning it off stops speech and drops the system voice and its thread. It takes effect without a restart.
    - `update_ui`, after the screen-reader block: when narration is on, `narrator.update(ui)`, point 9, then `speech.speak` for each. When off, nothing is built: the HUD's zero-allocation test holds.
    - Offscreen and headless clients never make a system voice. Losing window focus calls `stop()`.
    - It narrates the one tree given to `update_ui`, as the bridge does.
    - Speech goes to the OS, not the engine's mixer: no ducking, no capture.

11. **Settings** (`ui-runtime.settings.ron`, section Accessibility, scope Game, player Profile, phase 5, all `live: true`, no restart).
    - `ui.narration`: unchanged Toggle, default false. Help: "Reads menus aloud with your system's voice. Turn it off if you use a screen reader."
    - `ui.narration_rate`: "Narration speed", Int 50 to 300, default 100, `%`.
    - `ui.narration_volume`: "Narration volume", Int 0 to 100, default 100, `%`.
    - `euc_settings/src/menu.rs` lists all three on the Accessibility page, and `ui.screen_reader`, which is missing from that list today and lands on Interface. Keys `NARRATION_KEY`, `NARRATION_RATE_KEY`, `NARRATION_VOLUME_KEY` sit beside `SCREEN_READER_KEY`.

12. **Tests** (no audio, no OS voice, no sleeps).
    - `euc_ui_core/tests/narration.rs`, asserting the exact `Vec<Utterance>`: `opening_a_menu_speaks_its_title_then_the_focus`, `moving_focus_interrupts`, `each_role_has_its_phrase`, `a_changed_slider_speaks_only_its_value`, `a_modal_reads_its_text_before_the_focus`, `typing_is_not_read_back`, `polite_queues_and_assertive_interrupts`, `subtitles_are_never_narrated`, `nothing_is_built_while_the_revision_holds`, `phrases_follow_the_locale_and_fall_back_to_english_unreported`, `reset_speaks_the_screen_again`.
    - `euc_ui`: `narration_strings_are_valid_messages`, `the_sample_menu_narrates` through a new `UiDriver::narrate(&mut self) -> Vec<Utterance>`.
    - `euc_platform` (always): `utterances_are_cut_at_a_word`, `sapi_text_is_escaped`, `rates_map_to_each_voice` (the mapping functions compile on every target), `an_inactive_voice_does_nothing`. With `speech`, on Linux, against a fake server on a `UnixListener` in a scratch folder: `ssip_speaks_a_message`, `ssip_doubles_a_leading_dot`, `ssip_interrupt_cancels_first`, `ssip_reads_multi_line_replies`, `ssip_survives_a_dropped_or_silent_server`, `ssip_strips_newlines_from_commands` (no text can inject a command). Give `SsipVoice` a private constructor taking the socket path; tests never touch the environment and never spawn the daemon.
    - `euc_client`: `narration_setting_reaches_the_voice` and `narration_off_builds_no_tree`, with a recording `SpeechBackend`; `a_running_screen_reader_silences_narration`, with the check injected as a function pointer.
    - `euc_settings`: the page test covers the four keys.

13. **Done when** (from `engine/`).
    - `cargo test -p euc_ui_core -p euc_ui -p euc_settings`
    - `cargo test -p euc_platform --features speech,accessibility`
    - `cargo test -p euc_client narration`
    - `cargo check -p euc_platform --no-default-features --features speech --target x86_64-pc-windows-msvc`, the same for `aarch64-apple-darwin`, and `cargo clippy -p euc_platform --no-default-features --features speech --target wasm32-unknown-unknown -- -D warnings`; outputs in the PR
    - `cargo run -p xtask -- check-server`, `check-settings`, `loc-keys`
    - last, `cargo run -p xtask -- ci` with cargo-deny run.
    - The `Cargo.lock` diff adds no package. If it does, stop and ask.

    **Review.** `// SAFETY:` on every block; no text reaches SSIP or SAPI unescaped; nothing built with narration off; the `windows` version unchanged; no `cfg` in `euc_client` or `euc_ui`.

14. **Docs in the same PR.** ui-runtime spec (Implementation status, Still to do, CVars owned, the Integration row with platform); platform spec (`speech`); README §8.2; `progress.md` (ui-runtime, platform); `docs/guide/ui.md`, a new "Read menus aloud" section after the screen-reader one (translate the `narration.*` ids; name icon-only controls, which the audit already finds; browsers wait for a click; Linux needs speech-dispatcher; some Windows languages have no SAPI voice); the make-a-game skill's UI step in one clause. Copy this ruling to `reviews/ui31-ruling.md`, and make UI-28's status edits (reviews/ui28-ruling.md, "Do now"). No Open section is marked Decided.

15. **Person checks** (in `Still open:`; `examples/a11y_menu.rs` gains `--narrate`).
    - Person check: on Windows, the sample menu's title, focus moves, toggle and slider are heard; speed and volume change it; fast movement never lags behind; with NVDA running, narration is silent.
    - Person check: the same on macOS, with VoiceOver as the screen reader.
    - Person check: the same on a Linux desktop with speech-dispatcher, and no hang where it is not installed.
    - Person check: the same in Chrome after the first click.
    - Person check: the wording of the phrases in point 8.

16. **Must-nots.** No narration of world objects, dialogue or gameplay. No recorded or generated voices. No cloud speech: text never leaves the machine by the engine's doing (some Chrome voices are remote, which is why point 6 prefers a local one; say so in the guide). No change to `A11yTracker` or `ScreenReaderBridge`. No D-Bus.

17. **Follow-ups.** None filed. If players report missing languages on Windows, a OneCore voice is a new package.

## Conflicts and order

Another agent is building UI-35 and UI-36 now.

| File | UI-35/UI-36 | UI-31 |
|---|---|---|
| `euc_platform/Cargo.toml`, `src/lib.rs` | `preferred_locales()`, perhaps `sys-locale` or OS calls, `web-sys` features | the `speech` feature and module, `windows-sys` and `web-sys` features |
| `euc_ui/src/lib.rs` | `UiSettings::apply` for an empty locale | re-exports and setting keys |
| `euc_ui/src/driver.rs`, `agent_surface.rs` | the tools | one `UiDriver` method; no tool |
| `ui-runtime.settings.ron`, spec, `progress.md`, `docs/guide/ui.md` | `ui.locale` lines | the narration lines |

**Order: UI-35 and UI-36, then UI-31.** Starting UI-31's `narration.rs`, `speech/ssip.rs` and their tests at once is safe (new files); leave the shared files until UI-36 is on main. UI-31 and UI-34 can run side by side: they share only `euc_ui_core/src/lib.rs` re-exports and docs. If UI-29 or UI-30 is started, land UI-31 first, because it adds a field to `AccessibilityNode`.

**Sources.** <https://learn.microsoft.com/en-us/windows/win32/winauto/screen-reader-parameter>, <https://developer.chrome.com/blog/chrome-71-deps-rems/>, <https://chromium.googlesource.com/external/github.com/brailcom/speechd/+/HEAD/doc/ssip.html>, <https://crates.io/crates/tts>, <https://crates.io/crates/ssip-client>.
