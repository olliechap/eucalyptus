//! The global distance-field clipmap of SDF GI (LGT-39): four levels of voxels around the camera,
//! each twice as coarse as the one inside it, holding a lower bound of the distance to the
//! nearest surface of every registered mesh instance's field (LGT-08). Rays sphere-trace it to
//! skip empty space; near a surface they read the exact mesh fields of the instances its cell
//! lists, so a hit names its instance and the surface cache's cards light it as before.
//!
//! The clipmap is composed on the CPU, deterministically (a minimum over instances, quantised
//! down), and kept up to date incrementally: a level's window moves by whole cells of 8³ voxels
//! and only the cells that came into it are composed, and an instance that moves, appears or
//! leaves dirties only the cells its bounds reach. Cells are stored toroidally by their absolute
//! world cell, so neither a camera move nor an origin shift touches the cells that stay.
//!
//! [`SdfClipmap`] is shared by the surface cache's update and the radiance cache's; the GPU reads
//! the same bytes ([`SdfClipmap::voxels`], [`SdfClipmap::lists`]), so the twin and the GPU
//! trace the same field.

use std::collections::BTreeSet;

use euc_math::WorldPos;

use crate::mesh_sdf::MeshSdf;

/// Levels of the clipmap, finest first.
pub const CLIPMAP_LEVELS: usize = 4;
/// Voxels a side of a cell: the unit a window moves by, a dirty region and a list cover.
pub const CLIPMAP_CELL: u32 = 8;
/// Voxels a cell holds.
pub const CLIPMAP_CELL_VOXELS: usize = 512;
/// Quantisation of a stored distance: steps a voxel.
pub const CLIPMAP_STEPS_PER_VOXEL: f32 = 32.0;
/// Farthest distance a voxel stores, voxels (255 steps): space farther from every surface reads
/// this, a safe step.
pub const CLIPMAP_FAR_VOXELS: f32 = 255.0 / CLIPMAP_STEPS_PER_VOXEL;
/// A ray reads the exact mesh fields of its cell's instances where the stored bound is under this
/// many voxels.
pub const CLIPMAP_REFINE_VOXELS: f32 = 1.0;
/// A cell lists every instance whose bounds come within this many voxels of it, so a ray in the
/// cell may step this far past every unlisted one.
pub const CLIPMAP_LIST_MARGIN_VOXELS: f32 = 2.0;
/// Most instances one cell lists; more are dropped (counted in [`ClipmapStats::overflow`]).
pub const CLIPMAP_MAX_CELL_INSTANCES: usize = 255;
/// Most steps a ray takes through the clipmap.
pub const CLIPMAP_TRACE_STEPS: u32 = 256;
/// Half a voxel's diagonal plus a 64th of a voxel of slack: a stored bound at a voxel's centre,
/// less this, holds everywhere in the voxel.
const HALF_DIAGONAL: f32 = 0.866_025_4 + 1.0 / 64.0;
/// Largest resolution: 128³ voxels a level, 8 MiB for all four.
pub const CLIPMAP_MAX_RESOLUTION: u32 = 128;

/// An axis-aligned box in world space.
pub type WorldBounds = ([f64; 3], [f64; 3]);

/// What the clipmap reads from settings (`r.gi.sdf_clipmap_*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipmapSettings {
    /// Voxels a side of each level, a multiple of [`CLIPMAP_CELL`] from 32 to
    /// [`CLIPMAP_MAX_RESOLUTION`] (`r.gi.sdf_clipmap_resolution`).
    pub resolution: u32,
    /// The finest level's voxel, metres (`r.gi.sdf_clipmap_voxel_m`); each level doubles it.
    pub voxel_m: f32,
    /// Cells composed a frame, at least one (`r.gi.sdf_clipmap_update_cells`). A cell waiting
    /// for its turn reads a bound of 0, so rays there read the exact fields it lists: slower,
    /// never wrong.
    pub update_cells: u32,
}

