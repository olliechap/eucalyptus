# Player settings build spec (`euc_settings`)

| | |
|---|---|
| Module spec | [gameplay/player-settings.md](../../modules/gameplay/player-settings.md) |
| Crates | `euc_settings` (L4) |
| Level now | v1 with the P3 rows (session locks, look units, roaming) |
| Next level | controls page and agent surface (M1), the slice's rows (P3a), roaming through online services (P3b), each phase's rows (P4 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 5,335 lines, 37 tests: machine and profile documents, safe-video recovery, presets, the display
  transaction, the GPU probe, menu model, `PlayerSettings` screen for any game, session locks, look
  units, roaming export and import, `SettingsApplied`.
- The Controls page's binding rows with listen, conflict swap and a bindings lock, and the
  `settings_*` player tools (catalogue, document, apply, revert display, locks) over a headless store.
- Probe bands calibrated on the reference GPU, an RTX 4070 Laptop at 5.2 ms (SET-02, done).
- SET-03 (done): the four look rows show and reach input's look latch, and the first-launch card
  with its brightness pattern shows until the player confirms it.
- **Missing:** an Ultra-band check on a desktop card faster than the reference, the renderer
  applying `settings.brightness`, rebinding and whole-profile tools, the roaming hand-off to online
  services. Settings: 6 keys, 3 live.

## Work packages

### SET-01 Controls page rebind rows and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** The controls page lists actions with their bindings and rebinds them through input's
`RebindTicket` with conflicts, and `settings.*` tools read and write rows (respecting locks).

**Tests.** `rebind_row_updates_binding`, `conflict_offers_swap`; contract tests.

**Done when.** `cargo test -p euc_settings -p euc_input -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Tools cannot bypass session locks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B2, with SET-12 filed (P4m); record `reviews/done-sweep/SET-01.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### SET-02 Calibrate the probe bands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | XS | — | done |

**Goal.** Measure the timed pass on the reference GPUs and set the bands in `timed_tier` from data.

**How to measure.** On the reference machine, from `engine/`:
`cargo run --release -p euc_settings --example gpu_probe`. It prints the GPU, vendor, backend and
driver, then five runs of the timed pass (32 passes within 2 s each) with each run's 1080p time in
microseconds and the tier today's bands give it. Paste the whole output, with the date, into this
WP's review.

**Done when.** The bands and the measurements are in the module spec; `cargo test -p euc_settings`.

**Review.** Measurements recorded with GPU, driver and date.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): SET-02: the Ultra band checked with `gpu_probe` on a desktop card faster than the reference (the Missing line).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B3, with the Ultra-band check carried to VER-20; record `reviews/done-sweep/SET-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### SET-03 Look rows and the first-launch card

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | INPUT-04 | done |

**Goal.** The cm/360, DPI, aim ratio and monitor-match rows show and apply through input; a
first-launch card with a brightness pattern sets display brightness once.

**Tests.** Look rows round trip through input; first launch shows the card once.

**Done when.** `cargo test -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** Rows hide when input cannot honour them.

**Built.** The Decision Maker agent settled two questions (2026-10-25). The card writes
`settings.brightness` and post's read of it is a follow-up, since it is a shader change in
another module. "Cannot honour" is the existing live gate: a row shows once input reads its
setting, with no hiding on mouse presence or raw input.

- Input's `MouseSensitivity` now holds the aim ratio and monitor match too, with one formula
  (`aim_scale`, `aim_degrees_per_count`, `radians_per_count_for(Option<AimZoom>)`).
  `input.mouse.aim_ratio` and `input.mouse.monitor_match` are live. `InputRuntime::apply_cvars`
  reads the four look rows and sets the look latch's rate. A registry without them leaves the
  rate the game set. `InputRuntime::set_aim` switches between the hip and aim rates. `LookUnits`
  delegates to input's formula.
