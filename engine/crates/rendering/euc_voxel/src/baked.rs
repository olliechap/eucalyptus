//! Baked voxel fields (VOX-06): every chunk's meshes at every LOD level, the atlas with the
//! field's texels and each level's averages, and the heights, in one file a game loads with no
//! meshing at all.
//!
//! The cook makes the file ([`bake_field`], run by `euc_voxel_bake`'s cook step); a game decodes
//! it ([`BakedVoxels::decode`]), uploads the atlas and each chunk's levels, and gets back the
//! live [`VoxelChunks`] ([`BakedVoxels::chunks`]) with nothing waiting to rebuild, so it edits,
//! paints and persists a baked field exactly as a field it built itself.
//!
//! Layout, version 1, little-endian:
//!
//! ```text
//!  0  magic "MVXB"
//!  4  version u16
//!  6  flags u16: 1 bottom, 2 merge faces; other bits zero
//!  8  field width u32, height u32, chunk size u32, LOD levels u32
//! 24  voxel size f32, step f32
//! 32  heights: width * height u16, row by row (0 for a hole)
//!     holes: one bit per pixel, row by row, low bit first; the last byte's spare bits zero
//!     atlas: width u32, height u32, image count u32 (1 + levels),
//!            each image's x, y, width, height (u32), then width * height RGBA bytes
//!     chunk count u32 (every chunk, row by row), each:
//!        level count u8, each level: error f32, vertex count u32, index count u32,
//!        positions (3 f32), normals (3 f32), UVs (2 f32) per vertex, indices u32
//! ```
//!
//! A file has one valid encoding, and [`BakedVoxels::decode`] refuses anything else without
//! panicking.

use euc_renderer::MeshData;

use crate::chunk_lod::{ChunkLodAtlas, ChunkLods};
use crate::{Atlas, HeightField, PixelImage, UvMap, VoxelError, VoxelParams};
use crate::{ChunkCoord, ChunkMeshing, VoxelChunks, MAX_CHUNK_LODS};

/// The magic at the start of a baked field.
pub const BAKED_MAGIC: [u8; 4] = *b"MVXB";
/// The version [`BakedVoxels::encode`] writes and [`BakedVoxels::decode`] reads.
pub const BAKED_VERSION: u16 = 1;

const FLAG_BOTTOM: u16 = 1;
const FLAG_MERGE: u16 = 2;
/// Bytes a vertex takes: position, normal and UV.
const VERTEX_BYTES: usize = 32;

/// A baked voxel field: what [`bake_field`] makes and the baked file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedVoxels {
    pub field: HeightField,
    pub chunk_size: u32,
    /// Coarse levels per chunk, 0 to [`MAX_CHUNK_LODS`].
    pub lod_levels: u32,
    pub params: VoxelParams,
    /// Image 0 is the field's texels; images 1 to `lod_levels` each level's averages, of the
    /// sizes [`ChunkMeshing::lod_image_sizes`] gives. The meshes' UVs point into it.
    pub atlas: Atlas,
    /// Every chunk, row by row: its meshes (finest first) and their errors, positions relative to
    /// the chunk's corner. `texels` is empty and `fine` is `None`: the texels are in the atlas.
    pub chunks: Vec<ChunkLods>,
}

