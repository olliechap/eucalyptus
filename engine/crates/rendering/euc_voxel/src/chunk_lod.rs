//! Distance LODs for chunked, edited fields (VOX-07).
//!
//! A chunk with levels is one renderer geometry: its own pixels meshed alone (level 0) and
//! [`VoxelLod`]s of them at blocks of 2, 4 and 8 pixels, coarser in turn. The renderer picks each
//! instance's level on the GPU from its distance alone, so two neighbouring chunks may draw at
//! any two levels. Every level therefore closes on its own: meshed as if everything outside the
//! chunk were a hole, it stands a wall from its column tops down to 0 on each side, facing out.
//! Wherever one chunk's side stands above its neighbour's, that wall covers the gap, so no crack
//! shows whatever the pair; where they stand level, the two walls face away from each other on
//! one plane and are hidden. A chunk's meshes then read its own pixels only, so an edit dirties
//! one chunk and all its levels are rebuilt together.
//!
//! Each level's colours are the average of the fine texels under its blocks, read from the
//! atlas where the field's [`UvMap`] places them, and written into one image per level that the
//! game packs into the same atlas ([`ChunkLodAtlas`]), so every level draws with one material.
//!
//! When the chunks hold the field's texels (VOX-09), the levels average those instead, and every
//! rebuild of a chunk also writes its fine texels into the field's atlas image. A chunk whose
//! texels alone were painted is rebuilt without meshing: its fine texels and every level's
//! averages are rewritten in the frame that takes it.

use euc_renderer::MeshData;

use crate::chunk::{ChunkCoord, VoxelChunks};
use crate::{Atlas, UvMap, VoxelError, VoxelLod, VoxelParams};

/// Where a chunked field's texels and its level images are in an [`Atlas`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkLodAtlas {
    field: UvMap,
    /// The atlas image that is exactly the field, where held texels are written.
    field_image: Option<usize>,
    /// Per coarse level, coarser in turn: the atlas image and where it is.
    levels: Vec<(usize, UvMap)>,
}

impl ChunkLodAtlas {
    /// The field's pixels are where `field` places them in `atlas`, and level k + 1's image is
    /// atlas image `levels[k]`, of the size [`VoxelChunks::lod_image_sizes`] gives. Refuses a
    /// `field` outside the atlas, a level count other than the chunks', and an image missing or
    /// of another size.
    pub fn new(
        atlas: &Atlas,
        field: UvMap,
        levels: &[usize],
        chunks: &VoxelChunks,
    ) -> Result<Self, VoxelError> {
        let (w, h) = (chunks.field().width(), chunks.field().height());
        let fits = u64::from(field.origin[0]) + u64::from(w) <= u64::from(atlas.width)
            && u64::from(field.origin[1]) + u64::from(h) <= u64::from(atlas.height);
        if field.texture != [atlas.width, atlas.height] || !fits {
            return Err(VoxelError::Image(format!(
                "the {w}x{h} field at {:?} of a {:?} texture is not inside the {}x{} atlas",
                field.origin, field.texture, atlas.width, atlas.height
            )));
        }
        let sizes = chunks.lod_image_sizes();
        if levels.len() != sizes.len() {
            return Err(VoxelError::Params(format!(
                "the chunks have {} levels; got {} level images",
                sizes.len(),
                levels.len()
            )));
        }
        let mut placed = Vec::with_capacity(levels.len());
        for (k, (&index, size)) in levels.iter().zip(&sizes).enumerate() {
            match atlas.rects.get(index) {
                Some(&[x, y, iw, ih]) if [iw, ih] == *size => placed.push((
                    index,
                    UvMap {
                        texture: [atlas.width, atlas.height],
                        origin: [x, y],
                    },
                )),
                other => {
                    return Err(VoxelError::Image(format!(
                        "level {} needs a {size:?} image; atlas image {index} is {other:?}",
                        k + 1
                    )))
                }
            }
        }
        let field_image = atlas
            .rects
            .iter()
            .position(|r| *r == [field.origin[0], field.origin[1], w, h]);
        Ok(Self {
            field,
            field_image,
            levels: placed,
        })
    }

    /// The atlas image that is exactly the field, if one is: chunks that hold texels write
    /// their fine texels there, and need one.
    pub fn field_image(&self) -> Option<usize> {
        self.field_image
    }

    /// Where the field's pixels are.
    pub fn field_uv(&self) -> UvMap {
        self.field
    }

    /// Where coarse level `level` (1 for the first) is, and its atlas image.
    pub fn level(&self, level: u32) -> Option<(usize, UvMap)> {
        let k = usize::try_from(level).ok()?.checked_sub(1)?;
        self.levels.get(k).copied()
    }
}

/// One chunk's meshes, finest first, ready for [`crate::ChunkGeometries::replace_lods`], and its
/// level texels for the atlas.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkLods {
    pub chunk: ChunkCoord,
    /// Level 0 (the chunk's pixels) then each coarse level, positions relative to the chunk's
    /// corner. The list stops before the first level with no faces; a chunk of holes has one
    /// empty mesh.
    pub meshes: Vec<MeshData>,
    /// Each mesh's geometric error in metres: 0, then half a block per coarse level.
    pub errors: Vec<f32>,
    /// Per coarse level: its atlas image, the rectangle in that image, and the RGBA texels.
    pub texels: Vec<(usize, [u32; 4], Vec<u8>)>,
    /// When the chunks hold texels: the field's atlas image, the chunk's rectangle in it and
    /// its RGBA texels, written before the levels.
    pub fine: Option<(usize, [u32; 4], Vec<u8>)>,
}

