//! `euc_voxel_data`: the voxel module's data model, with no renderer type, so a dedicated server
//! links it (VOX-08a).
//!
//! A [`HeightField`] gives each pixel a column height (or none). [`VoxelChunks`] cuts a field
//! into chunks a game edits at run time with [`VoxelEdit`]s (integer-only, with one byte
//! encoding, `MVED`), keeps each chunk's edits against its base as a reflected [`ChunkEdits`] a
//! world-partition cell delta or a save holds, and tracks the chunks waiting to be meshed again.
//! Chunks may hold the field's texels ([`VoxelChunks::with_texels`]), which
//! [`EditOp::Paint`] and [`EditOp::Blend`] change.
//!
//! A replicated field is cut into regions of whole chunks ([`ChunkRegion`], VOX-08b): an edit
//! is applied within each region it reaches ([`VoxelChunks::apply_within`]), a client catching up
//! on a region loads its chunk edits as one `MVCE` encoding ([`encode_chunk_edits`],
//! [`decode_chunk_edits`], a decoder for bytes from the network), and a region's base hash
//! ([`region_base_hash`]) catches a server and a client whose base fields differ. The network
//! plumbing is `euc_voxel_net`'s (VOX-08d).
//!
//! A dedicated server reads its base field from the cooked bake (`MVXB`) with [`BakedBase::read`]
//! (VOX-08c), the same reader `euc_voxel`'s baked decoder uses for the base.
//!
//! Meshing is `euc_voxel`'s: it re-exports every name here, so `euc_voxel::VoxelChunks` is this
//! crate's type, and adds the meshing methods through its `ChunkMeshing` trait. This crate
//! depends on no `euc_*` crate but `euc_reflect`.

#![forbid(unsafe_code)]

mod baked;
mod chunk;
mod edit;
mod region;

pub use baked::{
    baked_error, lod_image_sizes, read_baked_prefix, BakedBase, BakedPrefix, BAKED_FLAG_BOTTOM,
    BAKED_FLAG_MERGE, BAKED_MAGIC, BAKED_VERSION,
};
pub use chunk::{
    ChunkCoord, ChunkEdits, ChunkParams, VoxelChunks, CHUNK_LODS, CHUNK_SIZE, MAX_CHUNK_LODS,
    REBUILD_COLUMNS, UNRECORDED_CHUNK_SIZE,
};
pub use edit::{
    decode_edits, encode_edits, EditOp, EditReceipt, EditShape, VoxelEdit, EDITS_MAGIC,
    EDITS_VERSION, EDITS_VERSION_HEIGHTS,
};
pub use region::{
    decode_chunk_edits, encode_chunk_edits, fnv1a64, region_base_hash, ChunkRegion,
    CHUNK_EDITS_MAGIC, CHUNK_EDITS_MIN_BYTES, CHUNK_EDITS_VERSION, MAX_REGION_CHUNK_SIZE,
};

use thiserror::Error;

/// Errors at the crate boundary.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum VoxelError {
    #[error("image: {0}")]
    Image(String),
    #[error("parameters: {0}")]
    Params(String),
    #[error("renderer: {0}")]
    Render(String),
    /// A baked file the game's content could not give (APIPE-49): the path and why.
    #[error("content: {0}")]
    Content(String),
    /// Chunk edits taken at one `voxel.chunk_size` loaded into chunks of another (VOX-11).
    /// `recorded` is false for edits written before they recorded their size, which were taken
    /// at [`UNRECORDED_CHUNK_SIZE`].
    #[error(
        "chunk edits for {chunk:?} were saved at chunk size {saved}{}; these chunks are {current}",
        if *recorded { "" } else { " (not recorded: saved before VOX-11)" }
    )]
    ChunkSize {
        chunk: [i32; 2],
        saved: u32,
        recorded: bool,
        current: u32,
    },
}

/// A borrowed RGBA8 image, row by row.
#[derive(Clone, Copy, Debug)]
pub struct PixelImage<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}

impl<'a> PixelImage<'a> {
    /// Checks that `rgba` holds `width` by `height` pixels.
    pub fn new(width: u32, height: u32, rgba: &'a [u8]) -> Result<Self, VoxelError> {
        let need = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() != need {
            return Err(VoxelError::Image(format!(
                "{width}x{height} RGBA needs {need} bytes, got {}",
                rgba.len()
            )));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// The pixel at `x`, `y`, or clear outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Whether `region` (x, y, width, height) lies inside the image.
    fn contains(&self, region: [u32; 4]) -> bool {
        let [x, y, w, h] = region.map(u64::from);
        w > 0 && h > 0 && x + w <= u64::from(self.width) && y + h <= u64::from(self.height)
    }
}

/// Column heights, one per pixel, in height steps; `None` is a hole with no column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeightField {
    width: u32,
    height: u32,
    heights: Vec<Option<u16>>,
}

impl HeightField {
    /// A field of `width` by `height` holes.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            heights: vec![None; width as usize * height as usize],
        }
    }

    /// A field with `f(x, y)` at each pixel.
    pub fn from_fn(width: u32, height: u32, mut f: impl FnMut(u32, u32) -> Option<u16>) -> Self {
        let mut field = Self::new(width, height);
        for y in 0..height {
            for x in 0..width {
                field.heights[(y * width + x) as usize] = f(x, y);
            }
        }
        field
    }

    /// A field of `cols` by `rows` cells of `cell_w` by `cell_h` pixels, each cell one height
    /// (a tile layer's heights by tile class, for one).
    pub fn from_cells(
        cols: u32,
        rows: u32,
        cell_w: u32,
        cell_h: u32,
        mut f: impl FnMut(u32, u32) -> Option<u16>,
    ) -> Self {
        let (cw, ch) = (cell_w.max(1), cell_h.max(1));
        let cells: Vec<Option<u16>> = (0..rows)
            .flat_map(|r| (0..cols).map(move |c| (c, r)))
            .map(|(c, r)| f(c, r))
            .collect();
        Self::from_fn(cols * cw, rows * ch, |x, y| {
            cells[((y / ch) * cols + x / cw) as usize]
        })
    }

    /// `height` where `region` of `image` is at least half opaque, holes elsewhere.
    pub fn from_alpha(
        image: &PixelImage<'_>,
        region: [u32; 4],
        height: u16,
    ) -> Result<Self, VoxelError> {
        if !image.contains(region) {
            return Err(VoxelError::Image(format!(
                "region {region:?} is outside the {}x{} image",
                image.width, image.height
            )));
        }
        let [rx, ry, w, h] = region;
        Ok(Self::from_fn(w, h, |x, y| {
            (image.pixel(rx + x, ry + y)[3] >= 128).then_some(height)
        }))
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The height at `x`, `y`; `None` for a hole or outside the field.
    pub fn get(&self, x: i64, y: i64) -> Option<u16> {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return None;
        }
        self.heights[(y as u32 * self.width + x as u32) as usize]
    }

    /// Sets the height at `x`, `y`. Returns false outside the field.
    pub fn set(&mut self, x: u32, y: u32, height: Option<u16>) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        self.heights[(y * self.width + x) as usize] = height;
        true
    }
}