- `first_launch.rs`: `FirstLaunchCard` (recommended preset, brightness, `BrightnessPattern`, the
  game's photosensitivity `LocKey`), `apply_brightness` (a power curve, the identity at 0.5), and
  `PATTERN_VISIBLE` (0.06) and `PATTERN_HIDDEN` (0.02). `SettingsStore::open` marks the card
  pending in the machine document on a first launch (`first_launch_card`, absent in older
  documents, so an existing install never shows it). `finish_first_launch(brightness)` writes the
  row and clears the mark in one save.

Tests (`tests/slice.rs`): `look_rows_round_trip_through_input`, `rows_input_does_not_read_stay_hidden`,
`first_launch_shows_the_card_once` (it waits if the player quits before confirming) and
`an_install_from_before_the_card_never_shows_it`; `aim_ratio_and_monitor_match_scale_the_hip_rate`
in `euc_input`. No game draws the card yet, and the renderer does not apply brightness.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6 and B7; record `reviews/done-sweep/SET-03.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### SET-04 Frame cap, aim-assist tiers and subtitles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | INPUT-05, RHI-07 | done |

**Goal.** Rows for a frame cap (replacing the present-mode stand-in in `SettingsApplied`), aim-assist
tiers, and subtitle size and background.

**Tests.** Row tests; `settings_applied_reports_frame_cap`.

**Done when.** `cargo test -p euc_settings`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Competitive locks cover the new rows where needed.

**Built.** The decision agent chose the kernel's existing `kernel.pacing` and `kernel.pacing_hz`
as the frame cap rows (one declaration per behaviour) over a new `settings.frame_cap`: they became
machine player rows, live, read by the game client. `SettingsApplied.frame_cap` reports `vsync`,
`unlimited`, `low_latency`, `cap:<hz>` or `cap:display`. Aim assist tier and subtitle rows were
already live; tests check their pages and scopes. `SessionLocks::from_rules` builds locks from the
settings rules a mode turns on; no rules were added and subtitles stay unlocked. Not built: the
VRR refresh-minus-3 default.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A9; record `reviews/done-sweep/SET-04.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### SET-05 Roaming through online services

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ONLN-02 | done |

**Goal.** The game client moves roaming bytes to and from the account profile through the online
client, with no crate edge between settings and online services.

**Tests.** Round trip through a fake online client.

**Done when** (corrected at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_settings -p euc_online -p euc_client --test roaming`; `cargo run -p xtask -- ci`.

**Review.** Machine rows never roam.

**Built (review).**
- `euc_client::ProfileRoaming` (new `roaming` module) moves the roaming document through
  `euc_online`'s profile bytes. A new layer peer edge `euc_client` → `euc_online` carries it,
  so `euc_settings` and `euc_online` still do not depend on each other.
- One sync, driven without blocking by `step`, which polls the call in flight:
  1. Read the profile bytes.
  2. `import_roaming` them. The newer category stamp wins; machine rows are rejected.
  3. `export_roaming` the merged profile. Machine rows never go out.
  4. Write it with the revision just read.
  An `Aborted` write (another writer went first) starts again from the read, three tries in all
  (`ROAMING_TRIES`), as `put_profile_bytes` documents. Nothing is written when the merged
  document equals the stored one. With `settings.roaming` off, `start` fails with
  `RoamingError::Off` and nothing is read or written. A stored document that will not merge
  stops the sync and leaves the account's bytes as they are.
- The game starts a sync after a login and after a profile change. `RoamingSync::changed` says
  whether the merge changed this machine's profile; when it did, the game saves
  (`SettingsStore::save`) and applies the settings again. Added after review, with `euc_online`
  in the client's `server::LEAN` row.
- The module is behind a new `online` feature, in the default set. The online SDK links
  `euc_tls`, so a lean client without default features goes without it, and the KERN-19 lean
  row still passes `check-server`.
- Tests (`euc_client/tests/roaming.rs`, on `FakeOnline` shared by two clients):
  - two machines meet through the account, and a sync with nothing new writes nothing;
  - machine rows stay on each machine, both ways;
  - a stored document carrying a machine row is ignored, and the rewrite drops it from the
    account;
  - a writer that went first is merged with on the second try, and both changes are kept;
  - roaming off makes no call.
- The tests live in `euc_client`, the crate that holds the glue: `cargo test -p euc_client`
  rather than the Done line's `-p euc_settings -p euc_online`, whose tests are unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A2, with the architect sign-off for `engine/layers.ron` confirmed (delegated; `reviews/set05-pr355-review.md`:8) and its Done when corrected to `--test roaming`; record `reviews/done-sweep/SET-05.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### SET-06 Open-world graphics rows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POST-05 | done |

**Scope.** View distance, foliage, motion blur, depth of field, dynamic resolution and HDR rows.

**Goal.** The P4 row of the spec's "Pages by phase" table on the Graphics page: view distance,
foliage, volumetrics, shadow distance, motion blur and depth of field (default off), dynamic
resolution, and HDR output with its calibration only when the display reports HDR. Each row is a
live engine setting the owning module already reads; the quality presets set the ones that scale
with quality through their `tiers`.

**Read first.** The spec's "Pages by phase", "Two stores" and "Telemetry"; `docs/game-engine/settings.md`
(`player`, `tiers`, presets); the `.settings.ron` files of geometry, terrain-foliage, environment,
lighting-gi and post-upscaling; `euc_settings`'s `menu.rs` (`Page::of`) and `player.rs`
(`ENGINE_SETTINGS`, `PlayerSettings::shown`, `applied`).

**Change.**
- Rows already there and live: ground-cover distance and density, motion blur, depth of field,
  dynamic resolution, HDR output, paper white and HDR peak (post-upscaling, terrain-foliage).
  They stay as they are.
- New player rows (`player: Machine`), on keys that are already `live`:
  - View distance: `foliage.impostor_distance_m` (tree impostor distance) and
    `geo.error_threshold_px` (geometry detail), each with `tiers`.
  - Shadow distance: `r.shadow.distance_m`, whose `tiers` are already there.
  - Volumetrics: `r.env.cloud_mode` and `r.env.fog_far_m`, each with `tiers`.
  No key is added and none becomes `live` here.
- Pages: `geo.` and `terrain.` keys go on the Graphics page, not Gameplay. `env.` (time of day
  and weather simulation) and `world.` (streaming) stay where they are: neither is a graphics row.
- HDR: the three HDR rows are hidden until the game says the display reports HDR. The platform
  does not report it yet; the swapchain's format does, so the game passes it in.
- `settings.applied` reports HDR on only for an HDR mode, not for `sdr`.

**API.** `PlayerSettings::set_display_hdr(bool)` and `display_hdr()`. `HDR_KEYS` lists the
rows it hides.

**Steps.**
1. Tag the rows and give them tiers; add geometry's file to `ENGINE_SETTINGS`.
2. `Page::of` for `geo.` and `terrain.`.
3. The HDR flag in `PlayerSettings::shown`; the `applied` fix.
4. Tests; spec Implementation status; `progress.md`.

**Tests** (`tests/open_world.rs`): every P4 row is on the Graphics page as a machine row; each
preset sets the view-distance, shadow and volumetric rows to its tier; the HDR rows appear only
with an HDR display; `settings.applied` says HDR is off for SDR and on for HDR10; the competitive
lock on cloud rendering still holds on the new row.

**Settings.** The rows above in their modules' `.settings.ron`; no new key.

**Done when.** `cargo test -p euc_settings`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Machine rows never roam; competitive locks still cover the rows they named; the tier
values are a choice made here and say so.

**Spec.** Evolution path v1 (P4).

**Built.**
- Provisional on: POST-05 (done), whose dynamic resolution and HDR rows this page shows
  unchanged.
- New machine player rows, each already live:
  - `foliage.impostor_distance_m`, tiers 200 / 300 / 400 / 800 m;
  - `geo.error_threshold_px`, tiers 2.0 / 1.5 / 1.0 / 0.75 px;
  - `r.env.cloud_mode`, flat at Low and volumetric above;
  - `r.env.fog_far_m`, tiers 1000 / 1500 / 2000 / 3000 m;
  - `r.shadow.distance_m`, with the tiers it already had.
  High keeps each default, so a player on the default preset sees no change. Geometry's
  settings file joined `ENGINE_SETTINGS`.
- View distance is these rows, not one new scale key fanned out to several distances: each
  module keeps its own row and the preset moves them together. `world.load_radius_*` stays a
  game value, because it changes what is simulated, not only what is drawn; `world.hlod_draw`
  stays a developer row, because turning it off leaves an empty horizon.
- `Page::of` sends `geo.` and `terrain.` to the Graphics page; `env.` and `world.` keys are
  simulation and streaming and stay on Gameplay.
- HDR: `PlayerSettings::set_display_hdr` (off until the game says so) shows `HDR_KEYS`. The
  game knows from the swapchain format; `MonitorInfo` has no HDR flag, and adding one is the
  platform's change.
- Fixed: `SettingsApplied.hdr` compared the mode with `off`, which is not one of its values, so
  SDR reported HDR on.
- Tests (`tests/open_world.rs`): the rows' page, scope and liveness; geometry and terrain
  pages; motion blur and depth of field off; each preset's values and Custom after an edit;
  HDR rows on an HDR display only; `settings.applied` HDR; the competitive lock on cloud
  rendering over an Ultra choice that comes back when the mode ends.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) Board: not updated (the engine's MCP server did not connect).

Still open:
- (Delegated, Decision Maker, 2026-12-08: approved, High keeps each default and each list is monotone, batch41-ruling-b R6.) Person check: the four new tier lists, chosen here.
- (Delegated, Decision Maker, 2026-12-08: approved, Low matches the competitive pin, batch41-ruling-b R6.) Person check: `r.env.cloud_mode` at Low takes the flat layer, the value the competitive rule
  pins.
- The platform reporting HDR per monitor, so the game need not pass it in.
- Wheel rows (only with a wheel connected) and an HDR calibration screen are not built.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R6, #674 (`5d47d05d`) read on main; the tier lists and Low's flat clouds approved; record `reviews/done-sweep/SET-06.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### SET-07 Accessibility, ray tracing and console presets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | INPUT-11 | todo |

**Scope.** The accessibility page, ray-tracing rows, console presets, and a per-action hold assist choice for each holdable action (INPUT-11's `ActionMap::set_hold_assist`, kept in the binding profile; `reviews/input11-ruling.md` point 13).

**Spec.** Evolution path v1 (P5).

### SET-08 Voice and telemetry rows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-09 | todo |

**Scope.** Voice chat and telemetry consent rows shown in dashboards.

**Spec.** Evolution path v1 (P6).

### SET-09 v3: per-user profiles and certification

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | SET-08 | todo |

**Scope.** Per-user profiles on shared machines, suspend and restore, certification on every
platform.

**Spec.** Evolution path v3.

### SET-10 Move the `settings_*` agent surface into `euc_settings`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | REFL-09 | done |

**Scope.** The `settings_*` tools live in `euc_engine_mcp/src/settings.rs` today. Move them into `euc_settings`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_settings --features tools`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/SET-10.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### SET-11 The client reads a game's saved values for its game rows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ONLN-15 | done |

**Goal.** A game's saved value of a `Game` row with no player scope reaches the running client
and the modules it feeds. Today `PlayerSettings` holds only the player's rows: such a row
cannot be stored (`SettingsError::NotPlayer`) and resolves to its catalogue default, whatever
the game saved under `engine/games/<game>/config/`. The services read their game's values from
a file they are given (`--settings`, ONLN-15); the client has no equivalent. After this WP the
game hands `PlayerSettings` its saved values, built into its program, and every `Game` row
resolves to them.

**Read first.** Settings doc §1 (where a game's values live), §3 (scopes: "the game's saved
value is what a new player starts with") and §4 (presets); the player-settings spec, "Two
stores" and Implementation status; ONLN-15's `Built` in the online-services build spec;
`euc_settings` `player.rs` (`PlayerSettingsDesc`, `PlayerSettings::open`, `value`,
`honours`), `store.rs` (`SettingsStore::resolved`, `set`), `document.rs` (`LoadReport`);
`euc_reflect::settings` (`Values`, `Catalogue::resolve`, `value_problems`);
`euc_client` `client.rs` (`ClientDesc::settings`, `Client::open`) and `region.rs`;
`euc_online_svc` `settings.rs` (the services' reader of the same files).

**How the values travel.** A game's values are part of the game, not of the player's data: the
game's program carries them. `game_values!` takes the game's `config/<module>.ron` files by
path, relative to the file that names them, through `include_str!`, so cargo rebuilds the game
when the studio or `settings_set` changes one, and a packaged build has them inside its
executable with no file to lay out, find or keep the player from editing. `GameValues::read_dir`
reads the same files from a folder at run time for tools, tests and a game that prefers files.
Packaging is unchanged. Per-platform folders (`config/<platform>/`, settings doc §1) are left
for when packaging needs them.

**How they resolve.** Under the player and over the catalogue, as settings doc §3 says:
- A `Game` row with no player scope takes the game's value; nothing the player does changes it
  (`set` still refuses it with `NotPlayer`). It is read whether or not the game lists it among
  its Settings screen's rows, since it is not a row of that screen.
- A `Game` row with a player scope and no tiers starts at the game's value: the player's saved
  value wins, and removing it returns to the game's value.
- A tiered player row keeps following the preset: the tiers are the game's per-preset values
  (§4), and a single saved value would pin the row under every preset. The game's value for it
  is reported, not applied.
- Values a game may not save are dropped and reported in `LoadReport::game_values`, as the
  studio reports them (`Catalogue::value_problems` with `Scope::Game`): an unknown key, another
  scope, a value the row refuses, a row the engine does not read yet.

**Change.**
- `euc_settings`: new `src/game_values.rs` (`GameValues`, `game_values!`);
  `PlayerSettingsDesc::game_values` and `with_game_values`; `PlayerSettings::open` checks them
  and hands them to the store; `SettingsStore::set_game_values` and `resolved` layer them;
  `PlayerSettings::value` reads a row with no player scope whether or not it is listed;
  `LoadReport::game_values`.
- `euc_client`: `region.rs` docs and its test; `ClientDesc::settings` docs.
- `online-services.settings.ron`: `online.max_rtt_ms` gets `live: true`.

**API.**

```rust
// euc_settings
pub struct GameValues { /* Values */ }
impl GameValues {
    /// Module files as (path, text), as `game_values!` gives them.
    pub fn from_files(files: &[(&str, &str)]) -> Result<Self, String>;
    /// Every `*.ron` directly in `dir`, in name order. A missing folder is empty.
    pub fn read_dir(dir: &Path) -> Result<Self, String>;
    pub fn values(&self) -> &Values;
}
#[macro_export] macro_rules! game_values { ($($path:literal),* $(,)?) => { ... } }
pub struct PlayerSettingsDesc { pub rows, pub modules, pub game_values: GameValues }
impl PlayerSettingsDesc { pub fn with_game_values(self, values: GameValues) -> Self; }
pub struct LoadReport { /* ... */ pub game_values: Vec<Problem> }
impl SettingsStore {
    /// Applies them under the player's values; returns what was not applied.
    pub fn set_game_values(&mut self, values: &Values) -> Vec<Problem>;
    pub fn game_values(&self) -> &Values;
}
```

**Steps.** `GameValues` and the macro with unit tests; the store's layering and the open-time
check; `value` for fixed rows; the client's region test; the settings file; the player-settings
spec (Implementation status, "Two stores"), the online-services spec's ONLN-15 note,
`progress.md` and this WP's `Built`.

**Tests.**
- `euc_settings/tests/game_values.rs`: `a_fixed_row_takes_the_games_value` (90 for
  `online.max_rtt_ms`, read with and without listing it as a row, and `set` refuses it);
  `a_game_that_saves_nothing_gets_the_default`; `a_player_row_starts_at_the_games_value`
  (the player's value wins, and reset returns to the game's); `a_tiered_row_follows_the_preset`;
  `values_a_game_may_not_save_are_dropped_and_reported`; `the_macro_reads_files_at_build_time`
  (a fixture `config/` folder in the test, through `game_values!`, equal to `read_dir`);
  `bad_files_name_themselves` (a parse error and a key saved in two files name the files).
- `euc_client` `region.rs`: `a_games_saved_ping_limit_reaches_the_choice`: a game's saved
  `online.max_rtt_ms` of 90 reaches `region_choice`; a player cannot set it.

**Settings.** `online.max_rtt_ms` becomes `live` (the client reads it, and the services
already did). No new key.

**Done when.** `cargo test -p euc_settings -p euc_client --features euc_client/online`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** A player can change no fixed row; tiered rows still follow presets; values are
checked once at open; the executable carries the values with no packaging change; no game's
values are in the engine.

Filed by the ONLN-15 review recheck (delegated review, 2026-11-13;
`reviews/onln15-pr421-review.md`), when `online.max_rtt_ms` stayed not live for want of it.

**Built.** Provisional on: nothing; ONLN-15's `RegionChoice::from_settings` and the
services' `--settings` reader are used as merged.

- `euc_settings::GameValues` (`src/game_values.rs`) holds a game's values from its
  `config/<module>.ron` files. `from_files` takes `(path, text)` pairs, `read_dir` reads a
  folder in name order (a missing folder is empty), and the `game_values!` macro builds the
  files in with `include_str!`. A key saved in two files is an error naming both.
- `PlayerSettingsDesc::game_values` / `with_game_values`. `PlayerSettings::open` hands them to
  `SettingsStore::set_game_values`, which checks them once with `Catalogue::value_problems`
  (`Scope::Game`), drops tiered player rows, keeps the rest and returns the problems in
  `LoadReport::game_values`.
- `SettingsStore::resolved` starts from the game's values, then the player's documents, then
  safe video, the staged display mode and locks as before. `store_row` (and so "a value equal
  to the base is not saved") compares with the game's value when there is one, so a player
  can still choose the catalogue default over the game's value, and `reset` returns to the
  game's value.
- `PlayerSettings::value` reads a row with no player scope whether or not the game lists it.
- `online.max_rtt_ms` is live: `Client::region_choice()` reads the game's value.
- Tests: `euc_settings/tests/game_values.rs` (seven, fixtures in `tests/fixtures/game_config/`)
  and `euc_client` `region.rs` `a_games_saved_ping_limit_reaches_the_choice`.

Choices and why:
- **In the program, not a packaged file.** A game's values are part of the game, so the
  executable carries them, cargo rebuilds when the studio changes one, and packaging, the
  content layout and the player's folder are unchanged. A game that prefers a file calls
  `read_dir` itself. No new crate or layer edge.
- **Checked once, at open, and reported, not refused.** A bad value must not stop a shipped
  client from starting; the game's own test (or the studio) sees `LoadReport::game_values`.
- **Tiered rows ignore a single saved value.** A saved value beats tiers in
  `Catalogue::resolve`, so applying one would pin the row under every preset; the game saves
  that row's tiers instead (settings doc §4).
- **Fixed rows are read whether listed or not.** They are not rows of the Settings screen, so
  the row list, which picks what the screen shows, does not hide them.

Still open:
- Per-platform values (`config/<platform>/`, settings doc §1) are not read; they wait for
  packaging.
- Session locks still enforce against the catalogue default (`SessionLocks::enforce`), not the
  game's value; no lock rule needs otherwise today.
- The agent surface's `settings_*` tools over a headless store do not load the game's values;
  the studio reads the game's files itself.
- Other `Game` rows with no player scope that a client module reads by key can now be fed the
  same way; each turns live with the WP that shows its reader is fed.
- (Delegated, Decision Maker, 2026-12-08: approved, built into the program as the shipped shape; `read_dir` stays for tools and file-based games, batch41-ruling-b R7.) Person check: that building a game's values into its program (rather than a packaged `config/` file) is the shape wanted for shipped games.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R7, #694 (`24aa0129`) read on main; `cargo test -p euc_settings -p euc_client --features euc_client/online` in `ci-logs/sweep2/extra-b41.log` (exit 0, L340); the shape approved; record `reviews/done-sweep/SET-11.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### SET-12 Settings tools keep a running game's session locks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | SET-01 | done |

**Goal.** Off the P3b → P4 gate. Filed by the SET-01 done ruling (`reviews/done-sweep/batch17-ruling-b.md` B2). `settings_locks` needs
the same `WorldWrite` as `settings_apply` and replaces the locks, so an agent could lift a lock and
then write. Today the surface's store is in memory with no game's locks. If `SettingsSurface` is
ever bound to a live game's store, `settings_locks` is refused, or needs a permission above
`WorldWrite`.

**Tests.** With a game-set lock, `settings_locks []` then `settings_apply` is refused.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (agent surface).

**Built.** `SettingsSurface::with_game_store` binds the surface to a running game's player settings; there `settings_locks` is refused, so an agent cannot lift the game's locks and then write. Test: `agent_surface::tests::a_game_stores_locks_cannot_be_lifted_by_an_agent`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row SET-12; record `reviews/done-sweep/SET-12.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### SET-13 The settings check counts a reader in any engine crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | SET-01 | done |

**Goal.** Filed by the TERR-19 done ruling (`reviews/done-sweep/batch27-ruling-C.md` P11). `check-settings` counts a setting as read
only in its owning module's crates, so `gameplay.competitive`, which `euc_rhi` and terrain ground
cover read, cannot be `live`. Count a reader of a key in any engine crate, and give
`gameplay.competitive` `live: true` in the same change. Fix the "(live)" wording on `COMPETITIVE`
(`euc_terrain_render` `ground_cover.rs`:125) here too.

**Read first.** `docs/game-engine/settings.md` §6 ("Live or not yet") and §7 ("Checks"); the
module spec's settings files paragraph; `euc_knowledge::settings::check_project` and its tests;
`xtask` `check_settings`; the TERR-19 record in
[terrain-foliage.md](../world/terrain-foliage.md) (the P11 person check).

**Change.** `euc_knowledge`: `src/settings.rs` (the check) and a new `src/settings/readers.rs`
(the source index). `xtask`: `check_settings` prints the cross-module readers.
`docs/game-engine/modules/gameplay/gameplay-framework.settings.ron`: `gameplay.competitive`
gets `live: true`. `euc_terrain_render` `ground_cover.rs`: the doc on `COMPETITIVE`.
`docs/game-engine/settings.md` §6 and §7.

**API.**

```rust
// euc_knowledge::settings
pub fn check(root: &Path) -> io::Result<Report>;          // check_project's problems + reads
pub struct Report { pub problems: Vec<Problem>, pub reads: Vec<LiveRead> }
pub struct LiveRead { pub module: String, pub key: String, pub readers: Vec<String>, pub outside: bool }

// euc_knowledge::settings::readers
pub struct SourceIndex;                                    // every crate's src/, read once
impl SourceIndex {
    pub fn load(root: &Path) -> io::Result<Self>;
    pub fn readers(&self, key: &str) -> Vec<&str>;
    pub fn setting_constants(&self) -> Vec<SettingConstant>;
}
```

**Steps.**
1. Read every `engine/crates/<group>/<crate>/src/**/*.rs` once into a set of key-shaped string
   literals per crate (the same match as `text.contains("\"key\"")`, found at every quote).
2. A live setting passes when any crate names its key; record its readers, and whether none of
   them is a crate of the declaring module.
3. A setting constant (`/// \`key\` …` over `const NAME: &str = "key";`) under a declared prefix
   whose key no settings file declares is a problem.
4. `check-settings` prints `<module>: <key>: read outside its module by <crates>`.
5. `gameplay.competitive` gets `live: true`; the `COMPETITIVE` doc says whose setting it is.

**Tests.** `euc_knowledge` `settings::tests`: a fixture key read only by another module's crate
passes as live and its reader is named
(`a_setting_read_only_by_another_modules_crate_is_live_and_its_reader_named`); a live key with no
reader fails (`a_live_session_setting_needs_a_crate_that_reads_it`); a setting constant naming an
undeclared key fails (`a_setting_constant_naming_an_undeclared_key_fails`);
`gameplay.competitive` is live and read outside its module by `euc_rhi` and
`euc_terrain_render` (`gameplay_competitive_is_live_and_read_by_other_modules`);
`settings::readers::tests` for the literal and constant scanners.

**Settings.** `gameplay.competitive` becomes `live: true`. No new setting.

**Done when.** `cargo test -p euc_knowledge`, `cargo run -p xtask -- check-settings` and
`cargo run -p xtask -- ci` pass.

**Review.** The check stays strict: a key is still declared in exactly one settings file
(`Catalogue::problems`), a live key no crate names still fails, and a reader cannot make an
undeclared key pass. The scan reads each source file once, not once per key.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md), `docs/game-engine/settings.md`.

**Built.** As above. `check-settings` now reports
`gameplay-framework: gameplay.competitive: read outside its module by euc_lighting, euc_rhi,
euc_settings, euc_telemetry, euc_terrain_render`, the only live setting read only outside its
module.

Provisional on: the TERR-19 ruling (P11) that a reader in any engine crate counts.

Choices and why:
- **Any crate under `engine/crates`, `src/` only.** A test or a fixture is not a reader, as
  before. `xtask` and the tools outside `engine/crates` are not engine crates a game links.
- **One pass, a literal set per crate.** The old check walked the owning crates per key; walking
  every crate per key would read the tree hundreds of times. Finding `"key"` at every quote gives
  the same answer as the old `contains`, so no key that passed before fails now.
- **Readers are named only when they are all outside the module.** A key read by its own crate
  and also elsewhere is the usual case and would bury the one line worth reading.
- **An undeclared key is caught at setting constants, not at every literal.** About 490
  key-shaped literals under declared prefixes are metric, profiler and pass names, not settings,
  so refusing every undeclared literal would be noise. The engine names the settings it reads in
  `&str` constants whose doc opens with the key (103 today, none undeclared); one with no
  declaration fails. Reading a key nobody declares by a bare literal is still refused at run
  time (`SessionValues`, the resolved values have no row).
- **No other key flipped.** Counting any crate makes these non-live keys named only outside
  their module's crates; each is a mention (a menu row, a locked-cvar list, a rule, a test
  catalogue), not a demonstrated read, and is its module owner's call: `ui.text_scale`,
  `ui.color_vision`, `ui.high_contrast`, `ui.narration`, `r.light.ray_tracing`,
  `r.gi.debug_view` (named by `euc_settings`), `netcode.max_rewind_ms` (`euc_telemetry`'s
  `LOCKED_CVARS`), `mem.leak_sample_rate` (`euc_diagnostics`), `r.gi.probe_spacing`
  (`euc_reflect`), `snd.propagation` (`euc_knowledge`).

Still open:
- "Names the key" is still a text match: a doc comment quoting `On("gameplay.competitive")` or a
  list of locked cvars counts as a read, which is why `euc_settings` and `euc_telemetry` appear
  above. A typed reader (a reader that registers the keys it reads) would close it.
- A setting constant with a misspelt prefix (`"gamplay.x"`) is not caught; only keys under a
  declared prefix are checked.

Person check: that a reader outside the declaring module is enough for `live` with the
cross-module readers printed, rather than also requiring the owning module to list them.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B9; record `reviews/done-sweep/SET-13.md`.

### SET-14 A page ranks its GPU without blocking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | RHI-34 | done |

**Goal.** Filed by the #907 review (`reviews/p4w-pr907-review.md` C3). On a page every hardware
GPU gets no recommended preset. The browser reports no video memory (`vram_mb` is 0), and
`run_timed_pass` refuses on a page (it cannot wait), so `known_facts` returns `None` and
`euc_client` logs that the GPU could not be ranked. Give a page a ranking that never waits. Two
ways, and the WP chooses between them:
- the canned pass over a few frames, with its timestamps read back without waiting (`start_read`),
  and the facts filled in when they land;
- a ranking from the browser's `GPUAdapterInfo` (vendor or architecture, such as
  `intel gen-12lp`).

