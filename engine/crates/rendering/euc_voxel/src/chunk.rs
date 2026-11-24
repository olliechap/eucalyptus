//! Chunked height fields: a field cut into square chunks, edited at run time, with only the
//! chunks an edit touched meshed again, a budgeted number per frame, nearest the player first.
//!
//! Every chunk is meshed on its own ([`VoxelChunks::chunk_mesh`]) with positions relative to its
//! corner, so it draws at `corner * voxel_size`. Its walls are the ones on the edges it owns
//! (its west and north sides and inside, plus the field's east and south borders), so the
//! chunks close together exactly as the whole field's mesh does. Each chunk also keeps, for every
//! pixel an edit changed, what the field held before, so its edits read back as a small
//! reflected value ([`ChunkEdits`]) a world-partition cell delta or a save can hold.

use std::collections::{BTreeMap, BTreeSet};

use euc_reflect::settings::SettingValue;
use euc_reflect::Reflect;
use euc_renderer::{GeometryId, MeshData, Renderer};

use crate::edit::{EditReceipt, VoxelEdit};
use crate::mesh::window_mesh;
use crate::{upload, HeightField, UvMap, VoxelError, VoxelGeometry, VoxelParams};

/// `voxel.chunk_size`: see [`ChunkParams::chunk_size`].
pub const CHUNK_SIZE: &str = "voxel.chunk_size";
/// `voxel.rebuild_columns`: see [`ChunkParams::rebuild_columns`].
pub const REBUILD_COLUMNS: &str = "voxel.rebuild_columns";

/// A chunk by its column and row. Chunks order row by row, then by column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkCoord {
    pub y: u32,
    pub x: u32,
}

impl ChunkCoord {
    pub fn new(x: u32, y: u32) -> Self {
        Self { y, x }
    }
}

/// How a field is chunked and how much is rebuilt a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkParams {
    /// `voxel.chunk_size`: pixels a side per chunk.
    pub chunk_size: u32,
    /// `voxel.rebuild_columns`: columns (pixels) meshed again per frame at most; one chunk is
    /// always rebuilt, however large.
    pub rebuild_columns: u32,
}

impl Default for ChunkParams {
    /// 32-pixel chunks, four of them a frame.
    fn default() -> Self {
        Self {
            chunk_size: 32,
            rebuild_columns: 4096,
        }
    }
}

impl ChunkParams {
    /// Applies one of this module's settings. True when the key is one of them and the value
    /// fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: i64, max: i64| match value {
            SettingValue::Int(v) if (min..=max).contains(v) => Some(*v as u32),
            _ => None,
        };
        match key {
            CHUNK_SIZE => int(8, 256).is_some_and(|v| {
                self.chunk_size = v;
                true
            }),
            REBUILD_COLUMNS => int(64, 1 << 20).is_some_and(|v| {
                self.rebuild_columns = v;
                true
            }),
            _ => false,
        }
    }
}

/// The edits of one chunk against its base, as a world-partition cell delta or a save holds
/// them: `chunk` is the chunk's column and row, and each entry of `columns` is a pixel's index
/// in the chunk (row by row, at the chunk's own width) and its height, or -1 for a hole,
/// ascending by index. An empty list is an unedited chunk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
#[reflect(path = "euc_voxel::ChunkEdits")]
pub struct ChunkEdits {
    pub chunk: [i32; 2],
    pub columns: Vec<[i32; 2]>,
}

impl ChunkEdits {
    /// No pixel differs from the base.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }
}

/// A height field cut into square chunks, with the dirty chunks waiting to be meshed again and
/// each chunk's edits against its base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoxelChunks {
    field: HeightField,
    size: u32,
    counts: [u32; 2],
    dirty: BTreeSet<ChunkCoord>,
    /// Per chunk, per local pixel index: the height before the pixel's first edit.
    base: BTreeMap<ChunkCoord, BTreeMap<u32, Option<u16>>>,
}

impl VoxelChunks {
    /// `field` in `chunk_size`-pixel chunks (the last row and column may be narrower), every
    /// chunk dirty, and what it holds now the base its edits are kept against.
    pub fn new(field: HeightField, chunk_size: u32) -> Result<Self, VoxelError> {
        if chunk_size == 0 {
            return Err(VoxelError::Params(
                "a chunk is 1 or more pixels a side".into(),
            ));
        }
        let counts = [
            field.width().div_ceil(chunk_size),
            field.height().div_ceil(chunk_size),
        ];
        let dirty = (0..counts[1])
            .flat_map(|y| (0..counts[0]).map(move |x| ChunkCoord { y, x }))
            .collect();
        Ok(Self {
            field,
            size: chunk_size,
            counts,
            dirty,
            base: BTreeMap::new(),
        })
    }

