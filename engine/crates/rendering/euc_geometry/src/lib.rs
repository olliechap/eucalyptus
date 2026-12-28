//! Geometry: GPU culling (frustum and HZB occlusion), discrete LOD selection and the indirect
//! draws the renderer rasterises, as the [`CullingFeature`] render feature; and compute skinning
//! of skinned instances into one shared buffer with bounds that follow the pose ([`Skinning`]);
//! and per-meshlet culling into the visibility buffer ([`meshlet`]); and, under the renderer's
//! `visbuffer` pipeline, every culled instance's records and ids ([`visbuffer`]); and instanced
//! draws, per-instance cull data and instance batches ([`instancing`]). Meshes, instances and
//! the joint palettes of skinned meshes live in the renderer's GPU scene
//! ([`euc_renderer::GpuScene`]).
//!
//! The CPU functions below mirror the GPU tests, for tools and tests.

#![forbid(unsafe_code)]

pub mod culling;
pub mod debug;
pub mod impostor;
pub mod instancing;
pub mod map_casters;
pub mod meshlet;
pub mod skinning;
mod timing;
pub mod visbuffer;

pub use culling::{
    check_draw_lists, CullStats, CullStatsReader, CullingFeature, FrozenLists, DEBUG_DRAW_BINS,
    ERROR_THRESHOLD_PX, FREEZE_CULLING, HZB, MAX_BOUNDED_GEOMETRIES, TWO_PASS_OCCLUSION,
    VIS_CULL_STORAGE_BUFFERS,
};
pub use debug::{GeometryDebugFeature, GeometryDebugView, DEBUG_VIEW};
pub use impostor::{
    band_share, placement_frames, CasterForm, CasterSwitch, ImpostorCasterKit, ImpostorCounters,
    ImpostorCullStats, ImpostorFeature, ImpostorId, ImpostorPlacement, ImpostorRange,
    ImpostorStatsReader, Impostors, GPU_CULL_MIN_PLACEMENTS, IMPOSTERS, IMPOSTER_SHADOWS,
    IMPOSTOR_CULL_PASS, IMPOSTOR_FRAMES_WGSL, IMPOSTOR_PASS, IMPOSTOR_SHADOW_CONSTANT_TEXELS,
    IMPOSTOR_SHADOW_PASS,
};
pub use instancing::{
    batch_draws, draw_lists, BatchError, BatchTransform, DrawListLayout, DrawLists, InstanceBatch,
    InstanceCullData, InstanceCulling,
};
pub use map_casters::{
    pad_to, sphere_in_planes, CasterMaps, MapCasterDraws, MapCasterPass, MapCasters,
};
pub use meshlet::{
    build_meshlets, meshlet_dispatch, meshlet_test, meshlet_work_item, order_by_meshlets,
    MeshletBounds, MeshletFrame, MeshletReader, MeshletStats, MeshletVerdict, MeshletView,
    Meshlets, MAX_WORKGROUPS_PER_DIMENSION, MESHLET_WORKGROUP,
};
pub use skinning::{
    morph_point, posed_sphere, skin_normal, skin_normal_dq, skin_point, skin_point_dq,
    skin_tangent, skin_tangent_dq, skin_vertex_rows, world_sphere, MorphTarget, MorphTargets,
    SkinSource, SkinWeights, SkinnedVertex, Skinning, SkinningFeature, SkinningMethod,
    SkinningStats, MAX_MORPH_TARGETS, SKINNED, SKINNED_STRIDE, SKIN_PASS,
};
pub use timing::PassTimings;
pub use visbuffer::{
    vis_record_capacity, VisFrame, VisReader, VIS_DRAWS, VIS_RASTER_LATE_PASS, VIS_RASTER_PASS,
};

use euc_math::Vec3;

/// The LOD the GPU picks: the coarsest whose geometric error (`errors[i]` metres, finest first)
/// projects to at most `threshold_px` pixels at `pixels_per_metre`.
pub fn select_lod(errors: &[f32], pixels_per_metre: f32, threshold_px: f32) -> usize {
    errors
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, error)| **error * pixels_per_metre <= threshold_px)
        .map(|(i, _)| i)
        .next_back()
        .unwrap_or(0)
}

/// A CPU-side instance for the functions below.
#[derive(Clone, Copy, Debug)]
pub struct Instance {
    pub position: Vec3,
    pub mesh: u32,
}

/// A plane `normal · x + distance = 0`; inside is where it is non-negative.
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub normal: Vec3,
    pub distance: f32,
}

/// Indices of the spheres inside all `planes`.
pub fn frustum_cull(planes: &[Plane], centers: &[Vec3], radii: &[f32]) -> Vec<usize> {
    centers
        .iter()
        .zip(radii)
        .enumerate()
        .filter_map(|(index, (center, radius))| {
            let inside = planes
                .iter()
                .all(|plane| center.dot(plane.normal) + plane.distance >= -*radius);
            inside.then_some(index)
        })
        .collect()
}

/// A one-level CPU depth pyramid.
#[derive(Clone, Debug)]
pub struct DepthPyramid {
    pub width: u32,
    pub height: u32,
    pub max_depth: Vec<f32>,
}

/// True when `nearest` lies beyond the pyramid's farthest depth at `(x, y)` (standard depth,
/// larger is farther).
pub fn hzb_occluded(pyramid: &DepthPyramid, x: u32, y: u32, nearest: f32) -> bool {
    if pyramid.width == 0 || pyramid.height == 0 {
        return false;
    }
    let x = x.min(pyramid.width - 1) as usize;
    let y = y.min(pyramid.height - 1) as usize;
    let sample = pyramid
        .max_depth
        .get(y * pyramid.width as usize + x)
        .copied()
        .unwrap_or(1.0);
    sample < nearest
}

/// LOD switch distances, for tools that pick LODs by distance.
#[derive(Clone, Debug)]
pub struct LodChain {
    pub distances: Vec<f32>,
}

impl LodChain {
    pub fn select(&self, distance: f32) -> usize {
        self.distances
            .iter()
            .position(|end| distance < *end)
            .unwrap_or(self.distances.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cull_lod_and_occlusion() {
        let planes = [Plane {
            normal: Vec3::new(0.0, 0.0, 1.0),
            distance: 0.0,
        }];
        let kept = frustum_cull(
            &planes,
            &[Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -3.0)],
            &[0.5, 0.5],
        );
        assert_eq!(kept, vec![0]);
        let lod = LodChain {
            distances: vec![10.0, 30.0],
        };
        assert_eq!(lod.select(5.0), 0);
        assert_eq!(lod.select(40.0), 2);
        let pyramid = DepthPyramid {
            width: 1,
            height: 1,
            max_depth: vec![0.2],
        };
        assert!(hzb_occluded(&pyramid, 0, 0, 0.8));
        assert!(!hzb_occluded(&pyramid, 0, 0, 0.1));
        let _instance = Instance {
            position: Vec3::ZERO,
            mesh: 1,
        };
    }

    #[test]
    fn lod_selection_follows_projected_error() {
        let errors = [0.0, 0.01, 0.05];
        assert_eq!(select_lod(&errors, 500.0, 1.0), 0);
        assert_eq!(select_lod(&errors, 50.0, 1.0), 1);
        assert_eq!(select_lod(&errors, 10.0, 1.0), 2);
        // A bigger threshold picks coarser LODs sooner.
        assert_eq!(select_lod(&errors, 50.0, 4.0), 2);
        assert_eq!(select_lod(&[0.0], 0.1, 1.0), 0);
    }
}
