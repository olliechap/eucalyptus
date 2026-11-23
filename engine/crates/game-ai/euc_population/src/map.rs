//! The painted district map: a raster per leaf cell plus polygon overrides (module spec, What
//! to build 2; Data formats, district map).

use std::collections::BTreeMap;

use euc_ecs::Resource;
use euc_math::{DAabb, DVec3, WorldPos};
use euc_reflect::Reflect;
use euc_world::{CellId, GridDesc};

use crate::{DistrictId, PopulationError};

/// Raster texels along each side of a leaf cell: 16 m texels on the default 128 m leaf.
pub const DISTRICT_RASTER_SIDE: usize = 8;

const TEXELS: usize = DISTRICT_RASTER_SIDE * DISTRICT_RASTER_SIDE;

/// The most corners a polygon may have.
const MAX_POLYGON_POINTS: usize = 4096;

/// One leaf cell's districts, row-major: `texels[z * 8 + x]`, `x` along world X and `z` along
/// world Z from the cell's minimum corner.
#[derive(Clone, Debug, PartialEq, Eq, Reflect)]
pub struct DistrictRaster {
    pub texels: [DistrictId; TEXELS],
}

impl DistrictRaster {
    /// Every texel in `district`.
    pub const fn filled(district: DistrictId) -> Self {
        Self {
            texels: [district; TEXELS],
        }
    }

    /// The texel at column `x`, row `z` (each `0..8`).
    pub fn get(&self, x: usize, z: usize) -> DistrictId {
        self.texels[z * DISTRICT_RASTER_SIDE + x]
    }

    /// Paints the texel at column `x`, row `z` (each `0..8`).
    pub fn set(&mut self, x: usize, z: usize, district: DistrictId) {
        self.texels[z * DISTRICT_RASTER_SIDE + x] = district;
    }
}

/// A district painted over the raster as a polygon on the ground plane.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct DistrictPolygon {
    pub district: DistrictId,
    /// Where polygons overlap, the highest priority wins, then the one added last.
    pub priority: i32,
    /// Corners as world `(x, z)`, in either winding; closed implicitly. Even-odd fill.
    pub points: Vec<[f64; 2]>,
}

/// A polygon's handle in its [`DistrictMap`]. Later polygons have larger ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Reflect)]
pub struct PolygonId(pub u32);

#[derive(Clone, Debug)]
struct PolygonEntry {
    polygon: DistrictPolygon,
    min: [f64; 2],
    max: [f64; 2],
    /// The cells it is bucketed in, for removal.
    cells: Vec<CellId>,
}

