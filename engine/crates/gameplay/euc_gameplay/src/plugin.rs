//! ECS systems and the plugin that installs them.
//!
//! Order each tick, pinned in every world whatever its plugins and their install order (ECS-12e;
//! a system a world lacks is skipped): `gameplay.root_motion` → `gameplay.bot_controllers` (last
//! tick's decisions) → `gameplay.controllers` →
//! `gameplay.warped_moves` → `gameplay.riders` → `gameplay.movement` → `gameplay.warped_starts`
//! → `physics.pose_colliders` → `gameplay.hit_zones` → physics sync, step and sync-out →
//! `gameplay.weapons` → `gameplay.effects` → `gameplay.damage` → `gameplay.interaction` →
//! `gameplay.checkpoints` → `gameplay.respawn` → `gameplay.weapon_loudness` → `gameplay.loudness`
//! → `gameplay.sight_blockers` → `gameplay.bot_eyes` → `ai.perceive` → `ai.squads` → `ai.decide`
//! → `gameplay.camera_shake` →
//! `gameplay.camera` → `gameplay.view` → `gameplay.saves` → `gameplay.anim_params` →
//! `gameplay.anim_lod_pin` → `anim.evaluate` (when the animation plugin is installed).
//! `euc_gameplay_net` puts its systems in this order (its crate doc lists where), and so do
//! vehicles and races ([`crate::order`]): `gameplay.controllers` → `race.hold` →
//! `gameplay.warped_moves`; `gameplay.warped_starts` → `race.hold_vehicles` → `vehicles.lod`;
//! `vehicles.telemetry` → `vehicles.damage` → `gameplay.weapons`; `gameplay.checkpoints` →
//! `race.before_respawn` → `gameplay.respawn` → `race.follow` → `gameplay.weapon_loudness`.

use std::sync::Arc;

use euc_ecs::{Entity, SystemDesc, World};
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, Collider, CollisionEvent, PhysicsWorld, QueryFilter, SceneQuery, SimJobs,
    WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, TRANSFORM_ACCESS,
};

use crate::anim;
use crate::camera::{CameraFrame, CameraMotion, CameraPose, CameraRig, CameraView};
use crate::order;
use crate::present::CameraPresentation;
use crate::seat_camera::SeatFrame;
use crate::{
    eye_of, pawn_capsule, step_movement, ActiveGameMode, AimRig, AimStance, CharacterMovement,
    Checkpoint, CheckpointReached, ControllerInput, ExternalStep, FreeRoam, GameplayError,
    MoveEnvironment, MovementMode, MovementParams, MovementPush, Pawn, PawnEye, PawnInput,
    PawnStep, Persistent, PlayerController, RespawnPoint, RespawnRequest, RespawnRules, Respawned,
    RootMotion, Saves, SetSprintMeter, SprintStamina,
};

pub const CONTROLLERS: &str = "gameplay.controllers";
pub const MOVEMENT: &str = "gameplay.movement";
pub const CHECKPOINTS: &str = "gameplay.checkpoints";
pub const RESPAWN: &str = "gameplay.respawn";
pub const CAMERA: &str = "gameplay.camera";
/// Footsteps and landings as `GameplayLoudness`, after `gameplay.respawn` and before
/// `gameplay.camera` (GAME-42).
pub const LOUDNESS: &str = "gameplay.loudness";
/// Starts the shakes and gives the kicks the game's [`ShakeTriggers`](crate::ShakeTriggers) map last
/// tick's events to.
pub const CAMERA_SHAKE: &str = "gameplay.camera_shake";
/// The active view's choice among `ViewCandidate`s, after `gameplay.camera` (GAME-23). It does
/// nothing without a `ViewArbiter` resource.
pub const VIEW: &str = "gameplay.view";
pub const SAVES: &str = "gameplay.saves";
/// Access name every gameplay system writes, so the parallel executor keeps their order.
pub const GAMEPLAY_ACCESS: &str = "euc_gameplay::Pawns";

const ACCESS: &[&str] = &[PHYSICS_ACCESS, TRANSFORM_ACCESS, GAMEPLAY_ACCESS];
const ANIM_HOOK_ACCESS: &[&str] = &[
    PHYSICS_ACCESS,
    TRANSFORM_ACCESS,
    GAMEPLAY_ACCESS,
    euc_animation::ANIM_ACCESS,
];

