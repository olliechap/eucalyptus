//! ECS components and the three physics systems: `physics.sync_in`, `physics.step` and
//! `physics.sync_out`, run in that order in the `Tick` schedule.
//!
//! An entity with a [`WorldTransform`] and a [`Collider`] gets a body: the kind from its
//! [`RigidBody`], or static when it has none. Joints are entities with a [`Joint`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use euc_ecs::{ChildOf, Component, Entity, Resource, SystemDesc, World};
use euc_kernel::{App, JobSystem};
use euc_math::{Quat, Transform, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::character::KinematicCharacter;
use crate::serde_math;
use crate::types::{
    BodyDesc, BodyHandle, BodyKind, Ccd, CharacterContacts, ColliderDesc, ColliderHandle,
    CollisionLayer, D6Desc, JointDesc, JointHandle, JointKind, MassProps, PhysicsError,
    PhysicsMaterialId, ShapeRef,
};
use crate::world::{PhysicsWorld, PhysicsWorldDesc};

/// System names, for ordering other systems with `add_system_before`.
pub const SYNC_IN: &str = "physics.sync_in";
/// An empty marker before [`SYNC_IN`]: the last point at which a collider's pose can be set for
/// this tick's step. A system that poses a collider from another entity (a hit zone, a socket, a
/// volume attached to a pawn) is added with `add_system_between(POSE_COLLIDERS, SYNC_IN, ..)`,
/// on every side, networked or not; whatever moves the entities it follows (gameplay's movement,
/// netcode's server step) runs before it (NETC-20). Posing systems run in no set order among
/// themselves: one that reads what another posed anchors on it by name. A posing system poses
/// from `WorldTransform`, never from [`drawn_transform`], which is presentation (REND-17).
pub const POSE_COLLIDERS: &str = "physics.pose_colliders";
pub const STEP: &str = "physics.step";
pub const SYNC_OUT: &str = "physics.sync_out";

/// Access names declared by the physics systems. Systems that read or write the same data
/// declare these too so the parallel executor keeps them in order.
pub const PHYSICS_ACCESS: &str = "euc_physics::PhysicsWorld";
pub const TRANSFORM_ACCESS: &str = "euc_physics::WorldTransform";

/// The authoritative pose of an entity: an `f64` world position and a rotation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldTransform {
    #[serde(with = "serde_math::world_pos")]
    pub position: WorldPos,
    #[serde(with = "serde_math::quat")]
    pub rotation: Quat,
}

impl WorldTransform {
    pub fn at(position: WorldPos) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
        }
    }
}

impl Default for WorldTransform {
    fn default() -> Self {
        Self::at(WorldPos::ORIGIN)
    }
}

impl Component for WorldTransform {}

impl WorldTransform {
    /// The pose drawn for this simulated one: `offset`'s translation added and its rotation
    /// applied before (`drawn = offset.rotation · rotation`). No offset draws the pose itself.
    pub fn drawn(&self, offset: Option<&VisualOffset>) -> WorldTransform {
        let Some(o) = offset else {
            return *self;
        };
        let t = o.translation;
        WorldTransform {
            position: WorldPos(euc_math::DVec3::new(
                self.position.0.x + f64::from(t.x),
                self.position.0.y + f64::from(t.y),
                self.position.0.z + f64::from(t.z),
            )),
            rotation: quat_mul_normalized(o.rotation, self.rotation),
        }
    }
}

/// A render-only offset from an entity's simulated [`WorldTransform`] to the pose drawn, for
/// presentation smoothing (netcode's corrections, later interpolation). Simulation never reads
/// it: `physics.sync_in`, queries, movement and hit registration use `WorldTransform`, and
/// presentation draws [`drawn_transform`]. One system writes it per entity (netcode for
/// predicted entities; NETC-05 for interpolated ones).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualOffset {
    pub translation: Vec3,
    /// Applied before the simulated rotation.
    pub rotation: Quat,
}

