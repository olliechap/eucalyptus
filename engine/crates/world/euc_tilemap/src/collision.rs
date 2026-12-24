//! Kinematic queries over cell grids for 2D games: what a cell value means ([`CellClass`], the
//! game's table), grids of cell values from an image channel or a tile layer ([`CellGrid`]),
//! and a [`CollisionWorld`] that keeps them in chunks beside solid oriented boxes
//! ([`Blocker`]) and convex polygons ([`ConvexBlocker`]) and answers `move_circle`, `raycast`, `line_of_sight`, `class_at` and
//! `path_cost`.
//!
//! World space is metres, x right and y down; cell rows grow down. Queries run on the fixed
//! tick: they use only + − × ÷ and `sqrt`, iterate in a fixed order and never allocate. This is
//! not a rigid-body engine: what a pawn does on contact is the gameplay framework's.
//!
//! Blockers are kept in an index of square buckets of [`INDEX_BUCKET_CELLS`] cells (TILE-07),
//! so a query tests only the blockers whose bounds share a bucket with the shape, ray or cell it
//! asks about. Results are the same as testing every blocker in slot order: ties go to the lower
//! slot, whatever order the buckets are visited in.
//!
//! A blocker may belong to a [`BlockerScope`] (TILE-14): a chunk, whose blockers go with
//! [`CollisionWorld::remove_chunk`], or a group the game numbers. A scope's blockers are removed
//! with one call, or masked and unmasked: a masked blocker keeps its id and shape but leaves the
//! index, so no query sees it.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::convex::Convex;
use crate::{ConvexBlocker, TileLayer, TileSet, TilemapError};

/// The gap `move_circle` leaves between a circle and what it was pushed out of, in metres.
const SKIN: f32 = 1e-4;
/// The most sub-steps one `move_circle` takes.
const MAX_SUBSTEPS: u32 = 64;
/// Push-outs per sub-step axis, deepest contact first, before the step is undone.
const MAX_PUSHES: u32 = 16;
/// The largest radius `move_circle` takes, in cells, so the cells it scans stay bounded.
const MAX_RADIUS_CELLS: f32 = 64.0;
/// The most cells one ray crosses.
const MAX_RAY_CELLS: u32 = 1 << 20;
/// Cells on a side of a blocker-index bucket. Buckets are independent of the collision chunks,
/// so a map loaded as one chunk is indexed as finely as a streamed one.
pub const INDEX_BUCKET_CELLS: u32 = 8;
/// A blocker whose bounds cover more buckets than this is kept in a list every query tests,
/// so a huge box costs one test per query instead of an entry in thousands of buckets.
const MAX_BUCKETS_PER_BLOCKER: i64 = 256;

/// What one cell value means. The game fills the table; the engine names no classes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellClass {
    /// Bodies cannot enter the cell.
    pub solid: bool,
    /// Rays and sight stop at the cell. Usually the same as `solid`.
    pub blocks_rays: bool,
    /// Speed multiplier for a body whose centre is on the cell.
    pub speed: f32,
    /// What crossing the cell costs a path; `None` keeps paths out.
    pub path_cost: Option<f32>,
}

impl CellClass {
    /// Solid, blocks rays, speed 0, no path.
    pub const SOLID: Self = Self {
        solid: true,
        blocks_rays: true,
        speed: 0.0,
        path_cost: None,
    };
    /// Not solid, speed 1, path cost 1.
    pub const OPEN: Self = Self {
        solid: false,
        blocks_rays: false,
        speed: 1.0,
        path_cost: Some(1.0),
    };
}

/// The classes of the 256 cell values. Every value starts `SOLID`, so an unknown value fails
/// closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "BTreeMap<u8, CellClass>", from = "BTreeMap<u8, CellClass>")]
pub struct CellClasses {
    classes: Box<[CellClass; 256]>,
}

impl CellClasses {
    pub fn new() -> Self {
        Self {
            classes: Box::new([CellClass::SOLID; 256]),
        }
    }

    pub fn set(&mut self, value: u8, class: CellClass) -> &mut Self {
        self.classes[usize::from(value)] = class;
        self
    }

    pub fn get(&self, value: u8) -> CellClass {
        self.classes[usize::from(value)]
    }
}

impl Default for CellClasses {
    fn default() -> Self {
        Self::new()
    }
}

impl From<CellClasses> for BTreeMap<u8, CellClass> {
    fn from(classes: CellClasses) -> Self {
        (0..=255u8)
            .map(|value| (value, classes.get(value)))
            .filter(|(_, class)| *class != CellClass::SOLID)
            .collect()
    }
}

impl From<BTreeMap<u8, CellClass>> for CellClasses {
    fn from(map: BTreeMap<u8, CellClass>) -> Self {
        let mut classes = Self::new();
        for (value, class) in map {
            classes.set(value, class);
        }
        classes
    }
}

/// One rectangle of cell values, row-major, rows growing down.
#[derive(Clone, Debug, PartialEq)]
pub struct CellGrid {
    pub width: u32,
    pub height: u32,
    cells: Vec<u8>,
}

impl CellGrid {
    pub fn filled(width: u32, height: u32, value: u8) -> Self {
        Self {
            width,
            height,
            cells: vec![value; width as usize * height as usize],
        }
    }

    /// One channel (0 R, 1 G, 2 B, 3 A) of tightly packed RGBA8.
    pub fn from_channel(
        width: u32,
        height: u32,
        rgba: &[u8],
        channel: usize,
    ) -> Result<Self, TilemapError> {
        if channel > 3 {
            return Err(TilemapError::Grid(format!(
                "channel {channel} is not 0 (R), 1 (G), 2 (B) or 3 (A)"
            )));
        }
        let expected = width as usize * height as usize * 4;
        if rgba.len() != expected {
            return Err(TilemapError::Grid(format!(
                "{width}x{height} RGBA8 needs {expected} bytes, got {}",
                rgba.len()
            )));
        }
        Ok(Self {
            width,
            height,
            cells: rgba.iter().skip(channel).step_by(4).copied().collect(),
        })
    }

    /// A tile layer, each tile's value from its flags.
    pub fn from_layer(layer: &TileLayer, set: &TileSet, value: impl Fn(u32) -> u8) -> Self {
        Self {
            width: layer.width,
            height: layer.height,
            cells: layer
                .tiles
                .iter()
                .map(|&tile| value(set.flags(tile)))
                .collect(),
        }
    }

    pub fn get(&self, col: i32, row: i32) -> Option<u8> {
        self.index(col, row).map(|i| self.cells[i])
    }

    /// Writes one cell; false when it is outside the grid.
    pub fn set(&mut self, col: i32, row: i32, value: u8) -> bool {
        match self.index(col, row) {
            Some(i) => {
                self.cells[i] = value;
                true
            }
            None => false,
        }
    }

    fn index(&self, col: i32, row: i32) -> Option<usize> {
        let (col, row) = (u32::try_from(col).ok()?, u32::try_from(row).ok()?);
        (col < self.width && row < self.height)
            .then(|| row as usize * self.width as usize + col as usize)
    }
}

/// A solid oriented box beside the cells.
/// `angle` in radians from +x toward +y; `add_blocker` turns it into axes once with `euc_math::det`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocker {
    pub center: Vec2,
    pub half_extents: Vec2,
    pub angle: f32,
    pub blocks_rays: bool,
}

/// A blocker in a [`CollisionWorld`]: its slot and the slot's generation, so an id kept after
/// [`CollisionWorld::remove_blocker`] never names a later blocker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockerId {
    index: u32,
    generation: u32,
}

/// What a scoped blocker belongs to (TILE-14). A chunk's blockers are removed with the chunk's
/// cells by [`CollisionWorld::remove_chunk`], so a streamed region's props leave with it; a
/// group is any set the game numbers (a door, a level's props, a dressing pass). Either kind is
/// removed with [`CollisionWorld::remove_scope`] and masked with
/// [`CollisionWorld::set_scope_enabled`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockerScope {
    /// Owned by the chunk at this key, whether or not its cells are loaded.
    Chunk((i32, i32)),
    /// A group the game numbers.
    Group(u32),
}

/// Where [`CollisionWorld::move_circle`] left a circle: `blocked` when something cut the move
/// short, and the last contact's normal (pointing out of what was touched).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    pub pos: Vec2,
    pub blocked: bool,
    pub normal: Option<Vec2>,
}

/// The first thing a ray met: how far along it, where, and the normal of the face it crossed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub distance: f32,
    pub point: Vec2,
    pub normal: Vec2,
}

/// An oriented box ready for queries: its unit axes, made once when it is added.
#[derive(Clone, Copy, Debug)]
struct Shape {
    blocker: Blocker,
    u: Vec2,
    v: Vec2,
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    used: bool,
    /// `None` for a blocker that is in use but inert: one with a value that is not finite.
    shape: Option<Piece>,
    /// Where the index keeps it; `None` while it has no shape or its scope is masked.
    span: Option<Span>,
    /// The scope it belongs to, if any.
    scope: Option<BlockerScope>,
}

/// The buckets a blocker is listed in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Span {
    /// Every bucket from `lo` to `hi`, inclusive.
    Buckets((i32, i32), (i32, i32)),
    /// The list every query tests.
    Wide,
}

/// Blocker slots by bucket, each list in slot order.
#[derive(Clone, Debug, Default)]
struct BlockerIndex {
    buckets: BTreeMap<(i32, i32), Vec<u32>>,
    wide: Vec<u32>,
    /// The smallest and largest bucket keys ever listed, inclusive. It only grows, so it may
    /// cover empty buckets after a removal; rays use it to skip open ground.
    bounds: Option<((i32, i32), (i32, i32))>,
}

fn insert_sorted(list: &mut Vec<u32>, slot: u32) {
    if let Err(at) = list.binary_search(&slot) {
        list.insert(at, slot);
    }
}

fn remove_sorted(list: &mut Vec<u32>, slot: u32) {
    if let Ok(at) = list.binary_search(&slot) {
        list.remove(at);
    }
}

/// Cells in world metres (x right, y down), in chunks of `chunk` cells keyed by chunk
/// coordinate, plus blockers. Cells in a chunk that is not loaded read as `outside`.
#[derive(Clone, Debug)]
pub struct CollisionWorld {
    classes: CellClasses,
    cell_size: f32,
    chunk: (u32, u32),
    outside: u8,
    chunks: BTreeMap<(i32, i32), CellGrid>,
    blockers: Vec<Slot>,
    index: BlockerIndex,
    /// The slots of each scope that has any.
    scoped: BTreeMap<BlockerScope, BTreeSet<u32>>,
    /// Scopes whose blockers are left out of the index.
    masked: BTreeSet<BlockerScope>,
}

