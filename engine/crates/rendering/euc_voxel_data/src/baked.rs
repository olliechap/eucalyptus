//! The base of a baked voxel field (`MVXB`, VOX-06) read without its meshes (VOX-08c): the
//! heights, the meshing parameters and the field's texels, so a dedicated server starts from the
//! same cooked file the clients load.
//!
//! `euc_voxel`'s `BakedVoxels::decode` reads a file's base with [`read_baked_prefix`] and then
//! its chunks' meshes, so there is one parser for the base, not two. The layout is in
//! `euc_voxel`'s `baked` module.

use crate::{HeightField, PixelImage, VoxelChunks, VoxelError, MAX_CHUNK_LODS};

/// The magic at the start of a baked field.
pub const BAKED_MAGIC: [u8; 4] = *b"MVXB";
/// The version a baked field's writer writes and its readers read.
pub const BAKED_VERSION: u16 = 1;

/// Flag bit: each column's bottom is closed.
#[doc(hidden)]
pub const BAKED_FLAG_BOTTOM: u16 = 1;
/// Flag bit: faces are merged.
#[doc(hidden)]
pub const BAKED_FLAG_MERGE: u16 = 2;

/// A baked field's base: what a server needs from the cooked file, with no mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedBase {
    pub field: HeightField,
    pub chunk_size: u32,
    /// Coarse levels per chunk, 0 to [`MAX_CHUNK_LODS`].
    pub lod_levels: u32,
    /// Metres across one pixel.
    pub voxel_size: f32,
    /// Metres per height step.
    pub step: f32,
    /// Each column's bottom is closed.
    pub bottom: bool,
    /// Faces of one height are merged.
    pub merge_faces: bool,
    /// The field's texels (the atlas's image 0), RGBA8 row by row, the field's size.
    pub texels: Vec<u8>,
}

impl BakedBase {
    /// Reads a baked file's base. Refuses what `BakedVoxels::decode` refuses in the base (a wrong
    /// magic or version, set reserved bits, a hole with a height, sizes the bytes cannot hold,
    /// atlas images outside the atlas or of the wrong size); the chunks' meshes after it are not
    /// read, so damaged meshes are the clients' decode's to refuse. Never panics.
    pub fn read(bytes: &[u8]) -> Result<Self, VoxelError> {
        Ok(read_baked_prefix(bytes)?.into_base())
    }

    /// The field's texels as an image.
    pub fn image(&self) -> Result<PixelImage<'_>, VoxelError> {
        PixelImage::new(self.field.width(), self.field.height(), &self.texels)
    }

    /// The live chunks of the base, its texels held and nothing waiting to rebuild: the same
    /// chunks `BakedVoxels::chunks` gives a client from the same file.
    pub fn chunks(&self) -> Result<VoxelChunks, VoxelError> {
        let mut chunks =
            VoxelChunks::with_lods(self.field.clone(), self.chunk_size, self.lod_levels)?
                .with_texels(&self.image()?)?;
        chunks.clear_dirty();
        Ok(chunks)
    }
}

/// The sizes of each coarse level's image for a `width` by `height` field with `levels` levels:
/// level `k` divides each side by `2^k`, rounding up.
#[doc(hidden)]
pub fn lod_image_sizes(width: u32, height: u32, levels: u32) -> Vec<[u32; 2]> {
    (1..=levels)
        .map(|k| [width.div_ceil(1 << k), height.div_ceil(1 << k)])
        .collect()
}

/// A baked file up to its chunks: the base, the whole atlas, and where the chunks start.
/// `euc_voxel`'s decoder reads the rest.
#[doc(hidden)]
pub struct BakedPrefix {
    /// The field cut into its chunks, checked as the chunks check their layout.
    pub chunks: VoxelChunks,
    pub chunk_size: u32,
    pub lod_levels: u32,
    pub voxel_size: f32,
    pub step: f32,
    pub bottom: bool,
    pub merge_faces: bool,
    pub atlas_width: u32,
    pub atlas_height: u32,
    /// The field's image, then each level's: x, y, width, height.
    pub rects: Vec<[u32; 4]>,
    pub rgba: Vec<u8>,
    /// The byte offset of the chunk count.
    pub chunks_at: usize,
}

impl BakedPrefix {
    fn into_base(self) -> BakedBase {
        let [x, y, w, h] = self.rects[0];
        let mut texels = Vec::with_capacity(w as usize * h as usize * 4);
        for row in y..y + h {
            let start = (row as usize * self.atlas_width as usize + x as usize) * 4;
            texels.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
        }
        BakedBase {
            field: self.chunks.field().clone(),
            chunk_size: self.chunk_size,
            lod_levels: self.lod_levels,
            voxel_size: self.voxel_size,
            step: self.step,
            bottom: self.bottom,
            merge_faces: self.merge_faces,
            texels,
        }
    }
}

/// Reads a baked file up to its chunks, checking all of it as `BakedVoxels::decode` does.
#[doc(hidden)]
pub fn read_baked_prefix(bytes: &[u8]) -> Result<BakedPrefix, VoxelError> {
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
    if flags & !(BAKED_FLAG_BOTTOM | BAKED_FLAG_MERGE) != 0 {
        return Err(bad(&format!("unknown flags {flags:#x}")));
    }
    let (w, h, chunk_size, lod_levels) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let (voxel_size, step) = (r.f32()?, r.f32()?);
    // The meshing parameters' own check (`VoxelParams`).
    if voxel_size <= 0.0 || step <= 0.0 {
        return Err(VoxelError::Params(format!(
            "voxel size {voxel_size} and step {step} must be finite and above 0"
        )));
    }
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
    sizes.extend(lod_image_sizes(w, h, lod_levels));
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
    Ok(BakedPrefix {
        chunks,
        chunk_size,
        lod_levels,
        voxel_size,
        step,
        bottom: flags & BAKED_FLAG_BOTTOM != 0,
        merge_faces: flags & BAKED_FLAG_MERGE != 0,
        atlas_width: aw,
        atlas_height: ah,
        rects,
        rgba,
        chunks_at: r.at,
    })
}

/// A baked-field refusal, with the message prefix every `MVXB` reader uses.
#[doc(hidden)]
pub fn baked_error(why: &str) -> VoxelError {
    VoxelError::Params(format!("baked voxel field: {why}"))
}

fn bad(why: &str) -> VoxelError {
    baked_error(why)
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
}
