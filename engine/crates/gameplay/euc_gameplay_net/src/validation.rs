//! Anti-cheat validation data (GAME-14): the server fills netcode's [`ValidationLimits`] from
//! the same `WeaponLibrary` and `MovementParams` the game steps with, and each networked pawn's
//! [`NetValidation`] from its own params, so a buffed or slower class is checked against its own
//! envelope. Server-only and never replicated (`euc_netcode::limits`).

use euc_ecs::{Entity, With, World};
use euc_gameplay::{GameplayClock, MovementMode, MovementParams};
use euc_gameplay_weapons::{FireMode, WeaponDef, WeaponLibrary};
use euc_netcode::{
    FireLimits, MissingLimits, MovementEnvelope, NetValidation, ServerInputs, ValidationLimits,
};
use euc_physics::PhysicsWorld;

use crate::mirror::{NetMode, NetPawn};
use crate::plugin::NetPawnParams;

/// The server's world system, before `gameplay.movement` and so before netcode's prediction
/// systems and the anti-cheat validators, that refills the validation limits on any change.
pub const PUBLISH_LIMITS: &str = "gameplay_net.publish_limits";

/// Every movement mode, in code order.
pub const MODES: [MovementMode; 11] = [
    MovementMode::Walking,
    MovementMode::Sprinting,
    MovementMode::Crouching,
    MovementMode::Sliding,
    MovementMode::Falling,
    MovementMode::Mantling,
    MovementMode::Climbing,
    MovementMode::Ladder,
    MovementMode::External,
    MovementMode::Swimming,
    MovementMode::Diving,
];

/// A movement mode's code in [`ValidationLimits`] and [`NetValidation`]: its [`NetMode`] on the
/// wire, so a validator reading a pawn's mirrored mode needs no table.
pub fn mode_code(mode: MovementMode) -> u8 {
    NetMode::from(mode) as u8
}

/// The fastest a pawn with `p` may move in `mode`. Every bound is lenient: it is the most the
/// movement step can produce, so an honest pawn is never over it; ACHT-02 adds its slack, and
/// its discontinuity stamp for launches and warps. A grounded mode also allows a stair
/// (`step_height_m`) up and a ground snap (`snap_down`) down in a tick. `External` is
/// unbounded: another system moves the pawn.
pub fn envelope(p: &MovementParams, mode: MovementMode) -> MovementEnvelope {
    let pos = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let per = |d: f32, t: f32| {
        if t.is_finite() && t > 0.0 {
            pos(d) / t
        } else {
            f32::MAX
        }
    };
    let jump = (2.0 * pos(p.gravity) * pos(p.jump_height)).sqrt();
    let slide = pos(p.sprint_speed).max(pos(p.slide_min_speed)) + pos(p.slide_boost);
    let air = pos(p.sprint_speed).max(slide);
    let path_time = p.vault_duration.min(p.mantle_duration);
    let path_across = pos(p.vault_probe_distance) + pos(p.vault_max_depth) + 2.0 * pos(p.radius);
    let path_up = pos(p.vault_max_height) + 2.0 * pos(p.standing_half_height);
    let ladder_snap = per(
        pos(p.radius) + pos(p.ladder_exit_margin),
        p.ladder_snap_time,
    );
    let (horizontal, up) = match mode {
        MovementMode::Walking => (pos(p.walk_speed), jump),
        MovementMode::Sprinting => (pos(p.sprint_speed), jump),
        MovementMode::Crouching => (pos(p.crouch_speed), jump),
        MovementMode::Sliding => (slide, jump),
        MovementMode::Falling => (air, jump),
        MovementMode::Mantling => (per(path_across, path_time), per(path_up, path_time)),
        MovementMode::Climbing => (pos(p.climb_lateral_speed), pos(p.climb_speed).max(jump)),
        MovementMode::Ladder => (pos(p.ladder_speed).max(ladder_snap), pos(p.ladder_speed)),
        MovementMode::External => return MovementEnvelope::UNBOUNDED,
        // A pawn comes into the water as fast as it ran, slid or fell.
        MovementMode::Swimming | MovementMode::Diving => {
            let swim = pos(p.swim_speed).max(pos(p.swim_sprint_speed));
            (air.max(swim), jump.max(swim))
        }
    };
    // The faster of speeding up, braking and turning round (2 × speed in `turn_time`).
    let accel =
        per(horizontal, p.accel_time.min(p.stop_time)).max(per(2.0 * horizontal, p.turn_time));
    let (step_up_m, snap_down_m) = if mode.is_grounded() {
        (pos(p.step_height_m), pos(p.snap_down))
    } else {
        (0.0, 0.0)
    };
    let jump_apex_m = match mode {
        MovementMode::Walking
        | MovementMode::Sprinting
        | MovementMode::Crouching
        | MovementMode::Sliding
        | MovementMode::Falling
        | MovementMode::Climbing => pos(p.jump_height),
        _ => 0.0,
    };
    MovementEnvelope {
        max_horizontal_mps: horizontal,
        max_up_mps: up,
        max_down_mps: pos(p.max_fall_speed),
        max_accel_mps2: accel,
        step_up_m,
        snap_down_m,
        jump_apex_m,
    }
}

