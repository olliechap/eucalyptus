# Engine improvements

Recommended changes to the shared engine for this game. Add a row only when a later prompt has a real recommendation. Do not invent rows.

| Area | Recommendation | Why | Status |
| --- | --- | --- | --- |
| Gameplay movement (`mer_gameplay`) | An `External` movement mode, ladder stamina with a hang, and a camera pivot offset | The game's fall model and the hoist move Troy themselves; the design's ladder drains grip; the camera leads where Troy is heading and sways in the wind | Done, eb1e857 |
| New-game flow (`mer_knowledge`, `mer_editor` new-game page) | Optional systems in the new-game questions: wind, crowds and cutscenes | The flow could not make a game that needed the weather, behaviour or narrative modules | Done, fd46ed4 |
| Wind (`mer_weather`) | A gust boost a game sets on the wind field, felt everywhere at once | The game runs its own gust schedule, so the warning and the push line up for every reader of the field | Done, a386114 |
| Animation parameters (`mer_gameplay`) | An `external` animation parameter for the `External` movement mode | The anim parameters must cover every movement mode, or the merged animation code does not build | Done, cf07d6a |
| Moving platforms (`mer_physics`, `mer_gameplay`) | Carry a grounded pawn with the kinematic body it stands on | The hoist cage and the trolley move; the game rides the cage in `External` mode and places Troy itself | Done, 0f10556 |
| New-game template text (`mer_knowledge`) | Drop the template's "starter code arrives with gameplay framework v1" and "design notes are all Open" lines once a game has code and a decided design | The generated README went stale as soon as the game was written | Done, 00db7f4 |
| Studio guide (`docs/studio.md`) | Describe the new-game Systems step | The guide does not mention the step fd46ed4 added | Done, 00db7f4 |
| UI text (`mer_ui`) | Text shadow, `font-family`, descendant selectors and a ring meter | `07-look.md` asks for white type with a soft shadow and no panels, and a stamina ring; the HUD uses faint panels and the meter bar until then | Done, 5cef0dd |
| Static mesh tangents (`mer_renderer`, `mer_materials`) | Tangents in the static vertex format, so glTF normal maps can draw | The figures and props import with normal maps that the client has to leave off | Done, 7b52839 |
| Sky backdrop (`mer_env_render`, `mer_lighting`) | A sky the deferred path draws behind the scene that matches the `SkyLight` | The client drew the sky as an emissive dome far out | Done, 9038877 and d03193d |
| Camera collision layers (`mer_gameplay`) | A layer mask for the camera's sweep, so it can pass through see-through geometry | The mast is an open lattice with a solid box collider. At the top of the tier one and tier two ladders the camera popped into Troy's back and stayed pinned to the mast | Done, e1f4ea7 |
| Character fade (`mer_char_render`, `mer_renderer`) | A per-character fade, drawn as a dither that TAA blends | Troy fades out when a wall pushes the camera into him. Characters draw with the standard material, so a masked material could not fade him | Done, 208833e |
| Sky ambient (`mer_env_render`) | `AnalyticSky::ambient`: the sky that lights the scene can differ from the drawn one | A sky that reads as the palette's #8EC5F0 through AgX is far bluer than a real one; lighting with it turned every shadow blue | Done, dfa9d9d |
| Play in the studio (`mer_kernel::pie`, `mer_editor_core::pie`, the studio's World header) | Play that builds the game and runs it as its own program, talking over stdin and stdout, with pause and step for a game that takes them | Phase 2 asks for PIE in the editor shell and run-PIE for agents; the game had to be started from a terminal | Done, 1c85cd7 and 3415709 |
| Adapter memory (`mer_rhi`) | Fill `AdapterInfo::dedicated_memory_bytes` from the backend | It is 0 on every adapter, so `mer_settings`' probe, which ranked a GPU by its memory, would have called every hardware GPU low-end. The probe now ranks a GPU with unknown memory by the RHI's timed pass, up to High, and the game's first launch takes that pick | Open: `wgpu` does not report the memory, so it waits for the RHI's native backends |
| Cooked content at run time (`mer_io`, `mer_asset_pipeline`, `mer_audio`) | Load the cook's meshes, textures and sounds from its `.mpak` through io-streaming, so a package can ship the cooked content | The game decodes its glTF and WAV files itself, so its package carries `content/` uncooked. CI's playtest cook checks the content and writes the licence report, and its `.mpak` is left out | Open |
| Foot IK and blend parameters (`mer_animation`, `mer_ecs`) | Foot IK that keeps the foot's sole above the ground it found and can keep the feet on a narrow support, and an eased float parameter (or blend weights a fading-out state holds) | The engine's foot IK moves a foot only up or down and keeps the clip's height over the ground, so a blend tips a toe into the deck and a foot stands past a beam's edge; a state fading out reads the live speed, so a grab that zeroes it snaps the stride. The game ran its own pass after the schedule and eased the speed itself | Done, 198aea5, 14ac49a, efcff8f and 4d37ba4 |
| Play adapter (`mer_kernel::pie`) | The game's side of Play in the engine: `PieGame` writes the hello and runs Simulate's fixed-tick loop with pause, step, status and stop, and the studio's stop for a window; a game supplies a `PieSimulation` that steps one tick and reports its state | `src/pie.rs` held the flags, the stdin and stdout loop and Simulate's pause, step and stop, so every new game would have copied them | Done, 215f7fe and e02ae5f |
| First-launch warm-up and PSO payload (`mer_package`, `mer_materials`, the playtest workflow) | `mer_package::prewarm::warm_pipelines(game, &device)` for the install check and PSO warm-up in one call; `PsoCook::standard` and `mer-materials pso-payload` to write the payload for any game, with the game's own materials from files; CI writes it for every game | `src/install.rs` and `examples/pso_payload.rs` did both for this game only, and CI packed a payload only for a game with that example | Done, dfa9fe2, d1c1030 and 7d1ab66 |
| New-game program (`mer_knowledge`) | The new-game scaffold also writes `src/main.rs`, a binary named after the game's folder that runs Play through `PieGame` | A new game was a library only, so the studio's Play said it had no program to run, and the playtest workflow had no `--bin` to package | Done, f33ef80 |
| Player Settings screen (`mer_settings`, `xtask` layer peers) | The Settings screen as an engine screen any game puts on its menus: `PlayerSettings` (the engine's catalogue narrowed to the rows a game honours, each page as controls, and what each command does) and `SettingsScreen` (drawn with `mer_ui` widgets in the classes a game names) | The game built the whole screen itself, about 1,000 lines in `src/client/settings.rs` and 150 more in its HUD, and every later game would have copied them. The game now keeps its row list and its class names | Done, 52711ff and 93b3950 |
| Rumble cues (`mer_input`) | Envelopes (attack and release), mixing at the top priority, `HapticCue` (an effect with its intensity and priority) and `LowWarning` (a cue once as a value runs low) in the haptics player | The game kept its own cue tuple and grip latch, and the input spec asks for envelopes. Playback, priorities and the Vibration row's scale were already the engine's; the game now keeps only which events rumble, and how | Done, 1033d01 |
| UI layout after removal (`mer_ui`) | A box that loses its last child after a layout gets a fresh layout node | Taffy kept the removed boxes on the emptied box, so popping the only screen (the UI back action on a lone Settings screen) panicked on the next frame. Sky Pool Drop always has its HUD screen under the menus, so it never hit it | Done, f3849af |
| Game client (`mer_client`, `xtask` layer table, the runtime-kernel spec) | The window, its frames and what every game's client sets up as an engine crate: the event loop, the GPU device and swapchain, the first-launch warm-up and quality pick, the renderer with the standard features in their order, the player's settings and the Settings screen's effects, input with the menus' bridge, sound, cursor capture, and screenshots offscreen. A game implements `mer_client::Game` and draws with `Client::render` | The game's client held all of it, though none of it was the game's (moving it takes about 480 lines out of the game), and the next game would have copied it | Done, 2a3785b and a22aa4a |
| New-game window (`mer_knowledge`, `mer_client`) | The new-game scaffold's program opens the game's window through `mer_client` with an empty lit scene until the game draws its own, and Play's Standalone opens the same window | A new game had no window: Standalone simulated and a person saw nothing | Done, ef5f8c6 |

## Details

### Gameplay movement

`MovementMode::External` leaves the feet alone for a tick so a game can move the pawn. Ladder stamina drains while climbing (`ladder_drain_moving`, `ladder_drain_idle`), and an empty meter hangs the pawn until `stamina_resume` comes back at `hang_regen`. With both drains at 0 the ladder is free, as before. The camera's `pivot_offset` moves the point it orbits, for a lead or a sway; the rig keeps it until the game changes it. Tests are in `mer_gameplay/tests/movement.rs` and `tests/framework.rs`.

### New-game flow

`docs/game-engine/new-game.ron` gains optional systems (wind, crowds, cutscenes) that add `mer_weather`, `mer_behavior` and `mer_narrative` to a game. The check and its tests cover them.

### Wind

`WindField::set_gust_boost` adds a gust, as a share of the mean speed, on top of the field's own gusts everywhere at once. A game or script drives it from a gust schedule. Negative and non-finite values read as 0. The spec is `docs/game-engine/modules/world/time-weather.md`.

### Animation parameters

The phase-2 merge brought animation parameters that name each movement mode. `external` joined them so the `External` mode maps to a parameter.

### Moving platforms

Character movement does not move a pawn with the body under it. The game works around it for the hoist; a general carry would let any game ride lifts and trolleys.

Done: physics records how each kinematic body moved in the last step (`SceneQuery::body_move`). A grounded pawn remembers the body under it (`CharacterMovement::ground_body`) and the next tick moves and turns with it, swept so a wall holds the pawn while the body slides on. Walking velocity is relative to the body; a jump or a walk off the edge keeps the body's velocity, and landing on a moving body takes it away. The pawn follows a tick behind the body, because movement runs before the physics step. Saves leave the handle out and `External` mode forgets it. The game still rides the hoist in `External` mode; a cage or trolley with a kinematic `RigidBody` would now carry Troy in walking mode. Tests are in `mer_physics/tests/physics.rs` and `mer_gameplay/tests/movement.rs`.

### New-game template text

The template README says the game has no gameplay code and that the design is Open. A game that grows past that has to rewrite it by hand.

Done: `mer_knowledge::new_game::refresh_readme` drops the README's "does nothing yet" and "starter code arrives" lines once `src/` holds more than the plugin the flow wrote, and replaces the "all Open" line with the Decided and Open notes once one is Decided. `xtask check-settings` reports a README that still has those lines. No studio page or `games_*` tool calls the refresh yet. The test is in `mer_knowledge/src/new_game/tests.rs`.

### Studio guide

`docs/studio.md` lists the new-game steps without Systems.

Done: the guide's New game section describes the optional Systems step and the modules each choice adds.

### UI text

The theme has no text shadow or font family, and selectors match one element only, so each button carries its own class. There is no ring widget for stamina.

Done: `text-shadow: <x> <y> [blur] <colour>` draws a soft shadow under every glyph of a run (`DrawCmd::GlyphShadow`, a tent blur on the CPU canvas and the GPU). `font-family` (names in order, generic names skipped) and `font-weight` pick a loaded font by full name, the name it was added under or its family, nearest weight first, so `font-family: "Barlow Condensed"; font-weight: bold` picks the bold file. Selectors take descendant (`.hud Text`) and child (`.hud > Text`) combinators, and `UiTree::find` accepts them. `RingMeter` is the stamina ring: `value` and `threshold` like `Meter`, filled clockwise from 12 o'clock in `accent-color` (`alert-color` when low) over a `border-color` track, `stroke-width` wide. Tests are in `mer_ui/tests/hud.rs`, `tests/ui.rs` and the GPU match in `tests/gpu.rs`.

### Static mesh tangents

The static vertex format has no tangent, so normal maps cannot be sampled. The client maps every other glTF material field.

Done: a static vertex is 48 bytes with a tangent (`MeshData::tangents`, the bitangent sign in `w`, glTF's convention). Copy `MeshIr::tangents` into `MeshData::tangents` and set `normal_texture` on `PbrMaterialData`. A mesh without tangents stores zeros and the material shader builds the frame from screen derivatives with the same convention, which skinned meshes also use. The glTF and FBX importers generate MikkTSpace-style tangents when a file has none and split vertices at mirrored UV seams. Tests are in `mer_asset_pipeline/src/mesh.rs`, `mer_renderer/src/mesh.rs` and `mer_materials/tests/gpu.rs`.

### Sky backdrop

Without a drawn sky, the far background was the clear colour, so the client drew an emissive dome tinted from each round's sky light. `mer_env_render`'s sky and fog pass (9038877) now draws the analytic sky where nothing was drawn and hands lighting the sky's ambient. The client uses it and has dropped the dome.

Done: `mer_env_render::EnvironmentFeature` draws the sky behind the scene at the Lighting insertion point. With `AnalyticSky { brightness: SkyBrightness::Lighting, .. }` and `with_lighting`, the drawn sky follows lighting's sky light every frame: its average over each hemisphere equals the `SkyLight`'s two radiances, per channel, and the gradient, sun glow and disc come from the sun. The feature then leaves the game's `SkyLight` alone. The default, `SkyBrightness::Sun`, scales the sky from the sun's lux instead. The steps are in the environment spec's implementation status. Tests are in `mer_env_render/src/sky.rs` and `tests/gpu.rs`.

### Camera collision layers

`CameraParams::collision_layers` (default every layer) limits the layers the camera's sphere sweep hits. The game puts pieces tagged `lattice` on their own layer and leaves it out of the rig's mask, so the camera passes through the mast. The client hides lattice bars within 0.6 m of the camera, and those across its sight of Troy, so a post does not fill the frame or stand in front of him. Tests: `mer_gameplay/tests/framework.rs` (`camera_passes_through_layers_it_does_not_collide_with`) and the game's `tests/camera.rs`.

### Adapter memory

`mer_settings::AdapterFacts` takes dedicated VRAM, and the player-settings spec has the probe pick Recommended from a short timed pass plus that memory. `mer_rhi`'s `AdapterInfo` always reports 0 bytes, because `wgpu` does not say and the RHI forbids the unsafe calls into its backends that would. The client's `adapter_facts` (`src/client/settings.rs`) returned no facts for a hardware adapter, and the first launch kept the High preset.

Worked around: the client now takes the facts from `mer_settings::adapter_facts` on the window's device, which runs the RHI's canned timed pass, and the probe ranks a hardware GPU with no memory by that pass, up to High for a discrete card. A GPU the pass could not measure still starts on High. When the RHI reports the memory, the probe uses it with no game change, and a 12 GB card with ray tracing can get Ultra.

### Cooked content at run time

The asset pipeline cooks the game's content into a `.mpak` (about 70 MB for the PC client), but the client and its sound load `content/` themselves: the scene RON, glTF meshes and their textures, WAV files, fonts and the theme. Packing the `.mpak` would ship the content twice. The playtest workflow runs `eucalyptus-cook cook --target pc-client --playtest` as a gate, so a budget or provenance error stops the build, and gives its `licences.json` to `mer-package --content-licences`. The archive carries `content/` without its `.meta` files. A loader for cooked meshes, textures and sounds through io-streaming would let the package carry the cook's output instead.

### Foot IK and blend parameters

`FootIk::solve` set each ankle to the clip's ankle plus the probe's ground height, so it never lowered a floating foot or lifted a sunk one, and it only moved feet vertically. Sky Pool Drop's `troy_anim::Feet` ran after `anim.evaluate` (from the session, since nothing could be ordered after a system that others feed) and two-bone-solved each leg again: in over the beam to 7 cm inside the edge, onto its top, and up so the ball and ankle cleared the ground. A blend space fading out of a crossfade was weighted by the current parameter, so when the ladder grab set the speed to 0 the outgoing run became an idle in one tick; the game declared `pace`, an eased copy of `speed`, for its blend spaces.

Done:

- **Eased parameters.** A float parameter in a `.magraph` can declare `ease_s`. The graph then reads a value that follows the one set, closing 1 - 1/e of the gap in `ease_s` seconds, in blend spaces, weights, speed sync and conditions. `param()` gives the value as set and `read_float()` what the graph reads. This was chosen over freezing a fading-out state's blend weights because it also smooths a speed that jumps inside one state and needs no second parameter source in evaluation; the animation spec records why (ANIM-D9). The graph tools keep the field through import and export.
- **Sole clamp.** `FootIkSettings::sole: Option<SoleClamp>` lifts a planted foot until the ball of the foot and the ankle are each at least their height over the ground the probe found (`ball`, `ankle`), by at most `max_lift` and following at `lift_speed`. `FootIk::with_balls(skeleton, [left, right])` names the ball joints; without them only the ankle is held.
- **Narrow support.** `FootIk::support: Option<FootSupport>` is a line in world space (`point`, `along`) and a `half_width`. Each foot moves across the line until its ankle and ball are within it, easing in and back out over `FootIkSettings::support_ease_s` whatever the IK's weight, so a jump off a beam does not snap the feet. Each probe looks under where the support brings the foot, so it finds the support's top and not the ground beside it. `solve` takes the pose's `Placement` for it.
- **Ordering.** `World::add_system_after` runs a `Tick` system after the one it names, so a pass that adjusts the pose can go `add_system_after(EVALUATE, …)`. The game no longer needs one.

Both foot settings are off by default, and a graph without `ease_s` reads as before. The game keeps what is its own: `foot_rig` names Troy's ball joints and sets the sole (ball on the ground, ankle at least 7 cm up, lifts up to 12 cm at 3 m/s), the round hands foot IK `beam_support(beam)` (the beam's line, and its half width less `BEAM_MARGIN_M`), and the graph eases `speed` over 0.1 s. Its `tests/anim.rs` checks pass with the same thresholds, and the margins match the old pass to a tenth of a millimetre: feet +1.2 to +2.4 mm over the deck standing still and -0.1 to +21.7 mm over the beam, every foot at least 69.8 mm inside a beam's edge (69.7 before), and the lower foot on the beam 9,567 of 9,732 ticks and on the deck at a walk 973 of 973, as before. The bot's screenshot run (50 shots, lavapipe under Xvfb) matches the previous build pixel for pixel in 36 shots and within two levels in 10; the largest change, a mean of 0.018 levels in the tier three fall, is Troy's trailing foot a few pixels over as he steps off the jib, and the other three are a few pixels of a foot or a shadow's edge. Tests: `mer_animation/tests/runtime.rs` and `tests/ecs.rs` (a beam narrower than the stance, through physics), and `mer_ecs`' ordering test.

### Play adapter

`mer_kernel::pie::PieGame` is the game's side of Play. `run` (no window) and `run_with_window` say hello from the flags and what the game says about itself: its name, tick rate and notes, what it starts from, and whether it can start at the editor camera or open the studio's level. Simulate makes the game's `PieSimulation` from the flags and runs it at the game's tick, with the studio's pause, resume, step, status and stop, sending a status after a step, on request, on a change and four times a second, then says bye. A Standalone window gets a thread that ends the process on stop, until a window runner takes pause and step. An `App` is a simulation, stepping its `Tick` phase. This game keeps only `pie::game()` (its scene, the hoist, its window's Esc note and the bot) and the bot's run, which plays the rounds, prints the moments a person follows and reports the round, phase, feet and scores. Tests: `mer_kernel/src/pie/game.rs` and the game's `tests/pie.rs`.

### First-launch warm-up and PSO payload

`mer_package::warmup::PsoWarmup::checked_install` reads an installed package's manifest only when its own hash matches, and its PSO payload only when every payload file's size and hash match. With the `prewarm` feature, `mer_package::prewarm::warm_pipelines(game, &device)` finds the package from the executable, checks it, warms the payload through `mer_materials::PsoPrewarmer` once per driver and keeps the record in the game's cache folder; run from cargo it does nothing. `mer_materials::PsoCook::standard` is the payload this game's client requests (the standard opaque material, one- and two-sided, on both vertex paths), and `mer-materials pso-payload --out DIR` writes it with no GPU, with `--material` for a game's own material files and `--include` for their WGSL. The playtest workflow runs it for every game, adding `content/materials/` when a game has one, and always packs `--pso`. This game's payload is byte for byte the one `examples/pso_payload.rs` wrote. The game keeps only the call with its cache folder name, in `client/mod.rs`. Tests: `mer_materials/tests/pso_payload.rs`, `mer_package/tests/end_to_end.rs` and `tests/prewarm.rs`, and the game's `tests/install.rs`.

### New-game program

The scaffold's `src/main.rs` takes the `--pie` flags and runs Play through `PieGame` with the plugin's `App` as the simulation; with no window yet, Standalone simulates too and says so. Its `Cargo.toml` names the binary after the folder, as Play and the playtest workflow look for it. The README has a Play section, and `game_progress` does not count the program the flow wrote as the game's code. A game made this way builds with no warnings and answers Play's hello, step, pause, resume, status and stop, and its program is rustfmt-clean whatever the game is called. Tests: `mer_knowledge/src/new_game/tests.rs`.

### Player Settings screen

`mer_settings` had the store, the presets, the probe, the display transaction and the menu model, and left the screen to the game. Sky Pool Drop's `src/client/settings.rs` turned the model into controls (volume in percent, monitors, sizes and refresh rates, the preset's Custom and Recommended lines, the rows that hide when they would change nothing) and its HUD drew them, with the countdown, the stick visualiser, set-in-place values and focus kept across a rebuild.

