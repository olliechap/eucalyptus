//! Linear-blend skinning for one point. Characters and costumes are not authored here.

#![forbid(unsafe_code)]

use mer_math::{Transform, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct SkinWeights {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

pub fn skin_point(point: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= f32::EPSILON {
        return point;
    }
    let mut out = Vec3::ZERO;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let Some(transform) = joints.get(*joint as usize) else {
            continue;
        };
        out = out + transform.transform_point(point) * (weight / sum);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_follows_the_joint() {
        let mut transform = Transform::IDENTITY;
        transform.translation = Vec3::new(1.0, 0.0, 0.0);
        let point = skin_point(
            Vec3::ZERO,
            &[transform],
            SkinWeights {
                joints: [0, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            },
        );
        assert!((point.x - 1.0).abs() < 1e-4);
    }
}