/// Installs gameplay components and systems. Install it after `euc_physics::PhysicsPlugin`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GameplayPlugin {
    pub respawn: RespawnRules,
}

impl GameplayPlugin {
    pub fn install(&self, world: &mut World) -> Result<(), GameplayError> {
        if world.resource::<PhysicsWorld>().is_none() {
            return Err(GameplayError::PhysicsMissing);
        }
        world.insert_resource(self.respawn);
        if world.resource::<ActiveGameMode>().is_none() {
            world.insert_resource(ActiveGameMode::new(FreeRoam));
        }
        world.register_reflected::<CharacterMovement>("euc_gameplay::CharacterMovement");
        world.register_reflected::<MovementParams>("euc_gameplay::MovementParams");
        world.register_reflected::<crate::MovementVolume>("euc_gameplay::MovementVolume");
        world.register_reflected::<MovementPush>("euc_gameplay::MovementPush");
        world.register_reflected::<crate::Breath>("euc_gameplay::Breath");
        world.register_reflected::<PlayerController>("euc_gameplay::PlayerController");
        world.register_reflected::<ControllerInput>("euc_gameplay::ControllerInput");
        world.register_reflected::<Pawn>("euc_gameplay::Pawn");
        world.register_reflected::<PawnInput>("euc_gameplay::PawnInput");
        world.register_reflected::<RootMotion>("euc_gameplay::RootMotion");
        world.register_reflected::<crate::TraversalMontages>("euc_gameplay::TraversalMontages");
        world.register_reflected::<crate::WarpedMove>("euc_gameplay::WarpedMove");
        world.register_reflected::<crate::Mountable>("euc_gameplay::Mountable");
        world.register_reflected::<crate::Riding>("euc_gameplay::Riding");
        world.register_reflected::<Checkpoint>("euc_gameplay::Checkpoint");
        world.register_reflected::<RespawnPoint>("euc_gameplay::RespawnPoint");
        // Presentation state (ECS-24): a rig's lag and its view move with frame times under
        // `Frame` presentation, so they stay in snapshots and out of state hashes.
        world.register_reflected_cosmetic::<CameraRig>("euc_gameplay::CameraRig");
        world.register_reflected_cosmetic::<CameraView>("euc_gameplay::CameraView");
        world.register_reflected::<crate::camera::ViewCandidate>("euc_gameplay::ViewCandidate");
        world.register_reflected::<AimRig>("euc_gameplay::AimRig");
        world.register_reflected::<PawnEye>("euc_gameplay::PawnEye");
        world.register_reflected::<AimStance>("euc_gameplay::AimStance");
        world.register_reflected::<Persistent>("euc_gameplay::Persistent");
        // `ExternalStep` is not registered for snapshots: a networked world saved and loaded
        // offline must not leave its pawns waiting for a step that never comes.
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: ACCESS,
        };
        let hook = |name| SystemDesc {
            name,
            reads: &[],
            writes: ANIM_HOOK_ACCESS,
        };
        // Added first so it runs ahead of everything else that waits on movement.
        world.add_system_before(MOVEMENT, hook(anim::ROOT_MOTION), anim::root_motion);
        world.add_system_before(MOVEMENT, desc(CONTROLLERS), controllers);
        world.add_system_before(POSE_COLLIDERS, desc(MOVEMENT), movement);
        // Warped moves (ANIM-24): follow root motion before the step, start after it.
        world.add_system_between(
            anim::ROOT_MOTION,
            MOVEMENT,
            hook(crate::WARPED_MOVES),
            crate::warped::warped_moves,
        );
        world.add_system_between(
            MOVEMENT,
            POSE_COLLIDERS,
            hook(crate::WARPED_STARTS),
            crate::warped::warped_starts,
        );
        // Riders (ANIM-25): input to the mount after the controllers, before the step.
        world.add_system_between(
            CONTROLLERS,
            MOVEMENT,
            hook(crate::RIDERS),
            crate::riding::riders,
        );
        #[cfg(feature = "vehicles")]
        {
            world
                .register_reflected::<crate::vehicle_seats::AtTheWheel>("euc_gameplay::AtTheWheel");
            let mut seats = crate::vehicle_seats::VehicleSeats::default();
            world.add_system_between(
                crate::RIDERS,
                MOVEMENT,
                hook(crate::VEHICLE_SEATS),
                move |world: &mut World| seats.run(world),
            );
        }
        world.add_system_before(RESPAWN, desc(CHECKPOINTS), checkpoints);
        // Breath (GAME-69) follows the movement and the respawns it reads.
        world.add_system_before(CAMERA, desc(RESPAWN), |world: &mut World| {
            respawn(world);
            crate::breath::breath(world);
        });
        world.add_system_between(RESPAWN, CAMERA, desc(LOUDNESS), crate::loudness::loudness);
        // After everything that moves this tick and before behaviour perceives (GAME-32), unless
        // `BotsPlugin` added it first.
        if !world
            .system_names()
            .any(|n| n == crate::sight::SIGHT_BLOCKERS)
        {
            world.add_system_between(
                LOUDNESS,
                CAMERA,
                desc(crate::sight::SIGHT_BLOCKERS),
                crate::sight::sight_blockers,
            );
        }
        // It writes the animation LOD viewer too, in a world that opts in (ANIM-18).
        let mut viewer = crate::anim_lod::ViewerWriter::default();
        world.add_system_before(SAVES, hook(CAMERA), move |world: &mut World| {
            camera(world, &mut viewer)
        });
        world.add_system_before(CAMERA, desc(CAMERA_SHAKE), crate::shake::start_shakes);
        // The active view chooses after the rigs move (GAME-23).
        let mut arbitration = crate::camera::ViewArbitration::new();
        world.add_system_between(CAMERA, SAVES, desc(VIEW), move |world: &mut World| {
            view(world, &mut arbitration)
        });
        world.add_system_with(desc(SAVES), saves);
        // After the tick's movement and physics, so the tick's graph reads the tick's movement
        // (ANIM-21); `anim.evaluate` is anchored after `physics.sync_out` too.
        world.add_system_between(
            euc_physics::SYNC_OUT,
            euc_animation::EVALUATE,
            hook(anim::ANIM_PARAMS),
            anim::anim_params,
        );
        // Every offline world gets a LOD viewer from its camera (ANIM-22); a game removes the
        // `CameraLodViewer` to have none, and `euc_gameplay_net` removes it on a server. A
        // world `euc_gameplay_net` already marked networked gets none from here (GAME-56), so
        // a server that installed it first never has one; a client's is that crate's. The
        // characters the simulation reads from their animation are pinned at Full immediately
        // before `anim.evaluate`, after every engine system that can start root motion or a
        // montage (the warped moves and riders run before the step), so no tick evaluates one
        // of them below Full. On a networked world that system stands down, whichever plugin
        // was installed first: it checks `NetworkedAnimLod` every tick.
        if world.resource::<crate::NetworkedAnimLod>().is_none()
            && world.resource::<crate::CameraLodViewer>().is_none()
        {
            world.insert_resource(crate::CameraLodViewer::new());
        }
        let mut pins = crate::anim_lod::OfflinePins::default();
        world.add_system_between(
            anim::ANIM_PARAMS,
            euc_animation::EVALUATE,
            hook(crate::anim_lod::ANIM_LOD_PIN),
            move |world: &mut World| pins.run(world),
        );
        // One order for every world, whatever else it installs and in whatever order
        // (ECS-12e): a Deterministic world refuses systems that write the same data with
        // nothing between them. The order is the module doc's; names a world lacks are skipped.
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                anim::ROOT_MOTION,
                crate::BOT_CONTROLLERS,
                CONTROLLERS,
                order::RACE_HOLD,
                crate::WARPED_MOVES,
                crate::RIDERS,
                #[cfg(feature = "vehicles")]
                crate::VEHICLE_SEATS,
                MOVEMENT,
                crate::WARPED_STARTS,
                order::RACE_HOLD_VEHICLES,
                #[cfg(feature = "vehicles")]
                euc_vehicles::LOD,
                #[cfg(feature = "vehicles")]
                euc_vehicles::CHASSIS,
                #[cfg(feature = "vehicles")]
                euc_vehicles::FOLLOW,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_physics::SYNC_OUT,
                #[cfg(feature = "vehicles")]
                euc_vehicles::TELEMETRY,
                #[cfg(feature = "vehicles")]
                euc_vehicles::DAMAGE,
                order::WEAPONS,
                crate::EFFECTS,
                crate::DAMAGE,
                crate::INTERACTION,
                CHECKPOINTS,
                order::RACE_BEFORE_RESPAWN,
                RESPAWN,
                order::RACE_FOLLOW,
                order::WEAPON_LOUDNESS,
                LOUDNESS,
                crate::sight::SIGHT_BLOCKERS,
                crate::BOT_EYES,
                euc_behavior::PERCEIVE,
                CAMERA_SHAKE,
                CAMERA,
                VIEW,
                SAVES,
                anim::ANIM_PARAMS,
            ],
        );
        Ok(())
    }
}

