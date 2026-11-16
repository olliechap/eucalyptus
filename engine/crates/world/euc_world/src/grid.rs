//! The cell grid: [`GridDesc`], [`CellId`] and the loose assignment of bounds to cells.

use std::fmt;

use euc_math::{DAabb, DVec3, WorldPos};

use crate::WorldError;

const LEVEL_BITS: u32 = 4;
const SLAB_BITS: u32 = 6;
const COORD_BITS: u32 = 27;
const COORD_MASK: u64 = (1 << COORD_BITS) - 1;
const SLAB_MASK: u64 = (1 << SLAB_BITS) - 1;
const Y_SHIFT: u32 = COORD_BITS;
const SLAB_SHIFT: u32 = 2 * COORD_BITS;
const LEVEL_SHIFT: u32 = SLAB_SHIFT + SLAB_BITS;

/// Packed cell identifier: `| level:4 | slab:6 | y:27 | x:27 |`.
///
/// `x` and `y` count cells of the cell's own level from the world's minimum corner, `x` along
/// world X and `y` along world Z. `slab` is 0 for a cell that spans every height, which
/// is every cell until vertical slabs are cooked (WPART-18); slabs 1 to 63 are layers
/// [`GridDesc::slab_height_m`] tall, with slab 32 starting at height 0.
///
/// Ordering is by the packed value: level, then slab, then `y`, then `x`. For the manifest's
/// order use [`CellId::morton_key`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellId(u64);

impl CellId {
    /// Highest level a `CellId` can hold.
    pub const MAX_LEVEL: u8 = (1 << LEVEL_BITS) - 1;
    /// Highest `x` or `y` a `CellId` can hold.
    pub const MAX_COORD: u32 = COORD_MASK as u32;
    /// Highest vertical slab.
    pub const MAX_SLAB: u8 = SLAB_MASK as u8;
    /// The slab that starts at height 0.
    pub const GROUND_SLAB: u8 = 32;

    /// A cell from its fields, or `None` when one does not fit its bits.
    pub fn new(level: u8, x: u32, y: u32, slab: u8) -> Option<CellId> {
        if level > Self::MAX_LEVEL || x > Self::MAX_COORD || y > Self::MAX_COORD {
            return None;
        }
        if slab > Self::MAX_SLAB {
            return None;
        }
        Some(Self::pack(level, x, y, slab))
    }

    fn pack(level: u8, x: u32, y: u32, slab: u8) -> CellId {
        CellId(
            (u64::from(level) << LEVEL_SHIFT)
                | (u64::from(slab) << SLAB_SHIFT)
                | (u64::from(y) << Y_SHIFT)
                | u64::from(x),
        )
    }

    /// The cell of `level` that holds `pos`, with slab 0. A position outside the world gives
    /// the nearest edge cell, and a level above the grid's top gives the top level;
    /// [`GridDesc::world_bounds`] says whether `pos` is inside.
    pub fn from_world(pos: WorldPos, level: u8, grid: &GridDesc) -> CellId {
        let level = level.min(grid.top_level());
        let size = grid.cell_size_m(level);
        let last = i64::from(grid.cells_per_side(level)) - 1;
        // `as i64` saturates and maps NaN to 0, so any input lands on a cell.
        let index =
            |v: f64| (((v + grid.world_half_extent_m) / size).floor() as i64).clamp(0, last) as u32;
        Self::pack(level, index(pos.0.x), index(pos.0.z), 0)
    }

    /// The packed value.
    pub fn to_bits(self) -> u64 {
        self.0
    }

    /// A cell from its packed value. Every `u64` is a well-formed id; whether a grid has the
    /// cell is [`GridDesc::contains_cell`].
    pub fn from_bits(bits: u64) -> CellId {
        CellId(bits)
    }

    pub fn level(self) -> u8 {
        (self.0 >> LEVEL_SHIFT) as u8
    }

    pub fn x(self) -> u32 {
        (self.0 & COORD_MASK) as u32
    }

    pub fn y(self) -> u32 {
        ((self.0 >> Y_SHIFT) & COORD_MASK) as u32
    }

    pub fn slab(self) -> u8 {
        ((self.0 >> SLAB_SHIFT) & SLAB_MASK) as u8
    }

    /// The same cell in another vertical slab, or `None` past [`CellId::MAX_SLAB`].
    pub fn with_slab(self, slab: u8) -> Option<CellId> {
        CellId::new(self.level(), self.x(), self.y(), slab)
    }

