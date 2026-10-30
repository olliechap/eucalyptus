//! Kinematic queries over cell grids for 2D games: what a cell value means ([`CellClass`], the
//! game's table), grids of cell values from an image channel or a tile layer ([`CellGrid`]),
//! and a [`CollisionWorld`] that keeps them in chunks beside solid oriented boxes
//! ([`Blocker`]) and answers `move_circle`, `raycast`, `line_of_sight`, `class_at` and
//! `path_cost`.
//!
//! World space is metres, x right and y down; cell rows grow down. Queries run on the fixed
//! tick: they use only + − × ÷ and `sqrt`, iterate in a fixed order and never allocate. This is
//! not a rigid-body engine: what a pawn does on contact is the gameplay framework's.

use std::collections::BTreeMap;

use euc_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::{TileLayer, TileSet, TilemapError};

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
    shape: Option<Shape>,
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

    /// Drops a chunk; its cells read as `outside` again.
    pub fn remove_chunk(&mut self, key: (i32, i32)) -> Option<CellGrid> {
        self.chunks.remove(&key)
    }

    /// Adds a solid box. Negative half-extents are taken as their size. A value that is not
    /// finite asserts in debug builds; in release, a bad angle alone gives the square that covers
    /// the box at every rotation, and a bad centre or size gives a blocker that is kept (its id
    /// stays valid) but blocks nothing, since no box is the closed answer to it.
    pub fn add_blocker(&mut self, blocker: Blocker) -> BlockerId {
        let shape = Shape::of(blocker);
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

    fn insert_blocker(&mut self, shape: Option<Shape>) -> BlockerId {
        let index = match self.blockers.iter().position(|slot| !slot.used) {
            Some(index) => index,
            None => {
                self.blockers.push(Slot {
                    generation: 0,
                    used: false,
                    shape: None,
                });
                self.blockers.len() - 1
            }
        };
        let slot = &mut self.blockers[index];
        slot.used = true;
        slot.shape = shape;
        BlockerId {
            index: index as u32,
            generation: slot.generation,
        }
    }

    /// Removes a blocker; false when the id is stale or was never added.
    pub fn remove_blocker(&mut self, id: BlockerId) -> bool {
        match self.blockers.get_mut(id.index as usize) {
            Some(slot) if slot.generation == id.generation && slot.used => {
                slot.used = false;
                slot.shape = None;
                slot.generation = slot.generation.wrapping_add(1);
                true
            }
            _ => false,
        }
    }

    pub fn classes(&self) -> &CellClasses {
        &self.classes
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
        let covered = self.shapes().any(|shape| {
            let local = shape.local(center);
            local.x.abs() <= shape.blocker.half_extents.x
                && local.y.abs() <= shape.blocker.half_extents.y
        });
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
            delta = delta * (max_length / length);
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
                pos = pos + axis;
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
        let mut best = cells;
        for shape in self.shapes().filter(|shape| shape.blocker.blocks_rays) {
            if let Some(hit) = shape.ray(origin, d)
                && hit.distance <= limit
                && best.is_none_or(|b| hit.distance < b.distance)
            {
                best = Some(hit);
            }
        }
        best
    }

    /// True when nothing that blocks rays lies between `a` and `b`.
    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool {
        let delta = b - a;
        self.raycast(a, delta, delta.length()).is_none()
    }

    fn class(&self, cell: (i32, i32)) -> CellClass {
        self.classes.get(self.value(cell))
    }

    fn shapes(&self) -> impl Iterator<Item = &Shape> {
        self.blockers
            .iter()
            .filter(|slot| slot.used)
            .filter_map(|slot| slot.shape.as_ref())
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
            *pos = *pos + normal * (depth + SKIN);
            last = Some(normal);
        }
        last
    }

    /// The deepest overlap of a circle with a solid cell or blocker; the first found wins a tie.
    fn deepest(&self, pos: Vec2, radius: f32) -> Option<(Vec2, f32)> {
        let mut best: Option<(Vec2, f32)> = None;
        let mut take = |contact: Option<(Vec2, f32)>| {
            if let Some(contact) = contact
                && best.is_none_or(|b| contact.1 > b.1)
            {
                best = Some(contact);
            }
        };
        let (lo, hi) = self.cell_span(pos, radius);
        for row in lo.1..=hi.1 {
            for col in lo.0..=hi.0 {
                if self.class((col, row)).solid {
                    take(self.cell_shape((col, row)).push(pos, radius));
                }
            }
        }
        for shape in self.shapes() {
            take(shape.push(pos, radius));
        }
        best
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
        self.shapes().any(|shape| shape.push(pos, radius).is_some())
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
        let id = world.insert_blocker(Shape::of(nan));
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
}
