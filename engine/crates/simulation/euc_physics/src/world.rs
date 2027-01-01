//! [`PhysicsWorld`]: bodies, colliders, joints, the fixed-tick step, events and snapshots.
//!
//! v1 wraps `rapier3d` with its enhanced-determinism build. Every position is a [`WorldPos`] at
//! the boundary and an `f32` offset from a fixed origin inside (D11): the world's own origin, or,
//! in a world built with a [`RegionGrid`], the origin of the region that holds the body
//! (PHYS-06a, in `world/grid.rs`).

mod batches;
mod bulk;
mod bulk_grid;
pub(crate) mod cover;
mod drives;
mod grid;
mod load;
mod seams;
mod step;

pub(crate) use step::turns_out;

pub use bulk::BodyParts;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use euc_diagnostics::DebugDraw;
use euc_ecs::{Entity, Event};
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::prelude as rp;

use crate::ball_cast::entry_box;
use crate::convert::{m3, mquat, pose, rot, shared_shape, v3};
use crate::cooked::CookedShapeRef;
use crate::debug::{DebugCounts, DebugView, CONTACT_NORMAL_LENGTH};
use crate::detect::{Detector, Dispatcher, Shapes};
use crate::query::{BodyMove, BodyMoves, QueryEntry, QueryTree, Ray, RayHit, SceneQuery, NO_PART};
use crate::region::{RegionGrid, RegionId};
use crate::rewind::{ColliderRecord, RewindBuffer};
use crate::snapshot::{self, BodySelection, BodyState, BodyStates, PhysicsSnapshotFilter};
use crate::types::{
    finite, finite_pos, finite_vec, unit_quat, BodyDesc, BodyHandle, BodyKind, BodyMotion, Ccd,
    CharacterContacts, ColliderDesc, ColliderHandle, CollisionLayer, CollisionMatrix, CombineMode,
    JointDesc, JointDrive, JointHandle, JointKind, LayerMask, MassProps, MaterialTable,
    PhysicsError, PhysicsMaterialId, ShapeRef, StaticBatchId,
};
use rapier3d::parry::shape::SharedShape;

use crate::unreached::{stays_apart, turn_between, Moving};
use cover::{add_push, most_pushed, Cover, Covers, Grip, COVERED};
use step::kept::Same;

/// The most ticks of rewind history (`physics.rewind_ticks`' range).
pub const MAX_REWIND_TICKS: u16 = 64;

/// Settings keys this crate reads, from `physics.settings.ron`.
pub const SETTING_KEYS: [&str; 14] = [
    "physics.backend",
    "physics.gravity",
    "physics.sim_workers",
    "physics.deterministic",
    "physics.substeps",
    "physics.sleep_linear_threshold",
    "physics.sleep_time_s",
    "physics.rolling_resistance",
    "physics.ccd_swept_speed_mps",
    "physics.batch_ray_bucket",
    "physics.max_active_bodies",
    "physics.rewind_ticks",
    "physics.rewind_max_colliders",
    "physics.region_size_m",
];

/// How a physics world is set up. [`PhysicsWorldDesc::from_settings`] reads the module settings.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsWorldDesc {
    pub gravity: Vec3,
    /// Must match the kernel `TickClock`.
    pub tick_hz: u32,
    /// Solver substeps per tick.
    pub substeps: u8,
    /// Forces the fixed tick length whatever `dt` the caller passes.
    pub deterministic: bool,
    /// The fixed origin local `f32` coordinates are measured from.
    pub origin: WorldPos,
    pub sleep_linear_threshold: f32,
    pub sleep_time_s: f32,
    /// How much a ball, cylinder or capsule that rolls is held back, as a share of its weight at its radius: 0.01 takes 0.07 m/s a second from
    /// a ball. At 0 one that rolls to and fro in a hollow never stops, and what it touches never sleeps. A material's own
    /// goes before it. Not on the `rapier` backend.
    /// `physics.rolling_resistance`.
    pub rolling_resistance: f32,
    /// Bodies with [`Ccd::Swept`] use time-of-impact sweeps above this speed. Speculative
    /// contacts reach as far as a body moves in one tick at this speed.
    pub ccd_swept_speed_mps: f32,
    /// Rays per job in [`SceneQuery::batch_raycast`].
    pub batch_ray_bucket: u32,
    /// Contact impulse (N·s) at which a pair raises [`CollisionEvent::Impact`].
    pub impact_impulse_threshold: f32,
    /// Most awake dynamic bodies at once. [`PhysicsWorld::create_body`] refuses a dynamic body
    /// past it with [`PhysicsError::TooManyBodies`].
    pub max_active_bodies: u32,
    pub matrix: CollisionMatrix,
    pub materials: MaterialTable,
    /// Ticks of history the [`RewindBuffer`] keeps; 0 turns rewind off. `physics.rewind_ticks`.
    pub rewind_ticks: u16,
    /// Most hit-relevant colliders per rewind slot, and most removed-cover records.
    /// `physics.rewind_max_colliders`.
    pub rewind_max_colliders: u32,
    /// Job threads for the [`crate::SimJobs`] [`crate::PhysicsPlugin`] inserts when a game gives
    /// none; 0 picks [`PhysicsWorldDesc::sim_job_workers`]' default. `physics.sim_workers`
    /// (PHYS-43).
    pub sim_workers: u32,
    /// A grid of regions, each with its own origin and backend world (PHYS-06a). `None`: one
    /// region at `origin`, the world every game built before regions.
    pub regions: Option<RegionGrid>,
    /// The region width [`PhysicsWorldDesc::grid_at`] uses, in whole metres.
    /// `physics.region_size_m`; read only when a game asks for a grid.
    pub region_size_m: f64,
    /// Finds the step's contacts with the in-house kernel (PHYS-09c) instead of the backend's. A game chooses
    /// the whole step with `physics.backend`.
    #[doc(hidden)]
    pub in_house_detection: bool,
    /// Takes the whole step in-house (PHYS-10b), where [`PhysicsWorldDesc::in_house_detection`] is on too. The backend then only finds which colliders are near each other. Off
    /// where `physics.backend` is `rapier`.
    #[doc(hidden)]
    pub in_house_step: bool,
}

impl Default for PhysicsWorldDesc {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            tick_hz: 60,
            substeps: 4,
            deterministic: false,
            origin: WorldPos::ORIGIN,
            sleep_linear_threshold: 0.05,
            sleep_time_s: 0.5,
            rolling_resistance: 0.01,
            ccd_swept_speed_mps: 30.0,
            batch_ray_bucket: 64,
            impact_impulse_threshold: 1.0,
            max_active_bodies: 20_000,
            matrix: CollisionMatrix::all(),
            materials: MaterialTable::new(),
            rewind_ticks: 48,
            rewind_max_colliders: 6000,
            sim_workers: 0,
            regions: None,
            region_size_m: 2048.0,
            #[cfg(feature = "test-faults")]
            in_house_detection: crate::faults::in_house_detection(),
            #[cfg(not(feature = "test-faults"))]
            in_house_detection: true,
            #[cfg(feature = "test-faults")]
            in_house_step: crate::faults::in_house_step(),
            #[cfg(not(feature = "test-faults"))]
            in_house_step: true,
        }
    }
}

impl PhysicsWorldDesc {
    /// What decides a tick, by the names of the settings and as text: a client that predicts must have the same as its server
    /// (NETC-59). What a world is made of (materials, layers, regions) is its game's to keep the same.
    pub fn deciding(&self) -> Vec<(&'static str, String)> {
        // Minus nothing is nothing.
        let text = |v: f32| format!("{:?}", v + 0.0);
        let is_in_house = self.steps_in_house();
        let g = self.gravity;
        vec![
            (
                "physics.backend",
                if is_in_house { "engine" } else { "rapier" }.to_owned(),
            ),
            (
                "physics.ccd_swept_speed_mps",
                text(self.ccd_swept_speed_mps),
            ),
            ("physics.gravity", [g.x, g.y, g.z].map(text).join(" ")),
            (
                "physics.sleep_linear_threshold",
                text(self.sleep_linear_threshold),
            ),
            ("physics.sleep_time_s", text(self.sleep_time_s)),
            ("physics.tick_hz", self.tick_hz.to_string()),
            // The engine's step has a number of substeps of its own, and the backend's brakes nothing that rolls.
            if is_in_house {
                ("physics.rolling_resistance", text(self.rolling_resistance))
            } else {
                ("physics.substeps", self.substeps.to_string())
            },
        ]
    }

    /// The defaults with every live physics setting applied.
    pub fn from_settings(values: &Resolved) -> Self {
        let mut desc = Self::default();
        desc.apply_settings(values);
        desc
    }

    /// Applies the live settings in [`SETTING_KEYS`] that `values` holds.
    pub fn apply_settings(&mut self, values: &Resolved) {
        self.apply_with(|key| values.get(key).cloned());
    }

    /// Applies cvars with the same names as the settings, such as `physics.substeps`.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_with(|key| cvars.get::<SettingValue>(key).ok());
    }

    fn apply_with(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        let num = |key: &str| get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(g) = num("physics.gravity") {
            self.gravity = Vec3::new(0.0, -(g as f32), 0.0);
        }
        if let Some(on) = get("physics.deterministic").and_then(|v| v.as_bool()) {
            self.deterministic = on;
        }
        // Another value than the two is no choice of this build's, and leaves what is set.
        let backend = get("physics.backend").and_then(|v| v.as_str().map(str::to_owned));
        match backend.as_deref() {
            Some("engine") => (self.in_house_detection, self.in_house_step) = (true, true),
            Some("rapier") => (self.in_house_detection, self.in_house_step) = (false, false),
            _ => {}
        }
        if let Some(n) = num("physics.substeps") {
            self.substeps = n.clamp(1.0, 16.0) as u8;
        }
        if let Some(v) = num("physics.sleep_linear_threshold") {
            self.sleep_linear_threshold = v.max(0.0) as f32;
        }
        if let Some(v) = num("physics.sleep_time_s") {
            self.sleep_time_s = v.max(0.0) as f32;
        }
        if let Some(v) = num("physics.rolling_resistance") {
            self.rolling_resistance = v.clamp(0.0, 0.1) as f32;
        }
        if let Some(v) = num("physics.ccd_swept_speed_mps") {
            self.ccd_swept_speed_mps = v.max(0.0) as f32;
        }
        if let Some(v) = num("physics.batch_ray_bucket") {
            self.batch_ray_bucket = v.clamp(1.0, 65536.0) as u32;
        }
        if let Some(v) = num("physics.max_active_bodies") {
            self.max_active_bodies = v.clamp(1.0, f64::from(u32::MAX)) as u32;
        }
        if let Some(v) = num("physics.rewind_ticks") {
            self.rewind_ticks = v.clamp(0.0, f64::from(MAX_REWIND_TICKS)) as u16;
        }
        if let Some(v) = num("physics.sim_workers") {
            self.sim_workers = v.clamp(0.0, 64.0) as u32;
        }
        if let Some(v) = num("physics.region_size_m") {
            self.region_size_m = v.round().clamp(256.0, RegionGrid::MAX_SIZE_M);
        }
        if let Some(v) = num("physics.rewind_max_colliders") {
            self.rewind_max_colliders = v.clamp(256.0, 16384.0) as u32;
        }
    }

    /// The worker count of the simulation's default jobs: `sim_workers`, or for 0 one fewer than
    /// the machine's cores, at most 8 (none on one core, or where the count is unknown). One fewer,
    /// because the thread that starts a batch helps run it.
    pub fn sim_job_workers(&self) -> usize {
        match self.sim_workers {
            0 => std::thread::available_parallelism()
                .map_or(0, |n| n.get() - 1)
                .min(8),
            n => n.min(64) as usize,
        }
    }

    /// A region grid anchored at `anchor` with [`PhysicsWorldDesc::region_size_m`] regions, for
    /// [`PhysicsWorldDesc::regions`].
    pub fn grid_at(&self, anchor: WorldPos) -> Result<RegionGrid, PhysicsError> {
        RegionGrid::new(anchor, self.region_size_m)
    }

    pub fn validate(&self) -> Result<(), PhysicsError> {
        let bad = |msg: String| Err(PhysicsError::InvalidDesc(msg));
        if let Some(grid) = &self.regions {
            RegionGrid::new(grid.anchor, grid.size_m)?;
        }
        if !(10..=240).contains(&self.tick_hz) {
            return bad(format!("tick_hz {} is outside 10..=240", self.tick_hz));
        }
        if self.substeps == 0 {
            return bad("substeps must be at least 1".into());
        }
        if self.max_active_bodies == 0 {
            return bad("max_active_bodies must be at least 1".into());
        }
        if self.rewind_ticks > MAX_REWIND_TICKS {
            return bad(format!(
                "rewind_ticks {} is over {MAX_REWIND_TICKS}",
                self.rewind_ticks
            ));
        }
        if self.rewind_ticks > 0 && self.rewind_max_colliders == 0 {
            return bad("rewind_max_colliders must be at least 1 while rewind is on".into());
        }
        finite_vec("gravity", self.gravity)?;
        finite_pos("origin", self.origin)?;
        for (name, value) in [
            ("sleep_linear_threshold", self.sleep_linear_threshold),
            ("sleep_time_s", self.sleep_time_s),
            ("rolling_resistance", self.rolling_resistance),
            ("ccd_swept_speed_mps", self.ccd_swept_speed_mps),
            ("impact_impulse_threshold", self.impact_impulse_threshold),
        ] {
            if !value.is_finite() || value < 0.0 {
                return bad(format!("{name} is {value}"));
            }
        }
        Ok(())
    }

    /// Whether the whole step is taken in-house.
    fn steps_in_house(&self) -> bool {
        self.in_house_step && self.in_house_detection
    }

    /// How many steps a tick is solved in, each of which adds its part of gravity. The step that is taken in-house has its own
    /// number, for its stiffness is worked out for it.
    pub fn substeps_in_tick(&self) -> u32 {
        match self.steps_in_house() {
            true => step::substeps(self.tick_dt()),
            false => u32::from(self.substeps.max(1)),
        }
    }

    /// Seconds per tick.
    pub fn tick_dt(&self) -> f32 {
        1.0 / self.tick_hz as f32
    }
}

/// Physics events, sent to the ECS after each step in a fixed order.
///
/// Only colliders and bodies that carry an entity raise events.
#[derive(Clone, Debug, PartialEq)]
pub enum CollisionEvent {
    ContactBegin {
        a: Entity,
        b: Entity,
    },
    ContactEnd {
        a: Entity,
        b: Entity,
    },
    TriggerEnter {
        sensor: Entity,
        other: Entity,
    },
    TriggerExit {
        sensor: Entity,
        other: Entity,
    },
    /// A pair's contact impulse rose above `impact_impulse_threshold` this step. `point` is the
    /// middle of where they touch, by how hard each part of it pushed.
    Impact {
        a: Entity,
        b: Entity,
        point: WorldPos,
        normal: Vec3,
        impulse: f32,
        material_a: PhysicsMaterialId,
        material_b: PhysicsMaterialId,
    },
    JointBroken {
        joint: Entity,
    },
    Sleep {
        body: Entity,
    },
    Wake {
        body: Entity,
    },
}

impl Event for CollisionEvent {}

impl CollisionEvent {
    fn sort_key(&self) -> (u8, u64, u64) {
        match self {
            Self::ContactBegin { a, b } => (0, a.to_bits(), b.to_bits()),
            Self::ContactEnd { a, b } => (1, a.to_bits(), b.to_bits()),
            Self::TriggerEnter { sensor, other } => (2, sensor.to_bits(), other.to_bits()),
            Self::TriggerExit { sensor, other } => (3, sensor.to_bits(), other.to_bits()),
            Self::Impact { a, b, .. } => (4, a.to_bits(), b.to_bits()),
            Self::JointBroken { joint } => (5, joint.to_bits(), 0),
            Self::Sleep { body } => (6, body.to_bits(), 0),
            Self::Wake { body } => (7, body.to_bits(), 0),
        }
    }
}

/// Static geometry changed: navigation and cover caches should rebuild inside these bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryChanged {
    pub min: WorldPos,
    pub max: WorldPos,
    pub layers: LayerMask,
    pub tick: u64,
}

impl Event for GeometryChanged {}

/// Body counts for stats and the debug overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicsStats {
    pub dynamic: usize,
    pub kinematic: usize,
    pub statics: usize,
    pub sleeping: usize,
    pub colliders: usize,
    pub joints: usize,
    pub tick: u64,
    /// Regions that hold something; 1 for a world without a grid.
    pub regions: u32,
    /// Regions the last step stepped (PHYS-06a).
    pub regions_active: u32,
    /// Bodies outside their region's core and seam margin: of a group that no region's margin
    /// holds (PHYS-53), or teleported since the last step.
    pub beyond_margin: u32,
    /// Squares of 64 m past their region's margin that such bodies are over, or were in the last
    /// second or the rewind window: the region has copies of what is static there (PHYS-53).
    pub far_squares: u32,
    /// Bodies moved to another region at the start of a step since the world was made
    /// (PHYS-06e); 0 for a world without a grid, as are the three counts below.
    pub transfers: u64,
    /// Groups in the last step whose bodies touch or are joined and sit across a region edge,
    /// each simulated in one region.
    pub seam_groups: u32,
    /// Of those, the groups that reach further than a region's frame does, about 7 km, cut at the
    /// edge for the step.
    pub split_groups: u32,
    /// Kinematic copies of a neighbour's bodies in the regions the last step stepped.
    pub ghosts: u32,
    /// Overlaps parted since the world was made, or on a grid since each region it has now was, whose push
    /// the search did not prove the least, to tolerance (PHYS-09c); 0 unless in-house detection is on.
    pub unproven_pushes: u64,
}

#[derive(Clone, Copy, Debug)]
struct BodyMeta {
    kind: BodyKind,
    ccd: Ccd,
    explicit_mass: bool,
    entity: Option<Entity>,
    sleeping: bool,
    /// The farthest any collider attached so far reaches from the body's origin (PHYS-06e).
    radius: f32,
    /// Whether any of those was a sensor (PHYS-82d).
    has_sensor: bool,
}

/// A collider checked and ready to insert.
struct ReadyCollider {
    shape: SharedShape,
    triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
    local: Pose,
}

#[derive(Clone, Debug)]
struct ColliderMeta {
    body: BodyHandle,
    entity: Option<Entity>,
    layer: CollisionLayer,
    sensor: bool,
    user_tag: u32,
    material: PhysicsMaterialId,
    hit_relevant: bool,
    character: bool,
    contacts: CharacterContacts,
    triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
}

#[derive(Clone, Copy, Debug)]
struct JointMeta {
    entity: Option<Entity>,
    break_force: Option<f32>,
    break_torque: Option<f32>,
    /// Whether it is of a kind that takes a drive.
    is_driven: bool,
    /// The springs past the ends of its ways, along the axes and then about them: how often a second they swing and how damped.
    /// The backend has no place for them.
    springs: [Option<[f32; 2]>; 6],
}