    /// The cell one level up that covers this one, in the same slab. `None` at
    /// [`CellId::MAX_LEVEL`]; a grid's own top is lower ([`GridDesc::contains_cell`]).
    pub fn parent(self) -> Option<CellId> {
        if self.level() == Self::MAX_LEVEL {
            return None;
        }
        Some(Self::pack(
            self.level() + 1,
            self.x() >> 1,
            self.y() >> 1,
            self.slab(),
        ))
    }

    /// The four cells one level down that this one covers, in the same slab, in `(y, x)`
    /// order. Empty at level 0.
    pub fn children(self) -> impl Iterator<Item = CellId> {
        let count = if self.level() == 0 { 0u32 } else { 4 };
        (0..count).map(move |i| {
            Self::pack(
                self.level() - 1,
                (self.x() << 1) | (i & 1),
                (self.y() << 1) | (i >> 1),
                self.slab(),
            )
        })
    }

    /// World-space bounds. A slab-0 cell spans every height the engine uses, from minus to plus
    /// [`GridDesc::VERTICAL_HALF_EXTENT_M`].
    pub fn bounds(self, grid: &GridDesc) -> DAabb {
        self.bounds_grown(grid, 0.0)
    }

    /// The cell's bounds grown by half a cell on each side on the ground plane, and by half a
    /// slab up and down when the cell has a slab. An object assigned to this cell lies inside
    /// them ([`GridDesc::assign`]).
    pub fn loose_bounds(self, grid: &GridDesc) -> DAabb {
        self.bounds_grown(grid, 0.5)
    }

    fn bounds_grown(self, grid: &GridDesc, grow: f64) -> DAabb {
        let size = grid.cell_size_m(self.level());
        let half = grid.world_half_extent_m;
        let pad = size * grow;
        let min_x = f64::from(self.x()) * size - half;
        let min_z = f64::from(self.y()) * size - half;
        let (min_y, max_y) = match self.slab() {
            0 => (
                -GridDesc::VERTICAL_HALF_EXTENT_M,
                GridDesc::VERTICAL_HALF_EXTENT_M,
            ),
            slab => {
                let h = grid.slab_height_m;
                let base = (f64::from(slab) - f64::from(Self::GROUND_SLAB)) * h;
                (base - h * grow, base + h + h * grow)
            }
        };
        DAabb {
            min: WorldPos(DVec3::new(min_x - pad, min_y, min_z - pad)),
            max: WorldPos(DVec3::new(min_x + size + pad, max_y, min_z + size + pad)),
        }
    }

    /// Sort key for the manifest: level, then the Morton (Z-order) index of `(x, y)`, then
    /// slab, so the cells of one level that are near each other on the ground are near each
    /// other in the order.
    pub fn morton_key(self) -> u64 {
        (u64::from(self.level()) << LEVEL_SHIFT)
            | (interleave(self.x(), self.y()) << SLAB_BITS)
            | u64::from(self.slab())
    }
}

impl fmt::Debug for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CellId({self})")
    }
}

/// `L<level>:<x>,<y>`, with `/s<slab>` when the cell has a slab.
impl fmt::Display for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L{}:{},{}", self.level(), self.x(), self.y())?;
        if self.slab() != 0 {
            write!(f, "/s{}", self.slab())?;
        }
        Ok(())
    }
}

/// Spreads the low 27 bits of `v` so there is a zero between each.
fn spread(v: u32) -> u64 {
    let mut v = u64::from(v) & COORD_MASK;
    v = (v | (v << 16)) & 0x0000_FFFF_0000_FFFF;
    v = (v | (v << 8)) & 0x00FF_00FF_00FF_00FF;
    v = (v | (v << 4)) & 0x0F0F_0F0F_0F0F_0F0F;
    v = (v | (v << 2)) & 0x3333_3333_3333_3333;
    v = (v | (v << 1)) & 0x5555_5555_5555_5555;
    v
}

/// 54-bit Morton index: `x` in the even bits, `y` in the odd bits.
fn interleave(x: u32, y: u32) -> u64 {
    spread(x) | (spread(y) << 1)
}