impl ClipmapSettings {
    /// The settings as used: the resolution a multiple of a cell within range, the voxel a power
    /// of two metres from 1/16 to 4 (so a level's cells tile the 1 m origin grid exactly).
    pub fn clamped(self) -> Self {
        let r = (self.resolution / CLIPMAP_CELL * CLIPMAP_CELL).clamp(32, CLIPMAP_MAX_RESOLUTION);
        let v = if self.voxel_m.is_finite() && self.voxel_m > 0.0 {
            self.voxel_m.clamp(1.0 / 16.0, 4.0)
        } else {
            0.25
        };
        // Down to a power of two, so world cells are exact in f64 and in f32 differences.
        let v = 2f32.powi(v.log2().floor() as i32);
        Self {
            resolution: r,
            voxel_m: v,
            update_cells: self.update_cells.max(1),
        }
    }

    /// Cells a side of a level.
    pub fn cells(self) -> u32 {
        self.resolution / CLIPMAP_CELL
    }

    /// Level `l`'s voxel, metres.
    pub fn voxel(self, level: usize) -> f64 {
        f64::from(self.voxel_m) * f64::from(1u32 << level)
    }

    /// Bytes of the voxels of every level.
    pub fn voxel_bytes(self) -> u64 {
        CLIPMAP_LEVELS as u64 * u64::from(self.resolution).pow(3)
    }

    /// Most bytes the cell table and its lists can take (every cell full).
    pub fn max_list_bytes(self) -> u64 {
        let cells = CLIPMAP_LEVELS as u64 * u64::from(self.cells()).pow(3);
        cells * 4 + cells * CLIPMAP_MAX_CELL_INSTANCES as u64 * 4
    }
}

/// An instance as the clipmap composes it: where it is and its field.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipSource<'a> {
    pub position: WorldPos,
    /// Mesh-to-world rotation, by columns.
    pub columns: [[f32; 3]; 3],
    pub scale: f32,
    pub sdf: &'a MeshSdf,
}

impl ClipSource<'_> {
    /// The world box around the mesh, grown by a voxel of its field: every point the field puts
    /// within a quarter voxel of a surface (a hit) is inside it, and the field is at least the
    /// distance to it outside (the lattice's padding is left out, so lists stay short).
    pub fn bounds(&self) -> WorldBounds {
        let v = self.sdf.voxel;
        let lo = self.sdf.mesh_min.map(|x| x - v);
        let hi = self.sdf.mesh_max.map(|x| x + v);
        let mut min = [f64::MAX; 3];
        let mut max = [f64::MIN; 3];
        for corner in 0..8 {
            let p = [0, 1, 2].map(|k| if corner >> k & 1 == 1 { hi[k] } else { lo[k] });
            let c = &self.columns;
            for k in 0..3 {
                let w = f64::from((c[0][k] * p[0] + c[1][k] * p[1] + c[2][k] * p[2]) * self.scale);
                let a = [self.position.0.x, self.position.0.y, self.position.0.z][k] + w;
                min[k] = min[k].min(a);
                max[k] = max[k].max(a);
            }
        }
        (min, max)
    }
}

/// What the last update did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipmapStats {
    /// Cells composed by the last update.
    pub composed_cells: u32,
    /// Cells composed since the clipmap was made.
    pub composed_total: u64,
    /// Cells waiting to be composed, reading a bound of 0 meanwhile.
    pub pending_cells: u32,
    /// Entries in the cells' instance lists.
    pub listed: u32,
    /// Instances left out of full cells' lists.
    pub overflow: u32,
    /// Bytes the GPU holds: the voxels, the cell table and the lists.
    pub bytes: u64,
}

/// One level as a pass reads it, relative to a frame's origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipLevel {
    /// The window's lowest corner, camera-relative metres.
    pub min: [f32; 3],
    /// The level's voxel, metres.
    pub voxel: f32,
    /// The window's lowest world cell modulo the cells a side: where the toroidal storage starts.
    pub wrap: [u32; 3],
}

