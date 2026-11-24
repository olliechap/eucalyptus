//! The persistent foliage cook (TERR-08): foliage types, scatter rules and hand placements
//! into each leaf cell's instance list, the `"foliage"` payload ([`FoliageCellData`]).
//!
//! # How a cell's list is made
//!
//! Each rule has a lattice in world metres, anchored at the world origin, with cells
//! `min_spacing_m / √2` across (the layout of procgen's `scatter.poisson@1`). A lattice cell
//! offers one candidate at a hashed place with a hashed priority. A candidate is dropped where
//! there is no cooked ground or a hole, in an exclusion zone, and by chance against the rule's
//! density there. Hand placements are kept as given and clear their spacing around them. Then
//! [`SCATTER_ROUNDS`] rounds: a candidate with no live or kept neighbour of higher priority
//! within the pair's spacing is kept, and the live candidates within the spacing of a newly
//! kept one are dropped. What is still live after the last round is dropped.
//!
//! A candidate's fate depends only on what lies within [`FoliageScatter::reach_m`] of it, so a
//! cell's cook looks at that margin around the cell and keeps the points inside the cell:
//! a cell cooked alone and in the whole world gives the same bytes, and neighbouring cells
//! keep their spacing across the edge. Every number is from `f64` add, multiply, divide and
//! square root, integer hashing, and `euc_math::det::soft`'s sine, cosine and arctangent, so
//! every machine gets the same bits.

use std::collections::BTreeMap;

use euc_math::det::soft;
use euc_math::{mix64, DVec3, Noise, Quat, Vec2, WorldPos};
use euc_terrain::{
    FoliageCellData, FoliageInstance, FoliagePlacement, FoliageTier, FoliageType, HeightfieldTile,
    SamplePrecision, ScatterRule, SplineKind, Terrain, TerrainError, FOLIAGE_FLAG_PLACED,
    MAX_FOLIAGE_SCALE, MIN_FOLIAGE_SCALE,
};
use euc_world::{CellId, GridDesc};

use crate::{RoadCurve, TerrainCookError};

/// Rounds of the spacing pass. Three fill most of what can be filled; each adds two spacings
/// to [`FoliageScatter::reach_m`].
pub const SCATTER_ROUNDS: u32 = 3;

/// Most lattice cells one rule may offer for one cell's cook (its cell plus the reach).
pub const MAX_SCATTER_LATTICE_CELLS: u64 = 1 << 26;

/// A world rectangle no scattered instance grows in (a building's footprint, a clearing).
/// Hand placements are not affected.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScatterExclusion {
    /// World X and Z of the near corner.
    pub min: [f64; 2],
    /// World X and Z of the far corner.
    pub max: [f64; 2],
}

impl ScatterExclusion {
    fn contains(&self, x: f64, z: f64) -> bool {
        x >= self.min[0] && x <= self.max[0] && z >= self.min[1] && z <= self.max[1]
    }
}

/// A station of a spline the rules measure their distance from.
#[derive(Clone, Copy, Debug)]
struct SplineStation {
    kind: SplineKind,
    x: f64,
    z: f64,
    half_width_m: f64,
}

/// The cook of a world's persistent foliage. Build it once and cook any cells with it, in any
/// order and on any machine.
#[derive(Clone, Debug)]
pub struct FoliageScatter {
    grid: GridDesc,
    types: Vec<FoliageType>,
    rules: Vec<ScatterRule>,
    noises: Vec<Option<Noise>>,
    placements: Vec<FoliagePlacement>,
    stations: Vec<SplineStation>,
    /// The stations by bucket of [`STATION_BUCKET_M`]: `(bucket x, bucket z)` to the range of
    /// `station_order` that holds the bucket's stations, ascending.
    station_buckets: BTreeMap<(i64, i64), (u32, u32)>,
    station_order: Vec<u32>,
    max_half_width_m: f64,
    exclusions: Vec<ScatterExclusion>,
    seed: u64,
    /// The least [`FoliageScatter::max_spacing_m`] gives: the whole world's widest spacing, for
    /// a cell's cook made with only the placements near it (TERR-23).
    spacing_floor_m: f64,
}

/// One candidate of a cell's cook.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    x: f64,
    z: f64,
    y: f64,
    normal: [f64; 3],
    type_index: u16,
    spacing_m: f64,
    key: Priority,
    /// The candidate's hash, for its yaw and scale. Unused for hand placements.
    hash: u64,
    placement: Option<usize>,
}