**Tests.** On a device under `Device::simulate_page`, a hardware adapter gets facts the probe can
rank, without a blocking call and without a validation error; the first launch records a preset.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (the probe);
[rhi.md](../../modules/rendering/rhi.md) (RHI-34).

**Built (review).** Provisional on: nothing. Of the two ways, the WP chose the canned pass
read back without waiting: it keeps the probe on the bands SET-02 calibrated, while a ranking
from `GPUAdapterInfo` would need a vendor and architecture table nobody has measured, and
`wgpu` 30 drops those fields on the web (`map_adapter_info` keeps only the description).

- `euc_rhi::start_timed_pass` / `TimedPassProbe` (`src/timed_pass.rs`): the pipeline is made at
  once (`PipelineCache::get_or_create`); the first `poll` that finds it ready submits the
  warm-up passes and `desc.passes` timed ones in one submit, each between its own pair of
  timestamps, resolved and read in the same encoder; a later `poll` takes the readback
  (`TimestampReadback::try_take`) and answers once with a `TimedPass` on `GpuTimestamps`. A
  pending pipeline holds the submit, a failed one is the answer's error, and the budget does
  not apply. A device without GPU timestamps gets `RhiError::Unsupported`, since nothing else
  times the pass without waiting. Dropping the probe frees its target and pool.
