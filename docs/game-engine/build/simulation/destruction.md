# Destruction build spec (`euc_destruction`)

| | |
|---|---|
| Module spec | [simulation/destruction.md](../../modules/simulation/destruction.md) |
| Crates | `euc_destruction`, `euc_destruction_cook` (feature `tools`); not built |
| Level now | not started |
| Next level | v1 (P5), networked (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. Destruction is first needed at P5. All WPs are outlines. Settings: 7 keys, none live.

## Work packages

### DEST-01 API skeleton and support graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | — | todo |

**Scope.** Stub types; the support graph and connectivity as a pure library. Gate: property tests
against a BFS oracle.

**Spec.** Task slicing steps 1 and 2.

### DEST-02 Fracture processor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-01, PHYS-04 | todo |

**Scope.** Voronoi clipping, interior faces, chunk colliders, deterministic cook. Gate: cook test,
robustness test, goldens.

**Spec.** Task slicing step 3.

### DEST-03 Pattern library

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-02 | todo |

**Scope.** Clustered, slicing, radial glass and masonry patterns with goldens.

**Spec.** Task slicing step 4.

### DEST-04 Dormant and active runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-02, PHYS-13a, GEOM-11 | todo |

**Scope.** `DestructibleComponent`, activation, compound swap, the render sink. Gate: activation
bench; dormant objects cost nothing.

**Spec.** Task slicing step 5.

### DEST-05 Damage and bond breaking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-04 | todo |

**Scope.** Damage intake from gameplay, bond breaking. Gate: unit tests; shooting gallery scene.

**Spec.** Task slicing step 6.

### DEST-06 Stress and progressive collapse

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-05 | todo |

**Scope.** Stress pass and collapse. Gate: collapse golden; perf.

**Spec.** Task slicing step 7.

### DEST-07 Debris manager

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-04 | todo |

**Scope.** Debris pooling with physics debris LOD. Gate: explosion bench; soak.

**Spec.** Task slicing step 8.

### DEST-08 Events and persistence

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-05, WPART-13 | todo |

**Scope.** `GeometryChanged` for navigation, persistence through world partition's dirty state.

**Spec.** Task slicing step 9.

### DEST-09 Destruction log and late join

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | DEST-08, REPL-10 | todo |

**Scope.** `DestructionLog` with replay, compaction and late join; relevance classes. Gate: runtime
determinism and late-join tests.

**From REPL-10.** Replication's join sends replicated entities on `blob` as `SpawnBatch` (kind
9). No generic `blob` catch-up API exists: this WP, or a REPL WP filed with it, adds one as a new
kind on `blob`, under the joiner's budget with the same ack rule
(`reviews/repl10-plan-review.md`, C12).

**Spec.** Task slicing step 11.

### DEST-10 Rewind integration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | DEST-09, PHYS-08 | todo |

**Scope.** `hit_relevant` chunks in server rewind.

**Spec.** Task slicing step 12.

### DEST-11 Vehicle deformation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | DEST-09, VEH-12 | todo |

**Scope.** Vehicle body deformation and its replication. Gate: deformation bench; replication size.

**Spec.** Task slicing step 13.

### DEST-12 v3: persistent destruction across shards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | DEST-11 | todo |

**Scope.** Log handoff between shards, GPU cosmetic debris, learned fracture patterns, optional
runtime fracture.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Cooked fracture is deterministic; runtime fracture is optional and cosmetic until v3.
2. Dormant destructibles cost nothing per tick.
3. Cook budgets (chunks, bonds, relevant chunks per cell) are enforced automatically.