impl Default for VisualOffset {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

impl Component for VisualOffset {}

/// The most `ChildOf` links [`drawn_transform`] climbs to find an offset. ECS refuses cycles, so
/// this only bounds the walk; past it a failed check is recorded (`euc_diagnostics`).
pub(crate) const DRAWN_DEPTH: usize = 16;

/// The pose drawn for `entity`: its [`WorldTransform`] with the [`VisualOffset`] of the nearest
/// of itself and its `ChildOf` ancestors that has one (NETC-15). An ancestor's offset moves the
/// entity rigidly with it, its rotation turning about the ancestor's position, so a socket, a
/// light or an emitter on a smoothed pawn is drawn where the pawn is. Presentation reads this
/// (the camera rig's target, the audio listener and emitters, lights and cosmetic effects);
/// movement, AI, physics, hit registration and anything that shows gameplay state (occluding
/// smoke, hit volumes) read `WorldTransform`.
///
/// Tick interpolation (REND-17). When the frame's `TickAlpha` is below 1, the pose is first
/// blended between the tick's two poses: the nearest of the entity and its ancestors that
/// carries a `PreviousTransform` is drawn between its previous and current pose, and carries
/// an untracked descendant rigidly with it; the offset is then applied about its holder's
/// interpolated pose. At alpha 1, with no `TickAlpha`, and so for everything that runs inside
/// a tick, none of that is entered and the result is the pose above, bit for bit. A system
/// that poses colliders (`POSE_COLLIDERS`) reads `WorldTransform`, never this.
///
/// An entity with a [`DrawnOn`](crate::DrawnOn), and what hangs from it, is drawn where the
/// entity it is on is drawn instead, whatever offset or previous pose of its own it has.
pub fn drawn_transform(world: &World, entity: Entity) -> Option<WorldTransform> {
    let t = world.get::<WorldTransform>(entity)?;
    crate::drawn_on::drawn(world, entity, t).or_else(|| drawn_by_itself(world, entity, t))
}

/// [`drawn_transform`] of an entity that is drawn on no other.
pub(crate) fn drawn_by_itself(
    world: &World,
    entity: Entity,
    t: &WorldTransform,
) -> Option<WorldTransform> {
    if let Some(alpha) = crate::tick_interp::blend_alpha(world) {
        return Some(crate::tick_interp::drawn_blended(world, entity, t, alpha));
    }
    let mut at = entity;
    for _ in 0..DRAWN_DEPTH {
        if let Some(offset) = world.get::<VisualOffset>(at) {
            if at == entity {
                return Some(t.drawn(Some(offset)));
            }
            let Some(pivot) = world.get::<WorldTransform>(at) else {
                return Some(*t);
            };
            let arm = offset
                .rotation
                .rotate(t.position.relative_to(pivot.position));
            return Some(WorldTransform {
                position: pivot.position.offset(offset.translation + arm),
                rotation: quat_mul_normalized(offset.rotation, t.rotation),
            });
        }
        match world.get::<ChildOf>(at) {
            Some(ChildOf(parent)) => at = *parent,
            None => return Some(*t),
        }
    }
    // Deeper than any rig: drawn at the simulated pose, and the failed check says so.
    euc_diagnostics::record_check_failure(
        "drawn_transform: more than 16 ChildOf links; drawn at the simulated pose",
    );
    Some(*t)
}

pub(crate) fn quat_mul_normalized(a: Quat, b: Quat) -> Quat {
    let q = Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    };
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if n <= f32::EPSILON {
        return Quat::IDENTITY;
    }
    Quat {
        x: q.x / n,
        y: q.y / n,
        z: q.z / n,
        w: q.w / n,
    }
}

/// Velocity written back by physics for dynamic and kinematic bodies.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Velocity {
    #[serde(with = "serde_math::vec3")]
    pub linear: Vec3,
    #[serde(with = "serde_math::vec3")]
    pub angular: Vec3,
}

impl Component for Velocity {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RigidBody {
    pub kind: BodyKind,
    pub mass: MassProps,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_scale: f32,
    pub ccd: Ccd,
    pub can_sleep: bool,
}

impl RigidBody {
    pub fn new(kind: BodyKind) -> Self {
        Self {
            kind,
            mass: MassProps::Auto,
            linear_damping: 0.0,
            angular_damping: 0.05,
            gravity_scale: 1.0,
            ccd: Ccd::Speculative,
            can_sleep: true,
        }
    }

    pub fn dynamic() -> Self {
        Self::new(BodyKind::Dynamic)
    }

    pub fn kinematic() -> Self {
        Self::new(BodyKind::Kinematic)
    }