/// Bakes `field` with `image`, the field's size, as its texels, in `chunk_size`-pixel chunks with
/// `lod_levels` coarse levels: packs the atlas (the image, then one image per level), builds every
/// chunk's levels with `map`, and writes their texels into the atlas in chunk order.
///
/// `map` runs the function it is given over every chunk and returns the results in the chunks'
/// order: a serial map, or a cook step's parallel map. Each chunk is built from the field and the
/// image alone, so where it is built never changes the result.
pub fn bake_field<M>(
    field: HeightField,
    image: &PixelImage<'_>,
    chunk_size: u32,
    lod_levels: u32,
    params: &VoxelParams,
    map: M,
) -> Result<BakedVoxels, VoxelError>
where
    M: FnOnce(
        &[ChunkCoord],
        &(dyn Fn(&ChunkCoord) -> Result<ChunkLods, VoxelError> + Sync),
    ) -> Vec<Result<ChunkLods, VoxelError>>,
{
    params.check()?;
    let chunks = VoxelChunks::with_lods(field, chunk_size, lod_levels)?.with_texels(image)?;
    let sizes = chunks.lod_image_sizes();
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; *w as usize * *h as usize * 4])
        .collect();
    let mut images = vec![*image];
    for ([w, h], rgba) in sizes.iter().zip(&blanks) {
        images.push(PixelImage::new(*w, *h, rgba)?);
    }
    let (mut atlas, uvs) = Atlas::pack(&images)?;
    let levels: Vec<usize> = (1..images.len()).collect();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &levels, &chunks)?;
    let coords: Vec<ChunkCoord> = chunks.chunks().collect();
    let build = |c: &ChunkCoord| chunks.chunk_lods(*c, &atlas, &lods, params);
    let built = map(&coords, &build);
    if built.len() != coords.len() {
        return Err(VoxelError::Params(format!(
            "the map returned {} chunks for {}",
            built.len(),
            coords.len()
        )));
    }
    let mut out = Vec::with_capacity(built.len());
    for (coord, chunk) in coords.iter().zip(built) {
        let mut chunk = chunk?;
        if chunk.chunk != *coord {
            return Err(VoxelError::Params(format!(
                "the map returned chunk {:?} where {coord:?} belongs",
                chunk.chunk
            )));
        }
        chunk.write_texels(&mut atlas)?;
        chunk.texels.clear();
        chunk.fine = None;
        out.push(chunk);
    }
    let (field, size, levels) = (
        chunks.field().clone(),
        chunks.chunk_size(),
        chunks.lod_levels(),
    );
    Ok(BakedVoxels {
        field,
        chunk_size: size,
        lod_levels: levels,
        params: *params,
        atlas,
        chunks: out,
    })
}

impl BakedVoxels {
    /// The chunks of the baked field, with its levels and its texels (atlas image 0) held, and
    /// nothing waiting to rebuild: their meshes and texels are the baked ones. Upload
    /// [`Self::chunks`]'s meshes with [`crate::ChunkGeometries::replace_lods`], then edit and
    /// rebuild as with any chunked field, with [`Self::lod_atlas`].
    pub fn chunks(&self) -> Result<VoxelChunks, VoxelError> {
        let rect = self.field_rect()?;
        let texels = self.atlas.texels(rect);
        let image = PixelImage::new(rect[2], rect[3], &texels)?;
        let mut chunks =
            VoxelChunks::with_lods(self.field.clone(), self.chunk_size, self.lod_levels)?
                .with_texels(&image)?;
        chunks.clear_dirty();
        Ok(chunks)
    }

    /// Where the field's texels and each level's image are in [`Self::atlas`], for
    /// [`ChunkMeshing::rebuild_lods`] on `chunks` ([`Self::chunks`]).
    pub fn lod_atlas(&self, chunks: &VoxelChunks) -> Result<ChunkLodAtlas, VoxelError> {
        let [x, y, _, _] = self.field_rect()?;
        let field = UvMap {
            texture: [self.atlas.width, self.atlas.height],
            origin: [x, y],
        };
        let levels: Vec<usize> = (1..self.atlas.rects.len()).collect();
        ChunkLodAtlas::new(&self.atlas, field, &levels, chunks)
    }

    fn field_rect(&self) -> Result<[u32; 4], VoxelError> {
        self.atlas
            .rects
            .first()
            .copied()
            .ok_or_else(|| bad("an atlas with no image"))
    }

