//! Chunked height fields: a field cut into square chunks, edited at run time, with only the
//! chunks an edit touched meshed again, a budgeted number per frame, nearest the player first.
//!
//! Every chunk is meshed on its own ([`VoxelChunks::chunk_mesh`]) with positions relative to its
//! corner, so it draws at `corner * voxel_size`. Its walls are the ones on the edges it owns
//! (its west and north sides and inside, plus the field's east and south borders), so the
//! chunks close together exactly as the whole field's mesh does. Each chunk also keeps, for every
//! pixel an edit changed, what the field held before, so its edits read back as a small
//! reflected value ([`ChunkEdits`]) a world-partition cell delta or a save can hold.
//!
//! With LOD levels ([`VoxelChunks::with_lods`]) every chunk instead closes on its own: it is
//! meshed as if everything outside it were a hole, so it stands a wall from its tops to 0 on
//! every side. Neighbouring chunks drawn at any two levels then show no crack between them, and a
//! chunk's meshes depend on its own pixels only (see `chunk_lod.rs`).
//!
//! The chunks may also hold the field's texels ([`VoxelChunks::with_texels`]), which texel edits
//! paint (VOX-09). A painted texel keeps its base as a changed height does, so paint persists in
//! the same [`ChunkEdits`]; and since a chunk's meshes never depend on its colours, a painted
//! chunk waits for a texel rebuild only, which rewrites its texels and its levels' averages
//! without meshing it.

use std::collections::{BTreeMap, BTreeSet};

use euc_reflect::settings::SettingValue;
use euc_reflect::Reflect;
use euc_renderer::{GeometryId, MeshData, Renderer};

use crate::edit::{EditReceipt, VoxelEdit};
use crate::lod::upload_levels;
use crate::mesh::{heightfield_mesh, window_mesh};
use crate::{HeightField, PixelImage, UvMap, VoxelError, VoxelLodGeometry, VoxelParams};

/// `voxel.chunk_size`: see [`ChunkParams::chunk_size`].
pub const CHUNK_SIZE: &str = "voxel.chunk_size";
/// `voxel.rebuild_columns`: see [`ChunkParams::rebuild_columns`].
pub const REBUILD_COLUMNS: &str = "voxel.rebuild_columns";
/// `voxel.chunk_lods`: see [`ChunkParams::lod_levels`].
pub const CHUNK_LODS: &str = "voxel.chunk_lods";
/// The most coarse levels a chunk has: with the fine mesh, the renderer's `MAX_LODS`.
pub const MAX_CHUNK_LODS: u32 = 3;
/// The chunk size a [`ChunkEdits`] written before it recorded its size (VOX-11) was made at:
/// `voxel.chunk_size`'s default then. Pinned here, not read from the setting's default, so a
/// later change of that default does not move old saves onto other pixels.
pub const UNRECORDED_CHUNK_SIZE: u32 = 32;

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
    /// always rebuilt, however large. A chunk with LODs costs every level's columns.
    pub rebuild_columns: u32,
    /// `voxel.chunk_lods`: coarse levels per chunk, at blocks of 2, 4 and 8 pixels; 0 keeps
    /// VOX-05's chunks, which share their side walls and have one level.
    pub lod_levels: u32,
}

impl Default for ChunkParams {
    /// 32-pixel chunks with 2x2 and 4x4 levels; 4,096 columns a frame (three such chunks).
    fn default() -> Self {
        Self {
            chunk_size: 32,
            rebuild_columns: 4096,
            lod_levels: 2,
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
            CHUNK_LODS => int(0, i64::from(MAX_CHUNK_LODS)).is_some_and(|v| {
                self.lod_levels = v;
                true
            }),
            _ => false,
        }
    }
}

