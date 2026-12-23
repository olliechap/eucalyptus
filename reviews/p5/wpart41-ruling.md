# WPART-41 Interiors cooked from the world file and drawn: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). WPART-41 is an outline (P5, M, `todo`), filed by
`reviews/wpart15-ruling.md`. Read on `main` at `8e78c6522`.

**Ruling: ready, M, one session, no split.** Everything it needs runs on a four-core container with
lavapipe. It adds no setting, no crate, no payload format and no image golden.

## Findings that shape the ruling

- The runtime half exists. `ManifestBuilder` takes interiors, portals, interior payloads and
  dependencies and refuses bad ones in `finish` (WPART-15 D3); the streamer loads and activates
  interiors; `WorldPartition` has the portal graph and its setters.
- The producer half does not. `WorldFile` (`euc_world_cook/src/world_command.rs`) has `world`, `grid`,
  `layers` and `objects`, all `deny_unknown_fields`, so no cooked world can hold an interior.
- `StaticMeshesKind` (`euc_world_render/src/statics.rs`) leaves `supports_interiors` false, so an
  interior with a `static_meshes` payload fails today. Its sets are keyed `(CellId, layer)`, and its
  host hooks take every set of a cell, so an interior's set must not share that key.
- `GridDesc::assign` puts an interior's bounds inside its host's loose bounds. A pivot inside the
  interior is therefore inside the host's `CellFrame`, and the existing compact layout holds it.
- No portal can be seen or moved through the agent tools, and `world_setup` makes no interiors.
- WPART-42 (pushed, not merged) edits `feature.rs`, `proxies.rs`, `hlod.rs` and their goldens. This
  WP needs `statics.rs`, not those. `reviews/wpart16-ruling.md` put 41 before 42; the other order is
  harmless.

## Decisions

D1. **World file.** Two optional lists and one optional object field. A file without them cooks the
bytes it cooks today.

```ron
interiors: [(id: 1, bounds: ((10.0, 0.0, 10.0), (18.0, 3.0, 16.0)))],
portals: [(
    id: 1, from: 1, to: None, kind: Door, starts_open: false, starts_sealed: false,
    door: Some(77), centre: (14.0, 1.1, 10.0), normal: (0.0, 0.0, -1.0), half_extents: (0.5, 1.1),
)],
objects: [(guid: 9, interior: Some(1), mesh: "props/table.gltf", position: (12.0, 0.0, 12.0))],
```

`to`, `door`, `starts_open` and `starts_sealed` may be left out (exterior, none, false, false).

D2. **`cell` becomes optional.** Required without `interior`, refused with it: the cook computes the
host (WPART-15 D1), and a typed host could disagree with it.

D3. **Refusals**, each an error naming the object, interior or portal: `cell` and `interior` both or
neither; `interior` with `layer`; `interior` with `impostor`; an interior not in the file; a pivot
outside its interior's bounds; a guid used twice anywhere in the world. Everything WPART-15 D3 lists
stays `ManifestBuilder::finish`'s, and its message is passed on. Do not write those checks twice.
The guid check runs before cooking. If an existing fixture relies on a repeated guid, stop and say so.

D4. **Payload.** One `static_meshes` payload per interior with meshes: `MSTM` version 1 unchanged, the
host cell in its header, no layer, meshes in guid order, asset id from `static_meshes/interior/<id>`.
It goes in with `add_interior_payload`; its meshes and materials with `add_interior_dependency`. An
interior with no meshes has no payload and is valid.

D5. **HLOD.** Interior objects never become an `HlodSource`, in the cook or its record. A world with
interiors has the same proxies, keys and record as that world without them.

D6. **Drawing.** `StaticMeshesKind::supports_interiors` is true and it implements the four interior
hooks. Interior sets live in their own maps in `State`, keyed by `InteriorId`; the spawn and removal
code is shared, not copied. The frame is `static_cell_frame(host, ..)`. A payload whose header is not
the host is refused, as for a cell. Existing accessors keep their meaning and never return an
interior's set; `StaticCounters` counts both.

D7. **Not culled by portals.** An active interior's meshes are drawn like any other statics. Portal
visibility culling is not this WP and is not implied by it.

D8. **Baked lighting inside interiors is not supported.** Its kind still says no to interiors, so the
cook must not write one there. Filed as WPART-46.

D9. **Report.** One extra line, only when the world has interiors: `"{i} interiors, {p} portals, {n}
interior static meshes"`. Existing counts stay exterior-only, so existing assertions stand.

D10. **Tools.** `world_portals` (`world.read`) and `world_set_portal` (`world.write`, audit-logged).
`world_setup` gains `rooms` (0 to 64, default 0): that many one-door rooms in distinct cells, each
with one static mesh. `world_run_until`'s settled condition also needs `interior_pop_ins_now == 0`.

## Replacement text for WPART-41

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-15, WPART-35 | todo |

**Goal.** A world file can describe rooms and the doors into them; the cook writes them; a client
streams and draws their meshes; an agent can list and move the doors.

