//! The wetness clipmap: the sheltered surface around the camera on three toroidal levels, a
//! client render cache (WTHR-09).
//!
//! Every texel is [`SurfaceWetness::sample_sheltered`] at its centre, packed into four bytes,
//! so the clipmap holds no state of its own beyond a cache: it never integrates anything,
//! gameplay never reads it, and servers never make one. Environment rendering inserts it,
//! centres it on the camera and uploads it (ENV-09); the weather plugin refreshes it a slice of
//! rows a tick.

use euc_ecs::Resource;
use euc_math::{DVec3, WorldPos};

use crate::shelter::{ShelterMap, ShelterRow};
use crate::wetness::{SurfaceSample, SurfaceWetness};

/// Levels of the clipmap.
pub const CLIPMAP_LEVELS: usize = 3;
/// Texels along each level's edge.
pub const CLIPMAP_SIDE: u32 = 256;
/// Each level's texel edge, in metres: 256 m, 1 km and 4 km across.
pub const CLIPMAP_TEXEL_M: [f64; 3] = [1.0, 4.0, 16.0];

const SIDE: usize = CLIPMAP_SIDE as usize;
const SIDE_I: i64 = CLIPMAP_SIDE as i64;
/// A level recentres when the centre has moved more than this many of its texels (1/8 of it).
const RECENTRE_TEXELS: i64 = SIDE_I / 8;
/// Rows of every level together: a full refresh.
const ALL_ROWS: u32 = CLIPMAP_SIDE * CLIPMAP_LEVELS as u32;

/// One level as the renderer reads it. `texels` is `CLIPMAP_SIDE²` texels stored toroidally:
/// world texel `(x, z)` (its corner at `(x, z) × texel_m`) is at
/// `z.rem_euclid(256) × 256 + x.rem_euclid(256)`, for `min_texel ≤ (x, z) < min_texel + 256`.
/// A texel is `[wetness, puddle, snow, mud]` in `0..=255`: the puddle is already scaled by the
/// shelter's capacity, and snow is a share of the model's `snow_cap_m`.
#[derive(Clone, Copy, Debug)]
pub struct ClipLevel<'a> {
    pub texel_m: f64,
    /// The world texel at the level's corner with the least x and z.
    pub min_texel: [i64; 2],
    pub texels: &'a [[u8; 4]],
    /// Goes up each refresh that writes any of the level's texels.
    pub revision: u64,
}

#[derive(Clone, Debug)]
struct Level {
    min: [i64; 2],
    texels: Vec<[u8; 4]>,
    revision: u64,
    /// Rows and columns (by toroidal index) that came into the level on a move: filled first,
    /// whatever the row budget.
    exposed_rows: [bool; SIDE],
    exposed_cols: [bool; SIDE],
    /// Rows a shelter change touched: filled before the round-robin, inside the budget.
    dirty_rows: [bool; SIDE],
}

impl Level {
    fn new(centre: [i64; 2]) -> Self {
        Self {
            min: [centre[0] - SIDE_I / 2, centre[1] - SIDE_I / 2],
            texels: vec![[0; 4]; SIDE * SIDE],
            revision: 0,
            exposed_rows: [true; SIDE],
            exposed_cols: [false; SIDE],
            dirty_rows: [false; SIDE],
        }
    }

    /// The world row held at toroidal row `row`.
    fn world_row(&self, row: usize) -> i64 {
        self.min[1] + (row as i64 - self.min[1]).rem_euclid(SIDE_I)
    }

    /// The world column held at toroidal column `col`.
    fn world_col(&self, col: usize) -> i64 {
        self.min[0] + (col as i64 - self.min[0]).rem_euclid(SIDE_I)
    }
}

/// The sheltered surface on three levels of 256² texels at 1, 4 and 16 m, about 786 KB,
/// anchored in world texels (an origin shift does not move it). A resource that a client
/// renderer inserts; servers never make one.
///
/// [`Self::set_centre`] moves a level by whole texels once the centre has moved more than
/// 1/8 of it, and [`Self::refresh`] fills what came in, then a budget of rows round-robin.
#[derive(Clone, Debug)]
pub struct WetnessClipmap {
    levels: [Level; CLIPMAP_LEVELS],
    /// The next row of the round-robin, over every level's rows in turn.
    cursor: u32,
    /// The shelter map's revision at the last refresh, if there was a map.
    shelter_seen: Option<u64>,
}

impl Resource for WetnessClipmap {}

impl Default for WetnessClipmap {
    fn default() -> Self {
        Self::new()
    }
}