/// A candidate's priority: the greater wins. Hand placements are above every rule.
type Priority = (u64, u32, i64, i64);

/// An instance's place in its cell's list: type, Morton order, then priority.
type SortKey = (u16, u64, Priority);

const LIVE: u8 = 0;
const KEPT: u8 = 1;
const DROPPED: u8 = 2;

/// 2^-24: a 24-bit fraction's unit.
const FRACTION: f64 = 1.0 / 16_777_216.0;

impl FoliageScatter {
    /// A scatter of `rules` over `types` with the world's `seed`. Refuses a type or rule that
    /// does not validate and a rule whose type is not in the table.
    pub fn new(
        grid: GridDesc,
        types: Vec<FoliageType>,
        rules: Vec<ScatterRule>,
        seed: u64,
    ) -> Result<FoliageScatter, TerrainCookError> {
        let bad = |reason| TerrainCookError::Foliage(TerrainError::BadFoliage(reason));
        grid.validate()
            .map_err(|e| TerrainCookError::BadGrid(e.to_string()))?;
        if types.len() > usize::from(u16::MAX) + 1 {
            return Err(bad("more than 65,536 foliage types"));
        }
        for t in &types {
            t.validate().map_err(TerrainCookError::Foliage)?;
        }
        for rule in &rules {
            rule.validate().map_err(TerrainCookError::Foliage)?;
            if usize::from(rule.type_index) >= types.len() {
                return Err(bad("a rule names a type that is not in the table"));
            }
        }
        let noises = rules
            .iter()
            .map(|rule| rule.noise.as_ref().map(|n| Noise::new(n.seed)))
            .collect();
        Ok(FoliageScatter {
            grid,
            types,
            rules,
            noises,
            placements: Vec::new(),
            stations: Vec::new(),
            station_buckets: BTreeMap::new(),
            station_order: Vec::new(),
            max_half_width_m: 0.0,
            exclusions: Vec::new(),
            seed,
            spacing_floor_m: 0.0,
        })
    }

    /// Adds hand (or procgen) placements, kept as given. Refuses a placement of an unknown
    /// type, at a position that is not finite, with a rotation that is not finite or a scale
    /// outside 1/16 to 16.
    pub fn with_placements(
        mut self,
        placements: Vec<FoliagePlacement>,
    ) -> Result<FoliageScatter, TerrainCookError> {
        let bad = |reason| TerrainCookError::Foliage(TerrainError::BadFoliage(reason));
        for p in &placements {
            if usize::from(p.type_index) >= self.types.len() {
                return Err(bad("a placement names a type that is not in the table"));
            }
            let pos = p.position.0;
            let r = p.rotation;
            if !(pos.x.is_finite() && pos.y.is_finite() && pos.z.is_finite())
                || !(r.x.is_finite() && r.y.is_finite() && r.z.is_finite() && r.w.is_finite())
            {
                return Err(bad("a placement's position or rotation is not finite"));
            }
            if !(MIN_FOLIAGE_SCALE..=MAX_FOLIAGE_SCALE).contains(&p.scale) {
                return Err(bad("a placement's scale is outside 1/16 to 16"));
            }
        }
        self.placements.extend(placements);
        Ok(self)
    }

    /// The splines rules measure their `spline_distance` from: each road's stations, which
    /// are at most 0.5 m apart, so a distance is good to a quarter of a metre.
    pub fn with_roads(mut self, roads: &[RoadCurve]) -> FoliageScatter {
        for road in roads {
            let kind = road.road().kind;
            for s in road.stations() {
                self.max_half_width_m = self.max_half_width_m.max(s.half_width_m);
                self.stations.push(SplineStation {
                    kind,
                    x: s.pos.0.x,
                    z: s.pos.0.z,
                    half_width_m: s.half_width_m,
                });
            }
        }
        // Index the stations by bucket, so a distance looks only at the buckets near it.
        let mut keyed: Vec<((i64, i64), u32)> = self
            .stations
            .iter()
            .enumerate()
            .map(|(i, s)| (station_bucket(s.x, s.z), i as u32))
            .collect();
        keyed.sort();
        self.station_order = keyed.iter().map(|k| k.1).collect();
        self.station_buckets.clear();
        let mut start = 0;
        while start < keyed.len() {
            let key = keyed[start].0;
            let end = start + keyed[start..].iter().take_while(|k| k.0 == key).count();
            self.station_buckets.insert(key, (start as u32, end as u32));
            start = end;
        }
        self
    }

