# Vehicles build spec (`euc_vehicles`)

| | |
|---|---|
| Module spec | [simulation/vehicles.md](../../modules/simulation/vehicles.md) |
| Crates | `euc_vehicles` (L3) |
| Level now | `VehicleDesc` schema (VEH-01, done); spawner and chassis bodies (VEH-02, done); tyre models (VEH-04, done); wheel contacts, suspension and tyre forces (VEH-03, done); drivetrain and gearbox (VEH-05, done); assists and air (VEH-06, done); telemetry and impact events (VEH-07, done); damage states (VEH-12, done); wheels on dynamic bodies (VEH-16, done); networked vehicles (VEH-17, done); predicted paths, capabilities and agent tools (VEH-11, done); two-wheelers (VEH-10, done); assists on kinematic ground (VEH-20, done); parked vehicles that sleep (VEH-18, done); wheels in the air that run down (VEH-22, done) |
| Next level | v1 (P4, P5), networked at session scale (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_vehicles` holds the `VehicleDesc` schema (RON and cooked forms, validation, the checked-in
schema export and four neutral example descriptions), `VehicleInput`, `Fidelity`, the `TyreModel`
trait and `VehicleError` (VEH-01, done), and the `Vehicle` component, the model registry, the
spawner and `VehiclesPlugin`, which gives each vehicle its chassis body (VEH-02, done), and the
three tyre models (VEH-04, done), and the wheel step: contacts, suspension, anti-roll bars and tyre
forces, with a standstill hold (VEH-03, done), and the drivetrain: wheel spin, engine, clutch,
gearbox and differentials (VEH-05, done), the driver assists, drag and lift (VEH-06, done), and
telemetry with impact events (VEH-07, done), a net state (VEH-08, done), fidelity by distance (VEH-09,
done), damage that changes how it drives (VEH-12, done; kerbs and landings, VEH-19, done), wheels on bodies that move (VEH-16, done),
vehicles that players drive over the network (VEH-17, done; in `euc_gameplay_net`), predicted paths,
capabilities and the `vehicles_*` tools (VEH-11, done), two-wheelers with a rider who leans and
balances them (VEH-10, done), and parked vehicles that sleep (VEH-18, done). A
vehicle drives, brakes, steers and parks, and tells audio and effects about it. The review of VEH-02 to
VEH-04 (`reviews/vehicles-cloth-ruling.md`) is carried out. The rest are outlines, to be expanded as they
start. Since 2026-12-23
(`reviews/physics-vehicles-recut-ruling.md`, 2) they run on the physics backend there is and no
longer wait for the in-house solver. That ruling's conditions hold for every package below: nothing
here mentions the backend or works around it, gates before PHYS-11 are analytic or plausibility
ranges, and feel goldens recorded before PHYS-11 are marked provisional. Settings: 17 keys,
`vehicles.tyre_model`, `vehicles.substeps`, the six `vehicles.assists_default.*`, the five of fidelity (VEH-09) and
`vehicles.impact_damage_scale` (VEH-12) live.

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
   field names and `hint(unit)`; positions are chassis-frame metres, +X right, +Y up, +Z forward
   (−Z forward since VEH-02: +Z forward with +X right was not the engine's right-handed frame).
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
  `step_vehicle` and the pack functions with VEH-08 (which dropped `VehicleSimState`: `Wheels` is it); `VehicleCapabilities`, `capabilities` and `predict_path` with VEH-11;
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
- Ruled (`reviews/vehicles-cloth-ruling.md`, 1): the chassis frame has −Z forward since VEH-02, and
  this package stays `done`. A description has no version, so one written before loads silently with
  front and back swapped: negate its Z values.
- Carried to VEH-06 (delegated review, Decision Maker, 2026-11-20): read the example descriptions' numbers before a game copies them; they are
  plausible, not tuned, and nothing has driven them (handling feel is a person's call, module
  rule 3).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B6, with the architect's sign-off (delegated) for the `"euc_vehicles": 3` row in `engine/layers.ron` and the qa-lead's (delegated) for `verify/baselines/reference/euc_vehicles.json`, and the handling-feel Person check carried to VEH-06; record `reviews/done-sweep/VEH-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VEH-02 Spawner and ECS plumbing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-01 | done |

**Goal.** A vehicle is an entity: a `Vehicle` component and a `WorldTransform` are enough, and the
plugin gives it the one chassis body its model describes (VEH-D1), keeps the body in step with the
model and the fidelity, and takes it away with the entity. The systems that will push the body have
their place in the tick.

**Read first.** Module spec: Body model, Tick pipeline, Public API sketch, invariants 4 to 7, Task
slicing step 2. `euc_physics` (`PhysicsPlugin`, `RigidBody`, `Collider`, `MassProps::Explicit`,
`Ccd::Swept`, `PhysicsWorld::body_of`), `euc_ecs` (`QueryState`, `SystemSet`, `SpawnCommands`).
`reviews/physics-vehicles-recut-ruling.md`, 2.

**Change.** `euc_vehicles`: new `src/model.rs`, `src/spawn.rs`, `src/plugin.rs`, `tests/spawn.rs`;
`src/error.rs`, `src/schema.rs` and the checked-in schema (`Vehicle`); the chassis frame (step 1)
in `src/desc.rs` and `descs/*.vehicle.ron`. Dependencies: `euc_physics` (L2, down from L3) and
`euc_math`. No physics API changes.

**API.**

```rust
pub struct Vehicle { pub model: AssetId, pub fidelity: Fidelity }        // Component, Reflect
pub struct VehicleModel { /* Arc<VehicleDesc>, RigidBody, Arc<Collider> */ }
impl VehicleModel {
    pub fn new(desc: VehicleDesc) -> Result<Self, VehicleError>;          // the chassis box
    pub fn with_collider(desc: VehicleDesc, collider: Collider) -> Result<Self, VehicleError>;
    pub fn desc(&self) -> &Arc<VehicleDesc>;  pub fn rigid_body(&self) -> &RigidBody;
    pub fn collider(&self) -> &Collider;
}
pub struct VehicleModels { /* by AssetId */ }                             // Resource
impl VehicleModels { insert, remove, get, iter, len, is_empty }
pub struct VehicleSpawn { pub model: AssetId, pub position: WorldPos, pub rotation: Quat,
    pub velocity: Velocity, pub fidelity: Fidelity }                      // VehicleSpawn::at
pub fn spawn_vehicle(world: &mut World, spawn: &VehicleSpawn) -> Result<Entity, VehicleError>;
pub fn spawn_vehicle_with(commands: &mut SpawnCommands, models: &VehicleModels,
    spawn: &VehicleSpawn) -> Result<Entity, VehicleError>;
pub fn chassis_body(world: &World, vehicle: Entity) -> Result<BodyHandle, VehicleError>;
pub struct VehiclesPlugin;  impl VehiclesPlugin { pub fn install(&self, world: &mut World)
    -> Result<(), VehicleError>; }
pub struct VehicleSet;      impl VehicleSet { PREPARE, SIMULATE: SystemSet }
pub const CHASSIS: &str = "vehicles.chassis";  pub const SIMULATE: &str = "vehicles.simulate";
// VehicleError gains UnknownModel(AssetId), InvalidSpawn(String), NoChassis(Entity), NoPhysics.
```

**Steps.**
1. The chassis frame is the engine's: +X right, +Y up, −Z forward (math module, invariant 1). VEH-01
   wrote +Z forward with +X right, which is left-handed: a vehicle asked to steer right would have
   turned left on screen. The examples' and the default hull's Z values change sign; nothing else
   read them.
2. `VehicleModel`: a validated description, the `RigidBody` it means (explicit mass, centre of mass
   and inertia, `Ccd::Swept`, no damping of its own) and its collider, worked out once.
3. `vehicles.chassis`, before `physics.pose_colliders`: a vehicle whose `RigidBody` is not its
   model's, or whose `Collider` has another shape, gets the model's; a Kinematic one loses both. What
   a game set on the collider (tag, layer, material) stays through both: only the shape, with its
   offset and triangle materials, is the model's. So a vehicle from a snapshot or an editor is completed, a reloaded model reaches its vehicles, and
   a fidelity change makes or removes the body.
4. `vehicles.simulate`, between `physics.sync_in` and `physics.step`: a body made this tick starts
   at the vehicle's `Velocity`. VEH-03 adds the wheel forces here.
5. `spawn_vehicle` and `spawn_vehicle_with` check the spawn before anything is made.

**Tests.** `tests/spawn.rs`: `a_spawned_vehicle_gets_one_chassis_body_from_its_model`,
`despawning_a_vehicle_destroys_its_body` (and 50 spawn and despawn rounds leave nothing),
`a_bad_spawn_is_refused_and_leaves_nothing`, `models_refuse_what_cannot_be_simulated`,
`a_bare_vehicle_component_is_completed`, `fidelity_decides_whether_there_is_a_body`,
`reloading_a_model_keeps_its_vehicles_moving`, `a_games_collider_settings_are_kept`,
`a_games_collider_settings_outlive_the_shape_and_the_body` (a reloaded shape, a time as Kinematic, a
snapshot taken then),
`a_system_can_spawn_with_commands`, `the_plugin_needs_physics_and_runs_around_its_sync` (order, and
no ambiguity in the tick), `a_vehicle_survives_a_world_snapshot`. `tests/desc.rs`:
`examples_face_the_engines_forward`.

**Settings.** None change.

**Done when.** `cargo test -p euc_vehicles`, `xtask check-deps`, `check-server`, `check-plan` and
`cargo run -p xtask -- ci` pass.

**Review.** One body per vehicle and no jointed wheels. No body number that is not the
description's. Nothing names the physics backend.

**Built (review).** As above. Differences from the module spec's sketch:
- **The chassis handle is not kept in `Vehicle`.** Physics already records which body an entity has
  and changes the handle when mass or fidelity changes; a copy would go stale on a restore.
  `chassis_body` asks physics and reports `NoChassis`.
- **`Vehicle.model` is an `AssetId` into `VehicleModels`**: there is no `AssetRef` type. The
  per-instance `tuning` patch is not built; it comes with the first code that tunes one vehicle
  (VEH-12).
- **`spawn_vehicle` takes a `VehicleSpawn` and returns a `Result`**, with a start velocity, and has
  a form for the world and one for a system's commands.
- `VehicleTelemetry` is not attached: VEH-07 adds it. `VehicleNetState` is no component (VEH-08): the
  mirror that carries it is VEH-17's.
- In a networked client the world is stepped by prediction, not by `physics.step`
  (`StepMode::External`); running `vehicles.simulate` inside that loop is VEH-17's.
- **A Kinematic vehicle keeps the collider it had as a component of its own**, private to the crate
  and in snapshots, so that the game's settings come back with the body (the review's finding 3). A
  reloaded model's new material or layer therefore does not reach vehicles that already have a
  collider; only its shape does.

The chassis frame was accepted (`reviews/vehicles-cloth-ruling.md`, 1; recorded under VEH-01).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### VEH-03 Wheel contacts and suspension

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-02, VEH-04 | done |

**Goal.** A vehicle stands on its wheels. Every tick each wheel finds the ground under it, its
suspension carries the chassis, and its tyre holds it: it rolls downhill, brakes, steers, rides over
bumps and kerbs, and parks on a slope without creeping.

**Read first.** Module spec: Tick pipeline, Tyre model (step 2, standstill), Data formats
(`SurfaceGripTable`), invariants 1 to 7, VEH-D1, VEH-D6, Task slicing step 3. `euc_physics`
(`SceneQuery::{sweep, raycast, body_move}`, `PhysicsWorld::{body_pose, body_velocity,
apply_impulse}`, `SimJobs`, `MaterialTable`). VEH-04's tyre models.
`reviews/physics-vehicles-recut-ruling.md`, 2.

**Change.** `euc_vehicles`: new `src/wheels.rs`, `src/surface.rs`, `tests/wheels.rs` and
`tests/wheels_alloc.rs`; `src/plugin.rs` (`vehicles.simulate`, `VehicleSettings`), `src/model.rs`
(a Magic Formula table per axle), `src/tyre_models.rs` (its slip measure shared inside the crate),
`src/error.rs`, `src/schema.rs` and the checked-in schema (`SurfaceGrip`). No new crate dependency
and no physics API change.

**API.**

```rust
pub struct WheelState { pub deflection_m: [f32; 2], pub compression_m: f32, pub load_n: f32,
    pub force_n: [f32; 2], pub slip: [f32; 2], pub grounded: bool, pub surface: SurfaceType,
    pub point: [f32; 3], pub normal: [f32; 3] }
pub struct Wheels { /* up to 16 WheelState, the last pose */ }           // Component
impl Wheels { pub fn states(&self) -> &[WheelState]; pub fn grounded(&self) -> usize; }
pub struct ChassisKinematics { position, rotation, linear, angular, body: Option<BodyHandle> }
// Named WheelStepContext and step_wheels until VEH-08.
pub struct VehicleStepContext<'a> { query: &'a SceneQuery, filter: QueryFilter,
    materials: &'a MaterialTable, surfaces: &'a SurfaceGripTable, tyres: TyreModelKind,
    wetness: f32, dt: f32 }
pub struct ChassisForces { .. }  impl ChassisForces { pub fn impulses(&self) -> &[(Vec3, WorldPos)]; }
pub fn step_vehicle(ctx: &VehicleStepContext, model: &VehicleModel, fidelity: Fidelity,
    input: &VehicleInput, chassis: &ChassisKinematics, wheels: &mut Wheels) -> ChassisForces;
pub struct SurfaceGrip { surface: u32, grip, wet_grip_scale, rolling_resistance: f32 }  // Reflect
pub struct SurfaceGripTable { .. }                                       // Resource; new, from_ron, get
pub struct VehicleSettings { pub tyre_model: TyreModelKind, pub wetness: f32 }          // Resource
impl VehicleSettings { pub fn apply_settings(&mut self, values: &Resolved); }
pub const SETTING_KEYS: [&str; 1];       // VehicleError gains InvalidSurfaces(String)
```

**Steps.**
1. Contact, on the last published snapshot: Full sweeps a ball of the wheel's radius down the
   suspension and puts the hub where a disc would stand; a touch further to the side than the tyre is
   wide, or on something too steep to stand on, is decided by a ray down the middle. Reduced casts
   that ray alone.
2. Suspension: spring with progression, bump stop, bump and rebound damping, anti-roll bar. A damper
   can stop a wheel inside a tick but never throw it back, and no stiffness moves the chassis further
   than the tick can follow.
3. Tyre: the patch bends along and across before it slides (`deflection_m`), and the bend over the
   relaxation length is the slip its model is asked about. Rolling, it settles to the slip; standing,
   it is a spring with damping, which holds a parked vehicle. The bend follows how far the patch
   really went since the last step, from the last pose. It never bends past where it slides, and a
   wheel that just touched down starts unbent.
4. Brakes, the handbrake and rolling resistance are the most a wheel can be held with. Wheels have no
   spin of their own until VEH-05.
5. `vehicles.simulate` copies each vehicle's inputs out, steps them on `SimJobs` in chunks of 16, and
   applies one impulse per wheel in entity order.