/// The global distance-field clipmap.
#[derive(Clone, Debug)]
pub struct SdfClipmap {
    settings: ClipmapSettings,
    /// Each level's lowest world cell, once placed.
    min_cell: [Option<[i64; 3]>; CLIPMAP_LEVELS],
    /// The voxels, cell-major: level, toroidal cell `x + C (y + C z)`, then the cell's voxels
    /// `x + 8 (y + 8 z)`; distance in 32nds of the level's voxel.
    data: Vec<u8>,
    /// The cell table (`offset | count << 24` into the lists, per level and window cell) then the
    /// lists, instance indices in the scene's packed order.
    lists: Vec<u32>,
    /// Bumped when the lists change.
    lists_generation: u64,
    lists_valid: bool,
    /// Per level and window cell, the instances whose bounds reach the cell within the far
    /// distance: who composes it.
    compose: Vec<Vec<u32>>,
    /// Bounds changed since the last update.
    pending: Vec<WorldBounds>,
    /// Cells waiting to be composed (their voxels read 0 meanwhile), by level and world cell.
    queue: BTreeSet<(usize, [i64; 3])>,
    /// Storage cells written since the GPU last took them, as global slots.
    dirty_slots: BTreeSet<u32>,
    stats: ClipmapStats,
}

impl SdfClipmap {
    pub fn new(settings: ClipmapSettings) -> Self {
        let settings = settings.clamped();
        let c = settings.cells() as usize;
        Self {
            settings,
            min_cell: [None; CLIPMAP_LEVELS],
            data: vec![255; settings.voxel_bytes() as usize],
            lists: vec![0; CLIPMAP_LEVELS * c * c * c],
            lists_generation: 0,
            lists_valid: false,
            compose: vec![Vec::new(); CLIPMAP_LEVELS * c * c * c],
            pending: Vec::new(),
            queue: BTreeSet::new(),
            dirty_slots: BTreeSet::new(),
            stats: ClipmapStats::default(),
        }
    }

    pub fn settings(&self) -> ClipmapSettings {
        self.settings
    }

    /// A new composition budget (the layout stays).
    pub fn set_update_cells(&mut self, cells: u32) {
        self.settings.update_cells = cells.max(1);
    }

    /// The voxels of every level, as the GPU holds them.
    pub fn voxels(&self) -> &[u8] {
        &self.data
    }

    /// The cell table then the lists.
    pub fn lists(&self) -> &[u32] {
        &self.lists
    }

    pub fn lists_generation(&self) -> u64 {
        self.lists_generation
    }

    pub fn stats(&self) -> ClipmapStats {
        self.stats
    }

