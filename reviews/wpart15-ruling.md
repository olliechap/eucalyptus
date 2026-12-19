# WPART-15 Interiors and portals: expansion ruling (2026-12-18)

Decision Maker (delegated; the project owner is away). WPART-15 is an outline (P5, L, todo; WPART-11
is done). Highest WPART in use: 38. No portal code exists in any crate.

## Findings that shape the ruling

- `CellId` has no free bits (levels take all 4; slabs 1 to 63 are WPART-18's), so an interior is not a cell.
- The streamer already brings content onto an **active** cell as a diff, per cell and layer
  (`stream/layers.rs`, with retry and the shared `ActivationBudget`), and persistence captures what
  leaves with a layer. An interior has that shape. "Interiors may be level instances" comes free from
  WPART-11: an interior's payloads may be `instances` plus `level`, one cooked room placed many times.
- "The P5 city" is a game's world, and no game content goes here. VER-06 set the pattern: engine
  gates run on a generated city in `euc_verify_bots`, and a game's world takes the same cases. So
  "50 doors" is an engine fixture with at least 50 doors; the P5 game's count is its own repository's.
- `interior_hop` does not exist; the framework does (`StreamCase`, `run_case`, `StreamLimits`), and
  its ignored full-length test is the nightly `gate.streaming_full`.
- `SpatialQuery`'s only implementer, `SpatialIndex`, holds no manifest: portal methods on the trait
  with empty defaults would hand audio a silently empty graph.

## Decisions

D1. **Key.** An interior is identified by an authored, world-unique `InteriorId` and keyed to one
exterior **host cell**: the cell `GridDesc::assign` gives the interior's bounds (the cook computes
it; nobody types it). Its **portal set** is the portal records that name it. Interiors are not
`CellId`s and use no slab bits.
D2. **Format.** World manifest version 2 (`MWMF`, new `MANIFEST_SCHEMA_HASH`): the header gains
interior and portal counts; two tables follow the deps: interiors (id, host, `f64` bounds,
payload and dep ranges; ascending by id) and portals (id, `from` interior, `to` interior or exterior,
kind Door/Opening, flags STARTS_OPEN/STARTS_SEALED, door `EntityGuid` or 0, `f64` centre, `f32`
normal and half extents of a rectangle; ascending by id). An interior's payloads and deps sit in the
existing tables after every cell's groups, grouped by interior in id order. One valid encoding, zero
padding, exact length, `open` never panics. Version 1 is refused with the version named (cooks are
derived output; re-cook). Format change: a Person check at review (module "Human review required").
D3. **Cook rules** (refused by `finish`): duplicate ids; a portal whose interiors are missing, or
`from == to`; a portal centre more than 0.5 m outside each interior it joins; a non-unit or
non-finite normal or extent; an interior with no portal, or not reachable from the exterior through
portals; an interior payload in a data layer (interiors are base content in v2). Interior content
never feeds HLOD.
D4. **Runtime graph.** `PortalGraph`, built once from the manifest: sorted adjacency, exterior
portals indexed by the leaf cell under their centre (cost follows nearby portals, never the world).
It holds door state (openness 0 to 1, sealed) for every portal, set by gameplay; Openings are always
open. Not saved: the door entity's component is, and gameplay sets the portal from it on spawn.
D5. **Streaming rule** (the spec's 40 m and 15 m). Per source, a shortest-path search over portals,
from the interior the source stands in (`interior_at`) or from the exterior, with straight-line 3D
legs between portals of one space, stopping past the stream radius, never entering a sealed portal.
An interior reached within `world.interior_stream_radius_m` is wanted **Loaded** (staged, nothing
live); it is wanted **Active** within `world.interior_activate_radius_m`, or when every portal on its
path is open (the spec's "visible", without a frustum), or when the source is inside it. Wants are
kept until 1.25 times the radius (the planner's `keep_margin`). Due tick: the tick the source, at its
current speed (at least 1 m/s), reaches the activate radius; now for Active. A wanted interior keeps
its host wanted past every budget, as the cell under a source is. Reads and activation wait for the
host to be `Active`; a host takes its interiors down before it deactivates. Interior reads count in
bytes in flight and deadlines; interior spawns share the tick's `ActivationBudget`. A pinned region
also pins the interiors its box overlaps, and `is_region_ready` waits for them (teleports into
buildings). No memory-pressure rule for interiors in this WP. Search order: distance by
`f64::total_cmp`, then `PortalId`; no hash containers. The same on a server.
D6. **Seamless, testably.** Pop-in and hole get interior meanings: an **interior pop-in** is an
interior that is visible (open path) within the activate radius of a source, or that a source stands
in, and is not `Active`; an **interior hole** is a source standing in an interior that is not
`Active`. Counted per interior-tick with start events, like cells. A hitch is counted, not timed
(VER-06): no tick spawns more than `world.activate_slice_entities`. Limits reuse the spec's rows:
pop-ins as the pop-in row (target 0, hard 3 per 10 min), holes as the hole row (0 and 0). No new
budget row. Milliseconds are a reference-machine run, carried to VER-20.
D7. **API home.** `interior_at`, `portals`, `portal_openness` live on `PortalGraph`
(`WorldPartition::portal_graph()`), not on `SpatialQuery`; they join the trait when the partition
implements it. Audio's request (AUD-07) reads `PortalGraph`. `PortalLink` names interiors and the
host, not two `CellId`s. Record both differences in Implementation status.
D8. **Payload kinds.** `entities`, `instances` and `level` work in interiors. `CellPayloadKind`
gains `supports_interiors()` (false) and defaulted `on_interior_*` hooks; a kind that says no fails
the interior, never its host. `WorldStatics` drawing interiors is WPART-41.
D9. **Split.** WPART-15 (L) is the engine work with hand-built test worlds; the generated city with
at least 50 doors and the `interior_hop` gate are WPART-39 (M). WPART-15's `Built` paragraph says
its gate is WPART-39's; WPART-15 is marked done only with WPART-39 at review or done.
D10. **Settings.** `world.interior_stream_radius_m` (40) becomes live. New
`world.interior_activate_radius_m` (Int 2 to 100, default 15, m, Game, phase 5, live). `from_settings`
refuses an activate radius above the stream radius.

## Replacement text: WPART-15 Interiors and portals (P5, L, WPART-11, WPART-13, WPART-14; todo)

**Goal.** Interior cells keyed by an exterior host cell and portal set, cooked in the world manifest,
streamed through the portal graph by the D5 rule, activated as a diff on the active host, with door
state from gameplay. **Read first:** this ruling; module spec What to build 13, "Interiors and
portals", Task slicing 12, Evolution v2, Human review; `stream/layers.rs` (the model for interior
slots); `activate/persist.rs`; `instance.rs`.
**Change.** `euc_world`: `manifest.rs` (v2), `portal.rs` (new: records, `PortalGraph`, search),
`stream/interiors.rs` (new), `stream.rs`, `planner.rs`, `activate.rs` (+ `activate/interiors.rs`),
`partition.rs`, `stats.rs`, `settings.rs`, `lib.rs`; `euc_world_cook`: `manifest.rs`.
**API** (binding names):
```rust
pub enum PortalKind { Door, Opening }
pub const PORTAL_STARTS_OPEN: u16; pub const PORTAL_STARTS_SEALED: u16;
pub struct InteriorRecord { pub id: InteriorId, pub host: CellId, pub bounds: DAabb, /* ranges */ }
pub struct PortalRecord { pub id: PortalId, pub from: InteriorId, pub to: Option<InteriorId>,
    pub kind: PortalKind, pub flags: u16, pub door: Option<EntityGuid>, pub centre: WorldPos,
    pub normal: [f32; 3], pub half_extents: [f32; 2] }
impl WorldManifest { interiors(), find_interior(id), interior_payloads(&r), interior_dependencies(&r),
    portals(), find_portal(id) }
pub struct PortalLink { pub id: PortalId, pub from: InteriorId, pub to: Option<InteriorId>,
    pub host: CellId, pub centre: WorldPos, pub kind: PortalKind }
impl PortalGraph { fn interior_at(&self, WorldPos) -> Option<InteriorId>; // smallest, then lowest id
    fn portals(&self, InteriorId, &mut Vec<PortalLink>); fn portal_openness(&self, PortalId) -> Option<f32>;
    fn portal_of_door(&self, EntityGuid) -> Option<PortalId>; fn host(&self, InteriorId) -> Option<CellId> }
pub struct InteriorConfig { pub stream_radius_m: f64, pub activate_radius_m: f64 } // 40, 15
pub enum InteriorWant { Loaded, Active }
pub struct InteriorChange { pub tick: u64, pub interior: InteriorId, pub host: CellId, pub state: CellState }
impl CellStreamer { set_interior_wanted(id, Option<InteriorWant>, due: Option<u64>) -> bool;
    interior_state(id) -> CellState; drain_interior_changes(); interior_counters() }
// CellActivator: activate_interior(host, id, &[LoadedPayload], &mut budget), deactivate_interior(host, id, &mut budget), defaulted
// CellPayloadKind: supports_interiors() -> bool (false); on_interior_activate/_deactivate/_unloaded, defaulted
impl WorldPartition { portal_graph(); set_portal_openness(PortalId, f32) -> bool; // false: unknown or NaN; clamps
    set_portal_sealed(PortalId, bool) -> bool; interior_state(InteriorId) -> CellState }
// StreamingStats: interiors: [u32; 7], interior_pop_ins_now, interior_pop_in_ticks, interior_pop_in_events, interior_hole_ticks
// euc_world_cook::ManifestBuilder: add_interior(InteriorDesc { id, bounds }), add_portal(PortalDesc),
//   add_interior_payload(InteriorId, PayloadRecord), add_interior_dependency(InteriorId, AssetId)
```
`StreamingStats::publish` adds `euc.world.interior_pop_in` and `euc.world.interior_hole`.
**Tests.** Cook (`euc_world_cook`): `interiors_and_portals_round_trip`, `one_encoding_for_any_order`,
`the_builder_refuses_bad_interiors` (every D3 case). `euc_world` unit: `version_1_is_refused_by_version`,
`interior_at_picks_the_smallest_then_lowest_id`, `door_guids_map_to_portals`,
`set_portal_openness_clamps_and_refuses_unknown`; fuzz: extend `tests/fuzz.rs` to damaged interior
and portal tables. `tests/interiors.rs` on hand-built worlds over `ScriptedIo`:
`loads_inside_the_stream_radius_and_activates_inside_the_activate_radius`,
`an_open_path_activates_at_the_stream_radius`, `a_sealed_portal_streams_nothing_behind_it`,
`distance_runs_through_the_portal_graph` (a back room 10 m through a wall but 50 m by its doors
stays unloaded), `the_source_inside_keeps_its_interior_active`, `wants_are_kept_to_the_margin`,
`a_wanted_interior_keeps_its_host`, `a_host_takes_its_interiors_down_first`,
`an_interior_activates_as_a_diff` (host entities untouched, spawned once),
`interior_spawns_share_the_tick_budget`, `level_instance_interiors_spawn_derived_guids`,
`interior_reads_retry_and_fail_like_cells`, `a_kind_without_interiors_fails_the_interior_only`,
`changes_inside_an_interior_survive_its_unload` (into the host's `CellDelta`; `owned_entities` holds
them while live), `a_pinned_region_brings_its_interiors`, `pop_ins_and_holes_are_counted` (a slow
disk makes both, a normal one neither), `planning_cost_follows_nearby_portals` (10,000 far interiors
examine no more portals than none), `the_same_walk_gives_the_same_interior_timeline` (twice, and with
sources added in another order). Settings: `interior_radii_come_from_settings`.
**Settings and docs.** D10 in `world-partition.settings.ron` (fix the build spec's key count);
Implementation status (a Done paragraph; the `SpatialQuery` note), "Where the code stands",
`progress.md` row 11. No guide page covers world streaming.
**Done when.** `cargo test -p euc_world -p euc_world_cook`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.
**Review.** No `HashMap`/`HashSet` in the search or slots. Data-layer tests unchanged. The version
bump caught by the schema hash. A failing test for each D3 refusal. Person check (delegated to
review): the MWMF v2 interior and portal tables.

## Replacement text: WPART-39 The `interior_hop` gate (P5, M, WPART-15, VER-06; todo)

**Goal.** A streaming case walks a source through at least 50 doors of a generated city and fails
on any interior pop-in, interior hole, spawn spike or leak. It is the gate for WPART-15 and the
module's v2 "50 doors". **Change.** `euc_verify_bots/src/streaming.rs`, `tests/streaming.rs`.
**API.** `StreamWorld` gains `interiors: u32` and `interior_entities: u32` (`#[serde(default)]`, 0
keeps today's cases byte-identical); `StreamWorld::interior_city()`: 2 km of the current city
(`half_cells: 8`), 64 buildings with a street door, every second one a back room behind an inner
door (96 interiors), each room one instance of one cooked level of 600 entities, one in four street
doors starting open and one in eight an Opening. `StreamRoute::InteriorHop { doors: u32, speed_mps:
f64, open_within_m: f64 }`: walk the street, open each closed door at `open_within_m` (2 m), enter,
cross to the back room if any, leave, close the door 2 m past it. `StreamCase` gains
`interior_radii_m: Option<(f32, f32)>`. `StreamReport` gains `doors_passed`,
`interior_pop_in_events`, `interior_pop_in_ticks`, `interior_hole_ticks`, `interiors_leaked`;
`StreamLimits` gains `max_interior_pop_ins_per_10_min`, `max_interior_hole_ticks` (D6 values).
`pub fn interior_hop() -> StreamCase` (64 doors at 5 m/s), added to `cases()`.
**Tests.** `interior_hop_meets_the_target` (16 doors, debug); the ignored
`the_full_length_cases_meet_the_target` adds `interior_hop()` and asserts `doors_passed >= 50`, so
`gate.streaming_full` runs it nightly with no protected file changed; `the_gates_fail_when_streaming_is_made_worse`
adds a slow disk with radii cut to (3, 2) m, failing on interior pop-ins by name; the round-trip and
run-twice tests cover the new case. **Done when.** `cargo test -p euc_verify_bots`; `cargo run -p
xtask -- ci`. **Review.** Limits are D6's spec rows, not a run's numbers. Person check, carried to
VER-20 at done: the `euc.world.activate` span ≤ 1.0 ms (hard) through the full `interior_hop` on the
reference machine.

## Follow-ups filed (outlines; check the number is still free when filing)

- **WPART-40 Portal frusta** (P5, M, WPART-15, WPART-09): a source's view through an open portal
  activates what it sees, and exterior cells beyond the portal frustum drop to HLOD while a source
  is inside (module spec "Interiors and portals"), keeping invariant 2.
- **WPART-41 Interiors cooked from the world file and drawn** (P5, M, WPART-15, WPART-35):
  `interiors` and `portals` in `eucalyptus-cook world`'s file, per-interior `static_meshes`,
  `WorldStatics` supporting interiors, and `world_portals`/`world_set_portal` tools.

Notes, not filed: PROC-15 cooks generated interiors through `add_interior`; AUD-07, when expanded,
reads `PortalGraph`; the replication interest use of the graph stays with replication and its own
human review.

## Must not

- Mark an Open section Decided, or set WPART-15 or WPART-39 past `review`; add any game's world,
  names or rooms (the fixture is generated, tests build worlds in code); use slab bits or a level
  value for interiors; touch `verify/gates/engine.ron` or the Performance budgets table; wire portals
  into replication interest or anti-cheat; make a setting `live` that nothing reads.