**Tests.** `tests/wheels.rs`, on a stepped world: `a_parked_car_stands_on_its_springs`,
`a_parked_car_does_not_creep_on_a_slope` (the gate: under 1 cm in a minute on 20 degrees at four
headings, on slopes 20 m and 200 m across; the handbrake alone on 10; the cart on 15), `a_released_car_rolls_down_a_slope`,
`brakes_stop_a_car_within_what_its_tyres_hold` (and it then stands still),
`light_braking_is_the_brakes_torque`, `a_bump_is_ridden_over` (the gate: 10 cm at 5, 20 and 42 m/s),
`a_kerb_does_not_trip_a_wheel`, `a_car_at_80_mps_does_not_pass_through_a_pole` (the ruling's gate:
10 cm pole, three offsets by five distances; at most 2 cm of the pole inside the chassis' own box, and
at every offset the pole stops the car or throws it aside), `steering_right_turns_right` (against the turn's
geometry), `an_anti_roll_bar_reduces_lean`, `surfaces_change_the_grip`,
`grip_tables_refuse_what_cannot_be_used`, `scraping_a_wall_does_not_lift_the_car`,
`a_parked_car_rides_a_moving_platform`, `a_restored_vehicle_repeats_its_ticks`,
`the_worker_count_does_not_change_the_ticks` (0, 1 and 4 workers, 60 cars),
`a_step_gives_numbers_and_takes_energy` (property: 10,000 seeded motions, each carried over 4 or 12
ticks with the wheels it left, so that they roll, slide and drag; no tyre gives back more than it took,
its wheel's spin counted),
`no_vehicle_gains_energy_on_level_ground` (24 seeded throws),
`a_step_refuses_motion_that_is_not_a_number`, `the_wheels_come_and_go_with_the_body`,
`the_live_settings_are_the_ones_read`. `tests/cornering.rs`:
`a_rolling_wheel_corners_as_its_tyre_says` (steady force along the wheel and across it, each within 1 %
of the load of what the tyre model gives; free, braked at 10, 25 and 40 % and locked; ten speeds from 1 to
40 m/s, six slip angles from 0.5 to 12 degrees to either side, both tyre models, Full and Reduced). `tests/wheels_alloc.rs`: 200 warm steps allocate nothing.
`cost_of_a_step` is ignored and only prints.

**Settings.** `vehicles.tyre_model` becomes live (`VehicleSettings::apply_settings`). Wetness is not
a setting: gameplay writes it (VEH-D6).

**Done when.** `cargo test -p euc_vehicles`, `xtask check-settings`, `check-deps`, `check-server`,
`check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** `step_vehicle` (then `step_wheels`) reads nothing but its arguments. Nothing names or works around the physics
backend. No coefficient a designer would tune is in code: the constants in `wheels.rs` say where the
step's own approximations hold.

**Built (review).** As above. Measured on the
example car at 60 Hz, all again after the review's findings and with VEH-05's spinning wheels:

| What | Measured | Against |
|---|---|---|
| Side force of a rolling wheel, 9,520 wheels | within 0.17 % of the load at Full, 0.21 % at Reduced, over a seam every 5 m | the tyre model; 1 % allowed |
| Load of a parked car | 13,243.56 N | 13,243.50 N of weight |
| Creep in a minute, 20 degrees | at most 0.80 mm, on 20 m and on 200 m | 10 mm |
| Rolling down 10 degrees | 1.5427 m/s² | 1.5429 by hand |
| A quarter brake | 3.3780 m/s² | 3.3765 by hand |
| Full brake from 100 km/h, brush | 40.1 m, 0.98 g | peak friction 1.0 |
| The same, Magic Formula, wheels locked | 56.7 m, 0.69 g | past its peak |
| 10 cm bump at 150 km/h | rises 0.45 m, 13 degrees off level, settles | stays upright |
| 80 m/s into a 10 cm pole, 15 runs | at most 5 mm of the pole inside the chassis' box | 20 mm |
| One step under power, release, shared cloud machine | Full 8.5 µs, Reduced 2.0 µs | 15 µs for a whole vehicle |
| The same with PHYS-55's queries, the brush only, median of 8 or 12 paired runs on a busier machine: before → now | slabs: Full 11.9 → 7.2 µs, Reduced 2.2 → 2.3 µs; height field: 65.8 → 13.8, 2.4 → 2.6; mesh: 64.6 → 14.4, 3.3 → 3.1 | 15 and 3 µs |
| Now with the Magic Formula too, median of 9 runs on that busy machine (load 6 on 4 cores) | slabs: Full 5.0 with the brush and 7.2 µs with the Magic Formula, Reduced 2.3 and 2.5; height field: 10.5 and **16.4**, 2.6 and **3.6**; mesh: 11.1 and 13.5, **3.1** and **3.3** | 15 and 3 µs; in bold, over |

**On terrain the step misses its hard limits here.** The Magic Formula is over at Full on a height field
and at Reduced on both, and Reduced on a mesh is over 3 µs with the brush as well. Slabs are within them.
The reference machine decides (VER-20); a hard limit missed there means culling triangles in the exact
sweep first (`reviews/exact-sweeps-midphase-ruling.md`, A, ruling 4). VEH-06 measures on terrain too.

**Wheels take a dynamic body for fixed ground.** On one they feel none of its velocity, and they put
no impulse on it: a car on a moving truck's bed is dragged as if the bed stood still, and a plank under
a wheel carries no weight. Static and kinematic ground is right. VEH-16 built the rest (the review's
finding 2).

**The review's finding 1.** Until VEH-05 a rolling wheel's bend was held to full slide as if the wheel
were locked, and then let go only along the wheel, so it cornered up to 4 times too hard:
`a_rolling_wheel_corners_as_its_tyre_says` fails on `ee23c6cf1` in 3,062 of the cases, by up to 65 % of
the load. VEH-05's spin removed the cause. The test found a smaller fault still there: the damping that
holds a parked car also acted on a wheel rolling steadily below 2 m/s, for up to 8 % of the load at
1 m/s. It now acts on how fast the patch bends, which is 0 for one that rolls steadily.

Test conditions, and why:
- The slopes are boxes of 20 m and, since PHYS-55, 200 m across, with the same creep on both. The
  cornering test crosses a seam between slabs every 5 m.
- The cornering test leaves out 80 of its 9,600 wheels, whose brake asks for within 5 % of the most the tyre holds
  at that angle: they take seconds to settle, and a newton decides whether they lock.
- A Reduced car need not feel the bump at 150 km/h: it moves 0.7 m between rays.
- A braked car may rock up to 0.1 m after it stops (measured: 0.08 m), as its nose comes up; then it is
  still.
- The bump may throw a car up to 0.6 m and 21 degrees: it must land, stay upright and settle.
- A thrown car may regain 0.5 % of its energy and 150 J: four bent tyres hold about that and give it
  back.
- The pole may be 2 cm inside the box, seen from above, for what a contact is allowed to sink in.

Choices and differences from the module spec:
- **VEH-04 is a dependency too**: the wheel step asks its tyre models. Accepted
  (`reviews/vehicles-cloth-ruling.md`, 2); it amends the table in
  `reviews/physics-vehicles-recut-ruling.md`, which named VEH-02 alone.
- **A ball, not a cylinder**, for the sweep (the spec allows either). A cylinder's normal on flat
  ground was off by up to 3 degrees, the ball's by about 0.1. Since PHYS-55 the ball is exact.
- **The last pose is in `Wheels`.** A body's velocity at a tick's edge is not its mean over the tick:
  at rest it still holds part of a tick's gravity. Read as slip, that walked a parked car 1.25 m a
  minute along a 20 degree slope. VEH-08's net state carries the bends, and of the pose how far the motion
  since differs from the chassis' velocity.
- **A Reduced vehicle asks the Magic Formula's table when the game uses the Magic Formula, and the
  brush itself otherwise** (VEH-04's finding; accepted, ruling 5).
- **`SurfaceGrip` has no `roughness` and `deform`**: nothing reads them. They come with the code that
  does (effects, deforming ground).
- **A Reduced wheel can step over a short bump**: at 150 km/h it moves 0.7 m between rays.
- **A wheel does not push sideways on a wall.** The chassis shape does that, so it should reach as far
  out as the middles of the wheels.

Still open:
- Closed by VEH-08: a body that netcode held out of one step was passed over in the next one too, so it took
  one tick of gravity without its wheels (the review's finding 6). `PhysicsWorld::is_held_from_next_step`
  tells the two steps apart.
- Closed by PHYS-57: a fast chassis caught on a seam of a tilted road, on a speculative contact with
  the end of the next slab, and fell from 37 to between 13 and 31 m/s in one tick.
  `tests/drivetrain.rs::a_fast_chassis_passes_over_every_seam` holds it.
- Wheels on dynamic bodies: VEH-16.
- The review asked for a fresh reviewer on finding 1's fix before this is `done`.
- Closed by VEH-18: a parked vehicle never slept, because its wheels push it every tick.
- Handling feel is approved on traces (VEH-06). The numbers above are analytic or
  plausibility gates; the suite is run again on both backends at PHYS-11.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### VEH-04 Tyre models

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-01 | done |

**Goal.** What a tyre does with slip: the brush model a game gets by default, the Magic Formula for
teams that tune against measured curves, and a table baked from either for traffic. All pure
functions of the parameters and one contact patch.

**Read first.** Module spec: Tyre model, Testing (Unit and Property), VEH-D2, invariants 1, 6 and 7,
Task slicing step 4. `euc_math::det` (the trigonometry simulation may use). Pacejka, Tyre and Vehicle
Dynamics, the brush model and the similarity method (reference only).

**Change.** `euc_vehicles`: `src/tyre.rs` (sign conventions, `TyreModelKind`), new
`src/tyre_models.rs` and `tests/tyre.rs`; `src/desc.rs` gains `TyreParams::pneumatic_trail_m` and
`TyreParams::magic_formula` with their validation; the checked-in schema.

**API.**

```rust
pub struct BrushTyre;  pub struct MagicFormulaTyre;                      // TyreModel
pub struct LookupTyre { /* 65 x 17 nodes */ }                            // TyreModel
impl LookupTyre { pub fn bake(model: &dyn TyreModel, params: &TyreParams) -> Self;
    pub fn size_bytes(&self) -> usize; }
pub enum TyreModelKind { Brush, MagicFormula }                           // vehicles.tyre_model
impl TyreModelKind { pub const ALL; pub fn key(self) -> &'static str;
    pub fn from_key(key: &str) -> Option<Self>; pub fn model(self) -> &'static dyn TyreModel; }
pub struct MagicFormulaParams { longitudinal_shape, lateral_shape,       // 1 to 2
    longitudinal_curvature, lateral_curvature: f32 }                     // at most 1
```

**Steps.**
1. Signs: `slip_ratio` positive under drive; `slip_angle` positive when the wheel travels to the
   right of where it points; `fx` forward, `fy` to the right (so against the slip angle), `mz` about
   up, turning the wheel towards where it travels.
2. One dimensionless form for all three: slip measured by the force it would make without sliding,
   as a share of `μ N` with `μ = peak_mu · grip · load factor`. Stiffness is proportional to load;
   the load factor loses `load_sensitivity` of the peak per doubling. The force is `μ N f(ρ)` against
   the slip, so braking and cornering share one friction circle.
3. `BrushTyre`: `f = ρ - ρ²/3 + ρ³/27` up to 3, then 1; the trail fades by the same pressure.
4. `MagicFormulaTyre`: `sin(C atan(Bρ - E(Bρ - atan Bρ)))`, `B = 1/C` so that the slope is the
   stiffness, with C and E for each axis blended by the slip's direction.
5. `LookupTyre::bake`: 64 sizes by 16 directions of the normalised slip, one quadrant, bilinear.
6. No load, no grip or a number that is not finite gives no force.

**Tests.** `tests/tyre.rs`: `small_slip_follows_the_stiffnesses`, `no_load_or_no_grip_is_no_force`,
`the_brush_peaks_where_the_patch_slides_and_holds` (against the closed form),
`the_magic_formula_peaks_and_falls`, `forces_mirror_with_the_slip`, `braking_takes_from_cornering`,
`a_heavier_load_grips_more_but_less_per_newton`, `the_aligning_torque_fades_as_the_patch_slides`,
`no_context_gives_energy_or_a_nan` (property: 10,000 seeded tyres and patches, extremes included;
every answer finite, inside the friction limit, never along the slip),
`the_table_stands_in_for_the_model_it_was_baked_from` (within 0.5 % of the friction limit at three
loads, out to a locked wheel), `a_custom_model_bakes_too`, `the_setting_names_the_models`,
`a_shape_out_of_range_is_refused`. `cost_of_each_model` is ignored and only prints.

**Settings.** None becomes live: `TyreModelKind` names the values of `vehicles.tyre_model`, and the
first code to read it is the wheel step (VEH-03).

**Done when.** `cargo test -p euc_vehicles`, `xtask check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** No coefficient in code that a designer would tune. Every trigonometric call is
`euc_math::det`'s. The table is dimensionless, so one bake serves every load and surface.

**Built (review).** As above. Measured: the table is off by at most 0.39 % of the friction limit over
four tyres, both models and three loads. It takes 13 kB per tyre. One call in a
release build on the shared 4-core cloud machine: brush 20 ns, table 42 ns, Magic Formula 95 ns.
Choices and differences from the module spec:
- **Two fields joined `TyreParams`**: the trail that `mz` needs, and the Magic Formula's shape, which
  invariant 7 keeps out of code (accepted, `reviews/vehicles-cloth-ruling.md`, 3). Both have defaults,
  so a RON description written before still loads. A cooked one does not: `from_binary` refuses it, and
  it is cooked again from its RON.
- **The spec's "2D tables" are over the slip's size and direction**, not over slip ratio and slip
  angle: a grid over the two slips was off by 12 % of the friction limit near a locked wheel, where
  the force's direction turns inside one cell.
- **The table is not a tenth of the brush's cost**, as the spec expected: it costs twice the brush,
  which is itself a few multiplications, and less than half the Magic Formula, whose trigonometry
  it saves. So Reduced vehicles should ask the brush itself when the game uses the brush, and the
  table when it uses the Magic Formula (VEH-03).
- **Camber is not read.** Camber thrust was left to the two-wheelers (VEH-10), which do
  without it: slip alone gives a motorbike its 1.0 g (`reviews/veh10-ruling.md`, 9).
- **Low-speed standstill friction** (spec, Tyre model step 2) needs state, so it is the wheel step's
  (VEH-03), not a model's.

Still open:
- Read by delegated review (`reviews/rays-kernel-seams-handling-ruling.md`, E); how the
  tyres feel is judged once a vehicle drives (VEH-06).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### VEH-05 Drivetrain and gearbox

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-03, VEH-04 | done |

**Goal.** A vehicle drives. Its wheels have a spin of their own; an engine or an electric motor turns
them through a clutch, a gearbox and differentials; and the tyre's force on the ground is what the
drivetrain put there. It stays stable with a wheel in the air, locked, or spinning on the spot.

**Read first.** Module spec: Drivetrain, Tick pipeline (substeps), Tyre model, invariants 1 to 7,
VEH-D3, Task slicing step 5. VEH-03's `wheels.rs` (the standstill hold and why the last pose is kept)
and VEH-04's normalised slip. `reviews/physics-vehicles-recut-ruling.md`, 2.

**Change.** `euc_vehicles`: new `src/drivetrain.rs` and `tests/drivetrain.rs`; `src/wheels.rs` (spin,
substeps, a tyre that answers its wheel's spin), `src/model.rs` (the drivetrain laid out once per
model), `src/desc.rs` (`GearboxDesc::clutch_torque_nm`, `shift_gap`) and the checked-in schema, `src/plugin.rs`
(`vehicles.substeps`). No new dependency and no physics API change.

**API.**

```rust
pub struct Drivetrain { pub engine_rad_s: f32, pub gear: i8, pub shift_left_s: f32,  // state
    pub letting_go_nm: f32, pub asked: GearRequest, pub load: f32, pub clutch_nm: f32 } // the last two: results
impl Drivetrain { pub fn engine_rpm(&self) -> f32; }
impl Wheels { pub fn drivetrain(&self) -> &Drivetrain; }     // stepped with the wheels
// WheelState gains spin_rad_s; force_n is now the mean over the step.
// VehicleStepContext and VehicleSettings gain substeps: u32. SETTING_KEYS: [&str; 2].
// GearboxDesc gains clutch_torque_nm: f32, 0 for half as much again as the engine's peak.
```

**Steps.**
1. Spin: every wheel turns by its own inertia under its tyre, its brake and its rolling resistance. A
   first step starts it rolling with the ground.
2. Substeps, with the contacts and the chassis' motion held: `vehicles.substeps` at Full, one at
   Reduced. In each, the tyre is a line through its force at the speed the wheel ends with, taken
   twice, so a light wheel on a stiff tyre is solved implicitly. The impulse is the substeps' mean.
3. Couplings: brakes, differential locks and the clutch each hold two things to one speed, up to a
   torque. Each is found exactly with the others held, in at most 8 rounds that start from the last
   substep's answer.
4. Differentials: an open one shares by `drive_share` (the centre) or in halves (an axle); its input
   turns at the mean by the same shares. A limited slip one lets its outputs' torques differ by the
   preload and `lock_ratio` of the input; a locked one by anything.
5. Engine: the torque curve by the throttle; engine braking in proportion to speed as the throttle
   closes; a limiter that takes back exactly what would pass the redline; an idle control, so nothing
   stalls. An electric motor has no idle and no clutch.
6. Clutch: open at idle, closing up to `downshift_rpm`, by the faster of the engine and the wheels;
   the pedal opens a manual's.
7. Gearbox: a request is for one tick. One that would turn the engine past its redline or backwards is
   refused. A shift opens the clutch, over its first quarter, for `shift_time_s` while the box brings
   the engine to the new gear's speed. An automatic leaves neutral with the throttle, in a gear that suits its speed; shifts
   up at `upshift_rpm` at full throttle and earlier with less, never into a gear it would shift down
   from; holds its gear under braking; and shifts down below `downshift_rpm`.

**Tests.** `tests/drivetrain.rs`: `torques_balance_at_the_engine_and_at_every_wheel` (the gate: five
drivetrains, substep by substep), `acceleration_is_the_engines_torque` (the gate: three gears, by
hand), `airborne_wheels_are_stable` (the gate: 18 cases with 0.05 kg m² wheels),
`a_differential_decides_what_an_airborne_wheel_costs`,
`a_centre_differential_shares_between_the_axles`, `a_car_pulls_away_and_shifts_up`,
`the_engine_idles_and_keeps_to_its_redline`, `a_shift_cuts_the_drive_for_its_time`, `a_shift_does_not_jerk_the_car_back`,
`an_automatic_shifts_by_speed_and_throttle_without_hunting`,
`a_climb_does_not_make_an_automatic_hunt` (9 climbs, on slabs 100 m long since PHYS-57), `gears_are_asked_for_and_refused`, `a_gear_asked_for_during_a_shift_comes_after_it`,
`reverse_drives_backwards`, `a_closed_throttle_brakes_by_the_engine` (by hand),
`the_clutch_pedal_lets_go`, `an_electric_motor_pulls_from_standstill`,
`a_cart_has_wheels_and_no_engine`, `the_answer_does_not_hang_on_the_substeps`,
`no_driver_makes_a_number_run_away` (property: 10,000 seeded steps of 200 drivetrains; also pure),
`a_closed_throttle_gives_no_energy` (60 cases). `tests/wheels.rs` runs its restore and worker-count
tests with the throttle and the gears in use, and `tests/wheels_alloc.rs` its 200 warm steps.

**Settings.** `vehicles.substeps` becomes live (`VehicleSettings::apply_settings`).

**Done when.** `cargo test -p euc_vehicles`, `xtask check-settings`, `check-deps`, `check-server`,
`check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** `Wheels` and the chassis hold all that a step carries over. No number a designer would
tune is in code: what a description leaves open is derived from it, and `drivetrain.rs` says how.

**Built (review).** As above. Measured, on the
example car at 60 Hz:

| What | Measured | Against |
|---|---|---|
| Torque balance, engine and wheels, a substep | within 0.006 N m | 0, of 200 N m |
| Pull in 2nd, 3rd and 5th | 2.710, 1.901 and 1.114 m/s² | 2.722, 1.904 and 1.117 by hand |
| Engine braking in 2nd | 0.660 m/s² | 0.657 by hand |
| Most a shift at full throttle slows the car | 0.40 m/s², for a tick | 0.11 of it is rolling resistance |
| 0 to 100 km/h, no air drag yet | 7.4 s, each gear once | 5 to 9 s, plausible |
| Speed after 8 s at 0.6 throttle, by substeps, tyre and fidelity | within 0.2 % of 16 substeps | 2 % |
| Creep in a minute | at most 0.80 mm, as in VEH-03 | 10 mm |
| One step under power, release, shared cloud machine | Full 8.5 µs, Reduced 2.0 µs; Magic Formula 9.8 and 2.1 µs | 15 and 3 µs hard, 10 and 2 µs target |

Choices and differences from the module spec:
- **The state is in `Wheels`**, not a component of its own: one step writes both, and prediction
  has one thing to restore.
- **The solve is not one matrix.** Torque limits make the couplings switch between holding and
  slipping, so they are found one by one to the exact answer and then against each other. An axle's
  lock and the clutch barely interact, so a few rounds settle it (8 at most).
- **`clutch_torque_nm` joined `GearboxDesc`**, with a default, so descriptions written before still
  load as RON; cooked ones are cooked again.
- **The torque curve is sampled where it is**, not from a 64-entry table: it is a handful of points,
  read once a substep.
- **A shift's clutch opens over a quarter of the shift**, not at once: the torque it carried falls evenly
  to nothing (`letting_go_nm`, one more number of state, in VEH-08's net state). Opened at once, the bend of the
  driven tyres sprang back and slowed the car by 1.7 m/s² for a tick. Shifting up, the engine is losing its speed for
  the next gear meanwhile, which holds several times that work.
- **A Reduced vehicle runs the same drivetrain in one substep**, not a lookup of its own. Reduced's
  target of 2 µs is just reached with the brush and just missed with the Magic Formula on this machine;
  the hard limit is met.
- **The impulse a tyre gives is a tick's mean**, so the chassis feels the drivetrain at the tick's
  rate, not the substep's.
- **VEH-03's by-hand numbers now count the wheels' inertia** (2.9 % of the car's mass), and its energy
  tests count their spin. One of them now runs with an open differential, because a locking one
  carries power from one wheel to the other.
- **`tests/wheels_alloc.rs` runs physics without workers**: their own start-up allocated now and then
  inside the counted window.

Still open:
- Wheelspin, locking and the air's drag are VEH-06's.
- The shifts, the launch and the engine braking are approved on traces, not driven (VEH-06).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### VEH-06 Assists and aero

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-05 | done |

**Goal.** A driver can use all of a vehicle's grip without fighting it: brakes that do not lock, drive
that does not spin the wheels, a car that does not swap ends, and air that slows it. How that handles
is judged on traces against targets written before anything was tuned.

**Design targets, written before the assists were built and before any number was tuned.** They come
from each vehicle's class and from paper, not from runs. Known when they were written: VEH-05's 7.4 s
to 100 km/h without air drag, and VEH-03's stops (40.1 m with the brush, 56.7 m locked on the Magic
Formula). A bound not in this table is the starting bound of `reviews/physics-vehicles-ruling-2.md`,
"Handling feel", as it stands. A target is met within 5 %, on both tyre models and on both grounds.

| Example car: a 135 kW rear-driven saloon of 1,350 kg | Target | Why |
|---|---|---|
| 0 to 100 km/h | 7.5 s | 100 W/kg; road cars of this power and weight take 7 to 8 s |
| 100 to 0 km/h | 40 m | 0.98 g: tyres of peak 1.0 used well, and the air's help |
| Skid-pad, 40 m radius | 0.93 g | peak 1.0 less the load transfer's cost, by hand 0.94 |
| Top speed | 235 km/h | 135 kW against 0.40 v³ of drag and 160 N of rolling resistance, by hand 238 |
| Understeer gradient, body roll | 2 and 4 degrees a g | the middle of the ruling's ranges |

| Example gravity cart: 45 kg, no engine, rear brakes, no assists | Target or bound | Why |
|---|---|---|
| 40 to 0 km/h, full brake | 17 m | 0.37 g is all a rear axle holds as the weight goes forward; it has no ABS, so its full brake must not lock the wheels |
| Skid-pad, 10 m radius, coasting | 0.95 g | peak 0.9, more at its light wheels' load |
| Let go on 10 degrees, final speed | 50 km/h | drag 0.33 v² and 2 % rolling resistance, by hand 51 |
| Step steer, 30 km/h to 0.4 g | the ruling's | |
| Understeer gradient | the ruling's, 1 to 4 degrees a g | |
| Body roll | at most 2 degrees a g | 20 cm from the ground and stiff |
| Half brake in a 0.5 g turn at 30 km/h | yaw rate rises at most 20 %, sideslip under 15 degrees | nothing assists it |
| Slalom, 9 m at 30 km/h | the ruling's | |
| Straight, 40 km/h for 60 s down a slope | the ruling's | |
| 3 cm bump, 0.3 m drop | the ruling's | a tenth and a third of a car's |

| Example motorbike and boat | Target | Judged by |
|---|---|---|
| Motorbike 0 to 100, 100 to 0 km/h | 4.0 s, 45 m without lifting a wheel for good | VEH-10: 4.05 s, the front off for 0.22 s; 44.8 m, the rear off for 0.03 s |
| Motorbike steady cornering | 45 degrees of lean, 1.0 g | VEH-10: 44.7 degrees, 1.04 g |
| Boat top speed, 0 to 40 km/h | 60 km/h, 6 s | VEH-13: 60.6 km/h, 6.0 s |

**How each trace is measured, also written before.** 60 Hz; assists as the description has them; the
manoeuvre starts after the vehicle settled. The bot is one fixed driver: it steers at a point ahead of
it on a line, and holds a speed with the throttle and a light brake.

| Trace | Manoeuvre and measure |
|---|---|
| First response | Rolling at 60 km/h, one control steps to 0.5 (steer 0.1). Ticks until the acceleration along the car, or in yaw, has moved by 0.05 (m/s², rad/s²) |
| 0 to 100, top speed | Full throttle from rest; time; speed after 90 s |
| Launch | The same run. Greatest slip of a driven wheel from 0.5 s to 100 km/h |
| 100 to 0 | Full brake. Distance to 0.1 m/s; every wheel's slip from 0.3 s until 10 km/h, below which it stops by locking; greatest way sideways. µ is the tyres' `peak_mu` times the ground's grip |
| Skid-pad | On the circle the speed rises by 0.25 m/s each second until the bot is 1 m off its line; the greatest acceleration across, averaged over 1 s |
| Understeer, roll | On a circle of 60 m (cart 10 m) as the speed rises: road-wheel angle, and body roll, against acceleration across. Gradients fitted from 0.1 to 0.4 g; sign checked in every 0.1 g up to 0.8 (cart 0.7) |
| Step steer | The steer that settles at 0.4 g, found by bisection, put on in one tick. Settled: within 5 % of the last half second's mean of 4 s |
| Lift-off, braking in a turn | Settled at 0.6 g and 80 km/h, steer held; the throttle closes, or closes with brake 0.4. Rise of the yaw rate over its value before; sideslip at the centre of mass. Recovered: after 1.5 s the yaw rate is no higher than before and sideslip is within 2 degrees of it |
| Sine with dwell | FMVSS 126's: coasting from 80 km/h, 0.7 Hz with 0.5 s held at the second peak, at 1.5 to 6.5 times the steer for 0.3 g, every amplitude. Yaw rate against its second peak |
| Slalom | Ten cones; the bot passes each on its side with its middle at least 1.1 m away (cart 0.6) and asks for less than full steer |
| Straight | Steer 0, 60 s. The yaw rate's swing in the last 10 s is no more than in the first 10 after a second, or under 0.001 rad/s |
| Bump, drop | At 50 km/h (cart 20). A bob is a swing of the body more than 5 mm above its rest after all wheels are down. Settled: within 5 mm and half a degree |
| Shifts | Full throttle to 100 km/h, a lift, 0.5 throttle, then braking to a stop |
| Small changes | Grip ±10 %, speed ±5 %, and steering noise of ±0.01 at every tick. 0 to 100, skid-pad g over the grip, stopping distance over v²/(2 µ g), step steer's 90 % time and its peak over its end value, understeer and roll gradients each move by at most 10 %; the stop and the skid-pad are taken over what physics makes of the change, because v² alone moves by 10.25 %. The rest must still pass |
| Catch | Assists off, 60 km/h, 0.6 g turn, then full throttle, or a lift. Sideslip passes 10 degrees, and a bot that steers where the car goes brings it under 3 degrees within 3 s |

The two level grounds are slabs and a height field in cells of 1 m.

**Checks corrected and drives added after the review** (`reviews/seams-handling-ruling.md`, B and C),
written and committed before any of them was run. Where a row here differs from the one above, this one holds;
a miss from here on is the vehicle's.

| Trace | Now |
|---|---|
| Lift-off, braking in a turn: recovered | 1.5 s after: the yaw rate is at most 105 % of before; its best line from 1 to 1.5 s does not rise; speed times yaw rate is no higher than before; sideslip is within 2 degrees |
| Understeer | The target binds on the brush, the default tyre; the range of 1 to 4 on both |
| Stop, cart | It has no ABS, so its brakes' torque stops it and not the grip: small changes compare distance over v² |
| Slalom, small changes to the car | It needs 0.95 g at 60 km/h and the car holds 0.96. Grip ±10 % is driven at 60 km/h times the root of the grip, and speed ±5 % round 57 km/h; every bound holds. The same changes at 60 km/h itself may fail, but gently: sideslip under 8 degrees, and within 0.5 m of the axis 3 s after the last cone |
| Slalom of 20 cones | At 57 km/h (cart 30). The slalom's bounds, and the greatest distance from the axis near each of the last three cones is within 10 % of the mean at cones 3 to 5; their steer is recorded. A 21st cone stands after them and is not measured, because the way back to the axis swings wider whatever the vehicle |
| Power slide | Entered at 0.6 g times the grip. With 10 % more grip, second gear lacks the force: the first of full throttle, a lift and a handbrake of 0.5 s that passes 10 degrees counts. Caught in 3 s, as before |
| Straight, steering noise | The bot holds the line: drift under 0.5 m, and the RMS yaw rate of the last 30 s is at most 1.25 times that of the first 30 |
| Step steer and lift-off, steering noise | The mean drive of 16 seeds, tick by tick, meets the usual bounds; every seed reaches 90 % of the mean's settled yaw rate in 0.35 s |
| Sine with dwell at 6.5 times | By itself: yaw rate left, sideslip (recorded), and FMVSS 126's way sideways, at least 1.83 m 1.07 s after the steer starts |
| Rolling ground | A height field with waves 0.2 m high, 50 m long along the way and 33 m across it |
| Tilted seams | Slabs of 10 m end to end over hills of 6 m: slopes of 0, 2, 4, 6, 6, 6, 6, 4, 2, 0 degrees and down again. Between two of one slope is a tilted seam; at the others the road bends by 2 degrees |
| Drives on those two | 20 s straight at the step steer's speed with the bot (drift under 0.5 m, sideslip under the turn's bound, no more than 0.5 m/s lost in a tick); the slalom at 57 km/h (cart 30); lift-off and braking in a turn with the steer found on level ground (rise at most 20 % and the sideslip bound: what the ground does after that is not the vehicle's); the stop (0.3 m sideways, slip at most 0.25, and on rolling ground 1.10 times v²/(2 µ g)) |

**Read first.** Module spec: What to build items 7 and 8, invariants 1 to 7, Performance budget, Task
slicing step 6. `reviews/physics-vehicles-ruling-2.md`, "Handling feel". VEH-05's implicit solve
(`drivetrain.rs`): ABS and traction control are limits inside it.

**Change.** `euc_vehicles`: new `src/assists.rs`, `tests/assists.rs` and `tests/handling/` (the trace
harness); `src/drivetrain.rs` (a brake with a slowest speed, a clutch and an engine with a most),
`src/wheels.rs` (the assists and the air in the step; a relaxation length for each direction),
`src/desc.rs` (four `AssistDesc` fields) and the checked-in schema, `src/plugin.rs` (five settings),
`src/telemetry.rs` (the steered angle), `descs/car.vehicle.ron` and `descs/gravity_cart.vehicle.ron`
(tuned). No new dependency and no physics API change.

**API.**

```rust
// AssistDesc gains, with defaults: stability_slip_rad 0.1, stability_gain 8, stability_yaw_rad_s 0.03,
//   stability_yaw_gain 10. WheelState and WheelTelemetry gain steer_rad: f32.
// VehicleStepContext and VehicleSettings gain assists: AssistMask. SETTING_KEYS: [&str; 7].
// VehicleInput::assists_override decides when it is there; else the description and the setting both must allow.
// ChassisForces::impulses() ends with the air's, when there is wind.
```

**Steps.**
1. ABS: in the implicit solve a braked wheel has a speed its brake does not take it below, the one of
   its slip target. The brake is then exactly as strong as that allows: nothing pulses. Under 2 m/s it
   may lock, so a car stops and parks. The handbrake is not ABS's.
2. Traction control: the same from above. The clutch carries, and the engine turns, no more than
   brings the driven wheels to that slip, in reverse too.
3. The slip target is `target_slip_ratio`, less where the ground holds less and as the tyre also
   corners.
4. Steering assist: the steered wheels stay within the angle to their way over the ground at which
   their tyres hold the most. Slowly driven, that is full lock.
5. Stability assist: past `stability_slip_rad` of slide at the rear axle it brakes the outer front
   wheel and closes the throttle. It also brakes that wheel as the vehicle yaws faster than its steer
   asks for: the steady turn of a bicycle model made from the description, reached with the lag the
   description's own weights and tyres give. That yaw rate is one number of state in `Wheels`.
6. Counter-steer: adds the rear's slide past the same angle, never past the way the wheels go.
7. Air: drag against the motion, implicit, so it never turns a vehicle round; lift from
   `lift_by_speed` at right angles to the motion, so it does no work. Both at `centre_of_pressure`.

**Tests.** `tests/assists.rs`: `abs_holds_the_slip_on_any_surface`, `a_car_steers_while_it_brakes`,
`abs_leaves_the_handbrake_and_a_standstill_alone`,
`traction_control_holds_the_slip_forwards_and_in_reverse`,
`the_stability_assists_keep_the_ends_from_swapping`,
`steering_assist_gives_full_lock_at_rest_and_the_best_angle_at_speed`,
`an_input_decides_then_a_setting_and_the_description`, `drag_and_downforce_are_the_descriptions` (by
hand), `the_air_gives_no_energy` (500 cases), `a_step_with_the_assists_is_pure_and_finite` (5,000
seeded steps). `tests/handling`: every trace on slabs for both vehicles and both tyres, against a
pinned list of known misses, so a new miss fails and so does a mended one; and `record`, ignored, which writes
them all for a reviewer. `tests/wheels_alloc.rs` steps with every assist and the wind.

**Settings.** The five `vehicles.assists_default.*` become live.

**Done when.** `cargo test -p euc_vehicles`, `xtask check-settings`, `check-deps`, `check-server`,
`check-plan` and `cargo run -p xtask -- ci` pass, and the traces are recorded.

**Review.** The targets were committed first and none was moved since. No number a designer would tune
is in code. A miss is in the list below with its number.

**Built.** As above. The traces are recorded on
the branch that holds its last fixes, with `EUC_TRACES=<folder> cargo test --release -p euc_vehicles --test
handling -- --ignored record`. **Approved on traces; not driven by a person** (`reviews/rays-kernel-seams-handling-ruling.md`, D).

Every measure meets its bound, on slabs, level terrain, rolling ground and the road of tilted seams and
under every small change, but for one, in bold below. "Before" is the car as first reviewed, on the brush:

| Trace | Before | Brush | Magic Formula | Target or bound |
|---|---|---|---|---|
| Car, 0 to 100 km/h; top speed | 7.63 s; 232 km/h | 7.43 s; 233 km/h | 7.38 s; 234 km/h | 7.5 s; 235 km/h, 5 % |
| Car, 100 to 0 km/h; over v²/(2 µ g) | 39.2 m; 1.046 | 39.0 m; 1.041 | 38.3 m; 1.022 | 40 m, 5 %; 1.05 |
| The same with 10 % more grip | **1.079** | 1.049 | 1.030 | 1.05 |
| Car, slip while braking; greatest in the launch | 0.10 to 0.12; 0.12 | 0.08 to 0.12; 0.12 | 0.06 to 0.12; 0.12 | 0.05 to 0.25; 0.20 |
| Car, skid-pad | 0.961 g | 0.972 g | 0.943 g | 0.93 g, 5 % |
| Car, understeer; roll, degrees a g | 2.08; 4.15 | 2.03; 4.10 | 1.82; 4.10 | 2 on the brush, 1 to 4 on both; 4, 5 % |
| Car, step steer: 90 %, overshoot | 0.14 s, 7.4 % | 0.13 s, 7.5 % | 0.13 s, 6.9 % | 0.35 s, 15 % |
| Car, lift-off in a turn: rise; yaw rate and acceleration across after 1.5 s | 4.0 %; 102.6 %, 96.1 % | 3.1 %; 101.8 %, 95.3 % | 2.7 %; 101.5 %, 94.6 % | 20 %; 105 %, 100 % |
| Car, braking in a turn: rise; on tilted seams | 13.1 %; **21.5 %** | 11.2 %; 19.5 % | 10.8 %; 19.2 % | 20 % |
| Car, slalom: nearest cone; lowest speed | 1.20 m; 96.7 % | 1.17 m; 97.1 % | 1.15 m; 97.2 % | 1.1 m; 95 % |
| Car, 20 cones at 57 km/h: last swings; their steer | 0.9 %; 4.2 % | 0.9 %; 2.8 % | 0.3 %; 2.4 % | within 10 % |
| Car, slalom with 10 % more grip, 62.9 km/h: lowest speed | **91.2 %** | 96.6 % | 96.8 % | 95 % |
| Car, slalom on tilted seams, 57 km/h: nearest cone; lowest speed | 1.17 m; **94.9 %** | 1.12 m; **94.8 %** | 1.11 m; 95.1 % | 1.1 m; 95 % |
| Car, sine with dwell at 6.5: yaw rate left after 1 s; sideslip; sideways | 0.2 %; 3.3 degrees; 3.09 m | 0.1 %; 3.0 degrees; 3.15 m | 0.3 %; 3.1 degrees; 3.12 m | 35 %; none set; 1.83 m |
| Car, power slide without assists: reached; caught in | 12.0 degrees; 0.35 s | 12.3 degrees; 0.35 s | 12.0 degrees; 0.35 s | 10 degrees; 3 s |
| Cart, 40 to 0 km/h; skid-pad | 17.1 m; 0.954 g | 17.1 m; 0.954 g | 17.1 m; 0.957 g | 17 m; 0.95 g, 5 % |
| Cart, understeer; braking in a turn: rise | 2.52; 7.0 % | 2.52; 7.0 % | 2.19; 5.9 % | 1 to 4; 20 % |
| Cart, slalom; let go on 10 degrees | 0.635 m; 51.6 km/h | 0.635 m; 51.6 km/h | 0.624 m; 51.6 km/h | 0.6 m; 50 km/h, 5 % |
| Cart, 0.3 m drop: how high it hops | 14 cm | 1.9 cm | 1.9 cm | two bobs |

**The miss.** Through the slalom over the hills the car on the brush falls to 94.85 % of 57 km/h, against 95 %.
Where the slope changes under a turning car the stability assist brakes its outer front wheel. Near the
limit that assist expects up to 15 % less yaw rate than the car settles at. With the exact steady turn of its
brush tyres instead, the speed holds, but braking in a turn then raises the yaw rate by up to 27 %, over
the bound of 20 %; the assist is left as it was. Ruled: accepted as a recorded miss, and the bound stays.

**What was wrong, and what was done.**
- **The stop with 10 % more grip.** The slip target now rises with grip: 1.079 became 1.053. More front brake torque
  (2,200 and 2,400 N m) left it at 1.053, since the torque does not limit it; a target of 0.124 instead of 0.12 does the rest.
- **The slalom.** The front tyres worked at their limit, and scrubbed speed off. Stiffer tyres reach their grip at a
  smaller angle.
- **Little grip.** Steering assist's angle and the expected yaw rate use the grip the wheels stood on after the
  last step. Flicked or on the handbrake at grip 0.3 the car slides by at most 0.22 rad with the assists, and swaps ends
  without them. Steering assist turns the car's way 28 % further there than no assist.
- **The air.** Lift held for a whole step speeds a body up by a trace, so at least the drag that takes it back is always
  there. The energy test now counts this and an offset centre of pressure, 2,000 cases.
- **The cart's hop after a drop** was the tick's fault, not the springs': in steps of a microsecond its wheels
  never leave the ground. The spring threw the light corner up within one tick, before the damper had
  felt it move. Past three times the corner's weight the force now fits the end of the tick; below that
  nothing changes.
- **The car over a 10 cm bump** meets the same rule. Its body now rises 5.2 cm and dips 1.9 cm, where it rose 3.6 and
  dipped 1.1; worked out in fine steps it is 4.3 and 1.3. It was about as far under as it is over now. Its wheels are off the ground for 7 ticks, and were for none.
- **The cart's hop over a 3 cm bump is its own.** The step is as high as its whole travel, and it meets it in one
  tick at 20 km/h. Worked out in fine steps a corner rises 6 to 8 cm and stays off the ground for 0.18 to
  0.22 s; the drive shows 6 cm.
- **Braking in a turn** dips the yaw rate, now by 17 %, within 4 ticks, then lifts it 11 % over at 12. The front tyres
  take up the brakes in a tick or two and hold 15 % less across at once. The weight needs 0.15 s to come
  forward; then the front holds more and the rear less, until the stability assist brakes the outer front
  wheel. The dip comes from a full step of the pedal: pressed over 0.2 s it is 1.6 %, and the rise 9.4 %.
- **After braking in a turn** the outer front wheel's slip flickers between about 0.05 and 0.11 for 0.4 s, as its
  stability assist lets go, and the yaw rate ripples by 0.3 degrees a second. Harmless.
- **A locked wheel** pushed a little to one side, because a tyre bends over a length of its own along and across. It
  now pushes straight against its slide.

**Small changes.** All hold (`small_changes.csv`). Slaloms at 60 km/h itself with less grip or more speed do miss
cones, as the method allows, but gently: sideslip at most 3.7 degrees, and back within 1 cm of the axis.

One step, release, on a shared cloud machine (load 1 on 4 cores): median of 5 paired runs of 15 samples, as first
reviewed and now, in µs; the dearest of pulling, braking and sliding with every assist on:

| Ground | Full, brush | Full, Magic Formula | Reduced, brush | Reduced, Magic Formula |
|---|---|---|---|---|
| Slabs | 5.3 → 5.4 | 7.7 → 7.7 | 2.6 → 2.7 | 2.8 → 2.8 |
| Height field | 10.8 → 10.8 | 12.9 → 13.3 | 2.8 → 2.9 | 2.7 → 3.1 |
| Mesh | 11.4 → 11.5 | 13.9 → 13.9 | **3.4 → 3.5** | **3.6 → 3.7** |

Full is within its hard 15 µs. **Reduced misses its hard 3 µs on a mesh, by 0.5 to 0.7 µs**, and on a height field with
the Magic Formula by 0.1. Of the 3.5 µs on a mesh with the brush the four rays take 1.5, the assists 0.15 and the
wheels, tyres and drivetrain 1.8; on slabs the rays take 0.7 and the rest is the same. The limit stays, and
the reference machine decides (VER-20); a miss there means culling triangles first. 200 warm steps
allocate nothing.

Choices and differences from the module spec and from the method above:
- **The assists hold a slip, they do not chase it.** Inside VEH-05's implicit solve a slip limit is a
  bound on a speed, so there is no controller to tune and no pulsing.
- **`expected_rad_s` joins the state in `Wheels`**; VEH-08's net state carries it.
- **Steering assist limits by slip angle, not by a curve over speed**: nothing to tune, and it lets a driver
  steer into a slide.
- **A tyre's relaxation length is its own along and across.** A stiffer rear tyre across had lengthened
  the one they shared, and a shift then slowed the car by 0.66 m/s² for a tick; it is under 0.5 again.
- **Tuned**: the car's centre of mass is 0.19 m lower than VEH-01's, its tyres stiffer across (52,000 and 86,000 N/rad),
  peak grip 1.05, brakes 2,350 and 950 N m, slip target 0.124, softer anti-roll bars, 10 N m more torque in the
  middle, a tighter stability assist, and a lateral Magic Formula curve closer to the brush's; the cart's front tyres softer, its rear
  ones stiffer, its brake 11 N m from 120.
- The harness was settled once during the first tuning, the same for every vehicle: how far ahead the bot looks,
  how fast it comes back to its line, and an aim 0.3 m wider than the cones ask.
- Top speed is read after 70 s, not 90: 90 s takes the car past the 4,096 m that one physics frame reaches.
- The cart has no engine, so where the method holds or raises a speed it is pushed at its centre of mass.
- The slalom has a bound the method lacks: at least 95 % of the speed asked, or a car could pass by braking.
- The rolling ground and the road of tilted seams are the same on both sides of the line driven straight, so on them the
  straight run's drift, roll and yaw rate are exactly 0 and those bounds test nothing. The turns do cross the waves.
- The two runs down a slope use one tilted piece. Traces are at Full only.
- Older tests follow the example car: they switch its assists and air off where they measure something
  else, read its centre of mass and understeer from it, and give a brake that only just locks a wheel the time to;
  `a_rolling_wheel_corners_as_its_tyre_says` has brake torques of its own.
  The last starts of `a_fast_chassis_passes_over_every_seam` keep the centre of mass the fault was found
  with.
- The motorbike's targets are tests (VEH-10, `tests/lean.rs`), not traces; so are the boat's (VEH-13, `tests/hull.rs`).

Still open:
- The P4 blind feel test, which needs people: not run.
- Person check: read the example descriptions' numbers before a game copies them (from VEH-01).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E, approved on traces, not driven by a person; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### VEH-07 Telemetry and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VEH-05 | done |

**Goal.** Audio, effects, the HUD, haptics and AI can read how every vehicle drives and what it hit,
without this crate knowing any of them, and reading changes nothing.

**Read first.** Module spec: Telemetry and events, Integration points, VEH-D6, Task slicing step 7.
`euc_physics` (`CollisionEvent::Impact`, `PhysicsWorld::events`, `SYNC_OUT`), `euc_ecs` (events, sets,
cosmetic components).

**Change.** `euc_vehicles`: new `src/telemetry.rs` and `tests/telemetry.rs`; `src/wheels.rs`
(`WheelState::skid` and `slide_mps`), `src/plugin.rs` (`vehicles.telemetry`, the component on every
vehicle). No new dependency and no physics API change.

**API.**

```rust
pub struct VehicleTelemetry { pub speed_mps, engine_rpm, engine_load: f32, pub gear: i8,
    pub shifting: bool, pub throttle: f32, pub airborne: bool, /* wheels */ }       // Component
impl VehicleTelemetry { pub fn wheels(&self) -> &[WheelTelemetry]; }
pub struct WheelTelemetry { pub grounded: bool, pub surface: SurfaceType, pub spin_rad_s,
    slip_ratio, slip_angle, load_n, skid, slide_mps, compression_m: f32, pub point: [f32; 3] }
#[non_exhaustive]
pub enum VehicleEvent { Impact { vehicle: Entity, other: Entity, point: WorldPos, normal: Vec3,
    impulse: f32, surface: SurfaceType } }                                          // Event
pub const TELEMETRY: &str = "vehicles.telemetry";   // VehicleSet::REPORT
```

**Steps.**
1. The step says of each wheel how much of its patch slides and how fast that rubber is dragged.
2. `vehicles.telemetry`, after `physics.sync_out`: fills the component of every vehicle, a Kinematic
   one's speed alone.
3. The same system turns each physics impact on a chassis into a `VehicleEvent`, in physics' order, in
   the run that made it: a reader sees it together with its `CollisionEvent`.
4. The component is cosmetic to the ECS: snapshots and tools have it, a state's hash does not.

**Tests.** `tests/telemetry.rs`: `a_consumer_hears_a_drive_and_changes_nothing` (the gate: an
`Extract` bridge turns a launch, a hard stop and a crash into engine, gear, skid, smoke and crash
cues; the world's hash is the same without it), `telemetry_follows_a_drive`,
`a_skid_is_told_by_how_much_and_how_fast_it_slides`, `a_car_in_the_air_says_so`,
`a_kinematic_vehicle_tells_its_speed_only`, `a_crash_into_a_wall_is_one_impact` (both orders of the
pair), `two_cars_that_collide_tell_one_impact_each`,
`telemetry_is_told_after_the_step_and_is_not_state`.

**Settings.** None change.

**Done when.** `cargo test -p euc_vehicles`, `xtask check-deps`, `check-server`, `check-plan` and
`cargo run -p xtask -- ci` pass.

**Review.** Nothing in the simulation reads telemetry. No threshold for a sound or an effect is in
this crate.

**Built (review).** As above. Measured, again after the review of VEH-03: a car at 10 m/s into a wall
tells one impact of 13,698 N s, against 13,500 of momentum. Differences from the module spec:
- **The gate's consumer is a stand-in in the test**, not the engine's audio and VFX crates: they may
  not be linked from here (no crate edge), and the bridge is a game's. Nothing was heard or seen.
- **`skid` and `slide_mps` are two numbers.** A tyre at its limit in a slow corner slides all of its
  patch and hardly moves; a skid's sound needs both.
- **Only `Impact` is declared.** `ComponentDamaged`, `TyreBurst`, `Destroyed` and the damage summary
  come with VEH-12 and `RiderEjected` with VEH-10 (who sits where is gameplay's, GAME-15); the enum is
  non-exhaustive so that they can. Destruction's `DamageEvent` has no crate yet.
- **An impact also has the normal and the surface struck**, for sparks and the sound's material, and
  `other` is not optional: physics names both entities.
- **Wheels are a fixed array behind `wheels()`**, as in `Wheels`.

Still open:
- Carried to VEH-17: a client that re-simulates raises impacts again; prediction decides which are first.
- For VEH-10 to VEH-13: haptics' hints are the slip, load and compression here; no curve is given.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### VEH-08 Net state and pure step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-05, NETC-03, PHYS-06e | done |

**Goal.** One vehicle's step can be run again from a few bytes: a pure `step_vehicle`, and a compact net
state that holds everything the next step reads beside the chassis. The networked session itself is VEH-17.

**Read first.** Module spec: Networking, invariants 1 and 2, Task slicing step 8. `euc_netcode`
(prediction's loop), `euc_physics` (`step_subset`, holds), `euc_math` (`BitWriter`).

**Change.** `euc_vehicles`: new `src/net.rs`, `tests/net.rs`, `tests/bench.rs`, `tests/support/mod.rs`; the
step's names in `src/wheels.rs`; `src/plugin.rs`; `tests/fuzz.rs`. `euc_physics`: one accessor.

**API.**

```rust
pub struct VehicleNetState { /* private */ }        // Copy; Default is a vehicle not stepped yet
impl VehicleNetState {
    pub const MAX_BYTES: usize;
    pub fn pack(model: &VehicleModel, chassis: &ChassisKinematics, dt: f32, wheels: &Wheels) -> Self;
    pub fn unpack(&self, model: &VehicleModel, chassis: &ChassisKinematics, dt: f32)
        -> Result<Wheels, VehicleError>;            // NetStateMismatch: other wheels or gears
    pub fn to_bytes(&self, out: &mut Vec<u8>);
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VehicleError>;
}
pub fn step_vehicle(ctx: &VehicleStepContext, ..) -> ChassisForces;  // was step_wheels, WheelStepContext
// euc_physics: a body held out of the step that follows, not of the one that ran
impl PhysicsWorld { pub fn is_held_from_next_step(&self, body: BodyHandle) -> bool; }
```

**The layout** (approved: `reviews/veh08-ruling.md`; any change of a field, a width or a range needs a
ruling again). Signed numbers are a share of a range that comes from the description.

| Field | Bits | Range |
|---|---|---|
| Started; wheel count | 1; 5 | |
| Engine speed; gear | 14; 6 | twice the redline |
| Shift: flag, then time left, torque let go, gear asked for | 1, 10, 10, 6 | |
| Clutch torque, when not shifting | 10 | 1.5 times what the clutch holds |
| Yaw rate the stability assist expects | 13 | 8 rad/s |
| Motion since the last pose less the velocity now: flag, 6 numbers | 1, 6 × 7 | a little past what a step believes |
| Ground: one for all wheels, or one a wheel | 2, 16 each | |
| A wheel: grounded, rim speed, bend along and across | 1, 16, 2 × 11 | 256 m/s; full slide at six times the nominal load |
| The bends of a vehicle that stands still, which sends no motion | 2 × 16 | full slide at twice the nominal load |

**Tests.** `tests/net.rs`: `a_drive_runs_again_bit_for_bit_from_any_tick`,
`a_step_reads_what_a_net_state_carries_and_nothing_else`, `net_roundtrip_drift`,
`a_second_from_a_net_state_ends_where_the_server_does`,
`a_parked_vehicle_does_not_creep_on_rounded_state`, `a_landing_survives_rounding`,
`a_net_state_is_small_and_whole`, `a_model_reloaded_in_mid_shift_reads_its_own_state`,
`a_state_of_another_vehicle_is_refused`, `a_held_vehicles_second_step_is_another_ones_first`,
`one_vehicle_steps_again_alone`. `tests/fuzz.rs` has the target `vehicle_net_state`; `euc_physics`'
`tests/regions.rs` has `a_region_says_which_step_a_body_is_held_out_of`.

**Settings.** None change.

**Done when.** The tests above and the pre-merge `xtask ci` pass.

**Built.** As above. Measured on a shared 4-core cloud machine, brush and Magic Formula:

| What | Measured | Bound |
|---|---|---|
| Restored from a full snapshot at any tick, stepped again | bit for bit the same | the same |
| State rounded on every tick for 1 s of hard driving, car and cart, Full and Reduced | at most 7.0 mm and 0.08 degrees | 5 cm, 0.5 degrees |
| The same through a landing from 0.5 and 1 m at speed | at most 0.8 mm and 0.02 degrees | the same |
| Parked for a minute on 20 degrees, rounded on every tick | car 3.9 mm, cart 1.6 mm | 10 mm |
| Size of the car's state, all wheels on surface 0; on one other; on mixed ones | 32, **34**, **40** bytes; 2 more in a shift | 32 target, 48 hard |
| 16 ticks run again, release | **223 µs** (214 in the reviewed run): 145 of vehicle steps, 78 of `step_subset` | 200 target, 400 hard |
| One Full step; one Reduced, on rolling ground | 9.4 µs; **3.6 µs** | 15; 3 hard |
| A state packed and unpacked | 0.18 µs | |

In bold, over a target or, for the Reduced step, the hard limit it already missed on such ground (VEH-05,
VEH-06). None of this ran on the reference machine: VER-20 carries that. The physics share is PHYS-10d's.

Choices and differences from the module spec:
- **There is no `VehicleSimState`.** `Wheels` is the state, and holds the results of the last step beside it.
- **`pack` and `unpack` take the chassis and the tick's length.** The step reads where the chassis stood a
  tick ago. How far that motion differs from the velocity now is small, so it is sent instead of the pose.
- **No steer, suspension, rotor speed or damage bits.** The next step reads none of them; steer is in the
  input, and the rest comes with the work packages that build it.
- **It is no component, and derives neither `Reflect` nor serde**: every state is made by `pack` or checked by
  `from_bytes`.
- **A standing vehicle has a form of its own.** Its bent tyres are all that holds it: with 11 bit bends it
  crept 33 to 60 mm in a minute.
- **A bend past its range is held to it.** At 1.5 times the nominal load's bend a car's landing came out up to
  50 mm and 1 degree off, so the range covers six times the load. Ground that grips much harder than dry road
  can still pass it.
- **The size target is missed** on every surface but 0. No field was narrowed for it.

Still open:
- With the chassis itself rounded too, a second from one rounded state drifts 13 mm (VEH-17).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh08-ruling.md`, 5. The pre-merge check
passed in parts, not in one run: the affected tests at `87dd6de3` with one failure (two benches that did not take the bench
guard), fixed in `1aee9d89`; the tests of `euc_vehicles` and `xtask`, the doc tests and every other step at `1aee9d89`.
Every dependency is `done`.

### VEH-09 Fidelity LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-08 | done |

**Goal.** Far vehicles cost less, and nobody sees a vehicle's fidelity change. A P4 client's traffic (32 Full, 60
Reduced and 58 Kinematic vehicles) fits its budget.

**Read first.** `reviews/veh09-ruling.md`, which decides everything below. Module spec: Fidelity LOD.

**Change.** `euc_vehicles`: new `src/lod.rs`, `src/follow.rs`, `src/path.rs`, `src/ride.rs`, `tests/lod.rs`,
`tests/lod_alloc.rs`, `tests/support/traffic.rs`; `src/plugin.rs`, `src/wheels.rs`, `src/net.rs`,
`src/drivetrain.rs`, `src/model.rs`; `tests/bench.rs`; the gates in `tests/wheels.rs` run at both fidelities.
A new edge to `euc_diagnostics`, for the metrics.

**API.**

```rust
pub struct VehicleLod { /* private */ }             // component: hands Vehicle::fidelity to vehicles.lod
pub struct VehicleFocus(pub Vec<WorldPos>);         // resource: where vehicles are looked at from
pub struct VehicleLodStats { full, reduced, kinematic, over_full, over_reduced, changes, waiting }
impl VehicleLodStats { pub fn publish(&self, metrics: &Metrics); }
pub const VEHICLE_METRICS: [MetricDesc; 6];         // euc.vehicles.*
pub struct KinematicPath { pub speed_mps: f32, /* private */ }   // component
impl KinematicPath {
    pub fn new(points: &[WorldPos], speed_mps: f32) -> Result<Self, VehicleError>;   // InvalidPath
    pub fn starting_at(self, travelled_m: f32) -> Self;
    pub fn extend(&mut self, points: &[WorldPos]) -> Result<(), VehicleError>;
    pub fn drop_passed(&mut self, keep_m: f32);
    pub fn travelled_m(&self) -> f32;
    pub fn left_m(&self) -> f32;
    pub fn points(&self) -> impl ExactSizeIterator<Item = WorldPos>;
}
pub struct VehicleStepContext { .., pub dt: f32, pub tick_dt: f32 }  // the step's length, and the tick's
```

**Behaviour.**

1. **Who chooses.** `vehicles.lod` writes `Vehicle::fidelity` of a vehicle that has a `VehicleLod`, by the
   distance to the nearest focus, the nearest first where a cap leaves no room. Without the component the game
   does. A vehicle that a client predicts never has one and is Full on both sides.
2. **Reduced** steps every second tick at 60 Hz and above, and half of the step's impulse goes to the body on each
   of the two. Which of the two ticks is stored in the vehicle, so that as many step on one as on the other.
3. **It steps every tick while it is not rolling along**: a wheel in the air, a load past 2.5 times its share, a
   motion that its velocity does not explain, and 15 steps after the last of these. So does one whose springs are
   too stiff for a step of two ticks (the example cart).
4. **Kinematic** follows its path every tick, with both axles on it, on the springs' static height. A vehicle that
   gives its body up is taken over where it is and as it moves, and its offset dies away, critically damped. Lay
   the path's points as close as the road bends: a vehicle turns at once where its path does.
5. **A body is made** only with ground under every wheel and room for the chassis; until then the vehicle stays
   Kinematic. It first eases onto its springs at 0.2 m/s at most.
6. **A body is given up** only by a vehicle on its wheels, within 3 m of its path and 0.5 rad of its heading, or
   by one that has stood still for a second and has no path. Until then it stays Reduced, past the cap if need be.
7. **A vehicle that is put on a path** (spawned elsewhere, or given another path) gets the speed of the path, not
   that of the jump. One whose path is taken away stands.
8. **A path that is read from bytes** has its points checked as a new one's are, and the vehicle's place must be on it.
   Its stored length is only checked to be a number: it was rounded on the way.

**Settings.** `vehicles.full_lod_distance_m`, `vehicles.reduced_lod_distance_m`, `vehicles.max_full` and
`vehicles.max_reduced` are live; `vehicles.max_lod_changes_per_tick` (4) is new.

**Tests.** `tests/lod.rs` and `tests/lod_alloc.rs`; benches `bench_traffic_150`, `bench_car_kinematic` and
`bench_promote`.

**Done when.** The ruling's ten criteria hold.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh09-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

| What | Measured | Bound |
|---|---|---|
| 500 changes over all six pairs, on bends, a grade and crossfall | car 1.8 mm and 0.10 m/s; cart 3.5 mm and 0.16 m/s | 2 cm, 0.2 m/s |
| Ride height in the second after a promotion | at most 7.1 mm off | 2 cm |
| Parked on 20 degrees, 100 changes between Full and Reduced | 7.1 mm | 1 cm |
| A restore on any tick; 1, 4 and 14 workers | bit for bit the same | the same |
| 150 cars, all vehicle systems, 4 workers, release, 3 runs of 600 ticks on each ground | height field: mean 0.33 ms (0.45 where the player jumps up and down the road), worst tick **1.10 ms** (0.65 and 0.71 in the other runs); mesh: mean 0.38 (0.50) ms, worst 0.86 ms | 0.4 target, 1.0 hard, the worst tick included |
| The same with 1 worker | 0.38 and 0.45 ms on average, worst 1.26 ms | |
| Its ticks with four changes, the most there may be | mean 0.50 and 0.56 ms | |
| One Kinematic car | 0.28 µs | 0.2 target, 0.3 hard |
| One promotion, physics' making of the body included | 21 µs | 20 target, 50 hard |
| One Reduced step; a tick of it, at one step every two | 3.6 µs; 1.8 µs | 2 target, **3 hard** a step |
| Allocations of the vehicles' systems on a tick without a change | 0 | 0 |
| Allocations a change | about 11 | stated |

A change allocates for the components it adds and removes. Physics' own allocations (the tick's first query, the
list of bodies pushed) are not the vehicles' and are left out, as are the job pool's.

**Reduced against VEH-03 to VEH-06's gates.** Through the schedule, the creep, bump, braking, moving platform and
energy gates of `tests/wheels.rs` pass at Reduced at their own limits, and so does cornering
(`a_car_on_a_circle_corners_as_its_tyres_say`: every tyre within 0.04 % of its load of what its model says; the
limit is 1 %). Misses, none loosened and all accepted by the review (`reviews/veh09-ruling.md`):

- **Energy.** The gate's 24 random starts pass. Drawn at Reduced for all 48 rounds instead, the start of round 21 gave
  back 320 J where 297 is allowed. The likely cause is that a tyre's bend is softer at Reduced and holds more when the
  car stops.
- **The handling suite** is set for Full and runs at Full. Forced to Reduced by hand (not committed), the brush car
  misses braking distance (1.051 times the target), the step steer's overshoot (15.2 %), the slalom (1.098 m, 94.6 %)
  and braking in a turn (22.1 %); the Magic Formula car braking in a turn (23.6 %); the cart the step steer's
  overshoot (17.8 %).
- `a_shift_cuts_the_drive_for_its_time` counts single ticks, so it holds only at Full.

**The energy gate measures better.** It counted the wheels' spin after a step with the chassis from before it, so a
landing on locked wheels seemed to gain energy: up to 3.2 kJ at Full, on starts the gate had not drawn. It now takes
both from before the step. Its limit is unchanged.

**Differences from the plan.**
- Point 3 is an addition to the ruling's B: at 30 Hz a landing cart bounced 2.7 cm and a crash went 0.9 m deep.
- Any body in the way blocks a promotion, not only another vehicle.
- A car that stands and has no path keeps its wheels while it has no body, so it stands as it did when it gets one.
  Moved in the meantime, it starts with new ones.

Still open:
- Closed by VEH-18: a parked vehicle never slept.
- The timings are from a shared cloud machine with 4 virtual processors, and competing work was still
  settling there (load average 2.8). One tick of 1,800 on the height field took 1.10 ms, over the hard limit; the same
  tick in the other two runs, which does the same work, did not pass 0.71 ms. The worst-tick limit stays open until
  three runs with nothing else running (Decision Maker), and VER-20 has the reference run. The 0.4 ms target is met
  driving along and missed while the player jumps about. Four workers save only 12 to 15 % over one. A Reduced step was over its hard limit before this
  (VEH-08), and still is.
- **The three runs with nothing else running** (2026-12-25, load average 0.6 to 0.7, with VEH-12 and VEH-16 in): at 4
  workers the worst tick was 1.19, 0.83 and 0.85 ms on the height field and 1.23, 1.19 and 1.11 ms on the mesh. Each was
  another tick: jumping's 40th on the height field; driving's 137th, jumping's 235th and jumping's 121st on the mesh. The
  bench names only the worst of each part, so the Decision Maker ran it three times more and listed every tick from
  0.9 ms up (load average 0.33 to 0.37): on the height field 1.24 ms (jumping's 27th; driving's 45th took 1.01 and its
  149th 1.04), 0.77 and 0.76 ms; on the mesh 0.89, 0.98 and 0.81. No tick was over 1.0 ms in two runs. The machine was slower than for the table: at this package's own code it now takes
  0.35 to 0.41 ms on the height field. The hard limit is not
  met here and is an open miss for VER-20.
- Nothing publishes `VehicleLodStats` yet: the client that owns the world and the metrics does it once a tick.
- The city's 400 vehicles are measured in VEH-23. Its changes save this package's 150 cars about 0.05 ms a tick.
- A car parked on a ferry that lies still can give its body up, and stays where it is when the ferry leaves.
- A vehicle without wheels gets a body without a look for ground.

### VEH-10 Two-wheelers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-06, ANIM-09 | done |

**Goal.** A motorbike or a bicycle is ridden: it leans into the turn it is steered for, stands while it is parked, and
falls when it should. Mounts are no vehicles (`reviews/veh10-ruling.md`, A; `reviews/input10-ruling.md`, B).

**Change.** `euc_vehicles`: new `src/lean.rs` and `tests/lean.rs`; `src/wheels.rs` (the rider in the step),
`src/desc.rs` (`LeanDesc`, `AssistDesc::balance`), `src/net.rs`, `src/telemetry.rs`, `src/repair.rs`, `src/lod.rs`,
`src/follow.rs`, `src/path.rs`, `src/capabilities.rs`, `src/manoeuvre/`; the example motorbike's collider, centre of mass
and engine inertia. `euc_gameplay_net`: `src/vehicle_mirror.rs`. No new dependency.

```rust
pub struct LeanDesc { most_rad, pace_rad_s, rate_rad_s, counter_mps2, follow, steady_s, couple_share, air_share, slow_mps,
    spare_lock, grip_share, turn_share, keep_front, keep_rear, ease_rear, slip_share,
    coast_share, lift_rad, look_s, fallen_rad, slide_rad, thrown_mps }
// VehicleDesc::lean, AssistDesc::balance, AssistMask::balance.
impl Wheels { pub fn has_fallen(&self) -> bool; }
// VehicleTelemetry gains lean_rad and fallen; VehicleEvent gains RiderEjected { vehicle, velocity }.
pub fn stand_up_vehicle(..);  // repair_vehicle stands one up too, or refuses
```

**Behaviour.**

1. **`steer` is a turn.** From twice `slow_mps` it is a share of the deepest turn the ground holds, below `slow_mps` a
   share of the lock, and between them a blend. The turn calls for a lean.
2. **The front tyre leans the vehicle.** The missing lean and the lean's speed say how fast it must lean over; that says
   which push across the ground must give; the brush's slip for that push, with what the brakes take of the tyre, is the
   handlebars' angle. So a turn begins with a steer the other way.
3. **A couple about the nose does the rest**, at most `couple_share` of weight times height, less in the air. It goes by
   what the tyres give now, by how they are bent, and by the slope each wheel stands on.
4. **One ground.** Turning takes its share of the grip first, braking and pulling the rest. Each brake gets its wheel's
   share of the load, and the rear keeps some of its own. The throttle closes as the nose rises.
5. **It falls** past `fallen_rad` of lean, past `slide_rad` of slide above `slow_mps`, or when physics changes its speed by
   `thrown_mps` in a tick. That latches: no steer, brake, throttle or couple until `stand_up_vehicle` or a repair.
6. **`RiderEjected`** is told once, in a tick's first run, with the driver's seat's velocity from before the hit; not for
   a bike that nobody holds. Who rides is gameplay's to know.
7. **`AssistMask::balance`** off means that nobody holds it. On is also a parked bike's stand, so gameplay clears it for
   one that is left moving.
8. **Fidelity.** A Reduced two-wheeler steps on every tick, never every second one, and so does its predicted path.
   Kinematic leans by the path's bend a little ahead. A change judges upright against the lean that the motion calls for,
   and one that has fallen keeps its body.
9. **Net.** One bit for a fallen two-wheeler: 22 bytes, 24 in a shift; a car's bytes are as they were. Slower than 2 cm/s
   a two-wheeler's state has its motion in place of its drift, and its bends in the fine steps of one that stands
   still: 2 bits more, so 23 bytes, 25 in a shift. On a surface other than 0 each is 2 bytes more. A client learns of a hit's fall by correction.
10. **`capabilities` and the six manoeuvres** take two-wheelers. A metric that means nothing there, as understeer, is null.

**Settings.** `vehicles.assists_default.balance`, live. `NetVehicleRules` goes to 0..=63.

**Tests.** `tests/lean.rs`, 22 of them; the motorbike joins the cases of `tests/net.rs`, `tests/lod.rs`,
`tests/planner.rs`, `tests/capabilities.rs`, `tests/wheels.rs` (the crowd at 1, 4 and 14 workers), `tests/wheels_alloc.rs` and the
manoeuvres; `a_lossy_link_never_corrects_a_rider_far` and `a_rider_learns_of_a_fall` in `euc_gameplay_net`; benches
`bench_motorbike_full` and `bench_motorbike_reduced`.

**Done when.** The 14 conditions of `reviews/veh10-ruling.md`.

| What | Measured | Bound |
|---|---|---|
| Standing for 60 s, level | 0.00 degrees, no creep | 1 degree, 1 cm a minute |
| The same on 20 degrees | 0.54 degrees, 2.1 mm in all; its state rounded on every tick 5.2 mm | the same |
| Full steer and flips, 5 to 35 m/s, Full and Reduced, slabs, rolling ground, terrain: off the aim after 1.5 s | 2.5 degrees | 3 degrees |
| The same: sideslip then; the deepest lean | 7.0 degrees; 45.0 degrees | 10 degrees; no fall |
| Opposite steer first, from 7 m/s | 15.6 degrees at 7 m/s, 3.8 to 4.8 from 20 m/s | there is one |
| Couple off, 10 and 15 m/s turns and flips | hold | hold |
| 0 to 100 km/h; the front wheel off the ground | 4.05 s; 0.22 s | 4.0 s within 5 %; 0.3 s |
| 100 to 0 km/h; the rear wheel off the ground | 44.8 m; 0.03 s | 45 m within 5 %; 0.3 s |
| Steady cornering | 1.036 g at 44.7 degrees | 1.0 g at 45, within 5 % |
| 36 braked turns on the road | none falls; 17.3 degrees of sideslip | 20 degrees |
| The same on ice | none falls or passes 45 degrees | fallen within 0.5 s of 45 degrees |
| Kick of 200 N s, standing and at 15 m/s | back within 1 degree in 1.5 s, 12.3 and 3.5 degrees at most | 1 degree |
| Kick of 800 N s; a wall at 20 m/s | one `RiderEjected`; one, with 20.1 m/s | one |
| One second rounded on every tick | 6.2 mm, 0.03 degrees | 5 cm, 0.5 degrees |
| Two seconds of `predict_path`, seven grounds | 0.53 m | 1 m |
| `capabilities` against riding | within 8.3 % | 10 % |
| VEH-17's loop, 100 ms there and back, 2 % lost, 10 s and 180 m with bends | one correction, 2.6 mm | reported |
| Full step; Reduced step (Xeon at 2.3 GHz, shared, 4 virtual processors, release) | 4.6 µs; 2.1 µs | 15 µs; 3 µs |
| A net state on road, in a shift | 22 and 24 bytes; crawling 23 and 25 | 48 |
| Allocations in 200 steps | 0 | 0 |
| The 151 traces of the car and the cart | byte identical | the same |

**Differences from the plan.**
- **Tyres that brake slip along too**, so they need more slip for the same push across. Without that the rider steered too
  little under full braking: from 35 m/s on rolling ground the motorbike slid ever further sideways.
- **The couple reads the ground's normal** under each wheel. On 20 degrees it leaned by 2.7 degrees without.
- **A two-wheeler that crawls has a net form of its own** (Behaviour 9). Its rider never quite rests, so its motion fell
  between the steps of the drift and of the bends, and rounded on every tick it crept 0.54 m in a minute.
- **A description's front wheel comes first**, ahead of the rear one; one the other way round is refused.
- The example motorbike's collider was wide enough to scrape in a turn. A loaded collider is not checked for that.

Still open:
- The blind feel test needs people: not run.
- The couple still carries a part of a steady turn: the 1.04 g is 0.05 g over what the lean alone calls for.
- A clutch let in from neutral on ice in a turn slides the rear out.
- Nothing pedals a bicycle: out of scope. It rolls, leans and brakes.
- Rider animation goes by `lean_rad` and `fallen`; the ragdoll and who sits where are gameplay's (GAME-15).
- Its wheels can be damaged by kerbs and landings (VEH-19), and the example has no damage components.
- **Two-wheelers need ticks of 60 Hz.** At 30 Hz the motorbike overshot to 54 degrees of lean and fell in a braked turn at
  10 m/s; 60 and 120 Hz are fine (Decision Maker's runs).
- `stand_up_vehicle` leaves it at rest over the world, also on a ferry that moves (VEH-20).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh10-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** Task slicing step 14; Two-wheelers, boats and aircraft.

### VEH-11 AI interface and tuning panel data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-09 | done |

**Scope.** `capabilities` and `predict_path` for AI drivers (within 1 m over 2 s), and the `vehicles_*` tools with
`run_manoeuvre`; the panel itself is a world-editor WP. Ruling: `reviews/veh11-ruling.md`.

**How it works.**

1. **`predict_path`** (`src/planner.rs`) runs `step_vehicle` at Reduced on a free rigid body that is integrated as physics
   does it, the gyroscopic term and the way gravity is shared among substeps included. It gives a pose for each input and
   allocates nothing when `out` has room. Collisions, other vehicles and what the chassis scrapes are not predicted.
2. **One tick or two.** `ctx.dt` is one tick or two. A two-tick input is one step only where the simulation would pair
   ticks too (`pairs`), off dynamic ground, and while no tyre slides (skid under 0.9); otherwise it is two steps, with the
   gear asked for in the first.
3. **On what moves.** The body that more than half of the grounded wheels stand on carries the vehicle, by the rule that
   `carrier_motion` has: a dynamic one no lighter than the vehicle, or a kinematic one. It is taken to go on with its
   speed, and with its turn about gravity but not its tilt; the vehicle is stepped in its frame. The path is good for as
   long as the vehicle stays on that body and the body goes on as it did.
4. **`predict_vehicle`** does this for a vehicle in a world, by its `VehicleRules` if it has some. A Reduced one between
   the two ticks of a step is first given the half that waits. It is false for a vehicle that no step moves: Kinematic,
   followed, held or without a body.
5. **`capabilities(model, damage, grip)`** (`src/capabilities.rs`) settles the loads of the wheels against the
   acceleration they allow, with the tyres' load sensitivity, the differentials, the brakes' share and the air.
   `max_lateral_g` is at a speed at which the air does not count. `min_turn_radius_m` is `None` for a vehicle that cannot
   turn to both sides.
6. **Tools** (`src/agent_surface.rs`, feature `tools`): the module spec's table. A manoeuvre (`src/manoeuvre`) drives with
   the bot and the ground of the handling tests, which include the same file. The drive ends once the vehicle lies on its
   side, has been off the ground for a second or is 3.7 km away, and what it had not come to is null.
7. **Extreme descriptions.** One that validates may still overflow. The step's limits (`within`, `src/wheels.rs`) take
   bounds that are no numbers without a panic, and the step drops what is not finite, as before.

A caller spreads its predictions over ticks: one of two seconds is some 25 Full steps' worth.

**Tests.** `tests/planner.rs` (19, one of them the whole battery, ignored), `tests/capabilities.rs` (8),
`tests/wheels_alloc.rs`, eight in `src/manoeuvre`, one in `src/agent_surface.rs`, and `euc_engine_mcp/tests/vehicles.rs`
(14), which goes through sessions. Two of `src/manoeuvre` set each number of the car and the cart in turn to eight
extremes, then step and predict, and drive with one of the eight. All 151 files of traces that the handling tests write are the same to the byte
as before the package.

The error of a path after 2 s against the Full simulation, for 280 cases: car and cart, on slabs, rolling ground, ice,
strips of ice and road, and a loose slab, at 0, 10, 20 and 35 m/s, with 7 changes of input.

| What | In one-tick steps | In two-tick steps | Bound |
|---|---|---|---|
| The median case | 6 mm, 0.01 degrees | 8 mm, 0.01 degrees | 1 m |
| Furthest: the car lock to lock on strips of ice, 72 km/h | 0.53 m, 2.9 degrees | 0.53 m, 3.0 degrees | 1 m |
| Next: the car at full throttle on strips of ice, 126 km/h | 0.42 m | 0.43 m | 1 m |
| Most turned: the cart lock to lock on strips of ice, 72 km/h | 0.15 m, 11.7 degrees | the same | reported |
| Damaged: burst tyre, bent steering, dead engine | 0.11 m | 0.65 m | 1 m |
| A Reduced car, from either tick of its step | 0.04 m | the same | 1 m |
| On a truck, a turning truck, a lift, a turntable, dynamic or kinematic | 0.15 m | the same | 0.2 m |
| On a raft that rocks | 1.03 m, 6.5 degrees | the same | reported |
| On a truck that brakes, which no prediction knows | 5.98 m | the same | reported |
| Tumbling through the air | 16 mm, 3 degrees | the same | 0.1 m, 5 degrees |

| What | Measured | Bound |
|---|---|---|
| `capabilities` against driving: car, car on ice, cart, worn engine with bent steering, burst tyre | 6.2 % off at most | 10 % |
| The same: acceleration with a burst rear tyre, where the stability assist closes the throttle | **20.9 % too much** (2 % without the assists) | 10 % |
| 2 s in 60 steps of two ticks | **237 µs** | 40 µs; 80 hard |
| 2 s in 120 steps of one tick | 462 µs | reported |
| `capabilities` | 21 µs | reported |
| Allocations of a path with room in `out` | 0 | 0 |

Times are from a shared cloud machine with 4 virtual processors.

**Differences from the plan the ruling approved.**
- A two-tick step is also split where a tyre slides. With it the two misses the ruling names are gone.
- `vehicles_run_manoeuvre` takes a `session`, to name a model that `vehicles_tune` changed, and a `radius_m`.
- `vehicles_spawn` takes `heading_deg` in place of a rotation.
- A patch of `vehicles_tune` also changes elements of a list by their number. By the letter of a JSON merge patch one tyre
  could only be changed by sending every axle.
- **A session's snapshot now holds its physics** (`euc_engine_mcp/src/sessions.rs`). It held components alone, and no
  component gives a body its speed back, so any session with physics went on differently after `session_restore`. The
  ruling asks that a restore while an input is held repeats to the last bit. A restore to before there was physics
  empties it.

Still open:
- The time is over the hard limit, as an open miss for VER-20. A Reduced step takes 3.7 µs here, against its own row's 2.
- A snapshot does not hold the models, so a restore does not undo `vehicles_tune`; its `inverse` does.

**Done when.** The conditions of `reviews/veh11-ruling.md`.

**Spec.** Task slicing steps 12 and 13.

### VEH-12 Damage states

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-07, VEH-09 | done |

**Scope.** Damage that changes how a vehicle drives, from crashes and from the game, with fire, explosion and repair.
The body's deformation is DEST-11's; looks, the blast and injury are the game's. Ruling: `reviews/veh12-ruling.md`.

**How it works.**

1. **State.** `VehicleDamage`, a component of every vehicle whose description names damage components: a share of
   health for each, the phase (`Whole`, `Burning`, `Exploded`), the ticks it has burnt, the side its steering was
   struck on and a hash of the component list. A reloaded model with the same list keeps the damage; another list
   starts whole.
2. **Effects.** `DamageEffects::of(desc, damage)` is pure and the only thing the step reads, through
   `VehicleStepContext`. It goes by health rounded to a byte, so a server and a client that was sent the bytes step
   alike. The byte is 0 only at zero health and 255 only at full.

   | Part | What damage does |
   |---|---|
   | Engine | torque in proportion down to `function_at_zero`; dead, it does not idle or restart and drags through the clutch |
   | Steering | lock in proportion; the wheels point up to `misalign_rad` to the side that was struck |
   | Tyre | whole until zero health, then burst: rolls on `rim_radius_m` with `rim_rolling_resistance` and `function_at_zero` of its grip |
   | Wheel | its brake in proportion; at zero it is lost: no contact, no brake, and nothing from its axle's anti-roll bar |
   | Fuel tank | at zero, with `can_burn`, it catches fire and explodes after `explode_after_s` |

3. **Where health goes.** `vehicles.damage` runs after `vehicles.telemetry`. An impact takes (impulse less
   `impulse_threshold`) times `damage_per_impulse`, evenly less out to `reach_m` from the component, times
   `vehicles.impact_damage_scale`. `damage_vehicle` is the game's way in and shares that function.
   `VehicleSettings::takes_damage` switches all of it off for a client.
4. **Repair.** `repair_vehicle` makes everything whole. If a tyre or a wheel comes back it first places the chassis
   where its springs carry it, and refuses, changing nothing, a vehicle that lies on its side, is in the air, has no
   ground under a wheel or no room.
5. **Fidelity.** A burst tyre, a lost wheel or a dead engine takes a vehicle off its path (to Reduced, under the change
   budget) and keeps it off. Without a path a wreck that stood for a second gives its body up as any other does. A
   change of radius ends a step of two ticks.
6. **Events.** `ComponentDamaged`, `TyreBurst`, `CaughtFire`, `Destroyed`, each once. An explosion takes all health,
   leaves the engine dead whatever its description says, and raises `Destroyed` alone.
7. **On the wire.** `VehicleDamageNetState`: a mask as wide as the component count, a byte with the side and the phase,
   and a byte for each damaged component. The example car is 2 bytes whole. Unknown bits, trailing bytes and a full
   health under a set bit are refused. The burn timer is not sent.

**In physics.** An `Impact`'s `point` is now the middle of the contact, weighted by impulse. It was the deepest corner,
so a car that hit a wall head on was damaged on one side.

**Settings.** `vehicles.impact_damage_scale` (1.0, live).

**Tests.** `tests/damage.rs` (25, one of them on the in-house detection, from PHYS-09d), a fuzz target for the net state, `tests/lod_alloc.rs` with damaged and burning cars
among the 150, `bench_car_damaged`, and `tests/physics.rs` for the impact's point.

**Done when.** The ruling's fifteen criteria hold.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh12-ruling.md` and
`reviews/veh16-ruling.md`, on the merge check that the pull request must pass on the merged tree. Every dependency is
`done`.

| What | Measured | Bound |
|---|---|---|
| An undamaged vehicle, four drives, before and after this change | the same bits | the same |
| Pull at health 1, 0.5 and 0.25 in gears 2 to 6 | within 0.6 % of the by-hand figure | |
| Braking with 0, 0.5 and 0.9 of the wheels' health gone | within 0.1 % of the by-hand figure | |
| Coasting on four rims | 0.939 m/s², 0.926 by hand | |
| At the ABS limit on four burst tyres of 0.4 grip | 4.03 m/s², at most 4.14 by hand; whole 9.85, at most 10.19 | |
| Bent steering, half its health gone | 0.0534 rad/s of yaw, 0.0567 by hand; 0.0531 with the assists on | |
| A burst front tyre, stability assist on and off | 0.0044 rad/s towards it coasting, 0.046 away from it at the ABS limit | the signs |
| A tyre burst or a wheel lost on flat ground away from joints, parked and at 30 m/s, Full and Reduced, either tick of a pair | no energy gained | none |
| After a repair | at most 5.9 mm off its height, 0.11 m/s upright | 2 cm, 0.3 m/s |
| Predicted for a second with damage, and with a burst on the way | 4.6 mm, 0.027 degrees | 5 cm, 0.5 degrees |
| Allocations on a tick without a change, damaged and burning cars among the 150 | 0 | 0 |
| A Full step, undamaged, five runs of each in turn | 8.94 to 9.00 µs; 9.02 to 9.55 before | at most 2 % more |
| A Reduced step | 3.59 to 3.64 µs; 3.59 to 3.63 before | at most 2 % more |
| A Full step with a bent steering, a worn engine and a burst tyre | 7.9 to 8.1 µs | stated |

Times are from a shared cloud machine with 4 virtual processors, with a test run beside them.

**A 15 m/s crash into a wall** takes the engine to 0.35 of its health, the front tyres to 0.25 and 0.61, and the
steering to 0.36; the rear tyres and the fuel tank keep all of theirs. On the right corner alone the left front tyre
keeps its health too.

**Differences from the ruling.**
- The example car's tyres reach 1.8 m, not about 1.5: at 1.5 a head-on crash just missed the far front tyre.
- A repair also refuses a vehicle in the air. Without that it was put down on the ground below.
- The room for a promoted wreck is checked where it will lie, not where it starts, and 0.1 m higher for a lost wheel:
  its chassis lies on the ground.
- One existing test changed: in `tests/telemetry.rs` the example car now wrecks its engine when it hits the wall, so the
  sound of the engine runs down after the crash instead of idling on.

Still open:
- **A lost front wheel at speed on terrain stops the car dead and throws it up.** The bare corner of the chassis catches
  on the ground's inner edges, as a plain box of its size does (16.0 to 5.3 m/s in one tick): on a height field one tick
  takes 6.6 m/s off a car at 10 m/s, 12.7 at 20 and 15.9 at 30, it goes up at up to 3.8 m/s, and the blow damages it
  further. Joints between flat slabs do it too. A lost rear wheel and burst tyres are fine (at most 0.35 m/s in a tick).
  Only games that give wheels health meet it. PHYS-09d mends it on the in-house detection (0.15 m/s at most in a tick,
  `a_lost_front_wheel_does_not_stop_a_car_dead`), which becomes the default with PHYS-11.
- A car that lost a wheel lies on a corner of its chassis and crawls about 6 mm/s, since its other wheels hold it only
  against the ground they stand on and its chassis is left to physics' friction. It sleeps after a second all the same (VEH-18).
- Rotor has health and no effect until its model exists. A hull has one since VEH-13.
- A burst over the network, while the driver's client runs its ticks again, is VEH-17's test.

**Spec.** What to build, 13; Task slicing, 11.

### VEH-13 Boats

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | VEH-09, ENV-02 | done |

**Scope.** A hull floats, planes and is driven on `WaterQuery`. The outline's other parts are packages of their own:
400 vehicles (VEH-23), pursuit (VEH-24, VEH-29, VEH-30) and the launch vehicle list (VEH-25, VEH-27). The plan was approved by the Decision Maker
with 16 conditions before the code (`reviews/veh13-ruling.md`).

**How it works** (`src/hull.rs`).

1. **Where the water comes from.** `VehicleStepContext::water` is an `Option<StepWater>`: a `&dyn WaterQuery`, the tick it is
   asked at and gravity. In a world the plugin takes the `WaterWorld` resource; where that has no water, it is dry. Without a
   `WaterWorld` there is a flat sea at `VehicleWater::sea_level_m`, 0 unless the game says otherwise; `None` is no water. A
   `WaterWorld` that ticks at another rate than physics is asked at the last of its own ticks that has begun. Only the plugin
   knows `WaterWorld`; the step knows the trait.
2. **Which tick.** A step from tick `t` reads the water as it is at `t`: in `vehicles.simulate`, in `VehicleStepper`, in every
   step of a predicted path, and once for both ticks of a Reduced step. `VehicleWater::tick` is the game's tick where that is
   not physics' own count. `euc_gameplay_net` writes it before each step on the server, in a prediction and in a re-simulation.
3. **Buoyancy.** Each point is an upright column with `position` at its middle: it is dry until water reaches `height_m / 2`
   under that and full at `height_m / 2` over it. Its push is 1,000 kg/m3 times gravity times the volume under water.
4. **Drag** by each point's speed through the water and its share of the hull under it. `linear_drag` and `quadratic_drag` are
   totals for the whole hull along the keel, `side_drag` times as much across it, `heave_drag` against rising and sinking.
   A point wholly under water rises and sinks against the drag along the keel.
5. **All pushes at once.** What the points, the rudder and the lift do depends on the motion they change, so the step
   solves the hull's motion at its end with all of them together (six equations in `f64`). No push turns a motion round,
   64 points hold no harder than 8, and at rest the water carries the weight exactly. Every number is held finite.
   `validate` refuses a hull whose parts are over 1 km from its origin or whose points are over 1 km tall or 1,000,000 m3.
6. **The water's own speed** is held to `MAX_WATER_MPS`, 10 m/s, along the surface and apart from that up and down. A level moved
   in 0 ticks lifts a hull by its height and not by its speed.
7. **Planing.** Over `planing_speed_mps` ahead, each point gets the lift of the area it lies on the water with, by
   the part of the speed's square that is over it and by how much of the point is under. The lift is square to the motion at
   the end of the step, so it turns the motion and never adds to it. The boat rises and drags less.
8. **Propeller and rudder.** The engine turns the propeller, whose load goes with the square of its speed and is the engine's
   torque at the redline, where the thrust is `max_thrust_n`. Thrust times the propeller's speed through the water is
   never more than the engine's power at that moment, damage included. **A held brake drives a boat astern**, at `astern_share`; a car's
   only holds it. No throttle and no brake is no thrust. The thrust turns with the rudder, and `rudder_area_m2` steers a boat that coasts.
   Out of the water neither works and the engine races. A hull without an engine is
   pushed by the throttle itself, and with no shaft its power has no limit. The assists
   for wheels do not reach the propeller.
9. **A hull on another class.** The engine of a car with a hull drives its wheels, and its propeller turns with it,
   astern in reverse gear. The propeller does not load that engine, so wheels and propeller may each take its full power.
10. **Damage.** The `Hull` component's function is the share of its buoyancy a hull keeps. The example boat sinks at 0 health. A
    repair rights an overturned boat at its waterline, or refuses where there is no water to float on.
11. **At a distance.** A Kinematic boat follows its path at the height and trim it floats at. A Reduced one runs the same
    step on every tick: a hull never takes the two-tick step, whose calm test knows wheels only.
12. **Rest.** A hull that touches water does not sleep, since water moves without telling physics: moored boats cost
    their step. One on dry land sleeps, and wakes on the tick water reaches it.
13. **Network.** The state on the wire does not change. `sea_level_m` is in `agreement_hash`, so two sides with another sea
    do not predict a vehicle.
14. **What others read.** `VehicleTelemetry` gained `immersed`, `rudder_rad` and `thrust_n`. `VehicleModel::waterline_m` says
    where still water stands. `capabilities` gives a boat's top speed and how hard it pulls away and goes astern; its cornering is 0
    and its circle `None`, because the ground's grip gives neither. `docs/guide/water.md` has "A boat in ten lines".

**Changed from the plan.** `propeller_rpm` is not in the telemetry: `engine_rpm` and `thrust_n` say it. The example boat's hull and
thrust were tuned to its targets.

**Tests** (`tests/hull.rs` where nothing else is named), with their bounds written before the code.

| What | Bound | Measured |
|---|---|---|
| Still water, five boats (example, 64 points, loaded, light, wide), on Earth and in moon gravity: the settled origin against `waterline_m` | 2 cm | under 0.1 mm |
| The same, dropped: settled; out of the water twice | 10 s; never | 0.6 to 1.1 s; never (moon: up to 3.3 s) |
| Swell of 1 m at 8 s: the height against the waterline on the surface | 15 cm | 2 mm |
| Example boat's top speed, 0 to 40 km/h | 60 km/h, 6 s, 5 % | 60.6 km/h, 6.00 s |
| Thrust times speed, ahead, astern, at half throttle, with a worn engine and in a car that swims; hulls of 2,720, 8,000 and 20,000 N | the engine's 74.9 kW | 42 kW, and 75.0 where the limit holds |
| Draught at top speed, of the draught at rest | 70 % | 43 % |
| 10 s at top speed: heave, pitch; 30 s of course after a knock at the rudder | 5 cm, 2 degrees; 2 degrees | 0.4 mm, 0.005 degrees; 0.1 |
| 8 against 64 points: top speed | 2 % | 0.4 % |
| Full rudder at 40 km/h: half round, heel, the way it is steered | 8 s, 25 degrees | 4.9 s, 2.5 degrees |
| Let go at 5, 15 and 30 m/s, pitched by up to 10 degrees, with lifts up to 40 times the example's and little drag: energy gained | 0.1 % | none |
| Neither throttle nor brake for 60 s | 5 cm | 6 mm, as it settles |
| With a 1.5 m/s river after 30 s | 5 % | 3.6 % |
| A lake moved up 3 m in 0 ticks: the hull's speed upwards in a tick | 1 m/s | 0.82 |
| Righted from a heel of 40 degrees; sinks at 0 hull health, floats at half; on dry land it falls or sleeps, and wakes for the water | | holds |
| Full throttle in a wind sea for 60 s | finite, upright | 13 degrees of heel at most |
| Hulls with extreme volumes, places, drags, thrusts and lifts, on a swell and on a lake | finite, or refused by name | holds |
| 0 against 4 workers; again from a snapshot | same bits | holds |
| From its net state, 1 s | 5 cm, 10 hard | 7.5 mm |
| `predict_path` over 2 s on swell | 1 m | under 1 mm |
| Kinematic, Reduced, Full and back, on still water and 1 m of swell | 2 cm, 0.2 m/s | 9 mm, 0.05 m/s |
| Over the network on swell, 100 ms round trip, 10 % of packets lost (`euc_gameplay_net/tests/vehicle_boat.rs`) | corrections under 10 cm | one of 1 cm in 13 s |
| The same after the server's boat is pushed 40 cm: 11 ticks run again | at most 3 corrections | 1, then 0.3 mm apart |
| The same with the client's swell 0.2 radians late, to show that the test sees it | | a correction on every tick |
| Allocations a tick (`tests/wheels_alloc.rs`) | 0 | 0 |
| Every wheeled trace of the handling tests | same bytes | 151 of 151 |

| Cost, on a shared cloud machine | Budget | Measured |
|---|---|---|
| `bench_boat`: 64 points on an ocean of 8 waves, Full | 12 µs, 20 hard | 10.8 µs (Reduced the same) |
| `bench_boat_8_points`: the example boat | | 2.5 µs |
| `bench_boat_kinematic`: the example boat on its path | (a car: 0.2 µs, 0.3 hard) | 0.27 µs |

Not in it: spray and wake (VFX), haul by the wake of another boat, sails, submarines, `vehicles_run_manoeuvre` for boats (it still refuses them).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-26): `reviews/veh13-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** Two-wheelers, boats and aircraft; Task slicing step 10.

### VEH-23 400 vehicles in a city

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-09, VEH-18 | done |

**Scope.** `bench_city_traffic_400`: 48 Full, 150 Reduced and 202 Kinematic vehicles on a height field and on a mesh, driving along and with a
player who jumps, in 0.5 ms a tick (1.0 hard) with 4 workers, and what it takes to get there. No allocation in a steady tick; the split holds.

**How it works.** The step was already spread over the workers. What this package makes cheaper is the serial work round it:

1. `vehicles.chassis`, `vehicles.lod` and `vehicles.telemetry` read all they need of a vehicle with one query, where each used to
   ask the world up to ten times for each vehicle. `vehicles.lod` decides from what it read, and looks again only at a vehicle it changes.
2. `vehicles.follow` moves a vehicle that already follows its path in place, by one query. The rest (new on its path,
   just given one, without a velocity yet) go the longer way through the same function, `go`.
3. `vehicles.simulate` puts entities in order before it collects what their steps need, not after: those records are 4 kB each.

No result changes. The review ran the old code and the new through the same 3,180 ticks of 120 cars and motorbikes, with 0, 3 and 4
workers: paths taken and given, components removed, vehicles stepped from outside, despawned and spawned, models removed and
reloaded, teleports and crippling damage. Every tick's world and physics hash and all 1,674 events in order are the same. Boats and
an outside `VehicleStepper` were not in it. The traces of the handling tests are the same too, but they reach neither
`vehicles.follow` nor `vehicles.lod`.

**Tests.** The stream of traffic (`tests/support/traffic.rs`) takes its size: `SANDBOX` is P4's 150 cars, `CITY` P5's 400 in 20 lanes.

| What | Bound | Measured |
|---|---|---|
| `tests/lod_alloc.rs`, 400 cars, some damaged and one burning: allocations of the vehicles' systems in 240 ticks without a change. The job pool's own are not counted, as in VEH-09 | 0 | 0 |
| The same: 48 Full and 150 Reduced on each of those ticks, at most 4 waiting to give their body up | holds | holds |
| Reduced cars that step every other tick, driving along (the bench) | | 150 of 150 |
| Every trace of the handling tests | same bytes | 151 of 151 |

| `bench_city_traffic_400`, 4 workers, all vehicle systems, 3 runs | Before | Now | Budget |
|---|---|---|---|
| Height field, driving along: mean | 0.95 ms | **0.75 to 0.81 ms** | 0.5, 1.0 hard |
| Mesh, driving along: mean | 1.01 to 1.07 | **0.78 to 0.90** | 0.5, 1.0 hard |
| Height field, the player jumps 120 m every 40 ticks: mean | 1.41 to 1.43 | **1.12 to 1.19** | 0.5, **1.0 hard** |
| Mesh, the player jumps: mean | 1.56 to 1.67 | **1.25 to 1.32** | 0.5, **1.0 hard** |
| Worst tick, driving along; jumping | | 0.94 to 1.70; 1.42 to 1.86 | **1.0 hard** |
| 1 worker, driving along: mean, height field; mesh | 1.06; 1.16 to 1.18 | 0.84 to 0.89; 0.89 to 0.95 | |

"Now" includes `vehicles.damage` (5 to 6 µs), which "Before" did not time. Both are from a shared cloud machine (Xeon at 2.3 GHz, 4 virtual
processors, load average 1.3 for "Now"), whose speed changes from hour to hour: earlier runs of the new code gave 0.83 to 0.92 ms driving along.

**Misses, none loosened.** VER-20 has the run on the reference machine, and VEH-26 what is left to do.

- The 0.5 ms target is missed everywhere, by 0.25 to 0.4 ms driving along.
- The hard limit holds on average driving along. It is missed on average while the player jumps, and by the worst tick in nearly every run.
- **The workers are asleep when the step begins.** With 4 workers the step alone is 1.9 to 2.3 times as fast as with none, where four separate copies
  of the program at once get at least 3.4 times the work done on the same machine. The first jobs of the first four threads begin some 35, 70, 110 and
  135 µs after the call: the pool parks between ticks (KERN-11e).
- Serial work in `vehicles.simulate` is about 65 µs for physics' first query of the tick, 100 for collecting and 40 for applying; the
  other systems take about 190.

**Review.** Approved for `done` by the Decision Maker with six fixes, all in: `reviews/veh23-ruling.md`. `done` holds on the merge check
that the pull request must pass on the merged tree.

**Spec.** Performance budgets; Verification.

### VEH-24 Pursuit: follow and get ahead

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-11, VEH-25 | done |

**Goal.** Whoever drives a chaser (a police car, a rival, a guard on a motorbike) asks one function for the `VehicleInput` that follows another vehicle or gets ahead of it, for any wheeled
description, without a tuning of its own. Boxing in and stopping are VEH-29. Approved with conditions by the Decision Maker (`reviews/veh24-ruling.md`); this section has them in it.

**Not in it.** Who gives chase, with how many and how hard, sirens, search and roadblocks (POP-07 and the game); perception (BEH-05), the driver task and its request (BEH-12), routes (NAV-06); an agent
tool, turning in three points in a narrow way, boats, mounts and aircraft. No system, and nothing that writes `VehicleInput` into a world: gameplay does that (GAME-19). No new crate edge.

**Read first.** `src/input.rs`, `src/capabilities.rs`, `src/manoeuvre/rig.rs` (a driver's hands and gear shifts; it stays as it is, the traces depend on it), `src/assists.rs`, `src/lean.rs`, NAV-06's `RoutePoint`.

**Interface.** `src/pursuit.rs`, plain functions on plain data, so a server, a client and a tool give the same answer. `pursue(&Pursuit<'_>, &mut PursuitState, dt) -> VehicleInput`.

- `Pursuit`: a `Chaser` (its description, its `VehicleCapabilities`, `ChassisKinematics`, `gear` and `shifting` as `VehicleTelemetry` has them), a `Quarry` (a `Body` and `seen_s_ago`: what the
  chaser knows, not what is true), a `PursuitGoal`, the corridor, the neighbours and the `PursuitTuning`.
- `Body { motion, half_extents_m }` is a box, for the quarry and for each neighbour. A neighbour that is clear above or below is left out.
- `PursuitGoal` has `Follow` and `GetAhead`, with VEH-29 `Box` and `Stop`, and is `#[non_exhaustive]`.
- The corridor is a list of points of the middle of the way, each with its half width, in the order of travel, from at or behind the chaser. Its end is a place to stop, unless the quarry is nearer. Where it
  is too narrow to pass, the chaser waits behind. No points: it may drive anywhere. Of a long corridor the driver sees 48 stretches at a time, 4 of them behind it.
- `PursuitState` is a component that `VehiclesPlugin` registers, so snapshots hold it; it is not replicated. `is_stuck()` and `has_lost()` tell the caller to find another way or to get off.
- `PursuitTuning`: every field is public, defaulted and brought into range. `gap_m` 5, `gap_s` 1.0, `side_gap_m` 0.6, `share_of_grip` 0.8 (for driving; to avoid a hit it may use all its brakes), `forgets_s` 3, `look_s` 0.6,
  `stuck_mps` 1, `stuck_s` 1, `back_out_s` 1.2.
- `drive_towards(&Chaser, point, speed_mps, &PursuitTuning) -> VehicleInput` is its lower half, without state: what turns behaviour's `DriveRequest` into an input.
- `able` costs about 21 µs. The caller keeps it, and renews it on damage, on a change of ground or twice a second.

**How it works.**

1. **Where the quarry will be.** Its place is carried on by its speed and turn for as long as it was not seen, up to `forgets_s`; past that the chaser drives to where that ends and stops there.
2. **The place to be.** Follow: behind it by `gap_m` and `gap_s` of its speed. Get ahead: past it on the side with more room, up to 2.5 `side_gap_m` clear of it where there is room, then in front, on its line. It gives the pass up, and drops back,
   while something comes the other way that it would meet before it is back in line. One chaser at a time.
3. **Steering.** Pure pursuit to a point `look_s` ahead on the way there, and no nearer than the vehicle is long. Speeds are chosen with `share_of_grip` of what holds; the steering may use all of it, so that something
   is left to correct with. In a bend that needs a tighter turn than the way has, it runs wide, and slows down. A two-wheeler's steer asks for the same bend.
4. **Speed.** The fastest from which it can still brake to the quarry's speed at that place, if the quarry brakes at 10 m/s², and to what each bend of the corridor allows. The brake and the throttle never together.
5. **Keeping clear** of the neighbours, the quarry and the corridor's edges. Everything is placed along a line and beside it: the corridor, or the quarry's own line where there is none. What the chaser meets before
   it could stop takes up a piece of the width at the time when they meet; it goes to the nearest free place beside those pieces, and brakes where it cannot get there in time. It does not steer into what is beside
   it, and whoever is behind gives way. It minds the 12 it meets soonest.
6. **Gears.** By road speed for a manual gearbox; out of neutral, and out of reverse once it has backed out.
7. **Stuck.** Slower than `stuck_mps` for `stuck_s` with the throttle down, no faster by the end of it, and wanting more than twice `stuck_mps`: it backs out for `back_out_s` with the wheels the other way, or waits if it has no reverse.

**Tests.** `tests/pursuit.rs` and, at the limits, `tests/pursuit_ways.rs`. Both tyre models, flat slabs, the example car as quarry on the brush with its assists on, unless said. The gap is between the nearest ends of the two boxes.

| What | Bound |
|---|---|
| Follow, quarry at 20 m/s, 60 m behind, chaser at 20 m/s; then from rest | caught up in 10 s; 20 s. Then within 3 m of the asked gap, straight and in a slalom, no contact |
| The same at Reduced, and on rolling ground | within 5 m, no contact |
| Hatchback, sports car, SUV, truck, motorbike and bicycle as chaser, at 0.6 of the slower one's top speed | caught up in 15 s, truck 25, bicycle 40; within 5 m; no contact, fall or roll |
| Each of those: the quarry brakes with all it has, from that speed; the car also from 30 m/s | no contact |
| The cart, which has no engine | finite input, holds its line, brakes; no chase asked |
| Steady Follow on the straight for 20 s | steer moves under 0.05 a tick; at most one change between throttle and brake a second |
| Get ahead, quarry at 15 m/s, from 15 m behind, way 10 m wide | in front in 8 s and for 5 s after; no contact; both on the way |
| The same, way 4 m wide | stays behind, no contact |
| Bend of 90 degrees, 15 m radius in the middle, 8 m wide, walls, entered at 20 m/s | no wall touched; never under 9 m/s |
| The same bend given as one sharp corner | no wall touched; speed reported |
| Quarry passes the other way at 15 m/s, open ground | chaser within 20 degrees of its course in 8 s |
| Quarry stands; quarry reverses at the chaser at 3 m/s | stops at the gap; the chaser is never the one that drives into it |
| Unseen for 1 s in a bend; never seen again | gap back in 5 s; stands within 3 m of where the carried-on way ends |
| Nose against a wall, quarry behind | car under way in 6 s, in a forward gear; motorbike waits and says it is stuck |
| Ice, with `able` at 0.2; then dry to ice with `able` renewed after 0.5 s | sideslip under 15 degrees, no contact |
| A neighbour on a bridge 6 m above | same input to the bit |
| Everything moved 150 km from the origin | the same input within 1e-3 |
| Half a metre beside the line of a quarry that goes straight on, all seven wheeled examples from 3 to 30 m/s | after 10 s: steer moves under 0.05 a tick, within 0.3 m of the line |
| A bend of 60 m radius 150 m long, and ways that wind at 30 and 15 m; left and right; car, truck, motorbike; way 7.8 m wide | every corner on the way |
| Get ahead in left and right bends of 40, 80 and 160 m, quarry at 8 and 12 m/s, open and on ways 10 and 14 m wide; past one that is driven in a bend and a slalom | no contact, on the way; at least 140 of the 180 pass |
| A quarry that crawls at 0.2 to 2 m/s; a start from rest on ice | never stuck, never in reverse |
| The end of the way, from 8 and 15 m/s, both goals | the nose stops before it, by 3 m at most |
| Another comes at 12 m/s, up to 1.5 m beside the chaser's line; open and on ways 10 and 14 m wide | no contact, on the way |
| Three followers abreast and loose, ways 8, 10 and 12 m wide, straight and in bends | no contact, on the way |
| A wreck on its line, with a quarry that goes straight on | 0.1 m clear; back at its gap |
| A. Behind a quarry that has stopped, from where Follow leaves it, then to get ahead; five vehicles, open and on ways 10 and 16 m wide | in front in 20 s, no contact |
| From rest, 0.7 to 8 m behind something that stands, both goals; car, truck, motorbike | past it, or it says that it is stuck within `stuck_s` and a second of standing; no contact |
| B. Get ahead on a road of two lanes with another that comes the other way; 240 runs | no contact; at least 200 in front, and those back in lane |
| C. Follow behind a neighbour that brakes at 4, 6 or 8 m/s², from 15 and 20 m behind, ways 4.4, 6 and 7 m wide; all seven wheeled examples, 126 runs | no contact |
| Beside another that comes over, on a way 6 m wide; giving a pass up from beside the quarry, oncoming from 40 m | drops back, no contact |
| Another crosses its way; 144 runs | hits at most 10: a floor, not a promise |
| Unseen for 2.8 s in a bend of 40 m | within 0.5 m of where it would be had it seen it |
| A manual gearbox to 25 m/s and down to 4 | up and down without hunting |
| Nose at a wall and another at its tail | stays, and says that it is stuck |
| `share_of_grip` 0.4 against 0.8 | under three quarters as hard, across and in braking |
| A way of 401 points | never slows for what it does not see yet; stops at its end |
| Extremes and NaN in every number, then a good tick | finite and in range; the good tick is as if the bad one had not been. NaN in the chaser: brake, wheels straight. In a neighbour: left out. In the quarry: as unseen |
| Twice, and from a serialised state halfway | same bits |
| Allocations; a call with 8 neighbours and 32 points | 0; 1 µs, 3 hard |

A miss is reported with its number, never loosened. A bound that proves impossible on paper goes back to the Decision Maker first.

**Change.** `src/pursuit.rs` (new), `src/lib.rs`, `src/plugin.rs`, `tests/pursuit.rs` (new), rows in `tests/bench.rs` and `tests/wheels_alloc.rs`; the module spec's AI interface; `progress.md`.

**Built.** As above. Every bound is met but the time of a call. Where the brush and the Magic Formula differ, the worse of the two is given.

| What | Measured |
|---|---|
| Follow, caught up from 20 m/s; from rest | 5.7 s; 13.0 s, then within 2.9 m |
| At Reduced; on rolling ground | 5.4; 5.3 s |
| Hatchback, sports car, SUV; truck; motorbike; bicycle: caught up | 6.0, 2.9, 5.7; 10.9; 11.1; 17.2 s |
| The quarry brakes with all it has: the nearest, from 0.6 of the top speed | car 4.95 (30 m/s), hatchback 5.06, sports car 4.73, SUV 3.70, truck 4.50, motorbike 1.56, bicycle 4.64 m |
| Steady hands, all examples and speeds | 0.001 a tick, 0.05 m off its line |
| Get ahead: 10 m wide; 4 m | in front after 4.7 s, 1.07 m clear, stays 9.0 m ahead; stays behind |
| Get ahead in bends (brush) | 162 of 180 in front at the end, 0.67 m clear at the nearest; past one that is driven 0.33 m |
| Long and winding bends | 1.03 m from the edge at the nearest |
| Bend of 15 m between walls: round; one corner | 2.51 m from a wall, 9.2 m/s at least; 0.34 m, 5.3 m/s |
| A quarry that passes the other way | on its course 2.7 s after, sideslip 16 degrees |
| It stands; it backs | the chaser stands at 4.21 to 4.43 m, and stays there |
| Unseen for 1 s in a bend; for 2.8 s; for good | the gap is never 3 m off; 0.18 m off; stands 0.26 m off |
| Nose against a wall; the motorbike | under way after 3.6 s; waits and says so |
| Ice; dry to ice | sideslip 0.3 degrees, 14.8 m at the nearest |
| The end of the way | 0.06 to 0.61 m before it |
| A. From behind a quarry that has stopped; from nearer | in front after 3.7 to 10.1 s; past it, but the motorbike from 2 m and less, which stands and says so |
| B. Two lanes with oncoming traffic | 0 of 240 touch, 240 in front |
| C. Behind traffic that brakes | 0 of 126 touch |
| Another comes over beside it; a pass given up | 0.02 m (SUV) and 0.20 m (truck) clear at the least; 0.09 m (truck). With the other from 30 m the truck touches it |
| Another crosses its way | 8 of 144 hit |
| Oncoming; three followers; a wreck | 0.58; 0.51; 0.59 m clear at the least |
| A call with 8 neighbours and 32 points | **1.57 µs** to follow, **2.38** to get ahead: over the target of 1, under the 3 of the hard limit; 0 allocations. On a shared cloud machine |

The first review asked for ten fixes and the second for three more, A to C above (`reviews/veh24-ruling.md`). Then parts of the driver were broken on purpose, one at a time, 22 ways: late feet behind something, late feet at the end
of a way, yielding to what is beside and for how long, keeping clear of the quarry in a pass given up, no pass with something oncoming, back on its line after a pass, nose first and not swinging out from a standstill, stuck while
something holds it, narrower when slow, a rider's own answer time, all the grip for steering, its own bend beside the line, the two limits of being stuck, side drift of others, slip in a bend, passing wide, how slanted it changes
over, minding more than one, and the edges of what is beside it. Each of them fails a test. Four parts that no test noticed did nothing and were removed.

**Known limits.** They are VEH-30: some traffic that crosses, an oncoming vehicle with no free lane, a way that narrows during a pass, Follow begun beside or in front of the quarry.

**Differences from the plan.**

- Both vehicles of a test stand in one world and so on one tyre model: on the Magic Formula the quarry is on it too, and not on the brush.
- Contact is judged by the two boxes on the level, 5 cm apart at the least, which is stricter than a contact of physics.
- The slalom is as hard across at every speed: 0.12 of the lock at 20 m/s, by the square of the speed at others. With 0.12 at 33 m/s the quarry itself slides.
- The quarry of the bend, of the pass the other way and of the one that backs is a body that moves as told, for the chaser alone is under test.
- He steers by how the vehicle turns too, not by its axles alone: in the bend it ran 2.5 m wide without.

**Done when.** Each bound has its test, the specs and `progress.md` agree, the Decision Maker has reviewed the code, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-29 Pursuit: box in and stop

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-24 | done |

**Goal.** Several chasers hold a vehicle between them until it stands, or one pushes it off its way. `reviews/veh24-ruling.md`, conditions 6, 7, 11 and 12.

**Scope.** `PursuitGoal::Box(BoxSlot)` (ahead, behind, left, right) and `PursuitGoal::Stop`; `box_slots(quarry, chasers, out)`, which gives the four nearest chasers a slot and the rest none, reads the last
assignment from `out` and changes it only to save more than 2 m; `slot: Option<BoxSlot>` on a neighbour, for those that box it in do not keep clear of each other; `most_ram_mps` 4 in `PursuitTuning`, the closing speed
of a push, 0 for no touch. A two-wheeler asked for either keeps alongside and never rams.

**Tests.** Random steering: up to 0.3 of the lock, held 0.4 to 1.6 s. Success of Stop is a sideslip over 60 degrees or under 3 m/s, never the heading, and the quarry alone must succeed in 0 of 20.

| What | Bound |
|---|---|
| Stop, car on car at 15 m/s, assists on, 20 seeds | 14 of 20 in 20 s |
| The same with the quarry's ESC and counter-steer off | 17 of 20 |
| Stop at 25 m/s, assists off, hands up to 0.08 of the lock; hands up to 0.3; assists on | 16 of 20; reported; reported |
| A quarry that holds straight; SUV, sports car and truck as chaser | reported |
| Closing speed across at the first touch of each push: Stop at 15 m/s; in the box the chaser's own part, against the quarry's course 0.6 s before | at most `most_ram_mps` plus 1 m/s |
| The whole closing speed in the box; two chasers that meet | floors: a tenth over 5 m/s and none over 9; a fifth over 5 and none over 15 |
| Bends of 40, 80 and 160 m on ways 8, 10 and 14 m wide, 8 to 15 m/s, left and right, quarry driven along them; 54 runs each | Stop: none leaves the way until the quarry stands. Box: at most 3 leave it, by 1 m at most, and 40 held |
| The quarry forwards, backing and against the way, a chaser in each of the four places | it does not steer for another |
| `box_slots` with 8 chasers | 1.5 µs |
| Box, four example cars round a hatchback at full throttle that steers at random, from 15 m/s, each within 3 m of its slot | under 1 m/s in 15 s and held 5 s, 18 of 20 |
| The same, all from 15 to 25 m behind | the same in 30 s, 16 of 20 |
| An equal car as quarry, from behind; three cars; a way too narrow for the side slots | reported; the side cars fall in behind, no wall touched |

**How it works.** `src/pursuit/close_in.rs`.

1. **From afar**, on open ground and more than 9 m behind its place, the chaser drives to where the quarry will be, not along its line, which swings with each of its turns.
2. **A slot.** It comes up to 1.8 m off its place, or 2 m beside it, and once it is within 3 m of the place it leans on the quarry: from the sides gently, from behind to a touch, and ahead with 2 m/s less and then with all its brakes.
3. **Stop.** It comes up with its nose 0.6 m past the tail and half a metre beside it, and then steers across it for 2.5 s. If that does not spin the quarry it comes up again.
4. **Sideways** it asks for at most `most_ram_mps`. What it touches with it does not keep clear of, nor of the others that have a slot. Where no way is given it uses all of its grip.
5. **Without a touch** (a two-wheeler, or `most_ram_mps` 0) it passes the quarry as Get ahead does, as far as its place.

**Results.** `tests/pursuit_box.rs`, 2026-12-26, 20 seeds each. A push is a touch after half a second without one.

| What | Result |
|---|---|
| Stop at 15 m/s, assists on; ESC and counter-steer off | 17 of 20; 18 of 20; the quarry alone 0; fastest push 3.2 and 4.0 m/s |
| Stop at 25 m/s, assists off, calm hands; hands up to 0.3 | 20 of 20, alone 0; 20 of 20, but alone too, so that one says nothing |
| Stop at 25 m/s, assists on | 7 of 20, alone 0; fastest 9.6 m/s |
| Holds straight; SUV, sports car, truck; the Magic Formula tyres, 15 m/s | after 7.7 s; 18, 18, 13; 18 of 20; the truck's fastest push 7.6 m/s |

| Box | Held | Pushes over 5 m/s, fastest | Own part | Mates over 5 m/s, fastest |
|---|---|---|---|---|
| From beside | 20 of 20 | 0 of 71, 2.8 | 1.4 | 0 of 45, 2.3 |
| From behind | 17 of 20 | 9 of 145, 7.7 | 4.1 | 15 of 99, 14.0 |
| An equal car, from beside; from behind | 20; 7 | 0 of 80, 2.8; 25 of 127, 11.4 | 1.6; 5.5 | 0 of 57, 1.9; 12 of 80, 8.9 |
| Three cars, from beside; from behind | 18; 7 | 2 of 64, 8.9; 17 of 135, 11.0 | 4.7; 5.5 | 1 of 41, 5.1; 6 of 71, 7.0 |
| Magic Formula tyres, from beside; from behind | 20; 14 | 0 of 70, 2.8; 7 of 139, 8.3 | 1.4; 4.7 | 0 of 46, 2.3; 13 of 106, 9.2 |

| What | Result |
|---|---|
| Bends | Stop: 0 of 54 off the way until the quarry stands, 2 after. Box: 3 of 54, by 0.5 m at most, 43 held |
| Ways 5 and 6.4 m wide | the side cars fall in behind, no wall touched |
| Motorbike, and a car with `most_ram_mps` 0, all five goals, from 15 m behind and in front, quarry in a slalom | no contact |
| A call with 8 neighbours and 32 points; `box_slots` with 8 | 1.7 µs, 0 allocations; 0.7 µs |

**Large samples**, 2026-12-28, release, on both physics steps, with VEH-32. The results above are of 20 seeds and 54 runs, and are on the lucky side. "Before" is of 1000 seeds and 432 runs, "now" of 1600 fresh seeds (10000 to 10799 and 11000 to 11799) and of the same 432 runs, the 54 at eight speeds up to 0.42 m/s apart; the two numbers are the engine's step and Rapier's.

| What | Bound | Before | Now | |
|---|---|---|---|---|
| Held from behind | 16 of 20, 80 % | 67.1 %; 69.9 % | 85.6 %; 84.4 % | met |
| Pushes over 5 m/s | a tenth | 10.2 %; 10.0 % | 4.4 %; 4.4 % | met |
| Pushes at 9 m/s or over | none | 1.2 %; 1.1 % | 0.1 %; 0.1 %, at most 15.3 | **missed** |
| Own part over 5 m/s | was none; 1 in 100 runs, on 3,000 or more | 1.0 % of pushes, at most 9.6 | 18 in 3,000 other runs, at most 14.3 in these | the old one **missed**, the new one met |
| Mates over 5 m/s | 1 in 8 | 9.7 %; 10.4 % | 6.4 %; 6.5 % | met |
| Mates at 9 m/s or over | was none; 1 in 100 runs, on 3,000 or more | 0.4 % of meetings, at most 40.7 | 18 in 3,000 other runs, at most 17.6 in these | the old one **missed**, the new one met |
| Held from beside, 200 seeds | 18 of 20 | all, no push over 2.8 m/s | 100 of 100, the same | met |
| Bends, Box: leave their way | 3 of 54, 5.6 % | 18; 31 of 432 | 3; 13 of 432 | met |
| Bends, Box: by over 1 m | was none; 1 in 100 runs, none by over 1.5 m | 1; 0 | 2; 0, at most 1.10 m | the old one **missed**, the new one met |
| Bends, Box: held | 40 of 54, 74 % | 338; 344 of 432 | 354; 362 of 432 | met |
| Bends, Stop: leaves before the quarry stands | none | none | none | met |

"None" cannot be asked of runs like these, for every larger sample finds one more, so three bounds are rates now, by the Decision Maker (`reviews/veh32-ruling.md`). The tests have limits of their own, which find a chase that got worse and are not the bounds; they are in that ruling. The ones before: `reviews/phys72-pursuit-limits-ruling.md`.

**Large samples of Stop**, 2026-12-28, release, 400 seeds, on both steps (VEH-33):

| What | Bound | Engine's step | Rapier's step | |
|---|---|---|---|---|
| 15 m/s: assists on; ESC and counter-steer off | 14 and 17 of 20 | 95 %; 94 % | 94.5 %; 93.5 % | met |
| 25 m/s, assists off, calm hands; assists on | 16 of 20; reported | 98.5 %; 42.5 % | 98.5 %; 41.5 % | met |
| The quarry alone | 0 of 20 | 0; with ESC and counter-steer off 1 of 1,360 seeds, no. 1139 | the same | met in its 20 seeds |
| 15 m/s, SUV, sports car, truck; other tyres | reported | 94, 95.5, 56 %; 94 % | 94, 96, 56 %; 94 % | |
| Closing speed at 15 m/s | at most 5 m/s | over it in 5 of 800 runs, at most 6.3 | the same | **missed** |

The chaser's own part of a push at 15 m/s was at most 4.7 m/s, with a truck (counted with the assists on, and on 540 other seeds with them off), so the pushes over 5 m/s are the quarry's swerves. The tests judge 60 seeds of each by limits of their own (`reviews/veh33-ruling.md`).

**Differences from the plan**, all by the Decision Maker's review (`reviews/veh24-ruling.md`). A chaser leans on the quarry as soon as it is in its own place, not once every other is near its own: waiting for all, 0 or 1 of 20 from behind
were held. `share_of_grip` does not count for a chaser that touches on open ground. The bound on the closing speed in the box is on the chaser's own part: the quarry swerves into some of them. Stop at 25 m/s with the assists off is asked
with calm hands, for with the others the quarry spins by itself. What is left is VEH-30's.

**Change.** `src/pursuit.rs`, `src/pursuit/close_in.rs` (new), `src/schema.rs`, `tests/pursuit_box.rs` (new), `tests/pursuit.rs`, rows in `tests/bench.rs` and `tests/wheels_alloc.rs`.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-30 Pursuit: the known limits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-24, VEH-29 | done |

**Goal.** What the reviews of VEH-24 and VEH-29 found and left for later is handled, or said where a caller reads it. The Decision Maker set the bounds before the work (`reviews/veh24-ruling.md`).

**Tests.** `tests/pursuit_limits.rs`; the rows for mates and the truck in `tests/pursuit_box.rs`; the times in `tests/bench.rs`. Brush tyres on the level; the quarry and the others are bodies that go as they are told. Distances are from middle to middle.

| What | Bound | Before | Now |
|---|---|---|---|
| Another crosses at 60 m at 4 to 16 m/s; car, sports car, SUV, truck and motorbike at 10, 15 and 20 m/s, open and on a way 10 m wide; 960 runs | no contact; of those at 10 and 15 m/s, 95 % within 5 m of the gap after 30 s | 73 hit | 0; 640 of 640 |
| VEH-24's 144 runs with crossing traffic | no contact | 8 hit | 0 |
| Get ahead where a way 10 m wide narrows to 4 or 5 m; 8 to 15 m/s, 288 runs | no contact, on the way, at least 100 in front | 18, 60, 235 | 0, 0, 158 |
| Get ahead at 12, 20 and 25 m/s, open and on ways 7, 8 and 10 m wide, past one that weaves by up to 1 m; 240 runs | on the way, at most 2 contacts, at least 120 in front | 48 off, 12, 127 | 0 off, 1, 128 |
| The same past one that weaves by 1.5 m; 96 runs | reported | – | 0 off, 9 contacts, 26 in front |
| Another comes at 12 m/s where there is no room for two | its own speed at the contact at most 1 m/s; no contact, and says that it is stuck, if the other brakes | 6 to 9 m/s; most hit | at most 1.0; 0 |
| Follow begun beside the quarry or in front of it, 8 to 25 m/s, open and on a way 10 m wide; 308 runs | no contact, on the way, at its gap in 25 s, a truck in 40 | 237 hit | 0; all |
| The same 10 or 20 m in front in the quarry's lane, on ways 7, 8 and 10 m wide; car, 36 runs | the same | – | 0; all |
| Chasers that meet while they box a quarry in from behind | at most 1 in 8 over 5 m/s, none over 9; still 16 of 20 held | 15 of 99, 14.0 | 8 of 94, 7.9; 17 held; on large samples see VEH-29 |
| Own part of the truck's pushes | at most `most_ram_mps` plus 1 m/s | 3.7 | 3.7 |
| A call with 49 points and 20 neighbours; with 400 and 40; every goal | 4.5 µs; 7 µs | 6.6; 11.2 | 3.8; 5.8 |

20 seeds are too few to judge a box by: VEH-29 has the large samples, in which the bounds on the fastest contact, on the own part and on 16 of 20 held are missed (VEH-32). The times are for traffic that goes the same way.

**How.** It lets pass what crosses, or goes first where it is clear by then. It passes only where the way is wide enough for as long as the pass takes, beside a quarry that swings. The faster it goes, the more gently it goes aside.
It stands for what comes where there is no way round. Told to follow from beside the quarry, it drops back beside it first.

**Limits that stay**, said in the rustdoc: an equal car, or a quarry with three cars round it, is seldom held from behind (6 and 7 of 20 in 30 s; with VEH-32 about half, and three in four), for a chaser that is no faster catches it only through its turns. Round the equal car the chasers also hit each other harder than they did: 13 of 85 contacts over 5 m/s, at most 16.9 (VEH-29: 12 of 80, at most 8.9); a chaser in front of its quarry on a way too narrow
to be passed on is hit, and is to be told to get ahead; turning round on a way is VEH-31.

**Change.** `src/pursuit.rs`, `tests/pursuit_limits.rs` (new), `tests/pursuit.rs`, `tests/pursuit_ways.rs`, `tests/pursuit_box.rs`, `tests/bench.rs`.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-31 Pursuit: turning round on a way

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-30 | done |

**Goal.** A chaser whose quarry turned round comes round on its way too, alone and with others. The caller gives it the way in the other order.

**Tests.** Bounds by the Decision Maker (`reviews/veh24-ruling.md`).

| What | Bound | Before | Now |
|---|---|---|---|
| Alone, from 0, 8 and 15 m/s; car, SUV and motorbike on ways 7, 10 and 14 m wide, truck on 10 and 14 m | round in 15 s, the truck in 25; no corner off the way | 22 of 27 leave it, and every truck, by up to 19 m | none leaves it; car, SUV and motorbike round in 2.9 to 10.0 s, the truck in 10.0 to 24.3 s, and about 26 s from some other starts |
| Four that box a quarry in, on ways 10 and 14 m wide; 16 runs | off the way by 1 m at most; no contact between chasers over 9 m/s | 11 of 16 leave it, by up to 31 m | 0.00 m by their own driving; at most 4.3 m/s. In 2 runs the quarry shoves the one at its side off, by 3.9 and 5.9 m, and goes further off itself |
| The same four, 30 s: of the runs in which the quarry gets away, all are round in at least 9 of 10; in 2 of 16 at most one is over 1 m off, by 6.5 m at most | as said | 9 of 10, by 26 s | 10 of 10, by 25 s; those 2 |
| On a way that begins 0 or 10 m behind it, from 0 and 15 m/s | no corner off the way, round in 15 s, the truck in 26 | up to 10.1 m off | none leaves it |
| Shut in with 1 m free at each end, told of it or not | says that it is stuck | never | after 6 to 16 s |
| A motorbike with a car or a wall that it is told of 2 to 7 m ahead, from 0 and 5 m/s | no contact | hits it at 2.2 m/s | 0.06 m left at least; it says that it is stuck, or goes by |
| Beyond the bounds: in a bend of 40 m from standing at 100 to 260 degrees to the way, up to 1.5 m aside, on 8 m, the truck on 12 m; 120 runs | no corner further off than at the start, round in 30 s | – | all |

**Large samples of the four that come round**, 2026-12-28, release, 400 runs, the 16 with the quarry's turn begun up to 2.4 s later, on both steps (VEH-33):

| What | Bound | Engine's step | Rapier's step | |
|---|---|---|---|---|
| Off the way by over 1 m by their own driving | none | 2 | 3 | **missed** |
| Off by over 1 m | 2 of 16, 12.5 % | 18 % | 18 % | **missed** |
| By how much | at most 6.5 m | 7 are over | 12 are over | **missed** |
| All round, where the quarry gets away | 9 of 10 | 154 of 171, 90 % | 155 of 172, 90 % | met by a hair |
| Chasers that meet at over 9 m/s | none | 0 | 0 | met |

It hangs on when the turn begins. With turns up to 0.5 s later 8 % are off by over 1 m, 1 run of 800 goes badly, and 89 and 84 % are all round. In 1,280 fresh runs a step 2 of all met at over 9 m/s. The misses stand as recorded: VEH-32 counts them again after its change and may not make them worse, and says what happened where one left the way by itself.

**The road of that test was too short** (VEH-32). It began 100 m behind the start. The quarry fled past its end with the chasers after it, and that was counted as off the way: most of the runs above that left it by themselves. On a road that begins 400 m behind, the same 400 runs, before and after VEH-32:

| What | Bound | Engine's step | Rapier's step | |
|---|---|---|---|---|
| Off the way by over 1 m by their own driving | none | 1, 1 | 2, 1 | **missed** |
| Off by over 1 m | 2 of 16, 12.5 % | 61, 61 | 65, 66 | **missed** |
| By over 6.5 m | none | 5, 5 | 11, 9 | **missed** |
| All round, where the quarry gets away | 9 of 10 | 70 of 83, 67 of 81 | 67 of 81, 62 of 78 | **missed**; met since VEH-34 |
| Chasers that meet at over 9 m/s | none | 1, 2 | 4, 1 | **missed** |

The one that leaves the way by itself (14 m wide, 12 m/s, the turn after 2.9 s) is shoved 6 m off together with the quarry, and goes 1.2 m further as it turns back. In 1,280 fresh runs a step the counts before and after are within two standard errors of each other.

In bends (`stays_on_its_way_in_bends`) 44 of 54 now hold the quarry, 41 before, and 3 leave their way by at most 0.56 m, 1 by 0.29 before. Over 432 runs 6.4 % leave their way and 80.7 % hold (VEH-29, Large samples). A call as it turns takes 2 to 4 µs.

**How.** A chaser whose nose points against its way slows down beside the edge that it turns away from. It then goes round with its wheels at the stop, ahead and back by turns, and stops each time before a corner leaves the way or meets something. Beside an edge or a wreck where it cannot swing it goes straight first.
A two-wheeler goes on until its circle fits. Something that it was not told of and that holds it makes it change after `stuck_s`. One that gets no further round for 5 s says that it is stuck, and goes on trying.
Two that turn beside each other end nose to nose, so whoever is further on goes first. Before it begins, a chaser waits up to about 2.5 s for anything near it and further on that does not point along the way, a wreck, oncoming traffic and the quarry too. One that already turns does not wait, and two that are exactly level both go. A chaser reckons that a mate ahead of it on the way slows down as the quarry does. Since VEH-34 one that waits drives on where there is room, and one that is shut in may go over the edge a little.

**Limits that stay.** A quarry that turns off the way takes with it whoever holds that side; the two are locked together. On a way that is not about 1 m wider than the vehicle is long, the vehicle leaves it by what is missing.

**Change.** `src/pursuit.rs`, `src/pursuit/turns.rs` (new), `tests/pursuit_turns.rs` (new), `tests/pursuit_box.rs`, `tests/pursuit.rs`, `tests/bench.rs`, `tests/support/chase.rs`.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-32 Pursuit: hold more from behind

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-31 | review |

**Goal.** The bounds of VEH-29 and VEH-30 that large samples showed to be missed. Filed by `reviews/phys72-pursuit-limits-ruling.md`.

**Scope.** Four that come from behind hold two in three, where four in five are asked. Find why the others get away, and why chasers meet at up to 40 m/s. In bends one in sixteen leaves its way. After the change count VEH-33's samples again: none of its misses may be worse by more than two standard errors. Say what happened in the runs of `come_round_with_the_quarry` in which a chaser left the way by over 1 m by its own driving; if the cause is another than this package's, file one.

**Tests.** 400 seeds from behind and 432 runs in bends, on both physics steps: 80 % held; an own part over `most_ram_mps` plus 1 m/s in none; no contact between chasers at 9 m/s or over; at most 5.6 % off their way, none by over 1 m. A bound that proves impossible comes back. The limits in `tests/pursuit_box.rs` are then set anew from the new rates.

**Built.** The place ahead was the weak one: once a chaser was properly in front, it stayed. Two things kept it from getting there.

- All steered along the quarry's straight line while it turned, and so were late with every turn. The one ahead now steers with its bend all the time, and those beside it until they lean on it: then they press straight.
- One beside the quarry's front corner took itself to be in front of it, braked, and was wedged between the quarry and the mate at that side. Now it drives on until it is in front.

Held from behind on seeds 0 to 399, looked at once: 338 and 333 of 400, for 269 and 280 before; no own part over 5 m/s, for 27 and 33. An SUV held 177 of 200, for 149; three cars 76 of 100, for 57; round an equal car 48 of 100, for 38. A truck never catches the hatchback from behind, before or after, so its runs say nothing. Chasers met at up to 40.7 m/s before, and at up to 17.6 in 3,200 runs now. The two looked at are a lost one that comes back past the others 12 to 16 m/s faster than they go.

Tried, and left out: other weights for the place ahead and other rules for changing places (fewer held); a shorter lead from afar (fewer); steering with the bend while leaning (fewer); a mate at the side that gives way (no change); more or less room as it passes and cuts in (fewer or the same); a cap on how fast a lost one passes the others (9 meetings at 9 m/s or over for 18 in 3,000 runs, which may be chance).

The rates are under VEH-29 and VEH-31, the limits of the tests in `reviews/veh32-ruling.md`. That not all come round is VEH-34's.

**Change.** `src/pursuit.rs`, `src/pursuit/close_in.rs`, `tests/pursuit_box.rs`, `tests/support/chase.rs`.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-34 Pursuit: all come round

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-32 | review |

**Goal.** Where the quarry turns round and gets away, all four chasers are round within 30 s in 9 of 10 runs. Now it is 79 to 84 %. Filed by `reviews/veh32-ruling.md`.

**Scope.** First find out whether the others come round later or are held by something: the same runs for 45 s. Then mend it, or bring the bound back with the reason.

**Tests.** `come_round_with_the_quarry` with 400 runs on both physics steps, on the longer road. No other count of that test gets worse by more than two standard errors.

**Built.** They were held, not late: of three that were not round by 30 s, two were not by 45 either. Two that turned side by side on a 10 m way locked nose to nose across it, or one waited right beside another that turned and was in its way.

- One that waits, with its nose still against the way, drives on from the other at up to 3 m/s and turns further along, where enough of the way is left.
- One shut in for 2.5 s with another across the way beside it may go over the edge, aiming for no more than 0.5 m. It cannot tell another chaser from a wreck that stands askew.
- One that drives at over 1 m/s and comes no further round, beside another that also drives, backs off. Two leaned on each other flank to flank and drove 202 m off the beginning of the way.

Two versions failed a check, and no limit was moved. The first, with the first rule alone, had all round in 96 % of runs at two speeds; on eight fresh blocks at other speeds it was 87 %, 255 of 294. The third rule first began at 2 m/s, and a pair of SUVs got 37.9 m before the beginning of the way at 1.9 m/s, as they had before this package (36.7 m).

Eight unseen blocks, both speeds of the test 0.58 to 1.03 m/s higher, 1,280 runs a step, on the two steps:

| What | Limit a block of 160 | Engine's step | Rapier's step |
|---|---|---|---|
| All round, where the quarry gets away: 9 of 10 asked | at most 3 not | 114 of 120, 95 % | 142 of 151, 94 % |
| Goes badly | at most 11 | 35 | 33 |
| Off the way by over 1 m by their own driving | at most 3 | 1 | 1 |
| Chasers that meet at over 9 m/s | at most 6 | 11 | 3 |
| Pushed off by over 1 m | at most 40 | 186 | 198 |

No block broke a limit. On the first eight, part of which the tuning used, all are round in 146 of 153 and 180 of 194. The code before had 209 of 258 and 232 of 278 there (82 %), so the quarry got away about one and a half times as often. SUVs as chasers, 160 runs on the engine's step with the final code: 29 of 30 all round, for 46 of 52; motorbikes 45 of 49, for 41 of 49; nothing else worse.

Two side by side (`two_come_round_where_the_way_begins`), 120 pairs of cars and of SUVs from 0, 4 and 8 m/s, on the engine's step: pairs of which one is never round in 45 s went from 6 to 0 for the car and from 14 to 0 for the SUV. In return an SUV is over the edge by more than 1 m in 2 of 120, by 1.7 m at most, for none before; on Rapier's step in 4 of 120, for 4 before.

Tried, and left out: waits of 5, 8 and 12 s before it turns after all (no better); one of a locked pair that turns back (no better). One that has driven on for 5 s says for a moment that it is stuck though nothing shuts it in.

In debug the tests of `pursuit_box` took about 80 CPU minutes a physics step; since BUILD-52 it is about 6. What is left is VEH-35's.

`waits_for_one_that_is_further_on` (`tests/pursuit.rs`) pinned the old rule, that one always waits. It now asks that it drives on where there is room, and that it waits as before where there is not.

**Change.** `src/pursuit.rs`, `src/pursuit/turns.rs`, `tests/pursuit.rs`, `tests/pursuit_box.rs`, `tests/pursuit_turns.rs`.

**Spec.** Evolution path v1 (P5); population's law response.

### VEH-35 Pursuit: those that still do not come round cleanly

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-34 | review |

**Goal.** What VEH-34 found and did not cause. Filed by `reviews/veh34-ruling.md`. It blocks nothing.

**Scope.**

- Of 60 pairs of motorbikes side by side, 9 never both come round.
- SUVs as chasers in `come_round_with_the_quarry` leave the way by themselves in 21 of 160 runs, motorbikes in 17.
- On an 8 m way a car brushes a wreck that stands askew beside it in 3 of 15 places.

**Tests.** `pursuit_turns` and `come_round_with_the_quarry` on both physics steps, with the vehicles above. No count of VEH-34 gets worse by more than two standard errors.

**Built.**

*Motorbikes side by side.* Neither could back, and both began to turn at the same moment, nose to nose. The rule that one lets the other go first looked 2 m beyond their lengths, too little for two circles, and whoever waited fell behind as it braked and so no longer waited. One that cannot back now looks 2.5 radii of its turn for another that moves, and goes on waiting for it. On 1,600 pairs that no tuning used (ten speeds from 0.6 to 12.3 m/s, 1.1 to 3.2 m aside, both steps) 27 never both come round, for 124 before. In return a pair needs about 2.4 s longer on average, for one of them waits (measured before the rule was limited to those that move).

At first the rule held for what stands too, and left 2 of 1,600 on another set (5 now, 164 before). But a motorbike then drove far past two parked cars and touched one on its way back: `stops_before_what_is_ahead_as_it_drives_on` found it. What is left are pairs where one of the two stands as the other decides.

*Off the way by themselves.* They were not: the quarry shoved them off as it turned, while they braked and steered back as hard as they could. The test took bodies for apart from 0.03 m on, by their boxes. An SUV that is pushed is 0.04 m off by those and a leaning motorbike 0.26 m. It now asks the physics what touches, and 0 of 160 SUVs and 0 of 160 motorbikes leave by themselves, with the code before this package too. At five other speeds 14 of 800 motorbikes do on the engine's step and 6 on Rapier's (17 and 6 before). In the four of them that were looked at it had been shoved over the edge and came round from there, fell, or was told to turn about once more.

*A wreck askew beside it.* Within 0.05 m of it nothing kept a turning car from going on. It now has margins of 0.25, 0.1 and 0.04 m. Of 340 places on ways of 8 and 10 m, 1 brushes it as it turns, for 11 before (1 for 14 on Rapier's step). Ten nudge it at 0.54 m/s at most once they have come round, as they drive up to it: that is how any chaser stops behind what stands, and it stays. On the 8 m way 69 of 170 never come round there, for 65 before.

What cars and SUVs did under VEH-34 is no worse, old code against new on three other speeds, both steps, 960 runs each: not all round 6 of 107 for 5 of 111 (cars) and 17 of 213 for 12 of 215 (SUVs); goes badly 21 for 26 and 26 for 31. Two of them side by side, 680 pairs a kind and step: all come round, before and now.

`suvs_come_round_with_the_quarry` and `motorbikes_come_round_with_the_quarry` are new, and the test of the wreck has 110 places for 30. `PursuitState` has one more private field, so one saved before this does not load.

*Known limit.* On an 8 m way beside a wreck about four in ten never come round, before and now. There may be no room.

The limits, the blocks at speeds that nothing had used, of which none broke one, and the time of a call: `reviews/veh35-ruling.md`.

**Change.** `src/pursuit.rs`, `src/pursuit/turns.rs`, `tests/pursuit_box.rs`, `tests/pursuit_turns.rs`.

**Spec.** Evolution path v1 (P5).

### VEH-33 Pursuit: tests that do not hang on their seeds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-31 | review |

**Goal.** The other pursuit tests that judge by 16 or 20 runs may pass by luck too. Filed by `reviews/phys72-pursuit-limits-ruling.md`.

**Scope.** `spins_a_car_that_steers_at_random`, `spins_a_car_with_others` and `come_round_with_the_quarry`: 200 runs or more of each on both physics steps, the rates in the build spec, and limits that a chase as good as today's passes and a clearly worse one fails. A bound that is missed is written down as missed.

**Spec.** Evolution path v1 (P5).

**Built.** In `tests/pursuit_box.rs` the two that spin a car take 60 seeds and not 20, and `come_round_with_the_quarry` 160 runs and not 16. Before, one limit failed by chance in 3 % of changes that move bits, the fastest push in 10 to 14 %, and those of the four that come round in up to 57 %. Now all of them together do in 1 to 2 %, by reckoning. The limits, what they find and how they were checked on fresh seeds: `reviews/veh33-ruling.md`. The rates are under VEH-29 and VEH-31, with four bounds that are missed.

**Done when.** `cargo test -p euc_physics -p euc_vehicles --test pursuit_box` on both physics steps, and `cargo run -p xtask -- ci --affected --test-jobs 4`.

### VEH-25 The launch vehicle list: on four wheels and more

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-13 | done |

**Goal.** A designer or an agent who starts a vehicle finds one of its kind to start from, tuned to numbers written before it was
tuned. Seven neutral descriptions join the car (a saloon), the motorbike, the cart and the boat, which do not change: four here, three in
VEH-27. The plan is approved with conditions by the Decision Maker (`reviews/veh25-ruling.md`); this section has them in it.

| Description | What it is | Why it is in |
|---|---|---|
| `hatchback` | front-driven, 1,150 kg, 80 kW | the first with driven, steered wheels |
| `sports_car` | rear-driven, 1,400 kg, 300 kW, tyres of peak 1.2, downforce | the most power for its weight |
| `suv` | all four driven, 2,100 kg, 190 kW, long springs | drive split over axles, a high centre of mass |
| `truck` | a rigid lorry of 18 t loaded on three axles, two driven, 260 kW diesel | six wheels, ten times a car's weight |

Not in it: the truck's trailer and a light aircraft (VEH-15), a helicopter (unscheduled), meshes and sounds.

**Design targets, written before any was tuned.** From each class and from paper. A target is met within 5 %, on both tyre models and both
level grounds, as VEH-06's are.

| | Hatchback | Sports car | SUV | Truck |
|---|---|---|---|---|
| Away from rest | 0 to 100 km/h in 10.5 s | 0 to 100 in 4.2 s | 0 to 100 in 8.0 s | 0 to 80 in 28 s |
| Top speed, km/h, read after 70 s | 195 | 250, at the redline, after 45 s | 225 | 90, at the redline |
| Stop | 100 to 0 in 41 m | 100 to 0 in 34 m | 100 to 0 in 43 m | 80 to 0 in 37 m |
| Skid-pad, 40 m radius, begun at 0.6 g | 0.90 g | 1.10 g | 0.80 g | 0.58 g, begun at 0.35 g |
| Understeer on the brush; roll, degrees a g | 3.0; 4.5 | 1.5; 2.5 | 3.0; 5.5 | 3.0; 5.0 |
| Circle, up to | 0.8 g | 0.9 g | 0.7 g | 0.5 g |
| Slalom; eased | 18 m at 57 km/h; 54 | 18 m at 62; 59 | 18 m at 52; 49 | 36 m at 60, cones passed by 1.45 m; none |
| Step steer and turns, at | 80 km/h, 0.6 g | 80, 0.7 g | 80, 0.5 g | 60, 0.3 g |
| Straight for 60 s, at | 130 km/h | 130 | 130 | 80 |

**Bounds.** Every trace of VEH-06 with its bounds as they stand, at the speeds above, the 10 cm bump and the 1 m drop for the truck too. What is of the kind:

- **Truck, step steer**: 90 % within 0.45 s, overshoot 15 %, settled within 1.2 s. Its slide in a turn is under 5 degrees.
- **Truck, rollover**, in place of both dwells and the power slide: full steer in one tick held for 4 s, then the other way for 4 s, at 40, 60 and
  80 km/h, with the assists on and off, at grip 1.0 and 1.1, on both tyres: the least cosine of its roll is 0.9.
- **Power slide**: the hatchback and the SUV try the throttle, a lift, then the handbrake for up to 1 s. One of them passes 10 degrees and is
  caught within 3 s.
- **Truck, tilted seams**: its lowest slalom speed is at least 95 % of what it has at the same place driven straight, for the hill takes more than its 260 kW.
- **Truck, `max_lateral_g`** is compared on a circle of 80 m, begun at 0.45 g.

**For every example this package adds.** The description round-trips through RON and the cooked form; `capabilities` is within 10 % of what it does; `predict_path` is within
1 m over 2 s; changes of fidelity within 2 cm and 0.2 m/s; from its net state after 1 s under 5 cm; the same bits at any worker count and again from a snapshot; no
allocation in a steady tick; a Full step's cost is reported. No chassis box is nearer than 0.1 m to level ground at rest, for every wheeled
example. The 48 bytes of net state hold for the truck on one surface; 56, with six grounds under it, is accepted and in the budget table.

**Change.** `descs/*.vehicle.ron`, `src/examples.rs` (functions and `ALL`), `src/manoeuvre/rig.rs` and `tests/handling` (more than four wheels; what is a car's
becomes a field of `Vehicle`; the car's and the cart's 151 traces stay the same to the byte), a table of the examples in the module spec and the
tools' list of names. A field that is missing needs its own ruling. No constant in code.

**Review.** The targets are committed before the descriptions. A miss is reported with its number and never loosened. Judged on traces, not driven by a person.

**Built.** As above, but for what follows. `EUC_TRACES=<folder> cargo test --release -p euc_vehicles --test handling -- --ignored record`
writes the traces. The car's and the cart's 148 and their 78 of small changes are the same to the byte as before. Brush / Magic Formula, on slabs:

| | Hatchback | Sports car | SUV | Truck |
|---|---|---|---|---|
| Away from rest, s | 10.05 / 10.00 | 4.07 / 4.03 | 7.83 / 7.83 | 26.9 / 26.9 |
| Top speed, km/h | 192 / 192 | 249 / 249 | 221 / 221 | 89.8 / 89.8 |
| Stop, m | 41.4 / 40.4 | 32.8 / 32.3 | 43.8 / 43.3 | 37.1 / 36.7 |
| Skid-pad, g | 0.913 / 0.890 | 1.098 / 1.063 | 0.828 / 0.808 | 0.576 / 0.566 |
| Understeer, degrees a g | 2.92 / 2.90 | 1.50 / 1.32 | 2.92 / 2.89 | 3.05 / 2.92 |
| Roll, degrees a g | 4.48 / 4.48 | 2.40 / 2.40 | 5.29 / 5.28 | 4.78 / 4.78 |
| Slalom: nearest cone, m; lowest speed, % | 1.24 / 1.23; 95.4 / 95.4 | 1.19 / 1.17; 97.5 / 97.5 | 1.14 / 1.13; 96.6 / 96.8 | 1.68 / 1.66; 97.7 / 97.9 |
| Step steer: 90 %, s; overshoot, % | 0.16 / 0.16; 6.8 / 4.5 | 0.17 / 0.17; 4.5 / 3.8 | 0.12 / 0.12; 7.9 / 6.5 | 0.40 / 0.38; 4.2 / 4.3 |
| Braking in a turn on tilted seams: rise, % | 7.4 / 5.3 | 17.1 / 16.4 | 17.9 / 16.6 | 9.7 / 10.6 |
| Power slide, degrees; caught in, s | 18.7 / 20.2 by handbrake; 0.53 / 0.58 | 12.6 / 12.9 by throttle; 0.35 / 0.37 | 15.7 / 18.1 by handbrake; 0.47 / 0.53 | rollover: least cosine 0.998 |
| Full step; Reduced, µs, on a shared cloud machine | 7.7; 2.9 | 8.6; 3.6 | 12.4; 4.6 | 13.8; 4.1 |
| Net state, bytes | as the car | as the car | as the car | 41 to 43; 54 to 56 on six grounds |

**What misses.** None is loosened. All are accepted by the Decision Maker as reported (`reviews/veh25-ruling.md`); those of the first two rows are pinned in `missed` of `tests/handling/main.rs`.

| | Value | Bound |
|---|---|---|
| Hatchback, slalom over the road of tilted seams: lowest speed | 93.4 / 93.9 % | 95 % |
| SUV, the same | 94.8 / 94.8 % | 95 % |
| Hatchback and SUV, throttle lifted in a turn, with less grip, more speed or unsteady hands: the yaw rate still rises from 1 s to 1.5 s after | by at most 0.20 and 0.45 % | 0 |
| Sports car on the brush, the same turn, 5 % faster or with unsteady hands: yaw rate after 1.5 s | 105.8 and 106.1 % | 105 % |
| SUV on the Magic Formula with 10 % less grip: understeer moves by | 10.008 % | 10 % |
| Truck on the Magic Formula with 10 % less grip, and with 10 % more: understeer moves by | 15.3 and -10.4 % | 10 % |
| Truck on the brush with 10 % more grip: skid-pad over the grip moves by | -10.6 % | 10 % |

The first two are the trace that the car misses too (VEH-06), whose stability assist brakes a front wheel there; that it is the same here was not measured. The truck's understeer moves for
its tyres are soft for their load, as a lorry's are, so 0.5 g is near its limit once the grip is less. Its skid-pad with more grip is held by the stability
assist: 0.566 g with it, 0.618 without. A `stability_yaw_rad_s` of 0.06 cures that and breaks braking in a turn, 21 to 24 % against 20.

The SUV's Full step and the truck's are over the 10 µs of the budget table's car and within its 15. **The Reduced steps of the sports car, the SUV and the
truck are over the hard limit of 3 µs**, as the example car's is (3.8 on the same machine): an open miss for VER-20.

**Found on the way.**

- **A gear asked for as a shift ends was lost over the network.** `VehicleNetState` carried `Drivetrain::asked` only while a shift had time left, and the box
  takes the request one tick after. A correction in that tick dropped it, and the two sides drove on in different gears. It is carried now, in the shift's own
  bits, so nothing grows (`a_gear_asked_for_as_a_shift_ends_is_not_lost`).
- **The truck's stability assist** at the default 0.1 rad of sideslip holds it to 0.54 g. Its description asks for 0.15, which gives the 0.576 g it has without the assist.
- **The truck's centre of mass** is 1.17 m up, low for a loaded lorry, on purpose: it slides before it overturns, and the 0.998 above comes from that.
- **The sports car's tyres** have a peak of 1.24, not 1.2: they lose grip under load, and 1.10 g on the skid-pad needs it.
- **The cart's box** is 7 cm over the ground, as its description means it to be, so the check of 0.1 m asks 6 cm of it.
- The gears are spaced as a gearbox's are, with steps that narrow, or stay within 3 %, towards the top; the descriptions' numbers are rounded to three figures, and the values above are of those.

**Done** by delegated review (Decision Maker, 2026-12-26), its seven fixes in, on condition that `xtask ci --affected --test-jobs 4` passes on the merged
tree with cargo-deny and cargo-vet.

**Not checked.** Nobody has driven them. The step costs are one run on a shared machine.

**Spec.** Everything needed to be fully operational.

### VEH-27 The launch vehicle list: bicycle, speedboat, jet ski

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-25 | done |

**Goal.** VEH-25's, for three that are not on four wheels. Its plan is ruled with it.

| Description | What it is | Why it is in |
|---|---|---|
| `bicycle` | 14 kg with a rider of 75 kg; the legs are an `electric` engine without engine brake, over a gearbox | pedalling without code of its own |
| `speedboat` | 2,400 kg, 220 kW | a heavier, faster hull than the boat |
| `jet_ski` | 370 kg with a rider of 80 kg, 110 kW, steered by its jet alone | hardly steers without throttle |

Not in it: a rider who leans a jet ski.

| | Target (within 5 %) or bound |
|---|---|
| Bicycle: 0 to 30 km/h; top speed on the level | 8 s; 42 km/h |
| Bicycle: 30 to 0 km/h | 7.5 m, no wheel unloaded for over 0.3 s |
| Bicycle: full steer and flips at 4, 6, 8 and 11 m/s, Full and Reduced | no fall; within 3 degrees of the aim after 1.5 s; at least 0.45 g held at 8 and 11 m/s |
| Bicycle: circle at a crawl | at most 3 m in radius |
| Bicycle: stands for 60 s, level and on 10 degrees | within 1 degree and 1 cm |
| Bicycle: braked turns at 4, 6, 8 and 11 m/s, steer 0.3, 0.6, 1, brake 0.2, 0.5, 1 | no fall, sideslip under 20 degrees |
| Bicycle: a kick of 90 N s 0.4 m up | neither falls nor throws its rider |
| Speedboat: top speed; 0 to 60 km/h | 90 km/h; 6 s |
| Speedboat: half round from 60 km/h at full throttle and rudder, both sides | 9 s; heel under 25 degrees |
| Jet ski: top speed; 0 to 50 km/h | 95 km/h; 3.0 s |
| Jet ski: half round from 40 km/h at full throttle | 5 s; heel under 25 degrees |
| Jet ski: coasting, full rudder | at most 15 degrees round in 5 s |
| Both hulls | VEH-13's still water, heave, course, no-thrust and worker rows, and its wind sea: 60 s at full throttle, least cosine of the roll 0.5 |

What VEH-25 asks of every example holds here, but a hull's change of fidelity is judged by no jump over 2 cm in a tick, for a planing hull trims. The bicycle's description says that
its mass has the rider in it, that the rpm is the cadence and that some 550 W is a strong rider's sprint.

**Change.** Three descriptions, `src/examples.rs`, `tests/lean.rs`, `tests/hull.rs`.

**Built.** As above; no field was missing and no engine code changed but the list of examples. The bicycle is ridden on both tyre models.

| | Target or bound | Brush / Magic Formula, or both sides |
|---|---|---|
| Bicycle: 0 to 30 km/h; top speed | 8 s; 42 km/h | 8.20 / 8.20 s; 42.0 / 42.0 km/h |
| Bicycle: 30 to 0 km/h | 7.5 m; 0.3 s | 7.69 / 7.68 m; no wheel leaves the ground |
| Bicycle: full steer and flips at 29 speeds from 4 to 11 m/s, Full and Reduced | 3 degrees; 0.45 g from 8 m/s; no fall | within 3 degrees; 0.542 g at least |
| The same: the handlebars in a tick, once settled | 2 degrees | 0.32 degrees |
| Bicycle: circle at a crawl | 3 m | 2.33 m |
| Bicycle: braked turns, sideslip | 20 degrees | 11.9 / 12.8 degrees; none of 36 falls |
| Bicycle: stands for 60 s on 10 degrees | 1 degree, 1 cm | 0.2 degrees, 1.9 mm at the tested heading; the others hold since VEH-28 |
| Bicycle: kicks | no fall | leans 7.1 / 7.7 degrees at most, nobody thrown |
| Bicycle, VEH-10's rows: flips on rolling ground and terrain; a jump; a wall; left moving | as VEH-10's | hold |
| The same: braked turns on ice | fallen within 0.5 s of 45 degrees | none of 36 falls or is held up |
| The same: kerbs of 5 and 10 cm at 6 and 11 m/s | no fall | none; see below |
| Speedboat: top speed; 0 to 60 km/h | 90 km/h; 6 s | 90.0 km/h; 5.93 s |
| Speedboat: half round; heel | 9 s; 25 degrees | 9.10 s; 2.2 degrees |
| Jet ski: top speed; 0 to 50 km/h | 95 km/h; 3.0 s | 95.9 km/h; 2.97 s |
| Jet ski: half round; heel | 5 s; 25 degrees | 4.95 s; 6.8 degrees |
| Jet ski: coasting at full rudder, 5 s | 15 degrees | 0.0 degrees |
| Trim at rest: speedboat; jet ski | 0 to 3 degrees nose up | 0.6; 0.3 degrees |
| Wind sea, most heel: speedboat; jet ski | least cosine 0.5 | 15; 29 degrees, cosine 0.87 |
| `max_speed_mps` against the drive: bicycle; speedboat; jet ski | 10 % | 1.6 %; -3.6 %; -6.9 % |
| `max_accel_mps2`, the same | 10 % | 5.7 %; 9.5 %; 9.6 % |
| Path over 2 s, worst: bicycle; speedboat and jet ski on a swell | 1 m | 0.33 m; 1 mm |
| From the net state after 1 s: bicycle; speedboat; jet ski | 5 cm | 6 mm; 7 mm; 5 mm |
| Full step; Reduced, µs, on a shared cloud machine | reported | bicycle 6.0; 2.3. Speedboat 2.4, jet ski 2.3 with the water |

The bicycle's net state takes 22 to 24 bytes, as the motorbike's. Every target is met but one, which VEH-28 closed since: it did not stand braked on every slope.

**How near the edge the bicycle is.** Each of 17 of its numbers was changed by 5 % either way, and every bicycle test run: 25 of the 34 changes pass all of them. No change
misses a target. Those that fail:

- The kerb of 5 cm at 11 m/s and full steer, a bump at the most that the ground holds: `pace_rad_s`, `turn_share` and `peak_mu` either way, and less `follow`. Expect a fall there from a game that tunes it.
- `pace_rad_s` 5 % lower: the handlebars or the turn at some speed.
- `slow_mps` 5 % higher: one braked turn on ice slides past 45 degrees below that speed, where the slide does not fell it.
- `keep_rear` 5 % lower: braking from 20 m/s on rolling ground leans it over 10 degrees or fells it.

**A miss, closed by VEH-28: a bicycle that stands braked on a slope.** The row of 10 degrees holds at the heading of its test. `two_wheelers_stand_braked_on_any_slope`, ignored until VEH-28,
stands it for a minute at eight headings, on both tyres, at Full and Reduced:

| Slope | The bicycle misses | The motorbike misses |
|---|---|---|
| 5 degrees | none of 32 | none of 32 |
| 10 degrees | 2, both nose uphill and aslant on the Magic Formula: 14 mm. The Decision Maker saw 32 mm and 2.9 degrees at another such heading | none |
| 16 and 20 degrees | 28 of 32 on each: at the worst it rolls away and falls | none on 16; 8 on 20: 1.5 degrees of lean, 1 mm |

Where it does stand, it shuffles for some seconds, sleeps and stays put. The cause is the rider's code from VEH-10, which rations the brakes, so stronger ones change nothing; the first tuning had it
too. No description cured it: of 20 pairs of `couple_share` (0.45 to 0.65; the one shipped is 0.77) and `spring_n_per_m`, none held 20 degrees at one heading and kept the other rows.
Accepted as an open miss by the Decision Maker.

**Open miss, the example boat's (VEH-13).** `capabilities` says it pulls 3.89 m/s², and it does 3.00, for the drag of its hull grows as it starts. Found here, pinned in `tests/hull.rs`.

**Found on the way.**

- **Handlebars that jumped.** The first tuning met every row at the four speeds of the plan, and at Reduced on the Magic Formula its handlebars jumped by up to 23 degrees a tick
  at nearly every speed between them. The review found it. The tyres are the same front and rear now, and `a_bicycle_is_steady_at_every_speed` rides all 29 speeds.
- **A descent.** With 0.22 of its weight kept on the rear wheel (`keep_rear`), the bicycle met the rows of the plan and fell under full brakes from 17 m/s on rolling
  ground, faster than its legs take it. It keeps 0.3 now. `a_bicycle_brakes_from_a_descent` brakes from 13 to 20 m/s from four places, at Full and Reduced: it leans 3.2 degrees at most.
- **A steep park.** What stops it sliding down 20 degrees is the rear brake: 25 N m there let it creep 0.9 m in a minute with its state rounded on every tick, 33 let it creep 5 mm.
- **The jet ski's nose.** It floated 2.5 degrees nose down, its mass ahead of its buoyancy. More of its volume is in the bow now, and its heave drag is lower, so what
  `capabilities` says stays within 10 % of what it does.
- **Path prediction** is checked for the bicycle at 6 and 11 m/s, not at the 20 and 35 m/s of the others, which it cannot reach.

**Done** by delegated review (Decision Maker, 2026-12-26, `reviews/veh25-ruling.md`), its six fixes and a second ruling on the slopes in, on condition that `xtask ci --affected --test-jobs 4` passes on the
merged tree with cargo-deny and cargo-vet.

**Not checked.** Nobody has driven them. The step costs are one run on a shared machine.

**Spec.** Everything needed to be fully operational.

### VEH-28 Two-wheelers that stand braked on any slope

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-27 | done |

**Goal.** A two-wheeler with its brakes on stays where it stands, whichever way it faces. The example bicycle rolls away on 16 degrees (VEH-27, "Open miss").

**Scope.** On 5, 10, 16 and 20 degrees at eight headings, both tyre models, Full and Reduced, for a minute: within 1 cm and 1 degree. The test is written,
`two_wheelers_stand_braked_on_any_slope` in `tests/lean.rs`, and takes off its `ignore`. A lead: full brakes below 0.3 m/s met the row of 10 degrees at five headings and did not cure
steeper ones. Every other row of VEH-10 and VEH-27 holds. Before the P5 gate (`reviews/veh25-ruling.md`).

**Change.** `src/lean.rs`, `tests/lean.rs`.

**Spec.** Two-wheelers, boats and aircraft.

**Built.** All 256 cases hold, from 66 missed, and the test runs on every check. Four faults, all in the rider (`src/lean.rs`):

- **Brakes the wrong way round.** The rider rationed the brakes as if the vehicle always rolled ahead, most on the front wheel. Rolling back, or held with its nose up a slope, it is the rear
  wheel that is loaded. Which way it is comes from the speed along the nose and from the slope: on level ground it is sure from 0.3 m/s. The steeper it
  rides up, the faster it has to go before the slope counts for nothing: 1.33 m/s on 20 degrees, and below 1.03 m/s there the brakes load the rear.
- **Over backwards.** With the front wheel off the ground on its way back, the brakes ease as the nose rises (`lift_rad`, `look_s`), as the throttle did already.
- **The slope's push.** It was taken as if the tyres carried none of the weight. On 20 degrees that is an eighth too much, and it was all of the motorbike's miss.
- **The tyres' push.** The rider knows it by how each tyre is bent, at an even load, for a state from the network says no more. Standing, what the slope and the tyres leave over is taken as misjudged,
  up to 0.35 of what the slope takes (0.3 to 0.45 all hold). It is bounded because a vehicle that stands on a truck that turns has a push left over that is real:
  with no bound `a_parked_vehicle_rides_along` leant 3.9 degrees.

The bicycle's rear brake is 110 N m, was 33: held with its nose up a slope, the rear wheel does nearly all of the braking. With 33, 28 cases still miss.

Tried and dropped: going by how far each spring is pressed in the step. The rider then answers every bounce, and `a_bicycle_leans_over_kerbs_and_drops` fails.

**How it stands.** Set down on 20 degrees with its nose straight up, the bicycle slides back 0.4 m in the first two seconds and holds from there. The test measures from then on. The limits, as the Decision Maker measured them:

- **20 degrees is the bicycle's edge.** Of 64 cases on 22 degrees (16 headings, both tyres, Full and Reduced) 12 miss, and on 20 degrees 8 miss with 0.9 of the brake and 12 with 0.8. The
  motorbike holds 25 degrees in all 64, and misses 8 on 30.
- **Rolling back aslant.** Nose up a slope of 20 degrees and 30 degrees off straight, the bicycle swings round when it brakes fully: after 0.3, 0.8 and 1.5 s of rolling back it leans 14.7, 20.6
  and 30.8 degrees, where it leant 5.9, 2.2 and 3.0, and does not fall. After 0.3 s it stops within 1.0 m, where it took 7.6 m or more. With 0.2 of the brake for 15 s, 45 degrees off, 8 of 12 fall
  after a long roll back, where none did. Straight down it is far better: 1.96 m and it holds, where it rolled on.
- **Sloping carriers.** Across a deck of 20 degrees that speeds up sideways at 2 m/s², the bicycle leans 4.1 degrees, was 1.8, and the motorbike 1.8, was 1.5. Once the deck runs steadily they lean less than before.
- **A light brake held while pulling away** bites harder. On 5 degrees with 0.3 throttle and 0.2 brake the motorbike goes 0.75 m in 4 s, was 4.1 m. Dropping `/ ahead.abs().max(0.1)` in
  `brakes_and_pulls` gives most of it back, and puts the motorbike on a turntable, rounded, at 50.15 mm against 50: a follow-up.
- **A thin margin.** `a_parked_vehicle_rides_along`, rounded on every tick, slides 40 mm for the motorbike, was 14, against 50. It moves between 4 and 70 mm with any small change, with no trend.

Approved by the Decision Maker (`reviews/veh25-ruling.md`).

### VEH-26 The city's tick in its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-23, KERN-11e | todo |

**Scope.** `bench_city_traffic_400` within VEH-23's bound, unchanged: 0.5 ms a tick, 1.0 hard, the worst tick and the jumping player included. Workers
that are awake when the step begins; collecting for the step on the workers; physics' first query of the tick; why a tick with a jumping player costs
half as much again, and less of it. Before the P5 gate (`reviews/veh23-ruling.md`, R6).

**Spec.** Performance budgets.

### VEH-14 Session-scale networking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | VEH-13, VEH-23, VEH-17, GAME-72, PHYS-11c | todo |

**Scope.** Rider and passenger prediction at 150 participants (60 Hz, 128 Hz under 48), off-road
articulation, tyre temperature and wear, slipstream.

**Spec.** Evolution path v2.

### VEH-15 v3: aircraft and 800 vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | VEH-14 | todo |

**Scope.** Fixed-wing aircraft, 800 active vehicles, learned residual models, trailers, shard handoff.

**Spec.** Evolution path v3.

### VEH-16 Wheels on dynamic bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-09, VEH-12 | done |

**Scope.** Filed by `reviews/vehicles-cloth-ruling.md`, finding 2. A wheel on a dynamic body feels how fast that body
moves where it touches, and pushes on it as hard as the body pushes back: a car drives on a moving truck's bed and
stands on a raft, and a plank tips under a wheel. Ruling: `reviews/veh16-ruling.md`.

**How it works** (`src/ground.rs`).

1. **What a step reads.** `VehicleStepContext::ground`, a `MovingGround`: how each dynamic body moves and what a push
   does to it (`PhysicsWorld::body_motion`, new and read-only), and how many wheels stood on it after the last tick.
   `None`, or a body that the coming step does not move, is ground that stands still and weighs without end.
2. **The pair's mass.** A push at a point is bounded by the chassis' part there joined with the body's, divided by all
   wheels on it. It bounds the spring, the damper, the anti-roll bar and the tyre.
3. **What holds a light body.** Physics alone knows that a road lies under a plank. The wheels keep, for up to four
   bodies, where each was, how it moved and what all pushes gave it. Of the speed they should have given it, the part
   that is missing a tick later was held, and as much of the last load may be there again. Pushes that cancel each
   other say little about that and count for less; a tyre takes a tenth more of its force as held each tick.
4. **How the ground moves** is taken from where the body went. A light body between a wheel and a road stays put while
   the solver reports any speed up to 12 m/s for it.
5. **The dampers** follow a change of the ground's speed only as fast as the body could answer their pushes. Without
   that, four cars shake a raft of 200 kg by 0.1 m.
6. **Pushes.** `push_vehicles` gives chassis and ground their impulses in entity order; `Pushed::keep` then fills the
   memory. Both are public, for VEH-17.
7. **Assists** go by the speed over the body that most wheels stand on, if it weighs as much as the vehicle or more. A
   sheet on a road jumps about under the wheels and would turn the steering. The cost: on a light plank on a turning
   truck they go by the speed over the world.
8. **Fidelity.** A two-tick step that meets a dynamic body is done again as one. A vehicle on such a body, and one that
   carries another, steps every tick and keeps its body.

**Tests.** `tests/ground.rs` (20), `body_motion_foretells_a_push` in `euc_physics`, `tests/wheels_alloc.rs` on a body
that moves, `bench_car_moving_ground` against `bench_car_level`.

**Done when.** The ruling's nine criteria hold.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh16-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

| What | Measured | Bound |
|---|---|---|
| Four drives on ground that stands still, both tyre models, Full and Reduced, before and after | the same bits | the same |
| A car on a bed at a steady 10 m/s; on one that gathers speed at 3 m/s² | 0.14 mm; 16 to 17 mm | 10 mm; 20 mm |
| Parked a minute on a bed that leans 10 degrees | under 0.06 mm | 10 mm |
| Car and bed, a launch and a stop: momentum | 0.025 N s of 16,690 | 0.1 % |
| Car and loose plank in the air, both turning: angular momentum | 0.011 N m s of 123 | 0.1 % |
| A free body of 10, 50 or 200 kg under the wheels, still or drifting at 3 m/s either way | no energy gained, at most 2.5 m/s given | none |
| A car on a plank of 10, 50 or 200 kg on the road | at most 1.8 mm lower than plank and ride height | 10 mm |
| Across one at 10 m/s | dips 24 mm on 10 kg, 1.4 mm on 50 kg more than on a fixed one | 30 mm |
| One and four cars on rafts of 200 to 5,000 kg | within 0.01 mm of the by-hand depth, then at most 1.2 mm of movement in 5 s | 10 mm; 2 mm |
| A car on a bridge of twelve jointed planks | moves 6 mm in 5 s | 10 mm |
| A car on a truck that drives, turns and brakes | shifts 39 mm | 50 mm |
| Over a ragdoll at 3, 8 and 12 m/s | no NaN, no energy gained, a limb at 6 to 16 m/s | |
| On a plank of 50 or 200 kg on a lift or a truck of 5 t, at rest and climbing at 3 m/s | at most 2.2 mm off the height | 10 mm |
| A sheet of 5 kg on the road, crossed at 14 m/s | the assists do not steer; 0.47 rad before the review | 0 |
| A Full step on ground that stands still | 8.99 and 9.12 µs; 9.01 before | at most 2 % more |
| A Full step with four wheels on a body that moves | 7.2 µs; 5.9 to 6.0 on level ground that does not | stated |
| A tick of VEH-09's 150 cars, none on such a body, the best of five runs of each in turn | about 4 % more than before, within the noise between runs: a vehicle carries 650 bytes more | stated |

Times are from a shared cloud machine with 4 virtual processors.

**Differences from the ruling.**
- C's one function is two, `push_vehicles` and `Pushed::keep`: the wheels to fill are in the same buffer as the forces.
  `Pushed` must be used, so the second is not forgotten.
- The ground's motion is taken from its change of pose, not from its velocity (4 above), the dampers follow it with a lag
  (5), and cancelling pushes and the tyres' tenth (3) are new. Each was needed for the rafts or the planks to settle.

Still open:
- **A plank of 10 kg between a car and a lift or a truck does not hold the car on the backend**, whether that moves or stands still.
  The backend's contacts between two bodies that can move are four times as soft as those with fixed ground: on a lift that stands
  still the car was 239 mm below to 155 mm above its height within 40 s. The limit lies between 10 and 20 kg. The in-house step holds it, 4 mm low, and
  130 mm while the ground gathers 3 m/s in a second (PHYS-71), and `a_light_plank_on_what_moves_carries_a_car` runs on that.
- **The lag of the dampers costs height while the ground gathers speed upwards.** How much further a car sinks on a
  plank on a lift: 10 mm at 1 m/s² and 29 mm at 3 without a plank, 14 and 44 on 200 kg, 30 and 93 on 50 kg, 63 and
  125 on 20 kg. Without the lag it is 30 to 33 mm at 3 m/s², and four cars shake a raft of 200 kg by 0.38 m.
- A small jump of a body backwards as it goes fast passes for motion for one tick: only its speeds' sizes are compared.
- A tyre's tenth more a tick was tried at 60 Hz only.
- A Reduced wheel meets a limb with its one ray, as a step as high as the limb is thick, and pushes it out within a
  tick: 16 m/s at most here, against 12 at Full.
- Wheels on more than four dynamic bodies at once start anew on the fifth every tick.
- What holds a body is not in `VehicleNetState`, and a body that prediction does not step is ground that stands still:
  VEH-17 measures the drift.

**Spec.** Tick pipeline; VEH-D1.

### VEH-17 Networked vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-08, VEH-09, VEH-12, VEH-16 | done |

**Scope.** Filed by `reviews/veh08-ruling.md`, 3. Players drive vehicles in a session: the owner predicts, the
server corrects, the others see it move. Before the P4 gate.

1. **Where it lives.** The mirrors, the owner's prediction and remote drawing are a plugin of their own in
   `euc_gameplay_net`, as `NetAnim` is. `euc_vehicles` gains no edge.
2. **Carried here.** The vehicle step runs inside prediction's loop under `StepMode::External` (from
   VEH-02). A client that re-simulates raises impacts again: only a tick's first run reaches the game (from
   VEH-07).
3. **Both sides agree.** The mirror carries the model's identity and a hash of its description, as
   `NetAnimGraph` does; a mismatch is refused and counted. Tyre model, substeps, assists, wetness, grip table
   and tick length must agree too.
4. **One fidelity.** A vehicle that a client predicts is Full on both sides and has no `VehicleLod`
   (`reviews/veh09-ruling.md`, F). Test it, with a player who takes over a traffic car between the two ticks of a
   Reduced step: `VehicleNetState` does not describe a vehicle there, takes the motion of its last two ticks for
   that of one, and does not carry a gear asked for between them.
5. **What remotes draw** (steer, compression, skid) is sent or worked out again; say which and why. Its mirror
   has its own layout ruling.
6. **Damage** (`reviews/veh12-ruling.md`, F). `VehicleDamageNetState` and `VehicleNetState` are restored for the same
   tick; test it with a tyre that bursts while a client runs its ticks again. Clients set
   `VehicleSettings::takes_damage` to false, and only the server decides damage.
7. **Ground that moves** (`reviews/veh16-ruling.md`, F). A client that predicts a vehicle on a dynamic body lists that
   body and what carries it in `step_subset`, passes a `MovingGround` and uses `push_vehicles`, or drives the body as
   kinematic. What held the body is not sent. Measure the drift, on a truck's bed and on a raft.

**Tests.** The drift of VEH-08 again, with the chassis itself rounded as replication sends it: 5 cm and 0.5
degrees after 1 s. A drive through the real reconciliation loop with `NetConditioner`'s latency and loss. The
8-client soak at 30 Hz against replication's P4 row (24 KB/s target, 32 KB/s hard, a client), and two players in
a race.

**Done when.** The tests above, before the P4 gate, and the conditions of `reviews/veh17-ruling.md`.

**How it works.** `NetVehiclePlugin` in `euc_gameplay_net` (`src/vehicle.rs`, `src/vehicle_mirror.rs`), over
`euc_vehicles`' `ExternalVehicle` and `VehicleStepper` (`src/external.rs`).

1. **What is sent.** `NetVehicle`, the chassis: exact to its owner, 2 mm steps and 204 bits to the others.
   `NetVehicleWheels`, `VehicleNetState`'s bytes, to the owner alone. `NetVehicleDamage` to everybody.
   `NetVehicleModel`, the model and `agreement_hash`: the description, the collider and the surfaces' grip.
   `NetVehicleRules`: tyre model, substeps, assists and wetness, which go to the stepper and never into the client's
   own settings.
2. **The server** steps an owned vehicle in `vehicles.simulate` with all others, from its own exact state.
   `hand_over_vehicles` makes it Full and takes its `VehicleLod` away while a player or the host has it, and lets go
   of the pedals when nobody does.
3. **The driver's client** steps it in `gameplay_net.vehicles`, inside prediction's loop. The exact wheels of the last
   32 ticks are kept beside netcode's history, so a tick that nobody corrected repeats bit for bit; a corrected one goes
   on from the mirror. Who takes over a vehicle starts from where it is led to, with wheels that roll.
4. **What others see** (scope 5). Steer, engine speed, gear, throttle, brake, skid and slip are sent, at most 15 times
   a second (`NetVehicleShown`, 57 bits for a car). Compression, spin and what each wheel stands on are worked out from
   the pose. So `VehicleTelemetry` reads the same for one's own vehicle and another's.
5. **Impacts and bursts** reach the game from a tick's first run alone. A client's vehicles take no damage; a burst is
   heard once, when the server's damage arrives.
6. **Another car** is kinematic to the driver and as heavy as the world. While the client predicts, it is where it will be
   at that tick and *moves* as it does then (`Prediction::lead_contacts`, new in `euc_netcode`). Pawns still stop at the
   client's vehicle, and proxies still stop at the client's pawn as NETC-42 has them.
7. **Moving ground** (scope 7) is kinematic to the driver, and seen by the wheels a tick earlier than the physics step
   sees it, as on the server (`Prediction::lead_proxies_before`).
8. **Disagreement.** A client without the model waits (`Prediction::predict_while`); with another model, or bytes that say
   nothing, it counts that once and sees its own vehicle as others do. Its pawn is predicted all the same. When the
   models agree again, the vehicle is predicted again; refused bytes stay refused.
9. A vehicle that is owned by a client without a pawn gives that client its view for interest management.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh17-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Tests.** In `euc_gameplay_net`: `tests/vehicle.rs` (12 and a benchmark), `vehicle_hands.rs` (16), `vehicle_world.rs`
(9), `vehicle_soak.rs` (1), `vehicle_alloc.rs`, and four in `src/vehicle_mirror.rs`. In `euc_vehicles`:
`tests/external.rs` (10).

| What | Measured | Bound |
|---|---|---|
| A drive at 100 ms round trip, nothing lost | no correction until it stops, 6.1 mm apart at most. As it stops, each side may catch the tyres a tick apart: about 2 % of drives get one correction there, up to 10 mm, with cars that sleep and without (`reviews/veh18-ruling.md`) | none |
| The same with 2 % of packets lost, 10 s | one correction, of 2 mm | 5 cm |
| A second from a state rounded once, chassis and all, driven hard | 13 mm, 0.05 degrees | 5 cm, 0.5 degrees |
| A second rounded on every tick, as nobody's is | **62 mm, 0.70 degrees** | 5 cm and 0.5 degrees; 10 cm hard |
| Taken over parked, rolling at 20 m/s, Reduced on either tick, at 0 and 100 ms | at most 0.21 m corrected; agrees within half a second | agrees within half a second |
| A crash into a wall, its ticks simulated again 68 times | heard once; the same to the last bit | once |
| A lift at 3 m/s | 15 corrections in 12 s, 39 mm at most, all while it gathers speed or slows | reported |
| A bed at 3 m/s²; a raft; the bed of a truck that is simulated | 26 mm; 33 mm; 33 mm at most | reported |
| Two racers who touch, side by side | 0.28 m at most; agree again half a second later | reported; 5 cm after |
| One who leans on another at 15 m/s | 0.16 m at most | reported |
| Struck from behind at 14 m/s | 1.53 m for the one struck, 1.55 m for the one who strikes; agree again half a second later | reported; 5 cm after |
| Soak: 8 drivers among 32 cars, 60 s, 80 ms round trip, 1 % lost, a budget of 24 KB/s | 25.0 KB/s on the wire for the client with the most; the oldest state of a car 18 ticks | 32 KB/s; not starved |
| The same with a budget of 64 KB/s, which it does not fill | **35.4 KB/s**, 37.4 in the worst second | 24 KB/s target, 32 hard |
| Corrections in the soak, whose drivers run into each other | 52 to 390 a minute a driver; three in the minute above 25 cm, 0.31 m the largest | reported |
| A window of 15 ticks with a pawn and a vehicle | 0.64 ms | 0.8 ms; 1.5 hard |
| Allocations of the vehicles' two prediction systems on a tick, on the server, predicted and simulated again | 0; the four world systems (hand over, publish, follow, show) each make a list a tick | 0 |

Times are from a shared cloud machine with 4 virtual processors.

**Differences from the ruling.**
- **Another car is not stopped at the driver's own** (R5 asked that stops combine pawns and vehicles). It was built that
  way first, and swept against how the two move. In the soak that gave 46 corrections of more than 25 cm in a minute,
  up to 2.16 m, some with no crash on the server: a proxy was put where it should be in every tick, but stood still in
  the step, so a brush at 16 m/s stopped the car dead. Now contact settles it, and the exception for what a vehicle
  stands on is no longer needed.
- **The driver's seated pawn stops nothing** (R5's exception for the driver), and neither does any pawn in a networked
  vehicle.
