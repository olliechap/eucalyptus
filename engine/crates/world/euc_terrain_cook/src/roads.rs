//! Roads at cook time: a [`SplineRoad`] sampled into stations, and the height conform and
//! paint it applies to source tiles (TERR-07; TERRAIN-D6).
//!
//! Everything here is `f64` add, multiply, divide and square root over the stations, plus
//! `euc_math`'s software sine and cosine for the bank, so two machines write the same tiles.

use euc_math::det::soft;
use euc_math::{DAabb, DVec3, Spline, Vec3, WorldPos};
use euc_terrain::{
    GroundCoverSpline, GroundCoverSplines, SplineKind, SplineRoad, TerrainError, TerrainLayerId,
};
use euc_world::CellId;

use crate::{SourceLayer, SourceSet, SourceTile, TerrainCookError};

/// Greatest distance between a road's stations, in metres.
pub const STATION_SPACING_M: f32 = 0.5;

/// Samples beyond a road's edge that the conform keeps on the road's (banked) surface before
/// the falloff starts. A quad that the edge crosses has corners up to 1.42 samples outside
/// it; with those on the surface too, the whole width of the road lies on flat ground.
pub const FLAT_MARGIN_SAMPLES: f64 = 1.5;

/// A road at one distance along it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Station {
    /// Distance along the road.
    pub s_m: f32,
    /// The centre of the road surface.
    pub pos: WorldPos,
    /// Unit direction of travel on the ground plane (world X and Z).
    pub dir_x: f64,
    pub dir_z: f64,
    pub half_width_m: f64,
    /// Tangent of the bank: the surface falls this much per metre to the right.
    pub tan_bank: f64,
}

impl Station {
    /// Unit vector to the right of travel on the ground plane, as (X, Z).
    pub fn right(&self) -> (f64, f64) {
        (-self.dir_z, self.dir_x)
    }

    /// World position of the road surface `lateral_m` to the right of the centre.
    pub fn surface(&self, lateral_m: f64) -> WorldPos {
        let (rx, rz) = self.right();
        WorldPos(DVec3::new(
            self.pos.0.x + rx * lateral_m,
            self.pos.0.y - lateral_m * self.tan_bank,
            self.pos.0.z + rz * lateral_m,
        ))
    }
}

/// A [`SplineRoad`] ready to cook: its curve sampled into evenly spaced stations at most
/// [`STATION_SPACING_M`] apart. Between stations everything is linear.
#[derive(Clone, Debug)]
pub struct RoadCurve {
    road: SplineRoad,
    stations: Vec<Station>,
    /// Metres between stations.
    step_m: f64,
}

impl RoadCurve {
    /// Checks the road and samples its centripetal Catmull-Rom curve. The curve is built
    /// relative to the first point, so its precision does not depend on where in the world
    /// the road is, only on how far it runs (about 1 mm at 8 km from its start).
    pub fn new(road: SplineRoad) -> Result<RoadCurve, TerrainCookError> {
        road.validate().map_err(TerrainCookError::Spline)?;
        let bad = |reason| {
            TerrainCookError::Spline(TerrainError::BadSpline {
                id: road.id,
                reason,
            })
        };
        let anchor = road.points[0].pos;
        let points: Vec<Vec3> = road
            .points
            .iter()
            .map(|p| p.pos.relative_to(anchor))
            .collect();
        let spline = Spline::new(euc_math::SplineKind::CatmullRomCentripetal, points)
            .map_err(|_| bad("the curve cannot be built from these points"))?;
        let length = spline.length();
        if !(length.is_finite() && length > 0.0) {
            return Err(bad("the curve has no length"));
        }
        let count = ((length / STATION_SPACING_M).ceil() as usize).max(1);
        let segments = spline.segment_count();
        let mut stations = Vec::with_capacity(count + 1);
        for k in 0..=count {
            let s_m = length * (k as f32 / count as f32);
            let t = spline.t_at_distance(s_m);
            let local = spline.sample(t);
            let tangent = spline.tangent(t);
            let (tx, tz) = (f64::from(tangent.x), f64::from(tangent.z));
            let flat = (tx * tx + tz * tz).sqrt();
            if flat.is_nan() || flat <= 1e-3 {
                return Err(bad("the curve runs straight up or down"));
            }
            // Width and bank run linearly between the control points on each side.
            let scaled = t.clamp(0.0, 1.0) * segments as f32;
            let segment = (scaled as usize).min(segments - 1);
            let u = f64::from(scaled - segment as f32);
            let (a, b) = (&road.points[segment], &road.points[segment + 1]);
            let width = f64::from(a.width_m) + (f64::from(b.width_m) - f64::from(a.width_m)) * u;
            let bank = f64::from(a.bank_rad) + (f64::from(b.bank_rad) - f64::from(a.bank_rad)) * u;
            stations.push(Station {
                s_m,
                pos: anchor.offset(local),
                dir_x: tx / flat,
                dir_z: tz / flat,
                half_width_m: width * 0.5,
                tan_bank: soft::sin64(bank) / soft::cos64(bank),
            });
        }
        Ok(RoadCurve {
            road,
            stations,
            step_m: f64::from(length) / count as f64,
        })
    }