    /// The baked file's bytes. Refuses a field whose parts disagree (chunk or level counts, an
    /// atlas of other images, a mesh with streams a voxel mesh never has).
    pub fn encode(&self) -> Result<Vec<u8>, VoxelError> {
        self.check()?;
        let (w, h) = (self.field.width(), self.field.height());
        let mut out = Vec::new();
        out.extend(BAKED_MAGIC);
        out.extend(BAKED_VERSION.to_le_bytes());
        let mut flags = 0u16;
        if self.params.bottom {
            flags |= FLAG_BOTTOM;
        }
        if self.params.merge_faces {
            flags |= FLAG_MERGE;
        }
        out.extend(flags.to_le_bytes());
        for v in [w, h, self.chunk_size, self.lod_levels] {
            out.extend(v.to_le_bytes());
        }
        for v in [self.params.voxel_size, self.params.step] {
            out.extend(v.to_bits().to_le_bytes());
        }
        let mut holes = vec![0u8; (w as usize * h as usize).div_ceil(8)];
        for y in 0..h {
            for x in 0..w {
                let i = y as usize * w as usize + x as usize;
                let v = self.field.get(i64::from(x), i64::from(y));
                out.extend(v.unwrap_or(0).to_le_bytes());
                if v.is_none() {
                    holes[i / 8] |= 1 << (i % 8);
                }
            }
        }
        out.extend(holes);
        let atlas = &self.atlas;
        for v in [atlas.width, atlas.height, atlas.rects.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        for v in atlas.rects.iter().flatten() {
            out.extend(v.to_le_bytes());
        }
        out.extend(&atlas.rgba);
        out.extend((self.chunks.len() as u32).to_le_bytes());
        for chunk in &self.chunks {
            out.push(chunk.meshes.len() as u8);
            for (mesh, error) in chunk.meshes.iter().zip(&chunk.errors) {
                out.extend(error.to_bits().to_le_bytes());
                out.extend((mesh.positions.len() as u32).to_le_bytes());
                out.extend((mesh.indices.len() as u32).to_le_bytes());
                for v in mesh.positions.iter().chain(&mesh.normals).flatten() {
                    out.extend(v.to_bits().to_le_bytes());
                }
                for v in mesh.uvs.iter().flatten() {
                    out.extend(v.to_bits().to_le_bytes());
                }
                for i in &mesh.indices {
                    out.extend(i.to_le_bytes());
                }
            }
        }
        Ok(out)
    }

    /// Reads a baked file. Refuses a wrong magic or version, set reserved bits, a hole with a
    /// height, sizes the bytes cannot hold, chunk or level counts other than the field's, atlas
    /// images outside the atlas or of the wrong size, an index past its mesh, a float that is
    /// not finite, and trailing bytes. Never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, VoxelError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != BAKED_MAGIC {
            return Err(bad("not a baked voxel field (no MVXB magic)"));
        }
        let version = r.u16()?;
        if version != BAKED_VERSION {
            return Err(bad(&format!(
                "version {version}; this build reads {BAKED_VERSION}"
            )));
        }
        let flags = r.u16()?;
        if flags & !(FLAG_BOTTOM | FLAG_MERGE) != 0 {
            return Err(bad(&format!("unknown flags {flags:#x}")));
        }
        let (w, h, chunk_size, lod_levels) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        let params = VoxelParams {
            voxel_size: r.f32()?,
            step: r.f32()?,
            bottom: flags & FLAG_BOTTOM != 0,
            merge_faces: flags & FLAG_MERGE != 0,
        };
        params.check()?;
        if w == 0 || h == 0 {
            return Err(bad("a field with no pixels"));
        }
        if lod_levels > MAX_CHUNK_LODS {
            return Err(bad(&format!("{lod_levels} levels")));
        }
        let pixels = r.count(u64::from(w) * u64::from(h), 2)?;
        let heights = r.take(pixels * 2)?;
        let holes = r.take(pixels.div_ceil(8))?;
        if pixels % 8 != 0 && holes[holes.len() - 1] >> (pixels % 8) != 0 {
            return Err(bad("set bits past the last pixel's hole bit"));
        }
        let mut column = Vec::with_capacity(pixels);
        for i in 0..pixels {
            let v = u16::from_le_bytes([heights[2 * i], heights[2 * i + 1]]);
            if holes[i / 8] >> (i % 8) & 1 == 1 {
                if v != 0 {
                    return Err(bad("a hole with a height"));
                }
                column.push(None);
            } else {
                column.push(Some(v));
            }
        }
        let field = HeightField::from_fn(w, h, |x, y| column[y as usize * w as usize + x as usize]);
        // The chunk layout, checked as the chunks check it.
        let chunks = VoxelChunks::with_lods(field, chunk_size, lod_levels)?;