/// Everything a snapshot restores. The backend sets are cloned as a whole.
#[derive(Clone)]
struct State {
    tick: u64,
    params: rp::IntegrationParameters,
    islands: rp::IslandManager,
    broad_phase: rp::BroadPhaseBvh,
    narrow_phase: rp::NarrowPhase,
    bodies: rp::RigidBodySet,
    colliders: rp::ColliderSet,
    impulse_joints: rp::ImpulseJointSet,
    multibody_joints: rp::MultibodyJointSet,
    soft_bodies: rp::SoftBodySet,
    ccd_solver: rp::CCDSolver,
    body_meta: BTreeMap<BodyHandle, BodyMeta>,
    collider_meta: BTreeMap<ColliderHandle, ColliderMeta>,
    covers: Covers,
    joint_meta: BTreeMap<JointHandle, JointMeta>,
    /// Kept for one step so the backend's stop events for removed colliders can be reported.
    removed_colliders: BTreeMap<ColliderHandle, ColliderMeta>,
    entity_bodies: BTreeMap<u64, BodyHandle>,
    /// The pairs whose impact was told of and is not over, in order.
    impact_pairs: Vec<(ColliderHandle, ColliderHandle)>,
    world_anchor: Option<BodyHandle>,
    ecs: crate::ecs::EcsLinks,
    /// How each kinematic body that moved in the last step moved, for carrying what rides it.
    moves: BTreeMap<BodyHandle, BodyMove>,
    /// Hit-relevant colliders on dynamic and kinematic bodies, with their body and its kind
    /// (which never changes): what each rewind slot records.
    hit_index: BTreeMap<ColliderHandle, (BodyHandle, BodyKind)>,
    /// Static collider batches (PHYS-06b), and the slots their ids come from.
    batches: BTreeMap<StaticBatchId, batches::BatchRecord>,
    batch_slots: crate::region::Slots<()>,
    /// Changes with every batch insert or remove, from a counter outside the state, so a
    /// restore to another set of batches never matches the layer a query keeps.
    batch_epoch: u64,
    /// Static groups, compounds and frozen bodies (PHYS-13a).
    bulk: bulk::BulkState,
    /// A region's part of the seams (PHYS-06e); unused without a grid.
    seam: seams::RegionSeam,
    /// The kernel's forms of the colliders' shapes, with in-house detection on (PHYS-09c).
    shapes: Option<Arc<Shapes>>,
    /// The pairs and their contacts, with the step in-house (PHYS-10b).
    own: Option<step::Own>,
    /// The bodies held out of this tick's step ([`PhysicsWorld::hold_body`]), which are turned off in `bodies`.
    held: BTreeSet<BodyHandle>,
    /// The bodies held out of the last step, until the next one starts: no scene query hits
    /// them and no rewind slot records them, so the tick a body is made in ends as it would
    /// with the body not made yet.
    rested: BTreeSet<BodyHandle>,
}

/// A copy of a world's mutable state, for rollback, replays and tests: either everything
/// ([`PhysicsWorld::snapshot`]) or the state of chosen bodies
/// ([`PhysicsWorld::snapshot_filtered`], or read from bytes). See [`crate::snapshot`] for what a
/// body-state snapshot keeps.
#[derive(Clone)]
pub struct PhysicsSnapshot {
    tick: u64,
    layout: u64,
    content: Content,
}

#[derive(Clone)]
enum Content {
    Full(Box<State>),
    Bodies(BodyStates),
    /// A full snapshot of a world with a region grid.
    Grid(Box<grid::GridSnapshot>),
}

impl Default for PhysicsSnapshot {
    /// An empty body-state snapshot, for the `_into` calls to fill. Restoring it before it is
    /// filled is [`PhysicsError::SnapshotMismatch`].
    fn default() -> Self {
        Self {
            tick: 0,
            layout: 0,
            content: Content::Bodies(BodyStates::default()),
        }
    }
}

impl PhysicsSnapshot {
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Whether this is a full in-memory snapshot (contact cache and all) rather than body states.
    pub fn is_full(&self) -> bool {
        matches!(self.content, Content::Full(_) | Content::Grid(_))
    }

    /// The body states this snapshot holds, in handle order. A full snapshot gives every body's.
    pub fn bodies(&self) -> Vec<BodyState> {
        let mut out = Vec::new();
        self.bodies_into(&mut out);
        out
    }

    /// [`PhysicsSnapshot::bodies`] into `out`, which is cleared first and keeps its capacity.
    pub fn bodies_into(&self, out: &mut Vec<BodyState>) {
        out.clear();
        match &self.content {
            Content::Full(state) => {
                let mut states = BodyStates {
                    bodies: std::mem::take(out),
                    joints: Vec::new(),
                    ..BodyStates::default()
                };
                fill_body_states(state, &BodySelection::All, &mut states)
                    .expect("selecting every body cannot name an unknown one");
                *out = states.bodies;
            }
            Content::Bodies(states) => out.extend_from_slice(&states.bodies),
            Content::Grid(snap) => out.extend_from_slice(&snap.body_states().bodies),
        }
    }

    /// The versioned binary format (`MPSN`): the header, then each body field as its own array,
    /// then the joints among the kept bodies. A full snapshot writes every body's state; the
    /// contact cache is never written.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.to_bytes_into(&mut out);
        out
    }

    /// [`PhysicsSnapshot::to_bytes`] into `out`, which is cleared first and keeps its capacity.
    pub fn to_bytes_into(&self, out: &mut Vec<u8>) {
        out.clear();
        match &self.content {
            Content::Full(state) => {
                let mut states = BodyStates::default();
                fill_body_states(state, &BodySelection::All, &mut states)
                    .expect("selecting every body cannot name an unknown one");
                state.keep_all(&mut states);
                snapshot::write_into(self.layout, self.tick, &states, out);
            }
            Content::Bodies(states) => snapshot::write_into(self.layout, self.tick, states, out),
            Content::Grid(snap) => {
                snapshot::write_into(self.layout, self.tick, &snap.body_states(), out);
            }
        }
    }

    /// Reads [`PhysicsSnapshot::to_bytes`]. Never panics: malformed bytes are
    /// [`PhysicsError::SnapshotCorrupt`] and another version is
    /// [`PhysicsError::SnapshotMismatch`].
    pub fn from_bytes(data: &[u8]) -> Result<Self, PhysicsError> {
        let mut out = Self::default();
        out.read_bytes(data)?;
        Ok(out)
    }

    /// [`PhysicsSnapshot::from_bytes`] into this snapshot, reusing its body and joint buffers
    /// when it holds body states. On an error it is left an empty body-state snapshot.
    pub fn read_bytes(&mut self, data: &[u8]) -> Result<(), PhysicsError> {
        let mut states = match std::mem::take(&mut self.content) {
            Content::Bodies(states) => states,
            Content::Full(_) | Content::Grid(_) => BodyStates::default(),
        };
        self.tick = 0;
        self.layout = 0;
        let read = snapshot::read_into(data, &mut states);
        if read.is_err() {
            states.kept = None;
            states.bodies.clear();
            states.joints.clear();
            states.hung.clear();
        }
        self.content = Content::Bodies(states);
        let header = read?;
        self.tick = header.tick;
        self.layout = header.layout;
        Ok(())
    }
}

impl Default for Content {
    fn default() -> Self {
        Content::Bodies(BodyStates::default())
    }
}

/// The state of the selected bodies, and the joints whose two bodies are both selected, into
/// `out` (cleared first). `All` and `Moving` walk the backend's body arena beside the body
/// metadata, both in handle order, so no body costs a map lookup.
fn fill_body_states(
    state: &State,
    selection: &BodySelection,
    out: &mut BodyStates,
) -> Result<(), PhysicsError> {
    out.bodies.clear();
    out.joints.clear();
    out.hung.clear();
    let mut moves = state.moves.iter().peekable();
    let mut push = |bodies: &mut Vec<BodyState>, handle: BodyHandle, kind, rb: &rp::RigidBody| {
        while moves.next_if(|(h, _)| **h < handle).is_some() {}
        let moved = moves.next_if(|(h, _)| **h == handle).map(|(_, m)| *m);
        let next = rb.next_position();
        bodies.push(BodyState {
            handle,
            kind,
            translation: m3(rb.translation()),
            rotation: mquat(*rb.rotation()),
            linvel: m3(rb.linvel()),
            angvel: m3(rb.angvel()),
            sleeping: rb.is_sleeping(),
            time_since_can_sleep: rb.activation().time_since_can_sleep,
            next_translation: m3(next.translation),
            next_rotation: mquat(next.rotation),
            moved,
            region: RegionId::ZERO,
        });
    };
    match selection {
        BodySelection::All | BodySelection::Moving => {
            let moving = matches!(selection, BodySelection::Moving);
            out.bodies.reserve(state.body_meta.len());
            let mut metas = state.body_meta.iter().peekable();
            // The arena iterates by index, and a live index has one generation, so this is
            // handle order; bodies outside the metadata (the joint anchor) are skipped.
            for (raw, rb) in state.bodies.iter() {
                let handle = body_handle(raw);
                while metas.next_if(|(h, _)| **h < handle).is_some() {}
                let Some((_, meta)) = metas.next_if(|(h, _)| **h == handle) else {
                    continue;
                };
                if moving && meta.kind == BodyKind::Static {
                    continue;
                }
                push(&mut out.bodies, handle, meta.kind, rb);
            }
            debug_assert_eq!(
                out.bodies.len(),
                state
                    .body_meta
                    .values()
                    .filter(|m| !moving || m.kind != BodyKind::Static)
                    .count(),
                "rapier's body arena no longer iterates in handle order"
            );
        }
        BodySelection::Only(list) => {
            let sorted;
            let list: &[BodyHandle] = if list.windows(2).all(|w| w[0] < w[1]) {
                list
            } else {
                let mut l = list.clone();
                l.sort();
                l.dedup();
                sorted = l;
                &sorted
            };
            if let Some(h) = list.iter().find(|h| !state.body_meta.contains_key(h)) {
                return Err(PhysicsError::StaleHandle(h.to_bits()));
            }
            out.bodies.reserve(list.len());
            for handle in list {
                let (Some(meta), Some(rb)) = (
                    state.body_meta.get(handle),
                    state.bodies.get(raw_body(*handle)),
                ) else {
                    continue;
                };
                push(&mut out.bodies, *handle, meta.kind, rb);
            }
        }
    }
    for h in state.joint_meta.keys() {
        if let Some(j) = state.impulse_joints.get(raw_joint(*h)) {
            out.push_joint(*h, [j.body1(), j.body2()].map(body_handle).map(Some));
        }
    }
    Ok(())
}

impl State {
    /// Adds what the in-house step keeps of the moving bodies in `out`, of a world without regions.
    fn keep_all(&self, out: &mut BodyStates) {
        if self.own.is_none() {
            out.kept = None;
            return;
        }
        let kept = out.kept.get_or_insert_default();
        kept.clear();
        let moving = out.bodies.iter().filter(|b| b.kind != BodyKind::Static);
        self.keep(moving.map(|b| b.handle), &Same, kept);
    }
}

#[derive(Default)]
struct Published {
    query: Option<Arc<SceneQuery>>,
    /// [`PhysicsWorld::query_statics`]'s snapshot, kept while the loose statics' tree and the
    /// batch epoch it was made from are the current ones.
    statics_query: Option<(Arc<QueryTree>, u64, Arc<SceneQuery>)>,
    /// The loose statics' tree: every static collider not in a batch.
    statics: Option<Arc<QueryTree>>,
    /// The static batches' layer, kept across queries and changed one leaf per insert or
    /// remove while its epoch is the state's (PHYS-06b).
    batches: Option<Arc<crate::query::BatchLayer>>,
}

/// Physics state for one ECS world.
pub struct PhysicsWorld {
    desc: PhysicsWorldDesc,
    state: State,
    /// Finds the contacts, with in-house detection on (PHYS-09c). The narrow phase holds it too.
    detector: Option<Arc<Detector>>,
    pipeline: rp::PhysicsPipeline,
    /// Working memory of the in-house step, outside [`State`] as it keeps nothing between steps.
    stepper: step::Stepper,
    /// This step's `impact_pairs` as they are gathered.
    impacts_now: Vec<(ColliderHandle, ColliderHandle)>,
    published: Mutex<Published>,
    /// See [`PhysicsWorld::body_tree_builds`].
    body_tree_builds: AtomicU64,
    events: Vec<CollisionEvent>,
    geometry_changes: Vec<GeometryChanged>,
    /// One backend shape per cooked content hash, alive while a collider (or a snapshot) holds it.
    cooked_shapes: BTreeMap<[u8; 32], Weak<dyn rapier3d::parry::shape::Shape>>,
    /// How many of them there may be before the unused ones are looked for.
    cooked_sweep: usize,
    /// Outside [`State`], so snapshots, hashes and restores never copy it.
    rewind: Option<RewindBuffer>,
    /// Bodies teleported or restored since the last rewind slot: their next entries do not
    /// interpolate from the previous slot.
    rewind_jumps: BTreeSet<BodyHandle>,
    rewind_jump_all: bool,
    /// Buffers `step_subset` reuses, so a run allocates only while they grow.
    subset: SubsetScratch,
    /// Whether the `physics.step` system steps this world (NETC-13).
    step_mode: crate::ecs::StepMode,
    /// Entities (by bits) whose next body from the ECS sync is left out of the step that
    /// follows ([`PhysicsWorld::hold_first_step`]). Sorted, so the order never depends on the order of the requests.
    hold_requests: BTreeSet<u64>,
    /// Whether [`PhysicsWorld::rebind_entity`] may be used ([`PhysicsWorld::set_allow_rebind`]).
    allow_rebind: bool,
    /// The last batch epoch handed out (see `State::batch_epoch`).
    batch_epochs: u64,
    /// The regions of a world built with a [`RegionGrid`] (PHYS-06a); `None` for a world
    /// without one, whose own `state` holds everything.
    grid: Option<Box<grid::Grid>>,
    /// In a region of a grid world: the last step's contact events, for the grid to report.
    /// `None` in every other world.
    region_events: Option<Box<seams::RawEvents>>,
    /// In a region of a grid world: whether the current step runs this region.
    stepping: bool,
}

/// What one `step_subset` call swaps and puts back.
#[derive(Default)]
struct SubsetScratch {
    /// The listed bodies, sorted, without duplicates.
    listed: Vec<BodyHandle>,
    /// Boxes the listed and kinematic bodies can reach this tick.
    reach: Vec<Aabb>,
    /// Unlisted dynamic bodies held as kinematic proxies, sorted, with their states.
    proxies: BodyStates,
    /// The proxy search: bodies still to visit, and a mark per body index (`epoch` when chosen).
    queue: Vec<BodyHandle>,
    chosen: Vec<BodyHandle>,
    mark: Vec<u32>,
    epoch: u32,
    /// Each proxy's CCD flag, in proxy order.
    ccd: Vec<bool>,
    /// Each proxy collider's own active collision types.
    types: Vec<(rp::ColliderHandle, rp::ActiveCollisionTypes)>,
    /// In a region: bodies the grid wants held as proxies if they are not listed, since their
    /// contacts are not in this region's pairs yet (PHYS-06e).
    forced: Vec<BodyHandle>,
    /// In a region: the bodies of the call's list that are in it.
    here: Vec<BodyHandle>,
}

impl SubsetScratch {
    /// Begins a new search with no body chosen.
    fn start_search(&mut self) {
        self.queue.clear();
        self.chosen.clear();
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.mark.iter_mut().for_each(|m| *m = 0);
            self.epoch = 1;
        }
    }
}

fn lock(m: &Mutex<Published>) -> MutexGuard<'_, Published> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn raw_body(h: BodyHandle) -> rp::RigidBodyHandle {
    rp::RigidBodyHandle::from_raw_parts(h.index(), h.generation())
}

fn body_handle(h: rp::RigidBodyHandle) -> BodyHandle {
    let (i, g) = h.into_raw_parts();
    BodyHandle::new(i, g)
}

fn raw_collider(h: ColliderHandle) -> rp::ColliderHandle {
    rp::ColliderHandle::from_raw_parts(h.index(), h.generation())
}

fn collider_handle(h: rp::ColliderHandle) -> ColliderHandle {
    let (i, g) = h.into_raw_parts();
    ColliderHandle::new(i, g)
}

fn raw_joint(h: JointHandle) -> rp::ImpulseJointHandle {
    rp::ImpulseJointHandle::from_raw_parts(h.index(), h.generation())
}

fn joint_handle(h: rp::ImpulseJointHandle) -> JointHandle {
    let (i, g) = h.into_raw_parts();
    JointHandle::new(i, g)
}

fn combine(mode: CombineMode) -> rp::CoefficientCombineRule {
    match mode {
        CombineMode::Average => rp::CoefficientCombineRule::Average,
        CombineMode::Min => rp::CoefficientCombineRule::Min,
        CombineMode::Max => rp::CoefficientCombineRule::Max,
        CombineMode::Multiply => rp::CoefficientCombineRule::Multiply,
    }
}

/// A material's rolling resistance, to put in its collider's user data above the layer and the seams' flags.
fn rolling_bits(of: Option<f32>) -> u128 {
    of.map_or(0, |v| (1 << 64) | u128::from(v.to_bits()) << 32)
}

/// What [`rolling_bits`] put there.
fn rolling_of(collider: &rp::Collider) -> Option<f32> {
    let bits = collider.user_data;
    (bits >> 64 & 1 == 1).then(|| f32::from_bits((bits >> 32) as u32))
}

/// Where a collider's rank is in its user data, above what [`rolling_bits`] put there, and where a body's is, above its
/// entity.
const COLLIDER_RANK: u32 = 65;
const BODY_RANK: u32 = 64;

/// A thing's place among others, by the engine's handle, which it keeps from region to region: 63 bits, and none is 0.
/// Two that differ only in the top of their generations have the same.
fn rank_bits(index: u32, generation: u32) -> u128 {
    1 << 61 | u128::from(index) << 29 | u128::from(generation & (u32::MAX >> 3))
}

/// The same for a collider. Those whose body is fixed when they are made come first, for the solver is quicker with contacts whose
/// first body stands still. Freezing and thawing leave it, for pairs are in order of it.
fn collider_rank_bits(index: u32, generation: u32, is_still: bool) -> u128 {
    u128::from(!is_still) << 62 | rank_bits(index, generation)
}

/// User data with `rank` at `from`, in place of one that it may have: a piece broken out of a wall keeps its data and gets
/// another handle.
fn ranked(data: u128, from: u32, rank: u128) -> u128 {
    data & ((1 << from) - 1) | rank << from
}

/// A collider's rank, 0 for one that has no handle but its region's.
pub(crate) fn rank_of(collider: &rp::Collider) -> u64 {
    (collider.user_data >> COLLIDER_RANK) as u64
}

/// The same for a body.
fn body_rank(body: &rp::RigidBody) -> u64 {
    (body.user_data >> BODY_RANK) as u64
}

/// Layer filtering through the collision matrix. The layer lives in the collider's user data.
struct Hooks<'a> {
    matrix: &'a CollisionMatrix,
    gravity: Vector,
    dt: f32,
    /// Up to this distance a contact is one of any body's, fast or not.
    prediction: f32,
    /// Shapes that stay further apart than this do not meet.
    apart: f32,
    detector: Option<&'a Detector>,
    materials: &'a MaterialTable,
    covers: &'a Covers,
}

