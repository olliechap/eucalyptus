//! Lightmap UVs written into a cooked mesh (LGT-21): the mesh's vertices split where a position
//! sits in two charts and its second UV set (MAT-02's `uv1`, which the renderer's static vertex
//! carries and the lightmap pass reads) set to the laid-out UVs. This re-cooks every mesh whose
//! lightmap UVs were generated: its vertex count, streams and meshlets change, its triangles
//! keep their order, so submeshes and materials do not.

use euc_asset_pipeline::{
    build_meshlets, decode_cooked_mesh_with_meshlets, encode_cooked_mesh_with, MeshIr,
};
use euc_ddc::{CookCtx, CookStep, StepInputs};

use crate::lightmap::LightmapBaker;
use crate::uv::{LightmapMesh, LightmapUvs};
use crate::BakeError;

/// The name of the lightmapped mesh step in cache keys and cook reports.
pub const LIGHTMAP_MESH_STEP: &str = "euc.lighting.lightmap_mesh";
/// The mesh step's version: bump it whenever the same inputs would give different bytes.
pub const LIGHTMAP_MESH_STEP_VERSION: u32 = 1;

impl LightmapMesh {
    /// `mesh`'s positions and triangles, with its second UV set as the lightmap UVs when it
    /// has one. `uv_resolution` is the side those UVs were laid out for
    /// ([`LightmapUvs::resolution`]), 0 for UVs the author made.
    pub fn from_mesh(mesh: &MeshIr, uv_resolution: u32) -> Self {
        let mut out = LightmapMesh::new(mesh.positions.clone(), mesh.indices.clone());
        if !mesh.uv1.is_empty() {
            out = out.with_uvs(mesh.uv1.clone());
            out.uv_resolution = uv_resolution;
        }
        out
    }
}

/// `stream`'s entries copied through `remap`; empty stays empty.
fn split<T: Copy>(stream: &[T], remap: &[u32]) -> Vec<T> {
    if stream.is_empty() {
        return Vec::new();
    }
    remap.iter().map(|v| stream[*v as usize]).collect()
}

impl LightmapUvs {
    /// `mesh` with these UVs in its second UV set: every stream (normals, tangents, both UV
    /// sets, colours, skin, morph offsets) copied through `remap`, the indices replaced. Refused
    /// when the layout was not made for this mesh: a different triangle count or a source vertex
    /// it does not have.
    pub fn apply_to_mesh(&self, mesh: &MeshIr) -> Result<MeshIr, BakeError> {
        let n = mesh.positions.len();
        if self.indices.len() != mesh.indices.len()
            || self.uvs.len() != self.remap.len()
            || self.remap.iter().any(|v| *v as usize >= n)
            || self.indices.iter().any(|i| *i as usize >= self.remap.len())
            || mesh.validate().is_err()
        {
            return Err(BakeError::BadMesh(
                "the lightmap UVs were not laid out for this mesh".into(),
            ));
        }
        // Each triangle must still name the same corners, so the split changes no surface.
        let same = self
            .indices
            .iter()
            .zip(&mesh.indices)
            .all(|(new, old)| self.remap[*new as usize] == *old);
        if !same {
            return Err(BakeError::BadMesh(
                "the lightmap UVs' triangles are not the mesh's".into(),
            ));
        }
        let r = &self.remap;
        let mut out = mesh.clone();
        out.positions = split(&mesh.positions, r);
        out.normals = split(&mesh.normals, r);
        out.tangents = split(&mesh.tangents, r);
        out.uv0 = split(&mesh.uv0, r);
        out.uv1 = self.uvs.clone();
        out.colors = split(&mesh.colors, r);
        out.joints = split(&mesh.joints, r);
        out.weights = split(&mesh.weights, r);
        out.indices = self.indices.clone();
        for (t, source) in out.morph_targets.iter_mut().zip(&mesh.morph_targets) {
            t.deltas = split(&source.deltas, r);
            t.normal_deltas = split(&source.normal_deltas, r);
        }
        Ok(out)
    }
}

/// [`LightmapUvs::apply_to_mesh`] on cooked bytes: the mesh written again with its meshlets
/// rebuilt when it had them.
pub fn lightmap_cooked_mesh(mesh: &[u8], uvs: &LightmapUvs) -> Result<Vec<u8>, BakeError> {
    let bad = |e: &dyn std::fmt::Display| BakeError::BadMesh(e.to_string());
    let (source, meshlets) = decode_cooked_mesh_with_meshlets(mesh).map_err(|e| bad(&e))?;
    let lit = uvs.apply_to_mesh(&source)?;
    let meshlets = meshlets.map(|_| build_meshlets(&lit));
    encode_cooked_mesh_with(&lit, meshlets.as_ref()).map_err(|e| bad(&e))
}

/// The lightmapped mesh cook step: `mesh` (a cooked mesh, `MSH2`) and `uvs` (`MLUV`, laid out
/// for that mesh) in, the cooked mesh with its lightmap UVs out.
#[derive(Clone, Copy, Debug, Default)]
pub struct LightmapMeshStep;

impl CookStep for LightmapMeshStep {
    fn name(&self) -> &'static str {
        LIGHTMAP_MESH_STEP
    }

    fn version(&self) -> u32 {
        LIGHTMAP_MESH_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let uvs = LightmapUvs::decode(ctx.input("uvs")?).map_err(|e| e.to_string())?;
        lightmap_cooked_mesh(ctx.input("mesh")?, &uvs).map_err(|e| e.to_string())
    }
}

