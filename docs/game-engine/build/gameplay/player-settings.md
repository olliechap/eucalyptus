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
- Probe bands calibrated on the reference GPU, an RTX 4070 Laptop at 5.2 ms (SET-02, review).
- **Missing:** an Ultra-band check on a desktop card faster than the reference, the first-launch card and brightness
  pattern, rebinding and whole-profile tools, the roaming hand-off to online services. The look rows stay hidden until input reads them (INPUT-04). Settings: 6 keys, 3 live.

## Work packages

### SET-01 Controls page rebind rows and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** The controls page lists actions with their bindings and rebinds them through input's
`RebindTicket` with conflicts, and `settings.*` tools read and write rows (respecting locks).

**Tests.** `rebind_row_updates_binding`, `conflict_offers_swap`; contract tests.

**Done when.** `cargo test -p euc_settings -p euc_input -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Tools cannot bypass session locks.

### SET-02 Calibrate the probe bands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | XS | — | review |

**Goal.** Measure the timed pass on the reference GPUs and set the bands in `timed_tier` from data.

**How to measure.** On the reference machine, from `engine/`:
`cargo run --release -p euc_settings --example gpu_probe`. It prints the GPU, vendor, backend and
driver, then five runs of the timed pass (32 passes within 2 s each) with each run's 1080p time in
microseconds and the tier today's bands give it. Paste the whole output, with the date, into this
WP's review.

**Done when.** The bands and the measurements are in the module spec; `cargo test -p euc_settings`.

**Review.** Measurements recorded with GPU, driver and date.

### SET-03 Look rows and the first-launch card

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | INPUT-04 | todo |

**Goal.** The cm/360, DPI, aim ratio and monitor-match rows show and apply through input; a
first-launch card with a brightness pattern sets display brightness once.

**Tests.** Look rows round trip through input; first launch shows the card once.

**Done when.** `cargo test -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** Rows hide when input cannot honour them.

### SET-04 Frame cap, aim-assist tiers and subtitles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | INPUT-05, RHI-07 | todo |

**Goal.** Rows for a frame cap (replacing the present-mode stand-in in `SettingsApplied`), aim-assist
tiers, and subtitle size and background.

**Tests.** Row tests; `settings_applied_reports_frame_cap`.

**Done when.** `cargo test -p euc_settings`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Competitive locks cover the new rows where needed.

### SET-05 Roaming through online services

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ONLN-02 | todo |

**Goal.** The game client moves roaming bytes to and from the account profile through the online
client, with no crate edge between settings and online services.

**Tests.** Round trip through a fake online client.

**Done when.** `cargo test -p euc_settings -p euc_online`; `cargo run -p xtask -- ci`.

**Review.** Machine rows never roam.

### SET-06 Open-world graphics rows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POST-05 | todo |

**Scope.** View distance, foliage, motion blur, depth of field, dynamic resolution and HDR rows.

**Spec.** Evolution path v1 (P4).

### SET-07 Accessibility, ray tracing and console presets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | INPUT-11 | todo |

**Scope.** The accessibility page, ray-tracing rows, console presets.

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
| P3a | S | REFL-09 | review |

**Scope.** The `settings_*` tools live in `euc_engine_mcp/src/settings.rs` today. Move them into `euc_settings`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. A bad settings file never stops a boot; safe video always works.
2. Locks change resolved values, never the player's stored values.
3. Rows live in `.settings.ron` files; this crate never invents a row.