fn sorted(mut ids: Vec<Entity>) -> Vec<Entity> {
    ids.sort_by_key(|e| e.to_bits());
    ids
}

fn tick_dt(world: &World) -> f32 {
    world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt())
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn controllers(world: &mut World) {
    let dt = tick_dt(world);
    let mut fed = Vec::new();
    for c in sorted(world.entities_with::<PlayerController>()) {
        let Some(pawn) = world.get::<PlayerController>(c).and_then(|pc| pc.pawn) else {
            continue;
        };
        if world.get::<Pawn>(pawn).is_none() {
            continue;
        }
        // A pawn stepped elsewhere reads its input there.
        if world.get::<ExternalStep>(pawn).is_some() {
            continue;
        }
        let intent = world
            .get::<ControllerInput>(c)
            .map(|i| i.0)
            .unwrap_or_default();
        let _ = world.insert(pawn, PawnInput(intent));
        // The replicated aim stance follows the aim action, before movement, weapons and the
        // camera read it.
        if let Some(rig) = world.get::<AimRig>(pawn).copied() {
            let mut stance = world.get::<AimStance>(pawn).copied().unwrap_or_default();
            stance.advance(&rig, intent.actions.aim, dt);
            let _ = world.insert(pawn, stance);
        }
        fed.push(pawn.to_bits());
    }
    for pawn in sorted(world.entities_with::<Pawn>()) {
        if !fed.contains(&pawn.to_bits())
            && world.get::<ExternalStep>(pawn).is_none()
            && world.get::<PawnInput>(pawn).is_some()
        {
            let _ = world.insert(pawn, PawnInput::default());
        }
    }
}