    /// Rectangles no scattered instance grows in.
    pub fn with_exclusions(mut self, zones: Vec<ScatterExclusion>) -> FoliageScatter {
        self.exclusions.extend(zones);
        self
    }

    pub fn types(&self) -> &[FoliageType] {
        &self.types
    }

    pub fn rules(&self) -> &[ScatterRule] {
        &self.rules
    }

    /// Whether a rule is scattered by this cook: its type is persistent.
    fn cooks(&self, rule: &ScatterRule) -> bool {
        self.types[usize::from(rule.type_index)].tier == FoliageTier::Persistent
    }

    /// Makes [`FoliageScatter::reach_m`] at least what a spacing of `spacing_m` gives: a cell's
    /// cook with the placements near it keeps the whole world's reach and thinning buckets.
    pub(crate) fn with_spacing_floor(mut self, spacing_m: f64) -> FoliageScatter {
        self.spacing_floor_m = spacing_m;
        self
    }

    /// Whether any rule this cook scatters measures its distance from splines, and the
    /// farthest such a rule's curve still changes.
    pub(crate) fn spline_reach_m(&self) -> Option<f64> {
        self.rules
            .iter()
            .filter(|r| self.cooks(r))
            .filter_map(|r| r.spline_distance.as_ref())
            .map(|(_, curve)| {
                curve
                    .points()
                    .last()
                    .map_or(0.0, |p| f64::from(p[0]))
                    .max(0.0)
            })
            .reduce(f64::max)
    }

    /// The widest spacing among the types this cook places.
    pub(crate) fn max_spacing_m(&self) -> f64 {
        let rules = self
            .rules
            .iter()
            .filter(|r| self.cooks(r))
            .map(|r| r.type_index);
        let placed = self.placements.iter().map(|p| p.type_index);
        rules
            .chain(placed)
            .map(|t| f64::from(self.types[usize::from(t)].min_spacing_m))
            .fold(self.spacing_floor_m, f64::max)
    }

    /// How far outside a cell its instance list depends on the ground, the rules'
    /// candidates and the placements: `(2 · SCATTER_ROUNDS + 1)` times the widest spacing.
    pub fn reach_m(&self) -> f64 {
        f64::from(2 * SCATTER_ROUNDS + 1) * self.max_spacing_m()
    }

    /// The instance list of one leaf cell, read from the cooked tiles in `ground` (which must
    /// hold the tiles within [`FoliageScatter::reach_m`] of the cell for the list to be the
    /// whole world's). Sorted by type, then Morton order in the cell.
    pub fn cook_cell(
        &self,
        ground: &Terrain,
        cell: CellId,
    ) -> Result<FoliageCellData, TerrainCookError> {
        if cell.level() != 0 || cell.slab() != 0 || !self.grid.contains_cell(cell) {
            return Err(TerrainCookError::BadGrid(format!(
                "{cell} is not a leaf cell of the grid"
            )));
        }
        let bounds = cell.bounds(&self.grid);
        let (min, max) = (
            [bounds.min.0.x, bounds.min.0.z],
            [bounds.max.0.x, bounds.max.0.z],
        );
        let reach = self.reach_m();
        let region_min = [min[0] - reach, min[1] - reach];
        let region_max = [max[0] + reach, max[1] + reach];

        let mut candidates = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            if self.cooks(rule) {
                self.offer(ground, index, rule, region_min, region_max, &mut candidates)?;
            }
        }
        let first_placement = candidates.len();
        for (index, p) in self.placements.iter().enumerate() {
            let (x, z) = (p.position.0.x, p.position.0.z);
            if x >= region_min[0] && x < region_max[0] && z >= region_min[1] && z < region_max[1] {
                let ty = &self.types[usize::from(p.type_index)];
                candidates.push(Candidate {
                    x,
                    z,
                    y: p.position.0.y,
                    normal: [0.0, 1.0, 0.0],
                    type_index: p.type_index,
                    spacing_m: f64::from(ty.min_spacing_m),
                    key: (u64::MAX, u32::MAX, index as i64, 0),
                    hash: 0,
                    placement: Some(index),
                });
            }
        }
        let states = thin(
            &candidates,
            first_placement,
            self.max_spacing_m(),
            region_min,
        );

