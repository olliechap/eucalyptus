//! The stored form: `MCLM` version 1, little-endian.
//!
//! Header: magic `MCLM`, version `u16`, flags `u16` (bit 0 normals, bit 1 uv0), vertex count
//! `u32`, index count `u32`, cluster count `u32`, section count `u16`, two reserved bytes,
//! bounds minimum and maximum (`f32` × 6). Then positions, normals and uvs when flagged,
//! indices, and one 96-byte record a cluster.

use crate::{Cluster, ClusterMesh, FormatError, Sphere};

pub const MAGIC: &[u8; 4] = b"MCLM";
pub const FORMAT_VERSION: u16 = 1;

const HEADER_BYTES: usize = 4 + 2 + 2 + 4 + 4 + 4 + 2 + 2 + 24;
const CLUSTER_BYTES: usize = 4 + 4 + 2 + 2 + 16 + 12 + 4 + 4 + 16 + 4 + 16 + 12;
const FLAG_NORMALS: u16 = 1;
const FLAG_UV0: u16 = 2;

fn put_f32s(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend(v.to_le_bytes());
    }
}

fn put_sphere(out: &mut Vec<u8>, s: &Sphere) {
    put_f32s(out, &s.center);
    put_f32s(out, &[s.radius]);
}

/// Writes `mesh` as `MCLM`. The same mesh always gives the same bytes.
pub fn encode(mesh: &ClusterMesh) -> Vec<u8> {
    let mut flags = 0;
    if !mesh.normals.is_empty() {
        flags |= FLAG_NORMALS;
    }
    if !mesh.uv0.is_empty() {
        flags |= FLAG_UV0;
    }
    let mut out = Vec::with_capacity(
        HEADER_BYTES
            + mesh.positions.len() * 32
            + mesh.indices.len() * 4
            + mesh.clusters.len() * CLUSTER_BYTES,
    );
    out.extend(MAGIC);
    out.extend(FORMAT_VERSION.to_le_bytes());
    out.extend(flags.to_le_bytes());
    out.extend((mesh.positions.len() as u32).to_le_bytes());
    out.extend((mesh.indices.len() as u32).to_le_bytes());
    out.extend((mesh.clusters.len() as u32).to_le_bytes());
    out.extend(mesh.section_count.to_le_bytes());
    out.extend([0u8; 2]);
    put_f32s(&mut out, &mesh.bounds_min);
    put_f32s(&mut out, &mesh.bounds_max);
    for p in &mesh.positions {
        put_f32s(&mut out, p);
    }
    for n in &mesh.normals {
        put_f32s(&mut out, n);
    }
    for uv in &mesh.uv0 {
        put_f32s(&mut out, uv);
    }
    for i in &mesh.indices {
        out.extend(i.to_le_bytes());
    }
    for c in &mesh.clusters {
        out.extend(c.first_index.to_le_bytes());
        out.extend(c.index_count.to_le_bytes());
        out.extend(c.section.to_le_bytes());
        out.extend(c.level.to_le_bytes());
        put_sphere(&mut out, &c.bounds);
        put_f32s(&mut out, &c.cone_axis);
        put_f32s(&mut out, &[c.cone_cutoff, c.error]);
        put_sphere(&mut out, &c.lod_bounds);
        put_f32s(&mut out, &[c.parent_error]);
        put_sphere(&mut out, &c.parent_bounds);
        out.extend([0u8; 12]);
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], FormatError> {
        let end = self
            .at
            .checked_add(N)
            .filter(|end| *end <= self.bytes.len());
        let Some(end) = end else {
            return Err(FormatError::Malformed("the file ends early".into()));
        };
        let mut out = [0u8; N];
        out.copy_from_slice(&self.bytes[self.at..end]);
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, FormatError> {
        Ok(u16::from_le_bytes(self.take()?))
    }

    fn u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_le_bytes(self.take()?))
    }

    fn f32(&mut self) -> Result<f32, FormatError> {
        Ok(f32::from_le_bytes(self.take()?))
    }

    fn vec3(&mut self) -> Result<[f32; 3], FormatError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn sphere(&mut self) -> Result<Sphere, FormatError> {
        Ok(Sphere {
            center: self.vec3()?,
            radius: self.f32()?,
        })
    }
}