impl CollisionWorld {
    pub fn new(classes: CellClasses, cell_size: f32, chunk: (u32, u32), outside: u8) -> Self {
        debug_assert!(cell_size > 0.0, "cell size must be positive");
        debug_assert!(chunk.0 > 0 && chunk.1 > 0, "chunks must hold cells");
        Self {
            classes,
            cell_size,
            chunk: (chunk.0.max(1), chunk.1.max(1)),
            outside,
            chunks: BTreeMap::new(),
            blockers: Vec::new(),
            index: BlockerIndex::default(),
            scoped: BTreeMap::new(),
            masked: BTreeSet::new(),
        }
    }

    /// One map as the only chunk, at the origin.
    pub fn single(classes: CellClasses, cell_size: f32, grid: CellGrid, outside: u8) -> Self {
        let mut world = Self::new(classes, cell_size, (grid.width, grid.height), outside);
        if grid.width > 0 && grid.height > 0 {
            world.chunks.insert((0, 0), grid);
        }
        world
    }

    /// Loads a chunk, replacing one already at `key`. Its grid must be the chunk size.
    pub fn insert_chunk(&mut self, key: (i32, i32), grid: CellGrid) -> Result<(), TilemapError> {
        if (grid.width, grid.height) != self.chunk {
            return Err(TilemapError::Grid(format!(
                "chunk {key:?} is {}x{} cells, the world's chunks are {}x{}",
                grid.width, grid.height, self.chunk.0, self.chunk.1
            )));
        }
        self.chunks.insert(key, grid);
        Ok(())
    }

    /// Drops a chunk; its cells read as `outside` again, and the blockers scoped to it
    /// ([`BlockerScope::Chunk`]) are removed, whether or not its cells were loaded. Unscoped
    /// blockers and other scopes stay.
    pub fn remove_chunk(&mut self, key: (i32, i32)) -> Option<CellGrid> {
        self.remove_scope(BlockerScope::Chunk(key));
        self.chunks.remove(&key)
    }

    /// [`CollisionWorld::add_blocker`] in a scope, so it is removed or masked with the scope. It
    /// starts masked when the scope is.
    pub fn add_blocker_in(&mut self, scope: BlockerScope, blocker: Blocker) -> BlockerId {
        let id = self.add_blocker(blocker);
        self.set_scope(id.index, scope);
        id
    }

    /// [`CollisionWorld::add_convex`] in a scope.
    pub fn add_convex_in(&mut self, scope: BlockerScope, blocker: ConvexBlocker) -> BlockerId {
        let id = self.add_convex(blocker);
        self.set_scope(id.index, scope);
        id
    }

    fn set_scope(&mut self, slot: u32, scope: BlockerScope) {
        self.blockers[slot as usize].scope = Some(scope);
        self.scoped.entry(scope).or_default().insert(slot);
        if self.masked.contains(&scope) {
            let shape = self.blockers[slot as usize].shape.take();
            self.place(slot, shape);
        }
    }

    /// The scope a live blocker belongs to; `None` when it has none or the id is stale.
    pub fn blocker_scope(&self, id: BlockerId) -> Option<BlockerScope> {
        if self.is_live(id) {
            self.blockers[id.index as usize].scope
        } else {
            None
        }
    }

    /// How many blockers a scope holds, masked ones included.
    pub fn scope_len(&self, scope: BlockerScope) -> usize {
        self.scoped.get(&scope).map_or(0, BTreeSet::len)
    }

    /// Removes every blocker in a scope, as [`CollisionWorld::remove_blocker`] removes one, and
    /// returns how many. Whether the scope is masked is kept.
    pub fn remove_scope(&mut self, scope: BlockerScope) -> usize {
        let Some(slots) = self.scoped.remove(&scope) else {
            return 0;
        };
        for &slot in &slots {
            self.free(slot);
        }
        slots.len()
    }

    /// Masks (`enabled` false) or unmasks a scope's blockers: masked, they keep their ids and
    /// shapes and can still be moved or removed, but no query sees them. The mask is on the
    /// scope, so blockers added to a masked scope start masked, and it outlasts
    /// [`CollisionWorld::remove_scope`] and [`CollisionWorld::remove_chunk`]. True when it
    /// changed.
    pub fn set_scope_enabled(&mut self, scope: BlockerScope, enabled: bool) -> bool {
        let changed = if enabled {
            self.masked.remove(&scope)
        } else {
            self.masked.insert(scope)
        };
        if changed {
            let slots: Vec<u32> = self
                .scoped
                .get(&scope)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default();
            for slot in slots {
                let shape = self.blockers[slot as usize].shape.take();
                self.place(slot, shape);
            }
        }
        changed
    }

    /// False while a scope is masked.
    pub fn scope_enabled(&self, scope: BlockerScope) -> bool {
        !self.masked.contains(&scope)
    }

    /// Adds a solid box. Negative half-extents are taken as their size. A value that is not
    /// finite asserts in debug builds; in release, a bad angle alone gives the square that covers
    /// the box at every rotation, and a bad centre or size gives a blocker that is kept (its id
    /// stays valid) but blocks nothing, since no box is the closed answer to it.
    pub fn add_blocker(&mut self, blocker: Blocker) -> BlockerId {
        let shape = Shape::of(blocker).map(Piece::Box);
        debug_assert!(
            [
                blocker.center.x,
                blocker.center.y,
                blocker.half_extents.x,
                blocker.half_extents.y,
                blocker.angle,
            ]
            .iter()
            .all(|v| v.is_finite()),
            "add_blocker: every value must be finite: {blocker:?}"
        );
        self.insert_blocker(shape)
    }

    fn insert_blocker(&mut self, shape: Option<Piece>) -> BlockerId {
        let index = match self.blockers.iter().position(|slot| !slot.used) {
            Some(index) => index,
            None => {
                self.blockers.push(Slot {
                    generation: 0,
                    used: false,
                    shape: None,
                    span: None,
                    scope: None,
                });
                self.blockers.len() - 1
            }
        };
        self.blockers[index].used = true;
        self.place(index as u32, shape);
        BlockerId {
            index: index as u32,
            generation: self.blockers[index].generation,
        }
    }

    /// Removes a blocker; false when the id is stale or was never added.
    pub fn remove_blocker(&mut self, id: BlockerId) -> bool {
        if !self.is_live(id) {
            return false;
        }
        if let Some(scope) = self.blockers[id.index as usize].scope
            && let Some(set) = self.scoped.get_mut(&scope)
        {
            set.remove(&id.index);
            if set.is_empty() {
                self.scoped.remove(&scope);
            }
        }
        self.free(id.index);
        true
    }

    /// Empties a used slot and ages its generation; the caller keeps `scoped` in step.
    fn free(&mut self, slot: u32) {
        self.place(slot, None);
        let entry = &mut self.blockers[slot as usize];
        entry.used = false;
        entry.scope = None;
        entry.generation = entry.generation.wrapping_add(1);
    }

    /// Moves, turns or resizes a blocker in place, keeping its id; false when the id is stale.
    /// The new value is taken as [`CollisionWorld::add_blocker`] takes one.
    pub fn move_blocker(&mut self, id: BlockerId, blocker: Blocker) -> bool {
        if !self.is_live(id) {
            return false;
        }
        debug_assert!(
            [
                blocker.center.x,
                blocker.center.y,
                blocker.half_extents.x,
                blocker.half_extents.y,
                blocker.angle,
            ]
            .iter()
            .all(|v| v.is_finite()),
            "move_blocker: every value must be finite: {blocker:?}"
        );
        self.place(id.index, Shape::of(blocker).map(Piece::Box));
        true
    }

    /// Adds a solid convex polygon. It shares the slots, index and tie rules of the boxes.
    pub fn add_convex(&mut self, blocker: ConvexBlocker) -> BlockerId {
        self.insert_blocker(Some(Piece::Convex(Convex::of(&blocker))))
    }

    /// Replaces a blocker's shape with a convex polygon, keeping its id; false when the id is
    /// stale. A slot holds whichever shape it was given last, box or polygon.
    pub fn move_convex(&mut self, id: BlockerId, blocker: ConvexBlocker) -> bool {
        if !self.is_live(id) {
            return false;
        }
        self.place(id.index, Some(Piece::Convex(Convex::of(&blocker))));
        true
    }

    fn is_live(&self, id: BlockerId) -> bool {
        self.blockers
            .get(id.index as usize)
            .is_some_and(|slot| slot.used && slot.generation == id.generation)
    }

    /// Gives a slot a new shape, moving its index entries.
    fn place(&mut self, slot: u32, shape: Option<Piece>) {
        match self.blockers[slot as usize].span.take() {
            Some(Span::Wide) => remove_sorted(&mut self.index.wide, slot),
            Some(Span::Buckets(lo, hi)) => {
                for x in lo.0..=hi.0 {
                    for y in lo.1..=hi.1 {
                        if let Some(list) = self.index.buckets.get_mut(&(x, y)) {
                            remove_sorted(list, slot);
                            if list.is_empty() {
                                self.index.buckets.remove(&(x, y));
                            }
                        }
                    }
                }
            }
            None => {}
        }
        let masked = self.blockers[slot as usize]
            .scope
            .is_some_and(|scope| self.masked.contains(&scope));
        let span = shape
            .as_ref()
            .filter(|_| !masked)
            .map(|shape| self.span_of(shape));
        match span {
            Some(Span::Wide) => insert_sorted(&mut self.index.wide, slot),
            Some(Span::Buckets(lo, hi)) => {
                for x in lo.0..=hi.0 {
                    for y in lo.1..=hi.1 {
                        insert_sorted(self.index.buckets.entry((x, y)).or_default(), slot);
                    }
                }
                self.index.bounds = Some(match self.index.bounds {
                    None => (lo, hi),
                    Some((a, b)) => (
                        (a.0.min(lo.0), a.1.min(lo.1)),
                        (b.0.max(hi.0), b.1.max(hi.1)),
                    ),
                });
            }
            None => {}
        }
        let entry = &mut self.blockers[slot as usize];
        entry.shape = shape;
        entry.span = span;
    }

    /// The side of a bucket in metres.
    fn bucket_size(&self) -> f32 {
        self.cell_size * INDEX_BUCKET_CELLS as f32
    }

    /// The bucket holding `p`; coordinates past `i32` saturate.
    fn bucket_at(&self, p: Vec2) -> (i32, i32) {
        let size = self.bucket_size();
        ((p.x / size).floor() as i32, (p.y / size).floor() as i32)
    }

    /// The buckets a shape's bounds cover, padded by 1% of a cell so a contact or hit on a
    /// bucket edge finds the shape from either side.
    fn span_of(&self, piece: &Piece) -> Span {
        let (lo, hi) = piece.bounds(self.cell_size * 0.01);
        let finite = [lo.x, lo.y, hi.x, hi.y].iter().all(|v| v.is_finite());
        let (lo, hi) = (self.bucket_at(lo), self.bucket_at(hi));
        let count =
            (i64::from(hi.0) - i64::from(lo.0) + 1) * (i64::from(hi.1) - i64::from(lo.1) + 1);
        if !finite || count > MAX_BUCKETS_PER_BLOCKER {
            Span::Wide
        } else {
            Span::Buckets(lo, hi)
        }
    }