    pub fn field(&self) -> &HeightField {
        &self.field
    }

    pub fn chunk_size(&self) -> u32 {
        self.size
    }

    /// Chunks across and down.
    pub fn chunk_counts(&self) -> [u32; 2] {
        self.counts
    }

    /// Every chunk, row by row.
    pub fn chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_ {
        (0..self.counts[1]).flat_map(|y| (0..self.counts[0]).map(move |x| ChunkCoord { y, x }))
    }

    /// The pixels of `chunk` (x, y, width, height), or `None` past the field.
    pub fn chunk_rect(&self, chunk: ChunkCoord) -> Option<[u32; 4]> {
        if chunk.x >= self.counts[0] || chunk.y >= self.counts[1] {
            return None;
        }
        let (x, y) = (chunk.x * self.size, chunk.y * self.size);
        Some([
            x,
            y,
            self.size.min(self.field.width() - x),
            self.size.min(self.field.height() - y),
        ])
    }

    /// The chunk pixel `x`, `y` is in, or `None` outside the field.
    pub fn chunk_of(&self, x: u32, y: u32) -> Option<ChunkCoord> {
        (x < self.field.width() && y < self.field.height()).then(|| ChunkCoord {
            y: y / self.size,
            x: x / self.size,
        })
    }

    /// Applies `edit`. Each pixel whose height changes dirties its chunk and the chunks that own
    /// its east and south edges. Pixels outside the field are skipped.
    pub fn apply(&mut self, edit: &VoxelEdit) -> EditReceipt {
        let mut receipt = EditReceipt::default();
        let Some([x0, y0, x1, y1]) = edit.bounds(self.field.width(), self.field.height()) else {
            return receipt;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                if edit.covers(x, y) {
                    let old = self.field.get(i64::from(x), i64::from(y));
                    self.write(x, y, edit.result(old), &mut receipt);
                }
            }
        }
        receipt
    }

    /// Applies `edits` in order.
    pub fn apply_all<'a>(&mut self, edits: impl IntoIterator<Item = &'a VoxelEdit>) -> EditReceipt {
        let mut total = EditReceipt::default();
        for edit in edits {
            let r = self.apply(edit);
            total.changed += r.changed;
            total.dirtied += r.dirtied;
        }
        total
    }

    /// Writes one pixel, keeping its base and dirtying what it changes.
    fn write(&mut self, x: u32, y: u32, new: Option<u16>, receipt: &mut EditReceipt) {
        let old = self.field.get(i64::from(x), i64::from(y));
        if new == old {
            return;
        }
        let (chunk, index) = self.local(x, y);
        let bases = self.base.entry(chunk).or_default();
        let base = *bases.entry(index).or_insert(old);
        if base == new {
            bases.remove(&index);
            if bases.is_empty() {
                self.base.remove(&chunk);
            }
        }
        self.field.set(x, y, new);
        receipt.changed += 1;
        let mut dirty = |c: ChunkCoord| {
            if self.dirty.insert(c) {
                receipt.dirtied += 1;
            }
        };
        dirty(chunk);
        if x + 1 < self.field.width() {
            dirty(ChunkCoord {
                y: chunk.y,
                x: (x + 1) / self.size,
            });
        }
        if y + 1 < self.field.height() {
            dirty(ChunkCoord {
                y: (y + 1) / self.size,
                x: chunk.x,
            });
        }
    }

    /// The chunk of an in-field pixel and its index in that chunk, row by row.
    fn local(&self, x: u32, y: u32) -> (ChunkCoord, u32) {
        let chunk = ChunkCoord {
            y: y / self.size,
            x: x / self.size,
        };
        let width = self.size.min(self.field.width() - chunk.x * self.size);
        (chunk, (y % self.size) * width + x % self.size)
    }

    pub fn is_dirty(&self, chunk: ChunkCoord) -> bool {
        self.dirty.contains(&chunk)
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    /// Asks for `chunk` to be meshed again, as after the device lost its meshes. Ignored past
    /// the field.
    pub fn mark_dirty(&mut self, chunk: ChunkCoord) {
        if self.chunk_rect(chunk).is_some() {
            self.dirty.insert(chunk);
        }
    }

    /// Takes the dirty chunks to mesh this frame: nearest `focus` first (a field pixel; the
    /// squared distance from it to the chunk's centre, then row, then column), or row by row
    /// without one, until the next would take the columns meshed past `columns`. At least one
    /// chunk is taken while any is dirty, so the queue always drains. The same state gives the
    /// same chunks on every machine.
    pub fn next_rebuilds(&mut self, columns: u32, focus: Option<[u32; 2]>) -> Vec<ChunkCoord> {
        let mut queue: Vec<(u128, ChunkCoord)> = self
            .dirty
            .iter()
            .map(|&c| {
                let distance = focus.map_or(0, |[fx, fy]| {
                    let [x, y, w, h] = self.chunk_rect(c).unwrap_or_default();
                    // In half pixels, so the centres are whole numbers.
                    let dx = i128::from(2 * u64::from(x) + u64::from(w))
                        - i128::from(2 * u64::from(fx) + 1);
                    let dy = i128::from(2 * u64::from(y) + u64::from(h))
                        - i128::from(2 * u64::from(fy) + 1);
                    (dx * dx + dy * dy) as u128
                });
                (distance, c)
            })
            .collect();
        queue.sort_unstable();
        let mut taken = Vec::new();
        let mut spent = 0u64;
        for (_, chunk) in queue {
            let [_, _, w, h] = self.chunk_rect(chunk).unwrap_or_default();
            let cost = u64::from(w) * u64::from(h);
            if !taken.is_empty() && spent + cost > u64::from(columns) {
                break;
            }
            spent += cost;
            taken.push(chunk);
        }
        for chunk in &taken {
            self.dirty.remove(chunk);
        }
        taken
    }

    /// The mesh of `chunk`, positions relative to its corner ([`Self::chunk_rect`]): draw it at
    /// `corner * params.voxel_size`. UVs follow `uv` for the whole field.
    pub fn chunk_mesh(
        &self,
        chunk: ChunkCoord,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<MeshData, VoxelError> {
        let rect = self
            .chunk_rect(chunk)
            .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
        window_mesh(&self.field, rect, uv, params)
    }

    /// Takes this frame's chunks ([`Self::next_rebuilds`]) and meshes them. On an error the
    /// chunks stay dirty.
    pub fn rebuild(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError> {
        let chunks = self.next_rebuilds(columns, focus);
        let mut out = Vec::with_capacity(chunks.len());
        for &chunk in &chunks {
            match self.chunk_mesh(chunk, uv, params) {
                Ok(mesh) => out.push((chunk, mesh)),
                Err(err) => {
                    self.dirty.extend(chunks);
                    return Err(err);
                }
            }
        }
        Ok(out)
    }

    /// The heights of `chunk` as bytes: its column, row, width and height (`u32`), then each
    /// pixel row by row as an `i32` height or -1 for a hole, all little-endian. Empty past the
    /// field.
    pub fn chunk_bytes(&self, chunk: ChunkCoord) -> Vec<u8> {
        let Some([x0, y0, w, h]) = self.chunk_rect(chunk) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(16 + 4 * (w * h) as usize);
        for v in [chunk.x, chunk.y, w, h] {
            out.extend(v.to_le_bytes());
        }
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let v = self
                    .field
                    .get(i64::from(x), i64::from(y))
                    .map_or(-1, i32::from);
                out.extend(v.to_le_bytes());
            }
        }
        out
    }

    /// What `chunk` holds that differs from its base. The same state gives the same value
    /// whatever order the edits were made in; a pixel put back as it was is not listed.
    pub fn chunk_edits(&self, chunk: ChunkCoord) -> ChunkEdits {
        let columns = self.base.get(&chunk).map_or_else(Vec::new, |bases| {
            let [x0, y0, w, _] = self.chunk_rect(chunk).unwrap_or_default();
            bases
                .keys()
                .map(|&i| {
                    let (x, y) = (x0 + i % w.max(1), y0 + i / w.max(1));
                    let now = self.field.get(i64::from(x), i64::from(y));
                    [i as i32, now.map_or(-1, i32::from)]
                })
                .collect()
        });
        ChunkEdits {
            chunk: [chunk.x as i32, chunk.y as i32],
            columns,
        }
    }

    /// The chunks that differ from their base, row by row.
    pub fn edited_chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_ {
        self.base.keys().copied()
    }

    /// Makes the chunk `edits` names hold its base with `edits` on top, as when its cell loads
    /// again: the chunk's current edits are put back first, so loading the same edits twice is
    /// loading them once. Refuses a chunk past the field, an index past the chunk, indices out
    /// of order and heights outside -1 to 65,535, changing nothing.
    pub fn load_chunk_edits(&mut self, edits: &ChunkEdits) -> Result<EditReceipt, VoxelError> {
        let [cx, cy] = edits.chunk;
        let chunk = (u32::try_from(cx).ok())
            .zip(u32::try_from(cy).ok())
            .map(|(x, y)| ChunkCoord { y, x });
        let Some((chunk, [x0, y0, w, h])) =
            chunk.and_then(|c| self.chunk_rect(c).map(|rect| (c, rect)))
        else {
            return Err(VoxelError::Params(format!(
                "chunk edits for {:?}, past the field's {:?} chunks",
                edits.chunk, self.counts
            )));
        };
        let area = i64::from(w) * i64::from(h);
        let mut last = -1i64;
        for &[index, height] in &edits.columns {
            let index = i64::from(index);
            if index <= last || index >= area || !(-1..=i32::from(u16::MAX)).contains(&height) {
                return Err(VoxelError::Params(format!(
                    "chunk edits for {:?}: entry [{index}, {height}] is out of order or range",
                    edits.chunk
                )));
            }
            last = index;
        }
        let mut receipt = EditReceipt::default();
        let current: Vec<(u32, Option<u16>)> = self
            .base
            .get(&chunk)
            .map(|b| b.iter().map(|(&i, &v)| (i, v)).collect())
            .unwrap_or_default();
        for (index, base) in current {
            self.write(x0 + index % w, y0 + index / w, base, &mut receipt);
        }
        for &[index, height] in &edits.columns {
            let (index, height) = (index as u32, u16::try_from(height).ok());
            self.write(x0 + index % w, y0 + index / w, height, &mut receipt);
        }
        Ok(receipt)
    }
}

