//! The cooked fallback mesh (`FallbackMesh`, `MFBK`): a plain indexed mesh of at most
//! `geo.build.fallback_triangle_budget` triangles that stands in for a cluster mesh where
//! clusters cannot be used: ray-tracing acceleration structures, physics proxies and hardware
//! that draws plain meshes (GEOM-14). The cluster cook writes it beside the `ClusterMesh`.
//!
//! Layout, little-endian: magic `MFBK`, version `u16`, flags `u16` (bit 0 normals, bit 1 uv0),
//! vertex count `u32`, index count `u32`, section count `u32`; then positions (`f32` × 3),
//! normals when flagged (`f32` × 3), uvs when flagged (`f32` × 2), indices (`u32`), and per
//! section its first index and index count (`u32` × 2).

use crate::FormatError;

pub const FALLBACK_MAGIC: &[u8; 4] = b"MFBK";
pub const FALLBACK_VERSION: u16 = 1;

const HEADER_BYTES: usize = 4 + 2 + 2 + 4 + 4 + 4;
const FLAG_NORMALS: u16 = 1;
const FLAG_UV0: u16 = 2;

/// A plain indexed triangle mesh in the source mesh's space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FallbackMesh {
    pub positions: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub uv0: Vec<[f32; 2]>,
    /// A triangle list.
    pub indices: Vec<u32>,
    /// Per material section of the source, its run of [`Self::indices`]: `(first, count)`.
    pub sections: Vec<(u32, u32)>,
}

impl FallbackMesh {
    pub fn triangle_count(&self) -> u32 {
        (self.indices.len() / 3) as u32
    }

    /// Checks array lengths, index ranges, section ranges and finite numbers.
    pub fn validate(&self) -> Result<(), FormatError> {
        let bad = |what: String| Err(FormatError::Malformed(format!("fallback mesh: {what}")));
        let vertices = self.positions.len();
        if !self.normals.is_empty() && self.normals.len() != vertices {
            return bad(format!(
                "{} normals for {vertices} vertices",
                self.normals.len()
            ));
        }
        if !self.uv0.is_empty() && self.uv0.len() != vertices {
            return bad(format!("{} uvs for {vertices} vertices", self.uv0.len()));
        }
        if !self.indices.len().is_multiple_of(3) {
            return bad(format!(
                "{} indices is not whole triangles",
                self.indices.len()
            ));
        }
        if let Some(i) = self.indices.iter().find(|i| **i as usize >= vertices) {
            return bad(format!("index {i} past {vertices} vertices"));
        }
        let finite = self.positions.iter().flatten().all(|v| v.is_finite())
            && self.normals.iter().flatten().all(|v| v.is_finite())
            && self.uv0.iter().flatten().all(|v| v.is_finite());
        if !finite {
            return bad("a vertex is not finite".into());
        }
        for (first, count) in &self.sections {
            if *first as u64 + *count as u64 > self.indices.len() as u64 || count % 3 != 0 {
                return bad(format!(
                    "section {first}+{count} is not whole triangles in range"
                ));
            }
        }
        Ok(())
    }

    /// Writes the mesh as `MFBK`. The same mesh always gives the same bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut flags = 0;
        if !self.normals.is_empty() {
            flags |= FLAG_NORMALS;
        }
        if !self.uv0.is_empty() {
            flags |= FLAG_UV0;
        }
        let mut out = Vec::with_capacity(
            HEADER_BYTES
                + self.positions.len() * 32
                + self.indices.len() * 4
                + self.sections.len() * 8,
        );
        out.extend(FALLBACK_MAGIC);
        out.extend(FALLBACK_VERSION.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend((self.positions.len() as u32).to_le_bytes());
        out.extend((self.indices.len() as u32).to_le_bytes());
        out.extend((self.sections.len() as u32).to_le_bytes());
        let floats = self
            .positions
            .iter()
            .flatten()
            .chain(self.normals.iter().flatten())
            .chain(self.uv0.iter().flatten());
        for v in floats {
            out.extend(v.to_le_bytes());
        }
        for i in &self.indices {
            out.extend(i.to_le_bytes());
        }
        for (first, count) in &self.sections {
            out.extend(first.to_le_bytes());
            out.extend(count.to_le_bytes());
        }
        out
    }

