//! Exploration masks (TILE-08): what a player has seen, for fog of war and "seen" maps.
//!
//! An [`ExploreMask`] is a chunked grid of 0..=255 values in world metres (x right, y down, as
//! [`CollisionWorld`]). Reveals only raise values, so explored ground never darkens again. It is
//! data only: how a value is drawn (a dither, a darkening) is the game's or the canvas's job.
//! [`ExploreMask::changed_since`] lists the chunks written after a [`ExploreMark`], so a
//! renderer uploads only those, and [`ExploreSnapshot`] carries the mask through a save.

use std::collections::BTreeMap;

use euc_math::{Noise, Vec2};
use serde::{Deserialize, Serialize};

use crate::{CollisionWorld, TilemapError};

/// The most cells a mask chunk may hold on a side.
pub const MAX_EXPLORE_CHUNK: u32 = 1024;

/// The largest reveal radius, in cells. A reveal visits about `(2 × radius / cell_size)²` cells,
/// so this bounds one call to about four million; a larger radius (a vision-radius typo such as
/// `1e7`) changes nothing instead of hanging or exhausting memory.
pub const MAX_REVEAL_RADIUS_CELLS: f32 = 1024.0;

#[derive(Clone, Debug, PartialEq)]
struct MaskChunk {
    /// Row by row, `chunk × chunk` values: what shows.
    values: Vec<u8>,
    /// With draw-in on, the values reveals have asked for, which `values` rise toward; empty
    /// with it off.
    target: Vec<u8>,
    /// With draw-in on, true while some value is below its target.
    settling: bool,
    /// The mask's counter when this chunk last changed.
    changed: u64,
}

/// A noise term on a reveal's edge (TILE-11), so the rim of what is seen wobbles instead of
/// being a clean circle: each cell's distance from the reveal's centre is moved by up to
/// `amplitude` metres, by value noise over world space at `scale` metres a feature, seeded with
/// `seed`. The field is fixed in the world, so a rim does not crawl while its centre stands
/// still.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeNoise {
    pub amplitude: f32,
    pub scale: f32,
    pub seed: u64,
}

/// A point in a mask's history: chunks changed after it are [`ExploreMask::changed_since`] it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExploreMark(u64);

impl ExploreMark {
    /// Before any change: [`ExploreMask::changed_since`] it lists every chunk.
    pub const START: ExploreMark = ExploreMark(0);
}

/// Seen values over the world, in square chunks of `chunk` cells made as reveals reach them.
/// Cells in no chunk read 0.
#[derive(Clone, Debug, PartialEq)]
pub struct ExploreMask {
    cell_size: f32,
    chunk: u32,
    chunks: BTreeMap<(i32, i32), MaskChunk>,
    /// Bumped by every mark, so changes after a mark carry a larger number than it.
    counter: u64,
    /// Values a second shown values rise toward their targets at; `None` shows reveals at once.
    draw_in: Option<f32>,
    /// The fraction of a value step [`ExploreMask::advance`] has not spent yet.
    carry: f32,
    edge: Option<(EdgeNoise, Noise)>,
}

/// A mask as a save holds it: the layout and each chunk's values, in key order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExploreSnapshot {
    pub cell_size: f32,
    pub chunk: u32,
    pub chunks: Vec<((i32, i32), Vec<u8>)>,
}

impl ExploreMask {
    /// An empty mask of `cell_size`-metre cells in chunks of `chunk` by `chunk` cells.
    pub fn new(cell_size: f32, chunk: u32) -> Result<Self, TilemapError> {
        if !(cell_size.is_finite() && cell_size > 0.0) {
            return Err(TilemapError::Explore(format!(
                "cell size {cell_size} must be finite and positive"
            )));
        }
        if chunk == 0 || chunk > MAX_EXPLORE_CHUNK {
            return Err(TilemapError::Explore(format!(
                "chunks of {chunk} cells: a side holds 1 to {MAX_EXPLORE_CHUNK}"
            )));
        }
        Ok(Self {
            cell_size,
            chunk,
            chunks: BTreeMap::new(),
            counter: 1,
            draw_in: None,
            carry: 0.0,
            edge: None,
        })
    }