/// The meshes of a chunked field in the renderer, one geometry per chunk that has faces.
#[derive(Debug, Default)]
pub struct ChunkGeometries {
    chunks: BTreeMap<ChunkCoord, VoxelGeometry>,
}

/// What [`ChunkGeometries::replace`] changed for one chunk: the geometry to draw it with now
/// (`None` when it has no faces) and the one it replaced, to free once no instance draws it.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "point the chunk's instance at `geometry`, then free `retired`"]
pub struct ChunkSwap {
    pub chunk: ChunkCoord,
    pub geometry: Option<GeometryId>,
    pub retired: Option<VoxelGeometry>,
}

impl ChunkGeometries {
    pub fn new() -> Self {
        Self::default()
    }

    /// The geometry `chunk` draws with.
    pub fn get(&self, chunk: ChunkCoord) -> Option<GeometryId> {
        self.chunks.get(&chunk).map(|g| g.geometry)
    }

    /// How many chunks have a geometry.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Uploads `mesh` as `chunk`'s new geometry, or drops the chunk's geometry when the mesh
    /// is empty. The old geometry is not freed here: point the chunk's instance at the new one
    /// (`GpuScene::set_geometry`, or spawn or despawn it), then call
    /// [`VoxelGeometry::remove`] on [`ChunkSwap::retired`]. On an error nothing changes.
    pub fn replace(
        &mut self,
        renderer: &mut Renderer,
        chunk: ChunkCoord,
        mesh: &MeshData,
    ) -> Result<ChunkSwap, VoxelError> {
        if mesh.indices.is_empty() {
            return Ok(ChunkSwap {
                chunk,
                geometry: None,
                retired: self.chunks.remove(&chunk),
            });
        }
        let new = upload(renderer, mesh)?;
        Ok(ChunkSwap {
            chunk,
            geometry: Some(new.geometry),
            retired: self.chunks.insert(chunk, new),
        })
    }

    /// Frees every chunk's geometry. Despawn the instances that draw them first.
    pub fn remove_all(&mut self, renderer: &mut Renderer) {
        for (_, geometry) in std::mem::take(&mut self.chunks) {
            geometry.remove(renderer);
        }
    }
}