    pub fn fixed() -> Self {
        Self::new(BodyKind::Static)
    }
}

impl Component for RigidBody {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collider {
    pub shape: ShapeRef,
    #[serde(with = "serde_math::transform")]
    pub local: Transform,
    pub material: PhysicsMaterialId,
    pub layer: CollisionLayer,
    pub sensor: bool,
    pub hit_relevant: bool,
    pub user_tag: u32,
    /// A character's own collider ([`ColliderDesc::character`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub character: bool,
    /// How this character meets others ([`ColliderDesc::contacts`], PHYS-37).
    #[serde(default, skip_serializing_if = "CharacterContacts::is_default")]
    pub contacts: CharacterContacts,
    /// A material per triangle of a triangle mesh ([`ColliderDesc::triangle_materials`]);
    /// empty uses `material` throughout.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triangle_materials: Vec<PhysicsMaterialId>,
}

impl Collider {
    pub fn new(shape: ShapeRef) -> Self {
        Self {
            shape,
            local: Transform::IDENTITY,
            material: PhysicsMaterialId::DEFAULT,
            layer: CollisionLayer::DEFAULT,
            sensor: false,
            hit_relevant: false,
            user_tag: 0,
            character: false,
            contacts: CharacterContacts::default(),
            triangle_materials: Vec::new(),
        }
    }

    pub fn sensor(shape: ShapeRef) -> Self {
        Self {
            sensor: true,
            ..Self::new(shape)
        }
    }

    fn desc(&self, entity: Entity) -> ColliderDesc {
        ColliderDesc {
            shape: self.shape.clone(),
            local: self.local,
            material: self.material,
            layer: self.layer,
            sensor: self.sensor,
            hit_relevant: self.hit_relevant,
            user_tag: self.user_tag,
            character: self.character,
            contacts: self.contacts,
            entity: Some(entity),
            triangle_materials: (!self.triangle_materials.is_empty())
                .then(|| self.triangle_materials.as_slice().into()),
        }
    }
}

impl Component for Collider {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    #[serde(with = "serde_math::entity")]
    pub body_a: Entity,
    /// `None` joins `body_a` to the world.
    #[serde(with = "serde_math::opt_entity")]
    pub body_b: Option<Entity>,
    #[serde(with = "serde_math::transform")]
    pub frame_a: Transform,
    #[serde(with = "serde_math::transform")]
    pub frame_b: Transform,
    pub kind: JointKind,
    pub break_force: Option<f32>,
    pub break_torque: Option<f32>,
}

impl Component for Joint {}

/// Whether `new` is the same D6 joint as `old` with another drive.
fn same_but_drive(old: &Joint, new: &Joint) -> bool {
    let (JointKind::D6(was), JointKind::D6(is)) = (&old.kind, &new.kind) else {
        return false;
    };
    let mut moved = old.clone();
    let mut d6 = was.clone();
    // Neither has one here: not even a drive that makes no sense takes the joint away.
    d6.drive = None;
    moved.kind = JointKind::D6(d6);
    let mut bare = new.clone();
    bare.kind = JointKind::D6(Box::new(D6Desc {
        drive: None,
        ..(**is).clone()
    }));
    moved == bare
}

/// The job system simulation systems share. A game with an app installs physics with
/// [`PhysicsPlugin::install_in`], which inserts the app's pool, or the one
/// [`PhysicsPlugin::with_jobs`] names, in the app's job mode (PHYS-46). For a world with no app,
/// [`PhysicsPlugin::install`] inserts one when none is present (PHYS-43): the pool `with_jobs`
/// names, or else the process's shared pool with `physics.sim_workers` workers (PHYS-44).
#[derive(Clone)]
pub struct SimJobs(pub Arc<JobSystem>);

impl SimJobs {
    /// A pool of its own, with `workers` threads.
    pub fn new(workers: usize) -> Self {
        Self(Arc::new(JobSystem::new(workers)))
    }

    /// The app's pool (KERN-15), so the simulation runs on the process's workers.
    pub fn of_app(app: &App) -> Self {
        Self(Arc::clone(app.shared_jobs()))
    }