    /// Calls `f` once for every blocker whose bounds may meet the box `lo..=hi`, wide ones
    /// first. The order is not slot order; `f` breaks ties by slot.
    fn near(&self, lo: Vec2, hi: Vec2, mut f: impl FnMut(u32, &Piece)) {
        for &slot in &self.index.wide {
            if let Some(shape) = &self.blockers[slot as usize].shape {
                f(slot, shape);
            }
        }
        let Some((blo, bhi)) = self.index.bounds else {
            return;
        };
        let (qlo, qhi) = (self.bucket_at(lo), self.bucket_at(hi));
        let (x0, x1) = (qlo.0.max(blo.0), qhi.0.min(bhi.0));
        let (y0, y1) = (qlo.1.max(blo.1), qhi.1.min(bhi.1));
        if x0 > x1 || y0 > y1 {
            return;
        }
        for x in x0..=x1 {
            for (&(bx, by), list) in self.index.buckets.range((x, y0)..=(x, y1)) {
                for &slot in list {
                    let entry = &self.blockers[slot as usize];
                    let (Some(shape), Some(Span::Buckets(slo, _))) = (&entry.shape, entry.span)
                    else {
                        continue;
                    };
                    // A blocker in several of these buckets is taken in the first of them only.
                    if (bx, by) == (slo.0.max(x0), slo.1.max(y0)) {
                        f(slot, shape);
                    }
                }
            }
        }
    }