- `euc_settings::PendingFacts` (`src/gpu.rs`), from `start_device_facts(_with)` or
  `PendingFacts::start(device, facts, desc)`: the adapter info's facts, with the pass's 1080p
  time filled in when it lands; `poll` gives `Some(known_facts(..))` once. A software adapter,
  or a device that cannot start the pass, answers on the first poll untimed.
- `euc_client`: on a first launch whose `device_facts` are `None` on a device that cannot wait
  (`Device::waits_block`), `OpenWindow::open_on` starts `PendingFacts`, and `begin_frame`
  polls it; when it lands, `rank_gpu` runs `PlayerSettings::first_launch`, reports the
  recommended preset and calls `apply_settings`. Facts that still cannot rank the GPU are
  reported once, as before. `Client::ranking_gpu` and `Client::rank_gpu_later` expose it.
  Natively nothing changes: the blocking pass still runs before the first frame.
- Tests: `euc_rhi` `a_page_times_the_canned_pass_without_waiting`; `euc_settings`
  `a_page_ranks_a_hardware_gpu_without_waiting` (a page GPU's facts on lavapipe under
  `simulate_page(true)`: timed, rankable, the first launch records a preset at most Medium,
  no validation error); `euc_client` `a_page_ranks_its_gpu_over_its_first_frames`.