Done: `PlayerSettings::open(PlayerSettingsDesc::rows(&ROWS), dir)` opens the store over the engine's built-in catalogue (`ENGINE_SETTINGS`), plus any module a game adds with `with_module`. `screen_state(page, monitors, raw_sticks)` is what the screen shows, `SettingsScreen::show` draws it as a menu screen, `SettingsScreen::command` turns a `UiCommand` into a `ScreenCommand`, and `PlayerSettings::run` carries it out and returns a `ScreenEffect` for the game to apply (a page, a changed row, a display mode, or leaving). `ScreenStyle` names the classes for each part; `SCREEN_STYLE` styles the default ones over the engine theme. `strings()` gives the screen's and the rows' English, and a game's own strings win. The mixer, the renderer and the window stay the game's to apply. Tests are in `mer_settings/tests/player.rs` and `tests/screen.rs`. The menus and settings screenshots are unchanged pixel for pixel.

### Rumble cues

`HapticsPlayer` already played effects by priority, scaled them by `input.haptics.vibration` and sent nothing at 0. The game's `rumble.rs` kept a `(effect, intensity, priority)` tuple per event and a latch for grip.

Done: `HapticEffect` has an `envelope` (`HapticEnvelope { attack_ms, release_ms }`, flat by default) and reads from RON. The effects at the top priority mix, the stronger per motor; before, the newest replaced the rest. `HapticCue::new(effect, priority).at(intensity)` and `HapticsPlayer::play_cue` play a cue, and `LowWarning::new(below, rearm).update(value)` is the grip latch. Turning Vibration to 0 now stops a rumble that is playing at once. Tests are in `mer_input/src/haptics.rs`.