    /// Calls `f` for every blocker in the buckets a ray from `origin` along the unit `d` crosses,
    /// nearest bucket first, until a bucket starts past the distance `f` last returned (the
    /// nearest hit so far, or the ray's limit). A blocker may be offered more than once.
    fn along(&self, origin: Vec2, d: Vec2, limit: f32, mut f: impl FnMut(u32, &Piece) -> f32) {
        let mut stop = limit;
        for &slot in &self.index.wide {
            if let Some(shape) = &self.blockers[slot as usize].shape {
                stop = f(slot, shape);
            }
        }
        let Some((blo, bhi)) = self.index.bounds else {
            return;
        };
        let size = self.bucket_size();
        // Clip the ray to the box of every listed bucket.
        let (mut t0, mut t1) = (0.0f32, stop);
        for (o, d, lo, hi) in [
            (
                origin.x,
                d.x,
                blo.0 as f32 * size,
                (bhi.0 as f32 + 1.0) * size,
            ),
            (
                origin.y,
                d.y,
                blo.1 as f32 * size,
                (bhi.1 as f32 + 1.0) * size,
            ),
        ] {
            if d == 0.0 {
                if o < lo || o > hi {
                    return;
                }
                continue;
            }
            let (a, b) = ((lo - o) / d, (hi - o) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t0.partial_cmp(&t1).is_none_or(|o| o.is_gt()) {
            return;
        }
        let start = origin + d * t0;
        let mut bucket = self.bucket_at(start);
        bucket = (bucket.0.clamp(blo.0, bhi.0), bucket.1.clamp(blo.1, bhi.1));
        let step = |d: f32| -> i32 {
            if d > 0.0 {
                1
            } else if d < 0.0 {
                -1
            } else {
                0
            }
        };
        let (sx, sy) = (step(d.x), step(d.y));
        // Where the ray leaves the bucket along an axis, worked out afresh each step.
        let exit = |o: f32, d: f32, s: i32, c: i32| -> f32 {
            match s {
                1 => ((c + 1) as f32 * size - o) / d,
                -1 => (c as f32 * size - o) / d,
                _ => f32::INFINITY,
            }
        };
        let mut visit = |bucket: (i32, i32), stop: &mut f32| {
            if let Some(list) = self.index.buckets.get(&bucket) {
                for &slot in list {
                    if let Some(shape) = &self.blockers[slot as usize].shape {
                        *stop = f(slot, shape);
                    }
                }
            }
        };
        let steps =
            (i64::from(bhi.0) - i64::from(blo.0)) + (i64::from(bhi.1) - i64::from(blo.1)) + 3;
        for _ in 0..steps {
            visit(bucket, &mut stop);
            let (nx, ny) = (
                exit(origin.x, d.x, sx, bucket.0),
                exit(origin.y, d.y, sy, bucket.1),
            );
            let next = nx.min(ny);
            if next.partial_cmp(&stop.min(t1)).is_none_or(|o| o.is_gt()) {
                return;
            }
            if nx == ny {
                // Through a corner: the buckets beside it too.
                visit((bucket.0 + sx, bucket.1), &mut stop);
                visit((bucket.0, bucket.1 + sy), &mut stop);
                bucket = (bucket.0 + sx, bucket.1 + sy);
            } else if nx < ny {
                bucket.0 += sx;
            } else {
                bucket.1 += sy;
            }
            if bucket.0 < blo.0 || bucket.0 > bhi.0 || bucket.1 < blo.1 || bucket.1 > bhi.1 {
                return;
            }
        }
    }

    pub fn classes(&self) -> &CellClasses {
        &self.classes
    }

    /// The side of a cell, metres.
    pub fn cell_size(&self) -> f32 {
        self.cell_size
    }

    /// Cells on each side of a chunk.
    pub fn chunk_cells(&self) -> (u32, u32) {
        self.chunk
    }

    /// True when the chunk at `key` has cells loaded.
    pub fn has_chunk(&self, key: (i32, i32)) -> bool {
        self.chunks.contains_key(&key)
    }

    /// The cell holding `pos`.
    pub fn cell_at(&self, pos: Vec2) -> (i32, i32) {
        (
            (pos.x / self.cell_size).floor() as i32,
            (pos.y / self.cell_size).floor() as i32,
        )
    }

    pub fn cell_center(&self, cell: (i32, i32)) -> Vec2 {
        Vec2::new(
            (cell.0 as f32 + 0.5) * self.cell_size,
            (cell.1 as f32 + 0.5) * self.cell_size,
        )
    }

    /// Writes one cell of a loaded chunk, such as a wall a game just broke in a streamed map
    /// ([`StreamedTileMap::set_value`](crate::StreamedTileMap::set_value)). False when the
    /// cell's chunk is not loaded: nothing is kept for when it is.
    pub fn set_cell(&mut self, cell: (i32, i32), value: u8) -> bool {
        let (w, h) = (self.chunk.0 as i32, self.chunk.1 as i32);
        let key = (cell.0.div_euclid(w), cell.1.div_euclid(h));
        self.chunks
            .get_mut(&key)
            .is_some_and(|grid| grid.set(cell.0.rem_euclid(w), cell.1.rem_euclid(h), value))
    }

    /// A cell's value; `outside` when its chunk is not loaded.
    pub fn value(&self, cell: (i32, i32)) -> u8 {
        let (w, h) = (self.chunk.0 as i32, self.chunk.1 as i32);
        let key = (cell.0.div_euclid(w), cell.1.div_euclid(h));
        self.chunks
            .get(&key)
            .and_then(|grid| grid.get(cell.0.rem_euclid(w), cell.1.rem_euclid(h)))
            .unwrap_or(self.outside)
    }

    pub fn class_at(&self, pos: Vec2) -> CellClass {
        self.class(self.cell_at(pos))
    }

    /// Path cost of a cell; `None` when its class has none or a blocker covers its centre.
    pub fn path_cost(&self, cell: (i32, i32)) -> Option<f32> {
        let cost = self.class(cell).path_cost?;
        let center = self.cell_center(cell);
        let mut covered = false;
        self.near(center, center, |_, piece| covered |= piece.covers(center));
        (!covered).then_some(cost)
    }

    /// Moves a circle by `delta`, sliding along what it touches, in steps no longer than half
    /// its radius so it never passes through a one-cell wall. The radius is clamped to 64 cells.
    pub fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved {
        let moved = self.move_clamped(pos, radius, delta);
        debug_assert!(
            !moved.1,
            "move_circle: a step of {} m is longer than {MAX_SUBSTEPS} sub-steps of half the radius",
            delta.length()
        );
        moved.0
    }

    /// `move_circle` without the overlong-step assertion; the flag says the step was clamped.
    fn move_clamped(&self, pos: Vec2, radius: f32, delta: Vec2) -> (Moved, bool) {
        // `max` last: a tiny or zero cell size must not make the bounds cross.
        let radius = radius.min(MAX_RADIUS_CELLS * self.cell_size).max(SKIN);
        let step = radius * 0.5;
        let length = delta.length();
        let mut delta = delta;
        let mut clamped = false;
        let max_length = step * MAX_SUBSTEPS as f32;
        if length > max_length {
            delta *= max_length / length;
            clamped = true;
        }
        let substeps = ((delta.length() / step).ceil() as u32).clamp(1, MAX_SUBSTEPS);
        let part = delta * (1.0 / substeps as f32);
        let mut pos = pos;
        let mut blocked = clamped;
        let mut normal = None;
        for _ in 0..substeps {
            for axis in [Vec2::new(part.x, 0.0), Vec2::new(0.0, part.y)] {
                if axis == Vec2::ZERO {
                    continue;
                }
                let before = pos;
                pos += axis;
                if let Some(contact) = self.resolve(&mut pos, radius) {
                    blocked = true;
                    normal = Some(contact);
                    if self.overlaps(pos, radius) {
                        pos = before;
                    }
                }
            }
        }
        (
            Moved {
                pos,
                blocked,
                normal,
            },
            clamped,
        )
    }

    /// The first solid cell or blocker a ray from `origin` along `dir` meets within
    /// `max_distance`. Only cells whose class blocks rays and blockers with `blocks_rays` stop
    /// it; an origin inside one is a hit at distance 0. A ray through the exact corner of four
    /// cells stops if either cell beside the corner blocks, so sight is the same both ways.
    /// Keep `max_distance` finite: a ray over open `outside` cells walks up to about a million
    /// cells.
    pub fn raycast(&self, origin: Vec2, dir: Vec2, max_distance: f32) -> Option<RayHit> {
        let len = dir.length();
        if len <= f32::EPSILON || max_distance.is_nan() || max_distance < 0.0 {
            return None;
        }
        let d = dir * (1.0 / len);
        let cells = self.ray_cells(origin, d, max_distance);
        let limit = cells.map_or(max_distance, |hit| hit.distance);
        // The nearest hit and the blocker slot it came from (`None` for a cell): a blocker at
        // the same distance wins only over a later slot, as a scan in slot order gives.
        let mut best: Option<(RayHit, Option<u32>)> = cells.map(|hit| (hit, None));
        self.along(origin, d, limit, |slot, shape| {
            if shape.blocks_rays()
                && let Some(hit) = shape.ray(origin, d)
                && hit.distance <= limit
                && best.is_none_or(|(b, from)| {
                    hit.distance < b.distance
                        || (hit.distance == b.distance && from.is_some_and(|from| slot < from))
                })
            {
                best = Some((hit, Some(slot)));
            }
            best.map_or(limit, |(b, _)| b.distance)
        });
        best.map(|(hit, _)| hit)
    }

    /// True when nothing that blocks rays lies between `a` and `b`.
    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool {
        let delta = b - a;
        self.raycast(a, delta, delta.length()).is_none()
    }

    fn class(&self, cell: (i32, i32)) -> CellClass {
        self.classes.get(self.value(cell))
    }

    /// Grid DDA from `origin` along the unit `d` over cells that block rays.
    fn ray_cells(&self, origin: Vec2, d: Vec2, max_distance: f32) -> Option<RayHit> {
        let cs = self.cell_size;
        let mut cell = self.cell_at(origin);
        if self.class(cell).blocks_rays {
            return Some(RayHit {
                distance: 0.0,
                point: origin,
                normal: d * -1.0,
            });
        }
        let axis = |o: f32, d: f32, c: i32| -> (i32, f32, f32) {
            if d > 0.0 {
                (1, ((c + 1) as f32 * cs - o) / d, cs / d)
            } else if d < 0.0 {
                (-1, (c as f32 * cs - o) / d, -cs / d)
            } else {
                (0, f32::INFINITY, f32::INFINITY)
            }
        };
        let (step_x, mut next_x, delta_x) = axis(origin.x, d.x, cell.0);
        let (step_y, mut next_y, delta_y) = axis(origin.y, d.y, cell.1);
        for _ in 0..MAX_RAY_CELLS {
            let t = next_x.min(next_y);
            if t > max_distance {
                return None;
            }
            let hit = |normal: Vec2| {
                Some(RayHit {
                    distance: t,
                    point: origin + d * t,
                    normal,
                })
            };
            let normal_x = Vec2::new(-step_x as f32, 0.0);
            let normal_y = Vec2::new(0.0, -step_y as f32);
            if next_x == next_y {
                // Through a corner: either cell beside it stops the ray, whichever way it runs.
                if self.class((cell.0 + step_x, cell.1)).blocks_rays {
                    return hit(normal_x);
                }
                if self.class((cell.0, cell.1 + step_y)).blocks_rays {
                    return hit(normal_y);
                }
                cell = (cell.0 + step_x, cell.1 + step_y);
                next_x += delta_x;
                next_y += delta_y;
                if self.class(cell).blocks_rays {
                    return hit(normal_x);
                }
                continue;
            }
            let normal = if next_x < next_y {
                cell.0 += step_x;
                next_x += delta_x;
                normal_x
            } else {
                cell.1 += step_y;
                next_y += delta_y;
                normal_y
            };
            if self.class(cell).blocks_rays {
                return hit(normal);
            }
        }
        None
    }

    /// Pushes a circle out of the solid cells and blockers it overlaps, the deepest contact
    /// first, so the corner of a cell beside the face it touches (the seam between two cells of
    /// one wall) never pushes it sideways. Returns the last contact normal, or `None` when it
    /// touched nothing.
    fn resolve(&self, pos: &mut Vec2, radius: f32) -> Option<Vec2> {
        let mut last = None;
        for _ in 0..MAX_PUSHES {
            let Some((normal, depth)) = self.deepest(*pos, radius) else {
                break;
            };
            *pos += normal * (depth + SKIN);
            last = Some(normal);
        }
        last
    }

    /// The deepest overlap of a circle with a solid cell or blocker; the first found wins a tie.
    fn deepest(&self, pos: Vec2, radius: f32) -> Option<(Vec2, f32)> {
        // The deepest contact and the blocker slot it came from (`None` for a cell): equal
        // depths go to cells, then to the lower slot, as a scan in slot order gives.
        let mut best: Option<((Vec2, f32), Option<u32>)> = None;
        let mut take = |contact: Option<(Vec2, f32)>, from: Option<u32>| {
            if let Some(contact) = contact
                && best.is_none_or(|(b, by)| {
                    contact.1 > b.1
                        || (contact.1 == b.1
                            && matches!((from, by), (Some(from), Some(by)) if from < by))
                })
            {
                best = Some((contact, from));
            }
        };
        let (lo, hi) = self.cell_span(pos, radius);
        for row in lo.1..=hi.1 {
            for col in lo.0..=hi.0 {
                if self.class((col, row)).solid {
                    take(self.cell_shape((col, row)).push(pos, radius), None);
                }
            }
        }
        let reach = Vec2::splat(radius);
        self.near(pos - reach, pos + reach, |slot, shape| {
            take(shape.push(pos, radius), Some(slot));
        });
        best.map(|(contact, _)| contact)
    }

    /// True when a circle overlaps any solid cell or blocker.
    fn overlaps(&self, pos: Vec2, radius: f32) -> bool {
        let (lo, hi) = self.cell_span(pos, radius);
        for row in lo.1..=hi.1 {
            for col in lo.0..=hi.0 {
                if self.class((col, row)).solid
                    && self.cell_shape((col, row)).push(pos, radius).is_some()
                {
                    return true;
                }
            }
        }
        let reach = Vec2::splat(radius);
        let mut any = false;
        self.near(pos - reach, pos + reach, |_, shape| {
            any = any || shape.push(pos, radius).is_some();
        });
        any
    }

    /// The cells a circle's bounds cover, inclusive.
    fn cell_span(&self, pos: Vec2, radius: f32) -> ((i32, i32), (i32, i32)) {
        (
            self.cell_at(Vec2::new(pos.x - radius, pos.y - radius)),
            self.cell_at(Vec2::new(pos.x + radius, pos.y + radius)),
        )
    }

    fn cell_shape(&self, cell: (i32, i32)) -> Shape {
        let half = self.cell_size * 0.5;
        Shape {
            blocker: Blocker {
                center: self.cell_center(cell),
                half_extents: Vec2::new(half, half),
                angle: 0.0,
                blocks_rays: true,
            },
            u: Vec2::new(1.0, 0.0),
            v: Vec2::new(0.0, 1.0),
        }
    }
}

/// What a blocker slot holds: an oriented box or a convex polygon.
#[derive(Clone, Copy, Debug)]
enum Piece {
    Box(Shape),
    Convex(Convex),
}

impl Piece {
    fn blocks_rays(&self) -> bool {
        match self {
            Piece::Box(shape) => shape.blocker.blocks_rays,
            Piece::Convex(convex) => convex.blocks_rays,
        }
    }

    /// The bounds, grown by `pad` on every side.
    fn bounds(&self, pad: f32) -> (Vec2, Vec2) {
        match self {
            Piece::Box(shape) => {
                let h = shape.blocker.half_extents;
                let reach = Vec2::new(
                    shape.u.x.abs() * h.x + shape.v.x.abs() * h.y,
                    shape.u.y.abs() * h.x + shape.v.y.abs() * h.y,
                ) + Vec2::splat(pad);
                let c = shape.blocker.center;
                (c - reach, c + reach)
            }
            Piece::Convex(convex) => convex.bounds(pad),
        }
    }

    /// Whether the piece holds `p`, edges included.
    fn covers(&self, p: Vec2) -> bool {
        match self {
            Piece::Box(shape) => {
                let local = shape.local(p);
                local.x.abs() <= shape.blocker.half_extents.x
                    && local.y.abs() <= shape.blocker.half_extents.y
            }
            Piece::Convex(convex) => convex.covers(p),
        }
    }

    fn push(&self, pos: Vec2, radius: f32) -> Option<(Vec2, f32)> {
        match self {
            Piece::Box(shape) => shape.push(pos, radius),
            Piece::Convex(convex) => convex.push(pos, radius),
        }
    }

    fn ray(&self, origin: Vec2, d: Vec2) -> Option<RayHit> {
        match self {
            Piece::Box(shape) => shape.ray(origin, d),
            Piece::Convex(convex) => convex.ray(origin, d),
        }
    }
}

impl Shape {
    /// A blocker ready for queries: `None` when its centre or size is not finite, and the
    /// axis-aligned square covering every rotation when only its angle is not.
    fn of(blocker: Blocker) -> Option<Self> {
        let finite = [
            blocker.center.x,
            blocker.center.y,
            blocker.half_extents.x,
            blocker.half_extents.y,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite {
            return None;
        }
        if !blocker.angle.is_finite() {
            let half = blocker.half_extents.length();
            return Self::of(Blocker {
                half_extents: Vec2::new(half, half),
                angle: 0.0,
                ..blocker
            });
        }
        let (sin, cos) = (
            euc_math::det::sin(blocker.angle),
            euc_math::det::cos(blocker.angle),
        );
        Some(Self {
            blocker: Blocker {
                half_extents: Vec2::new(blocker.half_extents.x.abs(), blocker.half_extents.y.abs()),
                ..blocker
            },
            u: Vec2::new(cos, sin),
            v: Vec2::new(-sin, cos),
        })
    }

    /// `p` in the box's frame.
    fn local(&self, p: Vec2) -> Vec2 {
        let r = p - self.blocker.center;
        Vec2::new(r.dot(self.u), r.dot(self.v))
    }

    fn world_dir(&self, local: Vec2) -> Vec2 {
        self.u * local.x + self.v * local.y
    }

    /// How to push a circle out of the box: the unit normal and the depth, or `None` when they
    /// do not overlap. A centre inside the box goes out through the nearest face.
    fn push(&self, pos: Vec2, radius: f32) -> Option<(Vec2, f32)> {
        let h = self.blocker.half_extents;
        let p = self.local(pos);
        let closest = Vec2::new(p.x.clamp(-h.x, h.x), p.y.clamp(-h.y, h.y));
        let off = p - closest;
        let dist_sq = off.dot(off);
        if dist_sq > 0.0 {
            if dist_sq >= radius * radius {
                return None;
            }
            let dist = dist_sq.sqrt();
            return Some((self.world_dir(off * (1.0 / dist)), radius - dist));
        }
        let (pen_x, pen_y) = (h.x - p.x.abs(), h.y - p.y.abs());
        let side = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        if pen_x <= pen_y {
            Some((self.world_dir(Vec2::new(side(p.x), 0.0)), pen_x + radius))
        } else {
            Some((self.world_dir(Vec2::new(0.0, side(p.y))), pen_y + radius))
        }
    }

    /// Ray against the box by slabs; `d` is a unit direction.
    fn ray(&self, origin: Vec2, d: Vec2) -> Option<RayHit> {
        let h = self.blocker.half_extents;
        let o = self.local(origin);
        let ld = Vec2::new(d.dot(self.u), d.dot(self.v));
        let mut t_min = f32::NEG_INFINITY;
        let mut t_max = f32::INFINITY;
        let mut normal = Vec2::ZERO;
        for (o, d, h, axis) in [
            (o.x, ld.x, h.x, Vec2::new(1.0, 0.0)),
            (o.y, ld.y, h.y, Vec2::new(0.0, 1.0)),
        ] {
            if d.abs() <= f32::EPSILON {
                if o.abs() > h {
                    return None;
                }
                continue;
            }
            let (near, far) = ((-h - o) / d, (h - o) / d);
            let (near, far, sign) = if near < far {
                (near, far, -1.0)
            } else {
                (far, near, 1.0)
            };
            if near > t_min {
                t_min = near;
                normal = axis * sign;
            }
            t_max = t_max.min(far);
        }
        if t_max < t_min.max(0.0) {
            return None;
        }
        if t_min < 0.0 {
            return Some(RayHit {
                distance: 0.0,
                point: origin,
                normal: d * -1.0,
            });
        }
        Some(RayHit {
            distance: t_min,
            point: origin + d * t_min,
            normal: self.world_dir(normal),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: u8 = 1;
    const SLOW: u8 = 2;
    const GLASS: u8 = 3;
    const OPEN: u8 = 0;

    fn classes() -> CellClasses {
        let mut classes = CellClasses::new();
        classes
            .set(OPEN, CellClass::OPEN)
            .set(
                SLOW,
                CellClass {
                    speed: 0.5,
                    path_cost: Some(3.0),
                    ..CellClass::OPEN
                },
            )
            .set(
                GLASS,
                CellClass {
                    solid: true,
                    blocks_rays: false,
                    speed: 0.0,
                    path_cost: None,
                },
            );
        classes
    }

    /// A 16x16 open grid of 1 m cells with a one-cell wall down column 8 and rows 2..14.
    fn walled() -> CollisionWorld {
        let mut grid = CellGrid::filled(16, 16, OPEN);
        for row in 2..14 {
            grid.set(8, row, WALL);
        }
        CollisionWorld::single(classes(), 1.0, grid, WALL)
    }

    fn inside_solid(world: &CollisionWorld, pos: Vec2) -> bool {
        world.class_at(pos).solid
    }

    #[test]
    fn from_channel_reads_one_channel_exactly() {
        let rgba: Vec<u8> = (0..=255u8)
            .flat_map(|i| [i, 255 - i, i.wrapping_mul(7), i.wrapping_mul(13)])
            .collect();
        for channel in 0..4 {
            let grid = CellGrid::from_channel(16, 16, &rgba, channel).unwrap();
            for i in 0..256usize {
                let (col, row) = ((i % 16) as i32, (i / 16) as i32);
                assert_eq!(grid.get(col, row), Some(rgba[i * 4 + channel]));
            }
        }
        assert!(CellGrid::from_channel(16, 16, &rgba, 4).is_err());
        assert!(CellGrid::from_channel(16, 15, &rgba, 1).is_err());
    }

    #[test]
    fn unknown_values_are_solid() {
        let classes = classes();
        assert_eq!(classes.get(200), CellClass::SOLID);
        assert!(CellClasses::new().get(OPEN).solid);
        let world = CollisionWorld::single(classes, 1.0, CellGrid::filled(2, 2, 200), OPEN);
        assert!(world.class_at(Vec2::new(0.5, 0.5)).solid);
        assert_eq!(world.path_cost((0, 0)), None);
    }

    #[test]
    fn missing_chunks_read_as_outside() {
        let mut world = CollisionWorld::new(classes(), 1.0, (4, 4), WALL);
        world
            .insert_chunk((0, 0), CellGrid::filled(4, 4, OPEN))
            .unwrap();
        assert_eq!(world.value((3, 3)), OPEN);
        assert_eq!(world.value((4, 0)), WALL);
        assert_eq!(world.value((-1, 0)), WALL);
        assert!(world.class_at(Vec2::new(-0.5, 0.5)).solid);
    }

    #[test]
    fn chunks_insert_and_remove() {
        let mut world = CollisionWorld::new(classes(), 0.5, (4, 4), WALL);
        let mut grid = CellGrid::filled(4, 4, OPEN);
        grid.set(1, 2, SLOW);
        world.insert_chunk((-1, 2), grid.clone()).unwrap();
        // Chunk (-1, 2) holds cells -4..0 by 8..12; its local (1, 2) is global (-3, 10).
        assert_eq!(world.value((-3, 10)), SLOW);
        assert_eq!(world.value((-4, 8)), OPEN);
        assert!(world
            .insert_chunk((0, 0), CellGrid::filled(3, 4, OPEN))
            .is_err());
        assert_eq!(world.remove_chunk((-1, 2)), Some(grid));
        assert_eq!(world.value((-3, 10)), WALL);
        assert_eq!(world.remove_chunk((-1, 2)), None);
    }

    #[test]
    fn move_circle_slides_along_a_wall() {
        let world = walled();
        // Moving right and down into the wall's left face: x stops, y keeps going.
        let start = Vec2::new(7.3, 5.0);
        let moved = world.move_circle(start, 0.4, Vec2::new(0.5, 0.5));
        assert!(moved.blocked);
        assert_eq!(moved.normal, Some(Vec2::new(-1.0, 0.0)));
        assert!((moved.pos.x - (8.0 - 0.4)).abs() < 1e-3, "{:?}", moved.pos);
        assert!((moved.pos.y - 5.5).abs() < 1e-5, "{:?}", moved.pos);
        // A free move is not blocked and goes the whole way.
        let free = world.move_circle(Vec2::new(3.0, 5.0), 0.4, Vec2::new(0.5, 0.5));
        assert!(!free.blocked);
        assert_eq!(free.normal, None);
        assert!((free.pos.x - 3.5).abs() < 1e-5 && (free.pos.y - 5.5).abs() < 1e-5);
    }

    #[test]
    fn move_circle_does_not_tunnel() {
        let world = walled();
        let moved = world.move_circle(Vec2::new(4.0, 6.5), 0.4, Vec2::new(10.0, 0.0));
        assert!(moved.blocked);
        assert!(moved.pos.x < 8.0 - 0.4 + 1e-3, "{:?}", moved.pos);
        assert!(!inside_solid(&world, moved.pos));
        // And from the other side.
        let back = world.move_circle(Vec2::new(12.0, 6.5), 0.4, Vec2::new(-10.0, 0.0));
        assert!(back.pos.x > 9.0 + 0.4 - 1e-3, "{:?}", back.pos);
    }

    #[test]
    fn move_circle_stops_at_a_rotated_blocker() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(16, 16, OPEN), WALL);
        // A thin box across the whole map, turned 45 degrees, so nothing slides round its end.
        let center = Vec2::new(8.0, 8.0);
        world.add_blocker(Blocker {
            center,
            half_extents: Vec2::new(20.0, 0.1),
            angle: std::f32::consts::FRAC_PI_4,
            blocks_rays: true,
        });
        let moved = world.move_circle(Vec2::new(8.0, 4.0), 0.3, Vec2::new(0.0, 8.0));
        assert!(moved.blocked);
        // Still on the start side: up and to the right of the box (y down).
        let side = Vec2::new(1.0, -1.0) * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (moved.pos - center).dot(side) >= 0.3 + 0.1 - 1e-3,
            "{:?}",
            moved.pos
        );
        let normal = moved.normal.unwrap();
        assert!((normal - side).length() < 1e-4, "{normal:?}");
    }

    #[test]
    fn slow_cells_scale_speed() {
        let mut grid = CellGrid::filled(8, 1, OPEN);
        grid.set(4, 0, SLOW);
        let world = CollisionWorld::single(classes(), 1.0, grid, WALL);
        assert_eq!(world.class_at(Vec2::new(1.5, 0.5)).speed, 1.0);
        assert_eq!(world.class_at(Vec2::new(4.5, 0.5)).speed, 0.5);
        assert_eq!(world.path_cost((4, 0)), Some(3.0));
    }

    #[test]
    fn raycast_hits_the_first_solid_cell_with_its_normal() {
        let world = walled();
        let hit = world
            .raycast(Vec2::new(2.5, 6.5), Vec2::new(1.0, 0.0), 100.0)
            .unwrap();
        assert!((hit.distance - 5.5).abs() < 1e-5, "{hit:?}");
        assert_eq!(hit.normal, Vec2::new(-1.0, 0.0));
        assert!((hit.point.x - 8.0).abs() < 1e-5);
        // Straight down from the top: the grid's bottom edge is outside (WALL).
        let down = world
            .raycast(Vec2::new(2.5, 0.5), Vec2::new(0.0, 3.0), 100.0)
            .unwrap();
        assert!((down.distance - 15.5).abs() < 1e-5);
        assert_eq!(down.normal, Vec2::new(0.0, -1.0));
    }

    #[test]
    fn raycast_hits_a_blocker() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(16, 16, OPEN), WALL);
        world.add_blocker(Blocker {
            center: Vec2::new(6.0, 4.0),
            half_extents: Vec2::new(0.5, 1.0),
            angle: 0.0,
            blocks_rays: true,
        });
        let hit = world
            .raycast(Vec2::new(1.0, 4.0), Vec2::new(1.0, 0.0), 100.0)
            .unwrap();
        assert!((hit.distance - 4.5).abs() < 1e-4, "{hit:?}");
        assert!((hit.normal.x + 1.0).abs() < 1e-5 && hit.normal.y.abs() < 1e-5);
        // A blocker that lets rays through is ignored.
        let id = world.add_blocker(Blocker {
            center: Vec2::new(3.0, 4.0),
            half_extents: Vec2::new(0.5, 0.5),
            angle: 0.0,
            blocks_rays: false,
        });
        assert_eq!(
            world.raycast(Vec2::new(1.0, 4.0), Vec2::new(1.0, 0.0), 100.0),
            Some(hit)
        );
        assert!(world.remove_blocker(id));
        assert!(!world.remove_blocker(id));
    }

    #[test]
    fn raycast_misses_return_none() {
        let world = walled();
        assert_eq!(
            world.raycast(Vec2::new(2.5, 6.5), Vec2::new(1.0, 0.0), 5.0),
            None
        );
        assert_eq!(world.raycast(Vec2::new(2.5, 6.5), Vec2::ZERO, 50.0), None);
        assert_eq!(
            world.raycast(Vec2::new(2.5, 6.5), Vec2::new(0.0, -1.0), 3.0),
            None
        );
    }

    #[test]
    fn sight_ignores_cells_that_do_not_block_rays() {
        let mut grid = CellGrid::filled(8, 3, OPEN);
        for row in 0..3 {
            grid.set(4, row, GLASS);
        }
        let world = CollisionWorld::single(classes(), 1.0, grid, WALL);
        let (a, b) = (Vec2::new(1.5, 1.5), Vec2::new(6.5, 1.5));
        assert!(world.line_of_sight(a, b));
        // Glass is still solid to bodies.
        let moved = world.move_circle(a, 0.3, Vec2::new(5.0, 0.0));
        assert!(moved.blocked && moved.pos.x < 4.0);
        // A wall in the same place blocks sight.
        let walled = walled();
        assert!(!walled.line_of_sight(Vec2::new(2.5, 6.5), Vec2::new(12.5, 6.5)));
        assert!(walled.line_of_sight(Vec2::new(2.5, 0.5), Vec2::new(12.5, 0.5)));
    }

    #[test]
    fn path_cost_skips_cells_under_blockers() {
        let mut world = CollisionWorld::single(classes(), 1.0, CellGrid::filled(8, 8, OPEN), WALL);
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
        let id = world.add_blocker(Blocker {
            center: Vec2::new(3.5, 3.5),
            half_extents: Vec2::new(0.6, 0.6),
            angle: 0.0,
            blocks_rays: false,
        });
        assert_eq!(world.path_cost((3, 3)), None);
        // Its neighbours' centres are outside the box.
        assert_eq!(world.path_cost((4, 3)), Some(1.0));
        world.remove_blocker(id);
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
    }

    #[test]
    fn queries_repeat_exactly() {
        let run = || {
            let mut world = walled();
            world.add_blocker(Blocker {
                center: Vec2::new(4.0, 10.0),
                half_extents: Vec2::new(1.5, 0.3),
                angle: 0.7,
                blocks_rays: true,
            });
            let mut pos = Vec2::new(3.3, 3.1);
            let mut out = Vec::new();
            for i in 0..200 {
                let t = i as f32 * 0.37;
                let delta = Vec2::new(0.3 * (t * 1.3).sin(), 0.25 * (t * 0.7).cos() + 0.05);
                let moved = world.move_circle(pos, 0.35, delta);
                pos = moved.pos;
                out.push((pos.x.to_bits(), pos.y.to_bits()));
                if let Some(hit) = world.raycast(pos, delta, 20.0) {
                    out.push((hit.distance.to_bits(), hit.normal.x.to_bits()));
                }
            }
            out
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn from_layer_uses_tile_flags() {
        const BLOCKS: u32 = 1 << 3;
        let mut set = TileSet::new("cells", "cells.png", 8, 8, 2, 2);
        set.flags = vec![0, BLOCKS, 0, 0];
        let layer = TileLayer::new(3, 1, vec![0, 1, 0]).unwrap();
        let grid =
            CellGrid::from_layer(
                &layer,
                &set,
                |flags| {
                    if flags & BLOCKS != 0 {
                        WALL
                    } else {
                        OPEN
                    }
                },
            );
        assert_eq!((grid.width, grid.height), (3, 1));
        assert_eq!(
            [
                grid.get(0, 0),
                grid.get(1, 0),
                grid.get(2, 0),
                grid.get(3, 0)
            ],
            [Some(OPEN), Some(WALL), Some(OPEN), None]
        );
    }

    #[test]
    fn move_circle_clamps_an_overlong_step() {
        let world = CollisionWorld::single(classes(), 1.0, CellGrid::filled(64, 4, OPEN), WALL);
        let start = Vec2::new(1.0, 2.0);
        // 64 sub-steps of half of 0.25 m is 8 m; ask for 20.
        let (moved, clamped) = world.move_clamped(start, 0.25, Vec2::new(20.0, 0.0));
        assert!(clamped && moved.blocked);
        assert!((moved.pos.x - 9.0).abs() < 1e-4, "{:?}", moved.pos);
        // The public call asserts in debug builds and clamps in release builds.
        let public =
            std::panic::catch_unwind(|| world.move_circle(start, 0.25, Vec2::new(20.0, 0.0)));
        if cfg!(debug_assertions) {
            assert!(public.is_err());
        } else {
            assert_eq!(public.unwrap(), moved);
        }
    }

    #[test]
    fn classes_round_trip_through_ron() {
        let classes = classes();
        let text = ron::to_string(&classes).unwrap();
        // Only the values that differ from SOLID are written.
        assert!(!text.contains("200"), "{text}");
        let back: CellClasses = ron::from_str(&text).unwrap();
        assert_eq!(back, classes);
        let authored: CellClasses = ron::from_str(
            "{ 7: (solid: false, blocks_rays: false, speed: 0.25, path_cost: None) }",
        )
        .unwrap();
        assert_eq!(authored.get(7).speed, 0.25);
        assert_eq!(authored.get(8), CellClass::SOLID);
    }

    #[test]
    fn move_circle_never_ends_inside_a_solid_cell() {
        let world = walled();
        let mut pos = Vec2::new(7.2, 1.2);
        for i in 0..400 {
            let a = i as f32 * 0.21;
            let moved = world.move_circle(pos, 0.45, Vec2::new(a.cos() * 0.2, a.sin() * 0.2));
            pos = moved.pos;
            assert!(!inside_solid(&world, pos), "step {i}: {pos:?}");
        }
    }

    /// Slides a circle pressed against a wall for 100 steps and returns how far it went along it.
    fn slide(world: &CollisionWorld, start: Vec2, press: Vec2, along: Vec2) -> (f32, Option<Vec2>) {
        let mut pos = start;
        let mut normal = None;
        for _ in 0..100 {
            let moved = world.move_circle(pos, 0.4, press * 0.1 + along * 0.1);
            pos = moved.pos;
            normal = moved.normal;
        }
        ((pos - start).dot(along), normal)
    }

    #[test]
    fn move_circle_slides_the_same_both_ways() {
        for vertical in [true, false] {
            // A wall one cell thick and 64 long, built from cells or as one box.
            let mut grid = CellGrid::filled(64, 64, OPEN);
            for i in 0..64 {
                if vertical {
                    grid.set(32, i, WALL);
                } else {
                    grid.set(i, 32, WALL);
                }
            }
            let cells = CollisionWorld::single(classes(), 1.0, grid, OPEN);
            let mut boxed =
                CollisionWorld::single(classes(), 1.0, CellGrid::filled(64, 64, OPEN), OPEN);
            let (center, half) = if vertical {
                (Vec2::new(32.5, 32.0), Vec2::new(0.5, 32.0))
            } else {
                (Vec2::new(32.0, 32.5), Vec2::new(32.0, 0.5))
            };
            boxed.add_blocker(Blocker {
                center,
                half_extents: half,
                angle: 0.0,
                blocks_rays: true,
            });
            let (press, start) = if vertical {
                (Vec2::new(1.0, 0.0), Vec2::new(31.5, 27.0))
            } else {
                (Vec2::new(0.0, 1.0), Vec2::new(27.0, 31.5))
            };
            let along = Vec2::new(press.y, press.x);
            for sign in [1.0, -1.0] {
                let (on_cells, normal) = slide(&cells, start, press, along * sign);
                let (on_box, _) = slide(&boxed, start, press, along * sign);
                assert!(
                    (on_cells - 10.0).abs() < 1e-3,
                    "{vertical} {sign}: {on_cells}"
                );
                assert!((on_cells - on_box).abs() < 1e-3, "{on_cells} {on_box}");
                // The face normal; at a seam the neighbour's corner can tie it to within
                // rounding, which tilts it by no more than that.
                let normal = normal.unwrap();
                assert!((normal - press * -1.0).length() < 1e-3, "{normal:?}");
            }
        }
    }

    #[test]
    fn sight_is_symmetric_through_corners() {
        for solid in [(1, 0), (0, 1)] {
            let mut grid = CellGrid::filled(4, 4, OPEN);
            grid.set(solid.0, solid.1, WALL);
            let world = CollisionWorld::single(classes(), 1.0, grid, WALL);
            let (a, b) = (Vec2::new(0.5, 0.5), Vec2::new(1.5, 1.5));
            assert!(!world.line_of_sight(a, b), "{solid:?}");
            assert!(!world.line_of_sight(b, a), "{solid:?}");
            // The other diagonal through the same corner is clear both ways.
            let (c, d) = (Vec2::new(1.5, 0.5), Vec2::new(0.5, 1.5));
            let open = if solid == (1, 0) {
                (d, Vec2::new(2.5, 2.5))
            } else {
                (c, Vec2::new(2.5, 2.5))
            };
            assert_eq!(
                world.line_of_sight(open.0, open.1),
                world.line_of_sight(open.1, open.0)
            );
        }
        let world = CollisionWorld::single(classes(), 1.0, CellGrid::filled(4, 4, OPEN), WALL);
        assert!(world.line_of_sight(Vec2::new(0.5, 0.5), Vec2::new(2.5, 2.5)));
        assert!(world.line_of_sight(Vec2::new(2.5, 2.5), Vec2::new(0.5, 0.5)));
    }

    #[test]
    fn raycast_prefers_the_nearer_of_cell_and_blocker() {
        let blocker = |x: f32| Blocker {
            center: Vec2::new(x, 6.5),
            half_extents: Vec2::new(0.25, 0.5),
            angle: 0.0,
            blocks_rays: true,
        };
        let origin = Vec2::new(2.5, 6.5);
        // A blocker behind the wall (x 8..9) is not hit.
        let mut world = walled();
        world.add_blocker(blocker(11.0));
        let hit = world.raycast(origin, Vec2::new(1.0, 0.0), 100.0).unwrap();
        assert!((hit.distance - 5.5).abs() < 1e-5, "{hit:?}");
        // A blocker in front of it is.
        let mut world = walled();
        world.add_blocker(blocker(5.0));
        let hit = world.raycast(origin, Vec2::new(1.0, 0.0), 100.0).unwrap();
        assert!((hit.distance - 2.25).abs() < 1e-5, "{hit:?}");
        // A blocker just past the end of the ray is not hit (its face is at 4.75).
        assert_eq!(world.raycast(origin, Vec2::new(1.0, 0.0), 2.2), None);
        assert!(world.line_of_sight(origin, Vec2::new(4.7, 6.5)));
    }

    #[test]
    fn circle_inside_a_box_leaves_by_the_nearest_face() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(16, 16, OPEN), WALL);
        // 4 m wide and 2 m tall: from (5.3, 5.6) the bottom face is nearest.
        world.add_blocker(Blocker {
            center: Vec2::new(5.0, 5.0),
            half_extents: Vec2::new(2.0, 1.0),
            angle: 0.0,
            blocks_rays: true,
        });
        let moved = world.move_circle(Vec2::new(5.3, 5.6), 0.2, Vec2::new(0.01, 0.0));
        assert_eq!(moved.normal, Some(Vec2::new(0.0, 1.0)));
        assert!((moved.pos.y - 6.2).abs() < 1e-3, "{:?}", moved.pos);
        assert!((moved.pos.x - 5.31).abs() < 1e-4, "{:?}", moved.pos);
        assert!(!world.overlaps(moved.pos, 0.2));
    }

    #[test]
    fn move_circle_does_not_squeeze_into_a_narrow_gap() {
        // A gap 0.7 m wide between a box (x up to 9.3) and a cell wall (x from 10).
        let mut grid = CellGrid::filled(16, 16, OPEN);
        for row in 5..16 {
            grid.set(10, row, WALL);
        }
        let mut world = CollisionWorld::single(classes(), 1.0, grid, WALL);
        world.add_blocker(Blocker {
            center: Vec2::new(9.0, 10.5),
            half_extents: Vec2::new(0.3, 5.5),
            angle: 0.0,
            blocks_rays: true,
        });
        for x in [9.5, 9.65, 9.8] {
            let moved = world.move_circle(Vec2::new(x, 3.0), 0.4, Vec2::new(0.0, 4.0));
            assert!(moved.blocked);
            assert!(moved.pos.y < 5.0, "{x}: {:?}", moved.pos);
            assert!(!world.overlaps(moved.pos, 0.4), "{x}: {:?}", moved.pos);
        }
        // A circle that fits goes through.
        let thin = world.move_circle(Vec2::new(9.65, 3.0), 0.3, Vec2::new(0.0, 4.0));
        assert!(thin.pos.y > 6.9, "{:?}", thin.pos);
    }

    impl CollisionWorld {
        /// The same world with every blocker in the list every query tests: the linear scan in
        /// slot order the index must agree with.
        fn linear(&self) -> Self {
            let mut world = self.clone();
            world.index = BlockerIndex::default();
            for (slot, entry) in world.blockers.iter_mut().enumerate() {
                // Masked blockers are out of the index, so out of the scan too.
                if entry.span.is_some() {
                    entry.span = Some(Span::Wide);
                    world.index.wide.push(slot as u32);
                }
            }
            world
        }
    }

    /// A seeded streamed map: 4x4 chunks of 16x16 cells with scattered walls, slow ground and
    /// glass, and 300 blockers (some huge, some exact copies so ties happen), then removals and
    /// moves.
    fn seeded_world(seed: u64) -> (CollisionWorld, Vec<BlockerId>) {
        use euc_math::{Rng, StreamId};
        let mut rng = Rng::stream(seed, StreamId::from_name("tile07"));
        let mut world = CollisionWorld::new(classes(), 1.0, (16, 16), WALL);
        for key in 0..16 {
            let mut grid = CellGrid::filled(16, 16, OPEN);
            for i in 0..256 {
                let value = match rng.range_u32(0..40) {
                    0..=2 => WALL,
                    3 => GLASS,
                    4..=6 => SLOW,
                    _ => OPEN,
                };
                grid.set(i % 16, i / 16, value);
            }
            world.insert_chunk((key % 4, key / 4), grid).unwrap();
        }
        let random = |rng: &mut Rng| {
            let huge = rng.range_u32(0..50) == 0;
            // A huge box covers 50 x 50 buckets, past the cap, so it goes in the wide list.
            let half = if huge { 200.0 } else { 0.1 + rng.f32() * 3.0 };
            let tall = if huge { 200.0 } else { 0.1 + rng.f32() * 3.0 };
            Blocker {
                center: Vec2::new(rng.f32() * 84.0 - 10.0, rng.f32() * 84.0 - 10.0),
                half_extents: Vec2::new(half, tall),
                angle: if rng.chance(0.5) {
                    0.0
                } else {
                    rng.f32() * 6.3
                },
                blocks_rays: rng.chance(0.7),
            }
        };
        let mut ids = Vec::new();
        let mut last = random(&mut rng);
        for _ in 0..300 {
            if !rng.chance(0.1) {
                last = random(&mut rng);
            }
            ids.push(world.add_blocker(last));
        }
        for _ in 0..60 {
            let id = ids[rng.range_u32(0..ids.len() as u32) as usize];
            world.remove_blocker(id);
        }
        for _ in 0..60 {
            let id = ids[rng.range_u32(0..ids.len() as u32) as usize];
            let blocker = random(&mut rng);
            world.move_blocker(id, blocker);
        }
        // Freed slots are reused, so later slots are not always later blockers.
        for _ in 0..20 {
            ids.push(world.add_blocker(random(&mut rng)));
        }
        // Convex polygons (TILE-02): some new, some the exact square of a box so they tie, and
        // slots changing kind both ways.
        let convex = |rng: &mut Rng| {
            let k = rng.range_u32(3..9) as usize;
            let center = Vec2::new(rng.f32() * 84.0 - 10.0, rng.f32() * 84.0 - 10.0);
            let r = 0.2 + rng.f32() * 3.0;
            let base = rng.f32() * 6.3;
            let points: Vec<Vec2> = (0..k)
                .map(|i| {
                    let a = base + (i as f32 + rng.f32() * 0.5) * std::f32::consts::TAU / k as f32;
                    center + Vec2::new(euc_math::det::cos(a), euc_math::det::sin(a)) * r
                })
                .collect();
            ConvexBlocker::new(&points, rng.chance(0.7)).unwrap()
        };
        for _ in 0..40 {
            if rng.chance(0.2) {
                let b = random(&mut rng);
                let h = b.half_extents;
                ids.push(world.add_blocker(Blocker { angle: 0.0, ..b }));
                let square = [
                    b.center - h,
                    b.center + Vec2::new(h.x, -h.y),
                    b.center + h,
                    b.center + Vec2::new(-h.x, h.y),
                ];
                ids.push(world.add_convex(ConvexBlocker::new(&square, b.blocks_rays).unwrap()));
            } else {
                ids.push(world.add_convex(convex(&mut rng)));
            }
        }
        for _ in 0..20 {
            let id = ids[rng.range_u32(0..ids.len() as u32) as usize];
            if rng.chance(0.5) {
                let c = convex(&mut rng);
                world.move_convex(id, c);
            } else {
                let b = random(&mut rng);
                world.move_blocker(id, b);
            }
        }
        (world, ids)
    }

    #[test]
    fn the_index_agrees_with_a_linear_scan() {
        use euc_math::{Rng, StreamId};
        for seed in 0..4 {
            let (world, _) = seeded_world(seed);
            assert!(!world.index.wide.is_empty(), "seed {seed}: no huge blocker");
            let linear = world.linear();
            let mut rng = Rng::stream(seed, StreamId::from_name("tile07 queries"));
            let point = |rng: &mut Rng| Vec2::new(rng.f32() * 84.0 - 10.0, rng.f32() * 84.0 - 10.0);
            for i in 0..1500 {
                let a = point(&mut rng);
                let b = point(&mut rng);
                let dir = b - a;
                // Some rays run along a bucket edge, through bucket corners or straight down.
                let (a, dir) = match i % 10 {
                    0 => (Vec2::new(16.0, a.y), Vec2::new(0.0, dir.y)),
                    1 => (Vec2::new(8.0, 8.0), Vec2::new(1.0, 1.0)),
                    _ => (a, dir),
                };
                let max = rng.f32() * 120.0;
                assert_eq!(
                    world.raycast(a, dir, max),
                    linear.raycast(a, dir, max),
                    "{seed} {i}"
                );
                assert_eq!(
                    world.line_of_sight(a, b),
                    linear.line_of_sight(a, b),
                    "{seed} {i}"
                );
                let cell = world.cell_at(a);
                assert_eq!(world.path_cost(cell), linear.path_cost(cell), "{seed} {i}");
                let radius = 0.1 + rng.f32() * 1.5;
                let delta = Vec2::new(rng.f32() * 4.0 - 2.0, rng.f32() * 4.0 - 2.0);
                assert_eq!(
                    world.move_circle(a, radius, delta),
                    linear.move_circle(a, radius, delta),
                    "{seed} {i}"
                );
            }
        }
    }

    #[test]
    fn ties_go_to_the_lower_slot_whatever_bucket_is_visited_first() {
        let open = || CollisionWorld::single(classes(), 1.0, CellGrid::filled(32, 32, OPEN), WALL);
        let boxed = |center: Vec2, half: Vec2| Blocker {
            center,
            half_extents: half,
            angle: 0.0,
            blocks_rays: true,
        };
        // A ray along the diagonal meets both boxes 9 / cos 45° along, through different faces.
        // The higher slot reaches into bucket (0, 1), which the ray visits first.
        let mut world = open();
        world.add_blocker(boxed(Vec2::new(9.5, 9.5), Vec2::new(0.5, 0.5)));
        world.add_blocker(boxed(Vec2::new(8.5, 9.5), Vec2::new(1.5, 0.5)));
        let hit = world
            .raycast(Vec2::ZERO, Vec2::new(1.0, 1.0), 100.0)
            .unwrap();
        assert_eq!(hit.normal, Vec2::new(-1.0, 0.0), "{hit:?}");
        assert_eq!(
            Some(hit),
            world
                .linear()
                .raycast(Vec2::ZERO, Vec2::new(1.0, 1.0), 100.0)
        );
        // A circle inside two boxes, 1 m from a face of each: the lower slot's face wins, though
        // the higher slot's first bucket comes first.
        let mut world = open();
        // The circle reaches into bucket (0, 0), where only the higher slot is listed.
        world.add_blocker(boxed(Vec2::new(9.5, 4.0), Vec2::new(1.0, 2.0)));
        world.add_blocker(boxed(Vec2::new(9.5, 4.0), Vec2::new(3.0, 1.25)));
        let pos = Vec2::new(9.5, 4.25);
        let contact = world.deepest(pos, 1.6).unwrap();
        assert_eq!(contact, (Vec2::new(1.0, 0.0), 2.6));
        assert_eq!(Some(contact), world.linear().deepest(pos, 1.6));
    }

    #[test]
    fn moving_and_removing_blockers_updates_the_index() {
        let mut world = walled();
        let post = Blocker {
            center: Vec2::new(3.5, 3.5),
            half_extents: Vec2::new(0.5, 0.5),
            angle: 0.0,
            blocks_rays: true,
        };
        let id = world.add_blocker(post);
        assert_eq!(world.path_cost((3, 3)), None);
        // Moved into another bucket: the old cell is free, the new one is covered.
        assert!(world.move_blocker(
            id,
            Blocker {
                center: Vec2::new(12.5, 12.5),
                ..post
            }
        ));
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
        assert_eq!(world.path_cost((12, 12)), None);
        let hit = world
            .raycast(Vec2::new(12.5, 0.5), Vec2::new(0.0, 1.0), 20.0)
            .unwrap();
        assert!((hit.distance - 11.5).abs() < 1e-5, "{hit:?}");
        // Spread over four buckets: listed once per bucket, taken once per query.
        assert!(world.move_blocker(
            id,
            Blocker {
                center: Vec2::new(8.0, 8.0),
                ..post
            }
        ));
        assert_eq!(world.index.buckets.len(), 4);
        assert_eq!(world.path_cost((7, 7)), None);
        assert!(world.remove_blocker(id));
        assert!(world.index.buckets.is_empty());
        assert_eq!(world.path_cost((7, 7)), Some(1.0));
        // A stale id moves nothing.
        assert!(!world.move_blocker(id, post));
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
        // A huge box goes in the list every query tests.
        let wide = world.add_blocker(Blocker {
            half_extents: Vec2::splat(1000.0),
            ..post
        });
        assert_eq!(world.index.wide, [wide.index]);
        assert!(world.index.buckets.is_empty());
        assert_eq!(world.path_cost((15, 15)), None);
    }

    #[test]
    fn malformed_blockers_do_not_break_queries() {
        let mut world = walled();
        let flipped = Blocker {
            center: Vec2::new(4.0, 6.5),
            half_extents: Vec2::new(-0.5, -0.5),
            angle: 0.0,
            blocks_rays: true,
        };
        world.add_blocker(flipped);
        // A negative half-extent is its size.
        let hit = world
            .raycast(Vec2::new(1.5, 6.5), Vec2::new(1.0, 0.0), 100.0)
            .unwrap();
        assert!((hit.distance - 2.0).abs() < 1e-5, "{hit:?}");
        // A blocker with a value that is not finite is inert: moves and rays ignore it.
        let nan = Blocker {
            half_extents: Vec2::new(f32::NAN, 1.0),
            ..flipped
        };
        assert!(Shape::of(nan).is_none());
        let mut world = walled();
        let id = world.insert_blocker(Shape::of(nan).map(Piece::Box));
        let moved = world.move_circle(Vec2::new(2.0, 2.0), 0.3, Vec2::new(1.0, 0.0));
        assert!(!moved.blocked);
        assert_eq!(
            world.raycast(Vec2::new(1.5, 6.5), Vec2::new(1.0, 0.0), 5.0),
            None
        );
        assert!(world.remove_blocker(id));
        // A bad angle alone covers every rotation: a 2x1 box becomes a square of half sqrt(5).
        let spun = Shape::of(Blocker {
            half_extents: Vec2::new(2.0, 1.0),
            angle: f32::INFINITY,
            ..flipped
        })
        .unwrap();
        assert!((spun.blocker.half_extents.x - 5f32.sqrt()).abs() < 1e-6);
        assert_eq!(spun.blocker.half_extents.x, spun.blocker.half_extents.y);
        // `add_blocker` asserts on one in debug builds.
        let added = std::panic::catch_unwind(move || walled().add_blocker(nan));
        assert_eq!(added.is_err(), cfg!(debug_assertions));
    }

    fn convex(points: &[(f32, f32)], blocks_rays: bool) -> ConvexBlocker {
        let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        ConvexBlocker::new(&points, blocks_rays).unwrap()
    }

    #[test]
    fn convex_blocker_rejects_bad_polygons() {
        let p = |points: &[(f32, f32)]| {
            let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
            ConvexBlocker::new(&points, true)
        };
        assert!(p(&[(0.0, 0.0), (1.0, 0.0)]).is_err());
        assert!(p(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]).is_err());
        assert!(
            p(&[(0.0, 0.0), (2.0, 0.0), (1.0, 0.5), (1.0, 2.0)]).is_err(),
            "dented"
        );
        assert!(p(&[(0.0, 0.0), (f32::INFINITY, 0.0), (0.0, 1.0)]).is_err());
        assert!(p(&[(0.0, 0.0); 9]).is_err());
        // A pentagram turns the same way at every point but goes round twice.
        let star: Vec<(f32, f32)> = (0..5)
            .map(|i| {
                let a = i as f32 * 2.0 * std::f32::consts::TAU / 5.0;
                (euc_math::det::cos(a), euc_math::det::sin(a))
            })
            .collect();
        assert!(p(&star).is_err());
        // Either winding, with a repeated and a collinear point dropped.
        let square = p(&[
            (0.0, 0.0),
            (0.0, 1.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (1.0, 0.5),
            (1.0, 0.0),
        ])
        .unwrap();
        assert_eq!(square.points().len(), 4);
        assert!(crate::convex::twice_area(square.points()) > 0.0);
    }

    #[test]
    fn move_circle_slides_along_a_convex_slope() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(20, 20, OPEN), WALL);
        // A ramp from (2, 10) up to (12, 5): its top face runs at about -26.6 degrees.
        world.add_convex(convex(&[(2.0, 10.0), (12.0, 5.0), (12.0, 10.0)], true));
        let start = Vec2::new(6.0, 4.0);
        let mut pos = start;
        let mut normal = None;
        for _ in 0..40 {
            let moved = world.move_circle(pos, 0.4, Vec2::new(0.0, 0.2));
            pos = moved.pos;
            normal = moved.normal.or(normal);
        }
        // It ends resting on the face, pushed along it toward lower ground, never inside.
        let n = normal.expect("touched the slope");
        let face = Vec2::new(-5.0, -10.0) * (1.0 / 125f32.sqrt());
        assert!((n - face).length() < 1e-4, "{n:?}");
        let on_face = (pos - Vec2::new(2.0, 10.0)).dot(face);
        assert!((on_face - 0.4).abs() < 1e-2, "{on_face}");
        assert!(pos.x < start.x, "slid down the slope: {pos:?}");
        // A move into the side stops at the vertical face.
        let moved = world.move_circle(Vec2::new(14.0, 8.0), 0.5, Vec2::new(-3.0, 0.0));
        assert!(
            moved.blocked && (moved.pos.x - 12.5).abs() < 1e-3,
            "{moved:?}"
        );
        assert_eq!(moved.normal, Some(Vec2::new(1.0, 0.0)));
    }

    #[test]
    fn raycast_hits_a_convex_blocker_with_its_face_normal() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(20, 20, OPEN), WALL);
        world.add_convex(convex(
            &[(5.0, 5.0), (8.0, 2.0), (11.0, 5.0), (8.0, 8.0)],
            true,
        ));
        let hit = world
            .raycast(Vec2::new(1.0, 5.0), Vec2::new(1.0, 0.0), 30.0)
            .unwrap();
        assert!((hit.distance - 4.0).abs() < 1e-5, "{hit:?}");
        // The left corner: either face it touches gives a normal facing back at the ray.
        assert!(hit.normal.x < 0.0);
        let hit = world
            .raycast(Vec2::new(4.0, 2.0), Vec2::new(1.0, 1.0), 30.0)
            .unwrap();
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!((hit.normal - Vec2::new(-s, -s)).length() < 1e-5, "{hit:?}");
        assert!((hit.point - Vec2::new(6.0, 4.0)).length() < 1e-4, "{hit:?}");
        // From inside: a hit at 0 facing back along the ray.
        let inside = world
            .raycast(Vec2::new(8.0, 5.0), Vec2::new(0.0, 1.0), 30.0)
            .unwrap();
        assert_eq!(
            (inside.distance, inside.normal),
            (0.0, Vec2::new(0.0, -1.0))
        );
        assert_eq!(
            world.raycast(Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0), 15.0),
            None
        );
        // One that does not block rays stops moves only.
        let mut glass =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(20, 20, OPEN), WALL);
        glass.add_convex(convex(
            &[(5.0, 5.0), (8.0, 2.0), (11.0, 5.0), (8.0, 8.0)],
            false,
        ));
        assert!(glass.line_of_sight(Vec2::new(1.0, 5.0), Vec2::new(15.0, 5.0)));
        assert!(
            glass
                .move_circle(Vec2::new(3.0, 5.0), 0.5, Vec2::new(3.0, 0.0))
                .blocked
        );
    }

    #[test]
    fn path_cost_skips_cells_under_convex_blockers() {
        let mut world =
            CollisionWorld::single(classes(), 1.0, CellGrid::filled(10, 10, OPEN), WALL);
        // A triangle over the centres of (2, 2), (3, 2) and (2, 3) but not (3, 3).
        let id = world.add_convex(convex(&[(2.0, 2.0), (4.0, 2.0), (2.0, 4.0)], true));
        assert_eq!(world.path_cost((2, 2)), None);
        assert_eq!(
            world.path_cost((3, 2)),
            None,
            "a centre on the edge is covered"
        );
        assert_eq!(world.path_cost((2, 3)), None);
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
        // Moving the slot to a box keeps the id and changes what it covers.
        assert!(world.move_blocker(
            id,
            Blocker {
                center: Vec2::new(3.5, 3.5),
                half_extents: Vec2::new(0.5, 0.5),
                angle: 0.0,
                blocks_rays: true,
            }
        ));
        assert_eq!(world.path_cost((2, 2)), Some(1.0));
        assert_eq!(world.path_cost((3, 3)), None);
        assert!(world.move_convex(id, convex(&[(2.0, 2.0), (4.0, 2.0), (2.0, 4.0)], true)));
        assert_eq!(world.path_cost((3, 3)), Some(1.0));
        assert!(world.remove_blocker(id));
        assert!(!world.move_convex(id, convex(&[(2.0, 2.0), (4.0, 2.0), (2.0, 4.0)], true)));
        assert_eq!(world.path_cost((2, 2)), Some(1.0));
    }

    #[test]
    fn a_square_convex_blocker_matches_the_box() {
        use euc_math::{Rng, StreamId};
        let ground =
            || CollisionWorld::single(classes(), 1.0, CellGrid::filled(24, 24, OPEN), WALL);
        let (mut boxed, mut poly) = (ground(), ground());
        boxed.add_blocker(Blocker {
            center: Vec2::new(12.0, 12.0),
            half_extents: Vec2::new(3.0, 2.0),
            angle: 0.0,
            blocks_rays: true,
        });
        poly.add_convex(convex(
            &[(9.0, 10.0), (15.0, 10.0), (15.0, 14.0), (9.0, 14.0)],
            true,
        ));
        let mut rng = Rng::stream(3, StreamId::from_name("tile02 square"));
        let near = |a: Vec2, b: Vec2| (a - b).length() < 1e-4;
        for i in 0..2000 {
            let a = Vec2::new(rng.f32() * 24.0, rng.f32() * 24.0);
            let b = Vec2::new(rng.f32() * 24.0, rng.f32() * 24.0);
            match (boxed.raycast(a, b - a, 40.0), poly.raycast(a, b - a, 40.0)) {
                (Some(x), Some(y)) => {
                    assert!((x.distance - y.distance).abs() < 1e-4, "{i}: {x:?} {y:?}");
                    assert!(near(x.point, y.point), "{i}: {x:?} {y:?}");
                    // At an exact corner the faces may differ; elsewhere they agree.
                    if x.distance > 0.0
                        && (x.point.x - 9.0).abs().min((x.point.x - 15.0).abs()) > 1e-3
                        && (x.point.y - 10.0).abs().min((x.point.y - 14.0).abs()) > 1e-3
                    {
                        assert_eq!(x.normal, y.normal, "{i}");
                    }
                }
                (x, y) => assert_eq!(x.is_some(), y.is_some(), "{i}: {x:?} {y:?}"),
            }
            let cell = boxed.cell_at(a);
            assert_eq!(boxed.path_cost(cell), poly.path_cost(cell), "{i}");
            let delta = Vec2::new(rng.f32() * 4.0 - 2.0, rng.f32() * 4.0 - 2.0);
            let radius = 0.2 + rng.f32();
            let (x, y) = (
                boxed.move_circle(a, radius, delta),
                poly.move_circle(a, radius, delta),
            );
            assert!(near(x.pos, y.pos), "{i}: {x:?} {y:?}");
            assert_eq!(x.blocked, y.blocked, "{i}");
        }
    }
}