    /// The process's pool with `workers` threads, shared by every world that asks for one with
    /// that count (PHYS-44): two worlds in one process run on one pool, not one each. The pool
    /// lives while a world holds it; the next world after the last one drops starts a new one.
    pub fn shared(workers: usize) -> Self {
        static POOLS: Mutex<Vec<(usize, Weak<JobSystem>)>> = Mutex::new(Vec::new());
        let mut pools = POOLS.lock().unwrap_or_else(PoisonError::into_inner);
        pools.retain(|(_, pool)| pool.strong_count() > 0);
        if let Some(pool) = pools
            .iter()
            .filter(|(n, _)| *n == workers)
            .find_map(|(_, pool)| pool.upgrade())
        {
            return Self(pool);
        }
        let pool = Arc::new(JobSystem::new(workers));
        pools.push((workers, Arc::downgrade(&pool)));
        Self(pool)
    }
}

impl Resource for SimJobs {}
impl Resource for PhysicsWorld {}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EcsBody {
    pub body: BodyHandle,
    pub collider: Option<ColliderHandle>,
    pub rigid: Option<RigidBody>,
    pub shape: Option<Collider>,
    pub written: WorldTransform,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EcsJoint {
    pub joint: JointHandle,
    pub source: Joint,
}

/// What the sync systems created for which entity. Lives inside the physics state so a
/// snapshot restores it too.
#[derive(Clone, Debug, Default)]
pub(crate) struct EcsLinks {
    pub bodies: BTreeMap<u64, EcsBody>,
    pub joints: BTreeMap<u64, EcsJoint>,
    pub errors: BTreeMap<u64, PhysicsError>,
}

/// Whether the ECS `physics.step` system steps the world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepMode {
    /// `physics.step` steps the whole world each tick.
    #[default]
    Full,
    /// `physics.step` stays registered, as the anchor other systems order against, and does
    /// nothing: something else steps the world (netcode's client predicts with `step_subset`).
    /// `physics.sync_in` and `physics.sync_out` still run.
    External,
}

/// Registers components and systems on a world.
pub struct PhysicsPlugin {
    pub desc: PhysicsWorldDesc,
    /// [`StepMode::Full`] from [`PhysicsPlugin::new`].
    pub step_mode: StepMode,
    /// The pool a world without [`SimJobs`] gets: `None` from [`PhysicsPlugin::new`], which
    /// means the app's pool under [`PhysicsPlugin::install_in`] (PHYS-46), and the process's
    /// shared pool ([`SimJobs::shared`]) under [`PhysicsPlugin::install`], for a world with no
    /// app.
    pub jobs: Option<Arc<JobSystem>>,
}

impl PhysicsPlugin {
    pub fn new(desc: PhysicsWorldDesc) -> Self {
        Self {
            desc,
            step_mode: StepMode::Full,
            jobs: None,
        }
    }

