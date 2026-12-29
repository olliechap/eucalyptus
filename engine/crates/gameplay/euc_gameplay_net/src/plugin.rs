//! One registration for both sides (GAME-13).

use std::sync::Arc;

use euc_ecs::{Entity, SystemDesc, With, World};
use euc_gameplay::order;
use euc_gameplay::{
    intent_from_frame, pawn_capsule, step_movement, AimRig, AimStance, CharacterMovement,
    ExternalStep, IntentBindings, MoveEnvironment, MoveIntent, MovementParams, MovementPush,
    PawnEye, PawnInput, PawnStep, SetSprintMeter, SprintStamina, GAMEPLAY_ACCESS, MOVEMENT,
};
use euc_input::InputFrameAssembler;
use euc_math::Vec3;
use euc_netcode::{HostOwned, Predicted, Prediction, PredictionContext};
use euc_physics::{
    Collider, PhysicsWorld, PreviousTransform, QueryFilter, Ray, RigidBody, TickAlpha,
    WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, SYNC_OUT, TRANSFORM_ACCESS,
};
use euc_replication::{NetClass, NetReplicate, Owner, RegistryError, ReplicationRegistryBuilder};

use crate::mirror::{
    load_movement, NetAimStance, NetMovementParams, NetPawn, NetPawnMotion, NetPawnRig, NetSprint,
    NetSprintParams,
};
use crate::weapon::{NetLoadout, NetWeapon, NetWeaponBinding, NetWeaponSeed};

/// Which side a world is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetSide {
    Server,
    Client,
}

/// The prediction system that steps networked pawns.
pub const PAWN_STEP: &str = "gameplay_net.pawn";
/// The server's world system, before `gameplay.movement`, that hands each pawn to prediction
/// while it has an owner and back to `gameplay.movement` while it has none.
pub const HAND_OVER: &str = "gameplay_net.hand_over";
/// The server's world system, after `gameplay.movement`, that publishes each pawn's eye and aim
/// rig, and the mirrors of a pawn `gameplay.movement` steps (one with no owner).
pub const PUBLISH_RIGS: &str = "gameplay_net.publish_rigs";
/// The client's world system that gives replicated pawns their gameplay components and moves the
/// ones it does not predict to their newest server state.
pub const FOLLOW_PAWNS: &str = "gameplay_net.follow_pawns";
/// Removes every `SetSprintMeter` on a client, unread, before `gameplay.movement` (GAME-55).
pub const DROP_SPRINT_REQUESTS: &str = "gameplay_net.drop_sprint_requests";
/// The prediction system that steps networked weapons, after the pawns (GAME-38).
pub const WEAPON_STEP: &str = "gameplay_net.weapons";

/// The networked projectile step, after the physics step on both sides (GAME-39).
pub const PROJECTILE_STEP: &str = "gameplay_net.projectiles";

/// Both sides' world system, before `gameplay.root_motion`, that turns root motion off on
/// networked pawns (ANIM-08 R2, R8).
pub const NO_ROOT_MOTION: &str = "gameplay_net.no_root_motion";

/// How a pawn reads its owner's `InputFrame`: the game's frame layout and intent bindings, and
/// the button actions that select weapon slots 0, 1, ... (held selects; at most 7), the same on
/// the server and every client.
#[derive(Clone, Debug)]
pub struct NetIntent {
    pub layout: InputFrameAssembler,
    pub bindings: IntentBindings,
    pub slots: Vec<euc_input::ActionId>,
}

impl NetIntent {
    /// The frame buttons whose press is a shot: the fire and melee actions, as a mask for
    /// `NetcodeConfig::view_press_buttons` (NETC-18). A press of one takes the frame's view time
    /// from the render tick on screen when the game stamped it (`euc_netcode::PressViews`).
    pub fn press_buttons(&self) -> u64 {
        [self.bindings.fire, self.bindings.melee]
            .into_iter()
            .filter_map(|a| self.layout.button_of(a))
            .filter(|&b| b < 64)
            .fold(0, |m, b| m | (1u64 << b))
    }

    /// `(slot, frame button)` for each slot action the layout has.
    fn slot_buttons(&self) -> Vec<(u8, u8)> {
        self.slots
            .iter()
            .take(usize::from(crate::weapon::MAX_WEAPON_SLOT) + 1)
            .enumerate()
            .filter_map(|(i, id)| Some((i as u8, self.layout.button_of(*id)?)))
            .collect()
    }
}

impl euc_ecs::Resource for NetIntent {}

/// The movement params a client gives a replicated pawn (they are data, not replicated): the
/// same asset the server's pawns use.
#[derive(Clone, Debug, Default)]
pub struct NetPawnParams(pub MovementParams);

impl euc_ecs::Resource for NetPawnParams {}

/// Gameplay's networked declarations. [`GameplayNetPlugin::register_replication`] and
/// [`GameplayNetPlugin::register`] are called the same way on the server and every client, so
/// both run the same systems in the same order; [`GameplayNetPlugin::install`] adds the side's
/// world systems.
#[derive(Clone, Debug)]
pub struct GameplayNetPlugin {
    pub side: NetSide,
    pub intent: NetIntent,
    pub params: MovementParams,
}

impl GameplayNetPlugin {
    pub fn new(side: NetSide, intent: NetIntent, params: MovementParams) -> Self {
        Self {
            side,
            intent,
            params,
        }
    }