        let centre = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
        let size = max[0] - min[0];
        let mut kept: Vec<(SortKey, FoliageInstance)> = candidates
            .iter()
            .zip(&states)
            .filter(|(c, state)| {
                **state == KEPT && c.x >= min[0] && c.x < max[0] && c.z >= min[1] && c.z < max[1]
            })
            .map(|(c, _)| {
                let instance = self.instance(c, centre);
                let morton = morton2(
                    cell_fraction(c.x - min[0], size),
                    cell_fraction(c.z - min[1], size),
                );
                ((c.type_index, morton, c.key), instance)
            })
            .collect();
        kept.sort_by_key(|k| k.0);
        Ok(FoliageCellData {
            cell,
            instances: kept.into_iter().map(|k| k.1).collect(),
        })
    }

    /// The instance lists of every leaf cell with a tile in `ground`, ascending by cell;
    /// cells with no instances are left out (they need no payload).
    pub fn cook_all(&self, ground: &Terrain) -> Result<Vec<FoliageCellData>, TerrainCookError> {
        let mut cells = ground.resident_cells();
        cells.sort();
        let mut out = Vec::new();
        for cell in cells {
            let data = self.cook_cell(ground, cell)?;
            if !data.instances.is_empty() {
                out.push(data);
            }
        }
        Ok(out)
    }

    /// Adds the candidates rule `index` offers in the region.
    fn offer(
        &self,
        ground: &Terrain,
        index: usize,
        rule: &ScatterRule,
        region_min: [f64; 2],
        region_max: [f64; 2],
        out: &mut Vec<Candidate>,
    ) -> Result<(), TerrainCookError> {
        let ty = &self.types[usize::from(rule.type_index)];
        let spacing = f64::from(ty.min_spacing_m);
        let step = spacing / std::f64::consts::SQRT_2;
        let lattice = |v: f64| (v / step).floor() as i64;
        let (x0, x1) = (lattice(region_min[0]), lattice(region_max[0]));
        let (z0, z1) = (lattice(region_min[1]), lattice(region_max[1]));
        let count = (x1 - x0 + 1) as u64 * (z1 - z0 + 1) as u64;
        if count > MAX_SCATTER_LATTICE_CELLS {
            return Err(TerrainCookError::Foliage(TerrainError::BadFoliage(
                "a rule's spacing is too fine for one cell's cook",
            )));
        }
        // The chance a lattice cell's candidate is offered where every factor is 1, as a
        // 32-bit fixed-point fraction.
        let area = step * step;
        let threshold = |p: f64| (p.clamp(0.0, 1.0) * 4_294_967_296.0) as u64;
        let ceiling = threshold(f64::from(rule.density_per_m2) * area);
        if ceiling == 0 {
            return Ok(());
        }
        let base = mix64(self.seed ^ mix64(rule.seed ^ (u64::from(rule.type_index) << 48)));
        let spline_reach = rule.spline_distance.as_ref().map(|(kind, curve)| {
            let last = curve.points().last().map_or(0.0, |p| f64::from(p[0]));
            (*kind, last.max(0.0), curve)
        });
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                let hash = mix64(base ^ mix64((ix as u64) ^ mix64(iz as u64 ^ 0x5bd1_e995)));
                let chance = mix64(hash ^ 1) >> 32;
                if chance >= ceiling {
                    continue;
                }
                let x = (ix as f64 + (hash >> 40) as f64 * FRACTION) * step;
                let z = (iz as f64 + ((hash >> 16) & 0xFF_FFFF) as f64 * FRACTION) * step;
                if x < region_min[0]
                    || x >= region_max[0]
                    || z < region_min[1]
                    || z >= region_max[1]
                {
                    continue;
                }
                if self.exclusions.iter().any(|e| e.contains(x, z)) {
                    continue;
                }
                let pos = WorldPos(DVec3::new(x, 0.0, z));
                let sample = ground.sample(pos);
                if sample.precision != SamplePrecision::Tile || sample.hole {
                    continue;
                }
                let n = [
                    f64::from(sample.normal.x),
                    f64::from(sample.normal.y),
                    f64::from(sample.normal.z),
                ];
                let mut factor = 1.0f64;
                if !rule.layer_weights.is_empty() {
                    let tile = ground.tile(CellId::from_world(pos, 0, &self.grid));
                    let best = rule
                        .layer_weights
                        .iter()
                        .map(|(layer, curve)| {
                            let w = tile.map_or(0.0, |t| layer_weight(t, &self.grid, *layer, x, z));
                            curve.at(w)
                        })
                        .fold(0.0f32, f32::max);
                    factor *= f64::from(best);
                }
                let slope_deg = soft::atan2_64((n[0] * n[0] + n[2] * n[2]).sqrt(), n[1])
                    * (180.0 / std::f64::consts::PI);
                factor *= f64::from(rule.slope_deg.at(slope_deg as f32));
                factor *= f64::from(rule.altitude_m.at(sample.height_m as f32));
                if let (Some(noise), Some(desc)) = (&self.noises[index], &rule.noise) {
                    let scale = f64::from(desc.scale_m);
                    let v = noise.perlin2(Vec2::new((x / scale) as f32, (z / scale) as f32));
                    factor *= f64::from(desc.curve.at(v));
                }
                if let Some((kind, reach, curve)) = &spline_reach {
                    let d = self.spline_distance(*kind, x, z, *reach);
                    factor *= f64::from(curve.at(d as f32));
                }
                let p = f64::from(rule.density_per_m2) * factor * area;
                if chance >= threshold(p) {
                    continue;
                }
                out.push(Candidate {
                    x,
                    z,
                    y: sample.height_m,
                    normal: n,
                    type_index: rule.type_index,
                    spacing_m: spacing,
                    key: (mix64(hash ^ 2), index as u32, ix, iz),
                    hash,
                    placement: None,
                });
            }
        }
        Ok(())
    }

    /// Metres from `(x, z)` to the edge of the nearest spline of `kind`, or `reach` if none
    /// is nearer than that (the curve is held past its last point, so that is exact).
    fn spline_distance(&self, kind: SplineKind, x: f64, z: f64, reach: f64) -> f64 {
        let limit = reach + self.max_half_width_m;
        let mut best = reach;
        let (lo, hi) = (
            station_bucket(x - limit, z - limit),
            station_bucket(x + limit, z + limit),
        );
        for row in lo.0..=hi.0 {
            let range = self.station_buckets.range((row, lo.1)..=(row, hi.1));
            for (_, &(start, end)) in range {
                for &i in &self.station_order[start as usize..end as usize] {
                    let s = &self.stations[i as usize];
                    if s.kind != kind {
                        continue;
                    }
                    let (dx, dz) = (s.x - x, s.z - z);
                    let d = (dx * dx + dz * dz).sqrt() - s.half_width_m;
                    if d < best {
                        best = d;
                    }
                }
            }
        }
        best
    }

    /// The instance a kept candidate becomes.
    fn instance(&self, c: &Candidate, centre: [f64; 2]) -> FoliageInstance {
        let offset = [
            (c.x - centre[0]) as f32,
            c.y as f32,
            (c.z - centre[1]) as f32,
        ];
        if let Some(index) = c.placement {
            let p = &self.placements[index];
            let mut instance = FoliageInstance::new(c.type_index, offset, p.rotation, p.scale);
            instance.flags = FOLIAGE_FLAG_PLACED;
            return instance;
        }
        let ty = &self.types[usize::from(c.type_index)];
        let yaw = (mix64(c.hash ^ 3) >> 40) as f64 * FRACTION * std::f64::consts::TAU;
        let rotation = yaw_and_tilt(yaw, c.normal, f64::from(ty.align_to_normal));
        let u = (mix64(c.hash ^ 4) >> 40) as f64 * FRACTION;
        let (lo, hi) = (f64::from(ty.scale_range.0), f64::from(ty.scale_range.1));
        FoliageInstance::new(c.type_index, offset, rotation, (lo + (hi - lo) * u) as f32)
    }
}

