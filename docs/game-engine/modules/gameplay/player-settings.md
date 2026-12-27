# Player settings (`euc_settings`)

| | |
|---|---|
| Created | 2026-10-15 |
| Author | Grok 4.7 |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L4 Gameplay |
| Crate(s) | `euc_settings` |
| Depends on | [reflection](../core/reflection.md) (`CVar`, `LocKey`), [platform](../core/platform.md), [input](input.md), [rhi](../rendering/rhi.md) (adapter info and the canned timed pass for the probe), [renderer](../rendering/renderer.md) (its quality tier for the preset), [ui-runtime](ui-runtime.md) (same layer, a listed peer edge: the Settings screen is drawn with its widgets) |
| Used by | Game crates (the Settings screen on their menus), [online-services](../networking/online-services.md) (profile bytes from P3, moved by the game client; no crate edge), [telemetry-liveops](../build-ops/telemetry-liveops.md) (the allow-listed `SettingsApplied` event) |
| Phase first needed | P2 (v1). P1 saves volume and bindings without this crate. Hardened at each phase through P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_settings` keeps a machine document and a profile document as versioned RON with non-default values only, saved through the platform file layer on every change. A file that cannot be read is renamed aside and the session boots with safe video (windowed 1280x720, Low, vsync on). `SettingsStore` resolves the catalogue's player rows and writes them to cvars by key (`apply_cvars`); restart rows keep their boot value. Presets Low to Ultra come from each row's `tiers`; editing a tiered row stores the rows and reads Custom. Display changes stage, count down `settings.confirm_timeout_s`, and revert unless confirmed (`stage_display`, `tick_display`, `confirm_display`, `cancel_display`). The GPU probe turns adapter facts (`AdapterFacts`: kind, memory, caps and the time of the RHI's canned timed pass at 1080p) into a recommended preset and caches it by GPU name. `SettingsStore::probe_device` fills the facts from a device (`adapter_facts`) and runs the pass only for a GPU it has not cached, before the first interactive frame; software rasterisers skip the pass, and `probe_headless` skips the probe with no adapter. The pass can only lower the memory-based preset (`timed_tier`: within 3 ms of a 1080p frame allows Ultra, 8 ms High, 20 ms Medium, slower Low; calibrated in SET-02, see below). A hardware adapter that reports no memory, as every adapter does through `wgpu`, is ranked by the pass alone, up to High for a discrete part and Medium for any other; with no pass either, a discrete part gets Medium and any other Low. The menu model (`build_menu`) lists live player rows by page with `LocKey` names, greys options that are not built, and marks dead-zone rows with their stick; `dead_zone_preview` feeds the UI's `StickView`. `apply_input` applies dead zones, curves, invert, look speed, vibration strength and bindings through input. `import_p1` reads the phase 1 binding and volume files once and remembers it. The player Settings screen ships here for any game to put on its menus. `PlayerSettings` opens the store over the engine's built-in catalogue (`ENGINE_SETTINGS`, the `.settings.ron` files with player rows) plus any module of the game's own, narrowed to the rows the game honours (`PlayerSettingsDesc`); it turns a page into a view of controls (`SettingsView`: toggles, sliders, choices, volume in percent, monitors, sizes and refresh rates from the platform, the preset's Custom and Recommended notes, which rows hide when they would change nothing), and carries out what the player did (`run` → `ScreenEffect`: a new page, a changed row to apply, a display mode to apply, or leaving, with a display mode not kept put back). `SettingsScreen` draws the view as a menu screen with `euc_ui` widgets (title, page tabs, the display countdown with Keep and Revert, the rows with their notes, the stick visualiser for the focused dead-zone row, Back), sets changed values in place so the list keeps its scroll, rebuilds a changed page focused where it was, and turns the UI's commands into `ScreenCommand`s. A game supplies its class names (`ScreenStyle`, or the default `SCREEN_STYLE` sheet) and may override the screen's English strings (`SCREEN_STRINGS`). `device_facts` and `renderer_tier` connect the probe and the preset to the device and renderer. A game puts it on its title and pause menus in its own theme's classes, and the game client takes the probe's preset from the window's device with the timed pass on first launch.

**Done (phase 3).** Session locks (`SessionLocks`, `LockRule`): a mode pins a row to a value, keeps a number in a range or forbids choices; `SessionLocks::from_post_rules` turns a post profile's rules (the competitive profile) into locks; it is behind the crate's `post` feature, which the client's `world` feature turns on, so a 2D client links no post stack (KERN-19, done). The resolved values follow the locks while the documents keep the player's values, so lifting the locks brings them back; a write the lock refuses is `SettingsError::Locked` with the reason. On the Settings screen a pinned row is disabled with the reason as its note, a range narrows the slider and forbidden options leave the choice. Look units (`LookUnits`): centimetres per turn and DPI to counts per turn and degrees per count, the same distance at a new DPI, a sensitivity carried over from another game (`cm_from_degrees_per_count`), and zoom as the aim ratio blended towards the field-of-view ratio by monitor matching; the centimetre and DPI rows carry a note with the counts per turn. Roaming (`settings.roaming`): `export_roaming` writes the profile rows, bindings and a change stamp per category (menu page, or bindings); `import_roaming` takes each category only where its stamp is newer, and ignores machine rows, unknown rows and fields that are not profile fields (a resolution in the blob changes nothing). `settings.applied`: every commit is noted, and `PlayerSettings::take_applied` gives the seven allow-listed props (`SettingsApplied`: preset, width, height, upscaler, frame cap, HDR, device kind) for the game client to forward to telemetry.

**Done (controls page and agent surface, SET-01).** `PlayerSettings::binding_rows` lists the actions a game names, each with two keyboard slots and one gamepad slot as input has them bound (`ActionMap::binding_in_slot`), its name as a string id from the action's qualified name, and the control's name or "Empty". `start_rebind` listens through input's `listen_slot`; `poll_rebind` reports listening, the first press of the cancel control, a bound control (saved in the profile at once with `set_bindings`), a conflict with the actions that already use the control, or a cancel. `answer_conflict` swaps (the other action takes this slot's old control, and it is saved) or keeps both. The game fills `SettingsView::bindings` on the Controls page; `SettingsScreen` draws a row per action with a button per slot, shows "Press a control" in place while one listens, and under a conflict a note with Swap (focused) and Cancel, sending `ScreenCommand::Rebind` and `ScreenCommand::Conflict`, which `run` turns into `ScreenEffect::Rebind` and `ScreenEffect::Conflict` for the game to pass on with its action map. `euc_client` does that for a game on its client: `Client::settings_screen` fills the rows from the game's own actions (`Input::game_actions`), `Client::run_settings` starts a rebind or answers a conflict, `Client::poll_rebind` reports it each frame, and leaving the screen stops a rebind still listening. A session lock on `input.bindings` keeps every binding: the slots are disabled with the reason, and `start_rebind` is refused. `PlayerSettings::apply(key, value)` writes one row as the screen does (display rows staged), with session locks checked on both paths. The `settings_*` tools of the engine's MCP server work on a headless store in memory: `settings_catalogue` (rows, page, scope, value, state, cost and lock), `settings_document` (`machine` or `profile`), `settings_apply` (a patch; locked rows come back refused with the reason), `settings_revert_display` and `settings_locks`. The spec's `settings.get` is `settings_document` because `settings_get` already reads module settings. Rebinding has no tool yet: listening needs input events.

**Done (probe bands calibrated, SET-02).** Measured on 2026-10-23 with `cargo run --release -p euc_settings --example gpu_probe` (five runs of 32 passes within 2 s at 1280×720, scaled to 1080p):

| GPU | Driver, backend | 1080p pass | Tier |
|---|---|---|---|
| NVIDIA GeForce RTX 4070 Laptop GPU (0x10de:0x2860, discrete) | 566.24, Vulkan | 5,196 µs median (5,154 to 5,219) | High |
| Intel Iris Xe Graphics (0x8086:0x9a49, integrated) | 101.6737, Vulkan | 13,731 µs median (13,728 to 13,735) | Medium |
| lavapipe (llvmpipe, Mesa 25.2.8, four cores) | Vulkan, CPU | 272,058 µs median | Low (software, skipped in the probe) |

The reference GPU lands in High with half again of headroom (High ends at 8 ms), Ultra asks for about 1.7 times its speed (3 ms), and Medium reaches to four times slower (20 ms). The old estimates (2, 5 and 15 ms) put the reference GPU in Medium. The integrated Iris Xe, about 2.6 times slower than the reference, lands in the middle of Medium by its time alone; since SET-27 it is recommended Low. A desktop card faster than the reference would still check the Ultra band.

**Done (agent surface in this crate, SET-10).** The `settings_*` tools (`settings_catalogue`, `settings_list`, `settings_get`, `settings_set`, `settings_document`, `settings_apply`, `settings_revert_display`, `settings_locks`) live in `SettingsSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and read the catalogue and saved values through reflection's settings files reader (REFL-09). `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (look rows and the first-launch card, SET-03, done).** The look rows (`input.mouse.cm_per_360`, `input.mouse.dpi`, `input.mouse.aim_ratio`, `input.mouse.monitor_match`) are all live, so the menu shows them: input reads them into `MouseSensitivity`, and `InputRuntime::apply_cvars` sets the look latch's rate from them, at the hip or, after `InputRuntime::set_aim`, through a zoom. `LookUnits` uses input's formula, so there is one copy of it. The first-launch card (`FirstLaunchCard`, from `PlayerSettings::first_launch_card`) carries the recommended preset, the brightness slider's start, the `BrightnessPattern` (black, a square at 0.06 that should be only just visible and one at 0.02 that should not, through `apply_brightness`, a power curve that is the identity at 0.5), and the game's photosensitivity `LocKey`. A first launch marks the card pending in the machine document (`first_launch_card`). `finish_first_launch` writes `settings.brightness` and clears the mark, so the card shows once, or again only if the player quit before confirming. A document from before the card has no mark and never shows it. `settings.brightness` stays not live until the renderer reads it. Tests: `look_rows_round_trip_through_input`, `rows_input_does_not_read_stay_hidden`, `first_launch_shows_the_card_once`, `an_install_from_before_the_card_never_shows_it`.

