//! `euc_voxel`: pixel art as voxel meshes for the renderer.
//!
//! A [`HeightField`] gives each pixel of an image region a column height (or none). The mesher
//! ([`heightfield_mesh`]) turns it into [`MeshData`] with top faces and walls only where heights
//! differ: tops of one height merge into rectangles, and walls merge into runs along each edge,
//! so a map of tens of thousands of pixels is a few thousand quads, and faces of one plane share
//! the vertices where their UVs agree. There are no vertex colours:
//! every face has UVs into the source image ([`UvMap`]), and the [`pixel_material`] samples it
//! with nearest filtering, so a top shows its pixels exactly and a wall repeats the colour of
//! the pixel row (or column) it rises from. [`oblique_box`] stands up art drawn in the
//! top-down oblique view (a roof above the wall facing the viewer) as a box.
//!
//! [`sprite_mesh`] extrudes one frame of a sprite into an upright figure a few voxels deep, and
//! [`SpriteFrames`] uploads every frame of a sheet once, mirrored too, so a game moves a figure
//! by its instance transform and animates it by swapping geometry
//! (`GpuScene::set_geometry`).
//!
//! [`VoxelChunks`] cuts a field into chunks a game edits at run time with [`VoxelEdit`]s
//! (integer-only, with one byte encoding), and meshes again only the chunks an edit touched,
//! a budgeted number a frame; [`ChunkEdits`] is a chunk's edits as a reflected value a
//! world-partition cell delta or a save holds, and [`ChunkGeometries`] swaps rebuilt chunks'
//! meshes in the renderer. With LOD levels ([`VoxelChunks::with_lods`]) each chunk is one
//! geometry with coarse levels that close on their own, so neighbours at any two levels show no
//! crack, and an edit rebuilds every level of its chunk in one frame ([`ChunkLods`]).
//! Chunks may hold the field's texels ([`VoxelChunks::with_texels`]), which [`EditOp::Paint`]
//! and [`EditOp::Blend`] change; a painted chunk rewrites its texels and its levels' averages
//! without meshing again, and its paint persists in its [`ChunkEdits`] as its heights do.
//!
//! [`bake_field`] builds every chunk's levels and the atlas ahead of time, and
//! [`BakedVoxels`] holds them with one byte encoding (`MVXB`): the cook bakes a field
//! (`euc_voxel_bake`) and a game loads it with no meshing, getting back live chunks with
//! nothing waiting to rebuild ([`BakedVoxels::chunks`]).
//!
//! Space: one pixel is [`VoxelParams::voxel_size`] metres across, +X is to the right of the
//! image, +Z is down the image, +Y is up. A height field's pixel (0, 0) starts at the origin.

#![forbid(unsafe_code)]

mod animate;
mod atlas;
mod baked;
mod chunk;
mod chunk_lod;
mod edit;
mod figure;
mod lod;
mod material;
mod mesh;

pub use animate::{TileAnimation, TileAnimator};
pub use atlas::{Atlas, ATLAS_PADDING, DEFAULT_MAX_ATLAS_SIDE};
pub use baked::{bake_field, BakedVoxels, BAKED_MAGIC, BAKED_VERSION};
pub use chunk::{
    ChunkCoord, ChunkEdits, ChunkGeometries, ChunkParams, ChunkSwap, VoxelChunks, CHUNK_LODS,
    CHUNK_SIZE, MAX_CHUNK_LODS, REBUILD_COLUMNS, UNRECORDED_CHUNK_SIZE,
};
pub use chunk_lod::{ChunkLodAtlas, ChunkLods, LodRebuild};
pub use edit::{
    decode_edits, encode_edits, EditOp, EditReceipt, EditShape, VoxelEdit, EDITS_MAGIC,
    EDITS_VERSION, EDITS_VERSION_HEIGHTS,
};
pub use figure::{sprite_mesh, FigureParams, SpriteFrames, FIGURE_DEPTH};
pub use lod::{upload_lods, VoxelLod, VoxelLodGeometry};
pub use material::{
    pixel_instance, pixel_material, PIXEL_COLOR_FACTOR, PIXEL_EMISSIVE, PIXEL_MAP, PIXEL_MATERIAL,
    PIXEL_ROUGHNESS, PIXEL_SAMPLER,
};
pub use mesh::{append, heightfield_mesh, oblique_box, quad_count, ObliqueBox};