    /// Registers the mirrors with replication.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        builder.register::<NetPawn>()?;
        builder.register::<NetPawnMotion>()?;
        builder.register::<NetAimStance>()?;
        builder.register::<NetPawnRig>()?;
        builder.register::<NetMovementParams>()?;
        builder.register::<NetSprintParams>()?;
        builder.register::<NetSprint>()?;
        builder.register::<NetWeaponBinding>()?;
        builder.register::<NetWeaponSeed>()?;
        builder.register::<NetWeapon>()?;
        builder.register::<NetLoadout>()?;
        builder.register::<crate::NetProjectile>()?;
        builder.register::<crate::NetProjectileSpec>()?;
        builder.register::<euc_netcode::SpawnKey>()?;
        builder.register::<euc_netcode::NetTeleport>()?;
        builder.register::<crate::NetSightBlocker>()?;
        builder.register::<crate::NetCarried>()?;
        Ok(())
    }

    /// Checks that a client's prediction history fits the weapon fire history its keys are decided
    /// from: `config.ring_ticks()` at most [`FIRED_HISTORY_TICKS`](crate::FIRED_HISTORY_TICKS).
    /// Call it with the client's `NetcodeConfig::prediction` before connecting.
    pub fn check_prediction(config: &euc_netcode::PredictionConfig) -> Result<(), String> {
        let ring = config.ring_ticks() as u64;
        if ring > crate::weapon::FIRED_HISTORY_TICKS {
            return Err(format!(
                "the prediction history is {ring} ticks ({} ms at {} Hz), past the {} ticks of \
                 weapon fire history prediction keys are decided from",
                config.max_rewind_ms,
                config.tick_hz,
                crate::weapon::FIRED_HISTORY_TICKS
            ));
        }
        Ok(())
    }

    /// Registers the predicted mirrors, the pawn step and the weapon step with `prediction`,
    /// which the server's `NetcodeServerPlugin` and the client's `NetcodeClientPlugin` each take.
    pub fn register(&self, prediction: &mut Prediction) {
        prediction.interpolate::<NetPawn>();
        prediction.register::<NetPawnMotion>();
        prediction.register::<NetAimStance>();
        prediction.register::<NetMovementParams>();
        prediction.register::<NetSprintParams>();
        prediction.register::<NetSprint>();
        prediction.register::<NetLoadout>();
        prediction.register::<NetWeapon>();
        prediction.interpolate::<crate::NetProjectile>();
        // A projectile's flight and its step marker are local: a client that adopts the server's
        // projectile in its prediction's place (NETC-16) moves them over.
        prediction.carry::<euc_gameplay_weapons::ProjectileShot>();
        prediction.carry::<ExternalStep>();
        // A pawn's collider is hit-relevant: it is drawn at the shooter's one view time, never a
        // delay multiple behind. A remote projectile is drawn on to its impact at render time,
        // and its impact cue comes from netcode's `RenderDespawn` (NETC-46). Neither type has
        // options set, so neither call can be refused.
        if let Err(e) = prediction.hit_relevant::<NetPawn>() {
            tracing::warn!("gameplay_net: {e}");
        }
        if let Err(e) = prediction.linger::<crate::NetProjectile>() {
            tracing::warn!("gameplay_net: {e}");
        }
        let intent = Arc::new(self.intent.clone());
        let params = self.params.clone();
        let server = self.side == NetSide::Server;
        prediction.add_system(PAWN_STEP, move |world, cx| {
            step_pawns(world, cx, &intent, &params, server);
        });
        // The pawn step moves the client's pawn against the others where they are at the
        // predicted tick, not where its newest state left them (NETC-42). Weapons are never led.
        prediction.lead_proxies_for(PAWN_STEP);
        prediction.lead_stops_at(crate::vehicle::own_body);
        let slots = self.intent.slot_buttons();
        prediction.add_system(WEAPON_STEP, move |world, cx| {
            crate::weapon::step_weapons(world, cx, &slots, server);
        });
        prediction.add_after_physics(PROJECTILE_STEP, move |world, cx| {
            crate::projectile::step_projectiles(world, cx, server);
            // Projectiles are the cover rule's last user this tick: its views go with the tick.
            if server {
                crate::cover::end_tick(world);
            }
        });
    }

    /// Adds this side's resources and world systems: on the server, handing pawns between
    /// prediction and `gameplay.movement` by ownership, publishing their rigs and unowned
    /// pawns' mirrors, filling netcode's validation limits from the weapon library and each pawn's
    /// params (GAME-14), and feeding replication's interest management (`NetOrigin`, and each
    /// owner's view and team in `NetViews`, GAME-41); on a client, giving replicated pawns their
    /// gameplay components, following the ones it does not predict, keeping `euc_gameplay`'s
    /// animation LOD viewer and pinning predicted characters at Full (ANIM-18). On both sides
    /// `euc_gameplay`'s offline LOD pins stand down, and a server has no viewer (ANIM-22). Install it after
    /// `euc_physics::PhysicsPlugin` and `euc_gameplay::GameplayPlugin`.
    pub fn install(&self, world: &mut World) {
        world.insert_resource(self.intent.clone());
        world.insert_resource(NetPawnParams(self.params.clone()));
        // `euc_gameplay`'s offline LOD pins stand down on both sides (ANIM-22): a server has no
        // viewer, and a client's pins are this crate's (`gameplay_net.anim_lod_pin`).
        world.insert_resource(euc_gameplay::NetworkedAnimLod);
        if self.side == NetSide::Client {
            world.insert_resource(crate::weapon::PredictedEffects::default());
            world.insert_resource(crate::weapon::HitClaims::default());
        }
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS, GAMEPLAY_ACCESS],
        };
        // The capsule is authoritative: a pawn the server moved by root motion its client does
        // not predict would mispredict every tick, so networked pawns have none from
        // `anim.evaluate`, with or without networked animation. Predicted root motion comes
        // through the pawn step instead, for pawns whose graph prediction steps (ANIM-20b).
        world.add_system_before(
            euc_gameplay::anim::ROOT_MOTION,
            SystemDesc {
                name: NO_ROOT_MOTION,
                reads: &[],
                writes: &[GAMEPLAY_ACCESS, euc_animation::ANIM_ACCESS],
            },
            no_root_motion,
        );
        match self.side {
            NetSide::Server => {
                // A server, dedicated or listen, evaluates every character at Full: it takes
                // away the viewer `GameplayPlugin` gave the world (ANIM-22).
                if world.resource::<euc_gameplay::CameraLodViewer>().is_some() {
                    let _ = world.remove_resource::<euc_gameplay::CameraLodViewer>();
                }
                if world.resource::<euc_animation::AnimLodViewer>().is_some() {
                    let _ = world.remove_resource::<euc_animation::AnimLodViewer>();
                }
                world.add_system_before(MOVEMENT, desc(HAND_OVER), hand_over);
                // Before movement, and so before netcode's prediction systems and anti-cheat's
                // validators (GAME-14).
                world.add_system_before(
                    MOVEMENT,
                    desc(crate::validation::PUBLISH_LIMITS),
                    crate::validation::publish_limits,
                );
                // Before netcode's step, so the step reads this tick's rigs (NETC-20).
                world.add_system_between(
                    MOVEMENT,
                    euc_netcode::SERVER_BEFORE,
                    desc(PUBLISH_RIGS),
                    publish_rigs,
                );
                if world.resource::<euc_replication::NetViews>().is_none() {
                    world.insert_resource(euc_replication::NetViews::default());
                }
                world.add_system_after(
                    SYNC_OUT,
                    desc(crate::interest::PUBLISH_INTEREST),
                    crate::interest::publish_interest,
                );
                // Pinned around the physics step and gameplay's respawns (ACHT-02): where each
                // pawn stood after the step, a respawned pawn's mirrors (so prediction steps it
                // from where it respawned), then the record after the respawns. Only the respawns
                // move a pawn between the two, so a move read across them is a respawn's; a
                // later move is read in the next sample. Anti-cheat ticks after the schedule.
                world.add_system_between(
                    SYNC_OUT,
                    euc_gameplay::RESPAWN,
                    desc(crate::record::RECORD_BEFORE_RESPAWN),
                    crate::record::record_before_respawn,
                );
                world.add_system_between(
                    euc_gameplay::RESPAWN,
                    euc_gameplay::CAMERA,
                    desc(crate::record::RESPAWN_MIRRORS),
                    crate::record::respawn_mirrors,
                );
                // Before gameplay's footsteps and landings (GAME-42), which follow the record.
                world.add_system_between(
                    crate::record::RESPAWN_MIRRORS,
                    euc_gameplay::LOUDNESS,
                    desc(crate::record::RECORD_MOTION),
                    crate::record::record_motion,
                );
            }
            NetSide::Client => {
                world.add_system_before(MOVEMENT, desc(DROP_SPRINT_REQUESTS), drop_sprint_requests);
                // It moves the pawns a client does not predict, so it runs before colliders are
                // posed from them (NETC-20); the sight blockers keep the same side of the marker.
                world.add_system_before(POSE_COLLIDERS, desc(FOLLOW_PAWNS), follow_pawns);
                world.add_system_before(
                    POSE_COLLIDERS,
                    desc(crate::sight::FOLLOW_SIGHT_BLOCKERS),
                    crate::sight::follow_sight_blockers,
                );
                // Predicted characters pinned at Full, and named as the focus of the
                // animation LOD viewer that `gameplay.camera` or the frame presenter writes
                // from the camera (ANIM-18). A client keeps the viewer `GameplayPlugin` gives
                // every world, and these pins replace the offline ones (ANIM-22); a server
                // evaluates every character at Full and has none.
                world.insert_resource(euc_gameplay::CameraLodViewer::new());
                let mut pins = crate::anim_lod::LodPins::default();
                world.add_system_before(
                    euc_animation::EVALUATE,
                    SystemDesc {
                        name: crate::anim_lod::ANIM_LOD_PIN,
                        reads: &[],
                        writes: &[euc_animation::ANIM_ACCESS],
                    },
                    move |world: &mut World| pins.run(world),
                );
                let mut focus = crate::anim_lod::LodFocus::default();
                world.add_system_before(
                    euc_gameplay::CAMERA,
                    SystemDesc {
                        name: crate::anim_lod::ANIM_LOD_FOCUS,
                        reads: &[],
                        writes: &[GAMEPLAY_ACCESS],
                    },
                    move |world: &mut World| focus.run(world),
                );
            }
        }
        // This crate's systems in `euc_gameplay`'s tick order, on either side and whichever
        // plugin was installed first (ECS-12e); names a world lacks are skipped. Before the
        // step: the root-motion strip and the server's hand-over and limits ahead of gameplay's
        // movement, the moves a client does not predict after it, then netcode's step.
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                NO_ROOT_MOTION,
                HAND_OVER,
                crate::validation::PUBLISH_LIMITS,
                euc_gameplay::anim::ROOT_MOTION,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_gameplay::RIDERS,
                euc_gameplay::VEHICLE_SEATS,
                DROP_SPRINT_REQUESTS,
                MOVEMENT,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_gameplay::WARPED_STARTS,
                PUBLISH_RIGS,
                FOLLOW_PAWNS,
                crate::sight::FOLLOW_SIGHT_BLOCKERS,
                crate::BOT_FRAMES,
                order::RACE_HOLD_VEHICLES,
                // Vehicles that no network has: `NetVehiclePlugin` may not be there.
                euc_vehicles::LOD,
                euc_vehicles::CHASSIS,
                euc_vehicles::FOLLOW,
                euc_netcode::SERVER_BEFORE,
                POSE_COLLIDERS,
            ],
        );
        // After the step: interest, the tick's combat and checkpoints, then the records around
        // the respawns with nothing but the respawns between them; the client's LOD focus before
        // the camera.
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                SYNC_OUT,
                euc_vehicles::TELEMETRY,
                euc_vehicles::DAMAGE,
                crate::interest::PUBLISH_INTEREST,
                euc_gameplay_weapons::WEAPONS,
                euc_gameplay::EFFECTS,
                euc_gameplay::DAMAGE,
                euc_gameplay::INTERACTION,
                euc_gameplay::CHECKPOINTS,
                order::RACE_BEFORE_RESPAWN,
                crate::record::RECORD_BEFORE_RESPAWN,
                euc_gameplay::RESPAWN,
                crate::record::RESPAWN_MIRRORS,
                crate::record::RECORD_MOTION,
                order::RACE_FOLLOW,
                euc_gameplay_weapons::WEAPON_LOUDNESS,
                euc_gameplay::LOUDNESS,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_gameplay::CAMERA_SHAKE,
                crate::anim_lod::ANIM_LOD_FOCUS,
                euc_gameplay::CAMERA,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_gameplay::ANIM_LOD_PIN, crate::anim_lod::ANIM_LOD_PIN],
        );
    }
}