**Done (frame cap, aim assist tiers and subtitles, SET-04, done).** The frame cap rows are the kernel's `kernel.pacing` (display refresh, frame cap, unlimited, low latency) and `kernel.pacing_hz` (0 follows the display): now machine player rows on the Display page, and live, because the game client reads them in `apply_settings` when the game shows them. `FrameCap` reads them, `cap_hz` gives the rate (the monitor's refresh at 0, from `PlayerSettings::refresh_hz`), and `SettingsApplied.frame_cap` reports `vsync`, `unlimited`, `low_latency`, `cap:<hz>` or `cap:display` instead of the present mode. The aim assist tier rows (input, INPUT-05) and the subtitle size and background rows (UI) were already live and show on the Controls and Accessibility pages. `SessionLocks::from_rules` turns the settings rules a mode turns on into locks: the competitive rules pin the frame pacing row to low latency (greyed with the reason), and a mode's aim assist limit leaves the higher tiers out of the menu while input caps the tier in force. Subtitles are accessibility rows and no mode locks them. Tests: `settings_applied_reports_frame_cap`, `the_new_rows_show_on_their_pages_with_their_scope`, `competitive_rules_lock_the_frame_cap_and_not_subtitles`, `a_mode_limit_caps_the_aim_assist_tier`.

