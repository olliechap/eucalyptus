//! The fallback mesh (GEOM-14): a plain indexed mesh of at most a triangle budget
//! (`geo.build.fallback_triangle_budget`) for ray-tracing acceleration structures, physics
//! proxies and hardware that draws plain meshes.
//!
//! It starts from the cluster mesh's coarsest whole cut, which is crack-free by construction.
//! When that is over the budget, each material section is simplified further, its share of
//! the budget by its share of the triangles, with the section's border locked so sections stay
//! joined; a section the simplifier cannot bring to its share is simplified without regard to
//! topology (meshoptimizer's sloppy simplifier), and as a last resort cut to its share. The
//! vertices the result uses are then packed in first-use order. Deterministic: the same inputs
//! give the same bytes.

use euc_geometry_format::fallback::FallbackMesh;
use euc_geometry_format::{ClusterMesh, Cut};

use crate::GeometryBuildError;

/// The settings key of the budget; geometry declares it.
pub const FALLBACK_BUDGET_KEY: &str = "geo.build.fallback_triangle_budget";
/// The budget's default and range, as `geometry.settings.ron` declares them.
pub const DEFAULT_FALLBACK_BUDGET: u32 = 2000;
pub const MIN_FALLBACK_BUDGET: u32 = 100;
pub const MAX_FALLBACK_BUDGET: u32 = 100_000;

/// What making a fallback did, for cook reports.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FallbackStats {
    /// Triangles of the coarsest cut it started from.
    pub coarsest_triangles: u32,
    pub triangles: u32,
    /// Sections the topology-keeping simplifier could not bring to their share.
    pub sloppy_sections: u32,
    /// Sections cut short after both simplifiers.
    pub truncated_sections: u32,
}

/// The fallback of `clusters` within `budget` triangles (at least one a section).
pub fn build_fallback(
    clusters: &ClusterMesh,
    budget: u32,
) -> Result<(FallbackMesh, FallbackStats), GeometryBuildError> {
    if budget == 0 {
        return Err(GeometryBuildError::Settings(
            "the fallback budget must be at least one triangle".into(),
        ));
    }
    let sections = clusters.section_count.max(1) as usize;
    let mut by_section: Vec<Vec<u32>> = vec![Vec::new(); sections];
    for c in clusters.select(&Cut::Error(f32::MAX)) {
        let cluster = &clusters.clusters[c as usize];
        let s = (cluster.section as usize).min(sections - 1);
        by_section[s].extend_from_slice(clusters.triangles(c as usize));
    }
    let total: u64 = by_section.iter().map(|s| s.len() as u64 / 3).sum();
    let mut stats = FallbackStats {
        coarsest_triangles: total as u32,
        ..FallbackStats::default()
    };
    if total > budget as u64 {
        let position_bytes: Vec<u8> = clusters
            .positions
            .iter()
            .flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes()))
            .collect();
        let adapter = meshopt::VertexDataAdapter::new(&position_bytes, 12, 0)
            .map_err(|e| GeometryBuildError::Input(e.to_string()))?;
        for indices in &mut by_section {
            let triangles = indices.len() as u64 / 3;
            if triangles == 0 {
                continue;
            }
            let share = ((budget as u64 * triangles) / total).max(1) as usize;
            if triangles as usize <= share {
                continue;
            }
            let options =
                meshopt::SimplifyOptions::LockBorder | meshopt::SimplifyOptions::ErrorAbsolute;
            let mut out = meshopt::simplify(indices, &adapter, share * 3, f32::MAX, options, None);
            if out.is_empty() || out.len() > share * 3 {
                stats.sloppy_sections += 1;
                let mut target = share;
                out = meshopt::simplify_sloppy(indices, &adapter, target * 3, f32::MAX, None);
                for _ in 0..8 {
                    if out.len() <= share * 3 {
                        break;
                    }
                    target = (target * 3 / 4).max(1);
                    out = meshopt::simplify_sloppy(indices, &adapter, target * 3, f32::MAX, None);
                }
            }
            if out.len() > share * 3 {
                stats.truncated_sections += 1;
                out.truncate(share * 3);
            }
            *indices = out;
        }
    }

    // Pack the used vertices in first-use order.
    let mut remap = vec![u32::MAX; clusters.positions.len()];
    let mut mesh = FallbackMesh::default();
    for indices in &by_section {
        let first = mesh.indices.len() as u32;
        for i in indices {
            let slot = &mut remap[*i as usize];
            if *slot == u32::MAX {
                *slot = mesh.positions.len() as u32;
                mesh.positions.push(clusters.positions[*i as usize]);
                if let Some(n) = clusters.normals.get(*i as usize) {
                    mesh.normals.push(*n);
                }
                if let Some(uv) = clusters.uv0.get(*i as usize) {
                    mesh.uv0.push(*uv);
                }
            }
            mesh.indices.push(*slot);
        }
        mesh.sections.push((first, indices.len() as u32));
    }
    stats.triangles = mesh.triangle_count();
    mesh.validate()
        .map_err(|e| GeometryBuildError::Input(format!("the fallback is not valid: {e}")))?;
    Ok((mesh, stats))
}
