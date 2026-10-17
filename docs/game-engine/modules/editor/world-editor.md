# World editor (`mer_editor_world`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | editor |
| Layer | L6 Tooling |
| Crate(s) | `mer_editor_world` (viewports, gizmos, outliner, tools), `mer_editor_world_tools` (terrain, foliage, spline and procgen tool panels; split for build times) |
| Depends on | [editor-shell](editor-shell.md), [world-partition](../world/world-partition.md), [terrain-foliage](../world/terrain-foliage.md), [procedural-generation](../world/procedural-generation.md), [time-weather](../world/time-weather.md), [renderer](../rendering/renderer.md) and other rendering modules, [physics](../simulation/physics.md) (scene queries for placement), [asset-database](../assets/asset-database.md), [ecs](../core/ecs.md) (`EntityGuid`), [reflection](../core/reflection.md), [collaboration](collaboration.md) (`Presence`, `LockRequest`) |
| Used by | Level designers, artists and agents. The `world_editor.*` tools register with [engine-mcp](../ai-tooling/engine-mcp.md) through `AgentSurface` (no crate edge) |
| Phase first needed | P2 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** v1 is built in `mer_editor_world` and the studio's World page. Levels are one file per actor under `cells/` and reload to the same snapshot; the page opens, edits, saves and reverts them, and starts new ones. The GPU viewport draws a level lit, unlit, in wireframe or with colliders, with sun shadows and lamps, and the camera flies, orbits and pans. Picking reads the ID buffer, with a ray through the physics query world when there is no GPU frame; click, Ctrl click and marquee select in step with the outliner. Move, Rotate and Scale gizmos work in f64 with axis, plane and screen handles, local or world axes, grid, angle and scale snapping, surface snap with normal alignment, and numbers typed while dragging; a drag is one undo step and stays exact far from the origin. Placement drags a mesh or prefab in from Content, places by click, or paints with radius, density, spacing, random turn and scale and surface alignment; grid arrays, drop to floor, align and space evenly are there too, each one undo step. The outliner shows folders and children, searches with `name:`, `type:`, `tag:` and `cell:`, hides, locks and isolates, draws only the rows on screen, and splits crowded parents into buckets. Prefabs are made from the selection, placed, edited in place with the rest dimmed, saved with their differences as patches, applied to the prefab or broken. The lighting preview has a time of day scrubber and a night toggle that leave the level alone until Save sun. Duplicate, copy and paste, arrow key nudge, typed transform fields and Delete work. The agent tools `world_editor.find`, `.place`, `.transform`, `.align`, `.capture`, `.measure` and `.validate` are editor commands served by the shell's `EditorSurface`, with contract tests.

**Still to do.** A prefab edited in place uses the level's undo history, not a prefab document of its own, and Apply lists other instances in the open level only. Nested prefabs. The ruler in the studio; agents can measure already. `mer_engine_mcp` does not serve the agent tools yet, since it runs in its own process, and capture returns its PNG as base64 text. View mode and the night preview are session settings, so they are not live until Play. Then v2: the world index, region loading, the minimap, terrain, foliage, splines, procgen, vertex snap, bookmarks, several viewports and orthographic views.

## Purpose and scope

The world editor is where people build the world: the 3D viewports, the gizmos that move things,
the outliner that lists what is in the level, and the tools for placing props, sculpting terrain,
painting foliage, drawing roads and running procedural generators. It must stay fast and
understandable on a 200+ km² world with 50M+ placed instances, where no one (human or agent) can
ever have the whole world loaded.

It plugs into the [editor shell](editor-shell.md): every tool action is an `EditorCommand` in a
`Transaction`, every panel is a `Panel`, and selection is the shell's `Selection`.

**In scope**

- Viewports (perspective, orthographic, multiple per window, PIE-bound), camera navigation, view modes and debug visualisations.
- Gizmos: translate/rotate/scale with local/world/pivot spaces, snapping, surface placement, vertex snapping.
- Tool framework (`EditorTool` trait) with a toolbar and per-tool options panel.
- Placement modes (`PlacementMode`): click-place, drag-paint, scatter brush, align-to-surface, along-spline.
- Outliner for millions of entities: virtualised, hierarchical, filterable, searchable, with folders, layers and lock/hide.
- World-partition-aware editing: region loading (`RegionLoadRequest`), minimap of cells, data-layer toggles, one-file-per-actor storage.
- Terrain sculpt/paint, foliage paint/erase, spline and road tools, prefab/level-instance editing.
- Lighting preview controls (time of day, weather preview), procedural generation controls (run, seed, bake, compare).
- Measurement, annotations/bookmarks, and debug visualisations (collision, nav, streaming, LOD, budgets heatmap).

**Out of scope (owned elsewhere)**

- Shell, inspector, undo, selection model, PIE orchestration: [editor-shell](editor-shell.md).
- Node-graph UI for procgen, materials and others: [graph-tools](graph-tools.md); this module hosts the "run generator in region" controls.
- Terrain data model, scatter rules and road conforming algorithms: [terrain-foliage](../world/terrain-foliage.md); this module provides brushes and UI.
- Cell streaming, HLOD build and level instance runtime: [world-partition](../world/world-partition.md).
- Generators themselves: [procedural-generation](../world/procedural-generation.md).
- Presence and locks of other users: [collaboration](collaboration.md); this module draws them.
- Cinematic sequencer UI: [narrative-cinematics](../gameplay/narrative-cinematics.md) panels using this module's viewports.

## What to build