**Done (first-launch values and options that are never offered, TELE-14, done).** A setting may declare `first_launch`, a value `SettingsStore::open` writes into the profile only on a true first launch (neither file present, never after a file was set aside), without a roaming stamp. A choice option may say `offered: false`. The menu lists it only while it is the value in force, and `SettingsStore::set` (so `PlayerSettings` and the screen), `settings_set`, reflection's game-value loader (`files::load_values`), `import_profile` and `import_roaming` refuse or drop it, and `export_roaming` leaves it out. A roaming import removes a first-launch value in all cases, so a copy from another device always wins. A reset, a lost or set-aside profile and a missing row give the default. `telemetry.consent` uses both: its default stays `none`, and `unasked` is written only by a first launch, so no profile migration is needed. The settings check (`Catalogue::problems`, `value_problems`) refuses a `first_launch` that is not an option of a player profile choice and is not the default, an option that is not offered used as the default, a choice with fewer than two offered options, and a saved game or project value that is not offered. Tests: `tests/consent_first_launch.rs` (`first_launch_writes_unasked_once`, `a_lost_or_reset_consent_reads_as_none`, `unasked_is_never_offered`), `settings_set_refuses_a_value_that_is_not_offered` and `euc_reflect`'s `a_saved_value_that_is_not_offered_is_not_loaded`.

**Done (roaming through online services, SET-05, done).** `euc_client::ProfileRoaming` syncs the profile document with the account's profile bytes: it reads them, merges them with `import_roaming`, writes `export_roaming`'s result with the revision it read, and on an `Aborted` write (another machine went first) tries again, three tries in all. It writes nothing when nothing changed, and nothing leaves the machine with `settings.roaming` off. Machine rows never roam either way. It sits in the game client, behind its default `online` feature, so `euc_settings` and `euc_online` do not depend on each other.

**Done (open-world graphics rows, SET-06, done).** The P4 rows of "Pages by phase" are machine player rows on the Graphics page, each a live setting its module already reads. View distance is the tree impostor distance (`foliage.impostor_distance_m`) and geometry detail (`geo.error_threshold_px`); volumetrics are cloud rendering (`r.env.cloud_mode`) and the volumetric fog distance (`r.env.fog_far_m`); shadow distance is `r.shadow.distance_m`. Each has `tiers`, so the presets set them (the values for the four new tier lists are chosen in SET-06, with High at the old default). Ground cover, motion blur and depth of field (off by default), dynamic resolution and HDR were already player rows. `Page::of` puts `geo.` and `terrain.` keys on the Graphics page; `env.` (time of day) and `world.` (streaming) stay off it. The HDR rows (`HDR_KEYS`: output mode, paper white, peak) show only after `PlayerSettings::set_display_hdr(true)`, which the game calls when the swapchain offers an HDR format; the platform does not report HDR yet. `SettingsApplied.hdr` is now off for `sdr` (it read any mode but `off` as HDR). Tests: `tests/open_world.rs`.

**Built (a page ranks its GPU without blocking, SET-14, done).** A browser reports no video memory and a page cannot wait for the timed pass, so on a page's first launch the client starts the canned pass without waiting (`euc_rhi::start_timed_pass`, through `euc_settings::PendingFacts`), polls it each frame, and records and applies the recommended preset when its GPU timestamps land, a few frames in. The pass alone ranks the GPU there, up to Medium (the browser reports no device type either). A page without GPU timestamps keeps no recommended preset, and the client says so. Natively the blocking pass still runs before the first frame.

**Done (the page probe spread over frames, SET-15).** The page's probe submits at most two passes a poll (`PROBE_PASSES_PER_SUBMIT`), one submit a frame, the warm-up a frame before the timed passes, so a weak GPU never stalls one frame for the whole probe. Each batch is timed from its first pass's begin to its last pass's end and divided by its passes, since Chrome quantises timestamps to 100 µs and drops a zero-length pass. A preset or quality row the player sets after the window opened (a startup option, the first-launch card, a URL parameter) stays: the late ranking records `recommended` but applies its preset only when nothing changed since (`SettingsStore::quality_edits`, `first_launch_since`). A probe whose readback never lands gives up after `PROBE_GIVE_UP_POLLS` (600) polls and reports the GPU unranked. The SET-14 tests fail instead of skipping under `EUC_REQUIRE_GPU=1` when the adapter has no timestamps.