/// One world's cell grid. The world is a square on the ground plane, centred on the world
/// origin, `2^k` leaf cells per side; level `n` cells are `2^n` leaves per side.
///
/// Build one with [`GridDesc::new`], or check a hand-filled one with [`GridDesc::validate`]:
/// the other functions expect a valid grid. A world's grid is fixed when the world is cooked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GridDesc {
    /// Edge of a level-0 cell, in metres.
    pub leaf_size_m: f64,
    /// Number of levels, `1..=16`. The top level is `levels - 1`.
    pub levels: u8,
    /// Half the world's side, in metres: `leaf_size_m × 2^(k-1)`.
    pub world_half_extent_m: f64,
    /// Height of one vertical slab, in metres.
    pub slab_height_m: f64,
}

impl Default for GridDesc {
    /// 128 m leaves, 8 levels (L7 is 16 km), 1,024 leaves per side (131 km) and 64 m slabs:
    /// the defaults of `world.leaf_size_m`, `world.grid_levels`, `world.size_log2` and
    /// `world.slab_height_m`.
    fn default() -> Self {
        Self {
            leaf_size_m: 128.0,
            levels: 8,
            world_half_extent_m: 65_536.0,
            slab_height_m: 64.0,
        }
    }
}

impl GridDesc {
    /// Most levels a grid can have.
    pub const MAX_LEVELS: u8 = CellId::MAX_LEVEL + 1;
    /// Half the height of the world and of every slab-0 cell, in metres (2^20, about
    /// 1,049 km): the same for every grid, so a small world still holds tall things.
    pub const VERTICAL_HALF_EXTENT_M: f64 = 1_048_576.0;
    /// Largest `size_log2`: a `CellId` coordinate has 27 bits.
    pub const MAX_SIZE_LOG2: u8 = COORD_BITS as u8;

    /// A grid of `2^size_log2` leaf cells per side.
    pub fn new(
        leaf_size_m: f64,
        levels: u8,
        size_log2: u8,
        slab_height_m: f64,
    ) -> Result<GridDesc, WorldError> {
        if size_log2 > Self::MAX_SIZE_LOG2 {
            return Err(WorldError::BadGrid(format!(
                "size_log2 {size_log2} is above {}",
                Self::MAX_SIZE_LOG2
            )));
        }
        let grid = GridDesc {
            leaf_size_m,
            levels,
            world_half_extent_m: leaf_size_m * (1u64 << size_log2) as f64 * 0.5,
            slab_height_m,
        };
        grid.validate()?;
        Ok(grid)
    }

    /// Checks that the fields describe a usable grid: positive finite sizes, 1 to 16 levels,
    /// a side of a power-of-two number of leaves no greater than `2^27`, and a top level no
    /// larger than the world.
    pub fn validate(&self) -> Result<(), WorldError> {
        let bad = |why: String| Err(WorldError::BadGrid(why));
        if !(self.leaf_size_m.is_finite() && self.leaf_size_m > 0.0) {
            return bad(format!("leaf_size_m is {}", self.leaf_size_m));
        }
        if !(self.slab_height_m.is_finite() && self.slab_height_m > 0.0) {
            return bad(format!("slab_height_m is {}", self.slab_height_m));
        }
        if self.levels == 0 || self.levels > Self::MAX_LEVELS {
            return bad(format!(
                "levels is {}, not 1 to {}",
                self.levels,
                Self::MAX_LEVELS
            ));
        }
        let leaves = self.world_half_extent_m * 2.0 / self.leaf_size_m;
        let max_leaves = (1u64 << Self::MAX_SIZE_LOG2) as f64;
        if !(leaves.is_finite() && (1.0..=max_leaves).contains(&leaves)) {
            return bad(format!(
                "the world is {leaves} leaf cells per side, not 1 to 2^{}",
                Self::MAX_SIZE_LOG2
            ));
        }
        // In range and whole, so the cast is exact.
        if leaves.fract() != 0.0 || !(leaves as u64).is_power_of_two() {
            return bad(format!(
                "the world is {leaves} leaf cells per side, not a power of two"
            ));
        }
        if u32::from(self.levels) - 1 > (leaves as u64).trailing_zeros() {
            return bad(format!(
                "{} levels make the top cell larger than a world of {leaves} leaf cells per side",
                self.levels
            ));
        }
        Ok(())
    }

    /// `k`, where the world is `2^k` leaf cells per side.
    pub fn size_log2(&self) -> u8 {
        self.cells_per_side(0).trailing_zeros() as u8
    }

    /// The highest level, `levels - 1`.
    pub fn top_level(&self) -> u8 {
        self.levels.saturating_sub(1)
    }