/// Makes the gameplay pawn `pawn` (from `spawn_player`) a networked pawn of `class`, on the
/// server: its mirrors from its current state and `NetReplicate`. Give it an `Owner` to have its
/// owner predict it: while it has one it carries `ExternalStep` (from `make_networked` or
/// `gameplay_net.hand_over`) and prediction steps it; while it has none, `gameplay.movement`
/// steps it like an offline pawn (a bot, or a player who left) and its mirrors follow.
pub fn make_networked(world: &mut World, pawn: Entity, class: NetClass) -> Option<()> {
    let m = world.get::<CharacterMovement>(pawn)?.clone();
    let feet = world.get::<WorldTransform>(pawn)?.position;
    let stance = world.get::<AimStance>(pawn).copied().unwrap_or_default();
    let eye = world.get::<PawnEye>(pawn).copied().unwrap_or_default();
    let rig = world.get::<AimRig>(pawn).copied().unwrap_or_default();
    let params = world
        .get::<MovementParams>(pawn)
        .cloned()
        .or_else(|| world.resource::<NetPawnParams>().map(|p| p.0.clone()))
        .unwrap_or_default();
    world.insert(pawn, NetPawn::capture(&m, feet)).ok()?;
    world.insert(pawn, NetPawnMotion::capture(&m)).ok()?;
    world.insert(pawn, NetAimStance::capture(&stance)).ok()?;
    world.insert(pawn, NetPawnRig::capture(&eye, &rig)).ok()?;
    world
        .insert(pawn, NetMovementParams::capture(&params))
        .ok()?;
    world.insert(pawn, rig).ok()?;
    // The teleport stamp from the start, so it is in the pawn's `Spawn` and a teleport moves no
    // archetype (NETC-41, ruling A5).
    if world.get::<euc_netcode::NetTeleport>(pawn).is_none() {
        world
            .insert(pawn, euc_netcode::NetTeleport::default())
            .ok()?;
    }
    // Likewise who sits where.
    if world.get::<crate::NetSeat>(pawn).is_none() {
        world.insert(pawn, crate::NetSeat::default()).ok()?;
    }
    if stepped_by_prediction(world, pawn) {
        world.insert(pawn, ExternalStep).ok()?;
    }
    world
        .insert(
            pawn,
            NetReplicate {
                class,
                template: None,
            },
        )
        .ok()
}