/// The spacing pass over a cook's candidates (the module docs' rounds). Candidates from
/// `first_placement` on are hand placements, kept from the start.
fn thin(
    candidates: &[Candidate],
    first_placement: usize,
    bucket_m: f64,
    region_min: [f64; 2],
) -> Vec<u8> {
    let mut states = vec![LIVE; candidates.len()];
    if candidates.is_empty() || bucket_m <= 0.0 {
        return states;
    }
    // Buckets one widest spacing across, so a pair within spacing is in neighbouring buckets.
    let bucket = |c: &Candidate| {
        (
            ((c.x - region_min[0]) / bucket_m).floor() as i64,
            ((c.z - region_min[1]) / bucket_m).floor() as i64,
        )
    };
    let (mut bx_max, mut bz_max) = (0i64, 0i64);
    for c in candidates {
        let (bx, bz) = bucket(c);
        bx_max = bx_max.max(bx);
        bz_max = bz_max.max(bz);
    }
    let (w, h) = (bx_max + 1, bz_max + 1);
    let mut starts = vec![0u32; (w * h + 1) as usize];
    let slots: Vec<usize> = candidates
        .iter()
        .map(|c| {
            let (bx, bz) = bucket(c);
            (bz.max(0) * w + bx.max(0)) as usize
        })
        .collect();
    for s in &slots {
        starts[s + 1] += 1;
    }
    for i in 1..starts.len() {
        starts[i] += starts[i - 1];
    }
    let mut fill = starts.clone();
    let mut members = vec![0u32; candidates.len()];
    for (i, s) in slots.iter().enumerate() {
        members[fill[*s] as usize] = i as u32;
        fill[*s] += 1;
    }
    let near = |i: usize, f: &mut dyn FnMut(usize)| {
        let c = &candidates[i];
        let (bx, bz) = bucket(c);
        for z in (bz - 1).max(0)..=(bz + 1).min(h - 1) {
            for x in (bx - 1).max(0)..=(bx + 1).min(w - 1) {
                let s = (z * w + x) as usize;
                for &j in &members[starts[s] as usize..starts[s + 1] as usize] {
                    let j = j as usize;
                    if j == i {
                        continue;
                    }
                    let o = &candidates[j];
                    let d = (c.spacing_m + o.spacing_m) * 0.5;
                    let (dx, dz) = (o.x - c.x, o.z - c.z);
                    if dx * dx + dz * dz < d * d {
                        f(j);
                    }
                }
            }
        }
    };
    // Hand placements are kept and clear their spacing.
    for state in &mut states[first_placement..] {
        *state = KEPT;
    }
    for i in first_placement..candidates.len() {
        near(i, &mut |j| {
            if states[j] == LIVE {
                states[j] = DROPPED;
            }
        });
    }
    let mut newly = Vec::new();
    for _ in 0..SCATTER_ROUNDS {
        newly.clear();
        for i in 0..first_placement {
            if states[i] != LIVE {
                continue;
            }
            let mut beaten = false;
            near(i, &mut |j| {
                if states[j] != DROPPED && candidates[j].key > candidates[i].key {
                    beaten = true;
                }
            });
            if !beaten {
                newly.push(i);
            }
        }
        for &i in &newly {
            states[i] = KEPT;
        }
        for &i in &newly {
            near(i, &mut |j| {
                if states[j] == LIVE {
                    states[j] = DROPPED;
                }
            });
        }
    }
    for s in &mut states {
        if *s == LIVE {
            *s = DROPPED;
        }
    }
    states
}