    /// Runs the simulation on `jobs` when the world has no [`SimJobs`] yet: the app's pool
    /// (`App::shared_jobs`, or a client's `Client::jobs`), so a client runs one pool (PHYS-44).
    pub fn with_jobs(mut self, jobs: Arc<JobSystem>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Sets who steps the world (NETC-13): a networked client's world is `External`.
    pub fn with_step_mode(mut self, mode: StepMode) -> Self {
        self.step_mode = mode;
        self
    }

    /// [`Self::install`] on `world` for `app` (PHYS-46). A world without [`SimJobs`] runs on the
    /// pool [`Self::with_jobs`] names, or else the app's own pool ([`SimJobs::of_app`]), never
    /// the process's shared pool, so a client that does not call `with_jobs` still runs one
    /// pool. Whichever pool it gets, or the world already holds, must run in the app's job
    /// mode: a Deterministic app's physics on a Normal pool is refused with
    /// [`PhysicsError::JobModeMismatch`], as `App::with_jobs` refuses one (KERN-41).
    pub fn install_in(&self, app: &App, world: &mut World) -> Result<(), PhysicsError> {
        // An invalid description is refused before the pool is chosen or anything inserted.
        self.desc.validate()?;
        let app_mode = app.shared_jobs().mode();
        let pool = match world.resource::<SimJobs>() {
            Some(jobs) => Arc::clone(&jobs.0),
            None => self
                .jobs
                .clone()
                .unwrap_or_else(|| Arc::clone(app.shared_jobs())),
        };
        if pool.mode() != app_mode {
            return Err(PhysicsError::JobModeMismatch {
                app: app_mode,
                pool: pool.mode(),
            });
        }
        let supplied = world.resource::<SimJobs>().is_some();
        // Checked before anything is inserted, so a refused install leaves the world as it was.
        PhysicsWorld::new(self.desc.clone())?;
        if !supplied {
            world.insert_resource(SimJobs(pool));
        }
        self.install(world)
    }

    /// What `physics.sim_workers` asks that `pool` does not run (PHYS-46): a note when the
    /// setting names a worker count (not 0, the default) and the pool the world runs on, one
    /// supplied by [`Self::with_jobs`], [`SimJobs::of_app`] or the game, has another.
    /// [`Self::install`] logs it once per install, so once per world.
    pub fn unrun_workers_note(&self, pool: &JobSystem) -> Option<String> {
        let asked = self.desc.sim_workers;
        (asked != 0 && asked as usize != pool.worker_count()).then(|| {
            format!(
                "physics.sim_workers is {asked}, but the physics runs on a supplied pool of {} \
                 workers; the setting only sizes the pool physics makes itself",
                pool.worker_count()
            )
        })
    }

    /// For a world with no app, such as a test world, a cook or a tool: a game with an app uses
    /// [`Self::install_in`], since this install does no job-mode check and, without
    /// [`Self::with_jobs`], gives the world the process's shared pool, which runs in Normal mode
    /// (PHYS-46).
    ///
    /// Inserts the [`PhysicsWorld`] resource (and, if none is present, a [`SimJobs`]: the pool
    /// [`PhysicsPlugin::with_jobs`] names, or else the process's shared pool with
    /// [`PhysicsWorldDesc::sim_job_workers`] workers, so the simulation's batches run in
    /// parallel by default and worlds share their workers; PHYS-43, PHYS-44),
    /// registers the reflected components and adds the three systems, with the
    /// [`POSE_COLLIDERS`] marker before them.
    pub fn install(&self, world: &mut World) -> Result<(), PhysicsError> {
        let mut physics = PhysicsWorld::new(self.desc.clone())?;
        physics.set_step_mode(self.step_mode);
        world.insert_resource(physics);
        match world.resource::<SimJobs>() {
            Some(jobs) => {
                if let Some(note) = self.unrun_workers_note(&jobs.0) {
                    tracing::warn!("{note}");
                }
            }
            None => {
                let jobs = match &self.jobs {
                    Some(jobs) => {
                        if let Some(note) = self.unrun_workers_note(jobs) {
                            tracing::warn!("{note}");
                        }
                        SimJobs(Arc::clone(jobs))
                    }
                    None => SimJobs::shared(self.desc.sim_job_workers()),
                };
                world.insert_resource(jobs);
            }
        }
        world.register_reflected::<WorldTransform>("euc_physics::WorldTransform");
        world.register_reflected::<Velocity>("euc_physics::Velocity");
        world.register_reflected::<RigidBody>("euc_physics::RigidBody");
        world.register_reflected::<Collider>("euc_physics::Collider");
        world.register_reflected::<Joint>("euc_physics::Joint");
        world.register_reflected::<KinematicCharacter>("euc_physics::KinematicCharacter");
        let access = &[PHYSICS_ACCESS, TRANSFORM_ACCESS];
        // The marker writes what the syncs write, so the parallel executor keeps it in its
        // place between what moves entities and what poses colliders from them.
        world.add_system_before(
            SYNC_IN,
            SystemDesc {
                name: POSE_COLLIDERS,
                reads: &[],
                writes: access,
            },
            |_: &mut World| {},
        );
        world.add_system_before(
            STEP,
            SystemDesc {
                name: SYNC_IN,
                reads: &[],
                writes: access,
            },
            sync_in,
        );
        world.add_system_before(
            SYNC_OUT,
            SystemDesc {
                name: STEP,
                reads: &[],
                writes: access,
            },
            step,
        );
        world.add_system_with(
            SystemDesc {
                name: SYNC_OUT,
                reads: &[],
                writes: access,
            },
            sync_out,
        );
        Ok(())
    }
}

struct BodyInput {
    entity: Entity,
    rigid: Option<RigidBody>,
    shape: Option<Collider>,
    transform: WorldTransform,
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn sync_in(world: &mut World) {
    let mut ids: Vec<Entity> = world.entities_with::<Collider>();
    ids.extend(world.entities_with::<RigidBody>());
    ids.sort_by_key(|e| e.to_bits());
    ids.dedup();
    let inputs: Vec<BodyInput> = ids
        .into_iter()
        .filter_map(|entity| {
            Some(BodyInput {
                entity,
                rigid: world.get::<RigidBody>(entity).copied(),
                shape: world.get::<Collider>(entity).cloned(),
                transform: *world.get::<WorldTransform>(entity)?,
            })
        })
        .collect();
    let mut joint_ids = world.entities_with::<Joint>();
    joint_ids.sort_by_key(|e| e.to_bits());
    let joints: Vec<(Entity, Joint)> = joint_ids
        .into_iter()
        .filter_map(|e| world.get::<Joint>(e).cloned().map(|j| (e, j)))
        .collect();
    if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
        physics.sync_bodies(&inputs_view(&inputs));
        physics.sync_joints(&joints);
    }
}

type InputView<'a> = (
    Entity,
    Option<&'a RigidBody>,
    Option<&'a Collider>,
    WorldTransform,
);

fn inputs_view(inputs: &[BodyInput]) -> Vec<InputView<'_>> {
    inputs
        .iter()
        .map(|i| (i.entity, i.rigid.as_ref(), i.shape.as_ref(), i.transform))
        .collect()
}

fn step(world: &mut World) {
    if world
        .resource::<PhysicsWorld>()
        .is_none_or(|p| p.step_mode() == StepMode::External)
    {
        return;
    }
    let jobs = world
        .resource::<SimJobs>()
        .map(|j| Arc::clone(&j.0))
        .unwrap_or_else(|| Arc::new(JobSystem::new(0)));
    if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
        let dt = f64::from(physics.desc().tick_dt());
        physics.step(&jobs, dt);
    }
}