/// `a` in (-pi, pi], as movement wraps a facing.
fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let wrapped = (a + PI).rem_euclid(TAU) - PI;
    if wrapped <= -PI {
        wrapped + TAU
    } else {
        wrapped
    }
}

/// `gameplay_net.no_root_motion`: the root motion each networked pawn's graph made last tick
/// is dropped before gameplay applies it. A pawn whose graph prediction steps
/// (`AnimExternalStep`, ANIM-20b) makes none here: its root motion is predicted and the pawn
/// step applies it.
fn no_root_motion(world: &mut World) {
    let pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    for pawn in sorted(pawns) {
        if world
            .get::<euc_animation::RootMotionDelta>(pawn)
            .is_some_and(|d| *d != euc_animation::RootMotionDelta::default())
        {
            let _ = world.insert(pawn, euc_animation::RootMotionDelta::default());
        }
    }
}

fn sorted(mut ids: Vec<Entity>) -> Vec<Entity> {
    ids.sort_unstable_by_key(|e| e.to_bits());
    ids
}

/// The body a grounded pawn stands on, probed straight down from just above its feet: the
/// ground handle is world-local, so it is never sent.
fn probe_ground(
    query: &euc_physics::SceneQuery,
    filter: &QueryFilter,
    m: &CharacterMovement,
    feet: euc_math::WorldPos,
) -> Option<euc_physics::BodyHandle> {
    if !m.grounded {
        return None;
    }
    let ray = Ray::new(feet.offset(Vec3::UP * 0.1), Vec3::new(0.0, -1.0, 0.0), 0.35);
    query.raycast(&ray, filter).map(|hit| hit.body)
}