impl Hooks<'_> {
    /// A collider of a pair as its body moves this tick, before the solver.
    fn moving<'c>(
        &self,
        collider: &'c rp::Collider,
        body: Option<&rp::RigidBody>,
        point: Vector,
    ) -> Moving<'c> {
        let still = (Vector::ZERO, Vector::ZERO, Vector::ZERO);
        let (center, path, turn) = body.map_or(still, |rb| {
            let center = rb.center_of_mass();
            if rb.body_type() == rp::RigidBodyType::KinematicPositionBased {
                // Its velocity is still the last tick's: the backend works it out after this.
                let (from, to) = (rb.position(), rb.next_position());
                let path = *to * from.inverse_transform_point(center) - center;
                return (center, path, turn_between(from, to));
            }
            let mut v = rb.linvel();
            if rb.is_dynamic() {
                v += self.gravity * (rb.gravity_scale() * self.dt);
                v += rb.user_force() * (rb.mass_properties().local_mprops.inv_mass * self.dt);
            }
            (center, v * self.dt, rb.angvel() * self.dt)
        });
        Moving {
            shape: collider.shape(),
            pose: *collider.position(),
            center,
            path,
            turn,
            point,
        }
    }

    fn allowed(&self, ctx: &rp::PairFilterContext) -> bool {
        let [a, b] = [ctx.collider1, ctx.collider2].map(|h| ctx.colliders.get(h));
        self.layers_meet(a, b)
    }

    fn layers_meet(&self, a: Option<&rp::Collider>, b: Option<&rp::Collider>) -> bool {
        let layer = |c: Option<&rp::Collider>| {
            c.and_then(|c| CollisionLayer::new(c.user_data as u8))
                .unwrap_or_default()
        };
        self.matrix.collides(layer(a), layer(b))
    }

    /// Whether `ground`, of a body that is not dynamic, may hold `c` up. The copy of another region's dynamic body is moved like a
    /// kinematic one, and holds nothing.
    fn is_ground(&self, c: &rp::Collider, ground: &rp::Collider) -> bool {
        ground.user_data & (seams::GHOST | seams::SOLID) != seams::GHOST
            && self.layers_meet(Some(c), Some(ground))
    }

    fn solid_ghost(&self, ctx: &rp::PairFilterContext) -> bool {
        [ctx.collider1, ctx.collider2].into_iter().any(|h| {
            ctx.colliders
                .get(h)
                .is_some_and(|c| c.user_data & seams::SOLID != 0)
        })
    }

    /// Whether either collider is a ghost's (PHYS-06e), and if so whether the pair is detected:
    /// a ghost only meets the region's own moving bodies. A pair of two ghosts is their own
    /// region's, and a ghost on static geometry is seen where the body is.
    fn ghost(&self, ctx: &rp::PairFilterContext) -> Option<bool> {
        let ghost = |h: rp::ColliderHandle| {
            ctx.colliders
                .get(h)
                .is_some_and(|c| c.user_data & seams::GHOST != 0)
        };
        let (a, b) = (ghost(ctx.collider1), ghost(ctx.collider2));
        if !a && !b {
            return None;
        }
        let fixed = |h: Option<rp::RigidBodyHandle>| {
            h.and_then(|h| ctx.bodies.get(h))
                .is_none_or(|rb| rb.is_fixed())
        };
        Some(!(a && b) && !fixed(ctx.rigid_body1) && !fixed(ctx.rigid_body2))
    }
}

impl rp::PhysicsHooks for Hooks<'_> {
    fn filter_contact_pair(&self, ctx: &rp::PairFilterContext) -> Option<rp::SolverFlags> {
        if !self.allowed(ctx) {
            return None;
        }
        match self.ghost(ctx) {
            None => Some(rp::SolverFlags::COMPUTE_RIGID_IMPULSES),
            // A kinematic body's copy pushes as the body does.
            Some(true) if self.solid_ghost(ctx) => Some(rp::SolverFlags::COMPUTE_RIGID_IMPULSES),
            // Detected, never solved.
            Some(true) => Some(rp::SolverFlags::empty()),
            Some(false) => None,
        }
    }

    fn filter_intersection_pair(&self, ctx: &rp::PairFilterContext) -> bool {
        self.allowed(ctx) && self.ghost(ctx) != Some(false)
    }

    /// Drops the contacts with ground that other ground makes needless (PHYS-09d), with in-house detection,
    /// and the speculative contacts that the bodies' motion does not reach (PHYS-57). Only colliders of
    /// dynamic bodies that may have either ask for it.
    /// A manifold with a covered collider has the material of its part (PHYS-83).
    fn modify_solver_contacts(&self, ctx: &mut rp::ContactModificationContext) {
        self.cover(ctx);
        if let Some(d) = self.detector {
            d.weigh(ctx);
        }
        self.drop_unreached(ctx);
        if self.detector.is_some() {
            crate::detect::note_unsent(ctx);
        }
    }
}

impl Hooks<'_> {
    /// Whether the kernel finds the contacts of these two. Then a manifold is one of its patches, and names the parts of that
    /// one's nearest point.
    fn is_ours(&self, sides: [&rp::Collider; 2]) -> bool {
        let known = |d: &Detector| sides.iter().all(|c| d.form(c.shape()).is_some());
        self.detector.is_some_and(known)
    }

    /// Names the materials that the backend's contacts pushed most.
    fn name_pushed(&self, colliders: &rp::ColliderSet, collector: &mut Collector) {
        let forces = collector.forces.get_mut();
        let forces = forces.unwrap_or_else(PoisonError::into_inner);
        let pushes = collector.pushes.get_mut();
        let pushes = pushes.unwrap_or_else(PoisonError::into_inner);
        let sums = &mut collector.sums;
        for of in pushes.chunk_by(|p, q| p.force == q.force) {
            let force = &mut forces[of[0].force];
            let [Some(c1), Some(c2)] = [force.c1, force.c2].map(|h| colliders.get(h)) else {
                continue;
            };
            let is_ours = self.is_ours([c1, c2]);
            for (side, (h, c)) in [(force.c1, c1), (force.c2, c2)].into_iter().enumerate() {
                let Some(cover) = self.covers.get(h, c) else {
                    continue;
                };
                sums.clear();
                for p in of {
                    add_push(sums, cover.material(p.parts[side], is_ours), p.by);
                }
                force.materials[side] = most_pushed(sums);
            }
        }
        pushes.clear();
    }

    /// Gives a manifold the friction and restitution of the parts that it names.
    fn cover(&self, ctx: &mut rp::ContactModificationContext) {
        let sides = [ctx.collider1, ctx.collider2].map(|h| {
            let c = ctx.colliders.get(h)?;
            Some((c, self.covers.get(h, c)))
        });
        let [Some((c1, cover1)), Some((c2, cover2))] = sides else {
            return;
        };
        if cover1.is_none() && cover2.is_none() {
            return;
        }
        let is_ours = self.is_ours([c1, c2]);
        let Some(m) = ctx.rigid_mut() else {
            return;
        };
        let parts = [m.manifold.subshape1, m.manifold.subshape2];
        let [a, b] = [(c1, cover1, parts[0]), (c2, cover2, parts[1])].map(|(c, cover, part)| {
            let id = cover.map(|cover| cover.material(part, is_ours));
            id.map_or_else(|| Grip::of(c), |id| Grip::from(self.materials.get(id)))
        });
        (*m.friction, *m.restitution) = a.with(&b);
    }

    /// Takes away the speculative contacts that the bodies' motion does not reach (PHYS-57).
    fn drop_unreached(&self, ctx: &mut rp::ContactModificationContext) {
        #[cfg(feature = "test-faults")]
        if crate::faults::unreached_kept() {
            return;
        }
        // Nearly every manifold of a body at rest or slow.
        let near = |m: &rp::ModifiableManifold| {
            let mut contacts = m.solver_contacts.iter();
            contacts.all(|contact| contact.dist <= self.prediction)
        };
        if ctx.rigid().is_none_or(near) {
            return;
        }
        let of = |c, rb: Option<rp::RigidBodyHandle>| {
            Some((ctx.colliders.get(c)?, rb.and_then(|rb| ctx.bodies.get(rb))))
        };
        let (Some((c1, rb1)), Some((c2, rb2))) = (
            of(ctx.collider1, ctx.rigid_body1),
            of(ctx.collider2, ctx.rigid_body2),
        ) else {
            return;
        };
        let Some(manifold) = ctx.rigid_mut() else {
            return;
        };
        let normal = *manifold.normal;
        manifold.solver_contacts.retain(|contact| {
            contact.dist <= self.prediction
                || !stays_apart(
                    &self.moving(c1, rb1, contact.anchor1),
                    &self.moving(c2, rb2, contact.anchor2),
                    normal,
                    self.apart,
                )
        });
    }
}

struct RawForce {
    c1: rp::ColliderHandle,
    c2: rp::ColliderHandle,
    impulse: f32,
    normal: Vector,
    point: Vector,
    /// The one that was pushed most of each side that has a [`Cover`].
    materials: [Option<PhysicsMaterialId>; 2],
}

/// How hard two parts were pushed in the backend's step, where a side has a [`Cover`].
struct Pushed {
    /// Which of the forces it is of.
    force: usize,
    parts: [u32; 2],
    by: f32,
}

#[derive(Default)]
struct Collector {
    collisions: Mutex<Vec<rp::CollisionEvent>>,
    forces: Mutex<Vec<RawForce>>,
    /// What the backend's forces' materials are found from, those of one force together.
    pushes: Mutex<Vec<Pushed>>,
    /// To add those up.
    sums: Vec<(PhysicsMaterialId, f32)>,
}

impl rp::EventHandler for Collector {
    fn handle_collision_event(
        &self,
        _bodies: &rp::RigidBodySet,
        _colliders: &rp::ColliderSet,
        event: rp::CollisionEvent,
        _pair: Option<&rp::ContactPair>,
    ) {
        self.collisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }

    fn handle_contact_force_event(
        &self,
        dt: f32,
        _bodies: &rp::RigidBodySet,
        colliders: &rp::ColliderSet,
        pair: &rp::ContactPair,
        total_force_magnitude: f32,
    ) {
        // Of the points that the solver was given: the rest keep an impulse of before (PHYS-09d).
        let sent = |m: &'_ crate::detect::Manifold| -> f32 {
            let points = m.points.iter().enumerate();
            let sent = points.filter(|(i, _)| crate::detect::is_sent(m, *i));
            sent.map(|(_, p)| p.data.impulse).sum()
        };
        let manifolds = pair.solver_manifolds();
        let (mut impulse, (_, mut normal)) = (total_force_magnitude * dt, pair.max_impulse());
        if manifolds.iter().any(|m| m.data.user_data != 0) {
            (impulse, normal) = (0.0, Vector::ZERO);
            let mut most = 0.0;
            for m in manifolds {
                let pushed = sent(m);
                impulse += pushed;
                if pushed > most {
                    (most, normal) = (pushed, m.data.normal);
                }
            }
        }
        // The middle of what pushed, by how hard each point did: two flat sides meet in the middle
        // of where they touch, not at one of its corners.
        let (mut weight, mut middle) = (0.0, Vector::ZERO);
        let points = manifolds.iter().flat_map(|m| {
            let points = m.points.iter().enumerate();
            points.filter(|(i, _)| crate::detect::is_sent(m, *i))
        });
        for (_, contact) in points {
            let pushed = contact.data.impulse.max(0.0);
            weight += pushed;
            middle += contact.local_p1 * pushed;
        }
        let local = if weight > 0.0 {
            Some(middle / weight)
        } else {
            pair.find_deepest_contact().map(|(_, c)| c.local_p1)
        };
        let point = local
            .and_then(|local| colliders.get(pair.collider1).map(|c| c.position() * local))
            .unwrap_or(Vector::ZERO);
        let mut forces = self.forces.lock().unwrap_or_else(PoisonError::into_inner);
        let is_covered = |h| colliders.get(h).is_some_and(|c| c.user_data & COVERED != 0);
        if is_covered(pair.collider1) || is_covered(pair.collider2) {
            let mut pushes = self.pushes.lock().unwrap_or_else(PoisonError::into_inner);
            pushes.extend(manifolds.iter().map(|m| Pushed {
                force: forces.len(),
                parts: [m.subshape1, m.subshape2],
                by: sent(m),
            }));
        }
        forces.push(RawForce {
            c1: pair.collider1,
            c2: pair.collider2,
            impulse,
            normal,
            point,
            materials: [None; 2],
        });
    }

    fn handle_soft_body_tear_event(
        &self,
        _soft_bodies: &rp::SoftBodySet,
        _event: &rp::SoftBodyTearEvent,
    ) {
    }
}

/// World pose of a collider from its parent body, current even before the next step.
fn collider_pose(bodies: &rp::RigidBodySet, c: &rp::Collider) -> Pose {
    match c.parent().and_then(|p| bodies.get(p)) {
        Some(rb) => *rb.position() * c.position_wrt_parent().copied().unwrap_or_default(),
        None => *c.position(),
    }
}

/// FNV-1a, for state hashes.
pub(crate) struct Fnv(u64);

impl Fnv {
    pub(crate) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub(crate) fn f32(&mut self, v: f32) {
        self.u64(u64::from(v.to_bits()));
    }

    pub(crate) fn vec(&mut self, v: Vector) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }

    pub(crate) fn finish(&self) -> u64 {
        self.0
    }
}

/// `p` from a world's `origin`, or why it is out of the world's range.
fn local_from(origin: WorldPos, name: &str, p: WorldPos) -> Result<Vec3, PhysicsError> {
    finite_pos(name, p)?;
    let distance = p.distance(origin);
    let limit = f64::from(WorldPos::MAX_LOCAL_RANGE);
    if distance > limit {
        return Err(PhysicsError::OutOfRegion { distance, limit });
    }
    Ok(p.relative_to(origin))
}

/// The most a body may weigh, in kilograms: a push on two such stays finite in an `f32`.
const MAX_MASS: f32 = 1e30;

/// Everything a body's description can be refused for in a world whose origin is `origin`, with
/// nothing changed. Gives the body's pose from there.
fn check_body(desc: &BodyDesc, origin: WorldPos) -> Result<Pose, PhysicsError> {
    let local = local_from(origin, "position", desc.position)?;
    let rotation = unit_quat("rotation", desc.rotation)?;
    finite_vec("linear_velocity", desc.linear_velocity)?;
    finite_vec("angular_velocity", desc.angular_velocity)?;
    for (name, v) in [
        ("linear_damping", desc.linear_damping),
        ("angular_damping", desc.angular_damping),
    ] {
        if finite(name, v)? < 0.0 {
            return Err(PhysicsError::InvalidValue(format!("{name} is {v}")));
        }
    }
    finite("gravity_scale", desc.gravity_scale)?;
    if let MassProps::Explicit {
        mass,
        center_of_mass,
        inertia,
    } = desc.mass
    {
        if !(mass.is_finite() && mass > 0.0) {
            return Err(PhysicsError::InvalidValue(format!("mass is {mass}")));
        }
        if mass > MAX_MASS {
            return Err(PhysicsError::InvalidValue(format!(
                "mass {mass} is over {MAX_MASS}"
            )));
        }
        finite_vec("center_of_mass", center_of_mass)?;
        finite_vec("inertia", inertia)?;
        if inertia.x < 0.0 || inertia.y < 0.0 || inertia.z < 0.0 {
            return Err(PhysicsError::InvalidValue(format!(
                "inertia is {inertia:?}"
            )));
        }
    }
    Ok(pose(local, rotation))
}

fn surface_refused(whose: &str) -> PhysicsError {
    PhysicsError::InvalidShape(format!(
        "{whose}: a triangle mesh or height field has no inside to be solid, so it cannot be on a dynamic body; use a compound of convex parts"
    ))
}

impl PhysicsWorld {
    pub fn new(desc: PhysicsWorldDesc) -> Result<Self, PhysicsError> {
        let shapes = desc.in_house_detection.then(Arc::<Shapes>::default);
        Self::with_shapes(desc, shapes)
    }

    /// A world that shares `shapes` with others, or finds its contacts with the backend for `None`.
    fn with_shapes(
        desc: PhysicsWorldDesc,
        shapes: Option<Arc<Shapes>>,
    ) -> Result<Self, PhysicsError> {
        desc.validate()?;
        let detector = shapes.clone().map(|s| Arc::new(Detector::new(s)));
        let params = rp::IntegrationParameters {
            dt: desc.tick_dt(),
            num_solver_iterations: usize::from(desc.substeps),
            // The kernel's patches are already one for each flat, with points that last.
            contact_clustering: detector.is_none(),
            ..rp::IntegrationParameters::default()
        };
        Ok(Self {
            state: State {
                tick: 0,
                params,
                islands: rp::IslandManager::new(),
                broad_phase: rp::BroadPhaseBvh::new(),
                narrow_phase: match &detector {
                    Some(d) => rp::NarrowPhase::with_query_dispatcher(Dispatcher(Arc::clone(d))),
                    None => rp::NarrowPhase::new(),
                },
                bodies: rp::RigidBodySet::new(),
                colliders: rp::ColliderSet::new(),
                impulse_joints: rp::ImpulseJointSet::new(),
                multibody_joints: rp::MultibodyJointSet::new(),
                soft_bodies: rp::SoftBodySet::new(),
                ccd_solver: rp::CCDSolver::new(),
                body_meta: BTreeMap::new(),
                collider_meta: BTreeMap::new(),
                joint_meta: BTreeMap::new(),
                covers: Covers::default(),
                removed_colliders: BTreeMap::new(),
                entity_bodies: BTreeMap::new(),
                impact_pairs: Vec::new(),
                world_anchor: None,
                ecs: crate::ecs::EcsLinks::default(),
                moves: BTreeMap::new(),
                hit_index: BTreeMap::new(),
                batches: BTreeMap::new(),
                batch_slots: crate::region::Slots::default(),
                batch_epoch: 0,
                bulk: bulk::BulkState::default(),
                seam: seams::RegionSeam::default(),
                shapes,
                held: BTreeSet::new(),
                rested: BTreeSet::new(),
                own: desc.steps_in_house().then(step::Own::default),
            },
            detector,
            stepper: step::Stepper::default(),
            impacts_now: Vec::new(),
            rewind: (desc.rewind_ticks > 0).then(|| {
                RewindBuffer::new(desc.rewind_ticks, desc.rewind_max_colliders, desc.origin, 0)
            }),
            rewind_jumps: BTreeSet::new(),
            rewind_jump_all: false,
            subset: SubsetScratch::default(),
            step_mode: crate::ecs::StepMode::Full,
            hold_requests: BTreeSet::new(),
            allow_rebind: false,
            batch_epochs: 0,
            desc,
            pipeline: rp::PhysicsPipeline::new(),
            published: Mutex::new(Published::default()),
            body_tree_builds: AtomicU64::new(0),
            events: Vec::new(),
            geometry_changes: Vec::new(),
            cooked_shapes: BTreeMap::new(),
            cooked_sweep: 32,
            grid: None,
            region_events: None,
            stepping: false,
        }
        .with_grid_of_desc())
    }

    /// Turns a world whose description asks for a grid into a grid world.
    fn with_grid_of_desc(self) -> Self {
        match self.desc.regions {
            Some(grid) => self.with_grid(grid),
            None => self,
        }
    }

    /// The region grid, for a world built with one.
    pub fn region_grid(&self) -> Option<&RegionGrid> {
        self.grid.as_deref().map(grid::Grid::grid)
    }

    /// The region that holds `body`: `(0, 0)` for every body of a world without a grid.
    pub fn body_region(&self, body: BodyHandle) -> Option<RegionId> {
        match self.grid.as_deref() {
            Some(g) => g.body_region(body),
            None => self.contains_body(body).then_some(RegionId::ZERO),
        }
    }