1. **Viewport panel (`Viewport`)**: a `Panel` that owns a renderer `View`, camera controller and overlay layer; up to 4 viewports per window (quad view), each with its own view mode, camera and visibility filters.
2. **Camera navigation**: fly (RMB + WASD, speed by scroll), orbit/pan/zoom (Alt + mouse), focus on selection (`F`), bookmarks (`Alt+1..9`; `Ctrl 1` to `Ctrl 9` open the studio's pages), "go to coordinates", map-jump via the world minimap; speed auto-scales with distance to surface so crossing 20 km and nudging 1 cm both feel right.
3. **View modes and visualisations**: lit, unlit, wireframe, lighting only, GI debug, collision, navmesh, streaming cells (state colour-coded), HLOD level, LOD/cluster density, material complexity, overdraw, budget heatmaps (draw cost, memory per cell, entity density), data layers.
4. **Gizmos (`Gizmo`)**: translate/rotate/scale with axis, plane and screen-space handles; local/world/parent/custom pivot space; absolute and relative snapping (grid, angle, scale); surface snap with normal alignment; vertex/edge snap; pivot editing; numeric entry while dragging (type `2.5` then `Enter`).
5. **Tool framework (`EditorTool` trait)**: modal tools with activation, input handling, hover preview, per-tool options panel, keyboard shortcut, and cursor feedback; one active tool per viewport set.
6. **Placement modes (`PlacementMode`)**: drag-from-browser, click-place, paint (brush with density, spacing, random rotation/scale, align to normal, slope and height filters), along-spline, grid array, replace-selected-with.
7. **Picking**: GPU ID-buffer picking for exact entity/instance selection at the cursor, marquee and lasso selection through GPU visibility, selection of instances inside HLODs (resolves to source entity), sub-object picking (spline points, terrain vertices).
8. **Outliner (`Outliner`)**: virtualised tree over millions of entities, including unloaded ones (from the cell index), with hierarchy, folders, data layers, type icons, lock/hide/isolate, search with filters (`type:Light layer:Night cell:12_40`), sort, and sync with viewport selection.
9. **Region loading (`RegionLoadRequest`)**: load/unload editing regions by drawing a rectangle on the minimap, by selection bounds, by named region, or by "follow camera" radius; shows memory estimate before loading.
10. **World minimap panel**: top-down map of the whole world with cells, loaded regions, collaborators' locations and locks, bookmarks, problem markers; click to jump.
11. **One-file-per-actor storage**: each placed entity (or level-instance placement) saved as its own file under the cell's folder; merge-friendly, lockable per file, streamed per cell.
12. **Prefab and level-instance editing**: edit-in-place (rest of world dimmed), override tracking, "apply overrides to prefab", "break instance", nested prefabs with override propagation preview.
13. **Terrain tools**: sculpt (raise, lower, smooth, flatten, ramp, erode, noise), paint layers, holes, stamp from heightmap asset, region import/export; brush falloff, strength, size with pressure support.
14. **Foliage tools**: paint/erase foliage types, density brush, select and edit individual instances, convert scatter-rule output to hand-edited instances, "exclude zones".
15. **Spline and road tools**: create/edit splines with tangent handles, road profiles (lanes, sidewalks, kerbs), junction tool, conform-to-terrain preview, attach meshes along splines (fences, power lines), lane graph preview for traffic.
16. **Procedural generation controls**: run a `ProcGraph` in a selected region with seed, preview output as ghost entities, compare seeds side by side, bake to placed content (as one transaction), "regenerate but keep my edits" with locked overrides.
17. **Lighting and environment preview**: time-of-day scrubber, weather preset preview, exposure lock, "preview at night" toggle, light complexity view; changes here are preview-only unless saved to the level.
18. **Measurement and annotation**: ruler (distance, height, slope), area tool, path length along terrain, sticky notes in world (author, text, attached screenshot), bookmarks shared through collaboration.
19. **Snapping and alignment helpers**: align selected to ground, distribute evenly, mirror, randomise transform within ranges, drop-to-floor.
20. **Validation overlays**: show problems in-world (missing collision, floating objects, over-budget cells, navmesh gaps), each clickable into the shell's problems panel.
21. **Agent surface**: world-editing tools (`world_editor.*`) for place, select-by-query, region load, capture viewport, run procgen, measure.

## How it works

### Editing a world you can never fully load

The world is stored as cells (from [world-partition](../world/world-partition.md)); the editor
works on a **loaded editing region** plus a lightweight **world index** of everything else.

```mermaid
flowchart LR
    subgraph Disk[Project on disk / VCS]
        CF[Cell folders<br/>one file per actor]
        IDX[World index<br/>per-cell summaries]
    end
    IDX -->|always loaded, ~100 B per entity| OUT[Outliner + minimap<br/>unloaded rows greyed]
    CF -->|RegionLoadRequest| EW[(EditorWorld<br/>loaded region)]
    EW --> VP[Viewports]
    HL[HLOD of unloaded cells] --> VP
    EW -->|transactions| SAVE[Save: rewrite only touched actor files]
    SAVE --> CF
    SAVE -->|update summaries| IDX
```

- **World index**: per entity `{ entity_guid, name, type icon, cell, bounds, layer, folder, prefab }`
  (~100 bytes). 50M entities is ~5 GB on disk, memory-mapped and paged by the outliner and
  search; only visible rows are touched.
- **Loaded region**: full entities in the `EditorWorld`. Default budget 8 GB of editor-world
  memory; the region dialog shows an estimate (from cell summaries) before loading.
- **Outside the region** the viewport shows HLODs (so the skyline is always visible) and the
  outliner shows rows greyed out; selecting an unloaded row offers "load its cell".
- **Saving** rewrites only the actor files touched by committed transactions; the index is
  updated incrementally. Large bulk edits (procgen bake) write files from jobs, in parallel.

### Viewport frame

```text
Editor frame, per visible viewport
  input routing: active tool > gizmo > camera controller > picking
  tool.update(): hover preview (ghost meshes, brush decal), pending command
  camera: late update from input, exposure, near/far by distance
  extract: EditorWorld -> renderer GPU scene (incremental via change ticks)
  render: main view + overlays (selection outline, gizmo, grid, debug views, presence cursors)
  ID buffer: R32 entity/instance IDs written in the visibility-buffer pass (no extra geometry pass)
  readback: 1 pixel (hover) or marquee rect (selection), async, 1-frame latency
```

- Viewports use the same renderer as the game (D8), so lighting, materials and GI look exactly
  as in PIE. The editor adds an overlay render feature for gizmos, grids, outlines and debug
  shapes (via `DebugDraw`), drawn after tonemapping.
- **Picking** reads the visibility buffer's instance ID channel, so picking costs no extra pass
  and works for virtualised geometry and foliage instances; HLOD pixels map back to source
  entity GUIDs through the HLOD's instance table.
- **Outline** for selection uses a jump-flood algorithm (JFA) on a selection mask for constant-
  width outlines at any distance.

### Gizmos and precision

- Gizmo interaction runs in `f64` (`WorldPos`); the displayed handles are camera-relative `f32`
  (D11). Dragging 30 km from the origin keeps 0.1 mm precision.
- Lengths are metres, the engine's unit, everywhere: the inspector, the ruler, sizes and snapping.
  Meshes show at their authored size, never fitted to a box. `world_editor.units` picks how a
  length is written: by its size (`35 cm`, `1.2 km`) or always in metres.
- Drag math: project the mouse ray onto the constraint axis/plane each frame from the
  **drag-start** state, not incrementally, so rounding errors do not accumulate.
- Snapping is applied in the gizmo's space; surface snap uses `SceneQuery::raycast` against
  physics colliders (or the visibility buffer depth for non-colliding geometry).
- Each drag is one transaction with a merge key; releasing the mouse commits. `Esc` during a
  drag cancels and restores the drag-start state.

### Tools and placement

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Hover: pointer over viewport
    Hover --> Preview: tool computes ghost/brush
    Preview --> Applying: LMB down
    Applying --> Applying: drag (stroke samples)
    Applying --> Commit: LMB up
    Applying --> Cancel: Esc
    Commit --> Idle: Transaction committed (merge key = stroke id)
    Cancel --> Idle: staged ops discarded
```

- **Brush strokes** (terrain, foliage, paint placement) sample along the pointer path with
  spacing = `radius * spacing_ratio`; each sample produces ops into one staged transaction.
- **Terrain edits** write to heightfield tiles from [terrain-foliage](../world/terrain-foliage.md)
  as tile-region patches (compressed delta of affected samples), not reflected field patches, so
  a stroke over 1 km² stays small. GPU compute applies the brush; the CPU copy updates async.
- **Foliage paint** writes instance additions/removals to per-cell foliage files; density is
  checked against `ScatterRule` limits and cell budgets during painting (brush turns red when a
  cell would exceed its budget).
- **Procgen in region**: runs the generator on kernel jobs with `GenContext` (seed, bounds,
  layer); results appear as **ghost entities** in a preview world layered into the viewport;
  "bake" converts them into real entities in one transaction; "keep my edits" marks manually
  changed entities as locked so re-generation skips them.

### Outliner at scale

- Rows come from two sources merged by GUID: loaded entities (live ECS query, change ticks) and
  the world index (unloaded). The tree is built lazily per expanded node.
- Search runs as a job over the index with an inverted index on name tokens, type, layer, cell
  and tags; results stream into the panel. Structured filters use the same syntax as the
  palette (`type:Light layer:Night`).
- Hierarchies with 100k children (e.g. a city block) are grouped into automatic buckets by
  name prefix or by sub-cell so expanding never builds 100k rows at once.

### Level instances and prefabs

- Editing a prefab instance in place opens a prefab document in the shell with its own undo
  stack; the viewport dims non-prefab content. Overrides are stored as reflected patches on the
  instance (consumed by [world-partition](../world/world-partition.md) `LevelInstance`).
- "Apply to prefab" moves the override patches into the prefab asset; a preview lists every
  other instance whose visible result would change, with counts per cell.

### Tool mode layout (terrain example)

When a tool is active, its options and the viewport fill the World page of the
[studio](../../gui/README.md), and the inspector is the detail panel on the right. The sidebar
stays up, and collapses to an icon rail (`Ctrl B`) when the viewport needs the width. The
viewport shows the brush and a heads-up strip so the essentials stay on the world.

```text
+---------------+-------------------------------------------------+----------------+
| [leaf] game   | World      [Sculpt][Smooth][Flatten]     [Play] | Inspector      |
| + New task    | Downtown, tile 4,7 · stroke not saved           |  tile 4,7      |
| ⌕ Search      +--------+----------------------------------------+  Layers        |
| Home          | Tools  |                                        |   Grass  [x]   |
| Tasks       1 | Sculpt |              ( brush )                 |   Sand   [ ]   |
| World         | Paint  |  Viewport                              |                |
| Content       | Size ==|  HUD: size, Ctrl inverts               |                |
| Changes     4 | Str  ==|  Minimap: region, locks                |                |
| ● Claude Code |        |                                        |                |
+---------------+--------+----------------------------------------+----------------+
```

### Usability rules for this module

- **Never lose the user**: focus (`F`) always works; a "where am I" overlay shows coordinates,
  cell, district and layer; double-click on the minimap jumps.
- **Tools explain themselves**: the options panel shows a one-line hint and the active shortcuts;
  the cursor shows the tool icon; invalid actions show why (red brush, tooltip "cell over foliage budget").
- **Same gestures everywhere**: `W/E/R` for translate/rotate/scale, `Shift`+drag to duplicate,
  `Alt` to toggle snapping, `Ctrl+Z` always undoes the last stroke, matching common editor
  conventions (configurable via shell keymap presets).
- **Preview before commit** for anything that affects more than 100 entities or 1 cell
  (procgen bake, apply prefab, bulk replace).

## Public API sketch

```rust
// ---------- Viewports ----------
pub struct Viewport { /* renderer View, camera controller, overlays, filters */ }

pub struct ViewportDesc {
    pub projection: Projection,          // Perspective { fov_y_rad }, Ortho { axis, half_height_m }
    pub view_mode: ViewMode,
    pub show: VisibilityFilter,          // data layers, categories, debug overlays
    pub bound_pie_client: Option<u8>,    // Some(n) when showing a PIE client view
}

pub enum ViewMode {
    Lit, Unlit, Wireframe, LightingOnly, GiDebug, Collision, NavMesh,
    StreamingCells, HlodLevel, ClusterDensity, MaterialComplexity, Overdraw,
    BudgetHeatmap(BudgetMetric),
}

impl Viewport {
    pub fn new(desc: ViewportDesc) -> Viewport;
    pub fn camera(&self) -> &EditorCamera;
    pub fn set_camera(&mut self, cam: EditorCamera);
    pub fn focus(&mut self, bounds: &Aabb, at: WorldPos);
    /// Async GPU pick; result arrives next frame.
    pub fn pick(&mut self, px: [u32; 2]) -> PickTicket;
    pub fn pick_rect(&mut self, rect: [u32; 4]) -> PickTicket;
    pub fn screen_ray(&self, px: [f32; 2]) -> (WorldPos, Vec3);
    pub fn capture(&mut self, size: [u32; 2]) -> CaptureTicket; // PNG for agents and review
}

#[derive(Clone, Copy, Debug, Reflect)]
pub struct EditorCamera { pub position: WorldPos, pub rotation: Quat, pub speed_mps: f32 }

pub enum PickResult { Entity(Entity), Unloaded(EntityGuid, CellId), TerrainPoint(WorldPos), Nothing }

// ---------- Gizmos ----------
pub struct Gizmo { /* mode, space, snapping, drag state */ }

#[derive(Clone, Copy, Debug, Reflect)]
pub enum GizmoMode { Translate, Rotate, Scale, Universal }

#[derive(Clone, Copy, Debug, Reflect)]
pub enum GizmoSpace { World, Local, Parent, Custom(Affine3) }

#[derive(Clone, Copy, Debug, Reflect)]
pub struct Snapping {
    pub grid_m: Option<f64>,
    pub angle_rad: Option<f32>,
    pub scale_step: Option<f32>,
    pub surface: bool,
    pub align_to_normal: bool,
    pub vertex: bool,
}

impl Gizmo {
    pub fn new(mode: GizmoMode, space: GizmoSpace, snapping: Snapping) -> Gizmo;
    /// Returns a transform delta to apply; the caller wraps it in a command.
    pub fn interact(&mut self, vp: &Viewport, input: &ViewportInput, targets: &[WorldTransform]) -> GizmoOutcome;
}

pub enum GizmoOutcome { None, Hover(GizmoHandle), Dragging { delta: TransformDelta }, Released { delta: TransformDelta }, Cancelled }

// ---------- Tools ----------
pub trait EditorTool: Send + 'static {
    const ID: &'static str;                     // "terrain.sculpt", "foliage.paint"
    fn label(&self) -> LocKey;
    fn activate(&mut self, ctx: &mut ToolCtx<'_>) {}
    fn deactivate(&mut self, ctx: &mut ToolCtx<'_>) {}
    /// Called each frame the pointer is over a viewport; draw previews via ctx.overlay().
    fn update(&mut self, input: &ViewportInput, ctx: &mut ToolCtx<'_>) -> ToolResponse;
    fn options(&mut self, ctx: &mut PanelCtx<'_>);  // tool options panel
    fn hint(&self) -> LocKey;
}

pub enum ToolResponse { Ignored, Consumed, Command(Box<dyn DynEditorCommand>), StrokeSample(StrokeSample) }

pub struct ToolCtx<'a> { /* viewport, editor world (read), scene queries, overlay draw, staged tx */ }

impl ToolCtx<'_> {
    pub fn raycast(&self, origin: WorldPos, dir: Vec3, max_m: f32) -> Option<SurfaceHit>;
    pub fn overlay(&mut self) -> &mut DebugDraw;
    pub fn stage(&mut self, op: TxOp);           // into the current stroke's transaction
    pub fn world(&self) -> &World;
}

#[derive(Clone, Debug, Reflect)]
pub enum PlacementMode {
    Click,
    Paint { radius_m: f32, density_per_m2: f32, spacing_ratio: f32, random_yaw: bool,
            scale_range: (f32, f32), align_to_normal: bool, max_slope_rad: f32 },
    AlongSpline { spline: Entity, spacing_m: f32, offset_m: f32 },
    GridArray { count: [u32; 3], step_m: Vec3 },
    ReplaceSelected,
}

// ---------- Outliner ----------
pub struct Outliner { /* index view, filter, expanded set, row cache */ }

pub struct OutlinerFilter {
    pub text: String,
    pub types: Vec<TypeId>,
    pub layers: Vec<DataLayer>,
    pub cells: Option<Vec<CellId>>,
    pub include_unloaded: bool,
}

impl Outliner {
    pub fn set_filter(&mut self, f: OutlinerFilter);
    pub fn visible_rows(&self, range: std::ops::Range<usize>) -> Vec<OutlinerRow>;
    pub fn total_rows(&self) -> usize;
    pub fn reveal(&mut self, guid: EntityGuid);
}

// ---------- Region loading ----------
#[derive(Clone, Debug, Reflect)]
pub struct RegionLoadRequest {
    pub shape: RegionShape,                  // Rect { min, max }, Cells(Vec<CellId>), Radius { center, m }, Named(String)
    pub layers: Vec<DataLayer>,
    pub include_hlod_outside: bool,
    pub follow_camera: bool,
}

pub struct RegionEstimate { pub cells: u32, pub entities: u64, pub memory_bytes: u64, pub load_seconds_est: f32 }

pub trait RegionLoader {
    fn estimate(&self, req: &RegionLoadRequest) -> RegionEstimate;
    fn load(&mut self, req: RegionLoadRequest) -> Result<RegionHandle, WorldEditorError>;
    fn unload(&mut self, region: RegionHandle) -> Result<(), WorldEditorError>; // prompts if unsaved
}

#[derive(thiserror::Error, Debug)]
pub enum WorldEditorError {
    #[error("region exceeds editor memory budget: needs {needed} bytes, budget {budget}")]
    OverBudget { needed: u64, budget: u64 },
    #[error("cell {0:?} is locked by {1}")]
    Locked(CellId, String),
    #[error("entity file {0} failed to load: {1}")]
    ActorFile(String, String),
}
```

`EntityGuid(u64)` is the persistent identity of a placed entity, defined by [ecs](../core/ecs.md)
and persisted by [world-partition](../world/world-partition.md) in cell source files. It is
independent of the runtime `Entity` handle; see Data formats.

## Data formats and schemas

- **Cell folder layout** (source, version controlled):
  `World/<world>/cells/<level>/<x>_<y>/` containing `cell.ron` (cell summary, data layers, HLOD refs)
  and `actors/<entity_guid>.ron` (one file per placed entity: guid, name, parent guid, prefab ref
  + override patches, components by type name). Level instances are one file each with the
  instance transform and override patches.
- **World index** `World/<world>/index.mwi` (derived, regenerated if missing, not hand edited):
  memory-mappable sorted table of `{guid u64, cell CellId, bounds Aabb(f64 centre + f32 extent),
  type u32, layer u16, folder u32, name offset}` plus a string pool and token inverted index.
  Rebuild from cell folders takes ≤ 10 min for 50M entities on 16 cores.
- **Terrain edits**: stored by [terrain-foliage](../world/terrain-foliage.md) per heightfield tile;
  undo uses tile-region delta blobs `{tile, rect, before: zstd(u16 samples), after}`.
- **Foliage instances**: per-cell `foliage/<type>.mfi` binary (positions as cell-relative `f32`,
  packed rotation/scale), owned by terrain-foliage; this module writes through its API.
- **Bookmarks and annotations**: `World/<world>/annotations.ron` (shared) and per-user bookmarks.
- **Viewport settings**: per-user in the shell layout state (camera, view mode, filters).
- **CVars owned**: `world_editor.region_budget_mb` (8192), `world_editor.outliner_bucket_size`
  (1000), `world_editor.pick_readback_frames` (1), `world_editor.camera_speed_scale` (1.0),
  `world_editor.preview_threshold_entities` (100), `world_editor.autoload_radius_m` (0 = off).

## Integration points

| Module | World editor consumes | World editor provides |
|---|---|---|
| [editor-shell](editor-shell.md) | `Panel`, `PanelCtx`, `EditorCommand`, `Transaction`, `Selection`, `InspectorWidget`, `PieSession` | Viewport panels, tool commands, prefab override base values for the inspector |
| [ecs](../core/ecs.md) | `EntityGuid(u64)`, `entity_by_guid` | Picking, selection and actor files keyed by `EntityGuid` |
| [world-partition](../world/world-partition.md) | `WorldPartition`, `CellId`, `CellState`, `DataLayer`, `HlodSet`, `LevelInstance`, `SpatialQuery`, `StreamingSource` | Editor streaming source (camera + region); cell save/invalidate requests; HLOD rebuild triggers |
| [terrain-foliage](../world/terrain-foliage.md) | `Terrain`, `HeightfieldTile`, `TerrainLayer`, `FoliageType`, `ScatterRule`, `SplineRoad` | Brush strokes as tile-region edits; foliage instance edits; road spline edits |
| [procedural-generation](../world/procedural-generation.md) | `ProcGraph`, `GenContext`, `GenOutput`, `CityLayout` | Region-run controls, ghost preview, bake to entities |
| [time-weather](../world/time-weather.md) | `WorldClock`, `WeatherState` | Preview overrides (editor-only) |
| [renderer](../rendering/renderer.md) | `View`, `RenderFeature` (overlay), `GpuScene`, `FrameContext` | Editor overlay render feature, view modes |
| [geometry](../rendering/geometry.md), [lighting-gi](../rendering/lighting-gi.md) | Debug views (cluster density, GI debug) | View-mode selection |
| [physics](../simulation/physics.md) | `SceneQuery` (`raycast`, `overlap`) | — |
| [navigation](../game-ai/navigation.md) | `NavMesh` debug draw, `LaneGraph` | Nav rebuild requests after edits |
| [diagnostics](../core/diagnostics.md) | `DebugDraw`, `Metrics` | Budget heatmaps |
| [asset-database](../assets/asset-database.md) | `AssetQuery`, `AssetRef<T>`, `ValidationRule` | Placement from content browser |
| [collaboration](collaboration.md) | `Presence` (cursors, camera frusta, selections), `LockRequest` | Viewport/minimap/outliner presence rendering; lock requests on cell and actor files |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `world_editor.*` tools |

**Interface requests**

- [renderer](../rendering/renderer.md): expose the visibility buffer instance-ID channel for
  async readback of a pixel or rectangle (`View::request_id_readback(rect) -> ReadbackTicket`),
  and an HLOD instance-table lookup so HLOD pixels resolve to source entity GUIDs.
- [world-partition](../world/world-partition.md): expose per-cell summaries
  (`entity count, memory estimate, bounds`) used by `RegionLoader::estimate`. The identity
  request is settled: ecs defines `EntityGuid(u64)` and world-partition persists it.
- [terrain-foliage](../world/terrain-foliage.md): a brush-edit API that takes a GPU brush stamp
  and returns a tile-region delta (for undo) without full-tile copies.

## Performance budgets

Measured on "PC high" (README §2.1) with the P7 flagship world project (200 km², 50M placed
entities) and an 8 GB loaded region, unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Viewport frame (lit, 1440p, loaded region + HLOD outside) | ≤ 16.6 ms | 33 ms | `ui_test_viewport_fly` p95 |
| Editor overlay pass (gizmo, grid, outline, presence) | ≤ 0.5 ms GPU | 1 ms | GPU timestamp `mer.world_editor.overlay` |
| Gizmo drag response (input to moved pixels) | ≤ 1 frame | 2 frames | latency markers |
| Hover pick latency | ≤ 1 frame | 2 frames | readback ticket timing |
| Marquee select, 100k instances in rect | ≤ 50 ms | 150 ms | `bench_marquee_100k` |
| Outliner first paint after opening (50M index) | ≤ 200 ms | 500 ms | `ui_test_outliner_open` |
| Outliner search, 50M entities, simple token | first results ≤ 100 ms, complete ≤ 1 s | 3 s | `bench_outliner_search` |
| Region load, 1 km² dense city (~250k entities) | ≤ 15 s | 30 s | `ui_test_region_load` |
| Save after editing 1,000 entities | ≤ 1 s | 3 s | `bench_save_touched` |
| Terrain sculpt stroke sample apply (r = 50 m) | ≤ 2 ms GPU | 5 ms | brush timestamp |
| Foliage paint, 10k instances per second of painting | sustained 60 fps | no frame > 33 ms | `ui_test_foliage_paint` |
| Procgen preview, 1 city block (64 lots) | ≤ 3 s | 10 s | `bench_procgen_block_preview` |
| Procgen bake to entities, 50k entities | ≤ 10 s | 30 s | `bench_procgen_bake` |
| World index memory resident in editor | ≤ 1 GB | 2 GB | `world_editor.index.bytes` |
| World index rebuild, 50M entities, 16 cores | ≤ 10 min | 20 min | `xtask world-index --rebuild` |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `transform-gizmo` (egui/bevy-agnostic gizmo crate) | latest stable (verify at implementation time) | 1 | v1 translate/rotate/scale gizmo math and drawing | `f32` math (precision breaks far from origin), limited snapping modes, no surface snap | Wrap; run drag math in `f64` from drag-start state; draw via our overlay feature. Replace in-house in v2 (it is ~2k lines of well-understood math). Why: D11 precision and our snapping rules |
| `egui` widgets (through shell `PanelCtx`) | via editor-shell | 1 | Tool options, outliner rows in v1 | Immediate-mode trees with millions of rows need custom virtualisation | Custom virtualised row source; move to `mer_ui_core` with the shell in v2 |
| `memmap2` | latest stable | 0 | Memory-mapped world index | None significant | Keep |
| `tantivy` | latest stable | 1 | Optional full-text index for outliner search on the world index | Heavyweight for prefix/token search; index build time at 50M docs | Start with our own token inverted index; evaluate `tantivy` only if fuzzy multi-field search is required. Why: we need sub-second incremental updates on save |
| `rstar` | latest stable | 0 | R-tree over entity bounds for marquee/region queries on unloaded index | Rebuild cost on bulk edits | Keep for the index; loaded entities use world-partition `SpatialQuery` |
| Unreal World Partition editor, Houdini Engine viewport tools, Blender (study) | current | Reference | Region loading UX, one-file-per-actor workflows, brush and gizmo conventions | Not code we can use | Match conventions users expect; differ where world scale demands it (index-driven outliner) |

No open-source crate provides world-scale level editing; viewports, picking, tools, outliner and
region loading are in-house from v1 using engine modules.

## Everything needed to be fully operational

- **Engine support**: renderer overlay feature and ID readback; world-partition editor
  streaming source, cell summaries and save API; terrain/foliage edit APIs; procgen region runs.
- **Content**: icon set for entity types and tools; brush shapes (falloff curves, stamp
  textures); default foliage and prop packs for templates; sample worlds per phase (P2 level,
  P4 16 km² region, P5 city block, P7 synthetic 200 km² stress world with 50M entities).
- **Tooling**: `xtask world-index` (rebuild/verify), `xtask world-lint` (orphan files, broken
  prefab refs, entities outside their cell), world stress generator for perf tests.
- **Input devices**: pen-tablet pressure for brushes, 3D mouse support, gamepad fly camera (for
  previewing at game speed).
- **Docs**: workflow guides (blocking out a level, dressing a street, building a road network,
  painting a forest), shortcut cheat sheet per tool, `AGENT.md`.

### Definition of done (v1, P2)

- [ ] Viewport, camera, gizmos, picking, view modes (lit, unlit, wireframe, collision) working on the P2 level.
- [ ] Placement modes Click, Paint and GridArray; drag-from-browser placement.
- [ ] Outliner with hierarchy, search and filters; virtualised for 1M rows.
- [ ] Prefab edit-in-place with overrides.
- [ ] One-file-per-actor save; reload produces an identical `WorldSnapshot` hash.
- [ ] Every tool action is undoable as one step per stroke/drag.
- [ ] `world_editor.*` agent tools registered with contract tests.
- [ ] Designers built the P2 level with these tools only.

v2 (P4) adds: region loading, world index, minimap, terrain/foliage/spline tools, streaming
debug views, procgen preview/bake, all budgets at P4 scale.
v3 (P7) adds: 50M-entity budgets met, budget heatmaps, collaborative presence at 100+ users,
"keep my edits" regeneration, agent-driven dressing at district scale.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Gizmo drag math (each mode/space/snap), camera speed scaling, brush sampling spacing, outliner filter parser | 100% of listed behaviours covered |
| Property | Random gizmo drags far from origin (up to 100 km) then inverse drag: final transform equals start | Error ≤ 0.1 mm, ≤ 1e-5 rad |
| Property | Random edits + save + reload of cells; snapshot equality | Bit-identical snapshot hash |
| Property | World index consistency: after random edit/save sequences, index equals a full rebuild | Zero differences |
| Picking | Golden scenes with known IDs at known pixels (meshes, foliage, HLOD, translucent) | 100% correct picks on the golden set |
| Golden screenshots | Each view mode on the reference scene; gizmo rendering at three distances | Perceptual diff ≤ 1% |
| UI automation | Scripted workflows: block out a room, dress a street with paint placement, sculpt a hill, draw a road, bake a procgen block | All pass; final state hashes match goldens |
| Usability | First-time designers: "place 10 lamps along this street and make them warm" (W2 extended) and "build a small hill with grass" | ≥ 80% within 5 min (v1/v2) |
| Perf | Budgets above, P2/P4/P7 sample worlds | Hard limits block merge |
| Soak | 4-hour scripted editing over a 200 km² stress world with region loads every 10 min | No memory growth > 2% after warm-up; no frame > 100 ms outside region loads |
| Fuzz | Actor file and cell summary parsing, outliner query syntax | 1 CPU-hour per night per target, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: types from this doc as stubs; a `Viewport` panel that shows the renderer's main view. Context: shell `Panel` API, renderer `View`.
2. **Camera controller and view modes**. Gate: camera unit tests; view-mode goldens.
3. **Picking** via ID readback (depends on renderer interface request). Gate: picking golden set.
4. **Gizmos** in `f64`, snapping, surface snap. Gate: far-origin property test; gizmo goldens.
5. **Tool framework and placement modes**. Gate: UI automation "dress a street".
6. **Outliner v1** over live ECS (1M rows). Gate: outliner budgets at 1M.
7. **One-file-per-actor save/load**. Gate: save/reload snapshot property test.
8. **Prefab edit-in-place and overrides**. Gate: override round-trip tests.
9. **World index + region loading + minimap** (P4). Gate: index consistency property test; region load budget.
10. **Terrain, foliage, spline tools** (one task each, after terrain-foliage APIs exist). Gate: per-tool UI automation and brush budgets.
11. **Procgen controls** (preview, compare seeds, bake, keep-my-edits). Gate: bake budget; locked-edit preservation test.
12. **Debug and budget visualisations**. Gate: goldens.
13. **Agent surface**. Gate: contract tests and parity with GUI.

### Context to give agents

- This doc, the shell API (`Panel`, `EditorCommand`, `Transaction`), world-partition cell model,
  math `WorldPos`/`Affine3` docs, and the renderer `View`/`RenderFeature` API.
- For tool tasks: the tool state diagram and usability rules above, plus the neighbouring tools'
  options panels for consistency.

### Invariants to put in every prompt

1. All world edits are `EditorCommand`s; a stroke or drag is exactly one undo step.
2. World-space math in tools and gizmos uses `WorldPos` (`f64`); `f32` only for camera-relative rendering.
3. Never load the whole world; any operation over unloaded content goes through the world index or an explicit `RegionLoadRequest`.
4. Saving writes only touched actor files; file content is deterministic (sorted keys, stable float formatting) so diffs are minimal.
5. Bulk operations over 100 entities or 1 cell preview before commit.
6. Viewports render through the game renderer; editor visuals are overlay features only.

### Known traps for agents

- Incremental gizmo deltas that drift; always compute from drag-start state.
- Building outliner rows for all entities on open; rows must be virtualised and lazy.
- Writing a whole cell file on every edit (merge conflicts, slow saves).
- Non-deterministic serialisation (hash-map order, float printing) producing noisy diffs.
- Using CPU raycasts against render meshes for picking instead of the ID buffer.

### Human review required

- Default shortcuts, tool behaviour changes, and on-disk actor/cell file format changes.
- Any change that rewrites existing source files in bulk (format migrations).

## Agent surface

Registered under `world_editor.` with [`mer_engine_mcp`](../ai-tooling/engine-mcp.md). Reads need
`world.read`. Mutating tools need `editor.drive` and produce staged transactions when an agent
calls them. `world_editor.capture` and `world_editor.procgen.preview` also need `capture`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `world_editor.region.estimate` | `RegionLoadRequest` | `RegionEstimate` | None |
| `world_editor.region.load` / `.unload` | `RegionLoadRequest` / `{region}` | `{region, cells_loaded}` | Loads/unloads editing region |
| `world_editor.find` | `{query: outliner filter syntax, limit, include_unloaded}` | `[{guid, entity?, name, type, cell, bounds}]` | None |
| `world_editor.place` | `{asset, transforms: [WorldTransform] , mode?: PlacementMode, parent?}` | `{entities}` | Spawns entities (one transaction) |
| `world_editor.transform` | `{targets, delta or absolute, space, snapping?}` | `{tx_id}` | Moves entities |
| `world_editor.align` | `{targets, op: "drop_to_floor" or "distribute" or "align_normal"}` | `{tx_id}` | Edits transforms |
| `world_editor.terrain.brush` | `{tool, center, radius_m, strength, path?: [WorldPos]}` | `{tx_id, tiles}` | Edits terrain |
| `world_editor.foliage.paint` | `{foliage_type, region, density, erase?}` | `{tx_id, added, removed}` | Edits foliage |
| `world_editor.spline.create` | `{points, profile?, conform: bool}` | `{entity}` | Creates spline/road |
| `world_editor.procgen.preview` | `{graph, region, seed}` | `{preview_id, entity_count, capture}` | Creates ghost preview |
| `world_editor.procgen.bake` | `{preview_id, keep_locked: bool}` | `{tx_id, entities}` | Bakes preview |
| `world_editor.capture` | `{camera or bookmark, view_mode, size}` | PNG | None |
| `world_editor.measure` | `{from, to, mode: "distance" or "path_on_terrain"}` | `{metres}` | None |
| `world_editor.validate` | `{region}` | `[{problem, target, fix?}]` | None |

Invariants exposed (`world_editor.invariants`): the six invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Viewports, camera, gizmos, picking, placement, outliner over live ECS, prefabs, actor files | P4 world (16 km²) no longer fits in memory; terrain and roads needed |
| v2 | P4–P5 | World index, region loading, minimap, terrain/foliage/spline tools, procgen controls, debug views | 50M-entity world and 100+ concurrent editors in P7 production |
| v3 | P6–P7 | Budget heatmaps, district-scale agent dressing with review, "keep my edits" regeneration, VR/large-display review mode, cloud-streamed viewports | — (10-year target) |

10-year notes: designers will mostly direct ("make this street feel run-down at night") and
adjust; the world editor's value is fast preview, precise correction and clear boundaries
(regions, locks) for agents working in parallel.

## Risks and open questions

- **Index drift.** The world index can disagree with files after external edits (VCS merges).
  Mitigation: index stores per-cell content hashes; mismatched cells re-index on open; nightly
  full verify.
- **Editor memory on dense cities.** 1 km² of dense city may exceed 8 GB with full components.
  Mitigation: region estimate before load; lightweight "proxy" entities (transform + mesh only)
  for read-only context around the edit region.
- **One-file-per-actor file counts** (50M files) stress file systems and VCS. Mitigation: pack
  small actors into per-cell bundles with stable per-actor sections when count per cell exceeds
  a threshold; coordinate with [collaboration](collaboration.md) VCS backends. Open question for
  the integration pass.
- **Brush tools and collaboration**: two users sculpting the same tile. Mitigation: tile-level
  soft locks from collaboration; last-writer-wins only inside a lock.
- **Open question**: should procgen ghost previews live in a separate preview `World` or in the
  `EditorWorld` with an editor-only tag? Current lean: separate preview world (no risk of saving
  ghosts).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| WORLDED-D1 | Region-based editing with an always-loaded world index | Flagship worlds cannot fit in memory; outliner and search still cover everything | Load whole world (impossible); per-level files only (no seamless world) |
| WORLDED-D2 | One file per placed entity under cell folders | Merge-friendly, lockable, small diffs, parallel saves | Monolithic level files (conflicts, slow saves) |
| WORLDED-D3 | Picking from the visibility-buffer ID channel | Exact, free with virtualised geometry and foliage | CPU raycasts on render meshes (slow, inaccurate) |
| WORLDED-D4 | Gizmo math in `f64` from drag-start state | Precision anywhere in a 100 km world; no drift | Incremental `f32` deltas |
| WORLDED-D5 | Terrain undo via tile-region deltas, not reflected patches | Compact for large strokes | Reflect patches per sample (huge) |
| WORLDED-D6 | Preview-before-commit for bulk operations | Users and reviewers see impact before it lands | Commit then undo (wasteful, error-prone) |
| WORLDED-D7 | Viewports use the game renderer with an overlay feature | What you see is what you play (D8) | Separate editor renderer |