- **The hand-written codecs are on types inside the mirrors.** Replication refuses one on a mirror itself.
- **`NetVehicleShown` is held to 15 Hz by the server's writes**, staggered, and not by `max_hz`: that holds back all of
  the entity's components.
- The view of a client without a pawn is the driver's seat camera.

Still open:
- **Without a budget a client gets more than the hard limit.** A game with 32 cars near a player sets
  `repl.budget_kbps_avg` to 24. The ruling's cheaper rotation (35 bits for 48) would save about 1.5 KB/s and was not
  needed for that.
- A crash with another car is put right by up to 1.5 m a round trip later: each driver's client takes the other car
  for one that nothing moves.
- Two cars that lean on each other are corrected on nearly every tick, by about 1 cm, and one that drives into a pawn
  on foot at full throttle by about 2 cm, 6.8 cm at most.
- **A passenger breaks the driver's prediction.** Every remote pawn has a kinematic capsule on a client, and nothing
  takes it away when that pawn sits in a vehicle. With another player's pawn inside the car the driver was corrected on
  every one of 299 frames, by up to 0.24 m. Networked seats are GAME-73's, which must take that body away.
- One client that owns a truck and the car on it steps both; the truck is then neither carried ground nor pushed there.
- After a stall of 50 ticks netcode snaps some 145 ticks later, for pawns too.
- `euc_gameplay` and `euc_vehicles` in one world without this plugin have no fixed order between their systems, and a
  deterministic world refuses that.