impl PolygonEntry {
    /// Checks a polygon and measures its bounds: 3 to 4,096 finite corners with some area.
    fn new(polygon: DistrictPolygon) -> Result<PolygonEntry, PopulationError> {
        let points = &polygon.points;
        let invalid = |what: &str| {
            Err(PopulationError::Invalid(format!(
                "district {:?} polygon: {what}",
                polygon.district
            )))
        };
        if points.len() < 3 || points.len() > MAX_POLYGON_POINTS {
            return invalid(&format!(
                "{} corners (3 to {MAX_POLYGON_POINTS})",
                points.len()
            ));
        }
        if points.iter().flatten().any(|v| !v.is_finite()) {
            return invalid("a corner is not finite");
        }
        let mut twice_area = 0.0;
        let mut j = points.len() - 1;
        for (i, pi) in points.iter().enumerate() {
            twice_area += points[j][0] * pi[1] - pi[0] * points[j][1];
            j = i;
        }
        if twice_area == 0.0 || !twice_area.is_finite() {
            return invalid("no area");
        }
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in points {
            for axis in 0..2 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        Ok(PolygonEntry {
            polygon,
            min,
            max,
            cells: Vec::new(),
        })
    }

    /// Even-odd point-in-polygon on the ground plane. A point exactly on an edge may read
    /// either side, always the same way for the same input.
    fn contains(&self, x: f64, z: f64) -> bool {
        if x < self.min[0] || x > self.max[0] || z < self.min[1] || z > self.max[1] {
            return false;
        }
        let points = &self.polygon.points;
        let mut inside = false;
        let mut j = points.len() - 1;
        for (i, pi) in points.iter().enumerate() {
            let pj = points[j];
            if (pi[1] > z) != (pj[1] > z) {
                let cross = pj[0] + (z - pj[1]) * (pi[0] - pj[0]) / (pi[1] - pj[1]);
                if x < cross {
                    inside = !inside;
                }
            }
            j = i;
        }
        inside
    }
}

/// Which district every place on the ground is in: a [`DistrictRaster`] per leaf cell of the
/// world grid, polygon overrides over them, and a fallback district where nothing is painted
/// or outside the world. Rasters arrive and leave with their cells. An ECS resource.
#[derive(Clone, Debug)]
pub struct DistrictMap {
    grid: GridDesc,
    fallback: DistrictId,
    rasters: BTreeMap<CellId, DistrictRaster>,
    polygons: BTreeMap<PolygonId, PolygonEntry>,
    /// Polygon ids per cell, ascending, at the level that fits each polygon.
    buckets: BTreeMap<CellId, Vec<PolygonId>>,
    /// Bucket entries per level, so a lookup skips levels that hold no polygon.
    level_entries: [u32; GridDesc::MAX_LEVELS as usize],
    next_polygon: u32,
    /// Cooked polygons by leaf cell (POP-10), each read only inside its cell, in cook order.
    cell_polygons: BTreeMap<CellId, Vec<PolygonEntry>>,
}

impl Resource for DistrictMap {}

impl DistrictMap {
    /// An empty map over `grid`: everywhere reads `fallback`.
    pub fn new(grid: GridDesc, fallback: DistrictId) -> Self {
        Self {
            grid,
            fallback,
            rasters: BTreeMap::new(),
            polygons: BTreeMap::new(),
            buckets: BTreeMap::new(),
            level_entries: [0; GridDesc::MAX_LEVELS as usize],
            next_polygon: 0,
            cell_polygons: BTreeMap::new(),
        }
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// The district where nothing is painted.
    pub fn fallback(&self) -> DistrictId {
        self.fallback
    }

    /// The side of a raster texel: the leaf size over [`DISTRICT_RASTER_SIDE`].
    pub fn texel_size_m(&self) -> f64 {
        self.grid.cell_size_m(0) / DISTRICT_RASTER_SIDE as f64
    }

    /// Paints leaf `cell` with `raster`, replacing what it had.
    pub fn set_raster(
        &mut self,
        cell: CellId,
        raster: DistrictRaster,
    ) -> Result<(), PopulationError> {
        if !self.holds(cell) {
            return Err(PopulationError::NotALeafCell(cell));
        }
        self.rasters.insert(cell, raster);
        Ok(())
    }

    /// Takes leaf `cell`'s raster away, as when the cell unloads.
    pub fn remove_raster(&mut self, cell: CellId) -> Option<DistrictRaster> {
        self.rasters.remove(&cell)
    }

    pub fn raster(&self, cell: CellId) -> Option<&DistrictRaster> {
        self.rasters.get(&cell)
    }

    /// Gives leaf `cell` its cooked polygon overrides (a `.mdist` payload's, POP-10), replacing
    /// what it had. Each applies only inside the cell, so a polygon over many cells is carried,
    /// clipped, by each of them. Where they overlap, the highest priority wins, then the later
    /// in `polygons`; a polygon added with [`Self::add_polygon`] wins over them at equal
    /// priority. Refuses a cell that is not a leaf, and a polygon [`Self::add_polygon`] would.
    pub fn set_cell_polygons(
        &mut self,
        cell: CellId,
        polygons: Vec<DistrictPolygon>,
    ) -> Result<(), PopulationError> {
        if !self.holds(cell) {
            return Err(PopulationError::NotALeafCell(cell));
        }
        let entries = polygons
            .into_iter()
            .map(PolygonEntry::new)
            .collect::<Result<Vec<_>, _>>()?;
        if entries.is_empty() {
            self.cell_polygons.remove(&cell);
        } else {
            self.cell_polygons.insert(cell, entries);
        }
        Ok(())
    }

    /// Takes leaf `cell`'s cooked polygons away, as when the cell unloads. False when it had
    /// none.
    pub fn remove_cell_polygons(&mut self, cell: CellId) -> bool {
        self.cell_polygons.remove(&cell).is_some()
    }

    /// Leaf `cell`'s cooked polygons, in their order; empty when it has none.
    pub fn cell_polygons(&self, cell: CellId) -> impl Iterator<Item = &DistrictPolygon> + '_ {
        self.cell_polygons
            .get(&cell)
            .into_iter()
            .flatten()
            .map(|entry| &entry.polygon)
    }

