//! Cover points (BEH-06): cooked from the navmesh's wall edges where collision stands tall enough
//! to hide behind, indexed by cell, and claimed by one brain at a time.
//!
//! A cover point is where to stand (on the navmesh, already an agent radius off the wall), the
//! way the cover faces (from that spot towards the wall), whether it hides a crouching body
//! (`Low`) or a standing one (`High`), and which sides a brain can lean out of.

use std::collections::BTreeMap;

use euc_ecs::Entity;
use euc_math::{Vec3, WorldPos};
use euc_nav::{NavLayer, NavMesh};
use euc_physics::{QueryFilter, Ray, SceneQuery};

use crate::BehaviorError;

/// Version of the `.mcover` bytes.
pub const COVER_FORMAT_VERSION: u32 = 1;
const COVER_MAGIC: &[u8; 4] = b"ECOV";
/// Edge length of the index's cells.
pub const COVER_CELL_M: f64 = 8.0;

/// Handle of a cover point in a [`CoverIndex`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoverPointId(pub u32);

/// How much of a body the cover hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CoverHeight {
    /// At least `low_m` tall: hides a crouching body, and a brain can fire over it.
    Low,
    /// At least `high_m` tall: hides a standing body; a brain leans out to fire.
    High,
}

/// One place to take cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverPoint {
    pub pos: WorldPos,
    /// Unit, horizontal, from the standing spot towards the cover.
    pub facing: Vec3,
    pub height: CoverHeight,
    /// The cover ends within a lean to the left (looking along `facing`).
    pub lean_left: bool,
    pub lean_right: bool,
}

impl CoverPoint {
    /// The left of `facing`, horizontal.
    pub fn left(&self) -> Vec3 {
        Vec3::new(self.facing.z, 0.0, -self.facing.x)
    }

    /// How well it shields against a threat at `from`: 1 when the threat is straight ahead of
    /// the cover, 0 side-on, -1 behind it.
    pub fn protection(&self, from: WorldPos) -> f32 {
        let d = from.relative_to(self.pos);
        let flat = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        if flat == Vec3::ZERO {
            return 0.0;
        }
        flat.dot(self.facing)
    }
}

/// How cover is cooked from a navmesh and collision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverCookConfig {
    pub layer: NavLayer,
    /// Spacing of cover points along a wall.
    pub spacing_m: f32,
    /// Shortest collision that counts as low cover (the spec's 0.9 m).
    pub low_m: f32,
    /// Shortest that counts as high cover (the spec's 1.6 m).
    pub high_m: f32,
    /// How far past the navmesh edge the collision may start.
    pub reach_m: f32,
    /// How far to the side a brain leans out.
    pub lean_m: f32,
}

impl Default for CoverCookConfig {
    fn default() -> Self {
        Self {
            layer: NavLayer(0),
            spacing_m: 1.5,
            low_m: 0.9,
            high_m: 1.6,
            reach_m: 0.8,
            lean_m: 0.8,
        }
    }
}

/// Cooks cover points along every wall edge of the navmesh layer where collision (from
/// `query`) stands at least `low_m` tall within `reach_m` of the edge. Ledges and open edges
/// give none. Points come out in the navmesh's edge order, at least `spacing_m` apart.
pub fn cook_cover(mesh: &NavMesh, query: &SceneQuery, config: &CoverCookConfig) -> Vec<CoverPoint> {
    let filter = QueryFilter::default();
    let blocked = |at: WorldPos, dir: Vec3, h: f32| {
        let ray = Ray::new(at.offset(Vec3::new(0.0, h, 0.0)), dir, config.reach_m);
        query.raycast(&ray, &filter).is_some()
    };
    let spacing = config.spacing_m.max(0.25);
    let mut out: Vec<CoverPoint> = Vec::new();
    for (a, b, normal, _) in mesh.boundary_edges(config.layer) {
        let facing = Vec3::new(normal.x, 0.0, normal.z).normalize_or_zero();
        if facing == Vec3::ZERO {
            continue;
        }
        let along = b.relative_to(a);
        let len = Vec3::new(along.x, 0.0, along.z).length();
        if len < 0.3 {
            continue;
        }
        let samples = (len / spacing).floor().max(1.0) as usize;
        for k in 0..samples {
            let t = (k as f32 + 0.5) / samples as f32;
            let p = a.offset(along * t);
            if out.iter().any(|q| dist_xz(q.pos, p) < spacing * 0.9) {
                continue;
            }
            // A wall, not a kerb: it blocks at the knee and at the low cover height.
            let low_ray = config.low_m - 0.05;
            if !(blocked(p, facing, 0.45) && blocked(p, facing, low_ray)) {
                continue;
            }
            let high_ray = config.high_m - 0.05;
            let height = if blocked(p, facing, high_ray) {
                CoverHeight::High
            } else {
                CoverHeight::Low
            };
            let probe = match height {
                CoverHeight::High => high_ray,
                CoverHeight::Low => low_ray,
            };
            let point = CoverPoint {
                pos: p,
                facing,
                height,
                lean_left: false,
                lean_right: false,
            };
            let left = point.left() * config.lean_m;
            out.push(CoverPoint {
                lean_left: !blocked(p.offset(left), facing, probe),
                lean_right: !blocked(p.offset(left * -1.0), facing, probe),
                ..point
            });
        }
    }
    out
}

