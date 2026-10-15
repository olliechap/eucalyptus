//! Instances, frustum tests, a CPU depth-pyramid reject, and discrete LODs.
//! GPU occlusion and mesh shading are still to do.

#![forbid(unsafe_code)]

use mer_math::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct Instance {
    pub position: Vec3,
    pub mesh: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub normal: Vec3,
    pub distance: f32,
}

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

#[derive(Clone, Debug)]
pub struct DepthPyramid {
    pub width: u32,
    pub height: u32,
    pub max_depth: Vec<f32>,
}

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
}