/// The weight (0 to 1) of `layer` at world `(x, z)` in `tile`, bilinear between samples; 0
/// for a layer the tile does not have.
fn layer_weight(
    tile: &HeightfieldTile,
    grid: &GridDesc,
    layer: euc_terrain::TerrainLayerId,
    x: f64,
    z: f64,
) -> f32 {
    let Some(slot) = tile.layer_ids().iter().position(|l| *l == layer) else {
        return 0.0;
    };
    let min = tile.cell().bounds(grid).min.0;
    let n = usize::from(tile.resolution());
    let inv = 1.0 / f64::from(tile.spacing_m());
    let (gx, gz) = ((x - min.x) * inv, (z - min.z) * inv);
    let last = (n - 2) as f64;
    let (fi, fj) = (gx.floor().clamp(0.0, last), gz.floor().clamp(0.0, last));
    let (fx, fz) = ((gx - fi).clamp(0.0, 1.0), (gz - fj).clamp(0.0, 1.0));
    let (i, j) = (fi as usize, fj as usize);
    let plane = tile.weights(slot / 4);
    let w = |i: usize, j: usize| f64::from(plane[j * n + i][slot % 4]) / 255.0;
    let bottom = w(i, j) + (w(i + 1, j) - w(i, j)) * fx;
    let top = w(i, j + 1) + (w(i + 1, j + 1) - w(i, j + 1)) * fx;
    (bottom + (top - bottom) * fz) as f32
}