Still open:
- A page without the `timestamp-query` feature (Safari today, and Firefox without the flag)
  still gets no recommended preset, and the client says so.
- The first frames on a page draw at the store's defaults until the ranking lands and the
  preset is applied (a few frames: the pass is one submit).
- Carried to VER-23 (the browser check).
- Chrome rounds GPU timestamps to 100 µs, about 1% of the reference GPU's 720p pass; a pass
  read as 0 is dropped, which biases a fast GPU's median upward (SET-15 times the batch span).
- SET-15 carries the #933 post-merge review's findings (`reviews/p4-pr933-postmerge-review.md`).
  Chrome rounds timestamps to 100 µs unless its developer flag is on, about 1% of the
  reference GPU's 720p pass.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK WITH CARRY, VER-23); `euc_rhi` approved at `reviews/p4-pr933-postmerge-review.md`:165; record `reviews/done-sweep/SET-14.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693); SET-15 carries the post-merge findings. Every dependency is `done`.

### SET-15 A page's GPU probe spreads its passes and keeps the player's choice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | SET-14 | done |

**Goal.** Filed by the #933 post-merge review (`reviews/p4-pr933-postmerge-review.md`, M1, M2,
L1 to L3). Player settings, with the client.
- *Spread the probe (M1).* On a page's first launch the probe submits 2 warm-up and 8 timed
  passes of the canned 1280x720 shader in one submit, about 100 ms of GPU work on the reference
  GPU and several times that on a weak integrated one: a one-time stall of 0.1 to 0.5 s in the
  first frames. Submit one or two passes a poll, at most one submit a frame, with the warm-up a
  frame before the timed passes.