impl WetnessClipmap {
    /// A clipmap centred on the world origin with every texel still to fill.
    pub fn new() -> Self {
        Self {
            levels: std::array::from_fn(|_| Level::new([0, 0])),
            cursor: 0,
            shelter_seen: None,
        }
    }

    /// Centres the levels on `pos`. A level moves only once `pos` is more than 1/8 of it from
    /// its centre, and then by whole texels: the rows and columns that come in are marked for
    /// the next [`Self::refresh`]; a move of a whole level or more marks all of it. A position
    /// that is not finite is ignored.
    pub fn set_centre(&mut self, pos: WorldPos) {
        let (x, z) = (pos.0.x, pos.0.z);
        if !(x.is_finite() && z.is_finite()) {
            return;
        }
        for (level, texel_m) in self.levels.iter_mut().zip(CLIPMAP_TEXEL_M) {
            // `as` saturates far outside any world.
            let centre = [(x / texel_m).floor() as i64, (z / texel_m).floor() as i64];
            let held = [level.min[0] + SIDE_I / 2, level.min[1] + SIDE_I / 2];
            if (centre[0] - held[0]).abs() <= RECENTRE_TEXELS
                && (centre[1] - held[1]).abs() <= RECENTRE_TEXELS
            {
                continue;
            }
            let min = [centre[0] - SIDE_I / 2, centre[1] - SIDE_I / 2];
            let (dx, dz) = (min[0] - level.min[0], min[1] - level.min[1]);
            if dx.abs() >= SIDE_I || dz.abs() >= SIDE_I {
                level.exposed_rows = [true; SIDE];
            } else {
                // The new columns are those of the new range not in the old one.
                let cols = if dx > 0 {
                    level.min[0] + SIDE_I..min[0] + SIDE_I
                } else {
                    min[0]..level.min[0]
                };
                for col in cols {
                    level.exposed_cols[col.rem_euclid(SIDE_I) as usize] = true;
                }
                let rows = if dz > 0 {
                    level.min[1] + SIDE_I..min[1] + SIDE_I
                } else {
                    min[1]..level.min[1]
                };
                for row in rows {
                    level.exposed_rows[row.rem_euclid(SIDE_I) as usize] = true;
                }
            }
            level.min = min;
        }
    }

    /// Refreshes texels from `wetness` under `shelter`: first, whatever the budget, the rows
    /// and columns a move brought in; then up to `max_rows` rows, those a shelter change
    /// touched first and the rest round-robin over the three levels. The plugin passes
    /// `768 × env.wetness_hz × nominal_tick_dt` rows, rounded up, so every texel refreshes at
    /// the wetness rate. Levels 1 and 2 read the shelter's 4 m and 16 m means. Returns the
    /// rows written, a column counted as a row.
    pub fn refresh(
        &mut self,
        wetness: &SurfaceWetness,
        shelter: Option<&ShelterMap>,
        max_rows: u32,
    ) -> u32 {
        self.mark_shelter_changes(shelter);
        let snow_cap_m = wetness.model().snow_cap_m;
        let mut written = 0u32;
        let mut touched = [false; CLIPMAP_LEVELS];
        for (index, level) in self.levels.iter_mut().enumerate() {
            let mut rows = 0;
            for row in 0..SIDE {
                if std::mem::take(&mut level.exposed_rows[row]) {
                    fill_row(level, index, row, wetness, shelter, snow_cap_m);
                    level.dirty_rows[row] = false;
                    written += 1;
                    rows += 1;
                    touched[index] = true;
                }
            }
            if rows == SIDE {
                // Every row is new: the columns are filled already.
                level.exposed_cols = [false; SIDE];
            }
            for col in 0..SIDE {
                if std::mem::take(&mut level.exposed_cols[col]) {
                    fill_col(level, index, col, wetness, shelter, snow_cap_m);
                    written += 1;
                    touched[index] = true;
                }
            }
        }
        let mut budget = max_rows;
        // Rows a shelter change touched, level by level.
        'dirty: for (index, level) in self.levels.iter_mut().enumerate() {
            for row in 0..SIDE {
                if budget == 0 {
                    break 'dirty;
                }
                if std::mem::take(&mut level.dirty_rows[row]) {
                    fill_row(level, index, row, wetness, shelter, snow_cap_m);
                    budget -= 1;
                    written += 1;
                    touched[index] = true;
                }
            }
        }
        for _ in 0..budget.min(ALL_ROWS) {
            let index = (self.cursor / CLIPMAP_SIDE) as usize;
            let row = (self.cursor % CLIPMAP_SIDE) as usize;
            self.cursor = (self.cursor + 1) % ALL_ROWS;
            let level = &mut self.levels[index];
            fill_row(level, index, row, wetness, shelter, snow_cap_m);
            level.dirty_rows[row] = false;
            written += 1;
            touched[index] = true;
        }
        for (level, touched) in self.levels.iter_mut().zip(touched) {
            if touched {
                level.revision += 1;
            }
        }
        written
    }

    /// Marks the rows over cells whose shelter changed since the last refresh; everything
    /// when the map came, went or changed more than it remembers.
    fn mark_shelter_changes(&mut self, shelter: Option<&ShelterMap>) {
        let now = shelter.map(ShelterMap::revision);
        if now == self.shelter_seen {
            return;
        }
        let seen = self.shelter_seen;
        self.shelter_seen = now;
        let changes = match (seen, shelter) {
            (Some(seen), Some(map)) => map.changes_since(seen),
            _ => None,
        };
        let Some(changes) = changes else {
            for level in &mut self.levels {
                level.dirty_rows = [true; SIDE];
            }
            return;
        };
        let Some(map) = shelter else {
            return;
        };
        for cell in changes {
            let bounds = cell.bounds(map.grid());
            for (level, texel_m) in self.levels.iter_mut().zip(CLIPMAP_TEXEL_M) {
                let from = ((bounds.min.0.z / texel_m).floor() as i64).max(level.min[1]);
                let to = ((bounds.max.0.z / texel_m).ceil() as i64).min(level.min[1] + SIDE_I);
                for row in from..to {
                    level.dirty_rows[row.rem_euclid(SIDE_I) as usize] = true;
                }
            }
        }
    }

    /// Level `index` (0 the finest), or `None` past [`CLIPMAP_LEVELS`].
    pub fn level(&self, index: usize) -> Option<ClipLevel<'_>> {
        let level = self.levels.get(index)?;
        Some(ClipLevel {
            texel_m: CLIPMAP_TEXEL_M[index],
            min_texel: level.min,
            texels: &level.texels,
            revision: level.revision,
        })
    }
}

