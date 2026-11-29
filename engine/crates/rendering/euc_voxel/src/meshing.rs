//! Meshing chunked height fields (VOX-05, VOX-07), as a trait on `euc_voxel_data`'s
//! [`VoxelChunks`].
//!
//! The chunks, their edits and their dirty set are render-free data a dedicated server links
//! (`euc_voxel_data`, VOX-08a); turning a chunk into [`MeshData`] needs the renderer, so it is
//! here. `VoxelChunks` is that crate's type, re-exported, so its meshing methods cannot be
//! inherent ones of this crate: they are [`ChunkMeshing`]'s. Bring the trait into scope
//! (`use euc_voxel::ChunkMeshing`) to call them; the calls read as before.

use euc_renderer::MeshData;

use crate::chunk_lod::{build_lods, ChunkLodAtlas, ChunkLods, LodRebuild};
use crate::mesh::{heightfield_mesh, window_mesh};
use crate::{Atlas, ChunkCoord, HeightField, UvMap, VoxelChunks, VoxelError, VoxelParams};

/// The meshing of chunked height fields, implemented for [`VoxelChunks`].
pub trait ChunkMeshing {
    /// The mesh of `chunk`, positions relative to its corner ([`VoxelChunks::chunk_rect`]):
    /// draw it at `corner * params.voxel_size`. UVs follow `uv` for the whole field. Without
    /// levels it has the walls the chunk owns; with levels it is the chunk's own pixels meshed
    /// alone, closed on every side.
    fn chunk_mesh(
        &self,
        chunk: ChunkCoord,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<MeshData, VoxelError>;

    /// Takes this frame's chunks ([`VoxelChunks::next_rebuilds`]) and meshes them. On an error
    /// the chunks stay dirty. Chunks that hold texels refuse it, taking nothing: their texels
    /// reach the atlas only through [`Self::rebuild_lods`] (with any number of levels), so paint
    /// is never dropped.
    fn rebuild(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError>;

    /// The size of each coarse level's image, coarser in turn: the field's sides divided by the
    /// level's block, rounded up. Pack images of these sizes (their contents do not matter)
    /// into the atlas that holds the field's pixels and name them in a [`ChunkLodAtlas`].
    fn lod_image_sizes(&self) -> Vec<[u32; 2]>;

    /// Every level of `chunk`: [`Self::chunk_mesh`] at error 0, then each coarse level its sides
    /// divide by ([`VoxelChunks::chunk_blocks`]), its colours averaged from the fine texels: the
    /// held texels ([`VoxelChunks::with_texels`]), which also fill [`ChunkLods::fine`], or else
    /// those `lods` places in `atlas`. Reads only, so chunks can be built on several threads.
    fn chunk_lods(
        &self,
        chunk: ChunkCoord,
        atlas: &Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
    ) -> Result<ChunkLods, VoxelError>;

    /// Takes this frame's chunks ([`VoxelChunks::next_rebuilds`]: a chunk to mesh charged every
    /// level's columns, a painted one its pixels), builds every level of each chunk to mesh and
    /// writes their texels into `atlas`, and for a chunk waiting only for its texels rewrites its
    /// fine texels and every level's averages without meshing it. With held texels every chunk
    /// taken writes its fine texels too. On an error the chunks stay dirty.
    fn rebuild_lods(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        atlas: &mut Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
    ) -> Result<LodRebuild, VoxelError>;
}

impl ChunkMeshing for VoxelChunks {
    fn chunk_mesh(
        &self,
        chunk: ChunkCoord,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<MeshData, VoxelError> {
        let rect = self
            .chunk_rect(chunk)
            .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
        if self.lod_levels() == 0 {
            return window_mesh(self.field(), rect, uv, params);
        }
        let (field, uv) = chunk_field(self, chunk, uv)?;
        heightfield_mesh(&field, &uv, params)
    }

    fn rebuild(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        uv: &UvMap,
        params: &VoxelParams,
    ) -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError> {
        if self.texels().is_some() {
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
                    // Without held texels no chunk waits for its texels only, so every chunk
                    // taken goes back to waiting for its meshes, as it was.
                    for chunk in chunks {
                        self.mark_dirty(chunk);
                    }
                    return Err(err);
                }
            }
        }
        Ok(out)
    }

    fn lod_image_sizes(&self) -> Vec<[u32; 2]> {
        let (w, h) = (self.field().width(), self.field().height());
        (1..=self.lod_levels())
            .map(|k| [w.div_ceil(1 << k), h.div_ceil(1 << k)])
            .collect()
    }

    fn chunk_lods(
        &self,
        chunk: ChunkCoord,
        atlas: &Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
    ) -> Result<ChunkLods, VoxelError> {
        build_lods(self, chunk, atlas, lods, params, true)
    }

    fn rebuild_lods(
        &mut self,
        columns: u32,
        focus: Option<[u32; 2]>,
        atlas: &mut Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
    ) -> Result<LodRebuild, VoxelError> {
        let taken = self.take_rebuilds(columns, focus);
        let mut out = LodRebuild::default();
        for &(chunk, mesh) in &taken {
            let built = build_lods(self, chunk, atlas, lods, params, mesh)
                .and_then(|built| built.write_texels(atlas).map(|rects| (built, rects)));
            match built {
                Ok((built, rects)) => {
                    out.rects.extend(rects);
                    if mesh {
                        out.chunks.push(built);
                    } else {
                        out.painted.push(chunk);
                    }
                }
                Err(err) => {
                    self.untake(&taken);
                    return Err(err);
                }
            }
        }
        Ok(out)
    }
}

/// `chunk`'s pixels as a field of their own, and `uv` moved to where they are.
pub(crate) fn chunk_field(
    chunks: &VoxelChunks,
    chunk: ChunkCoord,
    uv: &UvMap,
) -> Result<(HeightField, UvMap), VoxelError> {
    let [x0, y0, w, h] = chunks
        .chunk_rect(chunk)
        .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
    let field = HeightField::from_fn(w, h, |x, y| {
        chunks.field().get(i64::from(x0 + x), i64::from(y0 + y))
    });
    let uv = UvMap {
        texture: uv.texture,
        origin: [uv.origin[0] + x0, uv.origin[1] + y0],
    };
    Ok((field, uv))
}
