//! Mesh distance fields (lighting spec, "Data formats and schemas"; LGT-08): the signed distance
//! to a mesh's surface, in the mesh's own space, cooked by `euc_lighting_bake`'s
//! `euc.lighting.mesh_sdf` step and traced by the SDF GI path (LGT-09).
//!
//! The field is a lattice of samples cut into bricks of 8³ samples spanning 7³ cells, so two
//! neighbouring bricks repeat the face they share and a trilinear read never needs more than one
//! brick. Only bricks near the surface are stored, as `R8_SNORM` distances: ±1 is `±band_voxels`
//! voxels. Every other brick's index entry says which side of the surface it is on and a
//! conservative lower bound, in whole voxels, of the distance anywhere in it, so a tracer can step
//! over it. [`MeshSdf::sample`] is the CPU twin of a GPU read.
//!
//! In the `MSDF` bytes (version 2, LGT-49) the index and the bricks are one lossless payload:
//! each brick row's samples after its first are stored as the difference from the one before
//! (a field's distance changes by about a step a voxel, so most differences are small), and the
//! payload is cut into pieces of [`MESH_SDF_FRAME`] bytes, each a zstd frame through
//! `euc_compress`, or stored raw when that is not smaller. Decoding gives the same field, so a
//! trace reads exactly what it read from version 1, which still reads.

use crate::LightingError;

/// The asset type of a cooked mesh distance field: the sub-asset `sdf/<mesh>` the mesh cook
/// writes beside each static mesh (LGT-30).
pub const MESH_SDF_TYPE: &str = "euc.mesh_sdf";
/// Samples along a brick's side.
pub const MESH_SDF_BRICK: u32 = 8;
/// Cells along a brick's side: neighbouring bricks share a face of samples.
pub const MESH_SDF_BRICK_CELLS: u32 = MESH_SDF_BRICK - 1;
/// Samples in a brick.
pub const MESH_SDF_BRICK_SAMPLES: usize =
    (MESH_SDF_BRICK * MESH_SDF_BRICK * MESH_SDF_BRICK) as usize;
/// An index entry with this bit holds no brick.
pub const MESH_SDF_EMPTY: u32 = 1 << 31;
/// With [`MESH_SDF_EMPTY`]: the brick's region is inside the mesh.
pub const MESH_SDF_INSIDE: u32 = 1 << 30;
/// The low bits of an empty entry: the distance bound in whole voxels.
pub const MESH_SDF_BOUND_MASK: u32 = 0xFFFF;
/// Most bricks in a field's grid.
pub const MAX_MESH_SDF_BRICKS: u32 = 1 << 18;
/// Widest band, in voxels (an `R8_SNORM` step is a 127th of it).
pub const MAX_MESH_SDF_BAND: f32 = 32.0;

/// The most payload bytes one frame of a field's bytes holds: the package's own block size,
/// within `euc_compress`'s 128 KiB window.
pub const MESH_SDF_FRAME: usize = 64 * 1024;
/// The zstd level a field's frames are written at. Part of the bytes, so changing it is a new
/// cook step version.
pub const MESH_SDF_ZSTD_LEVEL: u8 = 19;
/// A frame word with this bit holds its piece raw.
const FRAME_RAW: u32 = 1 << 31;

/// What decides a field's bytes besides the field: the zstd codec's fingerprint and
/// [`MESH_SDF_ZSTD_LEVEL`]. A cook step that writes fields puts it in its key.
pub fn mesh_sdf_codec() -> [u8; 9] {
    let mut out = [0u8; 9];
    out[..8].copy_from_slice(&euc_compress::fingerprint().to_le_bytes());
    out[8] = MESH_SDF_ZSTD_LEVEL;
    out
}

const MAGIC: [u8; 4] = *b"MSDF";
/// The version written. Version 1 (the payload raw, no frames) still reads.
const VERSION: u16 = 2;
const VERSION_RAW: u16 = 1;

