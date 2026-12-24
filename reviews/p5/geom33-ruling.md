# GEOM-33 The sea does not cull what lies under it: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). Read on `024771043`. Nothing was built or run.

**Ruling: ready once ENV-38 is in the branch. Size S, not M. One session, one commit.** The change is one new insertion point,
`PostGeometry`, and one word in `culling.rs`. The rest is tests and docs.

## Findings

- The pyramid kept for the next frame (`geometry.hzb`) is built at `PostOpaque` from `gbuffer.depth`. The sea writes that depth at
  `Lighting`, and so will ENV-38's `env.water`. Every other writer of the main depth runs at `VisibilityBuffer`, `MaterialClassify` or
  `MaterialResolve`. The debug scene and geometry debug passes bind it as a target later, but the scene ones do not write depth.
- So the depth without water already exists, whole, between the last `MaterialResolve` pass and the first `Lighting` pass.
  The pyramid is only built two points too late.
- Pass setups run at compile time, in order of insertion point, then view, then build order. A pass that looks `gbuffer.depth` up in
  its setup gets the version its point sees, whatever order the features built in.
- This corrects the outline: a pass could look up `env.ocean_depth` in its setup even where culling builds first. That route loses
  for the other reasons below.
- `geometry.hzb.previous` has three readers: the instance cull, the meshlet cull and the impostor cull. All three are fixed by what the
  pyramid holds. `geometry.hzb_early`, which the second pass uses, already runs before any water.

## Routes

| Route | Why it loses |
|---|---|
| **A new point between `MaterialResolve` and `Lighting`** | **Chosen.** No copy, pipeline, binding, name or feature order changes |
| Read the sea's copy, `env.ocean_depth`, by name | It is `R32Float` and the pyramid's shader binds a depth texture, so it needs a second pipeline and layout. It exists only where water draws, and ENV-39's low tier leaves it cleared outside the lakes, which would stop occlusion there. Every later water pass would have to remember to publish it |
| Build at `MaterialResolve` | `materials.gbuffer` draws depth there, and the material feature builds after culling because culling creates `vis.ids`. The pyramid would lose those occluders, so dry frames would change |
| Build at `Lighting`, ordered before the environment | `UseKind` has no "read before it is modified": a `Read` builds after every `Modify`. A new kind would also reorder features in frames with no water |
| Give the three culls a second pass | It helps only with the setting on, needs new lists for impostors and meshlets, and redraws the whole bed late in every frame |
| Stop the sea writing depth | Fog, sky, clouds and particles would see the bed again |

## Approvals (delegated)

- **`InsertionPoint::PostGeometry`: approved.** It is the only API change. A crate that matches the enum without a wildcard stops
  compiling, with an obvious fix. Nothing in the engine does so except `name`. Say it in the pull request.
- **Culling conservativeness** (geometry spec, Human review required): approved in advance if the gates below hold. The
  pyramid only loses depth that hid drawable things. Confirmed or refused in `reviews/p5/env08-signoffs.md`.
- **Accepted cost.** What lies under murky water is now drawn although little of it shows. A pyramid cannot know how clear water is.

## Edits when the text below is pasted

- The geometry build spec: this section replaces GEOM-33's. ENV-39 needs no condition about the depth copy.
- Nothing in ENV-38 changes. Its pass is at `Lighting`, which is all this needs. ENV-08's rivers are covered for the same reason.

## Uncertain, for the implementer to report

- No test today draws the sea under `visbuffer`. If that fails for a reason of its own, stop and report it. Do not fix it here.
- The absolute counts below were worked out by hand from the shaders. The comparison with the dry scene is the gate that decides. If a
  dry count differs from the number given, the arithmetic here is wrong: use the dry count and say so.

## Replacement text

### GEOM-33 The sea does not cull what lies under it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | GEOM-03, GEOM-23, ENV-07, ENV-38 | todo |

**Goal.** Nothing under a sea or a lake disappears because of the water over it: meshes, impostors and meshlets, with
`geo.two_pass_occlusion` on or off, under `deferred` and `visbuffer`, natively and in a browser. A frame with no water is the same bits.

**Read first.** `reviews/p5/geom33-ruling.md`; `euc_geometry/src/culling.rs` (the header, `HzbBuild`, the end of `build`);
`euc_renderer/src/graph.rs` (`InsertionPoint`, `compile_parts`); `euc_env_render/src/ocean_gpu.rs` (`build`) and ENV-38's pass;
GEOM-24 and GEOM-25 for the switch and the band.

**Change.** `euc_renderer/src/graph.rs`: the variant, `ALL`, `name` and unit tests. `euc_geometry/src/culling.rs`: the point of
`geometry.hzb`, the header and `HZB`'s comment. New `euc_env_render/tests/under_water.rs`. `euc_env_render/Cargo.toml` and `Cargo.lock`:
dev-dependencies on `euc_geometry_build` and `euc_geometry_format`, to bake an impostor. `tests/ocean.rs`: one comment, which says the
bed stays culled with the setting off. Docs as below. No source file of `euc_env_render` changes.

