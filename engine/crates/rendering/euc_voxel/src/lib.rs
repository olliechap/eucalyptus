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
//! a budgeted number a frame ([`ChunkMeshing`]); [`ChunkEdits`] is a chunk's edits as a reflected value a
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
//! The data model (the height field, the chunks, the edits and their encoding) is
//! `euc_voxel_data`'s, with no renderer type, so a dedicated server links it (VOX-08a). This
//! crate re-exports every name of it, so they are the same types here, and adds the meshing:
//! the chunks' meshing methods are [`ChunkMeshing`]'s, which a caller brings into scope.
//!
//! Space: one pixel is [`VoxelParams::voxel_size`] metres across, +X is to the right of the
//! image, +Z is down the image, +Y is up. A height field's pixel (0, 0) starts at the origin.

#![forbid(unsafe_code)]

mod animate;
mod atlas;
mod baked;
mod chunk;
mod chunk_lod;
mod figure;
mod lod;
mod material;
mod mesh;
mod meshing;

pub use animate::{TileAnimation, TileAnimator};
pub use atlas::{Atlas, ATLAS_PADDING, DEFAULT_MAX_ATLAS_SIDE};
pub use baked::{bake_field, BakedVoxels, BAKED_MAGIC, BAKED_VERSION};
pub use chunk::{ChunkGeometries, ChunkSwap};
pub use chunk_lod::{ChunkLodAtlas, ChunkLods, LodRebuild};
// The voxel data model is `euc_voxel_data`'s, which a dedicated server links (VOX-08a). Every
// name is re-exported, so `euc_voxel::VoxelChunks` and the rest are the same types as before.
pub use euc_voxel_data::{
    decode_chunk_edits, decode_edits, encode_chunk_edits, encode_edits, fnv1a64, region_base_hash,
    BakedBase, ChunkCoord, ChunkEdits, ChunkParams, ChunkRegion, EditOp, EditReceipt, EditShape,
    HeightField, PixelImage, VoxelChunks, VoxelEdit, VoxelError, CHUNK_EDITS_MAGIC,
    CHUNK_EDITS_VERSION, CHUNK_LODS, CHUNK_SIZE, EDITS_MAGIC, EDITS_VERSION, EDITS_VERSION_HEIGHTS,
    MAX_CHUNK_LODS, MAX_REGION_CHUNK_SIZE, REBUILD_COLUMNS, UNRECORDED_CHUNK_SIZE,
};
pub use figure::{sprite_mesh, FigureParams, SpriteFrames, FIGURE_DEPTH};
pub use lod::{upload_lods, VoxelLod, VoxelLodGeometry};
pub use material::{
    pixel_instance, pixel_material, PIXEL_COLOR_FACTOR, PIXEL_EMISSIVE, PIXEL_MAP, PIXEL_MATERIAL,
    PIXEL_ROUGHNESS, PIXEL_SAMPLER,
};
pub use mesh::{append, heightfield_mesh, oblique_box, quad_count, ObliqueBox};
pub use meshing::ChunkMeshing;

use euc_reflect::settings::SettingValue;
use euc_renderer::{GeometryId, MeshData, MeshHandle, RenderError, Renderer};

/// `voxel.merge_faces`: see [`VoxelParams::merge_faces`].
pub const MERGE_FACES: &str = "voxel.merge_faces";

/// Converts a renderer error into this module's error. `VoxelError` is `euc_voxel_data`'s, so
/// `From<RenderError>` cannot be written here (the orphan rule); the sites that upload call this.
pub(crate) fn render_err(err: RenderError) -> VoxelError {
    VoxelError::Render(err.to_string())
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
    let handle = meshes.upload(&device, mesh).map_err(render_err)?;
    let geometry = match meshes.single(handle) {
        Ok(g) => g,
        Err(e) => {
            meshes.remove(handle);
            return Err(render_err(e));
        }
    };
    Ok(VoxelGeometry {
        mesh: handle,
        geometry,
    })
}