/// `gameplay_net.pawn`: each predicted pawn loads its mirrors, advances its aim stance, gates its
/// owner's sprint through its stamina meter (GAME-53) and runs movement's step with the gated
/// input, then stores the result in its mirrors and caches.
/// A predicted pawn's pose and capsule (NETC-42): a led remote pawn stops where it meets it.
/// Pawns are moved by queries and carry no collider while predicted.
pub(crate) fn own_pawn(world: &World, e: Entity) -> Option<(WorldTransform, Collider, f32)> {
    // Whoever sits in a vehicle is met with it: seen as one who stands there, a pawn at 30 m/s
    // would stop every vehicle whose newest state is behind it.
    if crate::ride::is_seated(world, e) {
        return None;
    }
    world.get::<NetPawn>(e)?;
    let wt = *world.get::<WorldTransform>(e)?;
    let params = world.get::<MovementParams>(e)?;
    let crouched = world
        .get::<CharacterMovement>(e)
        .is_some_and(|m| m.crouched);
    let skin = params.shape(crouched).skin;
    Some((wt, pawn_capsule(params, crouched), skin))
}

fn step_pawns(
    world: &mut World,
    cx: &PredictionContext<'_>,
    intent: &NetIntent,
    default_params: &MovementParams,
    server: bool,
) {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return;
    };
    let query = physics.query();
    let dt = physics.desc().tick_dt();
    let env = MoveEnvironment::gather(world);
    let pawns: Vec<Entity> = sorted(
        world
            .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(world)
            .collect(),
    );
    for e in pawns {
        let (Some(pawn), Some(motion)) = (
            world.get::<NetPawn>(e).copied(),
            world.get::<NetPawnMotion>(e).copied(),
        ) else {
            continue;
        };
        let frame_intent = cx
            .input(world, e)
            .map(|f| intent_from_frame(f, &intent.layout, &intent.bindings))
            .unwrap_or_else(|| MoveIntent::idle_at(pawn.yaw));
        // The aim stance first, as `gameplay.controllers` advances it before movement.
        if let Some(stance) = world.get::<NetAimStance>(e).copied() {
            let rig = world
                .get::<NetPawnRig>(e)
                .map(NetPawnRig::rig)
                .unwrap_or_default();
            let mut s = stance.load();
            s.advance(&rig, frame_intent.actions.aim, dt);
            let _ = world.insert(e, NetAimStance::capture(&s));
            let _ = world.insert(e, s);
        }
        let (params, before) = step_params(world, e, default_params, server);
        if crate::ride::hold(world, e, frame_intent.actions.fire) {
            sit(
                world,
                e,
                &pawn,
                &motion,
                &params,
                frame_intent,
                (dt, server),
            );
            continue;
        }
        let body = world.resource::<PhysicsWorld>().and_then(|p| p.body_of(e));
        let filter = params.pawn_filter(body);
        let mut m = load_movement(&pawn, Some(&motion), &params);
        // The meter gates the intent where `gameplay.movement` gates it offline: from the state
        // before the step, with the same call (GAME-53). `PawnInput` keeps the owner's input, as
        // offline, and only the step takes the gated intent.
        let mut sprint = sprint_of(world, e, server);
        let move_intent = match &mut sprint {
            Some(s) => s.gate(&m, &frame_intent, dt),
            None => frame_intent,
        };
        let feet = pawn.feet();
        m.ground_body = probe_ground(&query, &filter, &m, feet);
        let cached = world.get::<CharacterMovement>(e);
        let was = cached.map_or(m.crouched, |c| c.crouched);
        // A report for the motion record, so it stays off the wire.
        m.moved_by_surroundings = cached.is_some_and(|c| c.moved_by_surroundings);
        // The server's impulse is the truth (GAME-68); the owner gets it as a correction.
        let mut push = world.get::<MovementPush>(e).copied().unwrap_or_default();
        if push.impulse != Vec3::ZERO {
            let _ = world.insert(
                e,
                MovementPush {
                    impulse: Vec3::ZERO,
                    ..push
                },
            );
            if !server {
                push.impulse = Vec3::ZERO;
            }
        }
        let step = PawnStep {
            query: &query,
            params: &params,
            filter,
            dt,
            env: &env,
            push,
        };
        // The root delta the pawn's predicted graph made on the tick before (ANIM-20b, R12);
        // zero for every pawn whose graph prediction does not step (R2).
        let (root, root_yaw) = crate::anim::root_motion_of(world, e, &pawn);
        let feet = step_movement(&step, &mut m, feet, &move_intent, root);
        // A turn lands after the move, as `gameplay.movement` applies it offline.
        if root_yaw != 0.0 && m.mode != euc_gameplay::MovementMode::Mantling {
            m.facing_yaw = wrap_angle(m.facing_yaw + root_yaw);
        }
        let stored = NetPawn::capture(&m, feet);
        let _ = world.insert(e, stored);
        let _ = world.insert(e, NetPawnMotion::capture(&m));
        let reshape =
            reshaped(before.as_ref(), &params, m.crouched) || meets_otherwise(world, e, &params);
        if server {
            publish_carried(world, e, m.carried);
        }
        write_caches(world, e, &stored, m, &params, was, reshape);
        let _ = world.insert(e, PawnInput(frame_intent));
        if let Some(s) = sprint {
            // The pawn's own `SprintStamina` follows, so a pawn handed back to
            // `gameplay.movement` carries on from where prediction left its meter.
            let _ = world.insert(e, NetSprint::capture(&s.meter));
            let _ = world.insert(e, s);
        }
    }
}