/// The edits of one chunk against its base, as a world-partition cell delta or a save holds
/// them: `chunk` is the chunk's column and row at `chunk_size` pixels a side, and each entry of `columns` is a pixel's index
/// in the chunk (row by row, at the chunk's own width) and its height, or -1 for a hole,
/// ascending by index. Each entry of `texels` is a pixel's index and its painted RGBA, ascending
/// by index. Empty lists are an unedited chunk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
#[reflect(path = "euc_voxel::ChunkEdits")]
pub struct ChunkEdits {
    pub chunk: [i32; 2],
    pub columns: Vec<[i32; 2]>,
    /// `[index, r, g, b, a]` per painted texel (VOX-09). Values written before texel edits
    /// existed have no such field and load with none.
    #[reflect(default)]
    pub texels: Vec<[i32; 5]>,
    /// `voxel.chunk_size` when the edits were taken (VOX-11): the chunk coordinate and the
    /// indices mean pixels only at this size, so [`VoxelChunks::load_chunk_edits`] refuses edits
    /// taken at another. [`VoxelChunks::chunk_edits`] records it whenever there is an edit and
    /// leaves it 0 for an unedited chunk, which holds nothing that depends on the size; so a
    /// cooked chunk holds 0, and every edited chunk's cell delta carries the size. Values written
    /// before VOX-11 have no such field and load as 0: with edits, they were taken at
    /// [`UNRECORDED_CHUNK_SIZE`].
    #[reflect(default)]
    pub chunk_size: i32,
}

impl ChunkEdits {
    /// The chunk size the edits must load at: `None` for an unedited chunk that records none,
    /// which loads at any size; [`UNRECORDED_CHUNK_SIZE`] for edits that record none.
    /// `Err` holds a negative size.
    pub fn saved_chunk_size(&self) -> Result<Option<u32>, i32> {
        match self.chunk_size {
            0 if self.is_empty() => Ok(None),
            0 => Ok(Some(UNRECORDED_CHUNK_SIZE)),
            size => u32::try_from(size).map(Some).map_err(|_| size),
        }
    }

    /// No pixel's height or texel differs from the base.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.texels.is_empty()
    }
}

/// A height field cut into square chunks, with the dirty chunks waiting to be meshed again and
/// each chunk's edits against its base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoxelChunks {
    field: HeightField,
    size: u32,
    counts: [u32; 2],
    /// Coarse levels per chunk; above 0 every chunk closes on its own.
    levels: u32,
    /// Chunks waiting to be meshed again (and their texels rewritten).
    dirty: BTreeSet<ChunkCoord>,
    /// Chunks whose texels changed and that wait for a texel rebuild only; never in `dirty`.
    painted: BTreeSet<ChunkCoord>,
    /// Per chunk, per local pixel index: the height before the pixel's first edit.
    base: BTreeMap<ChunkCoord, BTreeMap<u32, Option<u16>>>,
    /// The field's RGBA texels, row by row, when the chunks hold them.
    texels: Option<Vec<u8>>,
    /// Per chunk, per local pixel index: the texel before its first change.
    texel_base: BTreeMap<ChunkCoord, BTreeMap<u32, [u8; 4]>>,
}

impl VoxelChunks {
    /// `field` in `chunk_size`-pixel chunks (the last row and column may be narrower), every
    /// chunk dirty, and what it holds now the base its edits are kept against.
    pub fn new(field: HeightField, chunk_size: u32) -> Result<Self, VoxelError> {
        Self::with_lods(field, chunk_size, 0)
    }