    fn holds(&self, cell: CellId) -> bool {
        cell.level() == 0 && cell.slab() == 0 && self.grid.contains_cell(cell)
    }

    /// Leaf cells with a raster.
    pub fn raster_count(&self) -> usize {
        self.rasters.len()
    }

    /// Adds a polygon override. Refuses fewer than 3 or more than 4,096 corners, a corner that
    /// is not finite, and a polygon with no area.
    pub fn add_polygon(&mut self, polygon: DistrictPolygon) -> Result<PolygonId, PopulationError> {
        let PolygonEntry {
            polygon, min, max, ..
        } = PolygonEntry::new(polygon)?;
        let Some(next) = self.next_polygon.checked_add(1) else {
            return Err(PopulationError::Invalid(format!(
                "district {:?} polygon: the map has run out of polygon ids",
                polygon.district
            )));
        };
        let id = PolygonId(self.next_polygon);
        self.next_polygon = next;
        // The lowest level whose cells are at least as wide as the polygon: its bounds then
        // touch at most two by two cells there. Wider than the top cell: every top cell it
        // touches, of which a grid has few.
        let width = (max[0] - min[0]).max(max[1] - min[1]);
        let top = self.grid.top_level();
        let level = (0..=top)
            .find(|&l| self.grid.cell_size_m(l) >= width)
            .unwrap_or(top);
        let v = GridDesc::VERTICAL_HALF_EXTENT_M;
        let bounds = DAabb {
            min: WorldPos(DVec3::new(min[0], -v, min[1])),
            max: WorldPos(DVec3::new(max[0], v, max[1])),
        };
        let cells: Vec<CellId> = self.grid.cell_range(level, bounds).collect();
        for &cell in &cells {
            // Ids only grow, so pushing keeps each bucket ascending.
            self.buckets.entry(cell).or_default().push(id);
            self.level_entries[usize::from(level)] += 1;
        }
        self.polygons.insert(
            id,
            PolygonEntry {
                polygon,
                min,
                max,
                cells,
            },
        );
        Ok(id)
    }

    /// Removes a polygon override. False when the map has no such polygon.
    pub fn remove_polygon(&mut self, id: PolygonId) -> bool {
        let Some(entry) = self.polygons.remove(&id) else {
            return false;
        };
        for cell in entry.cells {
            if let Some(bucket) = self.buckets.get_mut(&cell) {
                bucket.retain(|p| *p != id);
                self.level_entries[usize::from(cell.level())] -= 1;
                if bucket.is_empty() {
                    self.buckets.remove(&cell);
                }
            }
        }
        true
    }

    pub fn polygon(&self, id: PolygonId) -> Option<&DistrictPolygon> {
        self.polygons.get(&id).map(|e| &e.polygon)
    }

    pub fn polygon_count(&self) -> usize {
        self.polygons.len()
    }

    /// The district at `pos` on the ground plane: the winning polygon that contains it, else
    /// its leaf cell's raster texel, else the fallback. Outside the world, or for a position
    /// that is not finite, the fallback. Never panics.
    pub fn district_at(&self, pos: WorldPos) -> DistrictId {
        let (x, z) = (pos.0.x, pos.0.z);
        let half = self.grid.world_half_extent_m;
        // Written so NaN fails it.
        if !(x.abs() <= half && z.abs() <= half) {
            return self.fallback;
        }
        let cell = CellId::from_world(pos, 0, &self.grid);
        if let Some(district) = self.polygon_at(pos, cell) {
            return district;
        }
        let Some(raster) = self.rasters.get(&cell) else {
            return self.fallback;
        };
        let size = self.grid.cell_size_m(0);
        let texel = |v: f64, index: u32| {
            let local = (v + half - f64::from(index) * size) / size * DISTRICT_RASTER_SIDE as f64;
            // `as usize` saturates, so rounding at the cell's edge stays in range.
            (local.floor() as usize).min(DISTRICT_RASTER_SIDE - 1)
        };
        raster.get(texel(x, cell.x()), texel(z, cell.y()))
    }