struct Job {
    entity: Entity,
    movement: CharacterMovement,
    params: MovementParams,
    feet: WorldPos,
    input: PawnInput,
    root: Vec3,
    push: MovementPush,
    body: Option<BodyHandle>,
    sprint: Option<SprintStamina>,
}

struct Done {
    entity: Entity,
    movement: CharacterMovement,
    sprint: Option<SprintStamina>,
    feet: WorldPos,
    crouch_changed: bool,
    params: MovementParams,
}

fn run_job(query: &SceneQuery, env: &MoveEnvironment, dt: f32, job: Job) -> Done {
    let step = PawnStep {
        query,
        params: &job.params,
        filter: job.params.pawn_filter(job.body),
        dt,
        env,
        push: job.push,
    };
    let mut movement = job.movement;
    let was = movement.crouched;
    let mut sprint = job.sprint;
    let intent = match &mut sprint {
        Some(stamina) => stamina.gate(&movement, &job.input.0, dt),
        None => job.input.0,
    };
    let feet = step_movement(&step, &mut movement, job.feet, &intent, job.root);
    Done {
        entity: job.entity,
        sprint,
        crouch_changed: was != movement.crouched,
        movement,
        feet,
        params: job.params,
    }
}

/// Whether `gameplay.movement` steps `entity` this tick: a character with its movement and a
/// transform that nothing else steps (no [`ExternalStep`]). `gameplay.anim_lod_pin` pins the
/// same pawns (ANIM-22).
pub(crate) fn stepped_by_movement(world: &World, entity: Entity) -> bool {
    world.get::<CharacterMovement>(entity).is_some()
        && world.get::<WorldTransform>(entity).is_some()
        && world.get::<ExternalStep>(entity).is_none()
}

