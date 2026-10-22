# Terrain and foliage build spec (`euc_terrain`)

| | |
|---|---|
| Module spec | [world/terrain-foliage.md](../../modules/world/terrain-foliage.md) |
| Crates | `euc_terrain`, `euc_terrain_cook` (feature `tools`); neither exists yet |
| Level now | not started |
| Next level | v1 (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. Terrain first ships with *Scrub Derby* at P4, on world partition's payload kinds.
All WPs are outlines, to be expanded before P4 starts. Settings: 10 keys, none live.

## Work packages

### TERR-01 API skeleton, tile format and sampling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | todo |

**Scope.** Both crates with stub types; quantised height tiles, the cooked payload writer and reader,
`sample` and `sample_batch`. Gate: edge-agreement property test; random-bytes robustness test on the
reader.

**Spec.** Task slicing steps 1 and 2.

### TERR-02 Terrain cell payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-01, WPART-06 | todo |

**Scope.** The `terrain`, `foliage` and `terrain_hlod` payload kinds on world partition's fake IO.
Gate: the activation budget bench.

**Spec.** Task slicing step 3.

### TERR-03 Physics collider export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-02, PHYS-06 | todo |

**Scope.** Height-field colliders per tile through physics' height-field shape. Gate: the sphere-drop
integration test.

**Spec.** Task slicing step 4.

### TERR-04 CDLOD render feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, REND-06 | todo |

**Scope.** GPU tile pool, quadtree selection and morphing as a renderer feature. Gate: crack-free
golden views and the GPU budget.

**Spec.** Task slicing step 5.

### TERR-05 Material layers and weight maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-04 | todo |

**Scope.** Eight weighted layers shaded directly (no virtual texture yet). Gate: golden views.

**Spec.** Task slicing step 6.

### TERR-06 Virtual texture composer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-05, REND-04 | todo |

**Scope.** Terrain layers and persistent marks composed into the renderer's virtual texture. Gate: VT
budgets and miss ratio in `drive_300`.

**Spec.** Task slicing step 7.

### TERR-07 Splines, roads and junctions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, MATH-04 | todo |

**Scope.** Spline sampling, height conform, paint, mesh extrusion, junction templates and lane
metadata for vehicles' lane graph. Gate: the road conform property test.

**Spec.** Task slicing step 8.

### TERR-08 Persistent foliage

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-02, GEOM-05 | todo |

**Scope.** Cook-time scatter, instance payloads, geometry instancing and geometry-baked impostors.
Gate: `forest_dense` performance.

**Spec.** Task slicing step 9.

### TERR-09 GPU ground cover

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-08 | todo |

**Scope.** Grass and small plants scattered on the GPU with deterministic hashing. Gate: the
cross-vendor determinism test.

**Spec.** Task slicing step 10.

### TERR-10 Interaction field and foliage removal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-09 | todo |

**Scope.** Bending and flattening from players and vehicles; removing foliage instances with a
replicated event.

**Spec.** Task slicing step 11.

### TERR-11 Nav and surface exports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-02, NAV-02 | todo |

**Scope.** Terrain into the navmesh builder's inputs and surface types for audio, VFX and tyres.
Gate: the nav integration test.

**Spec.** Task slicing step 12.

### TERR-12 Editor data model, agent surface and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-05, TERR-07 | todo |

**Scope.** Strokes, undo and re-cook as data (the brushes are world-editor WPs), `terrain.*` tools,
debug views of tiles, LODs and layers.

**Spec.** Task slicing steps 13 and 14.

### TERR-13 v2: mesh shaders, virtual foliage, deformation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | TERR-12 | todo |

**Scope.** Mesh-shader terrain path, GPU-ranked VT requests, cluster-based foliage, snow and mud
deformation with persistent tyre tracks.

**Spec.** Evolution path v2.

### TERR-14 v3: voxel patches and micro-displacement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | TERR-13 | todo |

**Scope.** Sparse voxel or SDF patches for caves and craters, streamed micro-displacement, seasonal
foliage from time and weather.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Terrain sampling is deterministic on CPU and agrees across tile edges.
2. GPU scatter uses deterministic hashing; the same seed gives the same instances on every vendor.
3. Terrain never blocks on IO; it arrives as world partition payloads.