**Read first.** Module spec: "Interiors and portals", Agent surface, Human review required.
`reviews/wpart15-ruling.md` D1 to D6. `reviews/p5/wpart41-ruling.md`.
`euc_world_cook/src/{world_command,statics,manifest,agent_surface}.rs`,
`euc_world/src/activate/interiors.rs`, `euc_world_render/src/statics.rs`.

**Change.** Cook: `world_command.rs`, `statics.rs`. Draw: `euc_world_render/src/statics.rs`. Tools:
`agent_surface.rs`, the regenerated `euc_engine_mcp_client/catalogue.json`, `verify/surface_contract.ron`.
Docs: module spec (Implementation status, Agent surface), `docs/agents.md`'s tool table, `progress.md`,
and wherever the world file format is described.

**API.**

```rust
// euc_world_cook
pub struct InteriorStaticMesh { pub interior: InteriorId, pub mesh: StaticMeshObject }
/// Host cells come from `GridDesc::assign`. `StaticMeshObject::cell` must be that host.
pub fn build_interior_static_meshes(
    grid: &GridDesc, world: AssetId, interiors: &[InteriorDesc], objects: &[InteriorStaticMesh],
) -> Result<InteriorStaticBuild, StaticMeshError>;
impl InteriorStaticBuild { pub fn add_to_manifest(&self, builder: &mut ManifestBuilder); }
pub fn interior_static_meshes_asset_id(world: AssetId, interior: InteriorId) -> AssetId;

// euc_world_render
impl WorldStatics {
    pub fn interior_static_cell(&self, interior: InteriorId) -> Option<StaticCellId>;
    pub fn interior_instances(&self, interior: InteriorId) -> Vec<InstanceId>;
}
```

Match the signatures beside them where these differ in detail (argument types, error variants).

Tools: `world_portals { interior?, limit? }` returns, for each portal in id order, `id`, `from`, `to`,
`kind`, `door`, `centre`, `openness`, `sealed`, `host` and `interior_state`, with the total when cut.
`world_set_portal { portal, openness?, sealed? }` needs one of the two, refuses an openness outside
0 to 1 and an openness for an `Opening`, answers `not_found` for an unknown portal, and returns the
portal's row.

**Steps.**
1. Parse and refuse (D1 to D3), with tests on small files.
2. Build the payloads and add interiors and portals to the manifest (D4, D5, D9).
3. Interior sets in `WorldStatics` (D6).
4. The end-to-end test: cook, stream, draw.
5. Tools and `rooms` (D10); regenerate the catalogue; review the surface contract's diff by hand.
6. Docs, then the gate.

**Tests.** Bounds come from the format, not from a run.
- Cook: two cooks of one file are byte-identical; reordering `interiors`, `portals` and `objects`
  changes no byte; a file with no interiors gives the manifest it gave before (compare with one built
  through `ManifestBuilder` directly); one case for each refusal in D3, and one `finish` refusal passed on.
- HLOD: the same exterior with and without rooms has equal proxies, keys and record.
- Placement: each streamed instance is within `CellFrame::max_error_m` of its bit depth, plus 1e-9 m,
  of the file's `f64` position. The test asks the frame for the bound and types no number.
- Life: no interior instance exists before the interior is `Active`; closing the door and leaving takes
  exactly the interior's instances; the host's `InstanceId`s are the same before and after; a host that
  leaves takes both; a layer switched on the host does not touch the interior's set.
- Drawing (lavapipe): a room's meshes as an interior, and the same meshes as base content of the same
  host, give bit-identical HDR frames. Control: with the interior not active the frame differs.
- A payload with another cell's header fails the interior and leaves its host `Active`.
- End to end: a cooked file with two rooms and an interior-to-interior portal streams from disk bytes;
  opening the door makes the far room `Active`; `interior_pop_ins_now` ends at 0.
- Tools: list, filter and limit; set and read back; each refusal; `rooms: 0` leaves `world_setup`'s
  reply unchanged; `rooms: 4` then `world_run_until` settles.

**Settings.** None. The radii are WPART-15's `world.interior_*`.

**Goldens.** None added or re-blessed. If an existing golden moves, this WP has a bug.

**Done when.** `cargo test -p euc_world_cook -p euc_world_render -p euc_world`, the `euc_engine_mcp`
and surface contract tests, and `xtask ci` pass; status `review`.

**Review.**
- Provisional on: WPART-15 (`review`). Its open Person check on the version 2 manifest's interior and
  portal tables applies here too, and this WP is not `done` before it.
- Person check: the world source file's new `interiors`, `portals` and `interior` fields, and `cell`
  becoming optional (module spec, "Human review required": source file format changes).
- Real-GPU run: carried to VER-23.

## Follow-ups

- **WPART-46** (new outline, P5, M; depends on WPART-41, LGT-37): baked lighting inside interiors. The
  baked-lighting payload kind supports interiors, and its receivers are found by interior as well as by
  cell and layer.

## Must not

Edit `euc_world`'s manifest, planner or streamer, the `MSTM` format, or `feature.rs`, `proxies.rs` and
`hlod.rs` beyond a call site; add portal culling; add a setting; write `interior` checks that `finish`
already makes; mark an Open section Decided.