    /// Turns draw-in on (TILE-11) with shown values rising toward what reveals asked for at
    /// `rate` values a second (255 fills a cell from unseen in one second), through
    /// [`ExploreMask::advance`]; or off with `None`, which shows every target at once. A rate
    /// that is not finite and positive turns it off. Reveals then raise targets, and
    /// [`ExploreMask::value`] and [`ExploreMask::changed_since`] follow the shown values.
    pub fn set_draw_in(&mut self, rate: Option<f32>) {
        let rate = rate.filter(|r| r.is_finite() && *r > 0.0);
        match (self.draw_in.is_some(), rate.is_some()) {
            (false, true) => {
                for c in self.chunks.values_mut() {
                    c.target = c.values.clone();
                    c.settling = false;
                }
            }
            (true, false) => {
                let counter = self.counter;
                for c in self.chunks.values_mut() {
                    if c.settling {
                        c.values.copy_from_slice(&c.target);
                        c.changed = counter;
                    }
                    c.target = Vec::new();
                    c.settling = false;
                }
            }
            _ => {}
        }
        self.draw_in = rate;
        self.carry = 0.0;
    }

    /// The draw-in rate, values a second, when draw-in is on.
    pub fn draw_in(&self) -> Option<f32> {
        self.draw_in
    }

    /// Sets or clears the noise on reveal edges (TILE-11). It moves where the falloff runs, so
    /// it matters only to reveals with a falloff or a radius near a cell edge; an amplitude or
    /// scale that is not finite and positive clears it.
    pub fn set_edge_noise(&mut self, edge: Option<EdgeNoise>) {
        self.edge = edge
            .filter(|e| {
                e.amplitude.is_finite() && e.amplitude > 0.0 && e.scale.is_finite() && e.scale > 0.0
            })
            .map(|e| (e, Noise::new(e.seed)));
    }

    /// Moves shown values toward their targets by `rate × dt` values (fractions carry over to
    /// the next call, so the fill speed does not depend on the tick length), marking each chunk
    /// that changed. Returns whether any value changed. Does nothing with draw-in off or a `dt`
    /// that is not positive and finite. It visits only chunks still settling.
    pub fn advance(&mut self, dt: f32) -> bool {
        let Some(rate) = self.draw_in else {
            return false;
        };
        if !(dt.is_finite() && dt > 0.0) {
            return false;
        }
        let budget = self.carry + rate * dt;
        let whole = budget.floor();
        self.carry = budget - whole;
        if whole < 1.0 {
            return false;
        }
        let step = whole.min(255.0) as u8;
        let counter = self.counter;
        let mut any = false;
        for c in self.chunks.values_mut().filter(|c| c.settling) {
            let mut settling = false;
            for (v, &t) in c.values.iter_mut().zip(&c.target) {
                if *v < t {
                    *v = v.saturating_add(step).min(t);
                    settling |= *v < t;
                    any = true;
                }
            }
            c.settling = settling;
            c.changed = counter;
        }
        any
    }

    /// What reveals have asked a cell to show: with draw-in on, the value [`ExploreMask::value`]
    /// is rising toward; with it off, the value itself.
    pub fn target(&self, cell: (i32, i32)) -> u8 {
        let (key, index) = self.locate(cell);
        self.chunks.get(&key).map_or(0, |c| {
            if self.draw_in.is_some() {
                c.target[index]
            } else {
                c.values[index]
            }
        })
    }

    pub fn cell_size(&self) -> f32 {
        self.cell_size
    }

