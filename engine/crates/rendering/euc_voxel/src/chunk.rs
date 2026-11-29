//! The renderer side of chunked height fields: each rebuilt chunk's geometry, swapped in the
//! renderer. The chunks themselves (`VoxelChunks`, `ChunkEdits`) are `euc_voxel_data`'s, and
//! their meshing is [`crate::ChunkMeshing`] (VOX-08a).

use std::collections::BTreeMap;

use euc_renderer::{GeometryId, MeshData, Renderer};

use crate::lod::upload_levels;
use crate::{ChunkCoord, VoxelError, VoxelLodGeometry};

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