- *Keep the player's choice (M2).* On a page `rank_gpu` calls `PlayerSettings::first_launch`,
  which applies the tier's preset unconditionally a few frames after the window opened, so a
  quality row or preset set in between (a startup option, the first-launch card, a URL
  parameter) is overwritten. Apply the preset only if no quality row or preset changed since the
  window opened; otherwise record `recommended` only.
- *Say when the tests skip (L1).* The SET-14 tests return early when the adapter has no
  timestamp queries. Under `EUC_REQUIRE_GPU=1` that fails instead.
- *Give up on a lost device (L2).* A probe whose readback never lands is polled every frame and
  `ranking_gpu()` stays true for the session. Give up after a bounded number of frames, report
  the GPU as unranked, and stop polling.
- *Time the batch span (L3).* Chrome quantises timestamps to 100 µs and zero-length passes are
  dropped. Time first begin to last end over the batch, divided by the pass count.

**Tests.** Under `simulate_page`, no submit carries more than 2 probe passes; a preset set before
the ranking lands survives it, and `recommended()` is still recorded; a timestamp-less adapter
fails the SET-14 tests under `EUC_REQUIRE_GPU=1`; a probe that never lands gives up and reports
unranked; the batch-span timing ranks a GPU whose passes each read under 100 µs.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md), [rhi.md](../../modules/rendering/rhi.md).

**Built.**
- M1: `TimedPassProbe` submits the warm-up and then the timed passes in batches of
  `PROBE_PASSES_PER_SUBMIT` (2), one submit a poll; `most_passes_in_a_submit` reports the most.
- M2: `SettingsStore::quality_edits` counts preset and tiered-row sets and resets this session;
  the client reads it when the ranking starts, and `first_launch_since` applies the preset only
  when it has not moved, recording `recommended` either way (`PlayerSettings::recommended`).