impl ChunkLods {
    /// Writes the level texels into `atlas` and returns the rectangles to upload
    /// ([`Atlas::upload_rects`]).
    pub fn write_texels(&self, atlas: &mut Atlas) -> Result<Vec<[u32; 4]>, VoxelError> {
        self.fine
            .iter()
            .chain(&self.texels)
            .map(|(index, rect, rgba)| atlas.write_region(*index, *rect, rgba))
            .collect()
    }
}

/// What [`VoxelChunks::rebuild_lods`] made in one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodRebuild {
    /// Every level of each chunk meshed again, in the order the queue took them.
    pub chunks: Vec<ChunkLods>,
    /// Chunks whose texels alone were rewritten (fine texels and every level's averages),
    /// in the order the queue took them; their geometry is unchanged.
    pub painted: Vec<ChunkCoord>,
    /// The atlas rectangles the level texels went to, padding included, to upload.
    pub rects: Vec<[u32; 4]>,
}

impl VoxelChunks {
    /// The size of each coarse level's image, coarser in turn: the field's sides divided by the
    /// level's block, rounded up. Pack images of these sizes (their contents do not matter)
    /// into the atlas that holds the field's pixels and name them in a [`ChunkLodAtlas`].
    pub fn lod_image_sizes(&self) -> Vec<[u32; 2]> {
        let (w, h) = (self.field().width(), self.field().height());
        (1..=self.lod_levels())
            .map(|k| [w.div_ceil(1 << k), h.div_ceil(1 << k)])
            .collect()
    }

    /// Every level of `chunk`: [`Self::chunk_mesh`] at error 0, then each coarse level its sides
    /// divide by ([`Self::chunk_blocks`]), its colours averaged from the fine texels: the held
    /// texels ([`Self::with_texels`]), which also fill [`ChunkLods::fine`], or else those `lods`
    /// places in `atlas`. Reads only, so chunks can be built on several threads.
    pub fn chunk_lods(
        &self,
        chunk: ChunkCoord,
        atlas: &Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
    ) -> Result<ChunkLods, VoxelError> {
        self.build_lods(chunk, atlas, lods, params, true)
    }

    /// [`Self::chunk_lods`], with no meshes when `mesh` is false (a texel rebuild).
    fn build_lods(
        &self,
        chunk: ChunkCoord,
        atlas: &Atlas,
        lods: &ChunkLodAtlas,
        params: &VoxelParams,
        mesh: bool,
    ) -> Result<ChunkLods, VoxelError> {
        let mut out = ChunkLods {
            chunk,
            meshes: vec![],
            errors: vec![],
            texels: vec![],
            fine: None,
        };
        let [x0, y0, w, h] = self
            .chunk_rect(chunk)
            .ok_or_else(|| VoxelError::Params(format!("no chunk {chunk:?}")))?;
        let held = self.texels();
        if let Some(texels) = &held {
            let index = lods.field_image.ok_or_else(|| {
                VoxelError::Image(
                    "chunks that hold texels need a field that is exactly one atlas image".into(),
                )
            })?;
            let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
            for y in y0..y0 + h {
                let start = (y as usize * texels.width as usize + x0 as usize) * 4;
                rgba.extend_from_slice(&texels.rgba[start..start + w as usize * 4]);
            }
            out.fine = Some((index, [x0, y0, w, h], rgba));
        }
        let mut faces = mesh;
        if mesh {
            let fine = self.chunk_mesh(chunk, &lods.field, params)?;
            faces = !fine.indices.is_empty();
            out.meshes.push(fine);
            out.errors.push(0.0);
        }
        let blocks = self.chunk_blocks(chunk);
        if blocks.is_empty() {
            return Ok(out);
        }
        let (field, field_uv) = self.chunk_field(chunk, &lods.field)?;
        // The colours' source: the held texels where the chunks hold them, else the atlas.
        let (image, uv) = match held {
            Some(texels) => (
                texels,
                UvMap {
                    texture: [texels.width, texels.height],
                    origin: [x0, y0],
                },
            ),
            None => (atlas.image(), field_uv),
        };
        for (k, &block) in blocks.iter().enumerate() {
            let (index, level_uv) =
                lods.levels.get(k).copied().ok_or_else(|| {
                    VoxelError::Params(format!("no atlas image for level {}", k + 1))
                })?;
            let lod = VoxelLod::build(&field, &image, &uv, block)?;
            let rect = [x0 / block, y0 / block, w / block, h / block];
            if faces {
                let at = UvMap {
                    texture: level_uv.texture,
                    origin: [level_uv.origin[0] + rect[0], level_uv.origin[1] + rect[1]],
                };
                let mesh = lod.mesh(&at, params)?;
                // A level with no faces ends the list: the renderer keeps drawing the finer one.
                faces = !mesh.indices.is_empty();
                if faces {
                    out.meshes.push(mesh);
                    out.errors.push(lod.error(params.voxel_size));
                }
            }
            out.texels.push((index, rect, lod.rgba));
        }
        Ok(out)
    }

    /// Takes this frame's chunks ([`Self::next_rebuilds`]: a chunk to mesh charged every
    /// level's columns, a painted one its pixels), builds every level of each chunk to mesh and
    /// writes their texels into `atlas`, and for a chunk waiting only for its texels rewrites its
    /// fine texels and every level's averages without meshing it. With held texels every chunk
    /// taken writes its fine texels too. On an error the chunks stay dirty.
    pub fn rebuild_lods(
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
            let built = self
                .build_lods(chunk, atlas, lods, params, mesh)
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