    /// As [`Self::new`], with `lod_levels` coarse levels per chunk at blocks of 2, 4 and 8
    /// pixels (0 to [`MAX_CHUNK_LODS`]). With levels every chunk closes on its own, so its
    /// meshes depend on its own pixels and an edit dirties only its chunk; the chunk size must
    /// divide by the largest block. A chunk on the field's east or south border whose sides do
    /// not divide by a level's block has only the levels before it.
    pub fn with_lods(
        field: HeightField,
        chunk_size: u32,
        lod_levels: u32,
    ) -> Result<Self, VoxelError> {
        if chunk_size == 0 {
            return Err(VoxelError::Params(
                "a chunk is 1 or more pixels a side".into(),
            ));
        }
        if lod_levels > MAX_CHUNK_LODS {
            return Err(VoxelError::Params(format!(
                "a chunk has 0 to {MAX_CHUNK_LODS} coarse levels, not {lod_levels}"
            )));
        }
        if !chunk_size.is_multiple_of(1 << lod_levels) {
            return Err(VoxelError::Params(format!(
                "{lod_levels} levels need a chunk size that divides by {}; got {chunk_size}",
                1u32 << lod_levels
            )));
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
            levels: lod_levels,
            dirty,
            painted: BTreeSet::new(),
            base: BTreeMap::new(),
            texels: None,
            texel_base: BTreeMap::new(),
        })
    }

    /// Holds `image`, the field's size, as the field's texels, which texel edits
    /// ([`crate::EditOp::Paint`], [`crate::EditOp::Blend`]) change, and what it holds now as
    /// their base. Every chunk waits for a rebuild that writes its texels into the atlas
    /// ([`Self::rebuild_lods`]). Refuses an image of another size.
    pub fn with_texels(mut self, image: &PixelImage<'_>) -> Result<Self, VoxelError> {
        let (w, h) = (self.field.width(), self.field.height());
        if [image.width, image.height] != [w, h] || image.rgba.len() != w as usize * h as usize * 4
        {
            return Err(VoxelError::Image(format!(
                "the field is {w}x{h}; its texels are {}x{}",
                image.width, image.height
            )));
        }
        self.texels = Some(image.rgba.to_vec());
        self.texel_base.clear();
        self.painted.clear();
        self.dirty = self.chunks().collect();
        Ok(self)
    }

    /// The field's texels, when the chunks hold them.
    pub fn texels(&self) -> Option<PixelImage<'_>> {
        self.texels.as_deref().map(|rgba| PixelImage {
            width: self.field.width(),
            height: self.field.height(),
            rgba,
        })
    }

    /// The texel of pixel `x`, `y`, when the chunks hold texels and it is inside the field.
    pub fn texel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let rgba = self.texels.as_deref()?;
        (x < self.field.width() && y < self.field.height()).then(|| {
            let i = (y as usize * self.field.width() as usize + x as usize) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        })
    }

    /// [`Self::with_lods`] with the chunk size and levels of `params`.
    pub fn from_params(field: HeightField, params: &ChunkParams) -> Result<Self, VoxelError> {
        Self::with_lods(field, params.chunk_size, params.lod_levels)
    }

    pub fn field(&self) -> &HeightField {
        &self.field
    }

    /// Coarse levels per chunk (0 for VOX-05's shared-wall chunks).
    pub fn lod_levels(&self) -> u32 {
        self.levels
    }

    /// The blocks of `chunk`'s coarse levels, coarser in turn: 2, 4, 8 up to
    /// [`Self::lod_levels`], stopping at the first its sides do not divide by. Empty past the
    /// field or without levels.
    pub fn chunk_blocks(&self, chunk: ChunkCoord) -> Vec<u32> {
        let Some([_, _, w, h]) = self.chunk_rect(chunk) else {
            return Vec::new();
        };
        (1..=self.levels)
            .map(|k| 1u32 << k)
            .take_while(|b| w % b == 0 && h % b == 0)
            .collect()
    }

    /// The columns meshed to rebuild `chunk`: its pixels, and with levels each level's blocks
    /// as well. 0 past the field.
    pub fn chunk_cost(&self, chunk: ChunkCoord) -> u64 {
        let Some([_, _, w, h]) = self.chunk_rect(chunk) else {
            return 0;
        };
        let fine = u64::from(w) * u64::from(h);
        fine + self
            .chunk_blocks(chunk)
            .iter()
            .map(|&b| fine / u64::from(b * b))
            .sum::<u64>()
    }

    /// The columns charged to rewrite a painted chunk's texels and its levels' averages
    /// without meshing it: its pixels. 0 past the field.
    pub fn paint_cost(&self, chunk: ChunkCoord) -> u64 {
        self.chunk_rect(chunk)
            .map_or(0, |[_, _, w, h]| u64::from(w) * u64::from(h))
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

    /// Applies `edit`. Each pixel whose height changes dirties its chunk and, without levels, the
    /// chunks that own its east and south edges. Each texel a texel op changes marks its chunk
    /// for a texel rebuild; without held texels a texel op changes nothing. Pixels outside the
    /// field are skipped.
    pub fn apply(&mut self, edit: &VoxelEdit) -> EditReceipt {
        let mut receipt = EditReceipt::default();
        let texel = edit.touches_texels();
        if texel && self.texels.is_none() {
            return receipt;
        }
        let Some([x0, y0, x1, y1]) = edit.bounds(self.field.width(), self.field.height()) else {
            return receipt;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                if !edit.covers(x, y) {
                    continue;
                }
                if texel {
                    let old = self.texel(x, y).unwrap_or_default();
                    self.write_texel(x, y, edit.texel_result(old), &mut receipt);
                } else {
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
            // A chunk waiting for texels only now waits for its meshes too; it was dirty already.
            let was_painted = self.painted.remove(&c);
            if self.dirty.insert(c) && !was_painted {
                receipt.dirtied += 1;
            }
        };
        dirty(chunk);
        if self.levels > 0 {
            // Closed chunks read no pixel past their own.
            return;
        }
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

    /// Writes one held texel, keeping its base and marking its chunk for a texel rebuild.
    fn write_texel(&mut self, x: u32, y: u32, new: [u8; 4], receipt: &mut EditReceipt) {
        let i = (y as usize * self.field.width() as usize + x as usize) * 4;
        let Some(rgba) = self.texels.as_mut() else {
            return;
        };
        let old = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
        if new == old {
            return;
        }
        rgba[i..i + 4].copy_from_slice(&new);
        let (chunk, index) = self.local(x, y);
        let bases = self.texel_base.entry(chunk).or_default();
        let base = *bases.entry(index).or_insert(old);
        if base == new {
            bases.remove(&index);
            if bases.is_empty() {
                self.texel_base.remove(&chunk);
            }
        }
        receipt.changed += 1;
        if !self.dirty.contains(&chunk) && self.painted.insert(chunk) {
            receipt.dirtied += 1;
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

    /// Whether `chunk` waits for a rebuild, of its meshes or of its texels only.
    pub fn is_dirty(&self, chunk: ChunkCoord) -> bool {
        self.dirty.contains(&chunk) || self.painted.contains(&chunk)
    }

    /// Whether `chunk` waits to be meshed again, not only for its texels.
    pub fn needs_mesh(&self, chunk: ChunkCoord) -> bool {
        self.dirty.contains(&chunk)
    }

    /// Chunks waiting for a rebuild of either kind.
    pub fn dirty_count(&self) -> usize {
        self.dirty.len() + self.painted.len()
    }

    /// Forgets every waiting rebuild: the caller already has every chunk's meshes and texels
    /// (a baked field, VOX-06).
    pub(crate) fn clear_dirty(&mut self) {
        self.dirty.clear();
        self.painted.clear();
    }

    /// Asks for `chunk` to be meshed again, as after the device lost its meshes. Ignored past
    /// the field.
    pub fn mark_dirty(&mut self, chunk: ChunkCoord) {
        if self.chunk_rect(chunk).is_some() {
            self.painted.remove(&chunk);
            self.dirty.insert(chunk);
        }
    }

    /// Takes the dirty chunks to rebuild this frame: nearest `focus` first (a field pixel; the
    /// squared distance from it to the chunk's centre, then row, then column), or row by row
    /// without one, until the next would take the columns charged past `columns`: a chunk to
    /// mesh costs [`Self::chunk_cost`] (every level counted), a chunk waiting for its texels
    /// only [`Self::paint_cost`]. At least one chunk is taken while any is dirty, so the queue
    /// always drains. The same state gives the same chunks on every machine.
    pub fn next_rebuilds(&mut self, columns: u32, focus: Option<[u32; 2]>) -> Vec<ChunkCoord> {
        self.take_rebuilds(columns, focus)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    /// As [`Self::next_rebuilds`], with whether each chunk is to be meshed (true) or only
    /// needs its texels (false).
    pub(crate) fn take_rebuilds(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
    ) -> Vec<(ChunkCoord, bool)> {
        let mut queue: Vec<(u128, ChunkCoord)> = self
            .dirty
            .iter()
            .chain(&self.painted)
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
            let mesh = self.dirty.contains(&chunk);
            let cost = if mesh {
                self.chunk_cost(chunk)
            } else {
                self.paint_cost(chunk)
            };
            if !taken.is_empty() && spent + cost > u64::from(columns) {
                break;
            }
            spent += cost;
            taken.push((chunk, mesh));
        }
        for (chunk, _) in &taken {
            self.dirty.remove(chunk);
            self.painted.remove(chunk);
        }
        taken
    }

    /// Puts chunks taken by [`Self::take_rebuilds`] back, as they were, after an error.
    pub(crate) fn untake(&mut self, taken: &[(ChunkCoord, bool)]) {
        for &(chunk, mesh) in taken {
            if mesh || self.dirty.contains(&chunk) {
                self.mark_dirty(chunk);
            } else {
                self.painted.insert(chunk);
            }
        }
    }

    /// The mesh of `chunk`, positions relative to its corner ([`Self::chunk_rect`]): draw it at
    /// `corner * params.voxel_size`. UVs follow `uv` for the whole field. Without levels it has
    /// the walls the chunk owns; with levels it is the chunk's own pixels meshed alone, closed
    /// on every side ([`Self::chunk_field`]).
    pub fn chunk_mesh(
        &self,
        chunk: ChunkCoord,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<MeshData, VoxelError> {
        let rect = self
            .chunk_rect(chunk)
            .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
        if self.levels == 0 {
            return window_mesh(&self.field, rect, uv, params);
        }
        let (field, uv) = self.chunk_field(chunk, uv)?;
        heightfield_mesh(&field, &uv, params)
    }

    /// `chunk`'s pixels as a field of their own, and `uv` moved to where they are.
    pub(crate) fn chunk_field(
        &self,
        chunk: ChunkCoord,
        uv: &UvMap,
    ) -> Result<(HeightField, UvMap), VoxelError> {
        let [x0, y0, w, h] = self
            .chunk_rect(chunk)
            .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
        let field = HeightField::from_fn(w, h, |x, y| {
            self.field.get(i64::from(x0 + x), i64::from(y0 + y))
        });
        let uv = UvMap {
            texture: uv.texture,
            origin: [uv.origin[0] + x0, uv.origin[1] + y0],
        };
        Ok((field, uv))
    }

    /// Takes this frame's chunks ([`Self::next_rebuilds`]) and meshes them. On an error the
    /// chunks stay dirty. Chunks that hold texels refuse it, taking nothing: their texels reach
    /// the atlas only through [`Self::rebuild_lods`] (with any number of levels), so paint is
    /// never dropped.
    pub fn rebuild(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError> {
        if self.texels.is_some() {
            return Err(VoxelError::Params(
                "chunks that hold texels rebuild with rebuild_lods, which writes them".into(),
            ));
        }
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

    /// What `chunk` holds that differs from its base, heights and texels. The same state gives
    /// the same value whatever order the edits were made in; a pixel or texel put back as it
    /// was is not listed. It records the chunk size when anything is listed (VOX-11), and an
    /// unedited chunk gives the same value at every size.
    pub fn chunk_edits(&self, chunk: ChunkCoord) -> ChunkEdits {
        let [x0, y0, w, _] = self.chunk_rect(chunk).unwrap_or_default();
        let at = |i: u32| (x0 + i % w.max(1), y0 + i / w.max(1));
        let columns = self.base.get(&chunk).map_or_else(Vec::new, |bases| {
            bases
                .keys()
                .map(|&i| {
                    let (x, y) = at(i);
                    let now = self.field.get(i64::from(x), i64::from(y));
                    [i as i32, now.map_or(-1, i32::from)]
                })
                .collect()
        });
        let texels = self.texel_base.get(&chunk).map_or_else(Vec::new, |bases| {
            bases
                .keys()
                .map(|&i| {
                    let (x, y) = at(i);
                    let [r, g, b, a] = self.texel(x, y).unwrap_or_default().map(i32::from);
                    [i as i32, r, g, b, a]
                })
                .collect()
        });
        let chunk_size = if columns.is_empty() && texels.is_empty() {
            0
        } else {
            self.size as i32
        };
        ChunkEdits {
            chunk: [chunk.x as i32, chunk.y as i32],
            columns,
            texels,
            chunk_size,
        }
    }

    /// The chunks whose heights or texels differ from their base, row by row.
    pub fn edited_chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_ {
        let chunks: BTreeSet<ChunkCoord> = self
            .base
            .keys()
            .chain(self.texel_base.keys())
            .copied()
            .collect();
        chunks.into_iter()
    }

    /// Makes the chunk `edits` names hold its base with `edits` on top, as when its cell loads
    /// again: the chunk's current edits are put back first, so loading the same edits twice is
    /// loading them once. Texels are put back and laid on the same way. Refuses edits taken at
    /// another chunk size ([`VoxelError::ChunkSize`]; see [`ChunkEdits::saved_chunk_size`]), a
    /// chunk past the field, an index past the chunk, indices out of order, heights outside -1 to 65,535,
    /// channels outside 0 to 255, and texels when the chunks hold none, changing nothing.
    pub fn load_chunk_edits(&mut self, edits: &ChunkEdits) -> Result<EditReceipt, VoxelError> {
        // VOX-11: the coordinate and indices mean pixels only at the size they were taken at.
        match edits.saved_chunk_size() {
            Err(size) => {
                return Err(VoxelError::Params(format!(
                    "chunk edits for {:?} record chunk size {size}",
                    edits.chunk
                )))
            }
            Ok(Some(saved)) if saved != self.size => {
                return Err(VoxelError::ChunkSize {
                    chunk: edits.chunk,
                    saved,
                    recorded: edits.chunk_size != 0,
                    current: self.size,
                })
            }
            Ok(_) => {}
        }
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
        if !edits.texels.is_empty() && self.texels.is_none() {
            return Err(VoxelError::Params(format!(
                "chunk edits for {:?} paint texels; these chunks hold none",
                edits.chunk
            )));
        }
        let mut last = -1i64;
        for &[index, r, g, b, a] in &edits.texels {
            let index = i64::from(index);
            if index <= last || index >= area || [r, g, b, a].iter().any(|c| !(0..=255).contains(c))
            {
                return Err(VoxelError::Params(format!(
                    "chunk edits for {:?}: texel [{index}, {r}, {g}, {b}, {a}] is out of order or range",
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
        let current: Vec<(u32, [u8; 4])> = self
            .texel_base
            .get(&chunk)
            .map(|b| b.iter().map(|(&i, &v)| (i, v)).collect())
            .unwrap_or_default();
        for (index, base) in current {
            self.write_texel(x0 + index % w, y0 + index / w, base, &mut receipt);
        }
        for &[index, r, g, b, a] in &edits.texels {
            let index = index as u32;
            let rgba = [r, g, b, a].map(|c| c as u8);
            self.write_texel(x0 + index % w, y0 + index / w, rgba, &mut receipt);
        }
        Ok(receipt)
    }
}

/// The meshes of a chunked field in the renderer, one geometry per chunk that has faces.
#[derive(Debug, Default)]
pub struct ChunkGeometries {
    chunks: BTreeMap<ChunkCoord, VoxelLodGeometry>,
}

/// What [`ChunkGeometries::replace`] (or [`ChunkGeometries::replace_lods`]) changed for one
/// chunk: the geometry to draw it with now (`None` when it has no faces) and the one it
/// replaced, with its meshes, to free once no instance draws it.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "point the chunk's instance at `geometry`, then free `retired`"]
pub struct ChunkSwap {
    pub chunk: ChunkCoord,
    pub geometry: Option<GeometryId>,
    pub retired: Option<VoxelLodGeometry>,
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
    /// [`VoxelLodGeometry::remove`] on [`ChunkSwap::retired`]. On an error nothing changes.
    pub fn replace(
        &mut self,
        renderer: &mut Renderer,
        chunk: ChunkCoord,
        mesh: &MeshData,
    ) -> Result<ChunkSwap, VoxelError> {
        self.swap(renderer, chunk, &[(mesh, 0.0)])
    }

    /// As [`Self::replace`], with every level of `lods` in one geometry: the renderer draws the
    /// coarsest whose error it can afford. The geometry's sphere holds every level.
    pub fn replace_lods(
        &mut self,
        renderer: &mut Renderer,
        lods: &crate::ChunkLods,
    ) -> Result<ChunkSwap, VoxelError> {
        let levels: Vec<(&MeshData, f32)> = lods
            .meshes
            .iter()
            .zip(lods.errors.iter().copied())
            .collect();
        self.swap(renderer, lods.chunk, &levels)
    }

    fn swap(
        &mut self,
        renderer: &mut Renderer,
        chunk: ChunkCoord,
        levels: &[(&MeshData, f32)],
    ) -> Result<ChunkSwap, VoxelError> {
        if levels.first().is_none_or(|(m, _)| m.indices.is_empty()) {
            return Ok(ChunkSwap {
                chunk,
                geometry: None,
                retired: self.chunks.remove(&chunk),
            });
        }
        let new = upload_levels(renderer, levels)?;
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