    /// Storage cells written since the last call, as global slots (`level × C³ + cell`), each
    /// [`CLIPMAP_CELL_VOXELS`] bytes at `slot × 512` in [`Self::voxels`].
    pub fn take_dirty(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dirty_slots).into_iter().collect()
    }

    /// Marks every cell dirty for the GPU (a new buffer).
    pub fn mark_all_dirty(&mut self) {
        let n = CLIPMAP_LEVELS as u32 * self.settings.cells().pow(3);
        self.dirty_slots = (0..n).collect();
    }

    /// Notes a region whose surfaces changed: an instance's old or new bounds.
    pub fn invalidate(&mut self, bounds: WorldBounds) {
        self.pending.push(bounds);
    }

    /// Each level's window relative to `origin`.
    pub fn levels(&self, origin: WorldPos) -> [ClipLevel; CLIPMAP_LEVELS] {
        let c = i64::from(self.settings.cells());
        std::array::from_fn(|l| {
            let Some(mc) = self.min_cell[l] else {
                return ClipLevel::default();
            };
            let v = self.settings.voxel(l);
            let cell = v * f64::from(CLIPMAP_CELL);
            let o = [origin.0.x, origin.0.y, origin.0.z];
            ClipLevel {
                min: [0, 1, 2].map(|k| (mc[k] as f64 * cell - o[k]) as f32),
                voxel: v as f32,
                wrap: mc.map(|m| m.rem_euclid(c) as u32),
            }
        })
    }

    /// The window a level takes around `camera`: its lowest world cell.
    fn window(&self, level: usize, camera: WorldPos) -> [i64; 3] {
        let cell = self.settings.voxel(level) * f64::from(CLIPMAP_CELL);
        let half = i64::from(self.settings.cells() / 2);
        [camera.0.x, camera.0.y, camera.0.z].map(|x| (x / cell).floor() as i64 - half)
    }

    /// Moves the windows to `camera` and composes every cell that came into them or that a
    /// change since the last update reached. `sources` are the scene's instances in packed order.
    pub(crate) fn update(&mut self, camera: WorldPos, sources: &[ClipSource<'_>]) {
        let c = i64::from(self.settings.cells());
        let cu = c as usize;
        let per_level = cu * cu * cu;
        let mut dirty: BTreeSet<(usize, [i64; 3])> = BTreeSet::new();
        let mut moved = false;
        for l in 0..CLIPMAP_LEVELS {
            let new = self.window(l, camera);
            let old = self.min_cell[l];
            if old == Some(new) {
                continue;
            }
            moved = true;
            for z in 0..c {
                for y in 0..c {
                    for x in 0..c {
                        let g = [new[0] + x, new[1] + y, new[2] + z];
                        let kept =
                            old.is_some_and(|o| (0..3).all(|k| g[k] >= o[k] && g[k] < o[k] + c));
                        if !kept {
                            dirty.insert((l, g));
                        }
                    }
                }
            }
            self.min_cell[l] = Some(new);
        }
        let changes = std::mem::take(&mut self.pending);
        if moved || !changes.is_empty() || !self.lists_valid {
            self.rebuild_lists(sources);
        }
        for b in &changes {
            for l in 0..CLIPMAP_LEVELS {
                let v = self.settings.voxel(l);
                let reach = (f64::from(CLIPMAP_FAR_VOXELS) + f64::from(HALF_DIAGONAL)) * v;
                let cell = v * f64::from(CLIPMAP_CELL);
                let mc = self.min_cell[l].expect("placed above");
                let lo = [0, 1, 2].map(|k| ((b.0[k] - reach) / cell).floor() as i64);
                let hi = [0, 1, 2].map(|k| ((b.1[k] + reach) / cell).floor() as i64);
                for z in lo[2].max(mc[2])..=hi[2].min(mc[2] + c - 1) {
                    for y in lo[1].max(mc[1])..=hi[1].min(mc[1] + c - 1) {
                        for x in lo[0].max(mc[0])..=hi[0].min(mc[0] + c - 1) {
                            dirty.insert((l, [x, y, z]));
                        }
                    }
                }
            }
        }
        let slot_of = |l: usize, g: [i64; 3]| {
            let s = g.map(|v| v.rem_euclid(c) as usize);
            l * per_level + s[0] + cu * (s[1] + cu * s[2])
        };
        // Dirty cells with no instance in reach are far everywhere, at once; the others read 0
        // (always safe) and wait their turn.
        for (l, g) in dirty {
            let slot = slot_of(l, g);
            let mc = self.min_cell[l].expect("placed above");
            let local = [0, 1, 2].map(|k| (g[k] - mc[k]) as usize);
            let window_cell = l * per_level + local[0] + cu * (local[1] + cu * local[2]);
            let empty = self.compose[window_cell].is_empty();
            self.data[slot * CLIPMAP_CELL_VOXELS..(slot + 1) * CLIPMAP_CELL_VOXELS]
                .fill(if empty { 255 } else { 0 });
            self.dirty_slots.insert(slot as u32);
            if empty {
                self.queue.remove(&(l, g));
            } else {
                self.queue.insert((l, g));
            }
        }
        let windows = self.min_cell;
        let inside = |l: usize, g: &[i64; 3]| {
            windows[l].is_some_and(|m| (0..3).all(|k| g[k] >= m[k] && g[k] < m[k] + c))
        };
        self.queue.retain(|(l, g)| inside(*l, g));
        // This frame's turn: finest level first, then nearest the window's centre.
        let mut order: Vec<(usize, i64, [i64; 3])> = self
            .queue
            .iter()
            .map(|&(l, g)| {
                let m = windows[l].expect("in a window");
                let d2 = (0..3).map(|k| (2 * (g[k] - m[k]) + 1 - c).pow(2)).sum();
                (l, d2, g)
            })
            .collect();
        let budget = self.settings.update_cells as usize;
        if order.len() > budget {
            order.select_nth_unstable(budget);
            order.truncate(budget);
        }
        order.sort_unstable();
        let mut composed = 0u32;
        for (l, _, g) in order {
            self.queue.remove(&(l, g));
            let mc = self.min_cell[l].expect("placed above");
            let local = [0, 1, 2].map(|k| (g[k] - mc[k]) as usize);
            let window_cell = l * per_level + local[0] + cu * (local[1] + cu * local[2]);
            let slot = slot_of(l, g);
            let voxels = self.compose_cell(l, g, &self.compose[window_cell], sources);
            self.data[slot * CLIPMAP_CELL_VOXELS..(slot + 1) * CLIPMAP_CELL_VOXELS]
                .copy_from_slice(&voxels);
            self.dirty_slots.insert(slot as u32);
            composed += 1;
        }
        self.stats.pending_cells = self.queue.len() as u32;
        self.stats.composed_cells = composed;
        self.stats.composed_total += u64::from(composed);
        self.stats.bytes = self.data.len() as u64 + self.lists.len() as u64 * 4;
    }

    /// One cell's voxels: for each, the lowest distance any listed instance's field gives at its
    /// centre, less half its diagonal, in 32nds of a voxel, rounded down.
    fn compose_cell(
        &self,
        level: usize,
        cell: [i64; 3],
        instances: &[u32],
        sources: &[ClipSource<'_>],
    ) -> [u8; CLIPMAP_CELL_VOXELS] {
        let v = self.settings.voxel(level);
        let vf = v as f32;
        let far = CLIPMAP_FAR_VOXELS * vf;
        let mut best = [far; CLIPMAP_CELL_VOXELS];
        let n = CLIPMAP_CELL as i64;
        let reach = f64::from(far + HALF_DIAGONAL * vf);
        for &i in instances {
            let s = &sources[i as usize];
            let (bmin, bmax) = s.bounds();
            // The voxels whose centres are within reach of the instance's box: only they can
            // take a lower bound from it.
            let mut range = [(0i64, 0i64); 3];
            for k in 0..3 {
                let base = cell[k] * n;
                let lo = ((bmin[k] - reach) / v - 0.5).ceil() as i64 - base;
                let hi = ((bmax[k] + reach) / v - 0.5).floor() as i64 - base;
                range[k] = (lo.max(0), hi.min(n - 1));
            }
            if range.iter().any(|(lo, hi)| lo > hi) {
                continue;
            }
            // The first voxel's centre in mesh space, and a voxel's step along each axis.
            let o = [s.position.0.x, s.position.0.y, s.position.0.z];
            let r0 = [0, 1, 2].map(|k| ((cell[k] * n) as f64 + 0.5).mul_add(v, -o[k]) as f32);
            let c = &s.columns;
            let inv = 1.0 / s.scale;
            let m0 = [0, 1, 2].map(|k| (c[k][0] * r0[0] + c[k][1] * r0[1] + c[k][2] * r0[2]) * inv);
            let step = [0, 1, 2].map(|a| [0, 1, 2].map(|k| c[k][a] * vf * inv));
            for z in range[2].0..=range[2].1 {
                for y in range[1].0..=range[1].1 {
                    for x in range[0].0..=range[0].1 {
                        let (fx, fy, fz) = (x as f32, y as f32, z as f32);
                        let m = [0, 1, 2]
                            .map(|k| m0[k] + fx * step[0][k] + fy * step[1][k] + fz * step[2][k]);
                        let at = (x + n * (y + n * z)) as usize;
                        let d = s.sdf.sample(m) * s.scale - HALF_DIAGONAL * vf;
                        if d < best[at] {
                            best[at] = d;
                        }
                    }
                }
            }
        }
        best.map(|d| {
            if d <= 0.0 {
                0
            } else {
                (d / vf * CLIPMAP_STEPS_PER_VOXEL).floor().min(255.0) as u8
            }
        })
    }

    /// Rebuilds the cell table and lists, and who composes each cell, for the windows as they
    /// stand.
    fn rebuild_lists(&mut self, sources: &[ClipSource<'_>]) {
        let c = i64::from(self.settings.cells());
        let cu = c as usize;
        let per_level = cu * cu * cu;
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); CLIPMAP_LEVELS * per_level];
        for v in &mut self.compose {
            v.clear();
        }
        for (i, s) in sources.iter().enumerate() {
            let b = s.bounds();
            for l in 0..CLIPMAP_LEVELS {
                let Some(mc) = self.min_cell[l] else {
                    continue;
                };
                let v = self.settings.voxel(l);
                let cell = v * f64::from(CLIPMAP_CELL);
                let reach = (f64::from(CLIPMAP_FAR_VOXELS) + f64::from(HALF_DIAGONAL)) * v;
                let margin = f64::from(CLIPMAP_LIST_MARGIN_VOXELS) * v;
                let range = |r: f64| {
                    let lo = [0, 1, 2].map(|k| (((b.0[k] - r) / cell).floor() as i64).max(mc[k]));
                    let hi = [0, 1, 2]
                        .map(|k| (((b.1[k] + r) / cell).floor() as i64).min(mc[k] + c - 1));
                    (lo, hi)
                };
                let (lo, hi) = range(reach);
                let (llo, lhi) = range(margin);
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            let local = [x - mc[0], y - mc[1], z - mc[2]].map(|q| q as usize);
                            let at = l * per_level + local[0] + cu * (local[1] + cu * local[2]);
                            self.compose[at].push(i as u32);
                            let g = [x, y, z];
                            if (0..3).all(|k| g[k] >= llo[k] && g[k] <= lhi[k]) {
                                lists[at].push(i as u32);
                            }
                        }
                    }
                }
            }
        }
        let mut table = Vec::with_capacity(lists.len());
        let mut entries = Vec::new();
        let mut overflow = 0u32;
        let base = lists.len() as u32;
        for list in &lists {
            let count = list.len().min(CLIPMAP_MAX_CELL_INSTANCES);
            overflow += (list.len() - count) as u32;
            table.push((base + entries.len() as u32) | (count as u32) << 24);
            entries.extend_from_slice(&list[..count]);
        }
        self.stats.listed = entries.len() as u32;
        self.stats.overflow = overflow;
        table.extend(entries);
        self.lists = table;
        self.lists_generation += 1;
        self.lists_valid = true;
    }
}