/// A cooked mesh distance field. Distances are in the mesh's units, negative inside.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshSdf {
    /// The mesh's own bounds, in mesh space.
    pub mesh_min: [f32; 3],
    pub mesh_max: [f32; 3],
    /// Where sample `(0, 0, 0)` sits, in mesh space.
    pub lattice_min: [f32; 3],
    /// The spacing of samples, in mesh units.
    pub voxel: f32,
    /// The distance an `R8_SNORM` 1 stands for, in voxels.
    pub band_voxels: f32,
    /// An unsigned field (foliage, cloth): every distance is positive.
    pub two_sided: bool,
    /// The brick grid.
    pub bricks: [u32; 3],
    /// One entry per brick, `x` fastest: a stored brick's number, or [`MESH_SDF_EMPTY`] with
    /// [`MESH_SDF_INSIDE`] and a bound. Stored bricks are numbered in index order.
    pub index: Vec<u32>,
    /// [`MESH_SDF_BRICK_SAMPLES`] snorm distances per stored brick, `x` fastest.
    pub data: Vec<i8>,
}

impl MeshSdf {
    /// Bricks with stored samples.
    pub fn brick_count(&self) -> u32 {
        (self.data.len() / MESH_SDF_BRICK_SAMPLES) as u32
    }

    /// Samples along each axis of the lattice.
    pub fn samples(&self) -> [u32; 3] {
        self.bricks.map(|b| b * MESH_SDF_BRICK_CELLS + 1)
    }

    /// The lattice's far corner, in mesh space.
    pub fn lattice_max(&self) -> [f32; 3] {
        let n = self.samples();
        [0, 1, 2].map(|k| self.lattice_min[k] + (n[k] - 1) as f32 * self.voxel)
    }

    /// The distance an snorm value stands for, in mesh units.
    pub fn decode_sample(&self, q: i8) -> f32 {
        f32::from(q) / 127.0 * self.band_voxels * self.voxel
    }

    /// The signed distance at `p` (mesh space), as the GPU reads it: trilinear inside a stored
    /// brick; an empty brick's bound, with its side's sign; outside the lattice, the distance to
    /// the lattice plus the band, which the surface is always further than.
    pub fn sample(&self, p: [f32; 3]) -> f32 {
        let n = self.samples();
        let hi = self.lattice_max();
        let mut outside = 0.0f32;
        let mut u = [0.0f32; 3];
        for k in 0..3 {
            let c = p[k].clamp(self.lattice_min[k], hi[k]);
            outside += (p[k] - c) * (p[k] - c);
            u[k] = ((c - self.lattice_min[k]) / self.voxel).clamp(0.0, (n[k] - 1) as f32);
        }
        if outside > 0.0 {
            return outside.sqrt() + self.band_voxels * self.voxel;
        }
        let cells = MESH_SDF_BRICK_CELLS as f32;
        let b = [0, 1, 2].map(|k| ((u[k] / cells) as u32).min(self.bricks[k] - 1));
        let entry = self.index[self.brick_slot(b)];
        if entry & MESH_SDF_EMPTY != 0 {
            let d = (entry & MESH_SDF_BOUND_MASK) as f32 * self.voxel;
            return if entry & MESH_SDF_INSIDE != 0 { -d } else { d };
        }
        let local = [0, 1, 2].map(|k| u[k] - (b[k] * MESH_SDF_BRICK_CELLS) as f32);
        let i0 = local.map(|l| (l as u32).min(MESH_SDF_BRICK_CELLS - 1));
        let f = [0, 1, 2].map(|k| local[k] - i0[k] as f32);
        let base = entry as usize * MESH_SDF_BRICK_SAMPLES;
        let at = |x: u32, y: u32, z: u32| {
            let s = (x + MESH_SDF_BRICK * (y + MESH_SDF_BRICK * z)) as usize;
            self.decode_sample(self.data[base + s])
        };
        let mut out = 0.0f32;
        for corner in 0..8u32 {
            let o = [corner & 1, corner >> 1 & 1, corner >> 2];
            let w = (0..3).fold(1.0f32, |w, k| w * if o[k] == 1 { f[k] } else { 1.0 - f[k] });
            out += w * at(i0[0] + o[0], i0[1] + o[1], i0[2] + o[2]);
        }
        out
    }

