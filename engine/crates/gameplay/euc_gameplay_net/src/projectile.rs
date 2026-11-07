//! Networked projectiles (GAME-39): a projectile weapon's projectiles are predicted entities,
//! spawned through NETC-14's `PredictionContext::spawn` under the shot's [`PredictionKey`].
//!
//! - The weapon step launches them on both sides, one per pellet of each shot, keyed
//!   `PredictionKey::shot(input_tick, weapon_slot, index)` where `index` counts the tick's
//!   pellets. On the server the spawn carries the key (`SpawnKey`), the weapon's `Owner` and
//!   `NetReplicate`; on the owner's client it is a local predicted spawn that the server's
//!   entity under the same key replaces (`ReconcileReport::spawns_matched`), and that expires
//!   when the server never spawns it (a rejected shot).
//! - [`NetProjectile`] is the predicted pose carrier, for everyone; [`NetProjectileSpec`] (set at
//!   spawn) says which weapon's which shot it is. The flight state the wire does not carry
//!   (gravity, drag, radius, the distance flown) is the projectile's `ProjectileShot`, set again
//!   at every spawn.
//! - `gameplay_net.projectiles` flies them after the physics step on both sides, in one batched
//!   sweep (`fly_projectiles`, the code `gameplay.projectiles` runs offline). A hit on the server
//!   damages with authority; on a client it is a cosmetic `ShotImpact`, played on a tick's first
//!   prediction. Either side despawns a projectile that hits or expires through
//!   `PredictionContext::despawn`.
//! - Positions and velocities are stored on their codec grid, as the pawn's are.

use std::ops::RangeInclusive;

use euc_ecs::{Component, Entity, World};
use euc_gameplay::ExternalStep;
use euc_gameplay_weapons::{
    fly_projectiles, pellet_line, projectile_impact, projectile_life, projectile_shot,
    ProjectileExpired, ProjectileFate, ProjectileShot, Weapon, WeaponLibrary, WeaponStep,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    hermite, Interpolated, Predicted, PredictedComponent, PredictedPose, PredictionContext,
    VisualError,
};
use euc_physics::WorldTransform;
use euc_reflect::Reflect;
use euc_replication::{NetEntity, NetId, NetReplicate, Replicated};
use euc_transport::NetCodec;

use crate::mirror::on_grid;
use crate::weapon::{PredictionKey, MAX_PELLET};

/// The position fields' codec range: ±1024 m at 21 bits, a power-of-two grid (2^-10 m).
pub const PROJECTILE_POSITION_RANGE: RangeInclusive<f32> = -1024.0..=1024.0 - 1.0 / 1024.0;
/// The velocity fields' codec range: ±512 m/s at 18 bits, a power-of-two grid (2^-8 m/s).
pub const PROJECTILE_VELOCITY_RANGE: RangeInclusive<f32> = -512.0..=512.0 - 1.0 / 256.0;

/// A networked projectile's flight, for everyone, predicted by its shooter's owner: position,
/// velocity, the ticks it has flown and its pellet. The pose carrier for smoothing.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted(pose)]
pub struct NetProjectile {
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub x: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub y: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub z: f32,
    #[net(range = -512.0..=511.99609375, bits = 18)]
    #[predict(tolerance = 0.01)]
    pub vx: f32,
    #[net(range = -512.0..=511.99609375, bits = 18)]
    #[predict(tolerance = 0.01)]
    pub vy: f32,
    #[net(range = -512.0..=511.99609375, bits = 18)]
    #[predict(tolerance = 0.01)]
    pub vz: f32,
    pub age: u32,
    pub pellet: u8,
}

impl Component for NetProjectile {}

/// Which shot a networked projectile is, for everyone: its weapon's def, the weapon as a
/// `NetEntity`, and the shot's sequence number. Set at spawn.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetProjectileSpec {
    pub def: u32,
    pub shooter: NetEntity,
    pub shot_seq: u32,
}

impl Component for NetProjectileSpec {}

fn keep_outside(exact: f32, snapped: f32, range: &RangeInclusive<f32>) -> f32 {
    if range.contains(&exact) {
        snapped
    } else {
        exact
    }
}

impl NetProjectile {
    /// The mirror of `s` after `age` ticks of flight, on the codec's grid; a value outside its
    /// range keeps its exact value.
    pub fn capture(s: &ProjectileShot, age: u32) -> Self {
        let exact = Self {
            x: s.position.0.x as f32,
            y: s.position.0.y as f32,
            z: s.position.0.z as f32,
            vx: s.velocity.x,
            vy: s.velocity.y,
            vz: s.velocity.z,
            age,
            pellet: s.pellet,
        };
        let grid = on_grid(&exact);
        let (p, v) = (&PROJECTILE_POSITION_RANGE, &PROJECTILE_VELOCITY_RANGE);
        Self {
            x: keep_outside(exact.x, grid.x, p),
            y: keep_outside(exact.y, grid.y, p),
            z: keep_outside(exact.z, grid.z, p),
            vx: keep_outside(exact.vx, grid.vx, v),
            vy: keep_outside(exact.vy, grid.vy, v),
            vz: keep_outside(exact.vz, grid.vz, v),
            ..grid
        }
    }