/// What a trace through the clipmap found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Traced {
    /// A surface at `t`, of packed instance `instance`.
    Hit { t: f32, instance: usize },
    /// Nothing before `tmax`, or out of steps.
    Miss,
    /// The ray left the clipmap at `t` with nothing hit.
    Escaped { t: f32 },
}

/// A clipmap as a trace reads it this frame: its bytes, lists and windows relative to the
/// frame's origin.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipView<'a> {
    pub voxels: &'a [u8],
    pub lists: &'a [u32],
    pub levels: [ClipLevel; CLIPMAP_LEVELS],
    pub resolution: u32,
}

impl ClipView<'_> {
    /// The finest level whose window holds `p`, and the voxel there.
    fn locate(&self, p: [f32; 3]) -> Option<(usize, [u32; 3])> {
        let n = self.resolution;
        'levels: for (l, lv) in self.levels.iter().enumerate() {
            let mut iv = [0u32; 3];
            for k in 0..3 {
                let u = (p[k] - lv.min[k]) / lv.voxel;
                if !(u >= 0.0 && u < n as f32) {
                    continue 'levels;
                }
                iv[k] = (u as u32).min(n - 1);
            }
            return Some((l, iv));
        }
        None
    }

    /// The stored lower bound at voxel `iv` of level `l`, metres.
    fn bound(&self, l: usize, iv: [u32; 3]) -> f32 {
        let c = self.resolution / CLIPMAP_CELL;
        let lv = &self.levels[l];
        let cell = iv.map(|v| v / CLIPMAP_CELL);
        let s = [0, 1, 2].map(|k| (cell[k] + lv.wrap[k]) % c);
        let slot = l as u32 * c * c * c + s[0] + c * (s[1] + c * s[2]);
        let w = iv.map(|v| v % CLIPMAP_CELL);
        let at = slot * 512 + w[0] + 8 * (w[1] + 8 * w[2]);
        f32::from(self.voxels[at as usize]) * (1.0 / CLIPMAP_STEPS_PER_VOXEL) * lv.voxel
    }

    /// The largest of `c` and the bounds at `p` of the levels coarser than `l` that hold it.
    fn coarser_bound(&self, p: [f32; 3], l: usize, c: f32) -> f32 {
        let n = self.resolution;
        let mut best = c;
        'levels: for (m, lv) in self.levels.iter().enumerate().skip(l + 1) {
            let mut iv = [0u32; 3];
            for k in 0..3 {
                let u = (p[k] - lv.min[k]) / lv.voxel;
                if !(u >= 0.0 && u < n as f32) {
                    continue 'levels;
                }
                iv[k] = (u as u32).min(n - 1);
            }
            best = best.max(self.bound(m, iv));
        }
        best
    }

    /// The instances listed by the window cell holding voxel `iv` of level `l`.
    fn list(&self, l: usize, iv: [u32; 3]) -> &[u32] {
        let c = self.resolution / CLIPMAP_CELL;
        let cell = iv.map(|v| v / CLIPMAP_CELL);
        let at = l as u32 * c * c * c + cell[0] + c * (cell[1] + c * cell[2]);
        let e = self.lists[at as usize];
        let off = (e & 0xff_ffff) as usize;
        &self.lists[off..off + (e >> 24) as usize]
    }

    /// Sphere-traces `o + t d` for `t` in `[0, tmax]`: the clipmap's bound skips empty space;
    /// where it is under [`CLIPMAP_REFINE_VOXELS`], the exact fields of the cell's instances,
    /// a hit where one is under a quarter of its voxel. `field` gives instance `i`'s distance at a
    /// camera-relative point and its hit threshold.
    /// `near2` gives the squared distance from a point to instance `i`'s bounds, which its
    /// field is never nearer than: an instance whose box is no nearer than the best distance
    /// found yet at a step is not read (the result is the same, the work less).
    pub fn trace(
        &self,
        o: [f32; 3],
        d: [f32; 3],
        tmax: f32,
        near2: impl Fn(usize, [f32; 3]) -> f32,
        field: impl Fn(usize, [f32; 3]) -> (f32, f32),
    ) -> Traced {
        let mut t = 0.0f32;
        for _ in 0..CLIPMAP_TRACE_STEPS {
            if t > tmax {
                return Traced::Miss;
            }
            let p = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
            let Some((l, iv)) = self.locate(p) else {
                return Traced::Escaped { t };
            };
            let voxel = self.levels[l].voxel;
            let c = self.bound(l, iv);
            if c >= CLIPMAP_REFINE_VOXELS * voxel {
                // Every level holding p bounds the distance from below: the coarser ones reach
                // farther in open space.
                t += self.coarser_bound(p, l, c);
                continue;
            }
            let mut best = CLIPMAP_LIST_MARGIN_VOXELS * voxel;
            let mut eps = best;
            for &i in self.list(l, iv) {
                if near2(i as usize, p) >= best * best {
                    continue;
                }
                let (dist, e) = field(i as usize, p);
                if dist < e {
                    return Traced::Hit {
                        t,
                        instance: i as usize,
                    };
                }
                if dist < best {
                    best = dist;
                    eps = e;
                }
            }
            t += best.max(eps);
        }
        Traced::Miss
    }

    /// The stored lower bound at `p`, metres, from the finest level holding it.
    pub fn bound_at(&self, p: [f32; 3]) -> Option<f32> {
        self.locate(p).map(|(l, iv)| self.bound(l, iv))
    }

    /// Whether `p` is inside any listed instance's field (a negative distance).
    pub fn inside(&self, p: [f32; 3], field: impl Fn(usize, [f32; 3]) -> (f32, f32)) -> bool {
        let Some((l, iv)) = self.locate(p) else {
            return false;
        };
        self.list(l, iv)
            .iter()
            .any(|&i| field(i as usize, p).0 < 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_clamp_to_cells_and_powers_of_two() {
        let s = ClipmapSettings {
            resolution: 100,
            voxel_m: 0.3,
            update_cells: 0,
        }
        .clamped();
        assert_eq!(s.resolution, 96);
        assert_eq!(s.voxel_m, 0.25);
        assert_eq!(s.update_cells, 1);
        let s = ClipmapSettings {
            resolution: 4096,
            voxel_m: 100.0,
            update_cells: 8,
        }
        .clamped();
        assert_eq!((s.resolution, s.voxel_m), (CLIPMAP_MAX_RESOLUTION, 4.0));
        assert_eq!(s.voxel_bytes(), 4 * 128 * 128 * 128);
    }
}