    /// Cells on a chunk's side.
    pub fn chunk_size(&self) -> u32 {
        self.chunk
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

    /// The chunk that holds `cell`, and the cell's index in its values.
    fn locate(&self, cell: (i32, i32)) -> ((i32, i32), usize) {
        let c = self.chunk as i32;
        let key = (cell.0.div_euclid(c), cell.1.div_euclid(c));
        let index = (cell.1.rem_euclid(c) * c + cell.0.rem_euclid(c)) as usize;
        (key, index)
    }

    /// A cell's value, 0 where nothing has been revealed.
    pub fn value(&self, cell: (i32, i32)) -> u8 {
        let (key, index) = self.locate(cell);
        self.chunks.get(&key).map_or(0, |c| c.values[index])
    }

    /// The value of the cell holding `pos`.
    pub fn value_at(&self, pos: Vec2) -> u8 {
        self.value(self.cell_at(pos))
    }

    /// Raises a cell to `value`; true when that changed it.
    fn raise(&mut self, cell: (i32, i32), value: u8) -> bool {
        if value == 0 {
            return false;
        }
        let (key, index) = self.locate(cell);
        let side = self.chunk as usize;
        let counter = self.counter;
        let draw_in = self.draw_in.is_some();
        let chunk = self.chunks.entry(key).or_insert_with(|| MaskChunk {
            values: vec![0; side * side],
            target: if draw_in {
                vec![0; side * side]
            } else {
                Vec::new()
            },
            settling: false,
            changed: counter,
        });
        if draw_in {
            if chunk.target[index] >= value {
                return false;
            }
            chunk.target[index] = value;
            chunk.settling = true;
            return true;
        }
        if chunk.values[index] >= value {
            return false;
        }
        chunk.values[index] = value;
        chunk.changed = counter;
        true
    }

    /// Reveals every cell whose centre lies within `radius` of `center`: 255 within
    /// `radius - falloff`, then falling linearly to 0 at `radius` (`falloff` is clamped to
    /// `[0, radius]`; 0 is a hard edge). Values only rise. Returns whether any cell changed.
    ///
    /// A call visits about `(2 × radius / cell_size)²` cells. A radius over
    /// [`MAX_REVEAL_RADIUS_CELLS`] cells, or one that is not finite and positive, changes nothing.
    pub fn reveal_circle(&mut self, center: Vec2, radius: f32, falloff: f32) -> bool {
        self.reveal(center, radius, falloff, |_| true)
    }

    /// [`ExploreMask::reveal_circle`], limited to the cells `world` lets `center` see: a cell
    /// counts when the line from `center` to the point of the cell nearest it is clear, so the
    /// face of a wall is seen and what is behind it is not. It costs a raycast per cell the
    /// circle covers, and takes the same radius cap.
    pub fn reveal_visible(
        &mut self,
        center: Vec2,
        radius: f32,
        falloff: f32,
        world: &CollisionWorld,
    ) -> bool {
        let size = self.cell_size;
        // The near point is pulled this far inside its cell, so the ray ends in the cell and a
        // wall's own face does not hide it.
        let inset = size * 0.01;
        self.reveal(center, radius, falloff, |cell| {
            let min = Vec2::new(cell.0 as f32 * size, cell.1 as f32 * size);
            let near = Vec2::new(
                center.x.clamp(min.x + inset, min.x + size - inset),
                center.y.clamp(min.y + inset, min.y + size - inset),
            );
            let delta = near - center;
            let len = delta.length();
            // The cell holding `center` gives a zero-length ray, which hits nothing: it is seen.
            match world.raycast(center, delta, len) {
                None => true,
                // The ray may meet the cell's own wall face just before `near`.
                Some(hit) => hit.distance >= len - 2.0 * inset,
            }
        })
    }

    fn reveal(
        &mut self,
        center: Vec2,
        radius: f32,
        falloff: f32,
        mut seen: impl FnMut((i32, i32)) -> bool,
    ) -> bool {
        if !(radius.is_finite() && radius > 0.0) || !center.x.is_finite() || !center.y.is_finite() {
            return false;
        }
        if radius / self.cell_size > MAX_REVEAL_RADIUS_CELLS {
            return false;
        }
        let falloff = if falloff.is_finite() {
            falloff.clamp(0.0, radius)
        } else {
            0.0
        };
        let full = radius - falloff;
        let edge = self.edge;
        let wobble = edge.map_or(0.0, |(e, _)| e.amplitude);
        let lo = self.cell_at(center - Vec2::splat(radius + wobble));
        let hi = self.cell_at(center + Vec2::splat(radius + wobble));
        let mut changed = false;
        for y in lo.1..=hi.1 {
            for x in lo.0..=hi.0 {
                let at = self.cell_center((x, y));
                let mut d = at.distance(center);
                if let Some((e, noise)) = &edge {
                    d = (d + e.amplitude * noise.value2(at * (1.0 / e.scale))).max(0.0);
                }
                if d > radius {
                    continue;
                }
                let value = if d <= full || falloff <= 0.0 {
                    255
                } else {
                    (255.0 * (radius - d) / falloff).round() as u8
                };
                if value > self.target((x, y)) && seen((x, y)) {
                    changed |= self.raise((x, y), value);
                }
            }
        }
        changed
    }

    /// A mark to pass to [`ExploreMask::changed_since`] later; changes from now on are after
    /// it.
    pub fn mark(&mut self) -> ExploreMark {
        let mark = ExploreMark(self.counter);
        self.counter += 1;
        mark
    }

    /// The keys of the chunks that changed after `mark`, in key order.
    pub fn changed_since(&self, mark: ExploreMark) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks
            .iter()
            .filter(move |(_, c)| c.changed > mark.0)
            .map(|(&key, _)| key)
    }