    /// The regions in use, in ascending order: `(0, 0)` alone for a world without a grid.
    pub fn regions(&self) -> impl Iterator<Item = RegionId> + '_ {
        let (grid, single) = match self.grid.as_deref() {
            Some(g) => (Some(g.region_ids()), None),
            None => (None, Some(RegionId::ZERO)),
        };
        grid.into_iter().flatten().chain(single)
    }

    /// One body's state, as a body-state snapshot holds it.
    fn one_body_state(&self, handle: BodyHandle) -> Option<BodyState> {
        let kind = self.kind_here(handle)?;
        let rb = self.state.bodies.get(raw_body(handle))?;
        let next = rb.next_position();
        Some(BodyState {
            handle,
            kind,
            translation: m3(rb.translation()),
            rotation: mquat(*rb.rotation()),
            linvel: m3(rb.linvel()),
            angvel: m3(rb.angvel()),
            sleeping: rb.is_sleeping(),
            time_since_can_sleep: rb.activation().time_since_can_sleep,
            next_translation: m3(next.translation),
            next_rotation: mquat(next.rotation),
            moved: (kind == BodyKind::Kinematic)
                .then(|| self.state.moves.get(&handle).copied())
                .flatten(),
            region: RegionId::ZERO,
        })
    }

    /// A body's kind, by the backend's, which is only another while a step holds it.
    fn kind_here(&self, body: BodyHandle) -> Option<BodyKind> {
        let kind = match self.state.bodies.get(raw_body(body))?.body_type() {
            rp::RigidBodyType::Fixed => BodyKind::Static,
            rp::RigidBodyType::Dynamic => BodyKind::Dynamic,
            _ => BodyKind::Kinematic,
        };
        debug_assert_eq!(Some(kind), self.body_kind(body));
        Some(kind)
    }

    /// One body's part of [`PhysicsWorld::state_hash`], without its handle.
    fn hash_body(&self, handle: BodyHandle, h: &mut Fnv) {
        let Some(rb) = self.state.bodies.get(raw_body(handle)) else {
            return;
        };
        h.vec(rb.translation());
        let r = rb.rotation();
        h.f32(r.x);
        h.f32(r.y);
        h.f32(r.z);
        h.f32(r.w);
        h.vec(rb.linvel());
        h.vec(rb.angvel());
        h.u64(u64::from(rb.is_sleeping()));
    }

    /// The rewind buffer: hit-relevant collider poses for the last `rewind_ticks` ticks, and the
    /// removed hit-relevant cover of that window. `None` when `rewind_ticks` is 0.
    ///
    /// Only [`PhysicsWorld::step`] records. A restore drops newer slots and records its own tick
    /// again; a gap in recorded ticks clears the window. So a world that both rewinds and
    /// re-simulates loses its window for `rewind_ticks` ticks after a re-simulation.
    pub fn rewind(&self) -> Option<&RewindBuffer> {
        self.rewind.as_ref()
    }

    /// Has the newest rewind slot hold `body`'s hit-relevant colliders where they are once what
    /// carries the body has moved them from `from` to `to`, two poses of the carrier. For a body
    /// that is posed before the step on another that the step moves (a hit zone of somebody in a
    /// car): it was recorded where the carrier was a tick ago. The live body stays. Whether a
    /// collider was in the slot. Call it in the tick that recorded, before anything looks at the slot.
    pub fn carry_recorded(
        &mut self,
        body: BodyHandle,
        from: (WorldPos, Quat),
        to: (WorldPos, Quat),
    ) -> bool {
        let Some(buf) = self.rewind.as_mut() else {
            return false;
        };
        // By the body's own list: a search through every collider would be made for each of many
        // hit zones, every tick.
        let (state, body, region) = match self.grid.as_deref() {
            Some(grid) => {
                let Some((id, inner)) = grid.route(body) else {
                    return false;
                };
                (&grid.region(id).state, inner, Some(id))
            }
            None => (&self.state, body, None),
        };
        let Some(rigid) = state.bodies.get(raw_body(body)) else {
            return false;
        };
        let mut any = false;
        for raw in rigid.colliders() {
            any |= buf.carry(region, collider_handle(*raw), from, to);
        }
        any
    }

    /// Records a rewind slot for the next tick without stepping, for timing recording alone.
    #[cfg(test)]
    pub(crate) fn record_rewind_next(&mut self) {
        self.state.tick += 1;
        self.record_rewind();
    }

    /// Records the rewind slot for the current tick.
    fn record_rewind(&mut self) {
        let Some(buf) = self.rewind.as_mut() else {
            return;
        };
        let st = &self.state;
        buf.begin(st.tick);
        let any_jump = !self.rewind_jumps.is_empty();
        for (h, &(body, kind)) in &st.hit_index {
            // A body held out of this step is recorded from the next (NETC-22).
            if self.state.rested.contains(&body) {
                continue;
            }
            let Some(c) = st.colliders.get(raw_collider(*h)) else {
                continue;
            };
            let pose = collider_pose(&st.bodies, c);
            let jump = self.rewind_jump_all || (any_jump && self.rewind_jumps.contains(&body));
            // The collider's metadata is read only for a collider new to the window.
            buf.push(*h, &pose, jump, || {
                let m = st.collider_meta.get(h)?;
                Some(ColliderRecord {
                    body,
                    kind,
                    entity: m.entity,
                    shape: c.shared_shape().clone(),
                    layer: m.layer,
                    sensor: m.sensor,
                    user_tag: m.user_tag,
                    material: m.material,
                    triangle_materials: m.triangle_materials.clone(),
                })
            });
        }
        self.rewind_jumps.clear();
        self.rewind_jump_all = false;
    }

    /// Query entries of a static body's colliders (or of one collider), hit-relevant or not, at
    /// their current pose, to keep as removed cover before they go (PHYS-20: every static, so
    /// cover that is not a hit target is kept too).
    fn cover_entries(&self, body: BodyHandle, only: Option<ColliderHandle>) -> Vec<QueryEntry> {
        if self.rewind.is_none() {
            return Vec::new();
        }
        let Some(kind) = self.state.body_meta.get(&body).map(|b| b.kind) else {
            return Vec::new();
        };
        if kind != BodyKind::Static {
            return Vec::new();
        }
        self.state
            .collider_meta
            .iter()
            .filter(|(h, m)| m.body == body && only.is_none_or(|o| o == **h))
            .filter_map(|(h, m)| self.query_entry(*h, m, kind))
            .collect()
    }

    /// Keeps removed statics in the rewind buffer: their removal tick is the first tick whose
    /// state lacks them.
    fn keep_cover(&mut self, entries: Vec<QueryEntry>) {
        let removed_at = self.state.tick + 1;
        if let Some(buf) = self.rewind.as_mut() {
            for entry in entries {
                buf.remove_cover(entry, removed_at);
            }
        }
    }

    /// Records static colliders that come (`attached`) or move to a new pose now: the first
    /// tick whose state has them is the next one, and a rewound view before it leaves them out.
    fn keep_changed(&mut self, body: BodyHandle, colliders: &[ColliderHandle], attached: bool) {
        let since = self.state.tick + 1;
        if let Some(buf) = self.rewind.as_mut() {
            for c in colliders {
                buf.change_static(*c, body, since, attached);
            }
        }
    }

    pub(crate) fn links(&self) -> &crate::ecs::EcsLinks {
        &self.state.ecs
    }

    pub(crate) fn links_mut(&mut self) -> &mut crate::ecs::EcsLinks {
        &mut self.state.ecs
    }

    pub fn desc(&self) -> &PhysicsWorldDesc {
        &self.desc
    }

    /// Ticks stepped so far.
    pub fn tick(&self) -> u64 {
        self.state.tick
    }

    pub fn origin(&self) -> WorldPos {
        self.desc.origin
    }

    fn local(&self, name: &str, p: WorldPos) -> Result<Vec3, PhysicsError> {
        local_from(self.desc.origin, name, p)
    }

    fn world_pos(&self, v: Vector) -> WorldPos {
        self.desc.origin.offset(m3(v))
    }

    fn invalidate(&mut self, statics: bool) {
        let published = self
            .published
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        published.query = None;
        if statics {
            published.statics = None;
        }
    }

    fn meta(&self, body: BodyHandle) -> Result<&BodyMeta, PhysicsError> {
        self.state
            .body_meta
            .get(&body)
            .ok_or(PhysicsError::StaleHandle(body.to_bits()))
    }

    fn rb_mut(&mut self, body: BodyHandle) -> Result<&mut rp::RigidBody, PhysicsError> {
        self.state
            .bodies
            .get_mut(raw_body(body))
            .ok_or(PhysicsError::StaleHandle(body.to_bits()))
    }

    // ---------------------------------------------------------------- bodies

    pub fn create_body(&mut self, desc: &BodyDesc) -> Result<BodyHandle, PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_create_body(desc));
        }
        self.room_for(usize::from(desc.kind == BodyKind::Dynamic))?;
        self.insert_body(desc)
    }

    /// [`PhysicsWorld::create_body`] in a world without a grid, without the count of awake
    /// bodies.
    fn insert_body(&mut self, desc: &BodyDesc) -> Result<BodyHandle, PhysicsError> {
        let at = check_body(desc, self.desc.origin)?;
        Ok(self.place_body(desc, at))
    }

    /// Makes the body of a description that [`check_body`] has passed for this world's origin.
    fn place_body(&mut self, desc: &BodyDesc, at: Pose) -> BodyHandle {
        let builder = match desc.kind {
            BodyKind::Dynamic => rp::RigidBodyBuilder::dynamic(),
            BodyKind::Kinematic => rp::RigidBodyBuilder::kinematic_position_based(),
            BodyKind::Static => rp::RigidBodyBuilder::fixed(),
        };
        let mut builder = builder
            .pose(at)
            .linvel(v3(desc.linear_velocity))
            .angvel(v3(desc.angular_velocity))
            .linear_damping(desc.linear_damping)
            .angular_damping(desc.angular_damping)
            .gravity_scale(desc.gravity_scale)
            .can_sleep(desc.can_sleep)
            .user_data(u128::from(desc.entity.map_or(0, Entity::to_bits)));
        if desc.kind == BodyKind::Dynamic && desc.ccd != Ccd::Off {
            builder =
                builder.soft_ccd_prediction(self.desc.ccd_swept_speed_mps * self.desc.tick_dt());
        }
        let explicit_mass = matches!(desc.mass, MassProps::Explicit { .. });
        if let MassProps::Explicit {
            mass,
            center_of_mass,
            inertia,
        } = desc.mass
        {
            builder = builder.additional_mass_properties(rp::MassProperties::new(
                v3(center_of_mass),
                mass,
                v3(inertia),
            ));
        }
        let raw = self.state.bodies.insert(builder);
        if let Some(rb) = self.state.bodies.get_mut(raw) {
            rb.recompute_mass_properties_from_colliders(&self.state.colliders);
            let activation = rb.activation_mut();
            activation.normalized_linear_threshold = self.desc.sleep_linear_threshold;
            activation.time_until_sleep = self.desc.sleep_time_s;
        }
        let handle = body_handle(raw);
        self.state.body_meta.insert(
            handle,
            BodyMeta {
                kind: desc.kind,
                ccd: desc.ccd,
                explicit_mass,
                entity: desc.entity,
                sleeping: false,
                radius: 0.0,
                has_sensor: false,
            },
        );
        if let Some(entity) = desc.entity {
            self.state.entity_bodies.insert(entity.to_bits(), handle);
        }
        // It has no collider yet, so the statics' tree stands.
        self.invalidate(false);
        handle
    }

    /// Removes a body with its colliders and joints.
    pub fn destroy_body(&mut self, body: BodyHandle) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_destroy_body(body));
        }
        let meta = *self.meta(body)?;
        let cover = self.cover_entries(body, None);
        self.forget_bulk(body);
        let st = &mut self.state;
        let had_static_colliders =
            meta.kind == BodyKind::Static && st.collider_meta.values().any(|c| c.body == body);
        let bounds = if had_static_colliders {
            self.collider_bounds(body)
        } else {
            None
        };
        let st = &mut self.state;
        st.bodies.remove(
            raw_body(body),
            &mut st.islands,
            &mut st.colliders,
            &mut st.impulse_joints,
            &mut st.multibody_joints,
            &mut st.soft_bodies,
            true,
        );
        st.body_meta.remove(&body);
        if let Some(entity) = meta.entity
            && st.entity_bodies.get(&entity.to_bits()) == Some(&body)
        {
            st.entity_bodies.remove(&entity.to_bits());
        }
        let gone: Vec<ColliderHandle> = st
            .collider_meta
            .iter()
            .filter(|(_, c)| c.body == body)
            .map(|(h, _)| *h)
            .collect();
        for h in gone {
            st.hit_index.remove(&h);
            if let Some(m) = st.collider_meta.remove(&h) {
                st.removed_colliders.insert(h, m);
            }
        }
        self.keep_cover(cover);
        let st = &mut self.state;
        let joints = &st.impulse_joints;
        st.joint_meta
            .retain(|h, _| joints.get(raw_joint(*h)).is_some());
        if let Some((min, max, layers)) = bounds {
            self.geometry_changes.push(GeometryChanged {
                min,
                max,
                layers,
                tick: self.state.tick,
            });
        }
        self.invalidate(meta.kind == BodyKind::Static);
        Ok(())
    }

    fn collider_bounds(&self, body: BodyHandle) -> Option<(WorldPos, WorldPos, LayerMask)> {
        let mut out: Option<(Vector, Vector, LayerMask)> = None;
        for (h, m) in &self.state.collider_meta {
            if m.body != body {
                continue;
            }
            let Some(c) = self.state.colliders.get(raw_collider(*h)) else {
                continue;
            };
            let aabb = c.compute_aabb();
            out = Some(match out {
                None => (aabb.mins, aabb.maxs, m.layer.mask()),
                Some((lo, hi, layers)) => (
                    lo.min(aabb.mins),
                    hi.max(aabb.maxs),
                    LayerMask(layers.0 | m.layer.mask().0),
                ),
            });
        }
        out.map(|(lo, hi, layers)| (self.world_pos(lo), self.world_pos(hi), layers))
    }

    /// Awake dynamic bodies: what [`PhysicsWorldDesc::max_active_bodies`] limits.
    pub fn active_bodies(&self) -> usize {
        if let Some(g) = self.grid.as_deref() {
            return g.active_bodies();
        }
        self.state
            .body_meta
            .iter()
            .filter(|(h, m)| m.kind == BodyKind::Dynamic && self.is_sleeping(**h) != Some(true))
            .count()
    }

    pub fn body_kind(&self, body: BodyHandle) -> Option<BodyKind> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.body_kind(b));
        }
        self.state.body_meta.get(&body).map(|m| m.kind)
    }

    pub fn body_entity(&self, body: BodyHandle) -> Option<Entity> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.body_entity(b));
        }
        self.state.body_meta.get(&body).and_then(|m| m.entity)
    }

    /// The body created for `entity`, if any.
    pub fn body_of(&self, entity: Entity) -> Option<BodyHandle> {
        if let Some(g) = self.grid.as_deref() {
            return g.body_of(entity);
        }
        self.state.entity_bodies.get(&entity.to_bits()).copied()
    }

    pub fn contains_body(&self, body: BodyHandle) -> bool {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).is_some();
        }
        self.state.body_meta.contains_key(&body)
    }

    /// Every body, in handle order.
    pub fn bodies(&self) -> Vec<BodyHandle> {
        if let Some(g) = self.grid.as_deref() {
            return g.bodies();
        }
        self.state.body_meta.keys().copied().collect()
    }

    pub fn body_pose(&self, body: BodyHandle) -> Option<(WorldPos, Quat)> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.body_pose(b));
        }
        let rb = self.state.bodies.get(raw_body(body))?;
        Some((self.world_pos(rb.translation()), mquat(*rb.rotation())))
    }

    /// Where a kinematic body moves during the next step: the pose
    /// [`PhysicsWorld::set_kinematic_target`] (or a teleport) last gave it, which is its pose when
    /// nothing has since. `None` for a body that is not kinematic.
    pub fn kinematic_target(&self, body: BodyHandle) -> Option<(WorldPos, Quat)> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.kinematic_target(b));
        }
        if self.meta(body).ok()?.kind != BodyKind::Kinematic {
            return None;
        }
        let rb = self.state.bodies.get(raw_body(body))?;
        let next = rb.next_position();
        Some((self.world_pos(next.translation), mquat(next.rotation)))
    }

    /// Linear and angular velocity.
    pub fn body_velocity(&self, body: BodyHandle) -> Option<(Vec3, Vec3)> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.body_velocity(b));
        }
        let rb = self.state.bodies.get(raw_body(body))?;
        Some((m3(rb.linvel()), m3(rb.angvel())))
    }

    pub fn is_sleeping(&self, body: BodyHandle) -> Option<bool> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.is_sleeping(b));
        }
        self.state
            .bodies
            .get(raw_body(body))
            .map(|rb| rb.is_sleeping())
    }

    /// How a dynamic body moves and what it weighs, for whoever pushes it or stands on it between
    /// two steps. `None` for a static or kinematic body, and for one that the next step holds.
    pub fn body_motion(&self, body: BodyHandle) -> Option<BodyMotion> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.body_motion(b));
        }
        if self.meta(body).ok()?.kind != BodyKind::Dynamic || self.state.held.contains(&body) {
            return None;
        }
        let rb = self.state.bodies.get(raw_body(body))?;
        let props = rb.mass_properties();
        let turns = |axis: Vec3| m3(props.effective_world_inv_inertia * v3(axis));
        Some(BodyMotion {
            position: self.world_pos(rb.translation()),
            rotation: mquat(*rb.rotation()),
            centre_of_mass: self.world_pos(props.world_com),
            linear: m3(rb.linvel()),
            angular: m3(rb.angvel()),
            inverse_mass: m3(props.effective_inv_mass),
            inverse_inertia: [turns(Vec3::X), turns(Vec3::Y), turns(Vec3::Z)],
        })
    }

    pub fn mass(&self, body: BodyHandle) -> Option<f32> {
        if let Some(g) = self.grid.as_deref() {
            return g.body(body).and_then(|(w, b)| w.mass(b));
        }
        self.state.bodies.get(raw_body(body)).map(|rb| rb.mass())
    }

    pub fn wake_up(&mut self, body: BodyHandle) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let (w, b) = g.body_mut(body)?;
            return w.wake_up(b);
        }
        self.rb_mut(body)?.wake_up(true);
        Ok(())
    }

    /// Puts a dynamic body to sleep at the end of the next step, however fast it goes and however
    /// long it has stood: for a body that something other than physics holds still. Until then it
    /// moves on as it does, with the impulses it was given, and then it is at rest. An impulse after
    /// this call wakes it again.
    ///
    /// What it touches sleeps or stays awake with it. If one of those is not ready to, this body
    /// goes on moving and only [`PhysicsWorld::is_sleeping`] says that it sleeps, until
    /// [`PhysicsWorld::wake_up`]: its velocity is zero only if it does. Step a new body once first,
    /// or it stays asleep with the velocity it was made with.
    pub fn put_to_sleep(&mut self, body: BodyHandle) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let (w, b) = g.body_mut(body)?;
            return w.put_to_sleep(b);
        }
        self.not_frozen(body)?;
        if self.meta(body)?.kind != BodyKind::Dynamic {
            return Err(PhysicsError::InvalidValue(
                "put_to_sleep needs a dynamic body".into(),
            ));
        }
        self.rb_mut(body)?.activation_mut().sleep();
        Ok(())
    }

    pub fn apply_impulse(
        &mut self,
        body: BodyHandle,
        impulse: Vec3,
        at: WorldPos,
    ) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let (w, b) = g.body_mut(body)?;
            return w.apply_impulse(b, impulse, at);
        }
        finite_vec("impulse", impulse)?;
        let at = self.local("at", at)?;
        self.rb_mut(body)?
            .apply_impulse_at_point(v3(impulse), v3(at), true);
        Ok(())
    }

    /// Gives a body a velocity, in metres and radians per second.
    ///
    /// No dynamic body keeps more than 400 m/s: what is faster is slowed to it in the next step and goes on the same way. On the
    /// step that `physics.backend: engine` chooses none turns faster than 1,000 rad/s either, and bodies on joints are slowed
    /// together; on the other none turns by more than 45 degrees a tick.
    pub fn set_velocity(
        &mut self,
        body: BodyHandle,
        linear: Vec3,
        angular: Vec3,
    ) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let (w, b) = g.body_mut(body)?;
            return w.set_velocity(b, linear, angular);
        }
        finite_vec("linear", linear)?;
        finite_vec("angular", angular)?;
        let rb = self.rb_mut(body)?;
        rb.set_linvel(v3(linear), true);
        rb.set_angvel(v3(angular), true);
        Ok(())
    }

    /// Where a kinematic body moves during the next step. Dynamic bodies it meets are pushed.
    pub fn set_kinematic_target(
        &mut self,
        body: BodyHandle,
        target: WorldPos,
        rotation: Quat,
    ) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let (w, b) = g.body_mut(body)?;
            return w.set_kinematic_target(b, target, rotation);
        }
        if self.meta(body)?.kind != BodyKind::Kinematic {
            return Err(PhysicsError::InvalidValue(
                "set_kinematic_target needs a kinematic body".into(),
            ));
        }
        let local = self.local("target", target)?;
        let rotation = unit_quat("rotation", rotation)?;
        self.rb_mut(body)?
            .set_next_kinematic_position(pose(local, rotation));
        Ok(())
    }

    /// Moves a body at once, without sweeping. Queries see the new pose immediately.
    pub fn teleport_body(
        &mut self,
        body: BodyHandle,
        position: WorldPos,
        rotation: Quat,
    ) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_teleport_body(body, position, rotation));
        }
        self.not_frozen(body)?;
        let kind = self.meta(body)?.kind;
        let local = self.local("position", position)?;
        let rotation = unit_quat("rotation", rotation)?;
        let target = pose(local, rotation);
        // A moved static is a removal at its old pose plus an addition at the new one; a moved
        // body's recorded colliders do not interpolate across the jump.
        let cover = self.cover_entries(body, None);
        let moved: Vec<ColliderHandle> = cover.iter().map(|e| e.collider).collect();
        self.keep_cover(cover);
        self.keep_changed(body, &moved, false);
        self.ungroup(body);
        if kind != BodyKind::Static && self.rewind.is_some() {
            self.rewind_jumps.insert(body);
        }
        let rb = self.rb_mut(body)?;
        rb.set_position(target, true);
        if kind == BodyKind::Kinematic {
            rb.set_next_kinematic_position(target);
        }
        self.invalidate(kind == BodyKind::Static);
        Ok(())
    }

    // ------------------------------------------------------------- colliders

    pub fn attach_collider(
        &mut self,
        body: BodyHandle,
        desc: &ColliderDesc,
    ) -> Result<ColliderHandle, PhysicsError> {
        self.refuse_surfaces(self.moves_freely(body), std::slice::from_ref(desc))?;
        if self.grid.is_some() {
            return self.lent(|w| w.grid_attach_collider(body, desc));
        }
        self.ungroup(body);
        let meta = *self.meta(body)?;
        let ready = self.ready_collider(Some(body), desc)?;
        let raw = self.insert_ready(body, &meta, desc, ready);
        let handle = collider_handle(raw);
        let st = &mut self.state;
        if let Some(rb) = st.bodies.get_mut(raw_body(body)) {
            rb.recompute_mass_properties_from_colliders(&st.colliders);
        }
        if meta.kind == BodyKind::Static
            && let Some(c) = self.state.colliders.get(raw)
        {
            let aabb = self.parent_aabb(c);
            self.geometry_changes.push(GeometryChanged {
                min: self.world_pos(aabb.0),
                max: self.world_pos(aabb.1),
                layers: desc.layer.mask(),
                tick: self.state.tick,
            });
        }
        if meta.kind == BodyKind::Static {
            self.keep_changed(body, &[handle], true);
        }
        self.invalidate(meta.kind == BodyKind::Static);
        Ok(handle)
    }

    /// Whether `body` is pushed about, or will be once it is let go from being frozen.
    fn moves_freely(&self, body: BodyHandle) -> bool {
        self.body_kind(body) == Some(BodyKind::Dynamic) || self.is_frozen(body)
    }

    /// Refuses meshes and height fields on a body that `moves`, with in-house detection on. Every call that
    /// puts colliders on a body asks first, before it changes anything.
    fn refuse_surfaces(&self, moves: bool, descs: &[ColliderDesc]) -> Result<(), PhysicsError> {
        if self.detector.is_none() || !moves {
            return Ok(());
        }
        let is_surface = |d: &&ColliderDesc| !d.sensor && d.shape.is_surface();
        match descs.iter().find(is_surface) {
            Some(d) => Err(surface_refused(&format!("entity {:?}", d.entity))),
            None => Ok(()),
        }
    }

    /// [`PhysicsWorld::refuse_surfaces`] for colliders that are in the world already.
    fn refuse_surface_children(&self, children: &[ColliderHandle]) -> Result<(), PhysicsError> {
        if self.detector.is_none() {
            return Ok(());
        }
        let is_surface = |c: &&ColliderHandle| {
            let (world, inner) = match self.grid.as_deref() {
                Some(g) => match g.collider(**c) {
                    Ok(route) => (g.region(route.region), route.inner),
                    Err(_) => return false,
                },
                None => (self, **c),
            };
            let collider = world.state.colliders.get(raw_collider(inner));
            collider.is_some_and(|c| {
                let shape = c.shape();
                let is_surface = shape.as_trimesh().is_some() || shape.as_heightfield().is_some();
                is_surface && !c.is_sensor()
            })
        };
        match children.iter().find(is_surface) {
            Some(c) => Err(surface_refused(&format!("collider {:#x}", c.to_bits()))),
            None => Ok(()),
        }
    }

    /// What a collider for `body` is made of, or why it is refused.
    fn ready_collider(
        &mut self,
        body: Option<BodyHandle>,
        desc: &ColliderDesc,
    ) -> Result<ReadyCollider, PhysicsError> {
        desc.validate_triangle_materials()?;
        let shape = match &desc.shape {
            ShapeRef::Cooked(cooked) => self.cooked_shape(cooked)?,
            shape => shared_shape(shape)?,
        };
        // PHYS-24 and PHYS-29: a hull or triangle over its cap is refused, logged with the same
        // text, naming the entity and the body.
        let whose = || match body {
            Some(body) => format!("entity {:?}, body {:?}", desc.entity, body),
            None => format!("entity {:?}, a body to come", desc.entity),
        };
        if let Err(e) = crate::convert::check_caps(&*shape) {
            let why = format!("{}: {e}", whose());
            tracing::warn!("physics refused a collider: {why}");
            return Err(PhysicsError::InvalidShape(why));
        }
        if let Some(d) = &self.detector {
            match &desc.shape {
                ShapeRef::Cooked(cooked) => d.shapes().add_cooked(cooked, &shape)?,
                _ => d.shapes().add(&shape)?,
            }
        }
        // A cooked trimesh brings its own triangle materials when the collider gives none, and a
        // cooked height field its cells'.
        let triangle_materials = desc
            .triangle_materials
            .clone()
            .or_else(|| match &desc.shape {
                ShapeRef::Cooked(cooked) => cooked.entry_materials().cloned(),
                _ => None,
            });
        finite_vec("local.translation", desc.local.translation)?;
        let local_rot = unit_quat("local.rotation", desc.local.rotation)?;
        Ok(ReadyCollider {
            shape,
            triangle_materials,
            local: pose(desc.local.translation, local_rot),
        })
    }

    /// Puts a checked collider on `body`, whose metadata is `meta`. The caller recomputes the
    /// body's mass, publishes, and notes the change of a static one.
    fn insert_ready(
        &mut self,
        body: BodyHandle,
        meta: &BodyMeta,
        desc: &ColliderDesc,
        ready: ReadyCollider,
    ) -> rp::ColliderHandle {
        let ReadyCollider {
            shape,
            triangle_materials,
            local,
        } = ready;
        let mat = self.desc.materials.get(desc.material).clone();
        let dt = self.desc.tick_dt();
        let mut hooks =
            rp::ActiveHooks::FILTER_CONTACT_PAIRS | rp::ActiveHooks::FILTER_INTERSECTION_PAIR;
        if self.detector.is_some() || (meta.kind == BodyKind::Dynamic && meta.ccd != Ccd::Off) {
            hooks |= rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
        }
        let cover = Cover::new(&shape, triangle_materials.as_ref(), desc.material);
        let mut covered = 0;
        if cover.is_some() {
            covered = COVERED;
            hooks |= rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
        }
        let mut builder = rp::ColliderBuilder::new(shape)
            .position(local)
            .friction(mat.dynamic_friction)
            .restitution(mat.restitution)
            .friction_combine_rule(combine(mat.friction_combine))
            .restitution_combine_rule(combine(mat.restitution_combine))
            .density(if meta.explicit_mass {
                0.0
            } else {
                mat.density_kg_m3
            })
            .sensor(desc.sensor)
            .user_data(
                u128::from(desc.layer.index()) | covered | rolling_bits(mat.rolling_resistance),
            )
            .active_hooks(hooks);
        if desc.sensor {
            // Kinematic characters must be able to enter static triggers.
            builder = builder
                .active_events(rp::ActiveEvents::COLLISION_EVENTS)
                .active_collision_types(
                    rp::ActiveCollisionTypes::default()
                        | rp::ActiveCollisionTypes::KINEMATIC_FIXED
                        | rp::ActiveCollisionTypes::KINEMATIC_KINEMATIC,
                );
        } else {
            builder = builder
                .active_events(
                    rp::ActiveEvents::COLLISION_EVENTS | rp::ActiveEvents::CONTACT_FORCE_EVENTS,
                )
                .contact_force_event_threshold(self.desc.impact_impulse_threshold / dt);
        }
        let st = &mut self.state;
        let raw = st
            .colliders
            .insert_with_parent(builder, raw_body(body), &mut st.bodies);
        st.covers.put(raw, cover, &st.colliders);
        let handle = collider_handle(raw);
        self.grow_radius(body, raw);
        let st = &mut self.state;
        if let Some(c) = st.colliders.get(raw)
            && crate::convert::beyond_world_extent(&c.compute_aabb())
        {
            tracing::warn!(
                "physics: a collider (entity {:?}, body {:?}) reaches past {} m from the physics origin, where contacts are not measured (S8)",
                desc.entity,
                body,
                crate::convert::WORLD_EXTENT_M
            );
        }
        if desc.hit_relevant && meta.kind != BodyKind::Static {
            st.hit_index.insert(handle, (body, meta.kind));
        }
        st.collider_meta.insert(
            handle,
            ColliderMeta {
                body,
                entity: desc.entity.or(meta.entity),
                layer: desc.layer,
                sensor: desc.sensor,
                user_tag: desc.user_tag,
                material: desc.material,
                hit_relevant: desc.hit_relevant,
                character: desc.character,
                contacts: desc.contacts,
                triangle_materials,
            },
        );
        raw
    }

    /// Notes how far a collider new on `body` reaches from the body's origin.
    fn grow_radius(&mut self, body: BodyHandle, raw: rp::ColliderHandle) {
        let st = &mut self.state;
        if let Some(c) = st.colliders.get(raw)
            && let Some(m) = st.body_meta.get_mut(&body)
        {
            m.has_sensor |= c.is_sensor();
            let local = c
                .shape()
                .compute_aabb(&c.position_wrt_parent().copied().unwrap_or_default());
            m.radius = m
                .radius
                .max(local.mins.abs().max(local.maxs.abs()).length());
        }
    }

    /// The backend shape for a cooked shape: the one already built for its content hash while
    /// any collider still uses it, otherwise a new one.
    fn cooked_shape(&mut self, cooked: &CookedShapeRef) -> Result<SharedShape, PhysicsError> {
        let hash = cooked.hash();
        if let Some(shape) = self.cooked_shapes.get(&hash).and_then(Weak::upgrade) {
            return Ok(SharedShape(shape));
        }
        let shape = crate::cooked::backend_shape(cooked)?;
        // Looking at every shape for each new one would cost the shapes held times the new.
        if self.cooked_shapes.len() >= self.cooked_sweep {
            self.cooked_shapes.retain(|_, w| w.strong_count() > 0);
            self.cooked_sweep = (2 * self.cooked_shapes.len()).max(32);
        }
        self.cooked_shapes.insert(hash, Arc::downgrade(&shape.0));
        Ok(shape)
    }

    /// How many of the world's colliders reach past `WORLD_EXTENT_M` (1 km) from the physics
    /// origin on any axis, where contacts are not measured: each drew a load-time warning when it
    /// was attached (PHYS-24's S8, PHYS-29's D8). Bodies that moved there since are counted too.
    pub fn beyond_world_extent(&self) -> usize {
        if let Some(g) = self.grid.as_deref() {
            return g.beyond_world_extent();
        }
        self.state
            .colliders
            .iter()
            .filter(|(_, c)| crate::convert::beyond_world_extent(&c.compute_aabb()))
            .count()
    }

    /// How many distinct cooked backend shapes the world's colliders hold.
    pub fn cooked_shape_count(&self) -> usize {
        if let Some(g) = self.grid.as_deref() {
            return g.cooked_shape_count();
        }
        self.cooked_shapes
            .values()
            .filter(|w| w.strong_count() > 0)
            .count()
    }

    pub fn detach_collider(&mut self, collider: ColliderHandle) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_detach_collider(collider));
        }
        let meta = self
            .state
            .collider_meta
            .get(&collider)
            .cloned()
            .ok_or(PhysicsError::StaleHandle(collider.to_bits()))?;
        let kind = self.meta(meta.body).map(|m| m.kind).unwrap_or_default();
        self.ungroup(meta.body);
        let cover = self.cover_entries(meta.body, Some(collider));
        self.keep_cover(cover);
        let st = &mut self.state;
        st.hit_index.remove(&collider);
        st.colliders.remove(
            raw_collider(collider),
            &mut st.islands,
            &mut st.bodies,
            &mut st.soft_bodies,
            true,
        );
        st.collider_meta.remove(&collider);
        st.removed_colliders.insert(collider, meta);
        self.invalidate(kind == BodyKind::Static);
        Ok(())
    }

    pub fn collider_body(&self, collider: ColliderHandle) -> Option<BodyHandle> {
        if let Some(g) = self.grid.as_deref() {
            return g.collider_body(collider);
        }
        self.state.collider_meta.get(&collider).map(|m| m.body)
    }

    /// The colliders of `body`, in their handles' order.
    pub fn colliders_of(&self, body: BodyHandle) -> Vec<ColliderHandle> {
        let mut out = match self.grid.as_deref() {
            Some(g) => g.colliders_of(body),
            // By the body's own list, not by a search through every collider there is.
            None => {
                let rigid = self.state.bodies.get(raw_body(body));
                let all = rigid.into_iter().flat_map(|b| b.colliders());
                all.map(|c| collider_handle(*c))
                    .filter(|h| self.state.collider_meta.contains_key(h))
                    .collect()
            }
        };
        out.sort_unstable();
        out
    }

    /// Whether the collider is recorded for rewound hit checks.
    pub fn is_hit_relevant(&self, collider: ColliderHandle) -> bool {
        if let Some(g) = self.grid.as_deref() {
            return g.is_hit_relevant(collider);
        }
        self.state
            .collider_meta
            .get(&collider)
            .is_some_and(|m| m.hit_relevant)
    }

    /// World pose of a collider from its parent body, current even before the next step.
    fn parent_pose(&self, c: &rp::Collider) -> Pose {
        collider_pose(&self.state.bodies, c)
    }

    fn parent_aabb(&self, c: &rp::Collider) -> (Vector, Vector) {
        let aabb = c.shape().compute_aabb(&self.parent_pose(c));
        (aabb.mins, aabb.maxs)
    }

    // ---------------------------------------------------------------- joints

    pub fn create_joint(&mut self, desc: &JointDesc) -> Result<JointHandle, PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_create_joint(desc));
        }
        self.joinable(desc.body_a)?;
        let body_b = match desc.body_b {
            Some(b) => {
                self.joinable(b)?;
                b
            }
            None => self.world_anchor()?,
        };
        let joint = Self::joint_of(desc)?;
        let raw =
            self.state
                .impulse_joints
                .insert(raw_body(desc.body_a), raw_body(body_b), joint, true);
        let handle = joint_handle(raw);
        self.state.joint_meta.insert(
            handle,
            JointMeta {
                entity: desc.entity,
                break_force: desc.break_force,
                break_torque: desc.break_torque,
                is_driven: matches!(
                    desc.kind,
                    JointKind::D6(_) | JointKind::Spherical | JointKind::SphericalLimited { .. }
                ),
                springs: match &desc.kind {
                    JointKind::D6(d6) => drives::springs(d6),
                    _ => [None; 6],
                },
            },
        );
        Ok(handle)
    }

    /// The backend's joint for a description, or why it is refused.
    fn joint_of(desc: &JointDesc) -> Result<rp::GenericJoint, PhysicsError> {
        if desc.body_b == Some(desc.body_a) {
            return Err(PhysicsError::InvalidJoint(
                "a body cannot join itself".into(),
            ));
        }
        finite_vec("frame_a", desc.frame_a.translation)?;
        finite_vec("frame_b", desc.frame_b.translation)?;
        let ra = unit_quat("frame_a.rotation", desc.frame_a.rotation)?;
        let rb = unit_quat("frame_b.rotation", desc.frame_b.rotation)?;
        for (name, v) in [
            ("break_force", desc.break_force),
            ("break_torque", desc.break_torque),
        ] {
            if let Some(v) = v
                && !(v.is_finite() && v > 0.0)
            {
                return Err(PhysicsError::InvalidJoint(format!("{name} is {v}")));
            }
        }
        let a = v3(desc.frame_a.translation);
        let b = v3(desc.frame_b.translation);
        let axis_of = |axis: Vec3| {
            let n = axis.normalize_or_zero();
            if n.length() < 0.5 {
                Err(PhysicsError::InvalidJoint(format!("axis is {axis:?}")))
            } else {
                Ok(v3(n))
            }
        };
        // The backend has the axis in each body's frame, not in the joint's.
        let on_frames = |mut joint: rp::GenericJoint| {
            for (frame, turn) in [(&mut joint.local_frame1, ra), (&mut joint.local_frame2, rb)] {
                frame.rotation = rot(turn * mquat(frame.rotation));
            }
            joint
        };
        let joint: rp::GenericJoint = match &desc.kind {
            JointKind::Fixed => rp::FixedJointBuilder::new()
                .local_frame1(pose(desc.frame_a.translation, ra))
                .local_frame2(pose(desc.frame_b.translation, rb))
                .contacts_enabled(desc.contacts_enabled)
                .build()
                .into(),
            JointKind::Revolute { axis, limits } => {
                let mut j = rp::RevoluteJointBuilder::new(axis_of(*axis)?)
                    .local_anchor1(a)
                    .local_anchor2(b)
                    .contacts_enabled(desc.contacts_enabled);
                if let Some(l) = limits {
                    j = j.limits(drives::limits_ok(*l)?);
                }
                on_frames(j.build().into())
            }
            JointKind::Prismatic { axis, limits } => {
                let mut j = rp::PrismaticJointBuilder::new(axis_of(*axis)?)
                    .local_anchor1(a)
                    .local_anchor2(b)
                    .contacts_enabled(desc.contacts_enabled);
                if let Some(l) = limits {
                    j = j.limits(drives::limits_ok(*l)?);
                }
                on_frames(j.build().into())
            }
            JointKind::Spherical => rp::SphericalJointBuilder::new()
                .local_anchor1(a)
                .local_anchor2(b)
                .contacts_enabled(desc.contacts_enabled)
                .build()
                .into(),
            JointKind::SphericalLimited {
                twist,
                swing_y,
                swing_z,
            } => rp::SphericalJointBuilder::new()
                .local_frame1(pose(desc.frame_a.translation, ra))
                .local_frame2(pose(desc.frame_b.translation, rb))
                .limits(rp::JointAxis::AngX, drives::limits_ok(*twist)?)
                .limits(rp::JointAxis::AngY, drives::limits_ok(*swing_y)?)
                .limits(rp::JointAxis::AngZ, drives::limits_ok(*swing_z)?)
                .contacts_enabled(desc.contacts_enabled)
                .build()
                .into(),
            JointKind::Distance { max } => {
                if !(max.is_finite() && *max > 0.0) {
                    return Err(PhysicsError::InvalidJoint(format!("max distance is {max}")));
                }
                rp::RopeJointBuilder::new(*max)
                    .local_anchor1(a)
                    .local_anchor2(b)
                    .contacts_enabled(desc.contacts_enabled)
                    .build()
                    .into()
            }
            JointKind::D6(d6) => {
                let mut j = drives::six_ways(d6)?;
                j.local_frame1 = pose(desc.frame_a.translation, ra);
                j.local_frame2 = pose(desc.frame_b.translation, rb);
                j.contacts_enabled = desc.contacts_enabled;
                if let Some(drive) = &d6.drive {
                    drives::set(&mut j, Some(&drives::check(drive)?));
                }
                j
            }
        };
        Ok(joint)
    }

    fn world_anchor(&mut self) -> Result<BodyHandle, PhysicsError> {
        if let Some(h) = self.state.world_anchor {
            return Ok(h);
        }
        let raw = self
            .state
            .bodies
            .insert(rp::RigidBodyBuilder::fixed().pose(Pose::IDENTITY));
        let h = body_handle(raw);
        self.state.world_anchor = Some(h);
        Ok(h)
    }

    pub fn destroy_joint(&mut self, joint: JointHandle) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.grid_destroy_joint(joint);
        }
        self.state
            .joint_meta
            .remove(&joint)
            .ok_or(PhysicsError::StaleHandle(joint.to_bits()))?;
        self.state.impulse_joints.remove(raw_joint(joint), true);
        Ok(())
    }

    pub fn contains_joint(&self, joint: JointHandle) -> bool {
        if let Some(g) = self.grid.as_deref() {
            return g.contains_joint(joint);
        }
        self.state.joint_meta.contains_key(&joint)
    }

    // ------------------------------------------------------------------ step

    /// Advances one tick. In deterministic mode `dt` is ignored and the fixed tick is used.
    ///
    /// The v1 backend steps on the calling thread; `jobs` is accepted for the API and used by
    /// batched queries. Results never depend on the worker count.
    pub fn step(&mut self, jobs: &JobSystem, dt: f64) {
        if self.grid.is_some() {
            self.lent(|w| w.grid_step(jobs, dt));
            return;
        }
        let dt = self.tick_dt(dt);
        self.state.seam.unsettled = false;
        self.state.rested.clear();
        self.update_swept_ccd(None);
        let collector = self.advance(jobs, dt, None);
        self.release_held();
        self.events.clear();
        self.collect_events(collector, None);
        self.break_joints(dt);
        self.finish_step(None);
        self.record_rewind();
    }

    /// Whether the ECS `physics.step` system steps this world: [`crate::StepMode::Full`] unless
    /// the [`crate::PhysicsPlugin`] that installed it said otherwise.
    pub fn step_mode(&self) -> crate::ecs::StepMode {
        self.step_mode
    }

    pub(crate) fn set_step_mode(&mut self, mode: crate::ecs::StepMode) {
        self.step_mode = mode;
    }

    /// One tick in which only the listed dynamic `bodies` move, for client prediction to
    /// re-simulate its predicted bodies. Statics stay; kinematic bodies go to their targets as in
    /// [`PhysicsWorld::step`], with their [`BodyMove`]s. Every unlisted dynamic body that is awake,
    /// that a listed or moving kinematic body can reach, or that touches or is jointed to one of
    /// those, is held where it is as a kinematic proxy for the tick, and its pose, velocities,
    /// sleep state and timer and CCD flag are written back. A sleeping unlisted body that no
    /// listed or moving kinematic body can reach, and that touches or is jointed to no proxy, is
    /// left untouched. With the backend's step, a proxy that was asleep wakes with its island on the
    /// next `step`, and an unlisted body that has lost what held it up moves all the same. On the
    /// in-house step (PHYS-10e) there are no proxies: every unlisted dynamic body stands still, none is
    /// written or woken, and what would have woken one does so in the next step it is in. Drive proxies of remote entities and a kinematic pawn with
    /// [`PhysicsWorld::set_kinematic_target`] before each call. The tick advances.
    ///
    /// Events: contacts, triggers and impacts only for pairs with a listed body, and sleep and
    /// wake only for listed bodies. Trigger events of kinematic bodies are not raised, and the
    /// next `step` does not raise them either. Joints never break here: breaking is the server's
    /// decision, made by `step`. No rewind slot is recorded, so the next `step` starts the rewind
    /// window again.
    ///
    /// Limits: with every dynamic body listed it matches `step` bit for bit, apart from those
    /// events. Awake proxies in contact, and joints to proxies, keep the subset tick's warm-start
    /// impulses, so later `step`s can differ from a world that never ran it, as after a
    /// body-state restore. A full [`PhysicsWorld::snapshot`] restored afterwards stays bit-exact;
    /// rollback re-simulates with `step` from those.
    ///
    /// An unknown handle is [`PhysicsError::StaleHandle`], a static or kinematic body
    /// [`PhysicsError::InvalidValue`]; a refusal changes nothing. Order and duplicates in the list
    /// do not matter.
    pub fn step_subset(
        &mut self,
        jobs: &JobSystem,
        dt: f64,
        bodies: &[BodyHandle],
    ) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_step_subset(jobs, dt, bodies));
        }
        let mut scratch = std::mem::take(&mut self.subset);
        let checked = self.check_subset(bodies, &mut scratch.listed);
        if checked.is_ok() {
            let dt = self.tick_dt(dt);
            self.state.seam.unsettled = false;
            self.state.rested.clear();
            let collector = if self.desc.steps_in_house() {
                scratch.forced.clear();
                let collector = self.advance(jobs, dt, Some(&scratch.listed));
                self.release_held();
                self.note_resting(&mut scratch);
                collector
            } else {
                self.choose_proxies(dt, &mut scratch);
                self.swap_in(&mut scratch);
                self.update_swept_ccd(Some(&scratch.listed));
                let collector = self.advance(jobs, dt, None);
                self.release_held();
                self.check_left_alone(&scratch);
                self.swap_out(&scratch);
                collector
            };
            self.events.clear();
            self.collect_events(collector, Some(&scratch.listed));
            self.finish_step(Some(&scratch.listed));
        }
        self.subset = scratch;
        checked
    }

    /// The bookkeeping of [`PhysicsWorld::rebind_entity`]: `body` and its colliders name `to`
    /// where they named `from`.
    pub(crate) fn rebind_body(&mut self, body: BodyHandle, from: Entity, to: Entity) {
        if self.grid.is_some() {
            self.lent(|w| w.grid_rebind_body(body, from, to));
            return;
        }
        let st = &mut self.state;
        if let Some(meta) = st.body_meta.get_mut(&body) {
            meta.entity = Some(to);
        }
        if let Some(rb) = st.bodies.get_mut(raw_body(body)) {
            let rank = rb.user_data >> BODY_RANK << BODY_RANK;
            rb.user_data = rank | u128::from(to.to_bits());
        }
        if st.entity_bodies.get(&from.to_bits()) == Some(&body) {
            st.entity_bodies.remove(&from.to_bits());
        }
        st.entity_bodies.insert(to.to_bits(), body);
        for meta in st.collider_meta.values_mut() {
            if meta.body == body && meta.entity == Some(from) {
                meta.entity = Some(to);
            }
        }
        if self.hold_requests.remove(&from.to_bits()) {
            self.hold_requests.insert(to.to_bits());
        }
        if let Some(buf) = self.rewind.as_mut() {
            buf.rebind(body, from, to);
        }
        self.invalidate(false);
    }

    /// Leaves the dynamic body the ECS sync creates for `entity` out of the step that follows,
    /// as if it were created after that step: it keeps its pose and velocity, and nothing
    /// collides with it, until the next step. Its joints hold nothing for that step, so what hangs
    /// from it falls for a tick. Until that next step starts, no scene query hits
    /// it and no rewind slot records it ([`PhysicsWorld::is_held`]), so the tick ends as it
    /// would with the body not made yet; its pose and velocity can be read and set. Only a
    /// dynamic body is held. A request is used once, and one the next step finds unused (the
    /// entity got no body) is dropped.
    ///
    /// Why it exists: netcode's server runs its pawn and weapon step before `physics.sync_in`
    /// (NETC-20), so a body that step spawns is created in its spawn tick. Netcode's first-step
    /// rule (NETC-22) holds it out of that tick's step on the server and on the client that
    /// predicts it, so both first step it the tick after.
    pub fn hold_first_step(&mut self, entity: Entity) {
        self.hold_requests.insert(entity.to_bits());
    }

    /// Allows [`PhysicsWorld::rebind_entity`] on this world. Off by default, and only netcode's
    /// client plugin turns it on: a server's bodies and its rewind records are what hit claims
    /// and the line-of-sight sampler are judged against, so no server world may have a body's
    /// entity rewritten (NETC-22).
    pub fn set_allow_rebind(&mut self, allow: bool) {
        self.allow_rebind = allow;
    }

    /// Whether [`PhysicsWorld::rebind_entity`] is allowed on this world.
    pub fn allow_rebind(&self) -> bool {
        self.allow_rebind
    }

    /// Holds a dynamic body that already exists out of the step that follows, as
    /// [`PhysicsWorld::hold_first_step`] holds one the sync creates: the step does not move it
    /// and nothing collides with it. Its joints hold nothing for that step, so what hangs from it
    /// falls for a tick. From now until the step after that one starts, no scene
    /// query hits it and no rewind slot records it ([`PhysicsWorld::is_held`]); its pose and
    /// velocity can be read and set. Netcode's client uses it for a body its predicted tick
    /// makes, and when a re-simulation spawns again an entity whose body is still here
    /// (NETC-22).
    pub fn hold_body(&mut self, body: BodyHandle) {
        if let Some(g) = self.grid.as_deref_mut() {
            g.hold_body(body);
            return;
        }
        if let Some(rb) = self.state.bodies.get_mut(raw_body(body))
            && rb.is_dynamic()
        {
            rb.set_enabled(false);
            self.state.held.insert(body);
            self.invalidate(false);
        }
    }

    /// Called by the ECS sync for a body it created: holds it when its entity asked.
    pub(crate) fn hold_if_asked(&mut self, entity: Entity, body: BodyHandle) {
        if let Some(g) = self.grid.as_deref_mut() {
            if self.hold_requests.remove(&entity.to_bits()) {
                g.hold_body(body);
            }
            return;
        }
        if !self.hold_requests.remove(&entity.to_bits()) {
            return;
        }
        if let Some(rb) = self.state.bodies.get_mut(raw_body(body))
            && rb.is_dynamic()
        {
            rb.set_enabled(false);
            self.state.held.insert(body);
            self.invalidate(false);
        }
    }

    /// After a step: the held bodies take part from the next one, and unused requests go.
    /// Until that step starts they stay out of scene queries and the rewind slot.
    fn release_held(&mut self) {
        let st = &mut self.state;
        for body in &st.held {
            if let Some(rb) = st.bodies.get_mut(raw_body(*body)) {
                rb.set_enabled(true);
            }
        }
        std::mem::swap(&mut st.held, &mut st.rested);
        st.held.clear();
        self.hold_requests.clear();
    }

    /// Whether `body` is held out of the step that follows, or was held out of the last one
    /// and no step has started since.
    pub fn is_held(&self, body: BodyHandle) -> bool {
        if let Some(g) = self.grid.as_deref() {
            return g.is_held(body);
        }
        self.state.held.contains(&body) || self.state.rested.contains(&body)
    }

    /// Whether `body` is held out of the step that follows. Unlike [`PhysicsWorld::is_held`] it
    /// is false for a body that the last step left out and the next one moves: whoever pushes
    /// bodies before a step pushes that one.
    pub fn is_held_from_next_step(&self, body: BodyHandle) -> bool {
        if let Some(g) = self.grid.as_deref() {
            return g.is_held_from_next_step(body);
        }
        self.state.held.contains(&body)
    }

    fn tick_dt(&self, dt: f64) -> f32 {
        if self.desc.deterministic || !dt.is_finite() || dt <= 0.0 {
            self.desc.tick_dt()
        } else {
            dt.min(0.25) as f32
        }
    }

    /// Takes one tick, advances the tick and records kinematic moves.
    /// Only an in-house step takes `only`, the bodies that move; the backend is given all others as kinematic ones.
    fn advance(&mut self, jobs: &JobSystem, dt: f32, only: Option<&[BodyHandle]>) -> Collector {
        self.state.params.dt = dt;
        let kinematic: Vec<(BodyHandle, Vector, Quat)> = self
            .state
            .body_meta
            .iter()
            .filter(|(_, meta)| meta.kind == BodyKind::Kinematic)
            .filter_map(|(h, _)| {
                let rb = self.state.bodies.get(raw_body(*h))?;
                Some((*h, rb.translation(), mquat(*rb.rotation())))
            })
            .collect();
        let collector = if self.desc.steps_in_house() {
            self.advance_in_house(jobs, dt, only)
        } else {
            self.advance_backend(dt)
        };
        let st = &mut self.state;
        st.tick += 1;
        st.moves.clear();
        for (h, from, from_rotation) in kinematic {
            let Some(rb) = st.bodies.get(raw_body(h)) else {
                continue;
            };
            let (to, to_rotation) = (rb.translation(), mquat(*rb.rotation()));
            if to == from && to_rotation == from_rotation {
                continue;
            }
            st.moves.insert(
                h,
                BodyMove::new(
                    self.desc.origin.offset(m3(from)),
                    from_rotation,
                    self.desc.origin.offset(m3(to)),
                    to_rotation,
                ),
            );
        }
        collector
    }

    fn advance_backend(&mut self, dt: f32) -> Collector {
        let off = self.turn_off_held_joints();
        let mut collector = Collector::default();
        let covers = std::mem::take(&mut self.state.covers);
        let hooks = Hooks {
            matrix: &self.desc.matrix,
            gravity: v3(self.desc.gravity),
            dt,
            prediction: self.state.params.prediction_distance(),
            apart: self.state.params.allowed_linear_error(),
            detector: self.detector.as_deref(),
            materials: &self.desc.materials,
            covers: &covers,
        };
        let st = &mut self.state;
        if let Some(d) = &self.detector {
            d.look_around(
                &st.params,
                &st.broad_phase,
                (&st.bodies, &st.colliders),
                &st.impulse_joints,
                |_| true,
                |a, b| hooks.is_ground(a, b),
            );
        }
        self.pipeline.step(
            v3(self.desc.gravity),
            &st.params,
            &mut st.islands,
            &mut st.broad_phase,
            &mut st.narrow_phase,
            &mut st.bodies,
            &mut st.colliders,
            &mut st.impulse_joints,
            &mut st.multibody_joints,
            &mut st.soft_bodies,
            &mut st.ccd_solver,
            &hooks,
            &collector,
        );
        for joint in off {
            if let Some(joint) = st.impulse_joints.get_mut(joint, false) {
                joint.data.enabled = rp::JointEnabled::DisabledByAttachedBody;
            }
        }
        hooks.name_pushed(&st.colliders, &mut collector);
        st.covers = covers;
        collector
    }

    /// The backend turns a joint off with a body that is held and on again with one that is let go or put in another region, in
    /// whatever order it comes to them. So a joint could be on with a held body, which is not there: its other body was flung
    /// about, or the solver panicked (PHYS-64). This keeps the joints of held bodies off through the step, and gives them, to be put back
    /// after it.
    fn turn_off_held_joints(&mut self) -> Vec<rp::ImpulseJointHandle> {
        let joints = &mut self.state.impulse_joints;
        let mut off = Vec::new();
        for body in &self.state.held {
            let of = joints.attached_joints(raw_body(*body));
            off.extend(of.map(|(_, _, h, _)| h));
        }
        for joint in &off {
            if let Some(joint) = joints.get_mut(*joint, false) {
                joint.data.enabled = rp::JointEnabled::Disabled;
            }
        }
        off
    }

    /// Sleep and wake events (only for `only` bodies when given), then publishing.
    fn finish_step(&mut self, only: Option<&[BodyHandle]>) {
        self.update_sleep_events(only);
        self.events.sort_by_key(CollisionEvent::sort_key);
        self.state.removed_colliders.clear();
        self.invalidate(false);
    }

    /// Sorts and checks a subset list into `out`: every body known and dynamic.
    fn check_subset(
        &self,
        bodies: &[BodyHandle],
        out: &mut Vec<BodyHandle>,
    ) -> Result<(), PhysicsError> {
        out.clear();
        out.extend_from_slice(bodies);
        out.sort_unstable();
        out.dedup();
        for h in out.iter() {
            let meta = self
                .state
                .body_meta
                .get(h)
                .ok_or(PhysicsError::StaleHandle(h.to_bits()))?;
            if meta.kind != BodyKind::Dynamic {
                return Err(PhysicsError::InvalidValue(format!(
                    "body {:#x} is {:?}; step_subset steps dynamic bodies",
                    h.to_bits(),
                    meta.kind
                )));
            }
        }
        Ok(())
    }

    /// The unlisted dynamic bodies to hold as proxies. Seeds: every awake one; every sleeping one
    /// whose bounds meet a box a listed or moving kinematic body can reach this tick; every one
    /// sharing a contact pair (touching or not) or a joint with a listed or moving kinematic
    /// body. Then every unlisted dynamic body sharing a contact pair or a joint with a proxy,
    /// until nothing is added: rapier wakes every contact neighbour of a body whose type
    /// changes, with its island, so a body left alone must have none. Bounds come from the
    /// bodies' current poses, never the colliders' cached ones, which are stale after a restore
    /// or a teleport.
    fn choose_proxies(&self, dt: f32, s: &mut SubsetScratch) {
        let st = &self.state;
        let margin = st.params.prediction_distance();
        let gravity = self.desc.gravity.length();
        let aabb_at = |c: &rp::Collider, body: &Pose| {
            let at = match c.position_wrt_parent() {
                Some(local) => *body * *local,
                None => *body,
            };
            c.shape().compute_aabb(&at)
        };
        // Reach boxes and the bodies whose neighbours seed the search.
        s.reach.clear();
        s.start_search();
        for h in &s.listed {
            let Some(rb) = st.bodies.get(raw_body(*h)) else {
                continue;
            };
            let pose = *rb.position();
            let com = rb.center_of_mass();
            let v = (rb.linvel().length() + gravity * rb.gravity_scale().abs() * dt) * dt;
            let w = rb.angvel().length() * dt;
            for c in rb.colliders().iter().filter_map(|c| st.colliders.get(*c)) {
                let aabb = aabb_at(c, &pose);
                let far = (aabb.center() - com).abs() + aabb.half_extents();
                s.reach
                    .push(aabb.loosened(v + w * far.length() + c.contact_skin() + margin));
            }
        }
        let own = st.body_meta.iter();
        let own = own.filter(|(_, m)| m.kind == BodyKind::Kinematic);
        for (h, new) in own.map(|(h, _)| (*h, false)).chain(st.seam.solid_ghosts()) {
            let Some(rb) = st.bodies.get(raw_body(h)) else {
                continue;
            };
            let (now, next) = (*rb.position(), *rb.next_position());
            if now == next && !new {
                continue;
            }
            let dot = now.rotation.dot(next.rotation).abs().min(1.0);
            // A point at radius r turns at most r * pi * sin(half the angle) away.
            let turn = std::f32::consts::PI * (1.0 - dot * dot).max(0.0).sqrt();
            for c in rb.colliders().iter().filter_map(|c| st.colliders.get(*c)) {
                let swept = aabb_at(c, &now).merged(&aabb_at(c, &next));
                let r = swept.half_extents().length() * 2.0;
                s.reach
                    .push(swept.loosened(turn * r + c.contact_skin() + margin));
            }
        }
        // Seeds: bodies in rapier's awake set. That is not the sleep flag: a proxy that was
        // asleep is in the awake set, flagged asleep, until a `step` wakes it.
        for raw in st.islands.active_bodies() {
            let h = body_handle(raw);
            if st
                .body_meta
                .get(&h)
                .is_some_and(|m| m.kind == BodyKind::Dynamic)
                && s.listed.binary_search(&h).is_err()
            {
                Self::choose(s, h);
            }
        }
        // Seeds: what the grid asked for.
        let forced = std::mem::take(&mut s.forced);
        for h in &forced {
            if s.listed.binary_search(h).is_err() {
                Self::choose(s, *h);
            }
        }
        s.forced = forced;
        s.forced.clear();
        // Seeds: awake bodies and sleeping bodies in reach.
        for (h, meta) in &st.body_meta {
            if meta.kind != BodyKind::Dynamic || s.listed.binary_search(h).is_ok() {
                continue;
            }
            let Some(rb) = st.bodies.get(raw_body(*h)) else {
                continue;
            };
            let pose = *rb.position();
            let reached = !rb.is_sleeping()
                || rb
                    .colliders()
                    .iter()
                    .filter_map(|c| st.colliders.get(*c))
                    .any(|c| {
                        let aabb = aabb_at(c, &pose);
                        s.reach.iter().any(|r| r.intersects(&aabb))
                    });
            if reached {
                Self::choose(s, *h);
            }
        }
        // Seeds: neighbours of listed and moving kinematic bodies.
        for (h, meta) in &st.body_meta {
            let moving = match meta.kind {
                BodyKind::Dynamic => s.listed.binary_search(h).is_ok(),
                BodyKind::Kinematic => st
                    .bodies
                    .get(raw_body(*h))
                    .is_some_and(|rb| rb.position() != rb.next_position()),
                BodyKind::Static => false,
            };
            if moving {
                self.choose_neighbours(*h, s);
            }
        }
        for (h, _) in st.seam.solid_ghosts() {
            if st
                .bodies
                .get(raw_body(h))
                .is_some_and(|rb| rb.position() != rb.next_position())
            {
                self.choose_neighbours(h, s);
            }
        }
        // Closure over contact pairs and joints.
        while let Some(h) = s.queue.pop() {
            self.choose_neighbours(h, s);
        }
        s.chosen.sort_unstable();
        let states = &mut s.proxies;
        states.bodies.clear();
        states.joints.clear();
        for h in &s.chosen {
            let Some(rb) = st.bodies.get(raw_body(*h)) else {
                continue;
            };
            let next = rb.next_position();
            states.bodies.push(BodyState {
                handle: *h,
                kind: BodyKind::Dynamic,
                translation: m3(rb.translation()),
                rotation: mquat(*rb.rotation()),
                linvel: m3(rb.linvel()),
                angvel: m3(rb.angvel()),
                sleeping: rb.is_sleeping(),
                time_since_can_sleep: rb.activation().time_since_can_sleep,
                next_translation: m3(next.translation),
                next_rotation: mquat(next.rotation),
                moved: None,
                region: RegionId::ZERO,
            });
        }
    }

    /// Marks an unlisted dynamic body a proxy, once, and queues it for the closure.
    fn choose(s: &mut SubsetScratch, h: BodyHandle) {
        let i = h.index() as usize;
        if s.mark.len() <= i {
            s.mark.resize(i + 1, 0);
        }
        if s.mark[i] != s.epoch {
            s.mark[i] = s.epoch;
            s.chosen.push(h);
            s.queue.push(h);
        }
    }

    /// Chooses every unlisted dynamic body that shares a contact pair (touching or not) or an
    /// impulse joint with `body`.
    fn choose_neighbours(&self, body: BodyHandle, s: &mut SubsetScratch) {
        let st = &self.state;
        let raw = raw_body(body);
        let Some(rb) = st.bodies.get(raw) else {
            return;
        };
        let consider = |other: Option<rp::RigidBodyHandle>, s: &mut SubsetScratch| {
            let Some(other) = other.filter(|o| *o != raw) else {
                return;
            };
            let h = body_handle(other);
            if st
                .body_meta
                .get(&h)
                .is_some_and(|m| m.kind == BodyKind::Dynamic)
                && s.listed.binary_search(&h).is_err()
            {
                Self::choose(s, h);
            }
        };
        for c in rb.colliders() {
            st.each_contact_pair(*c, |other, _| {
                consider(st.colliders.get(other).and_then(|o| o.parent()), s);
            });
        }
        for (b1, b2, _, _) in st.impulse_joints.attached_joints(raw) {
            consider(Some(if b1 == raw { b2 } else { b1 }), s);
        }
    }

    /// Turns each proxy kinematic, held where it is, with its colliders' pairs kept active so
    /// their contacts survive.
    fn swap_in(&mut self, s: &mut SubsetScratch) {
        let st = &mut self.state;
        s.ccd.clear();
        s.types.clear();
        for p in &s.proxies.bodies {
            let Some(rb) = st.bodies.get_mut(raw_body(p.handle)) else {
                s.ccd.push(false);
                continue;
            };
            s.ccd.push(rb.is_ccd_enabled());
            let at = *rb.position();
            rb.set_body_type(rp::RigidBodyType::KinematicPositionBased, false);
            rb.set_next_kinematic_position(at);
            for c in rb.colliders() {
                if let Some(collider) = st.colliders.get_mut(*c) {
                    let own = collider.active_collision_types();
                    s.types.push((*c, own));
                    collider.set_active_collision_types(
                        own | rp::ActiveCollisionTypes::KINEMATIC_FIXED
                            | rp::ActiveCollisionTypes::KINEMATIC_KINEMATIC,
                    );
                }
            }
        }
    }

    /// Puts every proxy back as it was before the tick.
    fn swap_out(&mut self, s: &SubsetScratch) {
        let st = &mut self.state;
        for (p, ccd) in s.proxies.bodies.iter().zip(&s.ccd) {
            if let Some(rb) = st.bodies.get_mut(raw_body(p.handle)) {
                rb.set_body_type(rp::RigidBodyType::Dynamic, false);
                if rb.is_ccd_enabled() != *ccd {
                    rb.enable_ccd(*ccd);
                }
            }
        }
        for (c, own) in &s.types {
            if let Some(collider) = st.colliders.get_mut(*c) {
                collider.set_active_collision_types(*own);
            }
        }
        // A proxy that was asleep is in rapier's awake island now and wakes on the next step;
        // its resting contacts are not new impacts.
        for p in s.proxies.bodies.iter().filter(|p| p.sleeping) {
            st.remember_resting(raw_body(p.handle));
        }
        // Same bodies, same kinds: this cannot be refused.
        let restored = self.restore_bodies(&s.proxies);
        debug_assert!(restored.is_ok(), "{restored:?}");
    }

    /// After an in-house subset tick: what sleeps with a body that this tick woke is awake from the next step. Its resting contacts
    /// are not new impacts then.
    fn note_resting(&mut self, s: &mut SubsetScratch) {
        if self.stepper.roused.is_empty() {
            return;
        }
        s.start_search();
        for h in &self.stepper.roused {
            Self::choose(s, body_handle(*h));
        }
        while let Some(h) = s.queue.pop() {
            self.choose_neighbours(h, s);
        }
        for h in &s.chosen {
            if self.is_sleeping(*h) == Some(true) {
                self.state.remember_resting(raw_body(*h));
            }
        }
    }

    /// After a subset tick: every unlisted dynamic body that was not a proxy was asleep and must
    /// still be.
    fn check_left_alone(&self, s: &SubsetScratch) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (h, meta) in &self.state.body_meta {
            if meta.kind != BodyKind::Dynamic
                || s.listed.binary_search(h).is_ok()
                || s.proxies
                    .bodies
                    .binary_search_by_key(h, |p| p.handle)
                    .is_ok()
            {
                continue;
            }
            debug_assert!(
                self.state
                    .bodies
                    .get(raw_body(*h))
                    .is_none_or(|rb| rb.is_sleeping()),
                "step_subset woke body {:#x}, which it left alone",
                h.to_bits()
            );
        }
        for raw in self.state.islands.active_bodies() {
            let h = body_handle(raw);
            debug_assert!(
                self.state
                    .body_meta
                    .get(&h)
                    .is_none_or(|m| m.kind != BodyKind::Dynamic)
                    || s.listed.binary_search(&h).is_ok()
                    || s.proxies
                        .bodies
                        .binary_search_by_key(&h, |p| p.handle)
                        .is_ok(),
                "step_subset left body {:#x} alone in the backend's awake set",
                h.to_bits()
            );
        }
    }

    /// Turns swept CCD on for fast dynamic bodies, or only for the `only` bodies.
    fn update_swept_ccd(&mut self, only: Option<&[BodyHandle]>) {
        let threshold = self.desc.ccd_swept_speed_mps;
        let st = &mut self.state;
        for (h, meta) in &st.body_meta {
            if meta.kind != BodyKind::Dynamic || meta.ccd != Ccd::Swept {
                continue;
            }
            if only.is_some_and(|l| l.binary_search(h).is_err()) {
                continue;
            }
            if let Some(rb) = st.bodies.get_mut(raw_body(*h)) {
                let fast = rb.linvel().length() > threshold;
                if rb.is_ccd_enabled() != fast {
                    rb.enable_ccd(fast);
                }
            }
        }
    }

    fn collider_info(&self, h: rp::ColliderHandle) -> Option<ColliderMeta> {
        let h = collider_handle(h);
        self.state
            .collider_meta
            .get(&h)
            .or_else(|| self.state.removed_colliders.get(&h))
            .cloned()
    }

    /// Turns the backend's events into ours. With `only`, keeps those of pairs with a listed
    /// body and leaves the impact memory of every other pair as it was.
    fn collect_events(&mut self, mut collector: Collector, only: Option<&[BodyHandle]>) {
        if let Some(raw) = self.region_events.as_mut() {
            raw.take(&mut collector);
            self.stepper.told = collector;
            return;
        }
        let listed = |body: BodyHandle| only.is_none_or(|l| l.binary_search(&body).is_ok());
        let collisions = collector.collisions.get_mut();
        let collisions = collisions.unwrap_or_else(PoisonError::into_inner);
        for event in collisions.drain(..) {
            let (c1, c2, started) = match event {
                rp::CollisionEvent::Started(a, b, _) => (a, b, true),
                rp::CollisionEvent::Stopped(a, b, _) => (a, b, false),
            };
            let (Some(m1), Some(m2)) = (self.collider_info(c1), self.collider_info(c2)) else {
                continue;
            };
            if !listed(m1.body) && !listed(m2.body) {
                continue;
            }
            let (Some(e1), Some(e2)) = (m1.entity, m2.entity) else {
                continue;
            };
            let event = if m1.sensor || m2.sensor {
                let (sensor, other) = if m1.sensor { (e1, e2) } else { (e2, e1) };
                if started {
                    CollisionEvent::TriggerEnter { sensor, other }
                } else {
                    CollisionEvent::TriggerExit { sensor, other }
                }
            } else {
                let (a, b) = if e1.to_bits() <= e2.to_bits() {
                    (e1, e2)
                } else {
                    (e2, e1)
                };
                if started {
                    CollisionEvent::ContactBegin { a, b }
                } else {
                    CollisionEvent::ContactEnd { a, b }
                }
            };
            self.events.push(event);
        }

        let forces = collector.forces.get_mut();
        let forces = forces.unwrap_or_else(PoisonError::into_inner);
        let threshold = self.desc.impact_impulse_threshold;
        let mut now = std::mem::take(&mut self.impacts_now);
        now.clear();
        for f in forces.drain(..) {
            if f.impulse < threshold {
                continue;
            }
            let (h1, h2) = (collider_handle(f.c1), collider_handle(f.c2));
            let key = (h1.min(h2), h1.max(h2));
            if only.is_some() && !self.pair_listed(key, &listed) {
                continue;
            }
            now.push(key);
            if self.state.impact_pairs.binary_search(&key).is_ok() {
                continue;
            }
            let (Some(m1), Some(m2)) = (self.collider_info(f.c1), self.collider_info(f.c2)) else {
                continue;
            };
            let (Some(a), Some(b)) = (m1.entity, m2.entity) else {
                continue;
            };
            self.events.push(CollisionEvent::Impact {
                a,
                b,
                point: self.world_pos(f.point),
                normal: m3(f.normal),
                impulse: f.impulse,
                material_a: f.materials[0].unwrap_or(m1.material),
                material_b: f.materials[1].unwrap_or(m2.material),
            });
        }
        if only.is_some() {
            let kept = self.state.impact_pairs.iter();
            now.extend(kept.filter(|key| !self.pair_listed(**key, &listed)));
        }
        now.sort_unstable();
        now.dedup();
        self.impacts_now = std::mem::replace(&mut self.state.impact_pairs, now);
        self.stepper.told = collector;
    }

    /// Whether either collider of a pair is on a body `listed` accepts.
    fn pair_listed(
        &self,
        (a, b): (ColliderHandle, ColliderHandle),
        listed: &impl Fn(BodyHandle) -> bool,
    ) -> bool {
        [a, b].iter().any(|h| {
            self.state
                .collider_meta
                .get(h)
                .or_else(|| self.state.removed_colliders.get(h))
                .is_some_and(|m| listed(m.body))
        })
    }

    fn break_joints(&mut self, dt: f32) {
        let mut broken = Vec::new();
        for (h, meta) in &self.state.joint_meta {
            if meta.break_force.is_none() && meta.break_torque.is_none() {
                continue;
            }
            let Some(joint) = self.state.impulse_joints.get(raw_joint(*h)) else {
                continue;
            };
            let [push, turn] = match &self.state.own {
                Some(own) => own.joint_pushed(raw_joint(*h)),
                None => load::load(
                    joint,
                    &self.state.bodies,
                    self.state.params.num_solver_iterations,
                ),
            };
            let (force, torque) = (push.length() / dt, turn.length() / dt);
            if meta.break_force.is_some_and(|max| force > max)
                || meta.break_torque.is_some_and(|max| torque > max)
            {
                broken.push((*h, meta.entity));
            }
        }
        for (h, entity) in broken {
            self.state.impulse_joints.remove(raw_joint(h), true);
            self.state.joint_meta.remove(&h);
            if let Some(joint) = entity {
                self.events.push(CollisionEvent::JointBroken { joint });
            }
        }
    }

    /// Tracks every dynamic body's sleep flag and raises `Sleep` and `Wake` for changes, only
    /// for `only` bodies when given.
    fn update_sleep_events(&mut self, only: Option<&[BodyHandle]>) {
        let st = &mut self.state;
        for meta in st.body_meta.iter_mut() {
            let (h, meta) = meta;
            if meta.kind != BodyKind::Dynamic {
                continue;
            }
            let Some(rb) = st.bodies.get(raw_body(*h)) else {
                continue;
            };
            let sleeping = rb.is_sleeping();
            if sleeping == meta.sleeping {
                continue;
            }
            meta.sleeping = sleeping;
            if only.is_some_and(|l| l.binary_search(h).is_err()) {
                continue;
            }
            if let Some(body) = meta.entity {
                self.events.push(if sleeping {
                    CollisionEvent::Sleep { body }
                } else {
                    CollisionEvent::Wake { body }
                });
            }
        }
    }

    /// Events raised by the last step, in a fixed order.
    pub fn events(&self) -> &[CollisionEvent] {
        &self.events
    }

    /// Static geometry changes since the last call.
    pub fn take_geometry_changes(&mut self) -> Vec<GeometryChanged> {
        if self.grid.is_some() {
            return self.grid_take_geometry_changes();
        }
        std::mem::take(&mut self.geometry_changes)
    }

    // --------------------------------------------------------------- queries

    /// The query snapshot for the current state. Rebuilt lazily after any change, so it is
    /// valid before the first step and between steps.
    pub fn query(&self) -> Arc<SceneQuery> {
        if self.grid.is_some() {
            return self.grid_query();
        }
        let mut published = lock(&self.published);
        if let Some(q) = &published.query {
            return Arc::clone(q);
        }
        let loose = self.loose_statics(&mut published);
        let statics = self.with_batches(&mut published, loose);
        let dynamics = Arc::new(QueryTree::new(self.query_entries(false)));
        let q = Arc::new(SceneQuery {
            origin: self.desc.origin,
            tick: self.state.tick,
            statics,
            dynamics,
            moves: Arc::new(BodyMoves::new(&self.state.moves)),
            batch_bucket: self.desc.batch_ray_bucket as usize,
            regions: None,
        });
        published.query = Some(Arc::clone(&q));
        self.body_tree_builds.fetch_add(1, Ordering::Relaxed);
        q
    }

    /// The query snapshot of the static geometry alone: no dynamic or kinematic body is in it.
    /// A moved body does not rebuild it, as it rebuilds [`Self::query`], so code that moves
    /// bodies and asks only about the level between the moves uses this one. Its tick is that of
    /// the call that built it. With regions each region's part is kept and the outer snapshot is
    /// made on each call, so ask once for a loop.
    pub fn query_statics(&self) -> Arc<SceneQuery> {
        if self.grid.is_some() {
            return self.grid_query_statics();
        }
        let mut published = lock(&self.published);
        let loose = self.loose_statics(&mut published);
        let epoch = self.state.batch_epoch;
        if let Some((l, e, q)) = &published.statics_query
            && Arc::ptr_eq(l, &loose)
            && *e == epoch
        {
            return Arc::clone(q);
        }
        let mut q = SceneQuery::empty(
            self.desc.origin,
            self.state.tick,
            self.desc.batch_ray_bucket as usize,
        );
        q.statics = self.with_batches(&mut published, Arc::clone(&loose));
        let q = Arc::new(q);
        published.statics_query = Some((loose, epoch, Arc::clone(&q)));
        q
    }

    /// The tree of the statics in no batch, built when they have changed.
    fn loose_statics(&self, published: &mut Published) -> Arc<QueryTree> {
        Arc::clone(
            published
                .statics
                .get_or_insert_with(|| Arc::new(QueryTree::new(self.query_entries(true)))),
        )
    }

    /// How many times [`Self::query`] has built the tree of the bodies that move, over all
    /// regions: a cost that grows with the bodies, paid again after each change. A test holds a
    /// loop to one build with it.
    pub fn body_tree_builds(&self) -> u64 {
        let own = self.body_tree_builds.load(Ordering::Relaxed);
        let regions = self.grid.iter().flat_map(|g| g.regions.values());
        own + regions.map(|w| w.body_tree_builds()).sum::<u64>()
    }

    fn query_entries(&self, statics: bool) -> Vec<QueryEntry> {
        let mut out = Vec::new();
        for (h, m) in &self.state.collider_meta {
            let Some(body) = self.state.body_meta.get(&m.body) else {
                continue;
            };
            if (body.kind == BodyKind::Static) != statics
                || (statics && self.state.bulk.group_of.contains_key(&m.body))
            {
                continue;
            }
            // A held body is in no query until the step after its hold starts (NETC-22).
            if self.is_held(m.body) {
                continue;
            }
            out.extend(self.query_entry(*h, m, body.kind));
        }
        out
    }

    /// A collider as queries see it, on a body of kind `kind`, at its current pose.
    fn query_entry(
        &self,
        h: ColliderHandle,
        m: &ColliderMeta,
        kind: BodyKind,
    ) -> Option<QueryEntry> {
        let c = self.state.colliders.get(raw_collider(h))?;
        let pose = self.parent_pose(c);
        Some(QueryEntry {
            collider: h,
            body: m.body,
            kind,
            entity: m.entity,
            shape: c.shared_shape().clone(),
            pose,
            aabb: entry_box(c.shape(), &pose),
            layer: m.layer,
            sensor: m.sensor,
            user_tag: m.user_tag,
            material: m.material,
            triangle_materials: m.triangle_materials.clone(),
            hit_relevant: m.hit_relevant,
            character: m.character,
            contacts: m.contacts,
            part: NO_PART,
        })
    }

    // ------------------------------------------------- snapshots and hashes

    fn layout(&self) -> u64 {
        let mut h = Fnv::new();
        h.u64(1); // snapshot layout version
        h.u64(u64::from(self.desc.tick_hz));
        h.u64(u64::from(self.desc.substeps_in_tick()));
        // A grid world's snapshots fit only a world with the same grid; a world without one
        // keeps its layout.
        if let Some(g) = &self.desc.regions {
            h.u64(2);
            h.u64(g.size_m.to_bits());
            h.u64(g.anchor.0.x.to_bits());
            h.u64(g.anchor.0.y.to_bits());
            h.u64(g.anchor.0.z.to_bits());
        }
        // The contacts of one kind of detection mean nothing to the other.
        if self.detector.is_some() {
            h.u64(3);
        }
        if self.desc.steps_in_house() {
            h.u64(4);
        }
        h.finish()
    }

    /// After a full restore: this world's own detector in place of the one of the world the snapshot was
    /// taken from, which now knows that world's shapes too.
    fn take_detection_back(&mut self) {
        let (Some(d), Some(theirs)) = (&self.detector, self.state.shapes.as_mut()) else {
            return;
        };
        if !Arc::ptr_eq(d.shapes(), theirs) {
            d.shapes().absorb(theirs);
            *theirs = Arc::clone(d.shapes());
        }
        let own = Dispatcher(Arc::clone(d));
        self.state.narrow_phase.set_query_dispatcher(own);
    }

    /// Everything, contact cache included: restoring it resimulates bit for bit, in contact too.
    /// This is the snapshot for rollback that peers must agree on bit for bit.
    pub fn snapshot(&self) -> PhysicsSnapshot {
        if self.grid.is_some() {
            return self.grid_snapshot();
        }
        PhysicsSnapshot {
            tick: self.state.tick,
            layout: self.layout(),
            content: Content::Full(Box::new(self.state.clone())),
        }
    }

    /// The state of the bodies `filter` selects and the joints among them, for a rollback that
    /// only resimulates those bodies. Unknown handles in [`BodySelection::Only`] are refused.
    ///
    /// On the in-house step (PHYS-10e) it keeps what the bodies touch and what their joints hold too, and they
    /// resimulate bit for bit, whatever the world's state when it is restored, as long as the bodies it leaves
    /// out do what they did, no body has gone to another region since, and this world has stepped before.
    /// Which pairs have told of an [`CollisionEvent::Impact`] is not kept, so some are told again. That takes about 0.6 kB more for each
    /// body in a heap.
    ///
    /// On the backend's step it keeps no contact cache. After a restore, kinematic bodies and bodies with no contact
    /// in the resimulated ticks resimulate bit for bit. Awake bodies in contact do not: they can
    /// differ by about a millimetre over 16 ticks, and by how much depends on the world's
    /// state when it is restored. Use [`PhysicsWorld::snapshot`] for a bit-exact rollback.
    pub fn snapshot_filtered(
        &self,
        filter: &PhysicsSnapshotFilter,
    ) -> Result<PhysicsSnapshot, PhysicsError> {
        let mut out = PhysicsSnapshot::default();
        self.snapshot_filtered_into(filter, &mut out)?;
        Ok(out)
    }

    /// [`PhysicsWorld::snapshot_filtered`] into `out`, reusing its body and joint buffers when it
    /// already holds body states, so a rollback that keeps one snapshot per tick allocates only
    /// while its buffers grow. On an error `out` is left an empty body-state snapshot.
    pub fn snapshot_filtered_into(
        &self,
        filter: &PhysicsSnapshotFilter,
        out: &mut PhysicsSnapshot,
    ) -> Result<(), PhysicsError> {
        let mut states = match std::mem::take(&mut out.content) {
            Content::Bodies(states) => states,
            Content::Full(_) | Content::Grid(_) => BodyStates::default(),
        };
        let filled = if self.grid.is_some() {
            self.grid_fill(&filter.bodies, &mut states)
        } else {
            states.regioned = false;
            fill_body_states(&self.state, &filter.bodies, &mut states)
                .map(|()| self.state.keep_all(&mut states))
        };
        if filled.is_err() {
            states.bodies.clear();
            states.joints.clear();
            states.kept = None;
        }
        out.content = Content::Bodies(states);
        out.tick = 0;
        out.layout = 0;
        filled?;
        out.tick = self.state.tick;
        out.layout = self.layout();
        Ok(())
    }

    /// Restores a snapshot from this world (or one built with the same tick rate and substeps).
    ///
    /// A full snapshot replaces the whole state. A body-state snapshot sets the tick and each of
    /// its bodies' state, and leaves every other body as it is; each of its bodies and joints
    /// must still exist with the same kind, or nothing changes and it is
    /// [`PhysicsError::SnapshotMismatch`]; a position beyond `WorldPos::MAX_LOCAL_RANGE` of the
    /// origin changes nothing and is [`PhysicsError::OutOfRegion`]. See
    /// [`PhysicsWorld::snapshot_filtered`] for what a body-state restore resimulates exactly.
    pub fn restore(&mut self, snapshot: &PhysicsSnapshot) -> Result<(), PhysicsError> {
        if snapshot.layout != self.layout() {
            return Err(PhysicsError::SnapshotMismatch);
        }
        match (&snapshot.content, self.grid.is_some()) {
            (Content::Full(state), false) => {
                self.state = (**state).clone();
                self.take_detection_back();
                self.pipeline = rp::PhysicsPipeline::new();
            }
            (Content::Bodies(states), false) => self.restore_bodies(states)?,
            (Content::Grid(snap), true) => self.lent(|w| w.grid_restore_full(snap))?,
            (Content::Bodies(states), true) => {
                self.lent(|w| w.grid_restore_bodies(states, snapshot.tick))?
            }
            // The layouts of a world with a grid and one without always differ.
            (Content::Grid(_), false) | (Content::Full(_), true) => {
                return Err(PhysicsError::SnapshotMismatch);
            }
        }
        self.state.tick = snapshot.tick;
        self.events.clear();
        if let Some(buf) = self.rewind.as_mut() {
            let metas = &self.state.collider_meta;
            // A removal the restore undid: every one for a full restore; for a body-state
            // restore, those of restored bodies whose collider exists again.
            let restored = match &snapshot.content {
                Content::Full(_) | Content::Grid(_) => None,
                Content::Bodies(states) => Some(&states.bodies[..]),
            };
            let is_among = |bodies: &[BodyState], body: BodyHandle| {
                bodies.binary_search_by_key(&body, |b| b.handle).is_ok()
            };
            buf.restore(
                snapshot.tick,
                |e| match &restored {
                    None => true,
                    Some(bodies) => is_among(bodies, e.body) && metas.contains_key(&e.collider),
                },
                // A static changed after the snapshot: a full restore undoes every change; a
                // body-state restore undoes a teleport of a restored body, not an attachment.
                |body, _, attached| match &restored {
                    None => true,
                    Some(bodies) => !attached && is_among(bodies, body),
                },
            );
            match restored {
                None => self.rewind_jump_all = true,
                // Only what is recorded, which is all that they are asked of.
                Some(bodies) => {
                    let hit = self.state.hit_index.values().map(|(body, _)| *body);
                    self.rewind_jumps
                        .extend(hit.filter(|b| is_among(bodies, *b)));
                }
            }
        }
        // The static query tree is rebuilt only when a restore moves a static body.
        let statics = match &snapshot.content {
            Content::Full(_) | Content::Grid(_) => true,
            Content::Bodies(states) => states.bodies.iter().any(|b| b.kind == BodyKind::Static),
        };
        self.invalidate(statics);
        // The newest slot always matches the live world after a restore.
        self.record_rewind();
        Ok(())
    }

    /// [`PhysicsWorld::restore`] of the bodies and joints of a body-state snapshot that still
    /// exist with the same kind (NETC-24). A body or joint removed since the snapshot, such as
    /// the body of an entity despawned inside a rollback window, is left out instead of refusing
    /// the whole restore. What is restored is written to `present` first (cleared, keeping its
    /// buffers, so a caller that keeps one allocates nothing once it has grown). Returns how many
    /// bodies were left out. A full snapshot restores as [`PhysicsWorld::restore`] does and
    /// leaves out none.
    pub fn restore_present(
        &mut self,
        snapshot: &PhysicsSnapshot,
        present: &mut PhysicsSnapshot,
    ) -> Result<u32, PhysicsError> {
        let Content::Bodies(states) = &snapshot.content else {
            return self.restore(snapshot).map(|()| 0);
        };
        let mut kept = match std::mem::take(&mut present.content) {
            Content::Bodies(kept) => kept,
            Content::Full(_) | Content::Grid(_) => BodyStates::default(),
        };
        kept.bodies.clear();
        kept.joints.clear();
        // The restore leaves out what is gone, and wakes what slept on it.
        kept.kept.clone_from(&states.kept);
        kept.hung.clone_from(&states.hung);
        if self.grid.is_some() {
            let gone = self.grid_present(states, &mut kept);
            present.tick = snapshot.tick;
            present.layout = snapshot.layout;
            present.content = Content::Bodies(kept);
            self.restore(present)?;
            return Ok(gone);
        }
        kept.regioned = states.regioned;
        let mut gone = 0u32;
        for body in &states.bodies {
            let same = self
                .state
                .body_meta
                .get(&body.handle)
                .is_some_and(|meta| meta.kind == body.kind)
                && self.state.bodies.get(raw_body(body.handle)).is_some();
            if same {
                kept.bodies.push(*body);
            } else {
                gone += 1;
            }
        }
        let joints = &self.state.impulse_joints;
        kept.joints.extend(
            states
                .joints
                .iter()
                .copied()
                .filter(|j| joints.get(raw_joint(*j)).is_some()),
        );
        present.tick = snapshot.tick;
        present.layout = snapshot.layout;
        present.content = Content::Bodies(kept);
        self.restore(present)?;
        Ok(gone)
    }

    /// Checks every body and joint first, so a refused snapshot changes nothing; then sets each
    /// body's state. Both passes walk the body metadata beside the snapshot's bodies, which are
    /// in handle order, and reach the backend's bodies by arena index.
    fn restore_bodies(&mut self, states: &BodyStates) -> Result<(), PhysicsError> {
        debug_assert!(states.bodies.windows(2).all(|w| w[0].handle < w[1].handle));
        let (Some(first), Some(last)) = (states.bodies.first(), states.bodies.last()) else {
            return self.check_joints(states);
        };
        let span = first.handle..=last.handle;
        let mut metas = self.state.body_meta.range(span.clone());
        for s in &states.bodies {
            let kind = loop {
                match metas.next() {
                    Some((h, _)) if *h < s.handle => {}
                    Some((h, m)) if *h == s.handle => break Some(m.kind),
                    _ => break None,
                }
            };
            if kind != Some(s.kind) || self.state.bodies.get(raw_body(s.handle)).is_none() {
                return Err(PhysicsError::SnapshotMismatch);
            }
        }
        self.check_joints(states)?;
        // The same range `create_body` and `set_kinematic_target` keep to.
        let limit = f64::from(WorldPos::MAX_LOCAL_RANGE);
        for s in &states.bodies {
            let target = (s.kind == BodyKind::Kinematic).then_some(s.next_translation);
            for t in std::iter::once(s.translation).chain(target) {
                let distance = f64::from(t.length());
                if distance > limit {
                    return Err(PhysicsError::OutOfRegion { distance, limit });
                }
            }
        }
        // A static one the restore moves goes back to the tree the restore has rebuilt.
        for s in states.bodies.iter().filter(|s| s.kind == BodyKind::Static) {
            let now = self.state.bodies.get(raw_body(s.handle));
            if now.is_some_and(|rb| *rb.position() != pose(s.translation, s.rotation)) {
                self.ungroup(s.handle);
            }
        }
        let st = &mut self.state;
        let mut metas = st.body_meta.range_mut(span);
        for s in &states.bodies {
            let meta = loop {
                match metas.next() {
                    Some((h, _)) if *h < s.handle => {}
                    Some((h, m)) if *h == s.handle => break Some(m),
                    _ => break None,
                }
            };
            if let Some(meta) = meta {
                meta.sleeping = s.sleeping;
            }
            let Some(rb) = st.bodies.get_mut(raw_body(s.handle)) else {
                continue;
            };
            // The backend's setters skip a value that is already set.
            rb.set_position(pose(s.translation, s.rotation), false);
            if s.kind == BodyKind::Kinematic {
                rb.set_next_kinematic_position(pose(s.next_translation, s.next_rotation));
                // Only kinematic bodies have moves.
                match s.moved {
                    Some(m) => st.moves.insert(s.handle, m),
                    None => st.moves.remove(&s.handle),
                };
            }
            if s.kind != BodyKind::Static {
                rb.reset_forces(false);
                rb.reset_torques(false);
                if s.sleeping {
                    rb.sleep();
                } else {
                    rb.wake_up(false);
                    rb.set_linvel(v3(s.linvel), false);
                    rb.set_angvel(v3(s.angvel), false);
                }
                rb.activation_mut().time_since_can_sleep = s.time_since_can_sleep;
                if let Some(own) = &mut st.own {
                    own.restored(raw_body(s.handle), rb);
                }
            }
        }
        if let Some(kept) = &states.kept {
            let moving = states.bodies.iter().filter(|s| s.kind != BodyKind::Static);
            st.restore_kept(moving.map(|s| s.handle), kept, kept.pairs(), &kept.rounds);
        }
        for (_, body) in states
            .hung
            .iter()
            .filter(|(j, _)| st.impulse_joints.get(raw_joint(*j)).is_none())
        {
            if let Some(rb) = st.bodies.get_mut(raw_body(*body)) {
                rb.wake_up(true);
            }
        }
        Ok(())
    }

    fn check_joints(&self, states: &BodyStates) -> Result<(), PhysicsError> {
        if states
            .joints
            .iter()
            .any(|j| self.state.impulse_joints.get(raw_joint(*j)).is_none())
        {
            return Err(PhysicsError::SnapshotMismatch);
        }
        Ok(())
    }

    /// A hash of every body's pose, velocity and sleep state, bit for bit.
    pub fn state_hash(&self) -> u64 {
        if let Some(g) = self.grid.as_deref() {
            return g.state_hash(self.state.tick);
        }
        let mut h = Fnv::new();
        h.u64(self.state.tick);
        for handle in self.state.body_meta.keys() {
            let Some(rb) = self.state.bodies.get(raw_body(*handle)) else {
                continue;
            };
            h.u64(handle.to_bits());
            h.vec(rb.translation());
            let r = rb.rotation();
            h.f32(r.x);
            h.f32(r.y);
            h.f32(r.z);
            h.f32(r.w);
            h.vec(rb.linvel());
            h.vec(rb.angvel());
            h.u64(u64::from(rb.is_sleeping()));
        }
        h.u64(self.state.joint_meta.len() as u64);
        h.finish()
    }

    // ------------------------------------------------------------ debug draw

    /// Adds lines for what `view` turns on: each collider's box in its own frame, then a normal
    /// from each contact point of every touching pair, both in collider-handle order.
    pub fn debug_draw(&self, draw: &mut DebugDraw, view: DebugView) -> DebugCounts {
        let mut counts = DebugCounts::default();
        let st = &self.state;
        if view.shapes {
            for h in st.collider_meta.keys() {
                let Some(c) = st.colliders.get(raw_collider(*h)) else {
                    continue;
                };
                let pose = c.position();
                let corners = c
                    .shape()
                    .compute_local_aabb()
                    .vertices()
                    .map(|v| m3(pose.transform_point(v)));
                counts.shapes += crate::debug::box_lines(draw, &corners);
            }
            // Each static batch's bounds as one box (PHYS-06b); its parts are not drawn.
            for r in st.batches.values().filter(|r| r.tree.is_some()) {
                let (min, max) = r.batch.bounds();
                let aabb = Aabb::new(
                    v3(min.relative_to(self.desc.origin)),
                    v3(max.relative_to(self.desc.origin)),
                );
                let corners = aabb.vertices().map(m3);
                counts.batches += crate::debug::box_lines(draw, &corners);
            }
        }
        if view.contacts {
            for h in st.collider_meta.keys() {
                let raw = raw_collider(*h);
                st.each_contact_point(raw, |at, normal| {
                    draw.line(at, at + normal * CONTACT_NORMAL_LENGTH);
                    counts.contacts += 1;
                });
            }
        }
        counts
    }

    /// Adds one query's ray: to its hit, then the hit's normal, or its full length on a miss.
    /// Returns the lines added.
    pub fn debug_ray(&self, draw: &mut DebugDraw, ray: &Ray, hit: Option<&RayHit>) -> usize {
        let from = ray.origin.relative_to(self.desc.origin);
        match hit {
            Some(hit) => {
                let at = hit.position.relative_to(self.desc.origin);
                draw.line(from, at);
                draw.line(at, at + hit.normal * CONTACT_NORMAL_LENGTH);
                2
            }
            None => {
                draw.line(from, from + ray.dir.normalize_or_zero() * ray.max_dist);
                1
            }
        }
    }

    pub fn stats(&self) -> PhysicsStats {
        if let Some(g) = self.grid.as_deref() {
            return g.stats(self.state.tick);
        }
        let mut s = PhysicsStats {
            colliders: self.state.collider_meta.len(),
            joints: self.state.joint_meta.len(),
            tick: self.state.tick,
            regions: 1,
            regions_active: 1,
            unproven_pushes: self.detector.as_ref().map_or(0, |d| d.unproven()),
            ..PhysicsStats::default()
        };
        for (h, m) in &self.state.body_meta {
            match m.kind {
                BodyKind::Dynamic => s.dynamic += 1,
                BodyKind::Kinematic => s.kinematic += 1,
                BodyKind::Static => s.statics += 1,
            }
            if self.is_sleeping(*h) == Some(true) && m.kind == BodyKind::Dynamic {
                s.sleeping += 1;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is compared between a client and its server (NETC-59): no zero's sign, and nothing that the step does not use.
    #[test]
    fn what_decides_a_tick_is_told_once_and_without_a_zeros_sign() {
        let of = |gravity, in_house_step| {
            PhysicsWorldDesc {
                gravity,
                // A run on the backend's step has it off, and the in-house step needs it.
                in_house_detection: true,
                in_house_step,
                ..PhysicsWorldDesc::default()
            }
            .deciding()
        };
        let down = Vec3::new(0.0, -9.81, 0.0);
        assert_eq!(of(Vec3::Y * -9.81, true), of(down, true));
        assert_eq!(of(-(Vec3::Y * 9.81), true), of(down, true));
        for in_house in [true, false] {
            let all = of(down, in_house);
            let has = |name| all.iter().any(|(n, _)| *n == name);
            assert_eq!(has("physics.rolling_resistance"), in_house);
            assert_eq!(has("physics.substeps"), !in_house);
        }
    }

    /// A body-state snapshot taken into the same `PhysicsSnapshot` again keeps its buffers.
    #[test]
    fn snapshot_filtered_into_reuses_its_buffers() {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
        for i in 0..64 {
            world
                .create_body(&BodyDesc::dynamic(WorldPos(euc_math::DVec3::new(
                    f64::from(i) * 2.0,
                    0.0,
                    0.0,
                ))))
                .unwrap();
        }
        let filter = PhysicsSnapshotFilter::moving();
        let mut out = PhysicsSnapshot::default();
        world.snapshot_filtered_into(&filter, &mut out).unwrap();
        let buffer = |s: &PhysicsSnapshot| match &s.content {
            Content::Bodies(states) => (states.bodies.as_ptr(), states.bodies.capacity()),
            Content::Full(_) | Content::Grid(_) => {
                unreachable!("a filtered snapshot holds body states")
            }
        };
        let first = buffer(&out);
        for _ in 0..3 {
            world.restore(&out).unwrap();
            world.snapshot_filtered_into(&filter, &mut out).unwrap();
            assert_eq!(buffer(&out), first);
        }
        let bytes = out.to_bytes();
        out.read_bytes(&bytes).unwrap();
        assert_eq!(buffer(&out), first);
    }

    /// The backend takes the setting and the in-house step its own, which only a world that takes that step has.
    #[test]
    fn a_tick_says_how_many_substeps_it_has() {
        let of = |tick_hz, in_house_detection, in_house_step| {
            PhysicsWorldDesc {
                tick_hz,
                substeps: 5,
                in_house_detection,
                in_house_step,
                ..PhysicsWorldDesc::default()
            }
            .substeps_in_tick()
        };
        assert_eq!([of(60, false, false), of(60, true, false)], [5, 5]);
        assert_eq!([of(60, true, true), of(128, true, true)], [6, 3]);
    }
}