/// Metres across a bucket of the spline stations' index.
const STATION_BUCKET_M: f64 = 16.0;

/// The station bucket of world `(x, z)`, ordered by Z then X so a row of buckets is one range.
fn station_bucket(x: f64, z: f64) -> (i64, i64) {
    (
        (z / STATION_BUCKET_M).floor() as i64,
        (x / STATION_BUCKET_M).floor() as i64,
    )
}

/// `v` metres into a cell of `size` metres as a 16-bit fraction.
fn cell_fraction(v: f64, size: f64) -> u32 {
    ((v / size) * 65_536.0).floor().clamp(0.0, 65_535.0) as u32
}

/// Interleaves two 16-bit numbers, `x` in the even bits.
fn morton2(x: u32, z: u32) -> u64 {
    fn spread(mut v: u64) -> u64 {
        v &= 0xFFFF;
        v = (v | (v << 8)) & 0x00FF_00FF;
        v = (v | (v << 4)) & 0x0F0F_0F0F;
        v = (v | (v << 2)) & 0x3333_3333;
        (v | (v << 1)) & 0x5555_5555
    }
    spread(u64::from(x)) | (spread(u64::from(z)) << 1)
}

/// A turn of `yaw` radians about up, then a lean from up towards the unit `normal` by
/// `align` (0 to 1). Only basic operations and `det::soft`, so the bits are the same on every
/// machine.
fn yaw_and_tilt(yaw: f64, normal: [f64; 3], align: f64) -> Quat {
    let half = yaw * 0.5;
    let (ys, yc) = (soft::sin64(half), soft::cos64(half));
    // The leaned up vector, then the shortest turn from up to it: (v × up-ish, 1 + v.y).
    let v = [
        normal[0] * align,
        1.0 - align + normal[1] * align,
        normal[2] * align,
    ];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let v = if len > 1e-9 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    };
    // Rotation from (0, 1, 0) to v: axis (v.z, 0, -v.x), w = 1 + v.y, normalised.
    let (tx, tz, tw) = (v[2], -v[0], 1.0 + v[1]);
    let tl = (tx * tx + tz * tz + tw * tw).sqrt();
    let (tx, tz, tw) = if tl > 1e-9 {
        (tx / tl, tz / tl, tw / tl)
    } else {
        (0.0, 0.0, 1.0)
    };
    // tilt * yaw, with tilt = (tx, 0, tz, tw) and yaw = (0, ys, 0, yc).
    let x = tw * 0.0 + tx * yc + 0.0 * 0.0 - tz * ys;
    let y = tw * ys - tx * 0.0 + 0.0 * yc + tz * 0.0;
    let z = tw * 0.0 + tx * ys - 0.0 * 0.0 + tz * yc;
    let w = tw * yc - tx * 0.0 - 0.0 * ys - tz * 0.0;
    Quat {
        x: x as f32,
        y: y as f32,
        z: z as f32,
        w: w as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::Vec3;

    #[test]
    fn yaw_and_tilt_quaternions_are_unit_and_lean_to_the_normal() {
        let n = {
            let v = [0.3f64, 0.9, -0.2];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / l, v[1] / l, v[2] / l]
        };
        for yaw in [0.0, 1.0, 2.5, 6.0] {
            for align in [0.0, 0.5, 1.0] {
                let q = yaw_and_tilt(yaw, n, align);
                let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
                assert!((len - 1.0).abs() < 1e-6);
                let up = q.rotate(Vec3::Y);
                let want = Vec3::new(
                    (n[0] * align) as f32,
                    (1.0 - align + n[1] * align) as f32,
                    (n[2] * align) as f32,
                )
                .normalize_or_zero();
                assert!((up - want).length() < 1e-5, "{up:?} {want:?}");
                // The yaw turns the instance's forward about its up.
                if align == 0.0 {
                    let fwd = q.rotate(Vec3::Z);
                    let want = Vec3::new(yaw.sin() as f32, 0.0, yaw.cos() as f32);
                    assert!((fwd - want).length() < 1e-5, "{fwd:?} {want:?}");
                }
            }
        }
    }

    #[test]
    fn morton_interleaves_x_in_the_even_bits() {
        assert_eq!(morton2(1, 0), 1);
        assert_eq!(morton2(0, 1), 2);
        assert_eq!(morton2(3, 3), 15);
        assert_eq!(morton2(0xFFFF, 0), 0x5555_5555);
    }
}