    /// Every chunk's key, in key order.
    pub fn chunks(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    /// A chunk's values, row by row, `chunk_size()` to a row; `None` for a chunk not made yet.
    /// The chunk at key `(kx, ky)` starts at cell `(kx × chunk, ky × chunk)`.
    pub fn chunk_values(&self, key: (i32, i32)) -> Option<&[u8]> {
        self.chunks.get(&key).map(|c| c.values.as_slice())
    }

    /// A chunk's values as they will settle: its targets with draw-in on.
    fn settled<'c>(&self, c: &'c MaskChunk) -> &'c [u8] {
        if self.draw_in.is_some() {
            &c.target
        } else {
            &c.values
        }
    }

    /// Takes a chunk out of the mask (TILE-12), for a game that keeps only the chunks near the
    /// camera and saves the rest: its values as they will settle (a draw-in still running
    /// finishes), or `None` for a chunk not made. [`ExploreMask::insert_chunk`] puts it back.
    pub fn take_chunk(&mut self, key: (i32, i32)) -> Option<Vec<u8>> {
        let c = self.chunks.remove(&key)?;
        Some(if self.draw_in.is_some() {
            c.target
        } else {
            c.values
        })
    }

    /// Puts a chunk's values back (from [`ExploreMask::take_chunk`] or a save), raising the
    /// chunk's cells to them where they are higher, so reveals made meanwhile are kept. The
    /// values show at once, even with draw-in on, and the chunk counts as changed. Fails for a
    /// slice that is not `chunk_size()²` long.
    pub fn insert_chunk(&mut self, key: (i32, i32), values: &[u8]) -> Result<(), TilemapError> {
        let side = self.chunk as usize;
        if values.len() != side * side {
            return Err(TilemapError::Explore(format!(
                "chunk {key:?} has {} values, a {side}x{side} chunk holds {}",
                values.len(),
                side * side
            )));
        }
        let draw_in = self.draw_in.is_some();
        let counter = self.counter;
        let c = self.chunks.entry(key).or_insert_with(|| MaskChunk {
            values: vec![0; side * side],
            target: if draw_in {
                vec![0; side * side]
            } else {
                Vec::new()
            },
            settling: false,
            changed: counter,
        });
        for (i, &v) in values.iter().enumerate() {
            c.values[i] = c.values[i].max(v);
            if draw_in {
                c.target[i] = c.target[i].max(v);
            }
        }
        if draw_in {
            c.settling = c.values.iter().zip(&c.target).any(|(v, t)| v < t);
        }
        c.changed = counter;
        Ok(())
    }

    pub fn snapshot(&self) -> ExploreSnapshot {
        ExploreSnapshot {
            cell_size: self.cell_size,
            chunk: self.chunk,
            chunks: self
                .chunks
                .iter()
                .map(|(&key, c)| (key, self.settled(c).to_vec()))
                .collect(),
        }
    }

    /// A mask from a snapshot. Marks from before it mean nothing to it: list its chunks with
    /// [`ExploreMark::START`] to upload them all after a load.
    pub fn restore(snapshot: &ExploreSnapshot) -> Result<Self, TilemapError> {
        let mut mask = Self::new(snapshot.cell_size, snapshot.chunk)?;
        let side = snapshot.chunk as usize;
        for (key, values) in &snapshot.chunks {
            if values.len() != side * side {
                return Err(TilemapError::Explore(format!(
                    "chunk {key:?} has {} values, a {side}x{side} chunk holds {}",
                    values.len(),
                    side * side
                )));
            }
            let old = mask.chunks.insert(
                *key,
                MaskChunk {
                    values: values.clone(),
                    target: Vec::new(),
                    settling: false,
                    changed: mask.counter,
                },
            );
            if old.is_some() {
                return Err(TilemapError::Explore(format!(
                    "chunk {key:?} appears twice"
                )));
            }
        }
        Ok(mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellClass, CellClasses, CellGrid};

    const OPEN: u8 = 0;
    const WALL: u8 = 1;

    /// 1 m cells, a 20x20 open room with a wall down column 10, rows 0 to 19.
    fn walled() -> CollisionWorld {
        let mut classes = CellClasses::new();
        classes.set(OPEN, CellClass::OPEN);
        let mut grid = CellGrid::filled(20, 20, OPEN);
        for row in 0..20 {
            grid.set(10, row, WALL);
        }
        CollisionWorld::single(classes, 1.0, grid, WALL)
    }

    #[test]
    fn a_reveal_fills_its_circle_and_falls_off() {
        let mut mask = ExploreMask::new(1.0, 8).unwrap();
        assert!(mask.reveal_circle(Vec2::new(5.0, 5.0), 3.0, 1.0));
        assert_eq!(mask.value((4, 4)), 255, "centre");
        // Cell (7, 4): centre (7.5, 4.5), 2.55 m off, in the falloff from 2 to 3 m.
        let d = Vec2::new(7.5, 4.5).distance(Vec2::new(5.0, 5.0));
        assert_eq!(mask.value((7, 4)), (255.0 * (3.0 - d)).round() as u8);
        assert_eq!(mask.value((8, 4)), 0, "outside the radius");
        assert_eq!(mask.value_at(Vec2::new(4.2, 4.9)), 255);
        // Cells far off and in negative chunks read 0 until revealed.
        assert_eq!(mask.value((-50, -50)), 0);
        assert!(mask.reveal_circle(Vec2::new(-3.0, -3.0), 1.0, 0.0));
        assert_eq!(mask.value((-3, -3)), 255);
        assert_eq!(mask.chunks().collect::<Vec<_>>(), [(-1, -1), (0, 0)]);
        // Bad input changes nothing.
        assert!(!mask.reveal_circle(Vec2::new(f32::NAN, 0.0), 2.0, 0.0));
        assert!(!mask.reveal_circle(Vec2::ZERO, -1.0, 0.0));
        let chunks = mask.chunks().count();
        // A radius past the cap (a typo such as 1e7) is refused at once and makes no chunks.
        assert!(!mask.reveal_circle(Vec2::new(100.0, 100.0), 1e7, 0.0));
        assert!(!mask.reveal_circle(Vec2::new(100.0, 100.0), MAX_REVEAL_RADIUS_CELLS + 1.0, 0.0));
        assert_eq!(mask.chunks().count(), chunks);
        let mut half = ExploreMask::new(0.5, 64).unwrap();
        // The cap is in cells: 1024 cells of 0.5 m is 512 m.
        assert!(!half.reveal_circle(Vec2::ZERO, 513.0, 0.0));
        assert!(half.reveal_circle(Vec2::ZERO, 512.0, 0.0));
        assert_eq!(half.value((1000, 0)), 255);
        assert!(ExploreMask::new(0.0, 8).is_err());
        assert!(ExploreMask::new(1.0, 0).is_err());
    }

    #[test]
    fn values_never_fall() {
        let mut mask = ExploreMask::new(1.0, 8).unwrap();
        mask.reveal_circle(Vec2::new(5.0, 5.0), 4.0, 0.0);
        let before = mask.snapshot();
        // A smaller, softer reveal over the same ground lowers nothing and changes nothing.
        assert!(!mask.reveal_circle(Vec2::new(5.0, 5.0), 4.0, 4.0));
        assert!(!mask.reveal_circle(Vec2::new(6.0, 5.0), 2.0, 2.0));
        assert_eq!(mask.snapshot(), before);
        // A soft edge is raised by a later hard reveal.
        let mut soft = ExploreMask::new(1.0, 8).unwrap();
        soft.reveal_circle(Vec2::new(5.0, 5.0), 3.0, 3.0);
        let edge = soft.value((7, 4));
        assert!(edge > 0 && edge < 255, "{edge}");
        assert!(soft.reveal_circle(Vec2::new(5.0, 5.0), 3.0, 0.0));
        assert_eq!(soft.value((7, 4)), 255);
    }

    #[test]
    fn a_wall_stops_a_sight_limited_reveal() {
        let world = walled();
        let mut mask = ExploreMask::new(1.0, 8).unwrap();
        mask.reveal_visible(Vec2::new(7.5, 10.5), 6.0, 0.0, &world);
        assert_eq!(mask.value((8, 10)), 255, "open ground in front of the wall");
        assert_eq!(mask.value((10, 10)), 255, "the wall's own face is seen");
        assert_eq!(mask.value((10, 12)), 255, "and along it");
        assert_eq!(mask.value((11, 10)), 0, "behind the wall");
        assert_eq!(mask.value((12, 9)), 0);
        // Without sight the same reveal goes through.
        let mut blind = ExploreMask::new(1.0, 8).unwrap();
        blind.reveal_circle(Vec2::new(7.5, 10.5), 6.0, 0.0);
        assert_eq!(blind.value((11, 10)), 255);
    }

    #[test]
    fn changed_chunks_are_tracked_from_a_mark() {
        let mut mask = ExploreMask::new(1.0, 4).unwrap();
        mask.reveal_circle(Vec2::new(1.0, 1.0), 1.0, 0.0);
        let mark = mask.mark();
        assert_eq!(mask.changed_since(mark).count(), 0);
        assert_eq!(
            mask.changed_since(ExploreMark::START).collect::<Vec<_>>(),
            [(0, 0)]
        );
        // A reveal in chunk (2, 0) only.
        mask.reveal_circle(Vec2::new(9.5, 1.5), 0.6, 0.0);
        assert_eq!(mask.changed_since(mark).collect::<Vec<_>>(), [(2, 0)]);
        // Re-revealing what is already seen changes no chunk.
        let later = mask.mark();
        mask.reveal_circle(Vec2::new(1.0, 1.0), 1.0, 0.0);
        assert_eq!(mask.changed_since(later).count(), 0);
        assert_eq!(mask.changed_since(mark).collect::<Vec<_>>(), [(2, 0)]);
        let values = mask.chunk_values((2, 0)).unwrap();
        assert_eq!(values.len(), 16);
        // Cell (9, 1) is (1, 1) in chunk (2, 0).
        assert_eq!(values[4 + 1], 255);
        assert!(mask.chunk_values((5, 5)).is_none());
    }

    #[test]
    fn a_snapshot_round_trips() {
        let mut mask = ExploreMask::new(0.5, 8).unwrap();
        mask.reveal_circle(Vec2::new(1.0, 2.0), 3.0, 1.5);
        mask.reveal_circle(Vec2::new(-4.0, 9.0), 1.0, 0.5);
        let snapshot = mask.snapshot();
        let text = ron::to_string(&snapshot).unwrap();
        let back: ExploreSnapshot = ron::from_str(&text).unwrap();
        let restored = ExploreMask::restore(&back).unwrap();
        assert_eq!(restored.snapshot(), snapshot);
        for y in -10..30 {
            for x in -20..20 {
                assert_eq!(restored.value((x, y)), mask.value((x, y)), "({x}, {y})");
            }
        }
        assert_eq!(
            restored.changed_since(ExploreMark::START).count(),
            snapshot.chunks.len()
        );
        // A chunk of the wrong size, or twice, is refused.
        let mut bad = snapshot.clone();
        bad.chunks[0].1.pop();
        assert!(ExploreMask::restore(&bad).is_err());
        let mut twice = snapshot.clone();
        twice.chunks.push(twice.chunks[0].clone());
        assert!(ExploreMask::restore(&twice).is_err());
    }
}
