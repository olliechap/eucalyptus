//! Replicated smoke (GAME-32): a [`SightBlocker`]'s spawn data goes to clients once, losslessly,
//! and each side computes the volume of a tick with `euc_gameplay::smoke_volume`, so a client's
//! volume at a tick is the server's bit for bit. The volume's size is never sent.

use euc_ecs::{Component, Entity, World};
use euc_gameplay::{
    follow_sight_blocker, spawn_sight_blocker, GameplayError, SightBlocker, SmokeShape, SmokeSpawn,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_replication::{NetClass, NetReplicate, Replicated};
use euc_transport::NetCodec;

/// A client's world system that gives each replicated smoke entity its [`SightBlocker`].
pub const FOLLOW_SIGHT_BLOCKERS: &str = "gameplay_net.follow_sight_blockers";

/// A [`SmokeSpawn`] on the wire, every field at full precision (the centre as `f64` bits), so a
/// client decodes exactly the server's spawn. Set once by [`make_networked_smoke`].
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetSightBlocker {
    /// The centre's `f64` bits, as `i64` (reflection has no `u64`).
    pub centre_x: i64,
    pub centre_y: i64,
    pub centre_z: i64,
    /// 0 a sphere (`size_x` its radius), 1 a box (`size` its half extents, `rot` its rotation).
    pub shape: u8,
    pub size_x: f32,
    pub size_y: f32,
    pub size_z: f32,
    pub rot_x: f32,
    pub rot_y: f32,
    pub rot_z: f32,
    pub rot_w: f32,
    pub core_depth: f32,
    /// As `i64` (reflection has no `u64`); a tick never reaches 2^63.
    pub start_tick: i64,
    pub grow_ticks: u32,
    pub hold_ticks: u32,
    pub fade_ticks: u32,
}

impl Component for NetSightBlocker {}

impl NetSightBlocker {
    pub fn capture(s: &SmokeSpawn) -> Self {
        let (shape, size, rot) = match s.shape {
            SmokeShape::Sphere { radius } => (0, Vec3::new(radius, 0.0, 0.0), Quat::IDENTITY),
            SmokeShape::Box {
                half_extents,
                rotation,
            } => (1, half_extents, rotation),
        };
        Self {
            centre_x: s.centre.0.x.to_bits() as i64,
            centre_y: s.centre.0.y.to_bits() as i64,
            centre_z: s.centre.0.z.to_bits() as i64,
            shape,
            size_x: size.x,
            size_y: size.y,
            size_z: size.z,
            rot_x: rot.x,
            rot_y: rot.y,
            rot_z: rot.z,
            rot_w: rot.w,
            core_depth: s.core_depth,
            start_tick: s.start_tick as i64,
            grow_ticks: s.grow_ticks,
            hold_ticks: s.hold_ticks,
            fade_ticks: s.fade_ticks,
        }
    }

    /// The spawn it carries; `None` for an unknown shape, a negative start tick or a volume
    /// that fails `SightVolume::is_valid` (GAME-47).
    pub fn spawn(&self) -> Option<SmokeSpawn> {
        let shape = match self.shape {
            0 => SmokeShape::Sphere {
                radius: self.size_x,
            },
            1 => SmokeShape::Box {
                half_extents: Vec3::new(self.size_x, self.size_y, self.size_z),
                rotation: Quat {
                    x: self.rot_x,
                    y: self.rot_y,
                    z: self.rot_z,
                    w: self.rot_w,
                },
            },
            _ => return None,
        };
        Some(SmokeSpawn {
            centre: WorldPos(DVec3::new(
                f64::from_bits(self.centre_x as u64),
                f64::from_bits(self.centre_y as u64),
                f64::from_bits(self.centre_z as u64),
            )),
            shape,
            core_depth: self.core_depth,
            start_tick: u64::try_from(self.start_tick).ok()?,
            grow_ticks: self.grow_ticks,
            hold_ticks: self.hold_ticks,
            fade_ticks: self.fade_ticks,
        })
        .filter(SmokeSpawn::is_valid)
    }
}

/// Spawns networked smoke on the server: [`spawn_sight_blocker`] gives `entity` its
/// [`SightBlocker`] for `spawn` (refused past the cap, VFX-25), then it is replicated as `class`.
/// The spawn goes once; every client computes the volume of each tick itself. A refused spawn
/// adds nothing and returns the refusal.
pub fn make_networked_smoke(
    world: &mut World,
    entity: Entity,
    spawn: SmokeSpawn,
    class: NetClass,
) -> Result<(), GameplayError> {
    spawn_sight_blocker(world, entity, spawn)?;
    let replicate = NetReplicate {
        class,
        template: None,
    };
    world
        .insert(entity, NetSightBlocker::capture(&spawn))
        .map_err(|_| GameplayError::NoEntity(entity))?;
    world
        .insert(entity, replicate)
        .map_err(|_| GameplayError::NoEntity(entity))?;
    Ok(())
}

/// A client's `gameplay_net.follow_sight_blockers`: a replicated smoke entity gets (or keeps) the
/// [`SightBlocker`] its spawn data names.
pub(crate) fn follow_sight_blockers(world: &mut World) {
    let mut smokes: Vec<(Entity, NetSightBlocker)> = world
        .query::<(Entity, &NetSightBlocker)>()
        .iter(world)
        .map(|(e, n)| (e, *n))
        .collect();
    smokes.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, net) in smokes {
        let Some(spawn) = net.spawn() else {
            continue;
        };
        if world.get::<SightBlocker>(e).map(|b| *b.spawn()) != Some(spawn) {
            let _ = follow_sight_blocker(world, e, spawn);
        }
    }
}
