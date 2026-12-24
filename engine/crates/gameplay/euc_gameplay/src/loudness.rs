//! Gameplay loudness (GAME-42): footsteps, landings and the entry point for every other noise.
//!
//! [`emit_loudness`] is the one way a gameplay source makes a [`GameplayLoudness`] noise: it
//! stamps the physics tick and sends the event NPC hearing, audio and the server's visibility
//! rules read. Footsteps and landings come from `gameplay.loudness`, shots from the weapons
//! crate; nothing in the engine explodes yet, so an explosion is the caller's
//! `emit_loudness(.., LoudnessKind::Explosion, ..)` with its own data.
//!
//! `gameplay.loudness` runs once a tick after `gameplay.respawn` and before `gameplay.camera`,
//! outside prediction, so a rollback never repeats a step. It reads each pawn's committed state
//! (whoever stepped it) and keeps a [`FootstepState`]: a grounded pawn in a walking gait makes a
//! footstep each `stride_m` of its own horizontal speed, with its gait's radius from
//! [`MovementParams`]; a pawn that lands faster than `landing_min_speed` makes an `Impact` with
//! `landing_m`. A pawn's first tick, a respawn, an `External` tick and a move further than a
//! stride (or two ticks at the fall cap) in one tick, a warp, start the stride over with no noise.
//! At most one noise a pawn a tick; pawns in entity order.

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_ecs::{Component, Entity, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::{PhysicsWorld, WorldTransform};

use crate::{CharacterMovement, MovementMode, MovementParams, Respawned};

/// Sends a [`GameplayLoudness`] noise of `kind` at `pos` that carries `radius_m`, made by
/// `source`, stamped with the physics tick. A radius of 0 or less, or not finite, sends nothing.
pub fn emit_loudness(
    world: &mut World,
    kind: LoudnessKind,
    pos: WorldPos,
    radius_m: f32,
    source: Option<Entity>,
) {
    if !(radius_m.is_finite() && radius_m > 0.0) {
        return;
    }
    let tick = world
        .resource::<PhysicsWorld>()
        .map_or(0, PhysicsWorld::tick);
    world.send_event(GameplayLoudness {
        pos,
        radius_m,
        kind,
        source,
        tick,
    });
}

/// A pawn's footstep bookkeeping for `gameplay.loudness`: not saved, not replicated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootstepState {
    /// The feet last tick.
    pub feet: WorldPos,
    /// Ground covered since the last footstep, metres.
    pub travelled: f32,
    pub grounded: bool,
    /// Vertical speed last tick, m/s.
    pub vertical_mps: f32,
}

impl Component for FootstepState {}

/// The footstep radius of a gait, or `None` off the ground.
fn gait_radius(mode: MovementMode, p: &MovementParams) -> Option<f32> {
    match mode {
        MovementMode::Walking => Some(p.footstep_walk_m),
        MovementMode::Sprinting => Some(p.footstep_sprint_m),
        MovementMode::Crouching => Some(p.footstep_crouch_m),
        MovementMode::Sliding => Some(p.footstep_slide_m),
        _ => None,
    }
}

/// How far a pawn's own movement is heard right now: its gait's footstep radius while grounded
/// and moving faster than [`MOVING_MPS`] horizontally, else 0. The server records it each tick
/// (`ServerMotion::noise_radius_m`), so a walker is heard continuously between its footsteps.
pub fn movement_noise_radius(movement: &CharacterMovement, params: &MovementParams) -> f32 {
    let v = movement.own_velocity();
    if !movement.mode.is_grounded() || Vec3::new(v.x, 0.0, v.z).length() <= MOVING_MPS {
        return 0.0;
    }
    gait_radius(movement.mode, params).unwrap_or(0.0)
}

/// The horizontal speed above which a grounded pawn counts as moving, m/s.
pub const MOVING_MPS: f32 = 0.1;

/// The `gameplay.loudness` system.
pub(crate) fn loudness(world: &mut World) {
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
    let respawned: Vec<Entity> = world
        .read_events::<Respawned>()
        .iter()
        .map(|r| r.pawn)
        .collect();
    let mut pawns: Vec<Entity> = world
        .query::<(Entity, &CharacterMovement)>()
        .iter(world)
        .map(|(e, _)| e)
        .collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
    let defaults = MovementParams::default();
    for pawn in pawns {
        let (Some(m), Some(feet)) = (
            world.get::<CharacterMovement>(pawn).cloned(),
            world.get::<WorldTransform>(pawn).map(|t| t.position),
        ) else {
            continue;
        };
        let p = world
            .get::<MovementParams>(pawn)
            .cloned()
            .unwrap_or_else(|| defaults.clone());
        let now = FootstepState {
            feet,
            travelled: 0.0,
            grounded: m.mode.is_grounded(),
            vertical_mps: m.velocity.y,
        };
        let Some(was) = world.get::<FootstepState>(pawn).copied() else {
            let _ = world.insert(pawn, now);
            continue;
        };
        let warp = f64::from(p.stride_m.max(2.0 * p.max_fall_speed * dt));
        if respawned.contains(&pawn)
            || m.mode == MovementMode::External
            || was.feet.distance(feet) > warp
        {
            let _ = world.insert(pawn, now);
            continue;
        }
        let mut next = FootstepState {
            travelled: was.travelled,
            ..now
        };
        let mut noise = None;
        if now.grounded && !was.grounded {
            next.travelled = 0.0;
            if -was.vertical_mps > p.landing_min_speed {
                noise = Some((LoudnessKind::Impact, p.landing_m));
            }
        } else if let Some(radius) = now.grounded.then(|| gait_radius(m.mode, &p)).flatten() {
            let own = m.own_velocity();
            let speed = Vec3::new(own.x, 0.0, own.z).length();
            next.travelled += speed * dt;
            if next.travelled >= p.stride_m {
                next.travelled -= p.stride_m;
                // One step a tick at most: a stride longer than a tick's travel never queues.
                if next.travelled >= p.stride_m {
                    next.travelled = 0.0;
                }
                noise = Some((LoudnessKind::Footstep, radius));
            }
        } else if !now.grounded {
            next.travelled = 0.0;
        }
        let _ = world.insert(pawn, next);
        if let Some((kind, radius)) = noise {
            emit_loudness(world, kind, feet, radius, Some(pawn));
        }
    }
}