fn dist_xz(a: WorldPos, b: WorldPos) -> f32 {
    let d = a.relative_to(b);
    (d.x * d.x + d.z * d.z).sqrt()
}

fn cell_of(p: WorldPos) -> (i32, i32) {
    (
        (p.0.x / COVER_CELL_M).floor() as i32,
        (p.0.z / COVER_CELL_M).floor() as i32,
    )
}

/// A cover point found by [`CoverIndex::query`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverCandidate {
    pub id: CoverPointId,
    pub point: CoverPoint,
    pub distance_m: f32,
    /// The worst [`CoverPoint::protection`] over the threats, 1 when there are none.
    pub protection: f32,
    pub occupant: Option<Entity>,
}

/// Cover points by cell, with who holds each and which are destroyed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoverIndex {
    points: Vec<CoverPoint>,
    cells: BTreeMap<(i32, i32), Vec<u32>>,
    occupant: Vec<Option<Entity>>,
    destroyed: Vec<bool>,
}

impl CoverIndex {
    pub fn new(points: Vec<CoverPoint>) -> Self {
        let mut cells: BTreeMap<(i32, i32), Vec<u32>> = BTreeMap::new();
        for (i, p) in points.iter().enumerate() {
            cells.entry(cell_of(p.pos)).or_default().push(i as u32);
        }
        let n = points.len();
        Self {
            points,
            cells,
            occupant: vec![None; n],
            destroyed: vec![false; n],
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn point(&self, id: CoverPointId) -> Option<&CoverPoint> {
        self.points.get(id.0 as usize)
    }

    pub fn points(&self) -> impl Iterator<Item = (CoverPointId, &CoverPoint)> {
        self.points
            .iter()
            .enumerate()
            .map(|(i, p)| (CoverPointId(i as u32), p))
    }

    /// Live cover points within `radius_m` of `center` (horizontally), in id order, each with
    /// how well it shields against `threats`.
    pub fn query(
        &self,
        center: WorldPos,
        radius_m: f32,
        threats: &[WorldPos],
        out: &mut Vec<CoverCandidate>,
    ) {
        out.clear();
        let r = radius_m.max(0.0);
        let (x0, z0) = cell_of(center.offset(Vec3::new(-radius_m, 0.0, -radius_m)));
        let (x1, z1) = cell_of(center.offset(Vec3::new(radius_m, 0.0, radius_m)));
        let mut ids: Vec<u32> = Vec::new();
        for (_, list) in self
            .cells
            .range((x0, z0)..=(x1, z1))
            .filter(|((x, z), _)| (x0..=x1).contains(x) && (z0..=z1).contains(z))
        {
            ids.extend(list.iter().copied());
        }
        ids.sort_unstable();
        for i in ids {
            let k = i as usize;
            if self.destroyed[k] {
                continue;
            }
            let p = self.points[k];
            let d = dist_xz(p.pos, center);
            if d > r {
                continue;
            }
            let protection = threats
                .iter()
                .map(|t| p.protection(*t))
                .fold(1.0f32, f32::min);
            out.push(CoverCandidate {
                id: CoverPointId(i),
                point: p,
                distance_m: d,
                protection,
                occupant: self.occupant[k],
            });
        }
    }

    pub fn occupant(&self, id: CoverPointId) -> Option<Entity> {
        self.occupant.get(id.0 as usize).copied().flatten()
    }

    /// Takes a cover point for `by`. False when someone else holds it or it is destroyed.
    pub fn claim(&mut self, id: CoverPointId, by: Entity) -> bool {
        let k = id.0 as usize;
        match self.occupant.get(k) {
            Some(None) if !self.destroyed[k] => {
                self.occupant[k] = Some(by);
                true
            }
            Some(Some(e)) => *e == by,
            _ => false,
        }
    }

    /// Gives a cover point back if `by` holds it.
    pub fn release(&mut self, id: CoverPointId, by: Entity) {
        if let Some(slot) = self.occupant.get_mut(id.0 as usize) {
            if *slot == Some(by) {
                *slot = None;
            }
        }
    }

    /// Gives back every cover point `by` holds, as when it dies.
    pub fn release_all(&mut self, by: Entity) {
        for slot in &mut self.occupant {
            if *slot == Some(by) {
                *slot = None;
            }
        }
    }

    /// Marks the points inside a box destroyed, as when physics reports the geometry changed
    /// there, and frees them. Returns how many it marked.
    pub fn invalidate(&mut self, min: WorldPos, max: WorldPos) -> usize {
        let mut n = 0;
        for (k, p) in self.points.iter().enumerate() {
            let q = p.pos.0;
            let inside = q.x >= min.0.x
                && q.x <= max.0.x
                && q.y >= min.0.y
                && q.y <= max.0.y
                && q.z >= min.0.z
                && q.z <= max.0.z;
            if inside && !self.destroyed[k] {
                self.destroyed[k] = true;
                self.occupant[k] = None;
                n += 1;
            }
        }
        n
    }

    pub fn is_destroyed(&self, id: CoverPointId) -> bool {
        self.destroyed.get(id.0 as usize).copied().unwrap_or(true)
    }

    /// The `.mcover` bytes: magic, version, count, then per point its position (f64 x3),
    /// facing (f32 x3), height and lean flags. Runtime occupancy is not saved.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.points.len() * 38);
        out.extend_from_slice(COVER_MAGIC);
        out.extend_from_slice(&COVER_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.points.len() as u32).to_le_bytes());
        for p in &self.points {
            for v in [p.pos.0.x, p.pos.0.y, p.pos.0.z] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in [p.facing.x, p.facing.y, p.facing.z] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.push(match p.height {
                CoverHeight::Low => 0,
                CoverHeight::High => 1,
            });
            out.push(u8::from(p.lean_left) | (u8::from(p.lean_right) << 1));
        }
        out
    }

