# Vehicles build spec (`euc_vehicles`)

| | |
|---|---|
| Module spec | [simulation/vehicles.md](../../modules/simulation/vehicles.md) |
| Crates | `euc_vehicles` (L3); not built |
| Level now | not started |
| Next level | v1 (P4, P5), networked at session scale (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. Vehicles arrive with *Scrub Derby* at P4. All WPs are outlines, to be expanded
before P4. Settings: 14 keys, none live.

## Work packages

### VEH-01 API skeleton and `VehicleDesc`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | todo |

**Scope.** The crate with stub types and the `VehicleDesc` schema with RON examples. Gate: schema
export test.

**Spec.** Task slicing step 1.

### VEH-02 Spawner and ECS plumbing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-01, PHYS-11 | todo |

**Scope.** Components, `VehicleSet`, chassis body creation. Gate: spawn and despawn tests.

**Spec.** Task slicing step 2.

### VEH-03 Wheel contacts and suspension

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-02 | todo |

**Scope.** Wheel casts on query snapshots, suspension forces. Gate: parked-on-slope and bump tests.

**Spec.** Task slicing step 3.

### VEH-04 Tyre models

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-03 | todo |

**Scope.** `TyreModel` with `BrushTyre`, then `MagicFormulaTyre` and baked `LookupTyre`. Gate: curve
unit and property tests.

**Spec.** Task slicing step 4.

### VEH-05 Drivetrain and gearbox

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-04 | todo |

**Scope.** Implicit drivetrain solve, gearbox, differentials. Gate: torque balance, airborne-wheel
stability.

**Spec.** Task slicing step 5.

### VEH-06 Assists and aero

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-05 | todo |

**Scope.** ABS, traction control, stability assist, downforce and drag. Gate: braking and skid-pad
plausibility.

**Spec.** Task slicing step 6.

### VEH-07 Telemetry and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VEH-05 | todo |

**Scope.** Slip, load, RPM and impact events for audio and VFX. Gate: consumer smoke test.

**Spec.** Task slicing step 7.

### VEH-08 Net state and pure step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-05, NETC-03 | todo |

**Scope.** A pure `step_vehicle` and compact net state for prediction (8-client soak at 30 Hz). Gate:
re-simulation and round-trip drift tests.

**Spec.** Task slicing step 8.

### VEH-09 Fidelity LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-08 | todo |

**Scope.** Full, reduced and kinematic fidelity with promotion and demotion. Gate: continuity test;
150 active vehicles in budget.

**Spec.** Task slicing step 9.

### VEH-10 Two-wheelers and mounts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-06, ANIM-09 | todo |

**Scope.** Dirt bike balance and lean, a ridden animal mount as a vehicle, rider animation hooks.

**Spec.** Task slicing step 14.

### VEH-11 AI interface and tuning panel data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-09 | todo |

**Scope.** `capabilities` and `predict_path` for AI drivers (within 1 m over 2 s), `vehicles.*` tools
including `run_manoeuvre`; the panel itself is a world-editor WP.

**Spec.** Task slicing steps 12 and 13.

### VEH-12 Damage states

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-07 | todo |

**Scope.** Damage states that change handling and visuals; destruction coupling comes later (DEST-11).

**Spec.** Task slicing step 11.

### VEH-13 Boats and 400 vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | VEH-09, ENV-02 | todo |

**Scope.** Boats on `WaterQuery` (floats at the waterline ±2 cm), the tier A list, pursuit inputs,
400 active vehicles.

**Spec.** Task slicing step 10; Evolution path v1 (P5).

### VEH-14 Session-scale networking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | VEH-13 | todo |

**Scope.** Rider and passenger prediction at 150 participants (60 Hz, 128 Hz under 48), off-road
articulation, tyre temperature and wear, slipstream.

**Spec.** Evolution path v2.

### VEH-15 v3: aircraft and 800 vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | VEH-14 | todo |

**Scope.** Fixed-wing aircraft, 800 active vehicles, learned residual models, trailers, shard handoff.

**Spec.** Evolution path v3.

## Module rules for implementers

1. `step_vehicle` is pure and deterministic; prediction depends on it.
2. Vehicle content (which cars, which animals) is game content; the engine ships neutral examples.
3. Humans approve handling feel; agents tune to plausibility targets.