    pub fn position(&self) -> WorldPos {
        WorldPos(DVec3::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.z),
        ))
    }

    pub fn velocity(&self) -> Vec3 {
        Vec3::new(self.vx, self.vy, self.vz)
    }

    /// Writes this mirror's position and velocity into `s`.
    pub fn load_into(&self, s: &mut ProjectileShot) {
        s.position = self.position();
        s.velocity = self.velocity();
        s.pellet = self.pellet;
    }
}

impl PredictedPose for NetProjectile {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, new.y - old.y, new.z - old.z),
            rotation: Quat::IDENTITY,
        }
    }
}

/// Other players' projectiles are drawn between received states (NETC-05): position by Hermite
/// with the velocities at both ends (a curve under gravity), and past the newest state they fly
/// on at their velocity, as far as the extrapolation cap.
impl Interpolated for NetProjectile {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
        let lerp = |x: f32, y: f32| x + (y - x) * t;
        Self {
            x: hermite(a.x, a.vx, b.x, b.vx, t, dt_s),
            y: hermite(a.y, a.vy, b.y, b.vy, t, dt_s),
            z: hermite(a.z, a.vz, b.z, b.vz, t, dt_s),
            vx: lerp(a.vx, b.vx),
            vy: lerp(a.vy, b.vy),
            vz: lerp(a.vz, b.vz),
            ..*a
        }
    }

    fn extrapolate(last: &Self, dt_s: f32) -> Self {
        Self {
            x: last.x + last.vx * dt_s,
            y: last.y + last.vy * dt_s,
            z: last.z + last.vz * dt_s,
            ..*last
        }
    }

    fn pose(&self) -> Option<(WorldPos, Quat)> {
        Some((self.position(), Quat::IDENTITY))
    }
}

/// A client's remote projectiles (another player's, which nothing on this client steps): each
/// gets a `WorldTransform` at its newest server state, the pose it is drawn from (NETC-05).
pub(crate) fn follow_projectiles(world: &mut World) {
    let mut remote: Vec<(Entity, WorldPos)> = world
        .query::<(Entity, &NetProjectile)>()
        .iter(world)
        .filter(|(e, _)| world.get::<Predicted>(*e).is_none())
        .map(|(e, p)| (e, p.position()))
        .collect();
    remote.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, at) in remote {
        let t = WorldTransform::at(at);
        if world.get::<WorldTransform>(e) != Some(&t) {
            let _ = world.insert(e, t);
        }
    }
}

/// Launches the projectiles of `step`'s shots of the networked projectile weapon `weapon` (in
/// `slot`), on either side: one predicted spawn per pellet, keyed by the input tick, the slot
/// and the pellet's index in the tick. On the server each gets `class`'s `NetReplicate`.
pub(crate) fn launch_projectiles(
    world: &mut World,
    cx: &PredictionContext<'_>,
    (weapon, w): (Entity, &Weapon),
    (step, slot): (&WeaponStep, u8),
    library: &WeaponLibrary,
    class: Option<euc_replication::NetClass>,
) {
    let Some(def) = library.get(w.def) else {
        return;
    };
    let Some(shooter) = world.get::<NetId>(weapon).map(|id| id.0) else {
        return;
    };
    let pellets = def.pellets.max(1);
    for (i, shot) in step.shots.iter().enumerate() {
        for pellet in 0..pellets {
            let index = i * usize::from(pellets) + usize::from(pellet);
            // `make_networked_weapon` refuses a weapon that could pass this.
            let Ok(index) = u8::try_from(index) else {
                continue;
            };
            if index > MAX_PELLET {
                continue;
            }
            let Some(line) = pellet_line(world, w, shot, pellet) else {
                continue;
            };
            let Some(mut s) = projectile_shot(
                world,
                (weapon, w.owner),
                w.def,
                (shot.shot_seq, pellet),
                line,
                library,
            ) else {
                continue;
            };
            let key = PredictionKey::shot(cx.tick, slot, index);
            let Some(e) = cx.spawn(world, weapon, key.0) else {
                continue;
            };
            let net = NetProjectile::capture(&s, 0);
            net.load_into(&mut s);
            let _ = world.insert(e, s);
            let _ = world.insert(e, net);
            let _ = world.insert(
                e,
                NetProjectileSpec {
                    def: w.def.0,
                    shooter,
                    shot_seq: shot.shot_seq,
                },
            );
            let _ = world.insert(e, ExternalStep);
            if let Some(class) = class {
                let _ = world.insert(
                    e,
                    NetReplicate {
                        class,
                        template: None,
                    },
                );
            }
        }
    }
}

