//! Animation hookup. The capsule is authoritative: movement writes graph parameters, and the
//! root motion animation hands back feeds the next movement step.
//!
//! - `gameplay.root_motion` runs before `gameplay.movement`. It turns each pawn's
//!   `RootMotionDelta` (from last tick's `anim.evaluate`, in the character's frame) into a
//!   world-space [`RootMotion`] displacement, which movement collision-checks and applies, and
//!   a yaw that turns the pawn.
//! - `gameplay.anim_params` runs after `physics.sync_out` and before `anim.evaluate`, so a
//!   tick's graph reads that tick's movement (ANIM-21). It writes the movement state into
//!   every pawn's `AnimGraphInstance` ([`write_anim_params`]) and turns foot IK off in the air.

use euc_animation::{placement_of, AnimGraphInstance, FootIk, ParamValue, RootMotionDelta};
use euc_ecs::{Entity, World};
use euc_math::{Quat, Vec3};

use crate::{CharacterMovement, MovementMode, RootMotion};

pub const ROOT_MOTION: &str = "gameplay.root_motion";
pub const ANIM_PARAMS: &str = "gameplay.anim_params";

/// Graph parameters [`write_anim_params`] sets when a graph declares them. Speeds are metres
/// per second; `move_forward` and `move_right` are in the pawn's frame; `mode` is the
/// [`MovementMode`] index in declaration order, and each mode also has a bool.
pub const ANIM_PARAM_NAMES: &[&str] = &[
    "speed",
    "vertical_speed",
    "move_forward",
    "move_right",
    "mode_time",
    "stamina",
    "mode",
    "grounded",
    "hanging",
    "crouched",
    "walking",
    "sprinting",
    "crouching",
    "sliding",
    "falling",
    "mantling",
    "climbing",
    "ladder",
    "external",
    "swimming",
    "diving",
    "water_depth",
];

fn mode_index(mode: MovementMode) -> u32 {
    match mode {
        MovementMode::Walking => 0,
        MovementMode::Sprinting => 1,
        MovementMode::Crouching => 2,
        MovementMode::Sliding => 3,
        MovementMode::Falling => 4,
        MovementMode::Mantling => 5,
        MovementMode::Climbing => 6,
        MovementMode::Ladder => 7,
        MovementMode::External => 8,
        MovementMode::Swimming => 9,
        MovementMode::Diving => 10,
    }
}

/// Writes the movement state into a graph's parameters. Parameters the graph does not
/// declare, or declares with another kind, are left alone, and are checked before the write so
/// that skipping one allocates nothing (the setters' errors carry the name as a `String`;
/// ANIM-23).
pub fn write_anim_params(m: &CharacterMovement, graph: &mut AnimGraphInstance) {
    // Relative to what carries it, so a pawn standing in a river does not walk (GAME-71).
    let v = m.own_velocity();
    let local = Quat::from_axis_angle(Vec3::UP, m.facing_yaw)
        .inverse()
        .rotate(v);
    let floats = [
        ("speed", (v.x * v.x + v.z * v.z).sqrt()),
        ("vertical_speed", v.y),
        ("move_forward", -local.z),
        ("move_right", local.x),
        ("mode_time", m.mode_time),
        ("stamina", m.stamina),
        ("water_depth", m.water_depth),
    ];
    for (name, value) in floats {
        if value.is_finite() && matches!(graph.param(name), Some(ParamValue::Float(_))) {
            let _ = graph.set_float(name, value);
        }
    }
    if matches!(graph.param("mode"), Some(ParamValue::Int(_))) {
        let _ = graph.set_int("mode", mode_index(m.mode));
    }
    let bools = [
        ("grounded", m.grounded),
        ("hanging", m.hanging),
        ("crouched", m.crouched),
        ("walking", m.mode == MovementMode::Walking),
        ("sprinting", m.mode == MovementMode::Sprinting),
        ("crouching", m.mode == MovementMode::Crouching),
        ("sliding", m.mode == MovementMode::Sliding),
        ("falling", m.mode == MovementMode::Falling),
        ("mantling", m.mode == MovementMode::Mantling),
        ("climbing", m.mode == MovementMode::Climbing),
        ("ladder", m.mode == MovementMode::Ladder),
        ("external", m.mode == MovementMode::External),
        ("swimming", m.mode == MovementMode::Swimming),
        ("diving", m.mode == MovementMode::Diving),
    ];
    for (name, value) in bools {
        if matches!(graph.param(name), Some(ParamValue::Bool(_))) {
            let _ = graph.set_bool(name, value);
        }
    }
}

fn sorted(mut ids: Vec<Entity>) -> Vec<Entity> {
    ids.sort_by_key(|e| e.to_bits());
    ids
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub(crate) fn root_motion(world: &mut World) {
    for pawn in sorted(world.entities_with::<RootMotionDelta>()) {
        let Some(delta) = world.get::<RootMotionDelta>(pawn).copied() else {
            continue;
        };
        if delta == RootMotionDelta::default() || world.get::<RootMotion>(pawn).is_none() {
            continue;
        }
        let d = placement_of(world, pawn)
            .rotation
            .rotate(delta.translation());
        if let Some(r) = world.get_mut::<RootMotion>(pawn) {
            r.displacement += d;
            // A turn about +Y is the same in the character's frame and the world's.
            r.yaw += delta.yaw_rad;
        }
        let _ = world.insert(pawn, RootMotionDelta::default());
    }
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub(crate) fn anim_params(world: &mut World) {
    for pawn in sorted(world.entities_with::<AnimGraphInstance>()) {
        let Some(m) = world.get::<CharacterMovement>(pawn).cloned() else {
            continue;
        };
        if let Some(graph) = world.get_mut::<AnimGraphInstance>(pawn) {
            write_anim_params(&m, graph);
        }
        if let Some(ik) = world.get_mut::<FootIk>(pawn) {
            ik.weight = if m.mode.is_grounded() { 1.0 } else { 0.0 };
        }
    }
}