- L1: the SET-14 tests in `euc_rhi`, `euc_settings` and `euc_client` fail under
  `EUC_REQUIRE_GPU=1` when the adapter has no timestamps.
- L2: `PendingFacts` gives up after `PROBE_GIVE_UP_POLLS` (600) polls, or `give_up_after(n)`,
  and answers unranked.
- L3: `batch_pass_ms` times each batch from its first begin to its last end over its passes.
- Tests: `a_page_times_the_canned_pass_without_waiting` (at most 2 passes a submit),
  `a_preset_set_before_the_ranking_lands_survives_it` and
  `a_preset_chosen_while_the_page_ranks_its_gpu_stays` (store and client; a reset of a tiered
  row counts too), `a_probe_that_never_lands_gives_up_unranked`, and the unit tests
  `the_probe_submits_its_passes_two_at_a_time` and
  `a_batch_span_times_passes_shorter_than_the_quantum`. Run on lavapipe with
  `EUC_REQUIRE_GPU=1`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 3: MARK; built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); the protected `euc_rhi` change approved as architect there; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.

## Module rules for implementers

1. A bad settings file never stops a boot; safe video always works.
2. Locks change resolved values, never the player's stored values.
3. Rows live in `.settings.ron` files; this crate never invents a row.

### SET-20 A Phone preset that phones start on

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | SET-14, SET-15 | review |

**Goal.** A 3D page on a phone started at High, because phone browsers seldom give the timestamps
the GPU probe needs, and Low is still made for a computer. Add a preset meant for phones and start
phones on it.

**Built.**
- `Tier::Phone`, below Low. A setting gives it a value with the new field `phone`; without one it
  takes its Low value, else its default. No existing `tiers` row changed. The renderer's own quality
  tier at Phone is Low.
- Phone values: half render scale (between 0.4 and 0.75 with dynamic resolution), sun shadows to
  40 m with still shadows kept (LGT-60), 256-texel lamp shadows, no ambient occlusion, probe
  reflections, 2x texture filtering, coarser detail levels and nearer ground cover, tree impostors and
  fog slices.
- `AdapterFacts::phone` (from `is_phone`, the browser's user agent, touch points and whether its main
  pointer is a finger: phones and tablets, an Android tablet asking for desktop pages among them, not
  touch laptops) is recommended Phone at once, before the swapchain is made, with no
  timed pass. It is the first launch's choice only: a saved preset stays.
- A row the game does not show reads as its phone value at Phone, since no module has defaults of its
  own below Low. Once given a value, a hidden row always reads as the preset's, so what Phone lowered
  comes back when the player leaves it.
- Choosing Phone clears saved edits to the untiered rows it has values for, and an edit to one at
  Phone counts as a quality edit.
- Dynamic resolution follows a changed `r.post.scale` until its first GPU time lands, so the setting
  still works where there are no timestamps.

**Tests.** `euc_reflect` (values, fallback, mistakes), `euc_settings` (`probe`,
`tests/open_world.rs`), `euc_post` (`drs`), `euc_client`'s
`hidden_rows_come_back_after_phone_and_after_a_step`, and VER-75's page as a phone.

**Decided (the Decision Maker, 2026-12-23, not Ollie).** Phone is shown on every device's preset
row; the phone values as built, with `r.post.drs` said to be on because post's own default is off;
which browsers count as phones.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-21 Automatic quality steps a game can fill in

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | SET-20, POST-05 | review |

**Goal.** Dynamic resolution is the engine's only automatic answer to slow frames, and it needs GPU
timestamps. Give the engine an ordered list of quality steps it moves down while frames run slow and
back up slowly once they recover, which a game can fill in.

**Built.**
- `QualityLadder`: ordered `QualityStep`s, each a name and changes to settings (`set`, `off`,
  `at_most`, `times`). A step may have only a name, for the game to act on (a smaller crowd).
  `QualityLadder::standard()` is the engine's own. `Client::set_quality_ladder` checks a game's steps
  (unknown, not live or restart settings, repeated names) and refuses a bad list.
- `AutoQuality`: a governor over frame intervals, with no clock of its own. Two slow seconds (a
  quarter of the frames late, and the mean over the target) take a step; ten good ones give one back, and a step that had to be retaken doubles that wait to two
  minutes at most. Lone hitches, hidden pages and loading do not count. Steps that change nothing at the
  preset in force are passed over. When every step is taken and frames are no faster (a browser held
  to 30 frames a second, a game bound by its CPU) the quality is given back and it tries again
  minutes later; if that makes frames slower than the last step had them, the steps are taken again
  at once and kept for five minutes.
- A step takes a setting under a session lock no lower than the lock allows, and a hidden row a step
  changed reads as the preset's value once the step is given back.
- `settings.auto_quality` (a player row; on at Phone, off elsewhere) and `settings.auto_quality_fps`
  (60, and 45 at Phone since SET-22). The target is never above the display's rate or the player's frame cap.
- The client applies the steps as a layer over the player's settings: nothing is saved, and changing
  the preset starts again. `Client::auto_quality()` says what is taken, and every step calls the
  `on_settings_applied` listeners.
- `PlayerSettings::values()` resolves the settings once for many reads; `apply_settings` uses it.

**Tests.** `auto_quality`'s unit tests, `tests/auto_quality.rs`, and `euc_client`'s
`slow_frames_take_the_games_quality_steps` and `hidden_rows_come_back_after_phone_and_after_a_step`.

**Decided (the Decision Maker, 2026-12-23, not Ollie).** On at Phone only; the standard steps and
their order; the governor's numbers.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-22 Automatic quality falls faster when a game is far too slow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | SET-21 | review |

**Goal.** Each step took three seconds whatever the speed, so a Pixel 6 at 22 frames a second was
nearly at the end of a 15 second test when the last step landed.

**Built (review).** The first step still needs two slow windows. After it, one window whose mean is past
1.4 times the target is enough for the next, so such a game loses a step about every two seconds. A game
only a little slow, one that has just been given a step back, and one with no step left, wait as before.

**Tests.** `auto_quality`'s `a_game_far_too_slow_steps_down_sooner` and
`at_45_whole_refreshes_are_clearly_slow_or_clearly_not`.