/// A sample as four bytes.
fn pack(sample: &SurfaceSample, snow_cap_m: f32) -> [u8; 4] {
    pack_fields(
        [sample.wetness, sample.puddle, sample.snow_m, sample.mud],
        snow_cap_m,
    )
}

/// `[wetness, puddle, snow_m, mud]` as four bytes, rounded to the nearest.
#[inline]
fn pack_fields([wetness, puddle, snow_m, mud]: [f32; 4], snow_cap_m: f32) -> [u8; 4] {
    // The value is not negative, so the cast truncates as floor; NaN becomes 0.
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let snow = if snow_cap_m > 0.0 {
        snow_m / snow_cap_m
    } else {
        0.0
    };
    [byte(wetness), byte(puddle), byte(snow), byte(mud)]
}

fn fill_row(
    level: &mut Level,
    index: usize,
    row: usize,
    wetness: &SurfaceWetness,
    shelter: Option<&ShelterMap>,
    snow_cap_m: f32,
) {
    let texel_m = CLIPMAP_TEXEL_M[index];
    let z = level.world_row(row);
    let z_m = (z as f64 + 0.5) * texel_m;
    let mut lookup = shelter.map(|map| ShelterRow::new(map, index, z_m));
    let mut sampler = wetness.row_sampler(z_m);
    for x in level.min[0]..level.min[0] + SIDE_I {
        let x_m = (x as f64 + 0.5) * texel_m;
        let bytes = lookup.as_mut().and_then(|r| r.bytes_at(x_m));
        let at = row * SIDE + x.rem_euclid(SIDE_I) as usize;
        level.texels[at] = pack_fields(sampler.sample(x_m, bytes), snow_cap_m);
    }
}

fn fill_col(
    level: &mut Level,
    index: usize,
    col: usize,
    wetness: &SurfaceWetness,
    shelter: Option<&ShelterMap>,
    snow_cap_m: f32,
) {
    let texel_m = CLIPMAP_TEXEL_M[index];
    let x = level.world_col(col);
    let x_m = (x as f64 + 0.5) * texel_m;
    let mut cursor = shelter.map(ShelterMap::cursor);
    for z in level.min[1]..level.min[1] + SIDE_I {
        let z_m = (z as f64 + 0.5) * texel_m;
        let pos = WorldPos(DVec3::new(x_m, 0.0, z_m));
        let bytes = cursor.as_mut().and_then(|c| c.bytes_at(pos, index));
        let sample = match bytes {
            None => wetness.sample_coarse(pos),
            Some(bytes) => wetness.sample_with(pos, bytes),
        };
        let at = z.rem_euclid(SIDE_I) as usize * SIDE + col;
        level.texels[at] = pack(&sample, snow_cap_m);
    }
}