    /// Reads an `MFBK` mesh and validates it.
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        let bad = |what: &str| FormatError::Malformed(format!("fallback mesh: {what}"));
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], FormatError> {
            let end = at.checked_add(n).ok_or_else(|| bad("too long"))?;
            let slice = bytes.get(at..end).ok_or_else(|| bad("cut short"))?;
            at = end;
            Ok(slice)
        };
        if take(4)? != FALLBACK_MAGIC {
            return Err(bad("not an MFBK mesh"));
        }
        let u16_at = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
        let u32_at = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let version = u16_at(take(2)?);
        if version != FALLBACK_VERSION {
            return Err(bad(&format!("version {version} is not {FALLBACK_VERSION}")));
        }
        let flags = u16_at(take(2)?);
        let vertices = u32_at(take(4)?) as usize;
        let indices = u32_at(take(4)?) as usize;
        let sections = u32_at(take(4)?) as usize;
        let per_vertex = 12
            + if flags & FLAG_NORMALS != 0 { 12 } else { 0 }
            + if flags & FLAG_UV0 != 0 { 8 } else { 0 };
        let expected =
            (vertices as u64) * per_vertex as u64 + indices as u64 * 4 + sections as u64 * 8;
        if expected != (bytes.len() - HEADER_BYTES.min(bytes.len())) as u64 {
            return Err(bad("the counts do not match the length"));
        }
        let mut floats = |n: usize| -> Result<Vec<f32>, FormatError> {
            Ok(take(n * 4)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect())
        };
        let triples = |v: Vec<f32>| v.as_chunks::<3>().0.to_vec();
        let positions: Vec<[f32; 3]> = triples(floats(vertices * 3)?);
        let normals: Vec<[f32; 3]> = if flags & FLAG_NORMALS != 0 {
            triples(floats(vertices * 3)?)
        } else {
            Vec::new()
        };
        let uv0: Vec<[f32; 2]> = if flags & FLAG_UV0 != 0 {
            floats(vertices * 2)?.as_chunks::<2>().0.to_vec()
        } else {
            Vec::new()
        };
        let words = |b: &[u8]| -> Vec<u32> {
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|w| u32::from_le_bytes(*w))
                .collect()
        };
        let index_list = words(take(indices * 4)?);
        let section_words = words(take(sections * 8)?);
        let mesh = Self {
            positions,
            normals,
            uv0,
            indices: index_list,
            sections: section_words
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| (c[0], c[1]))
                .collect(),
        };
        mesh.validate()?;
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> FallbackMesh {
        FallbackMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uv0: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![(0, 3), (3, 3)],
        }
    }

    #[test]
    fn a_fallback_mesh_round_trips() {
        let mesh = quad();
        let bytes = mesh.encode();
        assert_eq!(FallbackMesh::decode(&bytes).unwrap(), mesh);
        let plain = FallbackMesh {
            normals: Vec::new(),
            uv0: Vec::new(),
            ..quad()
        };
        assert_eq!(FallbackMesh::decode(&plain.encode()).unwrap(), plain);
    }

    #[test]
    fn a_malformed_fallback_mesh_is_refused() {
        let bytes = quad().encode();
        for cut in [0, 3, 10, bytes.len() - 1] {
            assert!(FallbackMesh::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut bad = quad();
        bad.indices[0] = 9;
        assert!(FallbackMesh::decode(&bad.encode()).is_err());
        let mut wrong = bytes.clone();
        wrong[0] = b'X';
        assert!(FallbackMesh::decode(&wrong).is_err());
    }
}