**Done (a game's locks stay, SET-12, done).** Over a running game's store, `settings_locks` is refused, so the game's session locks hold.

**Done (a game's saved values on the client, SET-11, done).** A game hands `PlayerSettings` its `config/<module>.ron` values through `PlayerSettingsDesc::with_game_values`, usually built into its program with `game_values!` (`GameValues::read_dir` reads a folder at run time). They resolve under the player's values and over the catalogue: a row with no player scope takes the game's value whether or not the game lists it, and nothing the player does changes it; an untiered player row starts at it (the player's value wins, a reset returns to it); a tiered row keeps following the preset. Values a game may not save are dropped and reported in `LoadReport::game_values`. `online.max_rtt_ms` is live through `Client::region_choice()`. Tests: `tests/game_values.rs`.

**Done (the settings check counts a reader in any engine crate, SET-13, done).** The settings check (`euc_knowledge::settings::check`, run by `xtask check-settings` and `cargo test -p euc_knowledge`) indexes every engine crate's `src/` once and counts a live setting read when any crate names its key, not only its own module's crates. `Report::reads` lists each live setting's readers; `check-settings` prints the settings read only outside their module (today `gameplay.competitive`). A setting constant (a `&str` constant whose doc comment opens with its own value) whose key no settings file declares fails. `gameplay.competitive` is live.

**Still to do.** The renderer reading `settings.brightness` in post's SDR output transform (with `apply_brightness`'s curve), and a game drawing the first-launch card. Measuring a desktop card faster than the reference against the Ultra band, tools that rebind and that apply a whole profile in a headless session, and the online-services hand-off of the roaming bytes. The variable-refresh default (a frame cap 3 Hz under the monitor's maximum when it reports VRR) needs VRR detection; there is no refresh-minus-3 choice yet. Adapter memory: the RHI reports none through `wgpu`, so the probe cannot give a known 12 GB card Ultra.

**Done (a Phone preset, SET-20, review).** `Tier::Phone` sits below Low. A setting names its value there with `phone`, else it takes its Low value. A browser on a phone or tablet starts on it, with no timed pass; a saved preset stays.

**Done (automatic quality steps, SET-21, review).** With `settings.auto_quality` (on at Phone) the client takes the steps of a `QualityLadder` one at a time while frames run slow, judged by frame intervals, and gives them back slowly. The engine has a standard list; a game sets its own with `Client::set_quality_ladder`, including steps that are only a name it acts on. The steps are a layer over the player's settings and are never saved. Once a step is taken, a game past 1.4 times its target's frame time takes the next after one slow second instead of two, and Phone aims for 45 frames a second where the other presets aim for 60 (SET-22, review).

**Built (more pad slots, SET-23, review).** `PlayerSettingsDesc::with_gamepad_slots` shows up to four pad buttons an action, each rebound on its own, in the letters of the player's pad.

**Built (automatic quality on a chip that slows itself down, SET-24 to 26, review).** The client feeds the ladder the GPU's frame time and the time of a pass of fixed work. When that pass takes 1.3 times its best, the steps are kept, since the chip has slowed and they do help. Quality comes back one step at a time, never all at once. The standard list has ten steps; after the first three a view can be lit by the short lighting program. Only another preset starts the steps again, and steps that would change nothing on screen are passed over.

**Built (integrated graphics start lower, SET-27, review).** An integrated part is recommended Medium only when the timed pass takes 8 ms or less, so the Iris Xe in the table above is recommended Low now.

## Purpose and scope

`euc_settings` is the player's saved configuration and the rules for applying it. Rendering,
audio, input and UI keep owning the effects. This crate owns the two documents, the menu model,
first launch, confirm-and-revert, session locks, and which values may leave the machine.

A cvar is a live tunable. A player setting is a choice the player made, stored, and written
into those cvars. The editor's `cvars.ron` is neither document.

**In scope**

- Machine document and profile document, schema version, migration, save-on-change.
- Mapping a saved choice onto cvars tagged `player`, including preset → scalability tier.
- Menu model: pages, search, descriptions, cost tags, reset, locked rows.
- Display apply with a 15 second confirm, and safe video boot.
- First-launch card. Not a wizard.
- Session locks shown in the menu. The session owns the rule; this crate enforces it on the client.
- Allow-listed telemetry of a few hardware choices.

**Out of scope (owned elsewhere)**

- Scalability implementation, upscalers, HDR output, post filters: [post-upscaling](../rendering/post-upscaling.md), [renderer](../rendering/renderer.md), [lighting-gi](../rendering/lighting-gi.md), and the other rendering modules. They tag cvars. They do not open a menu.
- Binding evaluation, dead zones, gyro, aim assist: [input](input.md). This crate stores the numbers and calls `Rebinder`.
- Bus mixing, HRTF, the competitive duck cap: [audio-engine](../audio/audio-engine.md).
- Widgets, palettes, subtitles, screen reader, glyphs: [ui-runtime](ui-runtime.md).
- Window and monitor enumeration, OS accessibility hints: [platform](../core/platform.md).
- Present mode and frames in flight: [rhi](../rendering/rhi.md).
- Account login and byte storage: [online-services](../networking/online-services.md). It stores the profile document. It does not interpret it.
- World saves: [gameplay-framework](gameplay-framework.md). A night's take is not a setting.
- Dev cvars, the editor cvar panel: [reflection](../core/reflection.md) and editor-shell (studio).

## Practice

These are the rules the menu is built to. The decision log records the ones that had a real alternative.

**Display.** Borderless fullscreen is the default. On current Windows the flip-model swapchain gives that mode the same present path as exclusive fullscreen, and it survives alt-tab. Exclusive fullscreen stays in the list for the driver paths that still need it. Resolution and refresh come from the monitor the window is on, and the native mode is marked.

**Variable refresh.** When the monitor reports VRR, the default is VSync on and a frame cap 3 Hz under the maximum refresh. That keeps the display inside its variable range. VSync on with no cap falls out of that range and picks up a frame of latency. With no VRR, the competitive default is VSync off, low-latency present, and no cap.

**Swapchain apply.** Resolution, mode, refresh, monitor and HDR can blank the display. Apply them together, show a 15 second countdown, and revert on timeout or on the cancel action. The player confirms to keep the pending machine document. Every other setting applies as soon as it changes.

**Safe video.** A launch flag `safe-video`, or Shift held through the first pump, loads the primary monitor, windowed 1280×720, the Low preset, VSync on, upscaler off, frame generation off. If the last run never confirmed a swapchain change, the next boot does the same and the title offers the display page.

**Presets.** Phone, Low, Medium, High, Ultra, and Custom. A short GPU probe (a few hundred milliseconds of a canned pass) plus dedicated VRAM picks Recommended. A GPU-name table treats a laptop part as a desktop part, so it is not the source. Changing one row sets the label to Custom and leaves the other rows. The probe result is cached on the machine document and rerun when the GPU name changes.

**Upscaling is one control.** Native, Quality (67% each axis), Balanced (58%), Performance (50%), Ultra Performance (33%). DLSS, FSR, XeSS and in-house TAAU share those names. The default, Automatic, picks the vendor plugin from what the device actually has, with TAAU as the fallback. A player can also pick TAAU or a vendor plugin by name, and the in-house ML upscaler once a person has approved it. Sharpen is one slider. If the upscaler sharpens, post does not sharpen again.

**Frame generation.** Off by default. The row shows `added_latency_ms` from post. It is refused when the measured base rate is under 40 fps, and the competitive profile forbids it. The HUD stays on the present path post already specifies.

**Cinematic effects default off.** Motion blur, depth of field, film grain, chromatic aberration and vignette are off at first boot. Players disable this set more than any other. A race may still ship a playlist value; the engine default is off. Competitive already forbids depth of field, motion blur and frame generation.

**Anisotropy.** 8× on Low, 16× on every preset above. It is cheap next to the shimmer it removes.

**Textures and VRAM.** The texture row warns when the estimated pool exceeds dedicated VRAM. The warning is a label, not a silent mip drop.

**Fairness is not a graphics row.** Fog density, smoke opacity floors, and the competitive exposure range stay where [time and weather](../world/time-weather.md) and [VFX](../rendering/vfx.md) already put them. The menu does not offer a way to see through them.

**Field of view.** When a game registers FOV, the number is horizontal degrees at 16:9, applied Hor+: a wider aspect gains horizontal view and keeps vertical view. Camera distance is a different row. This crate does not pick a game's camera. The game registers the range.

**Mouse look.** Store centimetres per 360° and a DPI the player can type. Raw counts do not carry DPI. The widget shows the distance, not a 0–100 coefficient. Hip is that distance. Aim and each zoom step are ratios on it. Changing FOV keeps the distance (the scale is recomputed). Monitor-distance matching for zoom is optional and defaults to 0% (the aim ratio alone). Raw input is on. Smoothing is off. Acceleration is off. Invert X and invert Y are separate. The slider runs 1–100 cm; a typed value may be 0.5–200 so a small movement or a long one are both possible. Default is 28 cm at 800 DPI, and a game may override the default in its registration.

**Gamepad look.** Stored as degrees per second at full deflection. Default 180, range 30–720. Dead zone is radial, inner 0.12, outer 0.04, per stick, with the stick position drawn while the row is focused. Axial is an option. Trigger thresholds are separate. Vibration intensity and adaptive-trigger intensity are separate; 0 is off, not a small rumble. Aim assist is Off, Low, Standard or High. A playlist may clamp it. The client cannot raise it past the clamp, and the server still audits the delta.

**Bindings.** Keyboard and gamepad are stored apart. Rebinding one does not write the other. Two keyboard slots per action. Listen mode uses the cancel action to abort, and that press does not become the binding. Binding the cancel action takes a second press. A conflict offers a swap. An action tagged `required` cannot be left with no binding on a device family that is connected. Search covers the localised name. Reset page and reset all ask first. Glyphs follow the connected device and the current binding.

**Gyro.** Shown when the device reports it. Default on for a handheld, off for a desk pad. Sensitivity stays in real degrees, as input specifies. Flick stick is off unless the player turns it on.

**One device, once.** A virtual pad from the OS or from Steam Input is the device it presents. The game does not also sample the underlying HID. Platform reports that the device is virtual.

**Menus.** D-pad and face buttons move and confirm. The stick is not required.

**Audio.** Each bus is a 0–100 slider. Gain is `(percent / 100)²`, stored as dB. 0 is silence, 100 is 0 dB. Buses already in the mixer: master, music, effects, dialogue, UI, ambience, voice. A bus with nothing routed to it is hidden. Mute on focus loss defaults on. Output is shared mode, with a device picker. Speakers or headphones is a choice; HRTF is available on headphones. Mono mix is a row. Dynamic range is Full or Night. Night does not lift the competitive duck cap.

**Accessibility.** The bar for a shipping game that has speech, colour and timed input: every gameplay action can be rebound, hold or toggle where the action allows it, subtitles for speech, speaker names, no meaning carried by colour alone, text size, separate volume buses, and a photosensitivity limit. Colour-blind support changes the UI palette first. The post filter is a second control with a strength, not the only fix. Screen-reader narration of menus lands with the UI accessibility tree. None of these sit inside a difficulty preset. This crate does not invent a difficulty row. A game may register gameplay rows of its own.

**First launch.** One card, then the title: the recommended preset, a brightness pattern (two dark squares, one only just visible), and a photosensitivity line the game supplies as a `LocKey`. Language starts from the OS locale. If platform reports reduced motion or high contrast, those bits start on. There is no multi-page wizard.

**Two stores.** The machine document holds display, graphics, HDR calibration, the audio device, and speakers versus headphones. It is never uploaded. The profile document holds bindings, look, dead zones, volumes, subtitles, language, accessibility, HUD, and game-registered rows. From P3 it may roam with the account, newest category timestamp wins, and a blob that contains machine fields is ignored.

**Locks.** A locked row stays on screen, disabled, with the reason. Hiding it reads as a missing option.

**Telemetry.** One event, `settings.applied`, with preset name, output resolution, upscaler name, frame-cap mode, HDR on or off, and device kind. No bindings, no centimetres, no DPI, no free text.

**Console and handheld.** A console build shows Performance and Quality, plus Balanced only if the game registers a third budget. It does not show the PC list. A handheld report (Steam Deck-class included) only changes which preset is Recommended. The PC list stays.

## What to build

1. **Documents**: `MachineSettings` and `ProfileSettings`, reflected, versioned, migrated. Save on every committed change. Write to the platform user directory, not beside the executable.
2. **Cvar bridge**: read `player_scope` on a cvar (`Machine`, `Profile`, or none). None is a dev cvar and is not listed. Apply writes through `CVar::set`. A `restart` cvar shows "takes effect on restart" and keeps the pending value.
3. **Presets**: a table from Phone/Low/Medium/High/Ultra to the scalability cvars each module registered. Custom stores the rows. Recommended is a mark, not another tier.
4. **Probe**: timed GPU pass plus VRAM. Cache the result with the GPU name.
5. **Display transaction**: stage swapchain fields, present, countdown 15 s, commit or revert the machine document. Safe video path as above.
6. **Menu model**: pages Display, Graphics, Audio, Controls, Accessibility, Interface, Gameplay. A page with no rows is hidden. One search box over name and description. Each row has a `LocKey` name, a `LocKey` description, a widget kind, and optional cost tags (`Gpu`, `Cpu`, `Vram`, `Latency`).
7. **Controls page**: calls input's rebind, preset and accessibility APIs. Draws the stick while a dead-zone row is focused. Converts cm/360 and DPI into the scale input applies with input's `look_scale_from_cm`, using the game's current horizontal FOV.
8. **Locks**: `SessionLocks` pushed by the mode. A locked field cannot be written. The stored profile keeps the player's value for when the lock lifts.
9. **First-launch card** and the brightness pattern.
10. **Roaming**: export and import the profile document only. Reject machine fields on import.
11. **Telemetry**: publish a `SettingsApplied` event with the allow-listed props when a machine or profile document commits. `TelemetrySink` is in L5, so this crate does not call it; the game client or [telemetry-liveops](../build-ops/telemetry-liveops.md) forwards the event as `settings.applied`, and consent applies there.
12. **Agent surface**: read both documents, apply a profile in a headless session, dump the row catalogue.

## How it works

```mermaid
flowchart LR
    DOC[Machine file + profile file] --> SET[euc_settings]
    CLOUD[Account profile bytes<br/>from P3] -->|profile only| SET
    SET -->|CVar::set| LIVE[Live cvars]
    LIVE --> R[Renderer, post, RHI]
    LIVE --> A[Audio]
    LIVE --> I[Input]
    UI[Game menu<br/>ui widgets] --> SET
    MODE[Mode SessionLocks] --> SET
    SET --> TEL[settings.applied]
```

Boot reads the machine document before the first swapchain resize, then the profile. Missing
files mean first launch: probe, write defaults, show the card. A failed migration renames the
bad file aside and boots safe video rather than guessing.

The menu never writes a cvar itself. It commits a document, and the bridge applies the diff.
Swapchain fields are the exception: they stage, present, then commit only on confirm.

Console Performance and Quality are presets. They write the same cvars. The page is the only
difference.

### Before this crate (P1)

The P1 game links audio and input, not `euc_settings`. Its settings screen still follows
the rules that already have something to control:

- Master, music and effects, each a 0–100 slider with gain `(percent / 100)²`, stored as the bus dB cvars. 0 is silence.
- Key rebinding with listen, cancel that does not bind, conflict swap, two keyboard slots, reset, and save on change into the input `BindingProfile`.
- Keyboard and gamepad stored apart.
- No graphics page, no FOV, no cloud, no probe. Borderless stays the platform default.

P2 reads that `BindingProfile` and those bus values into the new documents once, then writes only the documents.

### Pages by phase

Rows appear when the owning module has registered a player cvar. A later phase does not show an empty foliage row in the ring.

| Page and rows | Phase | Effect owner |
|---|---|---|
| Master, music, effects. Key rebinding as in P1 above | P1, without this crate | [audio](../audio/audio-engine.md), [input](input.md) |
| Display page, confirm and revert, safe video, brightness. Presets, probe, Recommended. Anisotropy, textures, shadows, lighting, effects, post. Grain, chromatic aberration, vignette default off. UI scale. Mute on focus loss. Dead-zone visualizer, curves, invert, haptics intensity, hold or toggle. Handheld only changes Recommended | P2 | platform, RHI, renderer, lighting, post, UI, input, audio |
| cm/360, DPI, aim ratios, zoom ratios, monitor-distance default 0%. Aim assist tiers. Raw input stated in the description. Low-latency mode, upscaler, frame cap. Locks visible, including the competitive post profile. Subtitles for speech. Profile roaming, graphics excluded. `settings.applied` | P3 | input, post, RHI, UI, online, telemetry |
| View distance, foliage, volumetrics, shadow distance. Motion blur and depth of field, default off. Dynamic resolution. HDR output and HDR calibration when the display reports HDR. Wheel rows only if a wheel is connected. Camera shake if the game registers it | P4 | geometry, terrain, environment, lighting, post, input |
| Accessibility page complete: palettes, caption track, text scale, high contrast, reduced motion, menu narration. Speech language separate from text. Ray tracing master, default off on PC min. Console Performance / Quality | P5 | UI, post, lighting, platform |
| Voice bus, push-to-talk default, open mic, threshold. Session lock reasons on races and co-op activities. Dashboards may chart the allow-listed event | P6 | audio, online, telemetry |
| User switch reloads that user's profile and leaves the machine document. Suspend and resume keep the last confirmed mode. Certification uses the same pages | P7 | platform, online |

## Data formats and schemas

Machine file `machine_settings.ron` and profile file `profile_settings.ron`, in the platform
user directory. Non-default fields only, plus `schema_version`.

```rust
#[derive(Reflect, Clone)]
pub struct MachineSettings {
    pub schema_version: u32,
    pub monitor: Option<MonitorId>,
    pub mode: WindowMode,
    pub resolution: UVec2,
    pub refresh_mhz: u32,
    pub vsync: VSyncMode,                 // Off, On, Adaptive
    pub frame_cap: FrameCap,              // Unlimited, Refresh, RefreshMinus3, Custom(u16)
    pub low_latency: LowLatencyMode,      // Off, On, OnPlusBoost
    pub hdr: bool,
    pub hdr_peak_nits: f32,
    pub paper_white_nits: f32,
    pub brightness: f32,
    pub preset: QualityPreset,            // Phone, Low, Medium, High, Ultra, Custom
    pub upscaler: UpscalerChoice,         // Auto, Taau, Fsr, Dlss, Xess, Ml; absent vendors fall back to Taau
    pub upscaler_quality: UpscaleQuality, // Native, Quality, Balanced, Performance, UltraPerformance
    pub sharpen: f32,
    pub dynamic_resolution: bool,
    pub frame_generation: bool,
    pub audio_device: Option<AudioDeviceId>,
    pub headphones: bool,
    pub gpu_name: String,                 // probe cache
    pub recommended: QualityPreset,
}

#[derive(Reflect, Clone)]
pub struct ProfileSettings {
    pub schema_version: u32,
    pub bindings: BindingProfile,         // input's document, keyboard and pad apart
    pub yaw_cm_per_360: f32,
    pub mouse_dpi: u32,
    pub aim_ratio: f32,
    pub zoom_ratios: Vec<f32>,
    pub monitor_match: f32,               // 0.0..=1.0, default 0
    pub invert_x: bool,
    pub invert_y: bool,
    pub pad_look_deg_per_s: f32,
    pub volumes_db: BTreeMap<BusId, f32>,
    pub mute_unfocused: bool,
    pub hrtf: bool,
    pub mono: bool,
    pub dynamic_range: DynamicRange,      // Full, Night
    pub accessibility: AccessibilityPrefs,
    pub language: LanguageId,
    pub speech_language: LanguageId,
    pub game: BTreeMap<SettingId, Value>, // rows the game registered
}
```

`AccessibilityPrefs` holds subtitle visibility, size, background, speaker names, captions,
text scale, HUD scale, palette (`Off`, `Protan`, `Deutan`, `Tritan`), filter strength,
high contrast, reduced motion, narration, and 0–100 shake and head-bob when registered.

Upscale fractions, fixed: Native 1, Quality 0.67, Balanced 0.58, Performance 0.50,
Ultra Performance 0.33.

Volume: stored dB = `20 * log10((percent / 100)²)` for percent in 1..=100, and a hard mute at 0.

**CVars this crate reads.** It registers none of the rendering or audio cvars. Reflection's
`CVarDesc` gains `player_scope: Option<PlayerScope>` (`Machine` or `Profile`) and
`cost: Option<CostTag>`. Modules tag their own. Untagged cvars stay out of the menu.

**Telemetry event** `settings.applied` props, and no others: `preset`, `width`, `height`,
`upscaler`, `frame_cap`, `hdr` (bool), `device_kind`.

## Integration points

| Module | Settings consumes | Settings provides |
|---|---|---|
| [reflection](../core/reflection.md) | `CVar::set`, `player_scope`, `cost`, `LocKey` (row names, descriptions, the photosensitivity line) | Document migration via the same `Reflect` path |
| [platform](../core/platform.md) | Monitors, modes, HDR and VRR flags, user directory, `AccessibilityHints`, virtual-device flag | Safe-video request at boot; mode changes through the window API |
| [input](input.md) | `Rebinder`, `BindingProfile`, `required` on `InputAction`, `look_scale_from_cm` | Saved look and dead-zone numbers |
| [ui-runtime](ui-runtime.md) | `UiTree` menu screens, the Panel, Text, Button, Toggle, Slider, Choice, List and StickView widgets, `UiCommand`s, string tables and style classes (a same-layer edge listed in `xtask`'s peers) | The row model, including the search string and lock reasons, and the Settings screen built from it |
| [post-upscaling](../rendering/post-upscaling.md) | Latency figure, competitive profile id, HDR calibration data | The player's post choices, already expressed as post's cvars |
| [rhi](../rendering/rhi.md) | Present mode and frames in flight, as cvars RHI already owns | — |
| [audio-engine](../audio/audio-engine.md) | Bus ids and dB cvars | Volume, device, HRTF, mono, dynamic range, and the speech language audio picks dialogue banks from |
| [online-services](../networking/online-services.md) | Opaque profile bytes and a timestamp per category, handed over by the game client (no crate edge upward) | The profile document bytes. Machine bytes are not offered |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — (no crate edge upward) | A `SettingsApplied` event with only the props above, forwarded as `settings.applied` with consent applied by telemetry |
| [anti-cheat](../networking/anti-cheat.md) | — | Nothing. Locks are not an integrity signal. Post's existing profile hash stays post's |

**Interface requests**

- Accepted: [reflection](../core/reflection.md) hosts `LocKey(u64)` and its `const` hash; ui-runtime keeps string tables and lookup. Row names, descriptions and the photosensitivity line use it. The Settings screen itself needs the widgets, so this crate draws through ui-runtime (SET-D11).
- Landed: `player_scope` and `cost` on reflection's `CVarDesc`; platform's `AccessibilityHints` and `DeviceInfo.virtual_device`; input's `InputAction.required` and `look_scale_from_cm`; opaque versioned profile bytes beside online's `PlayerProfile`, with no graphics fields in it.

## Performance budgets

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Load both documents and apply non-swapchain cvars at boot | ≤ 2 ms | 5 ms | `bench_settings_boot` |
| Commit one row, including the file write | ≤ 4 ms on the calling thread | 10 ms | `bench_settings_commit` |
| Search the full P5 catalogue | ≤ 1 ms | 3 ms | `bench_settings_search` |
| Machine file + profile file | ≤ 64 KB each | 256 KB | size test |

The GPU probe is not on the frame path. It runs once per GPU, before the first interactive frame.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it |
|---|---|---|---|---|---|
| `serde` + `ron` via `euc_reflect` | latest stable | 0 | The two documents | None at this size | Keep |
| OS display panels, Steam Input, vendor graphics overlays | — | Reference | Confirm timeout, per-device binds, one upscaler control | Not linkable, and they double-apply if we also sample raw HID | Do not depend. Reimplement the rules above |

No crate covers machine-versus-profile, session locks and a confirm timeout together. The crate is in-house, and it stays small because it does not render, mix or sample input.

## Everything needed to be fully operational

- Reflection metadata landed (`player_scope`, `cost`).
- A canned probe scene in the engine, not in a game.
- `LocKey`s for every engine row, in the languages the phase already ships.
- P1's `BindingProfile` readable once, so the P2 game does not ask the player to rebind.

### Definition of done (v1, P2)

- [ ] Documents, bridge, presets, probe, display transaction, safe video, menu model, controls page, first-launch card.
- [ ] The P2 game uses this menu. The P1 game's settings file imports once.
- [ ] Confirm timeout reverts a bad mode in a test with a fake monitor.
- [ ] Custom survives editing one row.
- [ ] Agent surface contract-tested.

There is no v2 step. Hardening at P5 adds the accessibility page, ray tracing row, language split, and the console preset pair.
v3 (P7) adds user-switch, suspend restore, and certification of the same pages on each platform.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Volume curve, upscale fractions, Hor+ FOV, cm/360 → scale | Exact against the formulas above |
| Unit | Conflict swap, required-action unbind refused, keyboard write leaves the pad document unchanged | Each case |
| Unit | Preset edit marks Custom and keeps sibling rows | The edited row is the only change |
| Integration | 15 s timeout and cancel both restore the last confirmed machine file | Byte match |
| Integration | Import of a profile blob that contains `resolution` | Graphics unchanged; profile fields applied |
| Integration | Competitive lock on frame generation | The write is rejected; the row is disabled; the stored value remains |
| Integration | Safe video flag | Windowed 1280×720, Low, VSync on, upscaler off |
| Migration | P1 `BindingProfile` plus bus dB | Loaded into the P2 profile without a second prompt |
| Privacy | `settings.applied` payload | Only the seven props; test fails if a binding or a cm value is present |

## Implementing with AI

1. Documents, migration, and the P1 import. Gate: migration test.
2. Cvar bridge and presets. Gate: Custom test.
3. Display transaction and safe video, with a fake monitor. Gate: revert tests.
4. Menu model and search, wired to UI widgets. Gate: search bench.
5. Controls page on input's API, including cm/360. Gate: scale unit test.
6. Locks, roaming, telemetry allow-list. Gate: privacy test and lock test.

Invariants:

1. The menu writes documents, then cvars. It does not keep a third copy of a live value.
2. Machine fields are not uploaded and are ignored on import.
3. A locked field is not writable. The player's stored value is kept.
4. Keyboard and gamepad binding writes do not cross.
5. Frame generation cannot be on while the competitive profile is on.
6. Telemetry props are the allow-list and nothing else.

Human review: any new telemetry prop, any change to what a session is allowed to lock, and the default of a competitive control.

## Agent surface

Registered under `settings.`. Writes need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `settings.catalogue` | — | Rows, scope, lock state, cost | None |
| `settings.get` | `{store}` | The document | None |
| `settings.apply` | `{store, patch}` | `{ok, pending_restart}` | Commits and applies. Headless tests use this instead of the widgets |
| `settings.revert_display` | — | `{ok}` | Restores the last confirmed machine fields |
| `settings.locks` | `{locks}` | `{applied}` | Pushes a session lock for a test |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| — | P1 | No crate. Volume and key rebinding follow the P1 rules | The P2 game needs display, presets and a stick visualizer |
| v1 | P2–P6 | P2: documents, presets, display transaction, controls. Then the rows in the phase table: locks, cm/360 and roaming (P3); distance, foliage, motion blur, depth of field, dynamic resolution and HDR (P4); accessibility, ray tracing and console presets (P5); voice and telemetry in dashboards (P6) | User switch and certification |
| v3 | P7 | Per-user profile on a shared machine, suspend restore, certification on every platform | — |

## Risks and open questions

- **Probe cost on integrated GPUs.** Mitigation: a few hundred milliseconds, skippable, and the P1 laptop path does not run it because P1 does not link the crate.
- **A cloud client sends graphics anyway.** Mitigation: the import path drops unknown and machine fields. Tested.
- **Double input with Steam Input.** Mitigation: `virtual` devices are the only sample. Platform owns detection.
- **DPI left at 800 when the mouse is 1600.** The distance on screen is then wrong. Mitigation: DPI is a visible row next to the distance, not a hidden constant.
- **Open question**: whether Night dynamic range should be per bus or one compressor on the master. Current lean: one compressor on the master, after the competitive duck, so it cannot raise a ducked bus.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| SET-D1 | Two documents; graphics never roam | A 4K Ultra file from a desktop is a bad laptop boot | One cloud file for every setting |
| SET-D2 | This crate stores choices and writes cvars | Live values stay in the modules that already budget them | A second scaler inside the menu |
| SET-D3 | Borderless default; 15 s revert for swapchain changes | Flip-model borderless matches exclusive for latency and survives alt-tab. The timeout matches the OS display panel | Exclusive as the default; apply-immediately for resolution |
| SET-D4 | Editing one row yields Custom and keeps the rest | Players lose trust when a preset snaps their other rows back | Re-applying the preset on every open |
| SET-D5 | Mouse look stored as cm/360 plus a typed DPI | The number transfers between games. Raw input does not report DPI | A 0–100 slider as the stored value |
| SET-D6 | Accessibility is not difficulty | A lock on subtitles or remap inside "easy" fails the usual shipping bar | One difficulty enum that implies the accessibility bits |
| SET-D7 | Locked rows stay visible | A hidden row looks deleted | Omitting locked rows from the catalogue |
| SET-D8 | One upscaler control, one sharpen, frame generation off and labeled | Vendor quality modes already agree on the fractions. Stacked sharpen and unlabeled frame generation are the two settings that most often feel broken | Per-vendor menus; sharpen plus a second CAS pass |
| SET-D9 | Hor+ field of view | Ultrawide gains side view instead of a vertical crop | Vert- (horizontal locked, vertical cropped) |
| SET-D10 | One first-launch card | Long wizards are skipped, and the probe plus the OS locale cover the rest | A multi-page first-launch wizard |
| SET-D11 | The Settings screen ships in this crate, drawn with ui-runtime's widgets; a game names its classes and the rows it honours | Every game needs the same screen: the confirm countdown, Custom, the stick visualiser and hidden rows are the engine's rules, and the first game's 1,000-line copy would be repeated | Each game building its screen from `build_menu`; a widget layer of its own in this crate |