    /// Edge of a cell of `level`, in metres.
    pub fn cell_size_m(&self, level: u8) -> f64 {
        self.leaf_size_m * (1u64 << level.min(CellId::MAX_LEVEL)) as f64
    }

    /// Cells of `level` along one side of the world.
    pub fn cells_per_side(&self, level: u8) -> u32 {
        (self.world_half_extent_m * 2.0 / self.cell_size_m(level)) as u32
    }

    /// The whole world: the square on the ground plane, and
    /// [`GridDesc::VERTICAL_HALF_EXTENT_M`] up and down.
    pub fn world_bounds(&self) -> DAabb {
        let h = self.world_half_extent_m;
        let v = Self::VERTICAL_HALF_EXTENT_M;
        DAabb {
            min: WorldPos(DVec3::new(-h, -v, -h)),
            max: WorldPos(DVec3::new(h, v, h)),
        }
    }

    /// True when the grid has `cell`: its level exists and its coordinates are inside the
    /// world.
    pub fn contains_cell(&self, cell: CellId) -> bool {
        if cell.level() > self.top_level() {
            return false;
        }
        let side = self.cells_per_side(cell.level());
        cell.x() < side && cell.y() < side
    }

    /// The slab-0 cells of `level` whose bounds overlap or touch `bounds` on the ground plane,
    /// in `(y, x)` order. Empty when `bounds` misses the world or `level` is above the top.
    pub fn cell_range(&self, level: u8, bounds: DAabb) -> CellRange {
        let empty = CellRange {
            level,
            x0: 0,
            x1: 0,
            y1: 0,
            x: 0,
            y: 1,
        };
        if level > self.top_level() {
            return empty;
        }
        let half = self.world_half_extent_m;
        let size = self.cell_size_m(level);
        let last = i64::from(self.cells_per_side(level)) - 1;
        let span = |min: f64, max: f64| {
            // Written so a NaN fails the test.
            if !(min <= max && max >= -half && min <= half) {
                return None;
            }
            let lo = (((min + half) / size).floor() as i64).clamp(0, last) as u32;
            let hi = (((max + half) / size).floor() as i64).clamp(0, last) as u32;
            Some((lo, hi))
        };
        let (Some((x0, x1)), Some((y0, y1))) = (
            span(bounds.min.0.x, bounds.max.0.x),
            span(bounds.min.0.z, bounds.max.0.z),
        ) else {
            return empty;
        };
        CellRange {
            level,
            x0,
            x1,
            y1,
            x: x0,
            y: y0,
        }
    }

    /// The one cell an object belongs to, from its streaming bounds (its bounds grown by the
    /// distance it must be visible from).
    ///
    /// The cell is the one that holds the centre of the bounds, at the lowest level whose
    /// cells are at least as large as the bounds on the ground plane, so the cell's
    /// [`CellId::loose_bounds`] contain the object and an object never splits across cells.
    /// Always slab 0. [`CellAssignment::contained`] is false when no cell can hold the
    /// object: it is larger than a top-level cell, or its centre is outside the world.
    pub fn assign(&self, streaming_bounds: DAabb) -> CellAssignment {
        let size = streaming_bounds.size();
        let extent = size.x.max(size.z);
        let centre = streaming_bounds.center();
        let top = self.top_level();
        let half = self.world_half_extent_m;
        // An edge cell's loose bounds reach past the world, so the centre is checked too.
        let inside = centre.0.x.abs() <= half && centre.0.z.abs() <= half;
        let mut level = 0;
        while level < top && self.cell_size_m(level) < extent {
            level += 1;
        }
        loop {
            let cell = CellId::from_world(centre, level, self);
            let contained = inside && cell.loose_bounds(self).contains(streaming_bounds);
            // Rounding at a cell edge can leave the bounds a hair outside; the next level has
            // room to spare.
            if contained || level == top {
                return CellAssignment { cell, contained };
            }
            level += 1;
        }
    }
}

/// Result of [`GridDesc::assign`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellAssignment {
    pub cell: CellId,
    /// True when the object's centre is inside the world and the cell's loose bounds contain
    /// its streaming bounds.
    pub contained: bool,
}

/// Iterator over a rectangle of cells of one level ([`GridDesc::cell_range`]).
#[derive(Clone, Debug)]
pub struct CellRange {
    level: u8,
    x0: u32,
    x1: u32,
    y1: u32,
    x: u32,
    y: u32,
}