/// A tick of a pawn that sits in a vehicle (GAME-73): its place is its seat's, its stance and its
/// movement stand still, and its sprint meter fills as it does offline.
fn sit(
    world: &mut World,
    e: Entity,
    pawn: &NetPawn,
    motion: &NetPawnMotion,
    params: &MovementParams,
    intent: MoveIntent,
    (dt, server): (f32, bool),
) {
    let m = load_movement(pawn, Some(motion), params);
    if let Some(mut s) = sprint_of(world, e, server) {
        s.gate(&m, &intent, dt);
        let _ = world.insert(e, NetSprint::capture(&s.meter));
        let _ = world.insert(e, s);
    }
    // On the server gameplay's rider has the vehicle's velocity; a client's has none.
    if !server && world.get::<CharacterMovement>(e).is_some() {
        let _ = world.insert(e, m);
    }
    let _ = world.insert(e, PawnInput(intent));
}

/// The sprint meter a predicted pawn steps with this tick (GAME-53), or `None` for a pawn
/// without one, which steps exactly as before.
///
/// On the server the pawn's `SprintStamina` is the source of the params: its `NetSprintParams`
/// is written from it only when it differs, so it is sent only then. The meter is the pawn's
/// `NetSprint`, captured from `SprintStamina` when absent: `gameplay_net.hand_over` captures it
/// each time prediction takes the pawn over and removes it when prediction gives the pawn back,
/// so a stale meter never survives a hand-over. A [`SetSprintMeter`] the game inserted replaces
/// the meter for this step (GAME-55); the step writes it into `NetSprint`, so the owner gets it
/// as a correction. A pawn that lost its `SprintStamina` loses both mirrors. On a client both
/// mirrors at the tick being simulated are the source.
fn sprint_of(world: &mut World, e: Entity, server: bool) -> Option<SprintStamina> {
    if !server {
        let meter = world.get::<NetSprint>(e)?;
        let params = world.get::<NetSprintParams>(e)?;
        return Some(meter.sprint(params));
    }
    // A game's request to set the meter (GAME-55) is read once, before the step gates.
    let set = world.get::<SetSprintMeter>(e).map(|s| s.0);
    if set.is_some() {
        let _ = world.remove::<SetSprintMeter>(e);
    }
    let Some(own) = world.get::<SprintStamina>(e).copied() else {
        if world.get::<NetSprint>(e).is_some() {
            let _ = world.remove::<NetSprint>(e);
        }
        if world.get::<NetSprintParams>(e).is_some() {
            let _ = world.remove::<NetSprintParams>(e);
        }
        return None;
    };
    let params = NetSprintParams::capture(&own.params);
    if world.get::<NetSprintParams>(e) != Some(&params) {
        let _ = world.insert(e, params);
    }
    let meter = set.unwrap_or_else(|| world.get::<NetSprint>(e).map_or(own.meter, NetSprint::load));
    Some(SprintStamina {
        params: own.params,
        meter,
    })
}

/// The params a pawn steps with this tick, and the ones it stepped with before (GAME-40).
///
/// On the server the pawn's `MovementParams` is the source: the game changes it, and its
/// `NetMovementParams` is written from it here, only when it differs, so it is sent only then
/// and the snapshot of this tick carries the params this tick was stepped with. On a client the
/// mirror is the source: its value at the tick being simulated (prediction keeps its history)
/// is loaded into the pawn's `MovementParams`, so a re-simulation steps each tick with its own.
fn step_params(
    world: &mut World,
    e: Entity,
    default_params: &MovementParams,
    server: bool,
) -> (MovementParams, Option<MovementParams>) {
    let own = world.get::<MovementParams>(e).cloned();
    let net = world
        .get::<NetMovementParams>(e)
        .map(NetMovementParams::load);
    if server {
        let params = own.unwrap_or_else(|| default_params.clone());
        if net.as_ref() != Some(&params) {
            let _ = world.insert(e, NetMovementParams::capture(&params));
        }
        (params, net)
    } else {
        let params = net
            .or_else(|| own.clone())
            .unwrap_or_else(|| default_params.clone());
        if own.as_ref() != Some(&params) {
            let _ = world.insert(e, params.clone());
        }
        (params, own)
    }
}

/// Whether a pawn's capsule changes shape, or how it meets others, when its params change from `before` to `params`.
fn reshaped(before: Option<&MovementParams>, params: &MovementParams, crouched: bool) -> bool {
    before.is_some_and(|b| {
        b.shape(crouched) != params.shape(crouched) || b.contacts() != params.contacts()
    })
}

/// Whether the pawn's capsule still has another choice of how it meets others than its params (PHYS-37). The server's
/// mirror of the params may have been written before the step, which then sees no change in them.
fn meets_otherwise(world: &World, e: Entity, params: &MovementParams) -> bool {
    world
        .get::<Collider>(e)
        .is_some_and(|c| c.character && c.contacts != params.contacts())
}

/// Writes a pawn's gameplay components from its newest mirror: its transform at the mirror's
/// feet and yaw, its movement state, and its capsule when it crouched or stood or its params
/// changed its shape (`reshape`).
fn write_caches(
    world: &mut World,
    e: Entity,
    pawn: &NetPawn,
    m: CharacterMovement,
    params: &MovementParams,
    was_crouched: bool,
    reshape: bool,
) {
    if m.crouched != was_crouched || reshape {
        let _ = world.insert(e, pawn_capsule(params, m.crouched));
    }
    let _ = world.insert(
        e,
        WorldTransform {
            position: pawn.feet(),
            rotation: pawn.rotation(),
        },
    );
    let _ = world.insert(e, m);
}