/// Puts each [`SetSprintMeter`] on a pawn this system steps into its [`SprintStamina`], and
/// removes the request (GAME-55). A pawn without `SprintStamina` drops it. A pawn something else
/// steps keeps it for that stepper.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn set_sprint_meters(world: &mut World) {
    for entity in sorted(world.entities_with::<SetSprintMeter>()) {
        if !stepped_by_movement(world, entity) {
            continue;
        }
        let Some(SetSprintMeter(meter)) = world.get::<SetSprintMeter>(entity).copied() else {
            continue;
        };
        let _ = world.remove::<SetSprintMeter>(entity);
        if let Some(mut sprint) = world.get::<SprintStamina>(entity).copied() {
            sprint.meter = meter;
            let _ = world.insert(entity, sprint);
        }
    }
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn movement(world: &mut World) {
    if world.resource::<PhysicsWorld>().is_none() {
        return;
    }
    set_sprint_meters(world);
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return;
    };
    let query = physics.query();
    let dt = physics.desc().tick_dt();
    let env = MoveEnvironment::gather(world);
    let jobs: Vec<Job> = sorted(world.entities_with::<CharacterMovement>())
        .into_iter()
        .filter(|&entity| stepped_by_movement(world, entity))
        .filter_map(|entity| {
            Some(Job {
                entity,
                movement: world.get::<CharacterMovement>(entity)?.clone(),
                params: world
                    .get::<MovementParams>(entity)
                    .cloned()
                    .unwrap_or_default(),
                feet: world.get::<WorldTransform>(entity)?.position,
                input: world.get::<PawnInput>(entity).copied().unwrap_or_default(),
                root: world
                    .get::<RootMotion>(entity)
                    .map_or(Vec3::ZERO, |r| r.displacement),
                push: world
                    .get::<MovementPush>(entity)
                    .copied()
                    .unwrap_or_default(),
                body: physics.body_of(entity),
                sprint: world.get::<SprintStamina>(entity).copied(),
            })
        })
        .collect();
    let pool = world
        .resource::<SimJobs>()
        .map(|j| Arc::clone(&j.0))
        .unwrap_or_else(|| Arc::new(JobSystem::new(0)));
    let done = pool.for_each_chunk(jobs, 4, true, move |chunk| {
        chunk
            .into_iter()
            .map(|job| run_job(&query, &env, dt, job))
            .collect()
    });
    for mut d in done {
        let yaw = world.get::<RootMotion>(d.entity).map_or(0.0, |r| r.yaw);
        if yaw != 0.0 && d.movement.mode != MovementMode::Mantling {
            d.movement.facing_yaw = crate::movement::wrap_angle(d.movement.facing_yaw + yaw);
        }
        let rotation = Quat::from_axis_angle(Vec3::UP, d.movement.facing_yaw);
        let contacts = d.params.contacts();
        let meets_otherwise = world
            .get::<Collider>(d.entity)
            .is_some_and(|c| c.character && c.contacts != contacts);
        if d.crouch_changed || meets_otherwise {
            let _ = world.insert(d.entity, pawn_capsule(&d.params, d.movement.crouched));
        }
        let _ = world.insert(
            d.entity,
            WorldTransform {
                position: d.feet,
                rotation,
            },
        );
        let _ = world.insert(d.entity, d.movement);
        if let Some(sprint) = d.sprint {
            let _ = world.insert(d.entity, sprint);
        }
        if let Some(r) = world.get_mut::<RootMotion>(d.entity) {
            *r = RootMotion::default();
        }
        if let Some(push) = world.get_mut::<MovementPush>(d.entity) {
            push.impulse = Vec3::ZERO;
        }
    }
}

