//! Pooled impact decals (VFX-08): bullet holes, scorch and the like, placed on a surface by
//! point and normal and drawn by materials' decal table ([`euc_materials::Decals`]).
//!
//! A [`DecalPool`] holds at most `capacity` decals (`vfx.decal_pool`). When it is nearly full
//! the oldest start to fade, and a spawn into a full pool reuses the oldest at once, so the
//! pool never grows and never stops taking new marks. A [`DecalSet`] is the marks one kind of
//! impact leaves; a spawn picks one by its seed and turns it about the normal, so a burst of
//! hits does not repeat one mark. Whether a decal may change a surface's normals is the
//! surface's choice ([`euc_materials::DecalReceiver`]), which the decal pass keeps.

use std::collections::VecDeque;

use euc_materials::{DecalDesc, DecalError, DecalId, Decals, DEFAULT_ANGLE_FADE};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::MaterialId;

use crate::VfxSeed;

/// Default for `vfx.decal_pool`.
pub const DEFAULT_DECAL_POOL: u32 = 8192;

/// Seconds a decal takes to fade out when the pool retires it or its lifetime ends.
pub const DECAL_FADE_S: f32 = 0.5;

/// One mark a [`DecalSet`] can leave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalVariant {
    /// A Decal-domain material instance.
    pub material: MaterialId,
    /// Box extents in metres: width and height on the surface, then depth along the normal.
    pub size_m: Vec3,
    /// Lower draws first.
    pub sort: i8,
    /// As [`DecalDesc::angle_fade`].
    pub angle_fade: [f32; 2],
    /// Seconds after which the decal fades out by itself; `None` keeps it until the pool
    /// needs its place.
    pub fade_start_s: Option<f32>,
}

impl DecalVariant {
    /// A `size_m` box with sort 0, the default angle fade and no lifetime.
    pub fn new(material: MaterialId, size_m: Vec3) -> Self {
        Self {
            material,
            size_m,
            sort: 0,
            angle_fade: DEFAULT_ANGLE_FADE,
            fade_start_s: None,
        }
    }
}

/// The marks one kind of impact leaves; a spawn picks one by its seed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecalSet {
    pub variants: Vec<DecalVariant>,
    /// Turn each mark by a random angle about the surface normal.
    pub random_roll: bool,
}

impl DecalSet {
    pub fn one(variant: DecalVariant) -> Self {
        Self {
            variants: vec![variant],
            random_roll: true,
        }
    }
}

/// What the pool has done since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecalPoolStats {
    pub live: u32,
    pub spawned: u64,
    /// Spawns that took the place of the oldest decal at once, as the pool was full.
    pub recycled: u64,
    /// Decals that faded out, by age in a nearly full pool or by their own lifetime.
    pub faded: u64,
}

#[derive(Clone, Copy, Debug)]
struct Live {
    id: DecalId,
    spawned_s: f64,
    fade_start_s: Option<f32>,
    /// When the pool began fading it to make room.
    retired_s: Option<f64>,
    fade: f32,
}

/// Impact decals within a budget, oldest out first.
pub struct DecalPool {
    decals: Decals,
    capacity: usize,
    fade_s: f32,
    /// Oldest first.
    live: VecDeque<Live>,
    now_s: f64,
    stats: DecalPoolStats,
}

impl DecalPool {
    /// A pool of `capacity` decals (at least 1) over `decals`, the table materials draws.
    pub fn new(decals: Decals, capacity: u32) -> Self {
        Self {
            decals,
            capacity: capacity.max(1) as usize,
            fade_s: DECAL_FADE_S,
            live: VecDeque::new(),
            now_s: 0.0,
            stats: DecalPoolStats::default(),
        }
    }

    /// A pool of `vfx.decal_pool` decals ([`crate::VfxSettings::decal_pool`]). The setting is
    /// read when the pool is made; a game makes a new pool to apply a change.
    pub fn from_settings(decals: Decals, settings: &crate::VfxSettings) -> Self {
        Self::new(decals, settings.decal_pool)
    }

    pub fn capacity(&self) -> u32 {
        self.capacity as u32
    }

    /// Decals beyond this count start fading, oldest first: 15/16 of the capacity, so a pool
    /// under steady fire fades its oldest marks rather than popping them.
    pub fn soft_limit(&self) -> usize {
        self.capacity - self.capacity / 16
    }

    /// Leaves a mark from `set` on the surface at `position` facing `normal`. In a full pool
    /// the oldest decal goes at once. Fails on an empty set, a zero normal or a variant the
    /// decal table refuses.
    pub fn spawn(
        &mut self,
        set: &DecalSet,
        position: WorldPos,
        normal: Vec3,
        seed: VfxSeed,
    ) -> Result<DecalId, DecalError> {
        self.spawn_scaled(set, position, normal, seed, 1.0)
    }