use euc_reflect::settings::SettingValue;
use euc_renderer::{GeometryId, MeshData, MeshHandle, RenderError, Renderer};
use thiserror::Error;

/// `voxel.merge_faces`: see [`VoxelParams::merge_faces`].
pub const MERGE_FACES: &str = "voxel.merge_faces";

/// Errors at the crate boundary.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum VoxelError {
    #[error("image: {0}")]
    Image(String),
    #[error("parameters: {0}")]
    Params(String),
    #[error("renderer: {0}")]
    Render(String),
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

impl From<RenderError> for VoxelError {
    fn from(err: RenderError) -> Self {
        VoxelError::Render(err.to_string())
    }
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

/// Where a height field's pixels are in the texture its mesh samples: pixel (x, y) is texel
/// `origin + (x, y)` of a texture of `texture` texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UvMap {
    pub texture: [u32; 2],
    pub origin: [u32; 2],
}

impl UvMap {
    /// The field covers the texture from its top-left corner.
    pub fn whole(width: u32, height: u32) -> Self {
        Self {
            texture: [width, height],
            origin: [0, 0],
        }
    }
}

/// How a height field becomes a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelParams {
    /// Metres across one pixel.
    pub voxel_size: f32,
    /// Metres per height step.
    pub step: f32,
    /// Closes each column's bottom with faces at height 0, so the mesh is watertight.
    pub bottom: bool,
    /// `voxel.merge_faces`: merges tops of one height into rectangles and walls into runs, and
    /// shares vertices between faces of one plane with the same UV. Off makes one quad per
    /// pixel face with its own four vertices, for checking a mesh.
    pub merge_faces: bool,
}

impl Default for VoxelParams {
    /// One-metre cubes, open at the bottom.
    fn default() -> Self {
        Self {
            voxel_size: 1.0,
            step: 1.0,
            bottom: false,
            merge_faces: true,
        }
    }
}

impl VoxelParams {
    /// Applies one of this module's settings. True when the key is one of them and the value
    /// fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            MERGE_FACES => value.as_bool().is_some_and(|v| {
                self.merge_faces = v;
                true
            }),
            _ => false,
        }
    }

    fn check(&self) -> Result<(), VoxelError> {
        let ok = |v: f32| v.is_finite() && v > 0.0;
        if !ok(self.voxel_size) || !ok(self.step) {
            return Err(VoxelError::Params(format!(
                "voxel size {} and step {} must be finite and above 0",
                self.voxel_size, self.step
            )));
        }
        Ok(())
    }
}

/// A mesh uploaded to the renderer, with the geometry instances draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelGeometry {
    pub mesh: MeshHandle,
    pub geometry: GeometryId,
}

impl VoxelGeometry {
    /// Frees the mesh and its geometry. Despawn the instances that draw it first.
    pub fn remove(self, renderer: &mut Renderer) {
        let meshes = renderer.scene_mut().meshes_mut();
        meshes.remove_geometry(self.geometry);
        meshes.remove(self.mesh);
    }
}

/// Uploads `mesh` to the renderer's mesh pool as a one-LOD geometry.
pub fn upload(renderer: &mut Renderer, mesh: &MeshData) -> Result<VoxelGeometry, VoxelError> {
    let device = renderer.device().clone();
    let meshes = renderer.scene_mut().meshes_mut();
    let handle = meshes.upload(&device, mesh)?;
    let geometry = match meshes.single(handle) {
        Ok(g) => g,
        Err(e) => {
            meshes.remove(handle);
            return Err(e.into());
        }
    };
    Ok(VoxelGeometry {
        mesh: handle,
        geometry,
    })
}