**API.** `InsertionPoint::PostGeometry`, named `post_geometry`, between `MaterialResolve` and `Lighting`. "The opaque scene's
G-buffer is whole, late draws and materials included, and no water is drawn over it. Passes here only read the G-buffer."

**Steps.** 1. The variant. 2. The tests, run before step 3 and seen to fail. 3. `hzb_build.add(graph, "geometry.hzb",
InsertionPoint::PostGeometry)`. 4. Docs.

**Tests.** In `graph.rs`: `insertion_points_are_in_frame_order` also asserts the new point's neighbours and name.
`post_geometry_reads_the_depth_before_water`: one writer of a depth at `MaterialResolve`, one reader at `PostGeometry` and one modifier
at `Lighting`, declared in all 6 orders, compile with validation on and run in that order, and the reader holds the first writer's version.

In `under_water.rs`, a view of 256 by 256 pixels and 1 radian looks straight down from 6 m above a calm surface at 0. All objects are
centred at 6 m down, wholly inside the view and clear of each other: a 1 m box at (3, -3); a 1 m slab with a baked impostor at (1.5, 3) that
switches at 2 m, so it is past the 8 m band; another at (4, 3) that switches at 9 m, so it is about 4 m into the band; a 1 m
meshlet sphere at (-3, 3); and a group of 256 impostors, 16 by 16 at 0.3 m, each 0.2 m wide, centred on (-3, -3).
The *dry* run is a fresh renderer with the same scene, settings and frames, and no water.
- `what_lies_under_water_is_drawn`: a sea and a 40 m square lake, each with the setting on and off, under both pipelines, 8 frames a run.
  In every frame `CullStats`, `ImpostorCullStats` and, where the meshlet cull runs, `MeshletStats` equal the dry run's, and
  `gbuffer.albedo` and `gbuffer.ids` are the dry run's bytes. Natively, in every frame: 4 tested, 3 visible, 2 handed to impostors, 0
  occlusion culled, 0 late; and 256 placements tested, 256 drawn, 0 occlusion culled. The dry frame covers at least 1,000 pixels of the
  group (about 3,900 by hand). Where a device cannot switch instances or run `visbuffer`, only equality with the dry run is asked.
  Before step 3 it must fail from frame 2, with 256 placements occlusion culled; record that run.
- `an_eye_that_moves_agrees_with_the_dry_scene`: the same equality over 8 frames, once moving 0.1 m a frame sideways and once sinking
  0.5 m a frame from 2 m above the surface to 1.5 m below it.
- `an_orthographic_lake_hides_nothing`: the same equality in an orthographic view 13 m high. The sea does not draw there.
- `the_seabed_still_hides`: a slab 4 by 0.5 by 4 m at 3 m down over a 0.5 m box at 6 m down, setting on and off. Frame 1 draws both. Frames
  2 to 8 draw 1, occlusion cull 1 and have 0 late.
- `the_pyramid_is_built_before_the_water`: with the environment added before culling and after it, the passes that ran have
  `renderer.gbuffer_late`, `geometry.hzb`, `env.ocean_copy` and `env.ocean` in that order, setting on; without the first, setting off.

No water, same bits: every existing test and golden of `euc_renderer`, `euc_geometry`, `euc_materials`, `euc_terrain_render`,
`euc_env_render` and `euc_client` passes unedited. Once, by hand, the shared scene's G-buffer and `scene.hdr` over 4 frames, both pipelines,
setting on and off, are byte-equal between the parent commit and this one. Say so in **Built**.

**Goldens.** None new, none re-blessed. **Settings.** None.

**Docs.** `geometry.md`: Culling, `PostOpaque` becomes `PostGeometry`, and why. `renderer.md`: both lists of insertion points.
`environment.md`, Limits, `docs/guide/water.md`, "What to avoid", and ENV-07's open bullet: the culling limit goes. `progress.md`.

**Done when.** The tests above pass with `EUC_REQUIRE_GPU=1`, and `under_water` again with `EUC_RHI_WEB_PROFILE=1`, with an empty validation
log; the client checks for wasm32; `check-deps`, `check-plan` and `xtask ci` pass. `web-storage --update` adds no pair for this WP. Status `review`.

**Review.** Person checks: the insertion point, met in advance by the ruling; culling conservativeness, by the sign-off pass; a real GPU
(VER-23); the time of drawing a deep bed (VER-20).

**Must not.** Reorder features or add a `UseKind`; add a copy, pipeline, binding, setting, layer edge or crate; turn occlusion off
under water; move `geometry.hzb_early`; rename or weaken `the_bed_is_not_culled_by_the_sea_over_it`, which the web storage targets name; write
the G-buffer at `PostGeometry`.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Culling); [renderer.md](../../modules/rendering/renderer.md) (Render feature API).