/// Every mode's envelope for a pawn with `p`, in code order.
pub fn envelopes(p: &MovementParams) -> [(u8, MovementEnvelope); 11] {
    MODES.map(|m| (mode_code(m), envelope(p, m)))
}

/// A weapon's fire limits at `tick_hz`. The spread runs from the base cone, narrowed by aiming,
/// to the bloom cap, widened if aiming widens it.
pub fn fire_limits(def: &WeaponDef, tick_hz: u32) -> FireLimits {
    let burst = match def.fire_mode {
        FireMode::Single => Some(1),
        FireMode::Burst { count } => Some(count.max(1)),
        FireMode::Auto => None,
    };
    let s = &def.spread;
    let aim = if s.aim_multiplier.is_finite() {
        s.aim_multiplier.max(0.0)
    } else {
        1.0
    };
    let widest = s.base_deg.max(s.max_deg);
    FireLimits::derive(
        def.rpm,
        burst,
        def.pellets,
        (s.base_deg * aim.min(1.0), widest * aim.max(1.0)),
        def.reload_secs,
        tick_hz,
    )
}

/// The server's tick rate: its physics world's, which movement steps at, else its gameplay
/// clock's.
pub(crate) fn tick_hz(world: &World) -> u32 {
    if let Some(physics) = world.resource::<PhysicsWorld>() {
        return physics.desc().tick_hz.max(1);
    }
    let dt = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt;
    if dt.is_finite() && dt > 0.0 {
        (1.0 / dt).round() as u32
    } else {
        60
    }
}

/// The server tick being simulated: netcode's `ServerInputs::tick`, the tick the host passes to
/// the anti-cheat server and its events carry (ACHT-02, C1). A world with no netcode server (a
/// test driving the schedule itself) falls back to the gameplay clock's tick.
pub(crate) fn server_tick(world: &World) -> u64 {
    match world.resource::<ServerInputs>() {
        Some(inputs) => inputs.tick,
        None => world
            .resource::<GameplayClock>()
            .map_or(0, |clock| clock.tick),
    }
}

/// The server's `gameplay_net.publish_limits`: refills [`ValidationLimits`] when the tick rate,
/// the library or the default params changed, and each networked pawn's [`NetValidation`] when
/// its own `MovementParams` changed, at the server tick ([`server_tick`]). A decrease holds the
/// previous envelope for the movement's stop time. It allocates only on a change.
pub(crate) fn publish_limits(world: &mut World) {
    refresh(world);
}