/// `gameplay_net.projectiles`: one tick of every networked projectile this side steps, after the
/// physics step (see the module docs).
pub(crate) fn step_projectiles(world: &mut World, cx: &PredictionContext<'_>, server: bool) {
    let Some(library) = world.remove_resource::<WeaponLibrary>() else {
        return;
    };
    step_projectiles_with(world, cx, server, &library);
    world.insert_resource(library);
}

fn step_projectiles_with(
    world: &mut World,
    cx: &PredictionContext<'_>,
    server: bool,
    library: &WeaponLibrary,
) {
    let dt = world
        .resource::<euc_gameplay::GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt;
    // On the server every networked projectile; on a client the ones it predicts.
    let mut shots: Vec<(Entity, ProjectileShot)> = world
        .query::<(Entity, &NetProjectile, &ProjectileShot)>()
        .iter(world)
        .filter(|(e, ..)| {
            world.get::<ExternalStep>(*e).is_some()
                && (server || world.get::<Predicted>(*e).is_some())
        })
        .map(|(e, net, s)| {
            let mut s = *s;
            net.load_into(&mut s);
            (e, s)
        })
        .collect();
    if shots.is_empty() {
        return;
    }
    shots.sort_unstable_by_key(|(e, _)| e.to_bits());
    let mut ages = Vec::with_capacity(shots.len());
    for (e, s) in &mut shots {
        let age = world.get::<NetProjectile>(*e).map_or(0, |n| n.age);
        let life = projectile_life(world, s.def, library).unwrap_or(1);
        s.ticks_left = life.saturating_sub(age).max(1);
        ages.push(age);
    }
    let mut fates = Vec::with_capacity(shots.len());
    fly_projectiles(world, dt, &shots, &mut fates);
    let cosmetic = server || cx.first_time_predicted;
    for (((e, s), fate), age) in shots.into_iter().zip(fates).zip(ages) {
        match fate {
            ProjectileFate::Flying(mut next) => {
                let net = NetProjectile::capture(&next, age.saturating_add(1));
                net.load_into(&mut next);
                let _ = world.insert(e, net);
                let _ = world.insert(e, next);
            }
            ProjectileFate::Hit { hit, dir, distance } => {
                if cosmetic {
                    projectile_impact(world, library, &s, (&hit, dir, distance), server);
                }
                cx.despawn(world, e);
            }
            ProjectileFate::Expired { position } => {
                if cosmetic {
                    world.send_event(ProjectileExpired {
                        projectile: e,
                        position,
                        weapon: s.weapon,
                        shot_seq: s.shot_seq,
                    });
                }
                cx.despawn(world, e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codec_ranges_match_their_constants() {
        let top = NetProjectile {
            x: 2000.0,
            y: -2000.0,
            z: 0.0,
            vx: 900.0,
            vy: -900.0,
            vz: 0.0,
            age: 0,
            pellet: 0,
        };
        let g = on_grid(&top);
        assert_eq!(g.x, *PROJECTILE_POSITION_RANGE.end());
        assert_eq!(g.y, *PROJECTILE_POSITION_RANGE.start());
        assert_eq!(g.vx, *PROJECTILE_VELOCITY_RANGE.end());
        assert_eq!(g.vy, *PROJECTILE_VELOCITY_RANGE.start());
    }

    #[test]
    fn a_projectile_round_trips_on_its_grid() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let nobody = world.spawn();
        let s = ProjectileShot {
            weapon: nobody,
            owner: nobody,
            def: euc_gameplay_weapons::WeaponId(0),
            shot_seq: 3,
            pellet: 5,
            position: WorldPos(DVec3::new(12.345_678, -0.5, 700.0)),
            velocity: Vec3::new(80.123, -3.3, 0.0),
            radius: 0.1,
            gravity: Vec3::ZERO,
            drag: 0.0,
            ticks_left: 10,
            travelled: 0.0,
        };
        let net = NetProjectile::capture(&s, 7);
        assert_eq!(on_grid(&net), net, "stored on the grid");
        assert_eq!((net.age, net.pellet, net.vz), (7, 5, 0.0));
        let mut back = s;
        net.load_into(&mut back);
        assert_eq!(NetProjectile::capture(&back, 7), net);
        assert!(NetProjectile::matches(&net, &NetProjectile::capture(&s, 7)));
    }
}