    /// [`Self::spawn`] with the variant's box scaled by `scale` (an impact's energy).
    pub fn spawn_scaled(
        &mut self,
        set: &DecalSet,
        position: WorldPos,
        normal: Vec3,
        seed: VfxSeed,
        scale: f32,
    ) -> Result<DecalId, DecalError> {
        let mut desc = place(set, position, normal, seed)?;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(DecalError::Invalid(
                "the scale is not positive and finite".into(),
            ));
        }
        desc.size_m = desc.size_m * scale;
        let fade_start_s = set.variants[pick(set, seed)].fade_start_s;
        if self.live.len() >= self.capacity
            && let Some(oldest) = self.live.pop_front()
        {
            let _ = self.decals.remove(oldest.id);
            self.stats.recycled += 1;
        }
        let id = self.decals.add(desc)?;
        self.live.push_back(Live {
            id,
            spawned_s: self.now_s,
            fade_start_s,
            retired_s: None,
            fade: 1.0,
        });
        self.stats.spawned += 1;
        self.retire();
        Ok(id)
    }

    /// Advances the pool's clock by `dt_s`: retiring decals and those past their lifetime
    /// fade, and are removed once faded.
    pub fn update(&mut self, dt_s: f32) {
        self.now_s += f64::from(dt_s.max(0.0));
        let (now, fade_s) = (self.now_s, f64::from(self.fade_s));
        let decals = &self.decals;
        let mut faded = 0;
        self.live.retain_mut(|live| {
            let mut fade = 1.0f64;
            if let Some(start) = live.fade_start_s {
                let since = now - live.spawned_s - f64::from(start);
                fade = fade.min(1.0 - since / fade_s);
            }
            if let Some(retired) = live.retired_s {
                fade = fade.min(1.0 - (now - retired) / fade_s);
            }
            if fade <= 0.0 {
                let _ = decals.remove(live.id);
                faded += 1;
                return false;
            }
            let fade = fade.min(1.0) as f32;
            if fade != live.fade {
                live.fade = fade;
                let _ = decals.set_fade(live.id, fade);
            }
            true
        });
        self.stats.faded += faded;
        self.retire();
    }

    /// Starts fading the oldest decals beyond the soft limit.
    fn retire(&mut self) {
        let excess = self.live.len().saturating_sub(self.soft_limit());
        for live in self.live.iter_mut().take(excess) {
            live.retired_s.get_or_insert(self.now_s);
        }
    }

    /// Removes every decal the pool placed.
    pub fn clear(&mut self) {
        for live in self.live.drain(..) {
            let _ = self.decals.remove(live.id);
        }
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// The pool's decals, oldest first.
    pub fn ids(&self) -> impl Iterator<Item = DecalId> + '_ {
        self.live.iter().map(|live| live.id)
    }

    pub fn stats(&self) -> DecalPoolStats {
        DecalPoolStats {
            live: self.live.len() as u32,
            ..self.stats
        }
    }
}

impl Drop for DecalPool {
    fn drop(&mut self) {
        self.clear();
    }
}

/// splitmix64: the seed's stream of well-mixed words.
fn mix(seed: u64, stream: u64) -> u64 {
    let mut z = seed
        .wrapping_add(stream.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn pick(set: &DecalSet, seed: VfxSeed) -> usize {
    (mix(seed.0, 0) % set.variants.len().max(1) as u64) as usize
}

/// The decal a spawn places: the seed's variant, its box centred on `position` with local +Z
/// along `normal` (so it projects into the surface), turned about the normal when the set
/// rolls.
pub fn place(
    set: &DecalSet,
    position: WorldPos,
    normal: Vec3,
    seed: VfxSeed,
) -> Result<DecalDesc, DecalError> {
    if set.variants.is_empty() {
        return Err(DecalError::Invalid("the decal set has no variants".into()));
    }
    let n = normal.normalize_or_zero();
    if n.length() < 0.5 || !(n.x.is_finite() && n.y.is_finite() && n.z.is_finite()) {
        return Err(DecalError::Invalid(
            "the normal is zero or not finite".into(),
        ));
    }
    let variant = set.variants[pick(set, seed)];
    let roll = if set.random_roll {
        let unit = (mix(seed.0, 1) >> 40) as f32 / (1u64 << 24) as f32;
        Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), unit * std::f32::consts::TAU)
    } else {
        Quat::IDENTITY
    };
    let mut desc = DecalDesc::new(variant.material, position, mul(arc_from_z(n), roll));
    desc.size_m = variant.size_m;
    desc.sort = variant.sort;
    desc.angle_fade = variant.angle_fade;
    Ok(desc)
}

/// The shortest rotation taking +Z to the unit vector `n`.
pub(crate) fn arc_from_z(n: Vec3) -> Quat {
    if n.z < -0.999_999 {
        // Opposite: half a turn about X.
        return Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::PI);
    }
    // q = (z × n, 1 + z·n), normalised.
    let (x, y, w) = (-n.y, n.x, 1.0 + n.z);
    let len = (x * x + y * y + w * w).sqrt();
    Quat {
        x: x / len,
        y: y / len,
        z: 0.0,
        w: w / len,
    }
}

fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(variants: usize) -> DecalSet {
        DecalSet {
            variants: (0..variants)
                .map(|i| DecalVariant::new(MaterialId(10 + i as u32), Vec3::new(0.2, 0.2, 0.1)))
                .collect(),
            random_roll: true,
        }
    }

    fn floor(pool: &mut DecalPool, seed: u64) -> DecalId {
        let p = WorldPos(euc_math::DVec3::new(seed as f64 * 0.01, 0.0, 0.0));
        pool.spawn(&set(3), p, Vec3::new(0.0, 1.0, 0.0), VfxSeed(seed))
            .unwrap()
    }

    #[test]
    fn pool_recycles_oldest() {
        let decals = Decals::new();
        let mut pool = DecalPool::new(decals.clone(), 4);
        let ids: Vec<DecalId> = (0..6).map(|s| floor(&mut pool, s)).collect();
        assert_eq!(decals.len(), 4);
        assert!(decals.get(ids[0]).is_none() && decals.get(ids[1]).is_none());
        assert!(ids[2..].iter().all(|id| decals.get(*id).is_some()));
        assert_eq!(pool.ids().collect::<Vec<_>>(), ids[2..]);
        let stats = pool.stats();
        assert_eq!((stats.live, stats.spawned, stats.recycled), (4, 6, 2));
    }

    #[test]
    fn a_nearly_full_pool_fades_its_oldest() {
        let decals = Decals::new();
        let mut pool = DecalPool::new(decals.clone(), 32);
        assert_eq!(pool.soft_limit(), 30);
        let ids: Vec<DecalId> = (0..32).map(|s| floor(&mut pool, s)).collect();
        pool.update(DECAL_FADE_S * 0.5);
        for (i, id) in ids.iter().enumerate() {
            let fade = decals.get(*id).unwrap().fade;
            let want = if i < 2 { 0.5 } else { 1.0 };
            assert!((fade - want).abs() < 1e-5, "decal {i}: fade {fade}");
        }
        pool.update(DECAL_FADE_S * 0.6);
        assert_eq!(decals.len(), 30);
        assert!(decals.get(ids[0]).is_none() && decals.get(ids[2]).is_some());
        assert_eq!(pool.stats().faded, 2);
        assert_eq!(pool.stats().recycled, 0);
    }

    #[test]
    fn a_variant_with_a_lifetime_fades_by_itself() {
        let decals = Decals::new();
        let mut pool = DecalPool::new(decals.clone(), 64);
        let mut short = DecalVariant::new(MaterialId(1), Vec3::ONE);
        short.fade_start_s = Some(1.0);
        let up = Vec3::new(0.0, 1.0, 0.0);
        let id = pool
            .spawn(&DecalSet::one(short), WorldPos::ORIGIN, up, VfxSeed(1))
            .unwrap();
        let keep = pool
            .spawn(&set(1), WorldPos::ORIGIN, up, VfxSeed(2))
            .unwrap();
        pool.update(1.0 + DECAL_FADE_S * 0.25);
        assert!((decals.get(id).unwrap().fade - 0.75).abs() < 1e-4);
        pool.update(DECAL_FADE_S);
        assert!(decals.get(id).is_none());
        assert_eq!(decals.get(keep).unwrap().fade, 1.0);
    }

    #[test]
    fn pool_is_stable_over_ten_thousand_spawns() {
        let decals = Decals::new();
        let mut pool = DecalPool::new(decals.clone(), 1024);
        for seed in 0..10_000u64 {
            let id = floor(&mut pool, seed);
            // The table's slots never grow past the pool.
            assert!(id.index < 1024, "slot {} at spawn {seed}", id.index);
            if seed % 7 == 0 {
                pool.update(1.0 / 60.0);
            }
            assert!(pool.len() <= 1024 && decals.len() == pool.len());
        }
        let stats = pool.stats();
        assert_eq!(stats.spawned, 10_000);
        assert_eq!(
            stats.spawned,
            stats.live as u64 + stats.recycled + stats.faded
        );
        drop(pool);
        assert!(decals.is_empty());
    }

    #[test]
    fn placement_faces_the_normal_and_follows_the_seed() {
        let normals = [
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.6, 0.0, 0.8),
        ];
        for n in normals {
            for seed in 0..8 {
                let d = place(&set(3), WorldPos::ORIGIN, n, VfxSeed(seed)).unwrap();
                assert!(d.rotation.is_normalized());
                let z = d.rotation.rotate(Vec3::new(0.0, 0.0, 1.0));
                assert!(
                    (z - n).length() < 1e-4,
                    "{n:?} seed {seed}: +Z goes to {z:?}"
                );
                assert_eq!(
                    d,
                    place(&set(3), WorldPos::ORIGIN, n, VfxSeed(seed)).unwrap()
                );
            }
        }
        let picked: std::collections::BTreeSet<u32> = (0..64)
            .map(|s| {
                place(&set(3), WorldPos::ORIGIN, normals[0], VfxSeed(s))
                    .unwrap()
                    .material
                    .0
            })
            .collect();
        assert_eq!(picked.len(), 3, "every variant is picked");
        assert!(place(
            &DecalSet::default(),
            WorldPos::ORIGIN,
            normals[0],
            VfxSeed(0)
        )
        .is_err());
        assert!(place(&set(1), WorldPos::ORIGIN, Vec3::ZERO, VfxSeed(0)).is_err());
    }
}
