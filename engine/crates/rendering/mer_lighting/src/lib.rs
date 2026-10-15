//! CPU clustering, cascade splits, and a screen-space occlusion factor.
//! The GPU light and shadow passes are still to do.

#![forbid(unsafe_code)]

use mer_math::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct PointLight {
    pub position: Vec3,
    pub radius: f32,
    pub color: [f32; 3],
}

pub fn cluster_indices(
    lights: &[PointLight],
    cells: [u32; 3],
    origin: Vec3,
    cell_size: f32,
) -> Vec<Vec<u32>> {
    let cell_size = cell_size.max(f32::EPSILON);
    let count = (cells[0] * cells[1] * cells[2]) as usize;
    let mut bins = vec![Vec::new(); count];
    for (index, light) in lights.iter().enumerate() {
        let local = light.position - origin;
        let x = (local.x / cell_size)
            .floor()
            .clamp(0.0, (cells[0].saturating_sub(1)) as f32) as u32;
        let y = (local.y / cell_size)
            .floor()
            .clamp(0.0, (cells[1].saturating_sub(1)) as f32) as u32;
        let z = (local.z / cell_size)
            .floor()
            .clamp(0.0, (cells[2].saturating_sub(1)) as f32) as u32;
        let slot = (z * cells[1] * cells[0] + y * cells[0] + x) as usize;
        if let Some(bin) = bins.get_mut(slot) {
            bin.push(index as u32);
        }
    }
    bins
}

pub fn cascade_splits(near: f32, far: f32, count: u32) -> Vec<f32> {
    if count == 0 || far <= near {
        return Vec::new();
    }
    (1..=count)
        .map(|i| {
            let t = i as f32 / count as f32;
            near * (far / near).powf(t)
        })
        .collect()
}

pub fn ssao_factor(depth_delta: f32, samples: u32) -> f32 {
    if samples == 0 {
        return 1.0;
    }
    let occluded = depth_delta.max(0.0).min(1.0);
    1.0 - occluded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_splits_and_occlusion() {
        let lights = [PointLight {
            position: Vec3::new(0.2, 0.2, 0.2),
            radius: 1.0,
            color: [1.0, 1.0, 1.0],
        }];
        let bins = cluster_indices(&lights, [2, 2, 2], Vec3::ZERO, 1.0);
        assert_eq!(bins.iter().flatten().copied().collect::<Vec<_>>(), vec![0]);
        let splits = cascade_splits(0.1, 100.0, 2);
        assert_eq!(splits.len(), 2);
        assert!(splits[0] < splits[1]);
        assert!(ssao_factor(0.5, 4) < 1.0);
    }
}