fn sync_out(world: &mut World) {
    let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
        return;
    };
    let updates = physics.ecs_outputs();
    let events = physics.events().to_vec();
    let geometry = physics.take_geometry_changes();
    for (entity, transform, linear, angular) in updates {
        if let Some(t) = world.get_mut::<WorldTransform>(entity) {
            *t = transform;
        }
        if world.get::<Velocity>(entity).is_some()
            && let Some(v) = world.get_mut::<Velocity>(entity)
        {
            *v = Velocity { linear, angular };
        }
    }
    for event in events {
        world.send_event(event);
    }
    for change in geometry {
        world.send_event(change);
    }
}

impl PhysicsWorld {
    fn create_for(
        &mut self,
        entity: Entity,
        rigid: Option<&RigidBody>,
        shape: Option<&Collider>,
        transform: WorldTransform,
    ) -> Result<EcsBody, PhysicsError> {
        let r = rigid.copied().unwrap_or_else(RigidBody::fixed);
        let desc = BodyDesc {
            kind: r.kind,
            position: transform.position,
            rotation: transform.rotation,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: r.mass,
            linear_damping: r.linear_damping,
            angular_damping: r.angular_damping,
            gravity_scale: r.gravity_scale,
            ccd: r.ccd,
            can_sleep: r.can_sleep,
            entity: Some(entity),
        };
        if let Some(c) = shape {
            // Validate before creating anything so a bad shape leaves no orphan body.
            c.shape.validate()?;
        }
        let body = self.create_body(&desc)?;
        let collider = match shape {
            Some(c) => match self.attach_collider(body, &c.desc(entity)) {
                Ok(h) => Some(h),
                Err(err) => {
                    let _ = self.destroy_body(body);
                    return Err(err);
                }
            },
            None => None,
        };
        self.hold_if_asked(entity, body);
        Ok(EcsBody {
            body,
            collider,
            rigid: rigid.copied(),
            shape: shape.cloned(),
            written: transform,
        })
    }