/// The stamp a followed entity had when it was last moved.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SeenTeleport(euc_netcode::NetTeleport);

impl euc_ecs::Component for SeenTeleport {}

/// Draws an entity that was just moved to its newest state at once where the server put it
/// somewhere, instead of sliding it there over a tick (GAME-77). For an entity drawn between
/// ticks, as in a replay: netcode draws a live client's others from its own buffer, and does this
/// there.
pub(crate) fn snap_teleported(world: &mut World, e: Entity) {
    if world.get::<euc_physics::NoTickInterpolation>(e).is_some()
        || world.resource::<TickAlpha>().is_none()
    {
        return;
    }
    let Some(now) = world.get::<euc_netcode::NetTeleport>(e).copied() else {
        return;
    };
    let seen = world.get::<SeenTeleport>(e).map(|seen| seen.0);
    if seen == Some(now) {
        return;
    }
    // One that gets out of a vehicle is marked too: whether that is a cut is `leave`'s to say.
    if seen.is_some() && !crate::ride::is_aboard(world, e) {
        PreviousTransform::snap(world, e);
    }
    let _ = world.insert(e, SeenTeleport(now));
}

/// Whether the server's prediction steps `pawn`: it has an owner (`Owner` or `HostOwned`), so it
/// is `Predicted` there.
fn stepped_by_prediction(world: &World, pawn: Entity) -> bool {
    world.get::<Owner>(pawn).is_some() || world.get::<HostOwned>(pawn).is_some()
}

/// The server's `gameplay_net.hand_over`: a pawn that gained an owner gets `ExternalStep` (its
/// mirrors already hold its state, `gameplay_net.publish_rigs` wrote them last frame), and one
/// that lost its owner loses it, so `gameplay.movement` steps it from its gameplay components.
/// A sprint meter goes with the pawn each way (GAME-53): taken over, its `NetSprint` is captured
/// from the `SprintStamina` `gameplay.movement` stepped; given back, its `NetSprint` is removed,
/// and `SprintStamina` holds the meter prediction left.
fn hand_over(world: &mut World) {
    let pawns: Vec<Entity> = sorted(
        world
            .query_filtered::<Entity, With<NetPawn>>()
            .iter(world)
            .collect(),
    );
    for e in pawns {
        let external = world.get::<ExternalStep>(e).is_some();
        match (stepped_by_prediction(world, e), external) {
            (true, false) => {
                publish_mirrors(world, e);
                if let Some(s) = world.get::<SprintStamina>(e) {
                    let meter = NetSprint::capture(&s.meter);
                    let _ = world.insert(e, meter);
                }
                let _ = world.insert(e, ExternalStep);
            }
            (false, true) => {
                let _ = world.remove::<ExternalStep>(e);
                if world.get::<NetSprint>(e).is_some() {
                    let _ = world.remove::<NetSprint>(e);
                }
            }
            _ => {}
        }
    }
    crate::weapon::hand_over_weapons(world);
}

/// Writes `pawn`'s mirrors from its gameplay components, each only when it changed. Those of a pawn
/// in a vehicle stand still.
pub(crate) fn publish_mirrors(world: &mut World, pawn: Entity) {
    if crate::ride::is_held(world, pawn) {
        return;
    }
    let (Some(m), Some(t)) = (
        world.get::<CharacterMovement>(pawn).cloned(),
        world.get::<WorldTransform>(pawn).copied(),
    ) else {
        return;
    };
    let net = NetPawn::capture(&m, t.position);
    if world.get::<NetPawn>(pawn) != Some(&net) {
        let _ = world.insert(pawn, net);
    }
    let motion = NetPawnMotion::capture(&m);
    if world.get::<NetPawnMotion>(pawn) != Some(&motion) {
        let _ = world.insert(pawn, motion);
    }
    if let Some(stance) = world.get::<AimStance>(pawn) {
        let net = NetAimStance::capture(stance);
        if world.get::<NetAimStance>(pawn) != Some(&net) {
            let _ = world.insert(pawn, net);
        }
    }
}

/// The server's `gameplay_net.publish_rigs`: a pawn's `NetPawnRig` follows its `PawnEye` and
/// `AimRig`, written only when it changed so it is sent only then; a pawn `gameplay.movement`
/// stepped (no `ExternalStep`) has its mirrors written from its new state.
fn publish_rigs(world: &mut World) {
    let pawns: Vec<Entity> = sorted(
        world
            .query_filtered::<Entity, With<NetPawnRig>>()
            .iter(world)
            .collect(),
    );
    for e in pawns {
        publish_rig(world, e);
        publish_params(world, e);
        if world.get::<NetPawn>(e).is_some() && world.get::<ExternalStep>(e).is_none() {
            publish_mirrors(world, e);
            let carried = world
                .get::<CharacterMovement>(e)
                .map_or(Vec3::ZERO, |m| m.carried);
            publish_carried(world, e, carried);
        }
    }
    crate::weapon::publish_weapons(world);
}

/// A pawn's [`NetPawnRig`] follows its `PawnEye` and `AimRig`, written only when it changed.
pub(crate) fn publish_rig(world: &mut World, e: Entity) {
    let eye = world.get::<PawnEye>(e).copied().unwrap_or_default();
    let rig = world.get::<AimRig>(e).copied().unwrap_or_default();
    let net = NetPawnRig::capture(&eye, &rig);
    if world.get::<NetPawnRig>(e) != Some(&net) {
        let _ = world.insert(e, net);
    }
}