    pub fn road(&self) -> &SplineRoad {
        &self.road
    }

    /// The stations, from distance 0 to the road's length: at least two.
    pub fn stations(&self) -> &[Station] {
        &self.stations
    }

    pub fn length_m(&self) -> f32 {
        self.stations[self.stations.len() - 1].s_m
    }

    /// The road at `s_m` metres along it (clamped to the road), between its stations.
    pub fn at(&self, s_m: f32) -> Station {
        let last = self.stations.len() - 2;
        let along = (f64::from(s_m.clamp(0.0, self.length_m())) / self.step_m).max(0.0);
        let k = (along as usize).min(last);
        let u = (along - k as f64).clamp(0.0, 1.0);
        let mut station = lerp_station(&self.stations[k], &self.stations[k + 1], u);
        station.s_m = s_m.clamp(0.0, self.length_m());
        station
    }

    /// Greatest half width along the road.
    pub fn max_half_width_m(&self) -> f64 {
        self.stations
            .iter()
            .map(|s| s.half_width_m)
            .fold(0.0, f64::max)
    }

    /// Half the road's greatest width plus its falloff. The conform reaches
    /// `FLAT_MARGIN_SAMPLES` samples further.
    pub fn reach_m(&self) -> f64 {
        self.max_half_width_m() + f64::from(self.road.flatten_falloff_m)
    }

    /// A box around the road and its falloff. Its height is the whole world's.
    pub fn bounds(&self) -> DAabb {
        self.bounds_grown(0.0)
    }

    /// The leaf cells whose source tiles [`SourceSet::apply_roads`] can change for this road.
    pub(crate) fn conform_cells(&self, grid: &euc_world::GridDesc) -> Vec<CellId> {
        let margin = FLAT_MARGIN_SAMPLES * grid.leaf_size_m / 128.0;
        grid.cell_range(0, self.bounds_grown(margin)).collect()
    }

    fn bounds_grown(&self, extra_m: f64) -> DAabb {
        let reach = self.reach_m() + extra_m;
        let (mut min_x, mut min_z) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_z) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for station in &self.stations {
            min_x = min_x.min(station.pos.0.x);
            max_x = max_x.max(station.pos.0.x);
            min_z = min_z.min(station.pos.0.z);
            max_z = max_z.max(station.pos.0.z);
        }
        let height = euc_world::GridDesc::VERTICAL_HALF_EXTENT_M;
        DAabb {
            min: WorldPos(DVec3::new(min_x - reach, -height, min_z - reach)),
            max: WorldPos(DVec3::new(max_x + reach, height, max_z + reach)),
        }
    }

    /// True for the kinds that move the ground: every kind but `Path`.
    pub fn conforms_height(&self) -> bool {
        self.road.kind != SplineKind::Path
    }
}