    pub(crate) fn sync_bodies(&mut self, inputs: &[InputView<'_>]) {
        let alive: BTreeSet<u64> = inputs.iter().map(|i| i.0.to_bits()).collect();
        let stale: Vec<u64> = self
            .links()
            .bodies
            .keys()
            .filter(|k| !alive.contains(k))
            .copied()
            .collect();
        for key in stale {
            if let Some(link) = self.links_mut().bodies.remove(&key) {
                let _ = self.destroy_body(link.body);
            }
        }
        self.links_mut().errors.retain(|k, _| alive.contains(k));
        for &(entity, rigid, shape, transform) in inputs {
            self.sync_one(entity, rigid, shape, transform);
        }
    }

    /// One entity's part of the sync: its body is created, replaced when its `RigidBody`
    /// changed, or updated.
    fn sync_one(
        &mut self,
        entity: Entity,
        rigid: Option<&RigidBody>,
        shape: Option<&Collider>,
        transform: WorldTransform,
    ) {
        let key = entity.to_bits();
        let existing = self.links().bodies.get(&key).cloned();
        let result = match existing {
            None => self.create_for(entity, rigid, shape, transform),
            Some(link) if link.rigid.as_ref() != rigid => {
                let _ = self.destroy_body(link.body);
                self.create_for(entity, rigid, shape, transform)
            }
            Some(mut link) => self
                .update_link(entity, &mut link, shape, transform)
                .map(|_| link),
        };
        match result {
            Ok(link) => {
                self.links_mut().errors.remove(&key);
                self.links_mut().bodies.insert(key, link);
            }
            Err(err) => {
                self.links_mut().bodies.remove(&key);
                self.links_mut().errors.insert(key, err);
            }
        }
    }

    /// Gives the body the ECS sync made for `from` to `to`, in place: the same body and
    /// collider handles, the same order among the bodies, pose, velocity and contacts, so a
    /// body-state snapshot taken before still restores it. `rigid` and `shape` are the
    /// `RigidBody` and `Collider` that `to` carries; they must equal the ones the body was made
    /// from, so the next sync keeps the body instead of making another. Give `to` the
    /// `WorldTransform` of `from` as well, or that sync moves the body to `to`'s.
    ///
    /// It has one purpose: netcode puts the server's entity in the place of a client's
    /// predicted copy (NETC-22), and the copy's body, with its history, goes with it. Nothing
    /// else should call it.
    ///
    /// Everything that names the entity is updated: the sync's link, the body, each of its
    /// colliders (so query hits and contact events name `to`), a pending
    /// [`PhysicsWorld::hold_first_step`], and the rewind buffer's record of each collider, so a
    /// rewound query inside the window names `to` as well. `from` keeps its components; unless
    /// it is despawned or loses them, the next sync makes it a new body.
    ///
    /// Refused, with nothing changed: the world does not allow it
    /// ([`PhysicsWorld::set_allow_rebind`], off by default; only netcode's client plugin turns
    /// it on, so a server never rebinds and its rewind records are never rewritten), with
    /// [`PhysicsError::RebindNotAllowed`]; `from` is `to`; `from` has no synced body; `to`
    /// already has a body or a link; or `rigid` or `shape` differs from what the body was made
    /// from.
    pub fn rebind_entity(
        &mut self,
        from: Entity,
        to: Entity,
        rigid: Option<&RigidBody>,
        shape: Option<&Collider>,
    ) -> Result<BodyHandle, PhysicsError> {
        let (from_key, to_key) = (from.to_bits(), to.to_bits());
        let refuse = |why: &str| {
            Err(PhysicsError::InvalidValue(format!(
                "rebind {from_key:#x} to {to_key:#x}: {why}"
            )))
        };
        if !self.allow_rebind() {
            return Err(PhysicsError::RebindNotAllowed);
        }
        if from == to {
            return refuse("the same entity");
        }
        if self.links().bodies.contains_key(&to_key) || self.body_of(to).is_some() {
            return refuse("the taker already has a body");
        }
        let Some(link) = self.links().bodies.get(&from_key) else {
            return Err(PhysicsError::StaleHandle(from_key));
        };
        if link.rigid.as_ref() != rigid || link.shape.as_ref() != shape {
            return refuse("the taker's RigidBody or Collider differs");
        }
        let link = self
            .links_mut()
            .bodies
            .remove(&from_key)
            .expect("found above");
        let body = link.body;
        self.links_mut().bodies.insert(to_key, link);
        self.links_mut().errors.remove(&to_key);
        self.rebind_body(body, from, to);
        Ok(body)
    }
}

/// Runs the body part of `physics.sync_in` for one entity, now: its body is created from its
/// `RigidBody`, `Collider` and `WorldTransform` (or updated, as the sync would), without
/// waiting for the world schedule. An entity with no `WorldTransform`, or neither a `RigidBody`
/// nor a `Collider`, is left alone. Returns the entity's body.
///
/// Why it exists: a client's netcode creates a predicted spawn's body inside the predicted
/// tick that spawns it, where the server's sync creates it (NETC-22).
pub fn sync_in_entity(world: &mut World, entity: Entity) -> Option<BodyHandle> {
    let rigid = world.get::<RigidBody>(entity).copied();
    let shape = world.get::<Collider>(entity).cloned();
    let transform = *world.get::<WorldTransform>(entity)?;
    if rigid.is_none() && shape.is_none() {
        return None;
    }
    let physics = world.resource_mut::<PhysicsWorld>()?;
    physics.sync_one(entity, rigid.as_ref(), shape.as_ref(), transform);
    physics.body_of(entity)
}

impl PhysicsWorld {
    fn update_link(
        &mut self,
        entity: Entity,
        link: &mut EcsBody,
        shape: Option<&Collider>,
        transform: WorldTransform,
    ) -> Result<(), PhysicsError> {
        if link.shape.as_ref() != shape {
            if let Some(old) = link.collider.take() {
                let _ = self.detach_collider(old);
            }
            if let Some(c) = shape {
                link.collider = Some(self.attach_collider(link.body, &c.desc(entity))?);
            }
            link.shape = shape.cloned();
        }
        if transform != link.written {
            match self.body_kind(link.body) {
                Some(BodyKind::Kinematic) => {
                    self.set_kinematic_target(link.body, transform.position, transform.rotation)?
                }
                Some(_) => self.teleport_body(link.body, transform.position, transform.rotation)?,
                None => return Err(PhysicsError::StaleHandle(link.body.to_bits())),
            }
            link.written = transform;
        }
        Ok(())
    }