    /// The winning polygon at `pos`, whose leaf cell is `leaf`: the map's own polygons win
    /// over the cell's cooked ones at equal priority.
    fn polygon_at(&self, pos: WorldPos, leaf: CellId) -> Option<DistrictId> {
        let cooked = self.cell_polygons.get(&leaf).and_then(|entries| {
            entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.contains(pos.0.x, pos.0.z))
                .max_by_key(|(i, e)| (e.polygon.priority, *i))
                .map(|(_, e)| (e.polygon.priority, e.polygon.district))
        });
        match (self.map_polygon_at(pos), cooked) {
            (Some((p, district)), Some((c, _))) if p >= c => Some(district),
            (_, Some((_, district))) => Some(district),
            (best, None) => best.map(|(_, district)| district),
        }
    }

    fn map_polygon_at(&self, pos: WorldPos) -> Option<(i32, DistrictId)> {
        if self.polygons.is_empty() {
            return None;
        }
        let mut best: Option<(i32, PolygonId, DistrictId)> = None;
        for level in 0..=self.grid.top_level() {
            if self.level_entries[usize::from(level)] == 0 {
                continue;
            }
            let cell = CellId::from_world(pos, level, &self.grid);
            let Some(bucket) = self.buckets.get(&cell) else {
                continue;
            };
            for id in bucket {
                let entry = &self.polygons[id];
                let rank = (entry.polygon.priority, *id);
                if best.is_some_and(|(p, i, _)| (p, i) >= rank) {
                    continue;
                }
                if entry.contains(pos.0.x, pos.0.z) {
                    best = Some((rank.0, rank.1, entry.polygon.district));
                }
            }
        }
        best.map(|(priority, _, district)| (priority, district))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: DistrictId = DistrictId(1);
    const B: DistrictId = DistrictId(2);
    const C: DistrictId = DistrictId(3);
    const FALLBACK: DistrictId = DistrictId(0);

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    /// A 4 × 4 leaf world (512 m) of 128 m cells, three levels.
    fn small_grid() -> GridDesc {
        GridDesc::new(128.0, 3, 2, 64.0).unwrap()
    }

    fn square(
        district: DistrictId,
        priority: i32,
        min: [f64; 2],
        max: [f64; 2],
    ) -> DistrictPolygon {
        DistrictPolygon {
            district,
            priority,
            points: vec![min, [max[0], min[1]], max, [min[0], max[1]]],
        }
    }

    #[test]
    fn raster_texels_cover_their_16_m_squares() {
        let grid = GridDesc::default();
        let mut map = DistrictMap::new(grid, FALLBACK);
        assert_eq!(map.texel_size_m(), 16.0);
        let cell = CellId::from_world(at(10.0, 10.0), 0, &grid);
        let mut raster = DistrictRaster::filled(FALLBACK);
        for z in 0..DISTRICT_RASTER_SIDE {
            for x in 0..DISTRICT_RASTER_SIDE {
                raster.set(x, z, DistrictId((z * 8 + x) as u16 + 100));
            }
        }
        map.set_raster(cell, raster).unwrap();
        let min = cell.bounds(&grid).min.0;
        for z in 0..8u16 {
            for x in 0..8u16 {
                let want = DistrictId(z * 8 + x + 100);
                // Both corners just inside the texel, and its centre.
                for (dx, dz) in [(0.001, 0.001), (8.0, 8.0), (15.999, 15.999)] {
                    let p = at(
                        min.x + f64::from(x) * 16.0 + dx,
                        min.z + f64::from(z) * 16.0 + dz,
                    );
                    assert_eq!(map.district_at(p), want, "texel ({x}, {z}) at {dx}");
                }
            }
        }
        assert_eq!(map.raster_count(), 1);
    }

    #[test]
    fn cells_without_a_raster_read_the_fallback() {
        let grid = small_grid();
        let mut map = DistrictMap::new(grid, FALLBACK);
        let cell = CellId::from_world(at(-200.0, -200.0), 0, &grid);
        map.set_raster(cell, DistrictRaster::filled(A)).unwrap();
        assert_eq!(map.district_at(at(-200.0, -200.0)), A);
        assert_eq!(map.district_at(at(200.0, 200.0)), FALLBACK);
        // Outside the world and non-finite positions read the fallback, not an edge cell.
        assert_eq!(map.district_at(at(-300.0, -200.0)), FALLBACK);
        assert_eq!(map.district_at(at(f64::NAN, -200.0)), FALLBACK);
        assert_eq!(map.district_at(at(-200.0, f64::NEG_INFINITY)), FALLBACK);
        assert_eq!(map.remove_raster(cell), Some(DistrictRaster::filled(A)));
        assert_eq!(map.district_at(at(-200.0, -200.0)), FALLBACK);
    }

    #[test]
    fn set_raster_refuses_cells_that_are_not_leaves() {
        let grid = small_grid();
        let mut map = DistrictMap::new(grid, FALLBACK);
        let leaf = CellId::from_world(at(0.0, 0.0), 0, &grid);
        let raster = DistrictRaster::filled(A);
        let parent = leaf.parent().unwrap();
        let outside = CellId::new(0, 4, 0, 0).unwrap();
        let slab = leaf.with_slab(CellId::GROUND_SLAB).unwrap();
        for cell in [parent, outside, slab] {
            assert_eq!(
                map.set_raster(cell, raster.clone()),
                Err(PopulationError::NotALeafCell(cell))
            );
        }
        map.set_raster(leaf, raster).unwrap();
    }

    #[test]
    fn polygons_override_the_raster_by_priority_then_order() {
        let grid = small_grid();
        let mut map = DistrictMap::new(grid, FALLBACK);
        for cell in grid.cell_range(0, grid.world_bounds()) {
            map.set_raster(cell, DistrictRaster::filled(A)).unwrap();
        }
        // A low-priority square across the origin, a high-priority one inside it, and a later
        // square of the same low priority overlapping the first.
        map.add_polygon(square(B, 0, [-100.0, -100.0], [100.0, 100.0]))
            .unwrap();
        map.add_polygon(square(C, 5, [-10.0, -10.0], [10.0, 10.0]))
            .unwrap();
        map.add_polygon(square(DistrictId(4), 0, [50.0, 50.0], [150.0, 150.0]))
            .unwrap();
        assert_eq!(map.district_at(at(-50.0, -50.0)), B);
        assert_eq!(map.district_at(at(0.0, 0.0)), C);
        assert_eq!(map.district_at(at(75.0, 75.0)), DistrictId(4));
        assert_eq!(map.district_at(at(120.0, 120.0)), DistrictId(4));
        assert_eq!(map.district_at(at(200.0, -200.0)), A);
        assert_eq!(map.polygon_count(), 3);
    }

    #[test]
    fn removing_a_polygon_restores_what_was_under_it() {
        let grid = small_grid();
        let mut map = DistrictMap::new(grid, FALLBACK);
        let base = map
            .add_polygon(square(B, 0, [-250.0, -250.0], [250.0, 250.0]))
            .unwrap();
        let top = map
            .add_polygon(square(C, 1, [-20.0, -20.0], [20.0, 20.0]))
            .unwrap();
        assert_eq!(map.district_at(at(0.0, 0.0)), C);
        assert!(map.remove_polygon(top));
        assert!(!map.remove_polygon(top));
        assert_eq!(map.district_at(at(0.0, 0.0)), B);
        assert!(map.remove_polygon(base));
        assert_eq!(map.district_at(at(0.0, 0.0)), FALLBACK);
        assert!(map.buckets.is_empty());
        assert!(map.level_entries.iter().all(|n| *n == 0));
    }

    #[test]
    fn cell_polygons_apply_inside_their_cell_and_yield_to_map_polygons() {
        let grid = small_grid();
        let mut map = DistrictMap::new(grid, FALLBACK);
        let cell = CellId::from_world(at(1.0, 1.0), 0, &grid);
        let bounds = cell.bounds(&grid);
        let (x0, z0) = (bounds.min.0.x, bounds.min.0.z);
        let (x1, z1) = (bounds.max.0.x, bounds.max.0.z);
        // A cooked polygon wider than its cell reads only inside it; a later one of the same
        // priority wins where they overlap, a lower one never.
        let wide = square(A, 0, [x0 - 50.0, z0 - 50.0], [x1 + 50.0, z1 + 50.0]);
        let later = square(B, 0, [x0, z0], [x0 + 10.0, z0 + 10.0]);
        let lower = square(C, -1, [x0, z0], [x1, z1]);
        map.set_cell_polygons(cell, vec![wide, later, lower])
            .unwrap();
        assert_eq!(map.cell_polygons(cell).count(), 3);
        assert_eq!(map.district_at(at(x0 + 5.0, z0 + 5.0)), B);
        assert_eq!(map.district_at(at(x0 + 20.0, z0 + 20.0)), A);
        assert_eq!(map.district_at(at(x0 - 5.0, z0 + 5.0)), FALLBACK);
        // A map polygon of the same priority wins; one of lower priority does not.
        let over = map
            .add_polygon(square(C, 0, [x0, z0], [x0 + 30.0, z0 + 30.0]))
            .unwrap();
        assert_eq!(map.district_at(at(x0 + 5.0, z0 + 5.0)), C);
        map.remove_polygon(over);
        map.add_polygon(square(C, -5, [x0, z0], [x0 + 30.0, z0 + 30.0]))
            .unwrap();
        assert_eq!(map.district_at(at(x0 + 5.0, z0 + 5.0)), B);
        assert!(map.remove_cell_polygons(cell));
        assert!(!map.remove_cell_polygons(cell));
        assert_eq!(map.district_at(at(x0 + 5.0, z0 + 5.0)), C);
        // Not a leaf, or a bad polygon: refused, and the cell keeps what it had.
        assert!(map
            .set_cell_polygons(cell.parent().unwrap(), Vec::new())
            .is_err());
        let flat = DistrictPolygon {
            district: A,
            priority: 0,
            points: vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]],
        };
        assert!(map.set_cell_polygons(cell, vec![flat]).is_err());
        assert_eq!(map.cell_polygons(cell).count(), 0);
    }

    #[test]
    fn polygon_validation_refuses_degenerate_shapes() {
        let mut map = DistrictMap::new(small_grid(), FALLBACK);
        let bad = [
            vec![[0.0, 0.0], [1.0, 1.0]],
            vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]],
            vec![[0.0, 0.0], [1.0, f64::NAN], [2.0, 0.0]],
            vec![[0.0, 0.0], [f64::INFINITY, 1.0], [2.0, 0.0]],
            vec![[0.0, 0.0]; MAX_POLYGON_POINTS + 1],
        ];
        for points in bad {
            let polygon = DistrictPolygon {
                district: A,
                priority: 0,
                points,
            };
            assert!(matches!(
                map.add_polygon(polygon),
                Err(PopulationError::Invalid(_))
            ));
        }
        assert_eq!(map.polygon_count(), 0);
        // A concave polygon fills even-odd: the notch of a U reads the fallback.
        let u = DistrictPolygon {
            district: A,
            priority: 0,
            points: vec![
                [0.0, 0.0],
                [30.0, 0.0],
                [30.0, 30.0],
                [20.0, 30.0],
                [20.0, 10.0],
                [10.0, 10.0],
                [10.0, 30.0],
                [0.0, 30.0],
            ],
        };
        map.add_polygon(u).unwrap();
        assert_eq!(map.district_at(at(5.0, 20.0)), A);
        assert_eq!(map.district_at(at(15.0, 20.0)), FALLBACK);
        assert_eq!(map.district_at(at(15.0, 5.0)), A);
    }
}
