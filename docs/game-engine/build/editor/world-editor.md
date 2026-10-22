# World editor build spec (`euc_editor_world`)

| | |
|---|---|
| Module spec | [editor/world-editor.md](../../modules/editor/world-editor.md) |
| Crates | `euc_editor_world`; `euc_editor_world_tools` is specified, not built |
| Level now | v1 |
| Next level | prefab documents (M1), slice tools (P3a), v2 for the streaming world (P4), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- One file per actor under `cells/`, GPU viewport with view modes, ID-buffer picking, `f64` gizmos with
  snapping, placement and painting, the outliner, prefabs with patches, lighting preview, the
  `world_editor.*` agent tools.
- **Missing:** a prefab document with its own undo, nested prefabs, the ruler in the studio, session
  settings for view mode and night preview (wait for Play), and all of v2. Settings: 16 keys, 8 live.

## Work packages

### WED-01 Prefab documents and nesting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | todo |

**Goal.** Editing a prefab in place uses the prefab's own document and undo history, Apply lists
instances across the project, and prefabs can nest.

**Tests.** Override round-trip tests with nesting; undo isolation test.

**Done when.** `cargo test -p euc_editor_world`; `cargo run -p xtask -- ci`.

**Review.** Overrides survive a prefab change that does not touch them.

### WED-02 Ruler and view session settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | todo |

**Goal.** The ruler in the studio (agents already measure), and view mode and night preview kept as
session settings.

**Tests.** UI test for the ruler.

**Done when.** `cargo test -p euc_editor_world`; `cargo run -p xtask -- ci`.

**Review.** Session settings never write to the level.

### WED-03 Gameplay placement and AI views for the slice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NAV-04, BEH-06 | todo |

**Goal.** Placement of spawn points, cover, nav links and mission triggers, and overlays for the
navmesh, cover and bot paths.

**Tests.** Goldens of the overlays; placement round trip.

**Done when.** `cargo test -p euc_editor_world`; `cargo run -p xtask -- ci`.

**Review.** Overlays read engine data; no copies.

### WED-04 World index, regions and minimap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-14 | todo |

**Scope.** The world index, region loading, the minimap. Gate: index consistency property test;
region load budget.

**Spec.** Task slicing step 9.

### WED-05 Terrain tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-12 | todo |

**Scope.** Sculpt, smooth, flatten, layer paint brushes in `euc_editor_world_tools`.

**Spec.** Task slicing step 10.

### WED-06 Foliage and spline tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-08, TERR-07 | todo |

**Scope.** Foliage paint and erase, road and spline editing with junctions.

**Spec.** Task slicing step 10.

### WED-07 Procgen controls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-12 | todo |

**Scope.** Preview, compare seeds, bake, keep-my-edits. Gate: bake budget; locked-edit preservation.

**Spec.** Task slicing step 11.

### WED-08 Views, snapping and the vehicle panel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-11 | todo |

**Scope.** Vertex snap, bookmarks, several viewports, orthographic views, the vehicle tuning panel.

**Spec.** Evolution path v2.

### WED-09 v3: budget heatmaps and district dressing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | WED-07 | todo |

**Scope.** Budget heatmaps, district-scale agent dressing with review, regeneration that keeps edits,
remote viewports.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Every edit is a command and one undo step per gesture.
2. Positions stay `f64` through gizmos and saves.
3. Agent edits are staged for a person.