pub(crate) fn lerp_station(a: &Station, b: &Station, u: f64) -> Station {
    let mix = |x: f64, y: f64| x + (y - x) * u;
    let (dx, dz) = (mix(a.dir_x, b.dir_x), mix(a.dir_z, b.dir_z));
    let len = (dx * dx + dz * dz).sqrt();
    let (dir_x, dir_z) = if len > 0.0 {
        (dx / len, dz / len)
    } else {
        (a.dir_x, a.dir_z)
    };
    Station {
        s_m: a.s_m + (b.s_m - a.s_m) * u as f32,
        pos: WorldPos(DVec3::new(
            mix(a.pos.0.x, b.pos.0.x),
            mix(a.pos.0.y, b.pos.0.y),
            mix(a.pos.0.z, b.pos.0.z),
        )),
        dir_x,
        dir_z,
        half_width_m: mix(a.half_width_m, b.half_width_m),
        tan_bank: mix(a.tan_bank, b.tan_bank),
    }
}

/// Where a ground point is relative to a road: the nearest place on its centre line.
#[derive(Clone, Copy)]
pub(crate) struct Nearest {
    /// The segment from station `k` to `k + 1`, and how far along it, 0 to 1.
    pub(crate) k: u32,
    pub(crate) u: f64,
    /// Metres to the right of the centre line (negative is left).
    pub(crate) lateral: f64,
    /// Metres past the road's first or last station, 0 beside the road.
    pub(crate) past_end: f64,
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 1 at distance 0, falling smoothly to 0 at `falloff`.
fn fade(distance: f64, falloff: f64) -> f64 {
    if distance <= 0.0 {
        1.0
    } else if distance < falloff {
        1.0 - smoothstep(distance / falloff)
    } else {
        0.0
    }
}

/// The splines ground cover measures distance from (TERR-19): each road's centre line and
/// half width at every fourth station (about 2 m apart, within a centimetre of the curve on a
/// 50 m radius) and its last, as `euc_terrain_render`'s ground cover takes them.
pub fn ground_cover_splines(roads: &[RoadCurve]) -> GroundCoverSplines {
    let splines = roads
        .iter()
        .map(|road| {
            let stations = road.stations();
            let mut picks: Vec<&Station> = stations.iter().step_by(4).collect();
            if let Some(last) = stations.last()
                && stations.len() % 4 != 1
            {
                picks.push(last);
            }
            GroundCoverSpline {
                kind: road.road().kind,
                points: picks.iter().map(|s| [s.pos.0.x, s.pos.0.z]).collect(),
                half_widths_m: picks.iter().map(|s| s.half_width_m as f32).collect(),
            }
        })
        .collect();
    GroundCoverSplines::new(splines).expect("a road curve's stations are finite")
}

impl SourceSet {
    /// Flattens and paints the source tiles under `roads`: what "cooking a road" does to the
    /// ground. Returns the cells whose tiles changed, ascending; cook those and the cells
    /// within two of them again.
    ///
    /// Roads are applied from the lowest priority to the highest (the lower id first on a
    /// tie), so where two overlap the greater priority wins. Under a road, and for
    /// `FLAT_MARGIN_SAMPLES` samples beside it and past its ends, the ground takes the road
    /// surface's height, banked across its width; beyond that it blends back to its own
    /// height over the road's falloff. The surface layer is
    /// painted under the road and the shoulder layer over the falloff. A `Path` paints only.
    pub fn apply_roads(&mut self, roads: &[RoadCurve]) -> Vec<CellId> {
        let mut order: Vec<&RoadCurve> = roads.iter().collect();
        order.sort_by_key(|curve| (curve.road.priority, curve.road.id));
        let grid = self.grid;
        let mut changed = std::collections::BTreeSet::new();
        for curve in order {
            // The coarsest tile's samples set how far the flat margin can reach.
            for cell in curve.conform_cells(&grid) {
                if let Some(tile) = self.tiles.get_mut(&cell) {
                    let x0 = f64::from(cell.x()) * grid.leaf_size_m - grid.world_half_extent_m;
                    let z0 = f64::from(cell.y()) * grid.leaf_size_m - grid.world_half_extent_m;
                    if apply_road(tile, curve, x0, z0, grid.leaf_size_m) {
                        changed.insert(cell);
                    }
                }
            }
        }
        changed.into_iter().collect()
    }
}

/// The nearest centre-line point of `curve` to each of `n` by `n` points `spacing` apart from
/// `(x0, z0)`, row-major (Z rows), where it is within `reach`.
pub(crate) fn nearest_grid(
    curve: &RoadCurve,
    (x0, z0): (f64, f64),
    spacing: f64,
    n: usize,
    reach: f64,
) -> Vec<Option<Nearest>> {
    let stations = &curve.stations;
    let last_segment = stations.len() - 2;
    let mut best = vec![f64::INFINITY; n * n];
    let mut nearest: Vec<Option<Nearest>> = vec![None; n * n];
    let index_range = |low: f64, high: f64, origin: f64| -> Option<(usize, usize)> {
        let first = ((low - reach - origin) / spacing).ceil().max(0.0);
        let last = ((high + reach - origin) / spacing)
            .floor()
            .min((n - 1) as f64);
        (first <= last).then_some((first as usize, last as usize))
    };
    for (k, pair) in stations.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let (ax, az) = (a.pos.0.x, a.pos.0.z);
        let (bx, bz) = (b.pos.0.x, b.pos.0.z);
        let len = ((bx - ax) * (bx - ax) + (bz - az) * (bz - az)).sqrt();
        if len.is_nan() || len <= 0.0 {
            continue;
        }
        let Some((i0, i1)) = index_range(ax.min(bx), ax.max(bx), x0) else {
            continue;
        };
        let Some((j0, j1)) = index_range(az.min(bz), az.max(bz), z0) else {
            continue;
        };
        let (ex, ez) = ((bx - ax) / len, (bz - az) / len);
        for j in j0..=j1 {
            let wz = z0 + j as f64 * spacing - az;
            for i in i0..=i1 {
                let wx = x0 + i as f64 * spacing - ax;
                let along = wx * ex + wz * ez;
                let side = wz * ex - wx * ez;
                let found = if along < 0.0 {
                    let d2 = wx * wx + wz * wz;
                    if k == 0 {
                        (d2, 0.0, side, -along)
                    } else {
                        (d2, 0.0, d2.sqrt().copysign(side), 0.0)
                    }
                } else if along > len {
                    let (vx, vz) = (wx - (bx - ax), wz - (bz - az));
                    let d2 = vx * vx + vz * vz;
                    if k == last_segment {
                        (d2, 1.0, side, along - len)
                    } else {
                        (d2, 1.0, d2.sqrt().copysign(side), 0.0)
                    }
                } else {
                    (side * side, along / len, side, 0.0)
                };
                let (d2, u, lateral, past_end) = found;
                let at = j * n + i;
                if d2 <= reach * reach && d2 < best[at] {
                    best[at] = d2;
                    nearest[at] = Some(Nearest {
                        k: k as u32,
                        u,
                        lateral,
                        past_end,
                    });
                }
            }
        }
    }
    nearest
}