    pub(crate) fn sync_joints(&mut self, joints: &[(Entity, Joint)]) {
        let alive: BTreeSet<u64> = joints.iter().map(|(e, _)| e.to_bits()).collect();
        let stale: Vec<u64> = self
            .links()
            .joints
            .keys()
            .filter(|k| !alive.contains(k))
            .copied()
            .collect();
        for key in stale {
            if let Some(link) = self.links_mut().joints.remove(&key) {
                let _ = self.destroy_joint(link.joint);
            }
        }
        for (entity, joint) in joints {
            let key = entity.to_bits();
            match self.links().joints.get(&key) {
                // Unchanged, or broken: a broken joint is not rebuilt every tick.
                Some(link) if &link.source == joint => continue,
                // Only its drive is another: the joint goes on, with what it holds.
                Some(link) if same_but_drive(&link.source, joint) => {
                    let (handle, JointKind::D6(d6)) = (link.joint, &joint.kind) else {
                        continue;
                    };
                    let set = self.set_joint_drive(handle, d6.drive.as_ref());
                    match set {
                        Err(PhysicsError::StaleHandle(_)) => {}
                        Err(err) => {
                            self.links_mut().errors.insert(key, err);
                            continue;
                        }
                        Ok(()) => {
                            self.links_mut().errors.remove(&key);
                        }
                    }
                    if let Some(link) = self.links_mut().joints.get_mut(&key) {
                        link.source = joint.clone();
                    }
                    continue;
                }
                Some(link) => {
                    let old = link.joint;
                    let _ = self.destroy_joint(old);
                    self.links_mut().joints.remove(&key);
                }
                None => {}
            }
            let (Some(a), b) = (
                self.body_of(joint.body_a),
                joint.body_b.map(|e| self.body_of(e)),
            ) else {
                continue;
            };
            let b = match b {
                Some(None) => continue,
                Some(Some(b)) => Some(b),
                None => None,
            };
            let desc = JointDesc {
                body_a: a,
                body_b: b,
                frame_a: joint.frame_a,
                frame_b: joint.frame_b,
                kind: joint.kind.clone(),
                break_force: joint.break_force,
                break_torque: joint.break_torque,
                contacts_enabled: false,
                entity: Some(*entity),
            };
            match self.create_joint(&desc) {
                Ok(handle) => {
                    self.links_mut().errors.remove(&key);
                    self.links_mut().joints.insert(
                        key,
                        EcsJoint {
                            joint: handle,
                            source: joint.clone(),
                        },
                    );
                }
                Err(err) => {
                    self.links_mut().errors.insert(key, err);
                }
            }
        }
    }

    /// New poses and velocities for moving bodies whose pose changed since the last write.
    pub(crate) fn ecs_outputs(&mut self) -> Vec<(Entity, WorldTransform, Vec3, Vec3)> {
        let mut out = Vec::new();
        let keys: Vec<u64> = self.links().bodies.keys().copied().collect();
        for key in keys {
            let Some(link) = self.links().bodies.get(&key) else {
                continue;
            };
            let body = link.body;
            if !matches!(
                self.body_kind(body),
                Some(BodyKind::Dynamic | BodyKind::Kinematic)
            ) {
                continue;
            }
            let (Some((position, rotation)), Some((linear, angular)), Some(entity)) = (
                self.body_pose(body),
                self.body_velocity(body),
                Entity::from_bits(key),
            ) else {
                continue;
            };
            let transform = WorldTransform { position, rotation };
            if transform == link.written {
                continue;
            }
            if let Some(link) = self.links_mut().bodies.get_mut(&key) {
                link.written = transform;
            }
            out.push((entity, transform, linear, angular));
        }
        out
    }

    /// Entities whose components could not become bodies or joints, with the reason.
    pub fn sync_errors(&self) -> Vec<(Entity, PhysicsError)> {
        self.links()
            .errors
            .iter()
            .filter_map(|(k, e)| Entity::from_bits(*k).map(|ent| (ent, e.clone())))
            .collect()
    }
}