- `NetVehicle`'s positions are 23 bits wide, as a pawn's are, so that a change of up to 6 bits is sent as such.
- Anti-cheat has no envelope for vehicles, and entering, seats and exits are gameplay's (GAME).

**Spec.** Networking; Definition of done, the re-simulation line.

### VEH-18 Parked vehicles sleep

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VEH-09 | done |

**Scope.** Filed by `reviews/veh09-ruling.md`, E. A parked vehicle's wheels push its chassis on every tick, so its
body never sleeps and it costs a whole step. A vehicle that stands still, without throttle and on ground that does
not move (`Wheels::stood_on` is none), stops stepping and lets its body sleep, holding its wheels as they are.

**What is missing** is the rule that wakes it: an input, a body that touches it or leaves it, ground that moves,
changes or is taken away under a wheel, a hit, a change of fidelity or of model, a player who takes it over. The
body's own waking does not cover ground: the wheels are rays, and physics knows no contact there. It must not depend
on the backend's sleeping thresholds, and must repeat on a restore and at any count of workers.

VEH-09 already takes the body from a parked vehicle past `vehicles.reduced_lod_distance_m`, so this is for the ones
near the player.

**Tests.** A row of parked cars on 20 degrees sleeps and does not creep; each way of waking wakes one within a tick;
a restore repeats while asleep and on waking; the cost of 100 parked cars.