fn checkpoints(world: &mut World) {
    for event in world.read_events::<CollisionEvent>() {
        let CollisionEvent::TriggerEnter { sensor, other } = event else {
            continue;
        };
        let Some(cp) = world.get::<Checkpoint>(sensor).copied() else {
            continue;
        };
        let Some(point) = world.get_mut::<RespawnPoint>(other) else {
            continue;
        };
        if point.checkpoint == Some(cp.id) {
            continue;
        }
        *point = RespawnPoint {
            position: cp.respawn,
            yaw: cp.respawn_yaw,
            checkpoint: Some(cp.id),
        };
        world.send_event(CheckpointReached {
            pawn: other,
            checkpoint: cp.id,
        });
    }
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn respawn(world: &mut World) {
    let rules = world
        .resource::<RespawnRules>()
        .copied()
        .unwrap_or_default();
    for pawn in sorted(world.entities_with::<RespawnPoint>()) {
        let Some(t) = world.get::<WorldTransform>(pawn) else {
            continue;
        };
        let requested = world.get::<RespawnRequest>(pawn).is_some();
        let fell = t.position.0.y < rules.kill_height;
        if !requested && !fell {
            continue;
        }
        if requested {
            let _ = world.remove::<RespawnRequest>(pawn);
        }
        let allowed = world
            .resource::<ActiveGameMode>()
            .is_none_or(|gm| gm.mode.allow_respawn(pawn));
        if !allowed {
            continue;
        }
        let Some(point) = world.get::<RespawnPoint>(pawn).copied() else {
            continue;
        };
        crate::place::put_pawn(world, pawn, point.position, point.yaw);
        world.send_event(Respawned {
            pawn,
            checkpoint: point.checkpoint,
            fell,
        });
    }
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn camera(world: &mut World, viewer: &mut crate::anim_lod::ViewerWriter) {
    // With per-frame presentation the game runs the rigs in `present_cameras` instead.
    if world
        .resource::<CameraPresentation>()
        .copied()
        .unwrap_or_default()
        == CameraPresentation::Frame
    {
        // Nothing moves the rigs here; count the tick, so a client that set `Frame` and never
        // presents hears about it once (GAME-29).
        let rate = (1.0 / tick_dt(world)).round().clamp(1.0, 100_000.0) as u32;
        crate::frame_plugin::count_tick_without_present(world, rate);
        return;
    }
    let dt = tick_dt(world);
    crate::shake::advance_clock(world, dt);
    for e in sorted(world.entities_with::<CameraRig>()) {
        frame_rig(world, e, None, dt);
    }
    viewer.write(world);
}

/// The tick's view choice; on the tick presentation also the view itself. Under frame
/// presentation `present_cameras` resolves the view after it moves the rigs.
fn view(world: &mut World, arbitration: &mut crate::camera::ViewArbitration) {
    if world.resource::<crate::camera::ViewArbiter>().is_none() {
        return;
    }
    let dt = tick_dt(world);
    arbitration.run(world, f64::from(dt));
    if !crate::present::presents_frames(world) {
        crate::camera::resolve_views(world);
    }
}

/// Moves the rig on `e` by `dt` seconds and writes its [`CameraView`]. `look` replaces the
/// followed pawn's tick view (yaw, pitch) when given. Reads the pawn's state, framed at its
/// drawn pose; writes only the rig, the view and the rig's last target, all cosmetic. The rig's
/// shakes are drawn at the [`CameraClock`](crate::CameraClock)'s time.
///
/// Between ticks (a [`TickAlpha`](euc_physics::TickAlpha) below 1) the follow target's crouch
/// drop, aim blend and shoulder side are blended from the values recorded as the tick began
/// ([`record_presentation`](crate::record_presentation)), and its position is the drawn one, so
/// the camera and the mesh share one blend (GAME-28). At alpha 1, or with no `TickAlpha`, the
/// pose is the tick's, exactly as before.
pub(crate) fn frame_rig(world: &mut World, e: Entity, look: Option<(f32, f32)>, dt: f32) {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return;
    };
    let query = physics.query();
    let Some(rig) = world.get::<CameraRig>(e) else {
        return;
    };
    let Some(mut follow) = follow_pose(world, &query, rig, e, look) else {
        return;
    };
    // Past the last early return, the rig is taken out of the world rather than cloned, so a
    // frame with running shakes copies no list (GAME-54); the empty rig left behind holds no
    // allocation. Nothing below reads this entity's `CameraRig` until it is put back.
    let Some(slot) = world.get_mut::<CameraRig>(e) else {
        return;
    };
    let mut rig = std::mem::take(slot);
    if follow.cut {
        rig.started = false;
    }
    // A new target or a snapped one is a discontinuity of the view (GAME-23). It may insert
    // `RigFollowed`, which moves the entity to another archetype, so the rig goes back through
    // a fresh `get_mut`.
    // A cut the target's drawn discontinuity count shows (a remote pawn's teleport, NETC-26)
    // snaps the rig as a cut does.
    let cuts = rig.cuts;
    crate::camera::note_followed(world, e, &mut rig, follow.target);
    if rig.cuts != cuts {
        rig.started = false;
    }
    let own_distance = rig.params.follow_distance;
    rig.params.follow_distance = crate::seat_camera::ease(world, e, &mut rig, &mut follow, dt);
    let scale = crate::shake::scale(world);
    let frame = CameraFrame {
        dt,
        shake: rig.shake_at(crate::shake::clock(world), scale),
        motion: Some(follow.motion),
        aspect: world.resource::<crate::ViewAspect>().map(|a| a.0),
        motion_scale: scale,
    };
    let view = rig.update_frame(&query, &follow.filter, &follow.pose, &frame);
    rig.params.follow_distance = own_distance;
    if let Some(slot) = world.get_mut::<CameraRig>(e) {
        *slot = rig;
    }
    let _ = world.insert(e, view);
    if follow.interpolating {
        crate::present::remember_target(world, e, follow.target);
    }
}

/// What a rig frames this frame.
pub(crate) struct FollowPose {
    pub target: Entity,
    pub pose: CameraPose,
    /// The seat it frames, for a pawn that sits in a vehicle (GAME-15).
    pub seat: Option<SeatFrame>,
    /// The pose of the pawn itself, whatever it sits on.
    pub standing: CameraPose,
    /// How the target moves, its feet where it is drawn (GAME-70).
    pub motion: CameraMotion,
    pub filter: QueryFilter,
    /// The target teleported this tick or is not the one the rig framed last: the rig cuts.
    pub cut: bool,
    /// The world draws between ticks (it has a `TickAlpha`).
    pub interpolating: bool,
}

/// The pose the rig on `e` frames: its target's shoulder and eye at the drawn position, the
/// look, and the aim fraction. Reads only.
pub(crate) fn follow_pose(
    world: &World,
    query: &SceneQuery,
    rig: &CameraRig,
    e: Entity,
    look: Option<(f32, f32)>,
) -> Option<FollowPose> {
    let target = rig
        .target
        .or_else(|| world.get::<PlayerController>(e).and_then(|c| c.pawn))
        .unwrap_or(e);
    let t = world.get::<WorldTransform>(target)?;
    let intent = world
        .get::<PawnInput>(target)
        .map(|i| i.0)
        .unwrap_or_default();
    let (yaw, pitch) = look.unwrap_or((intent.look_yaw, intent.look_pitch));
    let crouched = world
        .get::<CharacterMovement>(target)
        .is_some_and(|m| m.crouched);
    let mut filter = QueryFilter::default();
    if let Some(body) = world
        .resource::<PhysicsWorld>()
        .and_then(|p| p.body_of(target))
    {
        filter = filter.exclude_body(body);
    }
    // The camera frames the authoritative shoulder point; a pawn without an aim rig gets
    // the default one, which never aims in.
    let aim_rig = world.get::<AimRig>(target).copied().unwrap_or_default();
    let stance = world.get::<AimStance>(target).copied().unwrap_or_default();
    // Between ticks: only with a `TickAlpha` in the world, which a tick sets to 1.
    let alpha = world.resource::<euc_physics::TickAlpha>().map(|a| a.0);
    let interpolating = alpha.is_some();
    let last = crate::present::last_target(world, e);
    let cut = interpolating
        && (world
            .get::<euc_physics::PreviousTransform>(target)
            .is_some_and(|p| p.teleport)
            || last.is_some_and(|(last, _)| last != target));
    // After a change of target the rig frames the tick's values until the next record: the
    // new target's record may be from the last time a rig followed it. The lag is reset on
    // the frame of the change only (`cut`).
    let stale = last.is_some_and(|(last, changed)| last == target && changed);
    let previous = match alpha {
        Some(alpha) if alpha < 1.0 && !cut && !stale => world
            .get::<crate::present::PreviousAimPose>(target)
            .map(|previous| (*previous, alpha.max(0.0))),
        _ => None,
    };
    // The camera frames the pawn where it is drawn (NETC-15, REND-17): netcode's smoothing
    // offset and the blend between ticks move the shoulder and eye with the drawn pawn. Shots
    // still leave from the simulated eye (`eye_of`).
    let drawn = euc_physics::drawn_transform(world, target)
        .map_or(Vec3::ZERO, |drawn| drawn.position.relative_to(t.position));
    // One drawn on something, a vehicle on a client, may be far from where it is simulated: its
    // shoulder has room, or not, where it is drawn.
    let (feet, drawn_shoulder) = if world.get::<euc_physics::DrawnOn>(target).is_some() {
        (t.position.offset(drawn), Vec3::ZERO)
    } else {
        (t.position, drawn)
    };
    let (pose, eye, aim) = match previous {
        // The tick's own values: today's path.
        None => {
            let pose = crate::aim::shoulder_of(
                world,
                target,
                (query, &filter),
                (&aim_rig, &stance),
                feet,
                yaw,
                crouched,
            );
            // A pawn looks from its one eye, the one its shots leave; anything else from the
            // rig's.
            let eye = if world.get::<Pawn>(target).is_some() {
                eye_of(world, target)
            } else {
                None
            };
            let eye = eye.unwrap_or_else(|| {
                let drop = if crouched { aim_rig.crouch_drop } else { 0.0 };
                t.position.offset(Vec3::UP * (rig.params.eye_height - drop))
            });
            (pose, eye, stance.aim_t())
        }
        // Between the tick that began with `previous` and this one.
        Some((previous, alpha)) => {
            let now = crate::present::PreviousAimPose::of(&aim_rig, &stance, crouched);
            let blend = |a: f32, b: f32| a + (b - a) * alpha;
            let drop = blend(previous.drop_m, now.drop_m);
            let between = AimStance {
                aim_blend: blend(previous.aim_blend, now.aim_blend),
                side: blend(previous.side, now.side),
                ..stance
            };
            let pose = crate::aim::shoulder_pose_dropped(
                (query, &filter, crate::aim::past_the_mount(world, target)),
                &aim_rig,
                &between,
                feet,
                yaw,
                drop,
            );
            let height = if world.get::<Pawn>(target).is_some() {
                world
                    .get::<PawnEye>(target)
                    .copied()
                    .unwrap_or_default()
                    .eye_height_m
            } else {
                rig.params.eye_height
            };
            let eye = t.position.offset(Vec3::UP * (height - drop));
            (pose, eye, between.aim_t())
        }
    };
    // A pawn's own motion; anything else followed (a vehicle) has its body's speed and no feet.
    let (velocity, grounded) = match world.get::<CharacterMovement>(target) {
        Some(movement) => (movement.velocity, movement.grounded),
        None => {
            let physics = world.resource::<PhysicsWorld>();
            let velocity = physics.and_then(|p| p.body_velocity(p.body_of(target)?));
            (velocity.map_or(Vec3::ZERO, |(linear, _)| linear), false)
        }
    };
    let standing = CameraPose {
        shoulder: pose.shoulder.offset(drawn_shoulder),
        eye: eye.offset(drawn),
        yaw,
        pitch,
        aim: if aim_rig.aim.is_some() { aim } else { 0.0 },
    };
    let mut follow = FollowPose {
        target,
        motion: CameraMotion {
            feet_y: t.position.0.y + f64::from(drawn.y),
            velocity,
            grounded,
        },
        pose: standing,
        seat: None,
        standing,
        filter,
        cut,
        interpolating,
    };
    if let Some(seat) = crate::seat_camera::seat_frame(world, target) {
        (follow.pose.shoulder, follow.pose.eye) = (seat.pivot, seat.eye);
        follow.motion = CameraMotion {
            feet_y: seat.pivot.0.y,
            velocity: seat.velocity,
            grounded: false,
        };
        follow.cut |= interpolating && seat.teleported;
        // Its own vehicle never stands in the camera's way.
        let physics = world.resource::<PhysicsWorld>();
        if let Some(body) = physics.and_then(|p| p.body_of(seat.mount)) {
            follow.filter = follow.filter.exclude_body(body);
        }
        follow.seat = Some(seat);
    }
    Some(follow)
}

fn saves(world: &mut World) {
    let dt = tick_dt(world);
    let reached = !world.read_events::<CheckpointReached>().is_empty();
    Saves::run(world, dt, reached);
}
