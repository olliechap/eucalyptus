//! Visual smoothing of corrections (NETC-04).
//!
//! The simulation snaps to the server's correction at once; only the drawn pose eases. A
//! correction adds the move it made, reversed, to the entity's [`NetVisualOffset`], so the drawn
//! pose is unchanged on the frame of the correction; the offset then decays toward zero with a
//! half-life. A correction under `ignore_below_m` adds nothing, and one over `snap_distance_m`
//! (a teleport or respawn) clears the offset so the drawn pose snaps too. Entities carrying
//! [`NoVisualSmoothing`] (camera-attached weapons) never get an offset.

use euc_ecs::{Component, Entity, With, World};
use euc_math::{DVec3, Quat, WorldPos};

use crate::VisualError;

/// How corrections are smoothed: `netcode.smoothing_half_life_ms` and `netcode.snap_distance_m`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmoothingConfig {
    /// Half-life of the visual offset; 0 turns smoothing off (every correction snaps).
    pub half_life_ms: u32,
    /// A correction moving more than this snaps instead of easing.
    pub snap_distance_m: f32,
    /// A correction moving less than this is not drawn at all.
    pub ignore_below_m: f32,
}

impl Default for SmoothingConfig {
    fn default() -> Self {
        Self {
            half_life_ms: 50,
            snap_distance_m: 2.0,
            ignore_below_m: 0.001,
        }
    }
}

/// Render-only offset from the simulated pose to the drawn one, decaying toward zero. Nothing in
/// the simulation reads it; the transform extraction draws `render(position, rotation)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetVisualOffset {
    pub translation: euc_math::Vec3,
    /// Applied before the simulated rotation: drawn = `rotation · simulated`.
    pub rotation: Quat,
    pub half_life_s: f32,
}

impl Component for NetVisualOffset {}

impl Default for NetVisualOffset {
    fn default() -> Self {
        Self {
            translation: euc_math::Vec3::ZERO,
            rotation: Quat::IDENTITY,
            half_life_s: 0.05,
        }
    }
}

/// Marks an entity whose corrections are never smoothed (camera-attached weapons).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoVisualSmoothing;

impl Component for NoVisualSmoothing {}

/// Below this the offset is zero.
const SETTLED_M: f32 = 1e-4;
const SETTLED_ROT: f32 = 1e-6;

fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// `a · b`, normalised.
pub(crate) fn compose(a: Quat, b: Quat) -> Quat {
    normalize(quat_mul(a, b))
}

fn normalize(q: Quat) -> Quat {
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

/// `t` of the way from identity to `q`, normalised (nlerp on the short arc).
fn toward(q: Quat, t: f32) -> Quat {
    let q = if q.w < 0.0 {
        Quat {
            x: -q.x,
            y: -q.y,
            z: -q.z,
            w: -q.w,
        }
    } else {
        q
    };
    normalize(Quat {
        x: q.x * t,
        y: q.y * t,
        z: q.z * t,
        w: 1.0 + (q.w - 1.0) * t,
    })
}

fn rotation_settled(q: Quat) -> bool {
    q.x * q.x + q.y * q.y + q.z * q.z <= SETTLED_ROT
}

impl NetVisualOffset {
    /// Adds a correction `error` (the new pose minus the old). Returns false when it snapped.
    pub fn add(&mut self, error: &VisualError, config: &SmoothingConfig) -> bool {
        let moved = error.translation.length();
        if config.half_life_ms == 0 || moved > config.snap_distance_m {
            *self = Self {
                half_life_s: self.half_life_s,
                ..Self::default()
            };
            return false;
        }
        if moved >= config.ignore_below_m {
            self.translation = self.translation - error.translation;
        }
        if !rotation_settled(error.rotation) {
            self.rotation = normalize(quat_mul(self.rotation, error.rotation.inverse()));
        }
        true
    }

    /// Decays the offset over `dt_s` seconds of render time.
    pub fn decay(&mut self, dt_s: f32) {
        let keep = if self.half_life_s > 0.0 {
            0.5f32.powf(dt_s.max(0.0) / self.half_life_s)
        } else {
            0.0
        };
        self.translation = self.translation * keep;
        self.rotation = toward(self.rotation, keep);
        if self.translation.length() < SETTLED_M {
            self.translation = euc_math::Vec3::ZERO;
        }
        if rotation_settled(self.rotation) {
            self.rotation = Quat::IDENTITY;
        }
    }

    pub fn is_settled(&self) -> bool {
        self.translation == euc_math::Vec3::ZERO && self.rotation == Quat::IDENTITY
    }

    /// The drawn pose for a simulated one.
    pub fn render(&self, position: WorldPos, rotation: Quat) -> (WorldPos, Quat) {
        let t = self.translation;
        (
            WorldPos(DVec3::new(
                position.0.x + f64::from(t.x),
                position.0.y + f64::from(t.y),
                position.0.z + f64::from(t.z),
            )),
            normalize(quat_mul(self.rotation, rotation)),
        )
    }
}

/// Decays every [`NetVisualOffset`] by one render frame of `dt_s` seconds, and removes settled
/// ones. Runs on the render clock, never in prediction or re-simulation.
pub fn decay_visual_offsets(world: &mut World, dt_s: f32) {
    let mut holders: Vec<Entity> = world
        .query_filtered::<Entity, With<NetVisualOffset>>()
        .iter(world)
        .collect();
    holders.sort_unstable_by_key(|e| e.to_bits());
    for e in holders {
        let Some(mut offset) = world.get::<NetVisualOffset>(e).copied() else {
            continue;
        };
        offset.decay(dt_s);
        if offset.is_settled() {
            let _ = world.remove::<NetVisualOffset>(e);
        } else {
            let _ = world.insert(e, offset);
        }
    }
}

/// Adds `error` to `entity`'s offset, unless it carries [`NoVisualSmoothing`].
pub(crate) fn smooth(
    world: &mut World,
    entity: Entity,
    error: &VisualError,
    config: &SmoothingConfig,
) {
    if world.get::<NoVisualSmoothing>(entity).is_some() {
        return;
    }
    let mut offset = world
        .get::<NetVisualOffset>(entity)
        .copied()
        .unwrap_or(NetVisualOffset {
            half_life_s: config.half_life_ms as f32 / 1000.0,
            ..NetVisualOffset::default()
        });
    offset.half_life_s = config.half_life_ms as f32 / 1000.0;
    offset.add(error, config);
    if offset.is_settled() {
        let _ = world.remove::<NetVisualOffset>(entity);
    } else {
        let _ = world.insert(entity, offset);
    }
}