**Done when.** The tests above, before the P5 gate.

**How it works.** `euc_vehicles/src/rest.rs`, a `Rest` component on each vehicle, inside `vehicles.simulate`.

1. **When it sleeps.** After one second in which it moved less than 0.02 m/s and turned less than 0.02 rad/s on every
   tick, without throttle or a shift, with no wheel turning faster than 10 rad/s and every wheel on ground that stands
   still, or on none. Its speed says nothing: physics leaves a body that its wheels hold up at a part of a tick's fall,
   about 0.06 m/s, for ever, so stillness goes by how far it moved.
   - All that point 3 compares, its speed (5 mm/s) and its engine's (10 rpm) must be as they were for the last half of
     that second. A change that has not moved it yet would otherwise be slept through. If something differs it asks
     again half a second later.
   - Vehicles ask on every eighth tick, all on the same one, so that those that touch sleep together.
   - A wheel in the air is stopped as its vehicle falls asleep: an engine that idles in gear turns one at some 7 rad/s.
   - `PhysicsWorld::put_to_sleep`, new in `euc_physics`, puts the body to sleep whatever physics' own thresholds are.
     A region of a grid steps until such a body is at rest, also when nothing else in it is awake.
2. **What it costs asleep.** One ray a wheel on each tick and no wheel step.
3. **What wakes it, on the tick it happens.** An input, a gear request, damage or a repair, another model, fidelity,
   tyre model, assist or wetness; ground under any wheel that moved by more than 1 mm, went away, came, has another
   grip or can move; and whatever wakes its body: a touch, a push, a neighbour that leaves, a teleport. `Rest` holds
   what the last step read and compares. A player who takes it over does not wake it until they ask for something:
   nothing is lost by that (the review's R4).
4. **It goes on as it stood.** The speed of point 1 is given back on waking; from a standstill it would dip by 3 mm.
   `velocity_on_waking` tells it to whoever steps the vehicle from there as if it were awake: the server sends it to a
   client that drives, which never sleeps its own, and `predict_vehicle` starts from it.
5. **What never sleeps.** One on a dynamic or moving body, one that carries another vehicle, one that somebody else
   steps, and one in a world that steps a subset of its bodies.

**Tests.** `euc_vehicles/tests/rest.rs` (13 and a measurement), `tests/lod_alloc.rs`,
`euc_physics/tests/physics.rs::a_body_put_to_sleep_stays_until_something_wakes_it`,
`euc_gameplay_net/tests/vehicle.rs::a_driver_who_waits_is_not_corrected`,
`vehicle_hands.rs::a_sleeping_car_is_taken_over`.

| What | Measured |
|---|---|
| Until it sleeps, on 0 and 20 degrees, Full and Reduced | car 88 to 152 ticks, motorbike 112 to 224, cart 72 to 80, a wreck on its hull 111 |
| How far it moves on waking | 0.24 mm at most |
| A brake released on 1.5, 5 and 20 degrees, the ground gone, a burst tyre, a load taken off, on each of the ten ticks before it sleeps | ends within 3 mm of where one that slept already does |
| A car on its roof, throttle open for 3 s | sleeps 18 s after it closes, at 850 rpm with its wheels still |
| Two that touch, the second 1.3 s later | both asleep 163 ticks after it came |
| 40 cars parked on 20 degrees | all asleep, not moved by a bit; six drive out, the same with 0, 1, 4 and 14 workers |
| 100 parked cars, a tick of the whole world, awake and asleep | 640 and 240 µs without workers; 450 and 210 with 4 |
| Allocations of `vehicles.simulate` with a sleeper | 0 |
| A driver who parks until the car sleeps, and drives off, 50 ms each way | no correction |
| A sleeping car that a player takes over | one correction, of 2.2 mm, as one that is awake |

Times are from a shared cloud machine with 4 virtual processors.

Of the 151 handling traces 147 are byte identical. The four `car-shifts-*` differ in their last rows, from 22.5 s, where
the car has stood braked for a second and now sleeps.

Still open:
- A body that is woken by a touch takes one tick of gravity before its wheels hold it again. A crate lifted off a
  sleeping car's roof lets it rise 8.8 mm, as an awake one does.
- Asleep, a wheel sees what is under its middle, as a Reduced one does: a kerb that is pushed against its edge wakes
  nobody unless it touches the chassis.
- One that touches a body which stays awake asks again on every eighth tick, and goes on stepping.
- Closed by VEH-22: a wheel in the air that nothing drove or braked turned on for ever, and kept its vehicle awake.
- A car that lost a rear wheel never sleeps: it rocks on the other three, over and over, every 20 ticks or so.
- The surface table is seen through the grip it gives a wheel, so a change that leaves the grip as it is wakes nobody.
- Asleep, the `Velocity` component keeps the last 0.06 m/s, since physics does not write sleepers back.
  `PhysicsWorld::body_velocity` says zero.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh18-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** Fidelity LOD.

### VEH-19 Kerbs and landings damage wheels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-12 | done |

**Scope.** Filed by `reviews/veh12-ruling.md`. The wheels are rays and sweeps, so physics raises no impact when one
hits a kerb or lands hard, and only a hit on the chassis damaged it. A wheel whose suspension runs into its bump stop
fast enough now loses health of its wheel and its tyre.

**How it works.**

1. **The step says how fast.** `WheelState::closing_mps` is how fast a suspension was compressed over the last step. In the
   step that takes it past `travel_m`, that is the blow: the faster of this step and the last. A kerb is climbed in one tick
   or two, so there the two are added, as far as the ground under the wheel does not explain them. Without this the
   same kerb at the same speed counted as anything from 4 to 9 m/s, by where the ticks fell; with it as 6.3 to 9.
2. **`DamageComponentDesc::bump_stop`** (optional, for a wheel or a tyre) says what that does: nothing up to `harmless_mps`,
   all of the health from `ruinous_mps`, evenly between. `vehicles.damage` takes it through the function that impacts and
   `damage_vehicle` use, times `vehicles.impact_damage_scale`, with the same events. Without `bump_stop` nothing changes.
   The example car's tyres have 5.5 and 6.2 m/s: about a flat drop of 2 m and one of 2.5.
3. **Only Full vehicles.** Reduced looks with one ray, to which every kerb is a step however slowly it is driven up, and its
   steps may cover two ticks. Kinematic has no suspension.
4. **What does not count.** A vehicle that is put somewhere else (its wheel went faster, or faster down, than it moved at
   either end of the step; a chassis that strikes the ground in the same tick only slows it), a first step, and the step after a state from the network,
   which does not say how deep a wheel was in its spring.

**Tests.** `tests/damage.rs`: `a_kerb_bursts_the_tyre_that_meets_it_fast`, `only_a_full_vehicle_feels_a_kerb`,
`a_flat_landing_hurts_all_tyres_alike`, `the_hardest_landings_burst_every_tyre`, `what_a_landing_takes_is_scaled`,
`ordinary_driving_hurts_no_wheel`, `a_blow_on_the_bump_stop_runs_again`.

| What, for the example car | Measured |
|---|---|
| A 15 cm kerb at 15 and 25 m/s, the ticks falling in 30 ways | bursts the front tyre that meets it, every time |
| 12 and 15 cm at 3 m/s | nothing |
| A flat drop of 1 m, 2.1 m and 3 m | nothing; 0.38 to 0.49 left in front and 0.61 to 0.75 behind; all four burst |
| Flat drops of 3 to 12 m every 5 cm, standing and at 15 m/s (360) | all four burst, every time |
| Rolling ground at 12, 25 and 35 m/s, terrain at 30, joints at 40 | springs down to 0.16 m of 0.2, nothing |
| The 151 handling traces | byte identical |

**Differences from the scope.**
- It goes by the speed of the blow and not by its impulse, which is that speed times the same quarter of the vehicle. The
  impulse of a kerb that bursts a tyre is a tenth of a crash's that does, so a component's `impulse_threshold` and
  `damage_per_impulse` could not serve both.
- Several ticks of a landing count once: when the stop is met.

**Done when.** The tests above, before the P5 gate.

Still open:
- **Slower and lower kerbs go by where the ticks fall.** Of 24 ways, a 15 cm kerb bursts the tyre in 4 at 6 m/s, 15 at 8, 21
  at 10 and all from 12; one of 12 cm at 15 m/s in 9, and one of 10 cm in none. At 40 m/s the chassis can be thrown up before
  the stop is met.
- **The figures are for ticks of 60 Hz.** At 120 Hz the 15 cm kerb bursts the tyre in 14 of 24 at 6 m/s and in all from 8, and
  the 12 cm one in 13. At 30 Hz no kerb did, since 15 cm in one tick is 4.5 m/s, and drops go by the tick up to
  about 3 m: 2.0 m burst all four, 2.1 and 3.0 did nothing, and from 3.2 all burst. A game at 30 Hz needs lower figures.
- The network's step after a rounded state cannot tell, so a server that takes a vehicle over from one misses that tick.
- A wheel that is on its stop already takes no second blow.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh19-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** What to build, 13.

### VEH-20 Assists on kinematic ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VEH-16 | done |

**Scope.** Found by VEH-11. On a dynamic body the driver assists went by the vehicle's speed over that body (VEH-16). On a
kinematic one, such as a scripted lift, ferry, train or turntable, they went by its speed over the world, so on a turntable
or a turning truck the steering and stability assists saw a slide that is none, and a car that drove across ended up to
3.1 m from where its wheels pointed after 2 s. A motorbike's rider (VEH-10) goes by the same speed.

**How it works.**

1. **One rule.** The body that more than half of the grounded wheels stand on carries the vehicle: a dynamic one no lighter
   than the vehicle, or a kinematic one that moves. `carrier` (`src/wheels.rs`) says how it moves, for the step and for
   `predict_path`.
2. **`Wheels` remembers that body**, since the assists steer before a step knows its contacts. A state that came over the
   network does not have it, so the first step after one looks for it with a ray for each wheel, as `predict_path` does.
   The network's layout does not change.
3. **How a kinematic body moved** is by where it brought the place under a wheel from, not by where it would take that next.
   On a deck that turns the two point different ways, and a parked car crept outwards.

**Tests.** `on_what_moves` with the assists on, on kinematic decks too; `a_parked_vehicle_rides_along`;
`a_rounded_state_still_knows_its_deck`, for the car and the motorbike; in `euc_gameplay_net`
`a_driver_goes_round_on_a_turntable`. The suites on ground that stands are unchanged, and the 151 traces byte identical.

| What | Before | Now | Bound |
|---|---|---|---|
| A path of 2 s against the simulation, kinematic decks, assists on | 3.1 m | 0.09 m | 0.2 m |
| Parked for 8 s on a truck at 10 m/s round 50 m: car, motorbike | 0.27 m, 0.27 m | 7.6 mm, 2.4 mm | 2 cm |
| Parked for 8 s on a turntable at 0.5 rad/s, 5 m out: car, motorbike | 0.16 m, 0.16 m | 11.8 mm, 4.0 mm | 2 cm |
| The same two, the state rounded on every tick | 0.30 m | 46 mm | 5 cm |
| Driven round for 2 s on the four decks, the state rounded on every tick, against without: car, motorbike | up to 1 m and more without the look of 2 | 13 mm, 73 mm | 15 cm |
| A networked driver on a lift, a truck's bed and a raft | 39, 26 and 33 mm of correction at most | the same | VEH-17's |
| A networked driver on a turntable at 0.4 rad/s, parked and driving | drives 7 m | drives 13 m; 2 and 21 mm | 1 and 5 cm |

**Done when.** The tests above.

Still open:
- **A Reduced car still creeps on a deck that turns**: 0.13 m in 8 s on the truck above and 0.08 m on the turntable (0.40 and
  0.24 before). Its step covers two ticks, and the deck's motion that it goes by one.
- A client takes a body that is lighter than the vehicle for one that carries it, as it has every moving body as a kinematic
  one; the server does not. On a truck of 1 t the worst correction was 0.120 m against 0.117.
- A motorbike's predicted path is up to 0.43 m off on the trucks.
- A networked client takes a turning deck's speed as it is now, not as it was on average over the last tick, which leaves it
  half of the creep that 3 removes, 1.7 cm/s on the truck above. The server puts it right.
- `stand_up_vehicle` still leaves a motorbike at rest over the world, not over the deck.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh20-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** Assists; wheels on bodies that move.

### VEH-21 Retire `VehicleClass::Mount`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | VEH-10 | done |

**Scope.** Was "Mounts as vehicles", split from VEH-10. Dropped by the Decision Maker (delegated), 2026-12-27
(`reviews/input10-ruling.md`, B): a ridden animal is `euc_gameplay::riding`'s (ANIM-25, GAME-15) and gains nothing by being
a vehicle too. Remove the variant `VehicleClass::Mount`, its entry in the checked-in schema and the test arms that name
it. Riding under prediction is GAME-72.

**Built (done).** As above, with INPUT-10. It was the last variant, so the others keep their place in cooked files. A
description that says `Mount` is refused as an unknown class; the engine had none.

**Spec.** In scope, Mounts.

### VEH-22 Wheels in the air run down

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VEH-18 | done |

**Scope.** Filed by `reviews/veh18-ruling.md`. A wheel in the air that nothing drives or brakes keeps its spin for ever, so
a car that rolled over at speed, a fallen motorbike and an overturned cart never sleep, and are heard and seen to spin.
A small drag on a wheel in the air. It changes the step, so the handling traces are compared again.

**Tests.** A car that rolled over at 20 m/s, a fallen motorbike and an overturned cart come to rest and sleep, without a
brake.

**Done when.** The tests above, before the P5 gate.

**How it works.** `WheelDesc::runs_down_rad_s2`, new, 4 rad/s² where a description leaves it out: how fast its bearings
slow a wheel that hangs in the air. The step adds that times the wheel's inertia to what holds the wheel, beside its
brake, so it comes to a stop and stays there. On the ground nothing changes: the rolling resistance has it.

**Tests.** `tests/rest.rs::an_overturned_vehicle_sleeps_once_its_wheels_run_down`;
`tests/drivetrain.rs::a_cart_has_wheels_and_no_engine` counts it in.

| What | Measured |
|---|---|
| Rolled over at 20 m/s, nobody at the brake, Full and Reduced | car asleep after 14 s, motorbike 15 s, cart 31 s |
| Handling traces | 124 of 151 files byte identical. The others have a wheel in the air, or sleep: `drop`, `bump`, `shifts` and the cart on seams. A car's drop ends 7 mm on, a speed 0.06 km/h off, and the cart's yaw rate up to 0.24 degrees/s. Every target is met as before, at most 0.003 of a unit off |

**Done.** Marked done by delegated review (Decision Maker, 2026-12-25): `reviews/veh22-ruling.md`, on the merge check that
the pull request must pass on the merged tree. Every dependency is `done`.

**Spec.** Fidelity LOD.

## Module rules for implementers

1. `step_vehicle` is pure and deterministic; prediction depends on it.
2. Vehicle content (which cars, which animals) is game content; the engine ships neutral examples.
3. Handling feel is approved by delegated review on traces against targets written before tuning
   (`reviews/physics-vehicles-ruling-2.md`), recorded as "approved on traces; not driven by a person".