    /// The index slot of brick `b`.
    pub fn brick_slot(&self, b: [u32; 3]) -> usize {
        (b[0] + self.bricks[0] * (b[1] + self.bricks[1] * b[2])) as usize
    }

    /// The field in the `MSDF` format, little-endian: the header, then the payload (the index,
    /// then the bricks with each row's samples after its first as differences) in frames.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.header(VERSION);
        let payload = self.payload();
        let pieces = payload.chunks(MESH_SDF_FRAME);
        out.extend_from_slice(&(pieces.len() as u32).to_le_bytes());
        let mut frame = Vec::new();
        for piece in pieces {
            frame.clear();
            // With a fixed level and no dictionary, compression fails only when it cannot
            // allocate; the piece is then stored raw, which reads back the same field (the
            // cook's double run would see the bytes differ).
            let packed = euc_compress::compress_zstd(piece, MESH_SDF_ZSTD_LEVEL, None, &mut frame)
                .is_ok()
                && frame.len() < piece.len();
            let (word, bytes) = if packed {
                (frame.len() as u32, frame.as_slice())
            } else {
                (FRAME_RAW | piece.len() as u32, piece)
            };
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    /// The field in version 1 of the format: the payload raw, the samples as they are. Kept for
    /// the tests that read it.
    #[doc(hidden)]
    pub fn to_bytes_v1(&self) -> Vec<u8> {
        let mut out = self.header(VERSION_RAW);
        for e in &self.index {
            out.extend_from_slice(&e.to_le_bytes());
        }
        out.extend(self.data.iter().map(|q| *q as u8));
        out
    }

    fn header(&self, version: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(72 + self.index.len() * 4 + self.data.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        out.push(u8::from(self.two_sided));
        let floats = self
            .mesh_min
            .iter()
            .chain(&self.mesh_max)
            .chain(&self.lattice_min)
            .chain([&self.voxel, &self.band_voxels]);
        for v in floats {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for b in self.bricks {
            out.extend_from_slice(&b.to_le_bytes());
        }
        out.extend_from_slice(&self.brick_count().to_le_bytes());
        out
    }

    /// The index, then the samples with each row's after its first as differences.
    fn payload(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.index.len() * 4 + self.data.len());
        for e in &self.index {
            out.extend_from_slice(&e.to_le_bytes());
        }
        for row in self.data.chunks(MESH_SDF_BRICK as usize) {
            let mut prev = 0i8;
            for q in row {
                out.push(q.wrapping_sub(prev) as u8);
                prev = *q;
            }
        }
        out
    }

    /// Reads [`MeshSdf::to_bytes`], and version 1. Refuses truncated, damaged or trailing
    /// bytes, a frame that does not state or decode to its piece, an index entry that names a
    /// brick out of order or not there, and a grid over the cap, without panicking.
    ///
    /// What it allocates is bounded before it decodes anything: the whole frame table is
    /// walked first (each frame's bytes are there, a zstd frame is smaller than its piece and
    /// states exactly its piece, a raw frame is exactly its piece, and the frames end at the
    /// end of the bytes); then only the frames holding the index are decoded, at most about
    /// 1 MiB at the grid's cap, and the index is checked; only then are the samples, the
    /// stored bricks' 512 bytes each that a valid index names, reserved once at their exact
    /// size and decoded in place.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError> {
        let bad = |why: &str| LightingError::BadMeshSdf(why.into());
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], LightingError> {
            let s = bytes
                .get(at..at.saturating_add(n))
                .ok_or_else(|| bad("truncated"))?;
            at += n;
            Ok(s)
        };
        if take(4)? != MAGIC {
            return Err(bad("not a mesh distance field"));
        }
        let version = u16::from_le_bytes([take(1)?[0], take(1)?[0]]);
        if version != VERSION && version != VERSION_RAW {
            return Err(bad("not a mesh distance field of a version this reads"));
        }
        let two_sided = match take(1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(bad("bad flags")),
        };
        let mut f = [0.0f32; 11];
        for v in &mut f {
            *v = f32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("truncated"))?);
        }
        let mut u = [0u32; 4];
        for v in &mut u {
            *v = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("truncated"))?);
        }
        if f.iter().any(|v| !v.is_finite()) {
            return Err(bad("a value is not finite"));
        }
        let (voxel, band_voxels) = (f[9], f[10]);
        if voxel <= 0.0 || !(band_voxels > 0.0 && band_voxels <= MAX_MESH_SDF_BAND) {
            return Err(bad("the voxel or the band is out of range"));
        }
        let bricks = [u[0], u[1], u[2]];
        let slots = bricks
            .iter()
            .try_fold(1u64, |n, b| n.checked_mul(u64::from(*b)).filter(|n| *n > 0))
            .filter(|n| *n <= u64::from(MAX_MESH_SDF_BRICKS))
            .ok_or_else(|| bad("the brick grid is empty or over the cap"))?
            as usize;
        let stored = u[3] as usize;
        if stored > slots {
            return Err(bad("more stored bricks than slots"));
        }
        let index_len = slots * 4;
        let data_len = stored * MESH_SDF_BRICK_SAMPLES;
        if version == VERSION_RAW {
            let index_bytes = take(index_len)?;
            let data_bytes = take(data_len)?;
            if at != bytes.len() {
                return Err(bad("trailing bytes"));
            }
            let index = Self::read_index(index_bytes, stored)?;
            let data = data_bytes.iter().map(|b| *b as i8).collect();
            return Ok(Self::with_header(two_sided, f, bricks, index, data));
        }
        let payload_len = index_len + data_len;
        let frames =
            u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("truncated"))?) as usize;
        if frames != payload_len.div_ceil(MESH_SDF_FRAME) {
            return Err(bad("the frame count does not fit the payload"));
        }
        // The table, walked whole before anything is decoded. `frames` is at most about 2,000
        // (the grid's cap over 64 KiB), and each needs its word's 4 bytes.
        let mut table: Vec<(bool, &[u8])> = Vec::with_capacity(frames.min(bytes.len() / 4));
        for k in 0..frames {
            let word = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad("truncated"))?);
            let piece = (payload_len - k * MESH_SDF_FRAME).min(MESH_SDF_FRAME);
            let len = (word & !FRAME_RAW) as usize;
            let src = take(len)?;
            let raw = word & FRAME_RAW != 0;
            if raw {
                if len != piece {
                    return Err(bad("a raw frame is not its piece's size"));
                }
            } else if !(0 < len && len < piece)
                || euc_compress::zstd_frame_content_size(src).ok() != Some(piece as u64)
            {
                return Err(bad("a frame does not state its piece"));
            }
            table.push((raw, src));
        }
        if at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        let mut decoder = None;
        let mut decode = |out: &mut Vec<u8>, (raw, src): (bool, &[u8]), piece: usize| {
            if raw {
                out.extend_from_slice(src);
                return Ok(());
            }
            let decoder = match &mut decoder {
                Some(d) => d,
                None => decoder.insert(
                    euc_compress::BlockDecoder::new()
                        .map_err(|e| bad(&format!("no decoder: {e}")))?,
                ),
            };
            let start = out.len();
            out.resize(start + piece, 0);
            decoder
                .decompress_zstd(src, &mut out[start..], None)
                .map_err(|e| bad(&format!("a frame does not decode: {e}")))
        };
        let piece = |k: usize| (payload_len - k * MESH_SDF_FRAME).min(MESH_SDF_FRAME);
        // The frames that hold the index (the last of them may hold samples too), and the
        // index checked, before any other sample is reserved.
        let head = index_len.div_ceil(MESH_SDF_FRAME);
        let mut first = Vec::with_capacity((head * MESH_SDF_FRAME).min(payload_len));
        for (k, frame) in table.iter().enumerate().take(head) {
            decode(&mut first, *frame, piece(k))?;
        }
        let index = Self::read_index(&first[..index_len], stored)?;
        let mut data = Vec::with_capacity(data_len);
        data.extend_from_slice(&first[index_len..]);
        drop(first);
        for (k, frame) in table.iter().enumerate().skip(head) {
            decode(&mut data, *frame, piece(k))?;
        }
        for row in data.chunks_mut(MESH_SDF_BRICK as usize) {
            let mut prev = 0u8;
            for q in row {
                *q = q.wrapping_add(prev);
                prev = *q;
            }
        }
        // In place: `u8` to `i8` reuses the allocation.
        let data = data.into_iter().map(|b| b as i8).collect();
        Ok(Self::with_header(two_sided, f, bricks, index, data))
    }

    /// The index, checked: every empty entry clean, the stored bricks numbered in order, and
    /// `stored` of them.
    fn read_index(index_bytes: &[u8], stored: usize) -> Result<Vec<u32>, LightingError> {
        let bad = |why: &str| LightingError::BadMeshSdf(why.into());
        let mut index = Vec::with_capacity(index_bytes.len() / 4);
        let mut next = 0u32;
        for e in index_bytes.as_chunks::<4>().0 {
            let e = u32::from_le_bytes(*e);
            if e & MESH_SDF_EMPTY != 0 {
                if e & !(MESH_SDF_EMPTY | MESH_SDF_INSIDE | MESH_SDF_BOUND_MASK) != 0 {
                    return Err(bad("an empty brick's entry has stray bits"));
                }
            } else if e != next {
                return Err(bad("a stored brick is out of order"));
            } else {
                next += 1;
            }
            index.push(e);
        }
        if next as usize != stored {
            return Err(bad("the index does not name every stored brick"));
        }
        Ok(index)
    }

    fn with_header(
        two_sided: bool,
        f: [f32; 11],
        bricks: [u32; 3],
        index: Vec<u32>,
        data: Vec<i8>,
    ) -> Self {
        Self {
            mesh_min: [f[0], f[1], f[2]],
            mesh_max: [f[3], f[4], f[5]],
            lattice_min: [f[6], f[7], f[8]],
            voxel: f[9],
            band_voxels: f[10],
            two_sided,
            bricks,
            index,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field of one brick holding the plane `x = 3.5` voxels, and an empty brick beside it.
    fn plane() -> MeshSdf {
        let mut data = vec![0i8; MESH_SDF_BRICK_SAMPLES];
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let d = (x as f32 - 3.5) / 4.0;
                    data[x + 8 * (y + 8 * z)] = (d.clamp(-1.0, 1.0) * 127.0).round() as i8;
                }
            }
        }
        MeshSdf {
            mesh_min: [3.5, 0.0, 0.0],
            mesh_max: [3.5, 7.0, 7.0],
            lattice_min: [0.0; 3],
            voxel: 1.0,
            band_voxels: 4.0,
            two_sided: false,
            bricks: [2, 1, 1],
            index: vec![0, MESH_SDF_EMPTY | 3],
            data,
        }
    }

    #[test]
    fn sample_reads_bricks_bounds_and_the_outside() {
        let sdf = plane();
        assert_eq!(sdf.samples(), [15, 8, 8]);
        // Trilinear inside the stored brick: the plane's distance, to a snorm step.
        for x in [0.0f32, 1.25, 3.5, 5.0, 6.9] {
            let d = sdf.sample([x, 2.3, 4.1]);
            assert!((d - (x - 3.5)).abs() < 4.0 / 127.0 + 1e-5, "{x}: {d}");
        }
        // The empty brick gives its bound.
        assert_eq!(sdf.sample([10.0, 3.0, 3.0]), 3.0);
        // Outside the lattice: the distance to it plus the band.
        assert_eq!(sdf.sample([-2.0, 3.0, 3.0]), 2.0 + 4.0);
    }

    /// A field of `n` stored bricks in a row, each a sloped plane with a brick's own offset, so
    /// the payload runs over several frames.
    fn row(n: u32, noisy: bool) -> MeshSdf {
        let mut data = Vec::with_capacity(n as usize * MESH_SDF_BRICK_SAMPLES);
        let mut seed = 0x9E37_79B9u32;
        for b in 0..n {
            for i in 0..MESH_SDF_BRICK_SAMPLES {
                let q = if noisy {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as i8
                } else {
                    ((i % 8) as i32 * 9 - 40 + (b % 7) as i32).clamp(-127, 127) as i8
                };
                data.push(q);
            }
        }
        MeshSdf {
            mesh_min: [0.0; 3],
            mesh_max: [7.0 * n as f32, 7.0, 7.0],
            lattice_min: [0.0; 3],
            voxel: 1.0,
            band_voxels: 4.0,
            two_sided: false,
            bricks: [n + 1, 1, 1],
            index: (0..n).chain([MESH_SDF_EMPTY | 2]).collect(),
            data,
        }
    }

    #[test]
    fn the_payload_is_framed_compressed_and_lossless() {
        // 300 bricks: 150 KiB of payload, three frames.
        let smooth = row(300, false);
        let bytes = smooth.to_bytes();
        assert_eq!(MeshSdf::from_bytes(&bytes).unwrap(), smooth);
        let raw = smooth.to_bytes_v1();
        assert!(
            bytes.len() * 10 < raw.len(),
            "{} of {}",
            bytes.len(),
            raw.len()
        );
        // Version 1, the payload raw, still reads to the same field, and every cut of it, or a
        // byte after it, is refused.
        assert_eq!(MeshSdf::from_bytes(&raw).unwrap(), smooth);
        let v1 = plane().to_bytes_v1();
        assert_eq!(MeshSdf::from_bytes(&v1).unwrap(), plane());
        for cut in 0..v1.len() {
            assert!(MeshSdf::from_bytes(&v1[..cut]).is_err());
        }
        let mut trailing = v1;
        trailing.push(0);
        assert!(MeshSdf::from_bytes(&trailing).is_err());
        // Every cut of the frames is refused too.
        let framed = smooth.to_bytes();
        for cut in (67..framed.len()).step_by(13) {
            assert!(MeshSdf::from_bytes(&framed[..cut]).is_err());
        }
        // Samples zstd cannot shrink are stored raw, and still round-trip.
        let noisy = row(300, true);
        let bytes = noisy.to_bytes();
        assert_eq!(MeshSdf::from_bytes(&bytes).unwrap(), noisy);
        assert!(bytes.len() > noisy.data.len());
        // Damage in a frame, or a frame count that does not fit, is refused.
        let bytes = smooth.to_bytes();
        for at in (67..bytes.len()).step_by(97) {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x5A;
            if let Ok(back) = MeshSdf::from_bytes(&damaged) {
                // A flipped bit inside a literal can decode; it must still be a valid field.
                assert_eq!(back.index.len(), smooth.index.len());
            }
        }
        let mut count = bytes.clone();
        count[63..67].copy_from_slice(&4u32.to_le_bytes());
        assert!(MeshSdf::from_bytes(&count).is_err());
        // Another version is refused.
        let mut version = bytes;
        version[4..6].copy_from_slice(&3u16.to_le_bytes());
        assert!(MeshSdf::from_bytes(&version).is_err());
    }

    #[test]
    fn bytes_round_trip_and_damage_is_refused() {
        let sdf = plane();
        let bytes = sdf.to_bytes();
        assert_eq!(MeshSdf::from_bytes(&bytes).unwrap(), sdf);
        for cut in 0..bytes.len() {
            assert!(MeshSdf::from_bytes(&bytes[..cut]).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(MeshSdf::from_bytes(&trailing).is_err());
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0xA5;
            let _ = MeshSdf::from_bytes(&damaged);
        }
        // An entry naming a brick that is not there.
        let mut wrong = sdf.clone();
        wrong.index[1] = 1;
        assert!(MeshSdf::from_bytes(&wrong.to_bytes()).is_err());
        // A grid over the cap, without the bytes to back it.
        let mut huge = sdf;
        huge.bricks = [1 << 10, 1 << 10, 1];
        assert!(MeshSdf::from_bytes(&huge.to_bytes()).is_err());
    }
}