### UI layout after removal

Done: `UiTree::remove` gives a box a new taffy node when it has lost its last child and its old node still lists absolutely placed children, which taffy refreshes only when it lays the box out as a container. Test: `the_last_screen_or_placed_box_can_go_after_a_layout` in `mer_ui/tests/ui.rs`.

### Game client

Sky Pool Drop's `src/client/mod.rs` opened its own window: the winit event loop, the GPU device and swapchain, seven render features added in the order the frame needs, the first-launch warm-up and quality pick, the player's settings and what each Settings command does, input with the menus' bridge, the sound device, the frame clock, resizes, focus, cursor capture, and the screenshot run's offscreen view and capture. None of it was the game's.

Done: `mer_client` holds it, at L5, owned by the runtime-kernel spec (its Game client section says why), with a peer edge to `mer_package` for the warm-up that both specs list and the layer table records. What moved where:

- The event loop, resizes, focus, close and the window's raw input: `mer_client::run` (`run.rs`).
- The settings, the window, the device, the warm-up, the first launch's pick and the swapchain, in that order: `Client::open` (`client.rs`).
- The feature stack in its order, `SPD_LIGHT_DEBUG`'s modes and the wait for material pipelines: `Features` (`features.rs`).
- Applying the player's settings (quality tier, every row the features read, the mix, input), display modes, the Settings screen's state and effects, monitors: `Client::apply_settings`, `apply_display`, `settings_screen`, `run_settings` and `refresh_monitors`.
- Cursor grab: `Client::capture_cursor`. The frame clock and the display countdown: `Client::begin_frame`.
- Drawing to the swapchain or offscreen, the PNG capture and a shot as a cut (materials, post's history, ten warm frames): `Client::render`, `capture` and `shot`.
- The input runtime, raw devices, the menus' bridge and prompt labels: `Input` (`input.rs`). The sound device or a headless engine, bank and media loading and the headless mix: `Audio` (`audio.rs`). The content folder from cargo or the package: `content_dir` (`content.rs`). `--size`: `parse_size` and `ClientArgs` (`args.rs`).

A game calls `mer_client::run(desc, make)` with a `ClientDesc` (title, program, size, display, offscreen, silent, the Settings rows it honours, its actions and contexts, the audio configuration) and implements `Game` (`start`, `frame`, `focus`). Sky Pool Drop keeps what is its own: the session and its saves, the greybox (`WorldView`, which sets each round's look through `Features`), the HUD and menus, the round and menu cameras, the look angles and pause edge (`Controls`), its bank's loops and emitters on the client's engine (`Sound`), effects, rumble cues, and `--shots DIR`, the bot's run that takes many shots. Render settings still come from each module's settings file through the player's settings. The bot's screenshot run gives the same 50 pictures, pixel for pixel, before and after (1280 by 720, lavapipe under Xvfb). Tests: `mer_client/tests/client.rs` on a headless device; the game's sound tests open a headless `Audio` beside `Sound`.

### New-game window

Done: every plan's crates include `mer_client` beside `mer_kernel`. The scaffold's `src/main.rs` takes the `--pie` flags, then the client's `--size`, `--silent` and `--shot PATH`. With no `--pie` it runs `mer_client::run` with `EmptyScene`: a lit ground, a one-metre box, the sun and the default sky and haze, a slow orbit, and Esc or Start to quit. With `--pie` it hands the same window to `PieGame::run_with_window`, so Standalone opens it and Simulate still steps the plugin's `App`. The README's Play section and commands say so, and the program stays rustfmt-clean whatever the game is called. Checked end to end with a game made through `NewGame::create`: it built with no clippy warnings, opened its window under Xvfb and closed on Esc, saved a `--shot`, answered Play in Standalone (window, then stop) and Simulate (step, status, stop), and was then removed with its workspace line. The template's own starter scene arrives with its gameplay code; the empty scene stands in until then. Tests: `mer_knowledge/src/new_game/tests.rs`.