fn refresh(world: &mut World) {
    let hz = tick_hz(world);
    let tick = server_tick(world);
    let defaults = world.resource::<NetPawnParams>().map(|p| envelopes(&p.0));
    let mut limits = world
        .remove_resource::<ValidationLimits>()
        .unwrap_or_else(|| ValidationLimits::new(hz));
    limits.set_tick_hz(hz);
    if let Some(defaults) = defaults {
        let same = defaults.iter().all(|(m, e)| limits.movement(*m) == Some(e));
        if !same {
            limits.set_movement(&defaults);
        }
    }
    if let Some(library) = world.resource::<WeaponLibrary>() {
        let same = limits.weapons().count() == library.len()
            && library
                .iter()
                .all(|(id, def)| limits.fire(id.0) == Some(&fire_limits(def, hz)));
        if !same {
            let fire: Vec<(u32, FireLimits)> = library
                .iter()
                .map(|(id, def)| (id.0, fire_limits(def, hz)))
                .collect();
            limits.set_fire(&fire);
        }
    }
    world.insert_resource(limits);
    let pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    for pawn in pawns {
        let Some(params) = world.get::<MovementParams>(pawn) else {
            continue;
        };
        let now = envelopes(params);
        let hold = (f64::from(params.stop_time.max(0.0)) * f64::from(hz)).ceil() as u64 + 1;
        match world.get_mut::<NetValidation>(pawn) {
            Some(v) => {
                v.update(&now, tick, hold);
            }
            None => {
                let _ = world.insert(pawn, NetValidation::new(&now, tick));
            }
        }
    }
}

/// Whether every movement mode and every weapon in the server's library has limits. A match
/// start fails closed on an error; it refills first, so it holds at the moment it is asked.
pub fn validation_coverage(world: &mut World) -> Result<(), MissingLimits> {
    refresh(world);
    let weapons: Vec<u32> = world
        .resource::<WeaponLibrary>()
        .map(|l| l.iter().map(|(id, _)| id.0).collect())
        .unwrap_or_default();
    let modes = MODES.map(mode_code);
    match world.resource::<ValidationLimits>() {
        Some(limits) => limits.check_coverage(&modes, &weapons),
        None => Err(MissingLimits {
            modes: modes.to_vec(),
            weapons,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_has_a_distinct_code() {
        let mut codes = MODES.map(mode_code).to_vec();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), MODES.len());
        // Exhaustive: a new mode is a compile error here until it is listed in `MODES`.
        for m in MODES {
            match m {
                MovementMode::Walking
                | MovementMode::Sprinting
                | MovementMode::Crouching
                | MovementMode::Sliding
                | MovementMode::Falling
                | MovementMode::Mantling
                | MovementMode::Climbing
                | MovementMode::Ladder
                | MovementMode::External
                | MovementMode::Swimming
                | MovementMode::Diving => {}
            }
        }
    }

    #[test]
    fn envelopes_follow_the_params() {
        let p = MovementParams::default();
        let sprint = envelope(&p, MovementMode::Sprinting);
        assert_eq!(sprint.max_horizontal_mps, p.sprint_speed);
        assert_eq!(sprint.max_down_mps, p.max_fall_speed);
        // The faster of accelerating (0.1 s) and braking (0.08 s), or turning round.
        let accel = (p.sprint_speed / p.stop_time).max(2.0 * p.sprint_speed / p.turn_time);
        assert_eq!(sprint.max_accel_mps2, accel);
        assert!(envelope(&p, MovementMode::Falling).max_horizontal_mps >= p.sprint_speed);
        assert_eq!(
            envelope(&p, MovementMode::External),
            MovementEnvelope::UNBOUNDED
        );
        let mut fast = p.clone();
        fast.sprint_speed *= 1.5;
        assert_eq!(
            envelope(&fast, MovementMode::Sprinting).max_horizontal_mps,
            p.sprint_speed * 1.5
        );
    }
}