/// Applies one road to one tile whose minimum corner is at `(x0, z0)`. Returns whether any
/// sample changed.
fn apply_road(tile: &mut SourceTile, curve: &RoadCurve, x0: f64, z0: f64, leaf_m: f64) -> bool {
    let n = usize::from(tile.resolution);
    let spacing = leaf_m / (n - 1) as f64;
    let falloff = f64::from(curve.road.flatten_falloff_m);
    let margin = FLAT_MARGIN_SAMPLES * spacing;
    let reach = curve.reach_m() + margin;
    let stations = &curve.stations;
    // The nearest centre-line point of every sample within reach.
    let nearest = nearest_grid(curve, (x0, z0), spacing, n, reach);
    let conform = curve.conforms_height();
    let surface_layer = curve.road.surface_layer;
    let shoulder_layer = curve.road.shoulder_layer;
    let mut changed = false;
    for (at, found) in nearest.iter().enumerate() {
        let Some(found) = found else {
            continue;
        };
        let k = found.k as usize;
        let here = lerp_station(&stations[k], &stations[k + 1], found.u);
        let flat = here.half_width_m + margin;
        let beside = (found.lateral.abs() - flat).max(0.0);
        let weight = fade(beside, falloff) * fade((found.past_end - margin).max(0.0), falloff);
        if conform && weight > 0.0 {
            let across = found.lateral.clamp(-flat, flat);
            let target = here.pos.0.y - across * here.tan_bank;
            let ground = f64::from(tile.heights[at]);
            tile.heights[at] = (ground + (target - ground) * weight) as f32;
            changed = true;
        }
        if let Some(shoulder) = shoulder_layer {
            changed |= paint(tile, shoulder, at, weight);
        }
        let covered = if found.past_end > 0.0 {
            0.0
        } else {
            ((here.half_width_m - found.lateral.abs()) / spacing + 0.5).clamp(0.0, 1.0)
        };
        changed |= paint(tile, surface_layer, at, covered);
    }
    changed
}