        let (aw, ah) = (r.u32()?, r.u32()?);
        let images = r.u32()?;
        if aw == 0 || ah == 0 {
            return Err(bad("an empty atlas"));
        }
        if u64::from(images) != 1 + u64::from(lod_levels) {
            return Err(bad(&format!(
                "{images} atlas images for {lod_levels} levels"
            )));
        }
        let mut sizes = vec![[w, h]];
        sizes.extend(chunks.lod_image_sizes());
        let mut rects = Vec::with_capacity(sizes.len());
        for size in &sizes {
            let rect = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
            let inside = u64::from(rect[0]) + u64::from(rect[2]) <= u64::from(aw)
                && u64::from(rect[1]) + u64::from(rect[3]) <= u64::from(ah);
            if [rect[2], rect[3]] != *size || !inside {
                return Err(bad(&format!(
                    "atlas image {rect:?} is not a {size:?} image inside the {aw}x{ah} atlas"
                )));
            }
            rects.push(rect);
        }
        let texels = r.count(u64::from(aw) * u64::from(ah), 4)?;
        let rgba = r.take(texels * 4)?.to_vec();
        let atlas = Atlas {
            width: aw,
            height: ah,
            rgba,
            rects,
        };

        let count = r.u32()?;
        let coords: Vec<ChunkCoord> = chunks.chunks().collect();
        if count as usize != coords.len() {
            return Err(bad(&format!(
                "{count} chunks; the field has {}",
                coords.len()
            )));
        }
        let mut baked = Vec::with_capacity(coords.len());
        for coord in coords {
            let levels = usize::from(r.u8()?);
            let most = 1 + chunks.chunk_blocks(coord).len();
            if levels == 0 || levels > most {
                return Err(bad(&format!(
                    "chunk {coord:?} has {levels} levels; it can have 1 to {most}"
                )));
            }
            let mut lods = ChunkLods {
                chunk: coord,
                meshes: Vec::with_capacity(levels),
                errors: Vec::with_capacity(levels),
                texels: Vec::new(),
                fine: None,
            };
            for level in 0..levels {
                let error = r.f32()?;
                if (level == 0 && error.to_bits() != 0) || error < 0.0 {
                    return Err(bad(&format!(
                        "chunk {coord:?} level {level} has error {error}"
                    )));
                }
                lods.errors.push(error);
                lods.meshes.push(r.mesh()?);
            }
            baked.push(lods);
        }
        if r.at != bytes.len() {
            return Err(bad(&format!(
                "{} bytes after the last chunk",
                bytes.len() - r.at
            )));
        }
        Ok(Self {
            field: chunks.field().clone(),
            chunk_size,
            lod_levels,
            params,
            atlas,
            chunks: baked,
        })
    }

    /// What [`Self::encode`] refuses.
    fn check(&self) -> Result<(), VoxelError> {
        self.params.check()?;
        let chunks = VoxelChunks::with_lods(self.field.clone(), self.chunk_size, self.lod_levels)?;
        let mut sizes = vec![[self.field.width(), self.field.height()]];
        sizes.extend(chunks.lod_image_sizes());
        let atlas = &self.atlas;
        let need = atlas.width as usize * atlas.height as usize * 4;
        if atlas.width == 0 || atlas.height == 0 || atlas.rgba.len() != need {
            return Err(bad("an atlas whose texels are not its size"));
        }
        if atlas.rects.len() != sizes.len()
            || atlas.rects.iter().zip(&sizes).any(|(r, s)| {
                [r[2], r[3]] != *s
                    || u64::from(r[0]) + u64::from(r[2]) > u64::from(atlas.width)
                    || u64::from(r[1]) + u64::from(r[3]) > u64::from(atlas.height)
            })
        {
            return Err(bad(
                "the atlas must hold the field's image, then each level's, inside it",
            ));
        }
        let coords: Vec<ChunkCoord> = chunks.chunks().collect();
        if self.chunks.len() != coords.len() {
            return Err(bad("a baked field holds every chunk, row by row"));
        }
        for (lods, coord) in self.chunks.iter().zip(coords) {
            let most = 1 + chunks.chunk_blocks(coord).len();
            let n = lods.meshes.len();
            if lods.chunk != coord || n == 0 || n > most || lods.errors.len() != n {
                return Err(bad(&format!("chunk {coord:?}: wrong place or level count")));
            }
            if lods.errors[0].to_bits() != 0
                || lods.errors.iter().any(|e| !e.is_finite() || *e < 0.0)
            {
                return Err(bad(&format!("chunk {coord:?}: bad errors")));
            }
            for mesh in &lods.meshes {
                check_mesh(mesh)?;
            }
        }
        Ok(())
    }
}

