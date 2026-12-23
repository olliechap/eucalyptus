# Vehicles build spec (`euc_vehicles`)

| | |
|---|---|
| Module spec | [simulation/vehicles.md](../../modules/simulation/vehicles.md) |
| Crates | `euc_vehicles` (L3) |
| Level now | API skeleton and `VehicleDesc` schema (VEH-01, done); nothing simulates |
| Next level | v1 (P4, P5), networked at session scale (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_vehicles` holds the `VehicleDesc` schema (RON and cooked forms, validation, the checked-in
schema export and four neutral example descriptions), `VehicleInput`, `Fidelity`, the `TyreModel`
trait and `VehicleError` (VEH-01, done). Nothing simulates: it has no physics dependency yet.
VEH-02 onward are outlines, to be expanded as they start. Since 2026-12-23
(`reviews/physics-vehicles-recut-ruling.md`, 2) they run on the physics backend there is and no
longer wait for the in-house solver. That ruling's conditions hold for every package below: nothing
here mentions the backend or works around it, gates before PHYS-11 are analytic or plausibility
ranges, and feel goldens recorded before PHYS-11 are marked provisional. Settings: 14 keys, none live.

## Work packages

### VEH-01 API skeleton and `VehicleDesc`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | done |

**Goal.** The crate `euc_vehicles` exists as a shared L3 crate with the `VehicleDesc` schema: a
description loads from RON or its cooked `euc_reflect` binary, is refused with the name of the
wrong field when it could not be simulated, and its schema is exported as one JSON document that
is checked in. The types gameplay and tools need before any simulation exists (`VehicleInput`,
`Fidelity`, the `TyreModel` seam, `VehicleError`) are declared.

**Read first.** Module spec: What to build item 1, Public API sketch, Data formats and schemas,
invariants 6 and 7, Task slicing step 1. `euc_reflect` (`Reflect`, `TypeInfo`, `to_binary`,
`from_ron`), `euc_weather/src/climate.rs` for a reflected RON asset, `euc_asset_db::AssetId`.

**Change.** New crate `engine/crates/simulation/euc_vehicles`: `src/lib.rs` (`Fidelity`,
re-exports), `src/desc.rs`, `src/input.rs`, `src/tyre.rs`, `src/error.rs`, `src/schema.rs`,
`src/examples.rs`, `descs/*.vehicle.ron`, `schema/vehicles.schema.json`, `tests/desc.rs`; its
workspace member and dependency rows in `engine/Cargo.toml`; its L3 row in `engine/layers.ron`;
`verify/baselines/reference/euc_vehicles.json` from `budgets-sync --write`. Dependencies:
`euc_ecs`, `euc_reflect`, `euc_asset_db`, `serde`, `serde_json`, `thiserror`.

**API.**

```rust
// ---------- desc.rs: all Clone + Debug + PartialEq + Serialize + Deserialize + Reflect ----------
pub const MAX_AXLES: usize = 8;        pub const MAX_WHEELS: usize = 16;
pub const MAX_SEATS: usize = 32;       pub const MAX_BUOYANCY_POINTS: usize = 64;
pub const MAX_WING_SURFACES: usize = 16; pub const MAX_DAMAGE_COMPONENTS: usize = 32;
pub const MAX_CURVE_POINTS: usize = 64;

pub enum VehicleClass { Car, Truck, Motorbike, Bicycle, Boat, Helicopter, FixedWing, Mount }
impl VehicleClass { pub const ALL: [Self; 8]; pub const fn is_wheeled(self) -> bool;
    pub const fn is_two_wheeler(self) -> bool; }
pub struct CurvePoint { pub x: f32, pub y: f32 }
pub fn sample_curve(points: &[CurvePoint], x: f32) -> f32;

pub struct VehicleDesc { pub name: String, pub class: VehicleClass, pub chassis: ChassisDesc,
    pub axles: Vec<AxleDesc>, pub engine: Option<EngineDesc>, pub gearbox: Option<GearboxDesc>,
    pub differentials: Vec<DiffDesc>, pub aero: AeroDesc, pub hull: Option<HullDesc>,
    pub rotor: Option<RotorDesc>, pub wings: Vec<WingSurfaceDesc>, pub assists: AssistDesc,
    pub damage: DamageDesc, pub seats: Vec<SeatDesc>, pub lod: LodDesc }
impl VehicleDesc {
    pub fn from_ron(text: &str) -> Result<Self, VehicleError>;      // parses and validates
    pub fn to_ron(&self) -> Result<String, VehicleError>;
    pub fn from_binary(bytes: &[u8]) -> Result<Self, VehicleError>; // reads and validates
    pub fn to_binary(&self) -> Vec<u8>;
    pub fn wheel_count(&self) -> usize;
    pub fn validate(&self) -> Result<(), VehicleError>;
}
pub struct ChassisDesc { mass_kg, inertia: [f32; 3], com_offset: [f32; 3],
    collider: Option<AssetId>, half_extents_m: [f32; 3] }
pub struct AxleDesc { position: [f32; 3], half_track_m, wheel: WheelDesc, max_steer_rad,
    drive_share, brake_torque_nm, handbrake: bool, anti_roll_n_per_m }   // wheel_count()
pub struct WheelDesc { radius_m, width_m, mass_kg, inertia, suspension: SuspensionDesc,
    tyre: TyreParams }
pub struct SuspensionDesc { rest_length_m, travel_m, spring_n_per_m, progression, bump_damping,
    rebound_damping, bump_stop_n_per_m }
pub struct TyreParams { longitudinal_stiffness, cornering_stiffness, peak_mu, load_sensitivity,
    nominal_load_n, relaxation_length_m, rolling_resistance }
pub struct EngineDesc { torque_curve: Vec<CurvePoint>, idle_rpm, redline_rpm, inertia,
    engine_brake_nm, electric: bool }
pub struct GearboxDesc { ratios: Vec<f32>, reverse_ratio, final_drive, shift_time_s,
    automatic: bool, upshift_rpm, downshift_rpm }
pub enum DiffKind { Open, Locked, LimitedSlip }
pub enum DiffLocation { Axle(u8), Centre }
pub struct DiffDesc { location: DiffLocation, kind: DiffKind, preload_nm, lock_ratio }
pub struct AeroDesc { drag_coefficient, frontal_area_m2, lift_by_speed: Vec<CurvePoint>,
    centre_of_pressure: [f32; 3] }
pub struct BuoyancyPoint { position: [f32; 3], volume_m3 }
pub struct HullDesc { buoyancy_points: Vec<BuoyancyPoint>, linear_drag, quadratic_drag,
    planing_speed_mps, planing_lift, max_thrust_n, propeller_position: [f32; 3], max_rudder_rad }
pub struct RotorDesc { position: [f32; 3], radius_m, max_thrust_n, cyclic_torque_nm,
    tail_torque_nm, ground_effect_height_m, nominal_rpm }
pub enum ControlAxis { None, Pitch, Roll, Yaw }
pub struct WingSurfaceDesc { position: [f32; 3], normal: [f32; 3], area_m2,
    lift_curve: Vec<CurvePoint>, drag_curve: Vec<CurvePoint>, control: ControlAxis,
    control_authority_rad }
pub struct AssistDesc { abs, tcs, esc, steering, countersteer: bool, target_slip_ratio, balance }
pub enum DamagePart { Engine, Wheel(u8), Tyre(u8), Steering, Rotor, Hull, FuelTank }
pub struct DamageComponentDesc { name: String, part: DamagePart, max_health, impulse_threshold,
    damage_per_impulse, function_at_zero }
pub struct DamageDesc { components: Vec<DamageComponentDesc>, can_burn: bool, explode_after_s }
pub enum SeatRole { Driver, Passenger }
pub struct SeatDesc { name: String, role: SeatRole, position: [f32; 3], exit_position: [f32; 3],
    camera_offset: [f32; 3] }
pub struct LodDesc { full_distance_m: Option<f32>, reduced_distance_m: Option<f32>, hysteresis_m }

// ---------- input.rs ----------
pub enum GearRequest { None, Up, Down, Set(i32) }
pub struct AssistMask { pub abs: bool, pub tcs: bool, pub esc: bool, pub steering: bool,
    pub countersteer: bool }                       // ALL, NONE
pub struct VehicleInput { pub throttle: f32, pub brake: f32, pub steer: f32, pub handbrake: bool,
    pub clutch: f32, pub gear_request: GearRequest, pub collective: f32, pub pitch: f32,
    pub roll: f32, pub yaw: f32, pub assists_override: Option<AssistMask> }
impl Component for VehicleInput {}
impl VehicleInput { pub fn sanitised(self) -> Self; }

// ---------- lib.rs, tyre.rs, error.rs, schema.rs, examples.rs ----------
pub enum Fidelity { Full, Reduced, Kinematic }
pub struct TyreContext { pub load_n: f32, pub slip_ratio: f32, pub slip_angle: f32,
    pub surface_grip: f32, pub camber: f32, pub speed_mps: f32 }
pub struct TyreForces { pub fx: f32, pub fy: f32, pub mz: f32 }
pub trait TyreModel: Send + Sync + 'static {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces;
    fn name(&self) -> &'static str;
}
pub enum VehicleError { InvalidDesc(String), NetStateMismatch }
pub const SCHEMA_FORMAT: u32 = 1;  pub const SCHEMA_TYPES: usize = 30;
pub fn register_types(registry: &mut euc_reflect::TypeRegistry);
pub fn schema_json() -> serde_json::Value;
pub mod examples { pub const CAR_RON, MOTORBIKE_RON, GRAVITY_CART_RON, BOAT_RON: &str;
    pub const ALL: [(&str, &str); 4];
    pub fn car(), motorbike(), gravity_cart(), boat() -> Result<VehicleDesc, VehicleError>; }
```

**Steps.**
1. The crate: shared side, ships, the shared-crate lints, no physics dependency (nothing here
   needs a body or a query; VEH-02 adds it).
2. The description types, each `Serialize + Deserialize + Reflect` with `#[serde(default)]` so a
   RON file names only what differs from the documented default, and a `#[reflect(path =
   "euc_vehicles::<Name>")]` pin so a type's path survives a move between modules. Units are in
   field names and `hint(unit)`; positions are chassis-frame metres, +X right, +Y up, +Z forward.
3. `validate`: first a walk of the reflected value that refuses any NaN or infinity by path, so
   a field added later is covered without a new check; then ranges, class requirements (wheeled
   classes need an axle, two-wheelers exactly two single wheels, a boat a hull, a helicopter a
   rotor, a fixed-wing a wing), drive shares that add up to 1 or are all 0, rising curve `x`
   values, indices in range and the `MAX_*` caps. `from_ron` and `from_binary` validate.
4. `schema_json`: every reflected type of the crate by path, with fields (name, type as written,
   doc, unit, range) or variants. `schema/vehicles.schema.json` is that document, checked in.
5. Four neutral examples under `descs/`, embedded by `examples`.
6. `budgets-sync --write` for the spec's `bench_*` rows now that the module is started.

**Tests.** `tests/desc.rs`: `schema_export_matches_checked_in_file` (the gate; `EUC_BLESS=1`
rewrites the file), `schema_export_is_stable_and_complete`, `schema_has_no_dangling_types` (every
type a field names is registered and pinned to the crate root), `examples_parse_and_validate`,
`examples_round_trip_through_ron_and_binary`, `cooked_bytes_are_refused_when_damaged_or_invalid`,
`default_desc_is_refused_until_named`, `non_finite_numbers_are_refused_by_path`,
`validate_names_the_field_it_refuses` (one case per rule), `each_class_accepts_its_minimum`,
`validate_never_passes_a_non_finite_number` (property: 4,000 seeded rounds replace one to three
numbers of an example with NaN, infinities, extremes or random bits; the result validates with
every number finite or is refused with a message, never a panic),
`curves_sample_linearly_and_hold_their_ends`, `input_defaults_to_nothing_and_sanitises`,
`input_is_a_component_and_fidelity_orders_by_cost`, `tyre_model_is_object_safe`.

**Settings.** None change; no `vehicles.*` key is read yet, so none becomes live.

**Done when.** `cargo test -p euc_vehicles`, `cargo run -p xtask -- check-server`,
`cargo run -p xtask -- budgets-sync --check` and `cargo run -p xtask -- ci` pass.

**Review.** No function with a `todo!()` or `unimplemented!()` body. The crate links no physics,
rendering or async crate. Every `f32` a description holds is covered by the finite walk. The
examples name no game's content.

**Built (review).** As above. Differences from the module
spec's sketch and choices made here:
- **Only what can be complete now is declared.** The sketch's `Vehicle` component (it holds a
  physics `BodyHandle`), `spawn_vehicle`, `VehiclesPlugin` and `VehicleError::NoChassis` come with
  VEH-02; `SurfaceGripTable` (keyed by physics' `SurfaceType`) with VEH-03;
  `VehicleTelemetry` and `VehicleEvent` with VEH-07; `VehicleSimState`, `VehicleNetState`,
  `step_vehicle` and the pack functions with VEH-08 (the net state's layout is a wire format a
  person approves); `VehicleCapabilities`, `capabilities` and `predict_path` with VEH-11;
  `KinematicPath` with VEH-09. A stub function that panics, or a wire struct nothing fills, would
  be an API nobody can call or review, so the skeleton has none.
- **`Vec`, not `SmallVec`.** The workspace has no `smallvec`, and a description is a shared asset
  read at spawn, never built on the tick. The per-tick types that the sketch gives `SmallVec`
  (telemetry, net state) are not in this WP; their WPs choose fixed arrays sized by `MAX_WHEELS`.
- **Plain arrays and curve points, not `Vec3` and `Spline`.** `euc_math` types are neither
  `Reflect` nor `Serialize`; `[f32; 3]` and `Vec<CurvePoint>` are, and RON writes them plainly.
  `sample_curve` is the linear reading; the cook's 64-entry tables (VEH-04, VEH-05) bake from it.
- **An axle is a pair or a single wheel** (`half_track_m` 0), with one `WheelDesc` for both
  sides, which is what every listed class needs; `brake_torque_nm` per axle replaces the sketch's
  brake share. Shared tyre and engine sub-assets by `AssetRef` are not built: there is no
  `AssetRef` type yet, and the cook can inline them later without a format change.
- **`chassis.collider` is `Option<AssetId>` with a box fallback** (`half_extents_m`), so the
  examples need no cooked shape.
- **`GearRequest::Set(i32)`**, not `i8`: reflection has no `i8`. The net state narrows it.
- **The schema is the crate's own JSON document**, not `TypeInfo::json_schema`, which describes
  one flat struct and no enums. Type paths are pinned to `euc_vehicles::<Name>`.
- **Caps**: 8 axles (16 wheels), 32 seats, 64 buoyancy points, 16 wing surfaces, 32 damage
  components (one bit each in `damage_bits`), 64 curve points, 32 forward gears.
- The description has no version field: `euc_reflect` migrations (REFL-05) own versioning.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): baseline rows match the module spec budget table, met
  (`reviews/done-sweep/batch5-ruling-b.md` B6).
- Carried to VEH-06 (delegated review, Decision Maker, 2026-11-20): read the example descriptions' numbers before a game copies them; they are
  plausible, not tuned, and nothing has driven them (handling feel is a person's call, module
  rule 3).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B6, with the architect's sign-off (delegated) for the `"euc_vehicles": 3` row in `engine/layers.ron` and the qa-lead's (delegated) for `verify/baselines/reference/euc_vehicles.json`, and the handling-feel Person check carried to VEH-06; record `reviews/done-sweep/VEH-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VEH-02 Spawner and ECS plumbing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-01 | todo |

**Scope.** Components, `VehicleSet`, chassis body creation. Gate: spawn and despawn tests.

**Spec.** Task slicing step 2.

### VEH-03 Wheel contacts and suspension

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-02 | todo |

**Scope.** Wheel casts on query snapshots, suspension forces. Gate: parked-on-slope and bump tests,
and an 80 m/s chassis against a 10 cm pole (if it tunnels, file it against physics).

**Spec.** Task slicing step 3.

### VEH-04 Tyre models

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-01 | todo |

**Scope.** `TyreModel` with `BrushTyre`, then `MagicFormulaTyre` and baked `LookupTyre`. Gate: curve
unit and property tests.

**Spec.** Task slicing step 4.

### VEH-05 Drivetrain and gearbox

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-03, VEH-04 | todo |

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

Still open:
- Person check: VEH-01: read the example descriptions' numbers before a game copies them; they are plausible, not tuned, and nothing has driven them (handling feel is a person's call, module rule 3).

### VEH-07 Telemetry and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VEH-05 | todo |

**Scope.** Slip, load, RPM and impact events for audio and VFX. Gate: consumer smoke test.

**Spec.** Task slicing step 7.

### VEH-08 Net state and pure step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-05, NETC-03, PHYS-06e | todo |

**Scope.** A pure `step_vehicle` and compact net state for prediction (8-client soak at 30 Hz). Gate:
re-simulation and round-trip drift tests. Report the step's own cost apart from the physics share.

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

**Scope.** Boats on `WaterQuery` (floats at the waterline ±2 cm), the launch vehicle list, pursuit inputs,
400 active vehicles.

**Spec.** Task slicing step 10; Evolution path v1 (P5).

### VEH-14 Session-scale networking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | VEH-13, PHYS-11 | todo |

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
