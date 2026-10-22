# Population build spec (`euc_population`)

| | |
|---|---|
| Module spec | [game-ai/population.md](../../modules/game-ai/population.md) |
| Crates | `euc_population` (L3); not built |
| Level now | not started |
| Next level | v1 traffic (P4), v2 pedestrians (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. All WPs are outlines. Settings: 18 keys, none live.

## Work packages

### POP-01 Profiles, districts and density

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | todo |

**Scope.** Population profiles, districts and the density field, without spawning. Gate: density
unit tests.

**Spec.** Task slicing step 1.

### POP-02 Traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POP-01, NAV-06, VEH-09 | todo |

**Scope.** 150 vehicles with IDM car following, MOBIL lane changes, signals and parking, within 1 ms.

**Spec.** Task slicing step 2.

### POP-03 Virtual store and coarse simulation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01 | todo |

**Scope.** Off-screen agents simulated at 1 Hz and 0.1 Hz. Gate: determinism test.

**Spec.** Task slicing step 3.

### POP-04 Spawning, tiers and hysteresis

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-03 | todo |

**Scope.** Promote and demote between virtual and live tiers without popping. Gate: integration test.

**Spec.** Task slicing step 4.

### POP-05 Agent surface and heatmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-04 | todo |

**Scope.** `population.*` tools and density heatmaps.

**Spec.** Task slicing step 9.

### POP-06 Pedestrians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | POP-04, BEH-14, NAV-09 | todo |

**Scope.** 1,000 pedestrians at P5 caps wired to behaviour LOD. Gate: P5 soak.

**Spec.** Task slicing step 5.

### POP-07 Dispatcher and wanted hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06 | todo |

**Scope.** Police and service dispatch, hooks a game's wanted system calls. Gate: the drill.

**Spec.** Task slicing step 6.

### POP-08 Schedules, persistence and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06, WPART-13 | todo |

**Scope.** Daily schedules, saved state, designer overrides. Gate: save round trip.

**Spec.** Task slicing step 7.

### POP-09 v3 caps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | POP-08 | todo |

**Scope.** 2,000 pedestrians and 800 vehicles with a SoA virtual store, 500k agents per shard, same
CPU budget.

**Spec.** Task slicing step 8.

## Module rules for implementers

1. Population is deterministic from seed and clock.
2. Spawns never pop in view.
3. The CPU budget stays fixed as counts grow.