    /// Reads `.mcover` bytes, refusing a wrong magic, a newer version, a short or long file,
    /// and values that are not finite or not a unit horizontal facing.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BehaviorError> {
        let bad = |why: &str| BehaviorError::InvalidAsset(format!("cover: {why}"));
        if bytes.len() < 12 || &bytes[..4] != COVER_MAGIC {
            return Err(bad("not an .mcover file"));
        }
        let word = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let version = word(4);
        if version != COVER_FORMAT_VERSION {
            return Err(bad(&format!(
                "version {version} is not {COVER_FORMAT_VERSION}"
            )));
        }
        let n = word(8) as usize;
        const SIZE: usize = 24 + 12 + 2;
        if bytes.len() != 12 + n.saturating_mul(SIZE) {
            return Err(bad("length does not match the point count"));
        }
        let mut points = Vec::with_capacity(n);
        for i in 0..n {
            let at = 12 + i * SIZE;
            let f64_at = |o: usize| {
                let mut b = [0u8; 8];
                b.copy_from_slice(&bytes[at + o..at + o + 8]);
                f64::from_le_bytes(b)
            };
            let f32_at = |o: usize| {
                let mut b = [0u8; 4];
                b.copy_from_slice(&bytes[at + o..at + o + 4]);
                f32::from_le_bytes(b)
            };
            let pos = WorldPos(euc_math::DVec3::new(f64_at(0), f64_at(8), f64_at(16)));
            let facing = Vec3::new(f32_at(24), f32_at(28), f32_at(32));
            if !(pos.0.x.is_finite() && pos.0.y.is_finite() && pos.0.z.is_finite()) {
                return Err(bad("position is not finite"));
            }
            let unit = facing.x.is_finite()
                && facing.z.is_finite()
                && (facing.length() - 1.0).abs() < 1e-3
                && facing.y.abs() <= 1e-3;
            if !unit {
                return Err(bad("facing is not a horizontal unit vector"));
            }
            let height = match bytes[at + 36] {
                0 => CoverHeight::Low,
                1 => CoverHeight::High,
                h => return Err(bad(&format!("height class {h}"))),
            };
            let flags = bytes[at + 37];
            if flags > 3 {
                return Err(bad("unknown flags"));
            }
            points.push(CoverPoint {
                pos,
                facing,
                height,
                lean_left: flags & 1 != 0,
                lean_right: flags & 2 != 0,
            });
        }
        Ok(Self::new(points))
    }
}