/// Reads an `MCLM` file. The sizes in the header are checked against the file's length before
/// anything is allocated, and the result is [`ClusterMesh::validate`]d, so hostile bytes give
/// an error and never a panic or a huge allocation.
pub fn decode(bytes: &[u8]) -> Result<ClusterMesh, FormatError> {
    let bad = |what: &str| Err(FormatError::Malformed(what.into()));
    let mut r = Reader { bytes, at: 0 };
    if &r.take::<4>()? != MAGIC {
        return bad("not an MCLM file");
    }
    let version = r.u16()?;
    if version != FORMAT_VERSION {
        return Err(FormatError::Malformed(format!(
            "version {version}, and this reader knows {FORMAT_VERSION}"
        )));
    }
    let flags = r.u16()?;
    if flags & !(FLAG_NORMALS | FLAG_UV0) != 0 {
        return bad("unknown flags");
    }
    let vertices = r.u32()? as usize;
    let indices = r.u32()? as usize;
    let clusters = r.u32()? as usize;
    let section_count = r.u16()?;
    r.take::<2>()?;
    let bounds_min = r.vec3()?;
    let bounds_max = r.vec3()?;
    let per_vertex = 12
        + if flags & FLAG_NORMALS != 0 { 12 } else { 0 }
        + if flags & FLAG_UV0 != 0 { 8 } else { 0 };
    let expected = (vertices as u64) * per_vertex
        + (indices as u64) * 4
        + (clusters as u64) * CLUSTER_BYTES as u64
        + HEADER_BYTES as u64;
    if expected != bytes.len() as u64 {
        return bad("the header's counts do not match the file's length");
    }
    let mut mesh = ClusterMesh {
        section_count,
        bounds_min,
        bounds_max,
        ..ClusterMesh::default()
    };
    mesh.positions.reserve_exact(vertices);
    for _ in 0..vertices {
        mesh.positions.push(r.vec3()?);
    }
    if flags & FLAG_NORMALS != 0 {
        mesh.normals.reserve_exact(vertices);
        for _ in 0..vertices {
            mesh.normals.push(r.vec3()?);
        }
    }
    if flags & FLAG_UV0 != 0 {
        mesh.uv0.reserve_exact(vertices);
        for _ in 0..vertices {
            mesh.uv0.push([r.f32()?, r.f32()?]);
        }
    }
    mesh.indices.reserve_exact(indices);
    for _ in 0..indices {
        mesh.indices.push(r.u32()?);
    }
    mesh.clusters.reserve_exact(clusters);
    for _ in 0..clusters {
        let cluster = Cluster {
            first_index: r.u32()?,
            index_count: r.u32()?,
            section: r.u16()?,
            level: r.u16()?,
            bounds: r.sphere()?,
            cone_axis: r.vec3()?,
            cone_cutoff: r.f32()?,
            error: r.f32()?,
            lod_bounds: r.sphere()?,
            parent_error: r.f32()?,
            parent_bounds: r.sphere()?,
        };
        r.take::<12>()?;
        mesh.clusters.push(cluster);
    }
    mesh.validate()?;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::small;

    #[test]
    fn a_mesh_round_trips_and_the_bytes_are_stable() {
        let mesh = small();
        let bytes = encode(&mesh);
        assert_eq!(&bytes[..4], MAGIC);
        assert_eq!(
            bytes.len(),
            HEADER_BYTES + 4 * 24 + 9 * 4 + 3 * CLUSTER_BYTES
        );
        assert_eq!(CLUSTER_BYTES, 96);
        assert_eq!(decode(&bytes).unwrap(), mesh);
        assert_eq!(encode(&decode(&bytes).unwrap()), bytes);
        // With uvs and without normals.
        let mut other = small();
        other.normals.clear();
        other.uv0 = vec![[0.25, 0.75]; 4];
        assert_eq!(decode(&encode(&other)).unwrap(), other);
        // An empty mesh is a valid file.
        let empty = ClusterMesh::default();
        assert_eq!(decode(&encode(&empty)).unwrap(), empty);
    }

    #[test]
    fn hostile_bytes_are_errors_never_panics() {
        let bytes = encode(&small());
        assert!(decode(b"").is_err());
        assert!(decode(b"MCLM").is_err());
        assert!(decode(b"NOPE\x01\x00").is_err());
        // Every truncation, and a longer file.
        for len in 0..bytes.len() {
            assert!(decode(&bytes[..len]).is_err(), "{len} bytes");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode(&longer).is_err());
        // A version from the future, an unknown flag, and counts that promise gigabytes.
        let mut v = bytes.clone();
        v[4] = 2;
        assert!(decode(&v).unwrap_err().to_string().contains("version 2"));
        let mut f = bytes.clone();
        f[6] = 0x80;
        assert!(decode(&f).is_err());
        let mut huge = bytes.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&huge).is_err());
        // Every single-byte change either decodes to a valid mesh or is an error.
        for at in 0..bytes.len() {
            for bit in [1u8, 0x80] {
                let mut changed = bytes.clone();
                changed[at] ^= bit;
                if let Ok(mesh) = decode(&changed) {
                    assert_eq!(mesh.validate(), Ok(()));
                }
            }
        }
    }
}