impl Iterator for CellRange {
    type Item = CellId;

    fn next(&mut self) -> Option<CellId> {
        if self.y > self.y1 {
            return None;
        }
        let cell = CellId::pack(self.level, self.x, self.y, 0);
        if self.x == self.x1 {
            self.x = self.x0;
            self.y += 1;
        } else {
            self.x += 1;
        }
        Some(cell)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.y > self.y1 {
            return (0, Some(0));
        }
        let width = u64::from(self.x1 - self.x0) + 1;
        let left = u64::from(self.y1 - self.y) * width + u64::from(self.x1 - self.x) + 1;
        let left = usize::try_from(left).unwrap_or(usize::MAX);
        (left, Some(left))
    }
}

impl ExactSizeIterator for CellRange {}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn aabb(min: [f64; 3], max: [f64; 3]) -> DAabb {
        DAabb {
            min: pos(min[0], min[1], min[2]),
            max: pos(max[0], max[1], max[2]),
        }
    }

    #[test]
    fn cell_id_packs_and_unpacks_every_field() {
        let cell = CellId::new(7, 123_456, CellId::MAX_COORD, 41).unwrap();
        assert_eq!(
            (cell.level(), cell.x(), cell.y(), cell.slab()),
            (7, 123_456, CellId::MAX_COORD, 41)
        );
        assert_eq!(CellId::from_bits(cell.to_bits()), cell);
        // The layout the module spec gives: | level:4 | slab:6 | y:27 | x:27 |.
        assert_eq!(
            cell.to_bits(),
            (7u64 << 60) | (41u64 << 54) | (u64::from(CellId::MAX_COORD) << 27) | 123_456
        );
        let all = CellId::from_bits(u64::MAX);
        assert_eq!(
            (all.level(), all.x(), all.y(), all.slab()),
            (
                CellId::MAX_LEVEL,
                CellId::MAX_COORD,
                CellId::MAX_COORD,
                CellId::MAX_SLAB
            )
        );
    }

    #[test]
    fn cell_id_new_refuses_fields_that_do_not_fit() {
        assert!(CellId::new(16, 0, 0, 0).is_none());
        assert!(CellId::new(0, CellId::MAX_COORD + 1, 0, 0).is_none());
        assert!(CellId::new(0, 0, CellId::MAX_COORD + 1, 0).is_none());
        assert!(CellId::new(0, 0, 0, 64).is_none());
        assert!(CellId::new(15, CellId::MAX_COORD, CellId::MAX_COORD, 63).is_some());
    }

    #[test]
    fn cell_id_orders_by_level_then_slab_then_y_then_x() {
        let mut cells = [
            CellId::new(1, 0, 0, 0).unwrap(),
            CellId::new(0, 5, 1, 0).unwrap(),
            CellId::new(0, 0, 0, 1).unwrap(),
            CellId::new(0, 9, 0, 0).unwrap(),
            CellId::new(0, 0, 1, 0).unwrap(),
        ];
        cells.sort();
        let text: Vec<String> = cells.iter().map(ToString::to_string).collect();
        assert_eq!(text, ["L0:9,0", "L0:0,1", "L0:5,1", "L0:0,0/s1", "L1:0,0"]);
        assert_eq!(format!("{:?}", cells[3]), "CellId(L0:0,0/s1)");
    }

    #[test]
    fn parent_and_children_are_inverse() {
        let cell = CellId::new(3, 10, 21, 5).unwrap();
        let children: Vec<CellId> = cell.children().collect();
        assert_eq!(
            children,
            [
                CellId::new(2, 20, 42, 5).unwrap(),
                CellId::new(2, 21, 42, 5).unwrap(),
                CellId::new(2, 20, 43, 5).unwrap(),
                CellId::new(2, 21, 43, 5).unwrap(),
            ]
        );
        for child in children {
            assert_eq!(child.parent(), Some(cell));
        }
        assert_eq!(CellId::new(0, 3, 3, 0).unwrap().children().count(), 0);
        assert_eq!(CellId::new(15, 0, 0, 0).unwrap().parent(), None);
    }

    #[test]
    fn children_tile_their_parent_exactly() {
        let grid = GridDesc::default();
        let cell = CellId::new(4, 17, 30, 0).unwrap();
        let parent = cell.bounds(&grid);
        let mut union: Option<DAabb> = None;
        for child in cell.children() {
            let b = child.bounds(&grid);
            assert!(parent.contains(b));
            assert_eq!(b.size().x, grid.cell_size_m(3));
            union = Some(union.map_or(b, |u| u.union(b)));
        }
        assert_eq!(union, Some(parent));
    }

    #[test]
    fn default_grid_matches_the_spec_table() {
        let grid = GridDesc::default();
        grid.validate().unwrap();
        assert_eq!(grid, GridDesc::new(128.0, 8, 10, 64.0).unwrap());
        assert_eq!(grid.size_log2(), 10);
        assert_eq!(grid.top_level(), 7);
        assert_eq!(grid.cell_size_m(0), 128.0);
        assert_eq!(grid.cell_size_m(3), 1_024.0);
        assert_eq!(grid.cell_size_m(7), 16_384.0);
        assert_eq!(grid.cells_per_side(0), 1_024);
        assert_eq!(grid.cells_per_side(7), 8);
        assert_eq!(
            grid.world_bounds().size(),
            DVec3::new(131_072.0, 2_097_152.0, 131_072.0)
        );
    }

    #[test]
    fn validate_refuses_grids_no_world_can_use() {
        let bad = |g: GridDesc| matches!(g.validate(), Err(WorldError::BadGrid(_)));
        let ok = GridDesc::default();
        assert!(bad(GridDesc {
            leaf_size_m: 0.0,
            ..ok
        }));
        assert!(bad(GridDesc {
            leaf_size_m: f64::NAN,
            ..ok
        }));
        assert!(bad(GridDesc {
            leaf_size_m: f64::INFINITY,
            ..ok
        }));
        assert!(bad(GridDesc {
            slab_height_m: -1.0,
            ..ok
        }));
        assert!(bad(GridDesc { levels: 0, ..ok }));
        assert!(bad(GridDesc { levels: 17, ..ok }));
        // 1,000 leaves per side is not a power of two.
        assert!(bad(GridDesc {
            world_half_extent_m: 64_000.0,
            ..ok
        }));
        assert!(bad(GridDesc {
            world_half_extent_m: f64::NAN,
            ..ok
        }));
        // 12 levels need at least 2^11 leaves per side.
        assert!(bad(GridDesc { levels: 12, ..ok }));
        assert!(GridDesc::new(128.0, 11, 10, 64.0).is_ok());
        assert!(GridDesc::new(128.0, 12, 10, 64.0).is_err());
        assert!(GridDesc::new(128.0, 8, 28, 64.0).is_err());
        assert!(GridDesc::new(1.0, 16, 27, 64.0).is_ok());
        // A leaf size that is not a power of two is fine.
        let odd = GridDesc::new(100.0, 4, 5, 50.0).unwrap();
        assert_eq!(odd.world_half_extent_m, 1_600.0);
        assert_eq!(odd.cells_per_side(3), 4);
    }

    #[test]
    fn from_world_finds_the_cell_that_holds_a_position() {
        let grid = GridDesc::default();
        let origin = CellId::from_world(WorldPos::ORIGIN, 0, &grid);
        assert_eq!((origin.x(), origin.y(), origin.slab()), (512, 512, 0));
        // X maps to x, Z to y; height does not matter.
        let cell = CellId::from_world(pos(-65_536.0 + 300.0, 9_000.0, 1.0), 0, &grid);
        assert_eq!((cell.x(), cell.y()), (2, 512));
        let just_below = CellId::from_world(pos(-0.001, 0.0, -0.001), 0, &grid);
        assert_eq!((just_below.x(), just_below.y()), (511, 511));
        let coarse = CellId::from_world(pos(-0.001, 0.0, 20_000.0), 7, &grid);
        assert_eq!((coarse.level(), coarse.x(), coarse.y()), (7, 3, 5));
        for level in 0..grid.levels {
            let p = pos(12_345.678, -3.0, -54_321.5);
            let cell = CellId::from_world(p, level, &grid);
            assert!(grid.contains_cell(cell));
            assert!(cell.bounds(&grid).contains_point(p));
            if level > 0 {
                assert_eq!(CellId::from_world(p, level - 1, &grid).parent(), Some(cell));
            }
        }
    }

    #[test]
    fn from_world_clamps_outside_positions_and_levels() {
        let grid = GridDesc::default();
        let far = CellId::from_world(pos(1.0e12, 0.0, -1.0e12), 0, &grid);
        assert_eq!((far.x(), far.y()), (1_023, 0));
        let edge = CellId::from_world(pos(65_536.0, 0.0, 65_536.0), 0, &grid);
        assert_eq!((edge.x(), edge.y()), (1_023, 1_023));
        let nan = CellId::from_world(pos(f64::NAN, 0.0, f64::INFINITY), 0, &grid);
        assert_eq!((nan.x(), nan.y()), (0, 1_023));
        assert_eq!(CellId::from_world(WorldPos::ORIGIN, 15, &grid).level(), 7);
    }

    #[test]
    fn bounds_cover_the_cell_and_slabs_stack_from_the_ground() {
        let grid = GridDesc::default();
        let cell = CellId::new(1, 256, 255, 0).unwrap();
        assert_eq!(
            cell.bounds(&grid),
            aabb([0.0, -1_048_576.0, -256.0], [256.0, 1_048_576.0, 0.0])
        );
        assert_eq!(
            cell.loose_bounds(&grid),
            aabb([-128.0, -1_048_576.0, -384.0], [384.0, 1_048_576.0, 128.0])
        );
        let ground = cell.with_slab(CellId::GROUND_SLAB).unwrap();
        assert_eq!(ground.bounds(&grid).min.0.y, 0.0);
        assert_eq!(ground.bounds(&grid).max.0.y, 64.0);
        let above = cell.with_slab(CellId::GROUND_SLAB + 2).unwrap();
        assert_eq!(above.bounds(&grid).min.0.y, 128.0);
        let below = cell.with_slab(1).unwrap();
        assert_eq!(below.bounds(&grid).min.0.y, -31.0 * 64.0);
        assert_eq!(ground.loose_bounds(&grid).min.0.y, -32.0);
        assert_eq!(ground.loose_bounds(&grid).max.0.y, 96.0);
        assert!(cell.with_slab(64).is_none());
    }

    #[test]
    fn contains_cell_checks_level_and_coordinates() {
        let grid = GridDesc::default();
        assert!(grid.contains_cell(CellId::new(0, 1_023, 1_023, 0).unwrap()));
        assert!(!grid.contains_cell(CellId::new(0, 1_024, 0, 0).unwrap()));
        assert!(grid.contains_cell(CellId::new(7, 7, 7, 0).unwrap()));
        assert!(!grid.contains_cell(CellId::new(7, 8, 0, 0).unwrap()));
        assert!(!grid.contains_cell(CellId::new(8, 0, 0, 0).unwrap()));
    }

    #[test]
    fn morton_key_orders_by_level_then_z_order() {
        let key = |l, x, y, s| CellId::new(l, x, y, s).unwrap().morton_key();
        // Z-order over a 2x2 block: (0,0), (1,0), (0,1), (1,1), then the next block.
        assert!(key(0, 0, 0, 0) < key(0, 1, 0, 0));
        assert!(key(0, 1, 0, 0) < key(0, 0, 1, 0));
        assert!(key(0, 0, 1, 0) < key(0, 1, 1, 0));
        assert!(key(0, 1, 1, 0) < key(0, 2, 0, 0));
        assert!(key(0, 3, 3, 0) < key(0, 0, 4, 0));
        // Slabs of one column are together; levels are apart.
        assert!(key(0, 5, 5, 0) < key(0, 5, 5, 1));
        assert!(key(0, 5, 5, 63) < key(0, 4, 6, 0));
        assert!(key(0, CellId::MAX_COORD, CellId::MAX_COORD, 63) < key(1, 0, 0, 0));
        assert_eq!(interleave(0b101, 0b011), 0b01_10_11);
        assert_eq!(
            interleave(CellId::MAX_COORD, CellId::MAX_COORD),
            (1u64 << 54) - 1
        );
        // The children of a cell are contiguous in the order.
        let parent = CellId::new(2, 9, 6, 0).unwrap();
        let mut keys: Vec<u64> = parent.children().map(CellId::morton_key).collect();
        keys.sort_unstable();
        assert_eq!(keys[3] - keys[0], 3 << SLAB_BITS);
    }

    #[test]
    fn cell_range_lists_the_cells_a_box_touches() {
        let grid = GridDesc::default();
        let range = grid.cell_range(0, aabb([1.0, 0.0, -130.0], [200.0, 5.0, 10.0]));
        assert_eq!(range.len(), 6);
        let cells: Vec<String> = range.map(|c| c.to_string()).collect();
        assert_eq!(
            cells,
            [
                "L0:512,510",
                "L0:513,510",
                "L0:512,511",
                "L0:513,511",
                "L0:512,512",
                "L0:513,512"
            ]
        );
        // A box on a cell edge touches the cells on both sides.
        assert_eq!(
            grid.cell_range(0, aabb([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]))
                .len(),
            1
        );
        assert_eq!(
            grid.cell_range(0, aabb([-1.0, 0.0, 1.0], [128.0, 0.0, 2.0]))
                .len(),
            3
        );
        // The whole world at the top level, clamped at the edges.
        let all = grid.cell_range(7, aabb([-1.0e9, 0.0, -1.0e9], [1.0e9, 0.0, 1.0e9]));
        assert_eq!(all.len(), 64);
        assert_eq!(all.count(), 64);
        // Misses.
        assert_eq!(
            grid.cell_range(0, aabb([70_000.0, 0.0, 0.0], [70_001.0, 0.0, 1.0]))
                .len(),
            0
        );
        assert_eq!(
            grid.cell_range(8, aabb([0.0, 0.0, 0.0], [1.0, 0.0, 1.0]))
                .count(),
            0
        );
        assert_eq!(
            grid.cell_range(0, aabb([f64::NAN, 0.0, 0.0], [1.0, 0.0, 1.0]))
                .count(),
            0
        );
        // len stays right while iterating.
        let mut walk = grid.cell_range(1, aabb([0.0, 0.0, 0.0], [600.0, 0.0, 300.0]));
        let mut left = walk.len();
        assert_eq!(left, 6);
        while walk.next().is_some() {
            left -= 1;
            assert_eq!(walk.len(), left);
        }
        assert_eq!(left, 0);
    }

    #[test]
    fn every_cell_in_a_range_touches_the_box_and_no_other_does() {
        let grid = GridDesc::new(128.0, 4, 4, 64.0).unwrap();
        let query = aabb([-300.5, 0.0, 10.0], [129.0, 0.0, 700.0]);
        for level in 0..grid.levels {
            let listed: Vec<CellId> = grid.cell_range(level, query).collect();
            let side = grid.cells_per_side(level);
            let mut expected = Vec::new();
            for y in 0..side {
                for x in 0..side {
                    let cell = CellId::new(level, x, y, 0).unwrap();
                    if cell.bounds(&grid).intersects(query) {
                        expected.push(cell);
                    }
                }
            }
            assert_eq!(listed, expected, "level {level}");
        }
    }

    #[test]
    fn assign_picks_the_lowest_level_that_fits() {
        let grid = GridDesc::default();
        let around = |c: [f64; 3], half: f64| {
            DAabb::from_center_half_extents(pos(c[0], c[1], c[2]), DVec3::new(half, 2.0, half))
        };
        // A prop in the middle of a leaf.
        let prop = grid.assign(around([64.0, 0.0, 64.0], 1.0));
        assert_eq!(prop.cell, CellId::new(0, 512, 512, 0).unwrap());
        assert!(prop.contained);
        // A small prop across the world origin, where cell edges of every level meet, still
        // lands in a leaf: this is what the loose bounds are for.
        let straddle = grid.assign(around([0.0, 0.0, 0.0], 3.0));
        assert_eq!(straddle.cell.level(), 0);
        assert!(straddle.contained);
        // 300 m across needs a 512 m cell.
        let building = grid.assign(around([1_000.0, 0.0, -2_000.0], 150.0));
        assert_eq!(building.cell.level(), 2);
        assert!(building.contained);
        // Exactly one leaf wide fits a leaf.
        assert_eq!(grid.assign(around([64.0, 0.0, 64.0], 64.0)).cell.level(), 0);
        // Larger than a top-level cell: the top level, and reported.
        let huge = grid.assign(around([0.0, 0.0, 0.0], 10_000.0));
        assert_eq!(huge.cell.level(), 7);
        assert!(!huge.contained);
        // Outside the world: an edge cell, and reported.
        let outside = grid.assign(around([70_000.0, 0.0, 0.0], 1.0));
        assert!(grid.contains_cell(outside.cell));
        assert!(!outside.contained);
        // A long thin object is sized by its longer side.
        let road = grid.assign(DAabb::from_center_half_extents(
            pos(5_000.0, 0.0, 5_000.0),
            DVec3::new(4.0, 1.0, 400.0),
        ));
        assert_eq!(road.cell.level(), 3);
    }
}