/// A pawn's [`NetCarried`] follows the flow it is in, written only when it changed and gone when
/// nothing carries the pawn.
pub(crate) fn publish_carried(world: &mut World, e: Entity, flow: Vec3) {
    let net = crate::NetCarried::capture(flow);
    if world.get::<crate::NetCarried>(e).copied() == net {
        return;
    }
    let _ = match net {
        Some(net) => world.insert(e, net).map(|_| ()),
        None => world.remove::<crate::NetCarried>(e).map(|_| ()),
    };
}

/// A pawn's `NetMovementParams` follows its `MovementParams`, written only when it changed. The
/// pawn step does the same for the pawns prediction steps, so a change made after this system
/// still reaches the tick it is stepped in.
fn publish_params(world: &mut World, e: Entity) {
    let Some(params) = world.get::<MovementParams>(e) else {
        return;
    };
    if world
        .get::<NetMovementParams>(e)
        .is_some_and(|net| net.load() == *params)
    {
        return;
    }
    let net = NetMovementParams::capture(params);
    // The step compares the params with this mirror, so a change of size reaches the server's capsule here.
    let resized = world
        .get::<NetMovementParams>(e)
        .map(NetMovementParams::load)
        .zip(world.get::<CharacterMovement>(e))
        .filter(|(before, m)| reshaped(Some(before), params, m.crouched))
        .map(|(_, m)| pawn_capsule(params, m.crouched));
    if let Some(capsule) = resized
        && world.get::<Collider>(e).is_some_and(|c| c.character)
    {
        let _ = world.insert(e, capsule);
    }
    let _ = world.insert(e, net);
}

/// [`DROP_SPRINT_REQUESTS`]: a client drops every [`SetSprintMeter`] unread, before
/// `gameplay.movement` would put it in a pawn's meter: the server's meter is the owner's source.
fn drop_sprint_requests(world: &mut World) {
    loop {
        let next = world
            .query_filtered::<Entity, With<SetSprintMeter>>()
            .iter(world)
            .next();
        let Some(e) = next else {
            return;
        };
        let _ = world.remove::<SetSprintMeter>(e);
    }
}

/// A client's `gameplay_net.follow_pawns`: a replicated pawn gets its gameplay components (a
/// kinematic body and capsule, movement state, `ExternalStep`) the first time; its `PawnEye` and
/// `AimRig` follow `NetPawnRig`; and a pawn the client does not predict is moved to its newest
/// server state, with the params of its newest `NetMovementParams`. Its params are
/// `NetPawnParams` until the first `NetMovementParams` arrives.
fn follow_pawns(world: &mut World) {
    let params = world
        .resource::<NetPawnParams>()
        .map(|p| p.0.clone())
        .unwrap_or_default();
    let pawns: Vec<Entity> = sorted(
        world
            .query_filtered::<Entity, With<NetPawn>>()
            .iter(world)
            .collect(),
    );
    for e in pawns {
        let Some(pawn) = world.get::<NetPawn>(e).copied() else {
            continue;
        };
        if let Some(rig) = world.get::<NetPawnRig>(e).copied() {
            if world.get::<PawnEye>(e) != Some(&rig.eye()) {
                let _ = world.insert(e, rig.eye());
            }
            if world.get::<AimRig>(e) != Some(&rig.rig()) {
                let _ = world.insert(e, rig.rig());
            }
        }
        let fresh = world.get::<CharacterMovement>(e).is_none();
        if fresh && crate::ride::waits(world, e) {
            continue;
        }
        if fresh {
            let params = world
                .get::<NetMovementParams>(e)
                .map(NetMovementParams::load)
                .or_else(|| world.get::<MovementParams>(e).cloned())
                .unwrap_or_else(|| params.clone());
            let m = load_movement(&pawn, world.get::<NetPawnMotion>(e), &params);
            let _ = world.insert(e, RigidBody::kinematic());
            let _ = world.insert(e, pawn_capsule(&params, m.crouched));
            let _ = world.insert(e, ExternalStep);
            let _ = world.insert(e, PawnInput::default());
            let _ = world.insert(e, params.clone());
            write_caches(world, e, &pawn, m, &params, pawn.crouched, false);
            snap_teleported(world, e);
            continue;
        }
        if world.get::<Predicted>(e).is_some() {
            // A predicted pawn may have no `RigidBody` for tick interpolation to find it by: the
            // branch below gives a kinematic one only to a pawn first seen without
            // `CharacterMovement`, and a pawn predicted from its first tick has that already. So
            // it is tracked here, when the world interpolates at all (REND-17). Drawn only.
            if world.resource::<TickAlpha>().is_some() {
                PreviousTransform::track(world, e);
            }
            continue;
        }
        let own = world.get::<MovementParams>(e).cloned();
        let params = world
            .get::<NetMovementParams>(e)
            .map(NetMovementParams::load)
            .or_else(|| own.clone())
            .unwrap_or_else(|| params.clone());
        if own.as_ref() != Some(&params) {
            let _ = world.insert(e, params.clone());
        }
        let was = world
            .get::<CharacterMovement>(e)
            .is_some_and(|c| c.crouched);
        let mut m = load_movement(&pawn, world.get::<NetPawnMotion>(e), &params);
        m.carried = world
            .get::<crate::NetCarried>(e)
            .map_or(Vec3::ZERO, crate::NetCarried::load);
        let reshape = reshaped(own.as_ref(), &params, m.crouched);
        write_caches(world, e, &pawn, m, &params, was, reshape);
        snap_teleported(world, e);
        if let Some(stance) = world.get::<NetAimStance>(e).copied() {
            let _ = world.insert(e, stance.load());
        }
    }
    crate::weapon::follow_weapons(world);
    crate::projectile::follow_projectiles(world);
}