**Decided (the Decision Maker, 2026-12-24, not Ollie).**
- 1.4 times, not the 1.5 first built, which falls exactly on 30 frames a second at a target of 45.
- `settings.auto_quality_fps` is 45 at Phone. At 60 a Pixel 6 took all eight steps, for 59.5 uneven frames
  a second and a blocky picture. 45 is two refreshes at 90 Hz, and no whole refresh of a 60, 90 or
  120 Hz screen lies near where a frame counts as late. On a 60 Hz screen a phone at 43 to 60 may mix
  one and two refreshes; that is accepted for the picture.

**Measured on a Pixel 6** (Ollie, 2026-12-24): 41.8 frames a second over 20 s, ending at step 3 of 8. Only
one of the three changes anything at Phone, "shadow distance", and the render scale stayed at 0.5. Whether
that step made frames any faster is not known. The Decision Maker accepted this and asked to see it again if plain Phone falls
below 40 there or the steps reach "resolution". A run later that day held 41.9 with no step taken.

**Before `done`.** `r.post.drs_target_ms` still aims for 60 at Phone, which
matters only on a phone whose browser gives GPU times; measure one first.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-23 More than one pad button for an action

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-06 | review |

**Goal.** From a game's feedback list, entry 17. The Controls page showed one pad button for an action, so a second default could be neither seen nor changed.

**Built (review).** `PlayerSettingsDesc::with_gamepad_slots(n)`, 1 to 4, and 1 unless asked. Each slot is
rebound and saved on its own.

**Tests.** `a_second_pad_button_has_a_slot_of_its_own` in `euc_settings`' `tests/controls.rs`.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md).

### SET-24 Automatic quality tells a slowed chip from steps that do not help

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-21, POST-43 | review |

**Goal.** From a game's feedback list, entry 37. On a Surface Pro (Iris Xe) every pass, those of fixed work too, grew
about 2.3 times slower together after five minutes. The steps then seemed not to help, and twice the game went back to
full quality for three seconds at its slowest moment.

**Built (review).**
- `AutoQuality::gpu` takes the GPU's time for the frame and for one pass of fixed work (`GpuPace`; the client feeds it
  POST-43's). The best time that pass held over two windows is its speed when cool. Each kind of work has a best of its
  own, so sharpening turned on does not read as a slowed chip.
- The chip has slowed when the fixed pass takes 1.3 times its best and the GPU's frame fills 70% of the interval. The
  second part leaves out a chip that idles while the CPU holds the game up. The steps are then kept.
- Steps are judged at the chip's speed now, so a chip that slows while they are taken does not make them look useless.
- Quality is given back one step at a time, never all at once, and the first step whose loss makes frames slower is taken
  again.
- The log says which it was: the chip runs so many times slower than at its best, the steps did not make frames faster, or
  giving a step back made frames slower.

**Limits.** On a device without timestamps between passes (most browsers and phones), a slowed chip still looks like steps
that do not help, and only the one-step-at-a-time rule protects the player. The same holds for a game that replaces post's last
step altogether. A game started on a chip that is hot already
takes that speed as its best until it cools.

**Tests.** `auto_quality`'s `a_chip_that_slows_itself_down_keeps_its_steps` (the feedback's 2.3 times),
`a_pass_that_does_other_work_is_not_a_slowed_chip` and
`a_chip_at_full_speed_or_with_little_to_do_gets_its_quality_back`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Before `done`.** A long play on a laptop or tablet that heats up, with its log.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-25 The standard steps reach the short lighting program

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-21, LGT-61 | review |

**Goal.** From a game's feedback list, entry 38. No standard step turned off screen GI or touched the shadows' filter,
cascades or size, so the lowest quality still ran the whole lighting program.

**Built (review).**
- Two new steps after "ambient occlusion": "bounced light" (`r.gi.method = baked`) and "shadow detail" (4 filter samples,
  2 cascades, 1024 texels at most). There are ten steps now.
- After the first three, a view with no light probes, reflection captures, lightmaps or area lights is lit by the short program.
- The client's log says which program the view got and what kept it from the short one, a few frames after the settings
  change and only when it is not what it said last. `LightingStats::whole_reasons` gives a game the same words.

**Not built.** A step that turns reflection captures off: indoors the sky would show in every floor. A game that can spare
them adds `.off("r.gi.reflection_captures")` to a step of its own.

**Tests.** `the_first_three_steps_leave_a_view_to_the_short_lighting_program`,
`the_standard_steps_name_live_settings_and_only_ever_lower_them`, and `euc_lighting`'s
`the_lean_resolve_lights_as_the_whole_one_does`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Before `done`.** What each step is worth on an integrated chip, and a person looks at "shadow detail" on High, where the
shadows still reach their full distance.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-26 Automatic quality keeps its steps when another setting changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-21, POST-45 | review |

**Goal.** From a game's feedback list, entries 41 and 42. Changing any quality row sent the steps back to the top, and a
resolution step did nothing at dynamic resolution's floor, yet counted as one that does not help.

**Built (review).**
- Only another preset, or turning automatic quality off, starts the steps again. Any other change to a quality row keeps them and judges them afresh.
- The standard steps already lowered all three render scale settings. They changed nothing because FSR 1 was held at half scale,
  where dynamic resolution already was: POST-45 lowers that. `QualityStep::resolution` lowers the three for a game's own steps.
- `AutoQuality::refresh_with` passes over a step the engine would make nothing of. The client uses it for the render scale:
  under dynamic resolution only its lowest scale counts, and nothing below what the upscaler takes does.

**Tests.** `slow_frames_take_the_games_quality_steps` in `euc_client`, and
`a_step_the_engine_would_make_nothing_of_is_passed_over`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).

### SET-27 Graphics built into the processor start lower

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-02 | review |

**Goal.** From a game's feedback list, entry 39. The timed pass put an Iris Xe (13.7 ms) at Medium, where a real level took 25 to
60 ms.

**Built (review).** An integrated part needs the timed pass within 8 ms for Medium (`INTEGRATED_MEDIUM_US`), else it gets Low.
The pass is a short burst, while a level shares the memory and the power with the processor. Bands for other parts are as
they were. A preset already saved stays, and a page's GPU, which reports no kind, is ranked as before.

**Not built.** Testing again on the game's own first pictures. Automatic quality does that while the game runs, where it is on.

**Tests.** `the_timed_pass_only_lowers_the_recommendation`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Before `done`.** The pass on two more integrated chips, one of them Apple's, which counts as integrated and has not been timed.

**Spec.** [player-settings.md](../../modules/gameplay/player-settings.md) (Practice, Presets).