/// Blends `layer` over the others at one sample: the others keep `1 - alpha` of their weight
/// and `layer` moves `alpha` of the way to full. Adds the layer to the tile on first use.
fn paint(tile: &mut SourceTile, layer: TerrainLayerId, at: usize, alpha: f64) -> bool {
    if alpha <= 0.0 {
        return false;
    }
    let slot = match tile.layers.iter().position(|l| l.id == layer) {
        Some(slot) => slot,
        None => {
            tile.layers.push(SourceLayer {
                id: layer,
                weights: vec![0; tile.heights.len()],
            });
            tile.layers.len() - 1
        }
    };
    for (index, other) in tile.layers.iter_mut().enumerate() {
        let weight = f64::from(other.weights[at]);
        let painted = if index == slot {
            weight + (255.0 - weight) * alpha
        } else {
            weight * (1.0 - alpha)
        };
        other.weights[at] = painted.round() as u8;
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use euc_terrain::{LaneDesc, LaneDirection, LaneKind, RoadProfile, SplinePoint};
    use euc_world::GridDesc;

    pub(crate) fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    pub(crate) fn point(x: f64, y: f64, z: f64, width_m: f32) -> SplinePoint {
        SplinePoint {
            pos: WorldPos(DVec3::new(x, y, z)),
            width_m,
            bank_rad: 0.0,
        }
    }

    /// A two-lane road through `points`.
    pub(crate) fn road(id: u32, points: Vec<SplinePoint>) -> SplineRoad {
        let lane = |offset_m: f32, direction| LaneDesc {
            offset_m,
            width_m: 3.0,
            direction,
            speed_limit_mps: 14.0,
            kind: LaneKind::Car,
        };
        SplineRoad {
            id,
            kind: SplineKind::Road,
            points,
            profile: RoadProfile::flat(0.02),
            lanes: vec![
                lane(-1.5, LaneDirection::Backward),
                lane(1.5, LaneDirection::Forward),
            ],
            surface_layer: TerrainLayerId(10),
            shoulder_layer: Some(TerrainLayerId(11)),
            flatten_falloff_m: 5.0,
            priority: 0,
        }
    }

    /// Flat ground at `height` over cells (8..8 + w, 8..8 + h): from the world origin.
    pub(crate) fn ground(w: u32, h: u32, height: f32) -> SourceSet {
        let mut tiles = Vec::new();
        for y in 8..8 + h {
            for x in 8..8 + w {
                tiles.push(SourceTile::from_fn(
                    CellId::new(0, x, y, 0).unwrap(),
                    129,
                    |_, _| height,
                ));
            }
        }
        SourceSet::new(grid(), tiles).unwrap()
    }

    /// Source height at world `(x, z)`, a whole number of metres, in cell (8 + cx, 8 + cy).
    fn height_at(set: &SourceSet, x: usize, z: usize) -> f32 {
        let cell = CellId::new(0, 8 + (x / 128) as u32, 8 + (z / 128) as u32, 0).unwrap();
        set.tile(cell).unwrap().heights[(z % 128) * 129 + x % 128]
    }

    fn weight_at(set: &SourceSet, layer: u16, x: usize, z: usize) -> u8 {
        let cell = CellId::new(0, 8 + (x / 128) as u32, 8 + (z / 128) as u32, 0).unwrap();
        set.tile(cell)
            .unwrap()
            .layers
            .iter()
            .find(|l| l.id == TerrainLayerId(layer))
            .map_or(0, |l| l.weights[(z % 128) * 129 + x % 128])
    }

    #[test]
    fn stations_are_evenly_spaced_along_the_curve() {
        let curve = RoadCurve::new(road(
            1,
            vec![point(10.0, 5.0, 20.0, 8.0), point(110.3, 5.0, 20.0, 8.0)],
        ))
        .unwrap();
        assert!((curve.length_m() - 100.3).abs() < 1e-3);
        let stations = curve.stations();
        // 100.3 m in steps of at most 0.5 m: 201 steps.
        assert_eq!(stations.len(), 202);
        assert_eq!(stations[0].s_m, 0.0);
        for pair in stations.windows(2) {
            let step = pair[1].s_m - pair[0].s_m;
            assert!(step > 0.49 && step <= 0.5, "{step}");
            assert!((pair[1].pos.distance(pair[0].pos) - f64::from(step)).abs() < 1e-3);
        }
        let end = stations[201];
        assert!((end.pos.0.x - 110.3).abs() < 1e-3 && (end.pos.0.z - 20.0).abs() < 1e-4);
        assert!((end.dir_x - 1.0).abs() < 1e-6 && end.dir_z.abs() < 1e-6);
        // Travelling along +X, right is +Z.
        assert_eq!(end.right(), (-end.dir_z, end.dir_x));
        assert!(end.right().1 > 0.99);
        let b = curve.bounds();
        assert!((b.min.0.x - (10.0 - 9.0)).abs() < 1e-3 && (b.max.0.z - (20.0 + 9.0)).abs() < 1e-3);
    }

    #[test]
    fn width_and_bank_run_linearly_between_points() {
        let mut r = road(
            1,
            vec![point(0.0, 0.0, 0.0, 6.0), point(100.0, 0.0, 0.0, 10.0)],
        );
        r.points[1].bank_rad = 0.2;
        let curve = RoadCurve::new(r).unwrap();
        let mid = curve.at(50.0);
        assert!((mid.half_width_m - 4.0).abs() < 1e-3);
        assert!((mid.tan_bank - 0.1f64.tan()).abs() < 1e-4);
        assert_eq!(curve.at(0.0).tan_bank, 0.0);
        assert!((curve.at(1e9).half_width_m - 5.0).abs() < 1e-6);
        assert!((curve.max_half_width_m() - 5.0).abs() < 1e-6);
        assert!((curve.reach_m() - 10.0).abs() < 1e-6);
        // Positive bank lowers the right edge.
        let end = curve.at(100.0);
        assert!(end.surface(2.0).0.y < end.pos.0.y);
        assert!((end.surface(2.0).0.z - 2.0).abs() < 1e-3);
    }

    #[test]
    fn new_refuses_roads_it_cannot_sample() {
        let mut vertical = road(
            3,
            vec![point(0.0, 0.0, 0.0, 6.0), point(0.0, 9.0, 0.0, 6.0)],
        );
        assert!(matches!(
            RoadCurve::new(vertical.clone()),
            Err(TerrainCookError::Spline(TerrainError::BadSpline {
                id: 3,
                ..
            }))
        ));
        vertical.points = vec![point(0.0, 0.0, 0.0, 6.0)];
        assert!(RoadCurve::new(vertical).is_err());
    }

    #[test]
    fn a_straight_road_flattens_the_ground_under_it() {
        let mut set = ground(2, 1, 0.0);
        // Along X at z = 60, rising from 2 m to 4 m, 8 m wide, 5 m falloff.
        let curve = RoadCurve::new(road(
            1,
            vec![point(20.0, 2.0, 60.0, 8.0), point(220.0, 4.0, 60.0, 8.0)],
        ))
        .unwrap();
        let changed = set.apply_roads(std::slice::from_ref(&curve));
        assert_eq!(
            changed,
            vec![
                CellId::new(0, 8, 8, 0).unwrap(),
                CellId::new(0, 9, 8, 0).unwrap()
            ]
        );
        // Under the road: the road's height, across the whole width.
        for (x, want) in [(20usize, 2.0f32), (120, 3.0), (128, 3.08), (220, 4.0)] {
            for z in [56, 60, 64] {
                assert!((height_at(&set, x, z) - want).abs() < 1e-3, "({x}, {z})");
            }
        }
        // A sample and a half beyond the edge is still on the surface.
        assert!((height_at(&set, 120, 65) - 3.0).abs() < 1e-3);
        assert!((height_at(&set, 120, 55) - 3.0).abs() < 1e-3);
        // Then the ground blends back: halfway through the falloff it is half way.
        assert!((height_at(&set, 120, 68) - 1.5).abs() < 1e-3);
        assert!((height_at(&set, 120, 52) - 1.5).abs() < 1e-3);
        // At the end of the falloff and beyond, nothing moved.
        assert_eq!(height_at(&set, 120, 71), 0.0);
        assert_eq!(height_at(&set, 120, 100), 0.0);
        // Past the ends it does the same, then stops.
        assert!((height_at(&set, 19, 60) - 2.0).abs() < 1e-3);
        assert!((height_at(&set, 16, 60) - 1.0).abs() < 1e-3);
        assert_eq!(height_at(&set, 9, 60), 0.0);
        assert_eq!(height_at(&set, 231, 60), 0.0);
        // The shared edge of the two tiles got the same heights in both.
        let left = set.tile(CellId::new(0, 8, 8, 0).unwrap()).unwrap();
        let right = set.tile(CellId::new(0, 9, 8, 0).unwrap()).unwrap();
        for j in 0..129 {
            assert_eq!(left.heights[j * 129 + 128], right.heights[j * 129]);
        }
    }

    #[test]
    fn a_banked_road_tilts_across_its_width() {
        let mut set = ground(1, 1, 0.0);
        let mut r = road(
            1,
            vec![point(10.0, 5.0, 60.0, 8.0), point(110.0, 5.0, 60.0, 8.0)],
        );
        r.points[0].bank_rad = 0.1;
        r.points[1].bank_rad = 0.1;
        set.apply_roads(&[RoadCurve::new(r).unwrap()]);
        let tan = 0.1f32.tan();
        // Travelling along +X, +Z is the right side, and positive bank lowers it.
        assert!((height_at(&set, 60, 63) - (5.0 - 3.0 * tan)).abs() < 1e-3);
        assert!((height_at(&set, 60, 57) - (5.0 + 3.0 * tan)).abs() < 1e-3);
        assert!((height_at(&set, 60, 60) - 5.0).abs() < 1e-3);
        // The margin beyond the edge carries on down the same plane.
        assert!((height_at(&set, 60, 65) - (5.0 - 5.0 * tan)).abs() < 1e-3);
        // The falloff starts from the margin's height, not the centre's.
        let rim = 5.0 - 5.5 * tan;
        assert!((height_at(&set, 60, 68) - rim / 2.0).abs() < 1e-3);
    }

    #[test]
    fn paint_puts_the_surface_under_the_road_and_the_shoulder_beside_it() {
        let mut set = ground(1, 1, 0.0);
        // The ground starts fully grass (layer 3).
        let cell = CellId::new(0, 8, 8, 0).unwrap();
        set.tiles.get_mut(&cell).unwrap().layers.push(SourceLayer {
            id: TerrainLayerId(3),
            weights: vec![255; 129 * 129],
        });
        set.apply_roads(&[RoadCurve::new(road(
            1,
            vec![point(10.0, 0.0, 60.0, 8.0), point(110.0, 0.0, 60.0, 8.0)],
        ))
        .unwrap()]);
        // Centre: all surface.
        assert_eq!(weight_at(&set, 10, 60, 60), 255);
        assert_eq!(weight_at(&set, 11, 60, 60), 0);
        assert_eq!(weight_at(&set, 3, 60, 60), 0);
        // The edge sample is half covered.
        assert_eq!(weight_at(&set, 10, 60, 64), 128);
        // Just outside: no surface; the shoulder covers the flat margin.
        assert_eq!(weight_at(&set, 10, 60, 65), 0);
        assert_eq!(weight_at(&set, 11, 60, 65), 255);
        // Halfway through the falloff: half shoulder, half grass.
        assert_eq!(weight_at(&set, 11, 60, 68), 128);
        assert_eq!(weight_at(&set, 3, 60, 68), 128);
        // Beyond: untouched grass.
        assert_eq!(weight_at(&set, 3, 60, 72), 255);
        assert_eq!(weight_at(&set, 11, 60, 72), 0);
    }

    #[test]
    fn a_path_paints_but_does_not_move_the_ground() {
        let mut set = ground(1, 1, 1.0);
        let mut r = road(
            1,
            vec![point(10.0, 9.0, 60.0, 2.0), point(110.0, 9.0, 60.0, 2.0)],
        );
        r.kind = SplineKind::Path;
        r.shoulder_layer = None;
        r.flatten_falloff_m = 0.0;
        let curve = RoadCurve::new(r).unwrap();
        assert!(!curve.conforms_height());
        assert_eq!(set.apply_roads(&[curve]).len(), 1);
        assert_eq!(height_at(&set, 60, 60), 1.0);
        assert_eq!(weight_at(&set, 10, 60, 60), 255);
        assert_eq!(weight_at(&set, 10, 60, 62), 0);
        let tile = set.tile(CellId::new(0, 8, 8, 0).unwrap()).unwrap();
        assert_eq!(tile.layers.len(), 1);
    }

    #[test]
    fn the_higher_priority_road_wins_where_two_overlap() {
        // Two roads cross at (60, 60), one at 2 m and one at 6 m.
        let low = road(
            1,
            vec![point(10.0, 2.0, 60.0, 8.0), point(110.0, 2.0, 60.0, 8.0)],
        );
        let mut high = road(
            2,
            vec![point(60.0, 6.0, 10.0, 8.0), point(60.0, 6.0, 110.0, 8.0)],
        );
        high.priority = 5;
        let curves = [RoadCurve::new(high).unwrap(), RoadCurve::new(low).unwrap()];
        let mut set = ground(1, 1, 0.0);
        set.apply_roads(&curves);
        assert!((height_at(&set, 60, 60) - 6.0).abs() < 1e-3);
        assert!((height_at(&set, 63, 30) - 6.0).abs() < 1e-3);
        // Away from the crossing the other road has its own height.
        assert!((height_at(&set, 20, 60) - 2.0).abs() < 1e-3);
        // The order of the slice does not matter, only priority.
        let mut again = ground(1, 1, 0.0);
        again.apply_roads(&[curves[1].clone(), curves[0].clone()]);
        assert_eq!(
            again.tile(CellId::new(0, 8, 8, 0).unwrap()),
            set.tile(CellId::new(0, 8, 8, 0).unwrap())
        );
        // Equal priority: the greater id wins.
        let mut tie = curves[0].clone();
        tie.road.priority = 0;
        let mut tied = ground(1, 1, 0.0);
        tied.apply_roads(&[tie, curves[1].clone()]);
        assert!((height_at(&tied, 60, 60) - 6.0).abs() < 1e-3);
    }

    #[test]
    fn roads_off_the_tiles_change_nothing() {
        let mut set = ground(1, 1, 0.0);
        let before = set.tile(CellId::new(0, 8, 8, 0).unwrap()).cloned();
        let far = RoadCurve::new(road(
            1,
            vec![point(400.0, 2.0, 60.0, 8.0), point(500.0, 2.0, 60.0, 8.0)],
        ))
        .unwrap();
        assert!(set.apply_roads(&[far]).is_empty());
        assert_eq!(set.tile(CellId::new(0, 8, 8, 0).unwrap()).cloned(), before);
        assert!(set.apply_roads(&[]).is_empty());
    }
}