/// A voxel mesh has positions, normals, UVs and a triangle list, nothing else.
fn check_mesh(mesh: &MeshData) -> Result<(), VoxelError> {
    let n = mesh.positions.len();
    let extra = !mesh.uv1.is_empty()
        || !mesh.tangents.is_empty()
        || !mesh.joints.is_empty()
        || !mesh.weights.is_empty()
        || !mesh.colors.is_empty()
        || !mesh.submeshes.is_empty();
    if extra || mesh.normals.len() != n || mesh.uvs.len() != n {
        return Err(bad(
            "a voxel mesh holds positions, normals and UVs only, one each a vertex",
        ));
    }
    if u32::try_from(n).is_err() || !mesh.indices.len().is_multiple_of(3) {
        return Err(bad("a mesh's indices are not a triangle list"));
    }
    if mesh.indices.iter().any(|&i| i as usize >= n) {
        return Err(bad("an index past the mesh's last vertex"));
    }
    let floats = mesh
        .positions
        .iter()
        .chain(&mesh.normals)
        .flatten()
        .chain(mesh.uvs.iter().flatten());
    if floats.into_iter().any(|v| !v.is_finite()) {
        return Err(bad("a mesh float that is not finite"));
    }
    Ok(())
}

fn bad(why: &str) -> VoxelError {
    VoxelError::Params(format!("baked voxel field: {why}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], VoxelError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| bad("the bytes end part way"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    /// `count` items of `size` bytes each, refused when the bytes left cannot hold them, so a
    /// damaged count never allocates.
    fn count(&self, count: u64, size: u64) -> Result<usize, VoxelError> {
        let left = (self.bytes.len() - self.at) as u64;
        if count.checked_mul(size).is_none_or(|need| need > left) {
            return Err(bad(&format!("{count} items cannot fit in {left} bytes")));
        }
        Ok(count as usize)
    }

    fn u8(&mut self) -> Result<u8, VoxelError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, VoxelError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, VoxelError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, VoxelError> {
        let v = f32::from_bits(self.u32()?);
        if !v.is_finite() {
            return Err(bad("a float that is not finite"));
        }
        Ok(v)
    }

    fn f32s<const N: usize>(&mut self, n: usize) -> Result<Vec<[f32; N]>, VoxelError> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let mut v = [0.0; N];
            for x in &mut v {
                *x = self.f32()?;
            }
            out.push(v);
        }
        Ok(out)
    }

    fn mesh(&mut self) -> Result<MeshData, VoxelError> {
        let vertices = self.u32()?;
        let indices = self.u32()?;
        let total = u64::from(vertices) * VERTEX_BYTES as u64 + u64::from(indices) * 4;
        self.count(total, 1)?;
        if !indices.is_multiple_of(3) {
            return Err(bad("a mesh's indices are not a triangle list"));
        }
        let (n, m) = (vertices as usize, indices as usize);
        let positions = self.f32s::<3>(n)?;
        let normals = self.f32s::<3>(n)?;
        let uvs = self.f32s::<2>(n)?;
        let mut list = Vec::with_capacity(m);
        for _ in 0..m {
            let i = self.u32()?;
            if i >= vertices {
                return Err(bad("an index past the mesh's last vertex"));
            }
            list.push(i);
        }
        Ok(MeshData {
            positions,
            normals,
            uvs,
            indices: list,
            ..MeshData::default()
        })
    }
}