/// A lightmapped mesh from the cache or the step.
#[derive(Clone, Debug)]
pub struct LightmapMeshCook {
    /// The cooked mesh (`MSH2`) with its lightmap UVs in the second UV set.
    pub bytes: Vec<u8>,
    pub key: euc_ddc::CacheKey,
    pub cache_hit: bool,
    pub verified: Option<bool>,
}

impl LightmapBaker<'_> {
    /// `mesh` (cooked bytes) with `uvs` written into it, through the derived-data cache.
    pub fn mesh(&self, mesh: &[u8], uvs: &LightmapUvs) -> Result<LightmapMeshCook, BakeError> {
        let uv_bytes = uvs.encode();
        let inputs = StepInputs::new().with("mesh", mesh).with("uvs", &uv_bytes);
        let out = self.runner.run(&LightmapMeshStep, &inputs)?;
        Ok(LightmapMeshCook {
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uv::{generate_lightmap_uvs, UvSettings};
    use euc_asset_pipeline::ir::Submesh;
    use euc_asset_pipeline::{decode_cooked_mesh, encode_cooked_mesh};

    /// A unit cube with flat normals, both UV sets empty but uv0, colours and two submeshes.
    fn cube() -> MeshIr {
        let mut mesh = MeshIr {
            name: "cube".into(),
            ..MeshIr::default()
        };
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        for (n, u, v) in faces {
            let base = mesh.positions.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                mesh.positions
                    .push([0, 1, 2].map(|k| 0.5 * (n[k] + a * u[k] + b * v[k])));
                mesh.normals.push(n);
                mesh.uv0.push([a * 0.5 + 0.5, b * 0.5 + 0.5]);
                mesh.colors.push([1.0, 0.5, 0.25, 1.0]);
            }
            mesh.indices
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        mesh.submeshes = vec![
            Submesh {
                first_index: 0,
                index_count: 18,
                material: Some(0),
            },
            Submesh {
                first_index: 18,
                index_count: 18,
                material: Some(1),
            },
        ];
        mesh
    }

    fn layout(mesh: &MeshIr) -> LightmapUvs {
        let lm = LightmapMesh::from_mesh(mesh, 0);
        generate_lightmap_uvs(&lm, &UvSettings::new(16.0)).unwrap()
    }

    #[test]
    fn uvs_written_into_a_mesh_keep_its_triangles_and_streams() {
        let mesh = cube();
        let uvs = layout(&mesh);
        let lit = uvs.apply_to_mesh(&mesh).unwrap();
        lit.validate().unwrap();
        assert_eq!(lit.indices.len(), mesh.indices.len());
        assert_eq!(lit.submeshes, mesh.submeshes);
        assert_eq!(lit.uv1, uvs.uvs);
        assert!(lit.uv1.iter().flatten().all(|c| (0.0..=1.0).contains(c)));
        // Every triangle has the same corners, normals, UVs and colours as before.
        for (new, old) in lit.indices.iter().zip(&mesh.indices) {
            let (n, o) = (*new as usize, *old as usize);
            assert_eq!(lit.positions[n], mesh.positions[o]);
            assert_eq!(lit.normals[n], mesh.normals[o]);
            assert_eq!(lit.uv0[n], mesh.uv0[o]);
            assert_eq!(lit.colors[n], mesh.colors[o]);
        }
        // The bake reads the written UVs as the mesh's own.
        let read = LightmapMesh::from_mesh(&lit, uvs.resolution);
        assert_eq!(read, uvs.apply(&LightmapMesh::from_mesh(&mesh, 0)));
        // A layout made for another mesh is refused.
        let mut other = mesh.clone();
        other.indices.truncate(30);
        assert!(uvs.apply_to_mesh(&other).is_err());
        let mut turned = mesh.clone();
        turned.indices.swap(0, 1);
        assert!(uvs.apply_to_mesh(&turned).is_err());
    }

    #[test]
    fn the_cooked_mesh_keeps_its_meshlets_and_is_the_same_every_time() {
        let mesh = cube();
        let uvs = layout(&mesh);
        let cooked = encode_cooked_mesh(&mesh).unwrap();
        let first = lightmap_cooked_mesh(&cooked, &uvs).unwrap();
        assert_eq!(first, lightmap_cooked_mesh(&cooked, &uvs).unwrap());
        let (decoded, meshlets) = decode_cooked_mesh_with_meshlets(&first).unwrap();
        assert!(meshlets.is_some_and(|m| !m.meshlets.is_empty()));
        assert_eq!(decoded.positions.len(), uvs.remap.len());
        for (a, b) in decoded.uv1.iter().zip(&uvs.uvs) {
            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
        }
        // Without meshlets in, none out.
        let bare = encode_cooked_mesh_with(&mesh, None).unwrap();
        let out = lightmap_cooked_mesh(&bare, &uvs).unwrap();
        assert!(decode_cooked_mesh_with_meshlets(&out).unwrap().1.is_none());
        assert_eq!(decode_cooked_mesh(&out).unwrap().uv1.len(), uvs.remap.len());
        assert!(lightmap_cooked_mesh(&cooked[..10], &uvs).is_err());
    }
}
