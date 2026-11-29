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

const MAGIC: [u8; 4] = *b"MSDF";
const VERSION: u16 = 1;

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

    /// The field in the `MSDF` format, little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.index.len() * 4 + self.data.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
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
        for e in &self.index {
            out.extend_from_slice(&e.to_le_bytes());
        }
        out.extend(self.data.iter().map(|q| *q as u8));
        out
    }

    /// Reads [`MeshSdf::to_bytes`]. Refuses truncated, damaged or trailing bytes, an index
    /// entry that names a brick out of order or not there, and a grid over the cap, without
    /// panicking and without allocating for a damaged count.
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
        if take(4)? != MAGIC || take(2)? != VERSION.to_le_bytes() {
            return Err(bad("not a mesh distance field of this version"));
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
        let index_bytes = take(slots * 4)?;
        let mut index = Vec::with_capacity(slots);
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
        let data: Vec<i8> = take(stored * MESH_SDF_BRICK_SAMPLES)?
            .iter()
            .map(|b| *b as i8)
            .collect();
        if at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            mesh_min: [f[0], f[1], f[2]],
            mesh_max: [f[3], f[4], f[5]],
            lattice_min: [f[6], f[7], f[8]],
            voxel,
            band_voxels,
            two_sided,
            bricks,
            index,
            data,
        })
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
