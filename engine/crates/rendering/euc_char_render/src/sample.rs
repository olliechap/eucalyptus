//! A built-in arm for twist tests and `char_capture` (CHAR-06): a cylinder along +Y whose lower
//! half follows joint 0 and upper half joint 1, blended across the middle, so twisting joint 1
//! about the arm shows the candy-wrapper collapse of linear blending.

use euc_math::{Quat, Transform, Vec3};
use euc_renderer::MeshData;

/// The arm's radius, metres.
pub const ARM_RADIUS: f32 = 0.1;
/// The arm's length, metres.
pub const ARM_LENGTH: f32 = 2.0;
const RING: u32 = 12;
const RINGS: u32 = 11;

/// The arm: rings of twelve vertices, with joint 1's weight rising from 0 at a quarter of the
/// length to 1 at three quarters.
pub fn twist_arm_mesh() -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..RINGS {
        let t = ring as f32 / (RINGS - 1) as f32;
        let y = t * ARM_LENGTH;
        let w = ((t - 0.25) * 2.0).clamp(0.0, 1.0);
        for side in 0..RING {
            let a = side as f32 / RING as f32 * std::f32::consts::TAU;
            mesh.positions
                .push([ARM_RADIUS * a.cos(), y, ARM_RADIUS * a.sin()]);
            mesh.uvs.push([side as f32 / RING as f32, t]);
            mesh.joints.push([0, 1, 0, 0]);
            mesh.weights.push([1.0 - w, w, 0.0, 0.0]);
        }
    }
    for ring in 0..RINGS - 1 {
        for side in 0..RING {
            let a = ring * RING + side;
            let b = ring * RING + (side + 1) % RING;
            mesh.indices.extend([a, b, a + RING, b, b + RING, a + RING]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// Joint 0 at rest and joint 1 twisted by `angle` radians about the arm.
pub fn twist_pose(angle: f32) -> [Transform; 2] {
    [
        Transform::IDENTITY,
        Transform {
            translation: Vec3::ZERO,
            rotation: Quat::from_axis_angle(Vec3::Y, angle),
            scale: Vec3::ONE,
        },
    ]
}

/// The middle ring's mean distance from the arm's axis over its rest radius: 1 keeps the
/// cross-section, 0 collapses it. `positions` are the skinned arm's vertices.
pub fn middle_ring_ratio(positions: &[Vec3]) -> f32 {
    let middle = (RINGS / 2 * RING) as usize;
    let ring = &positions[middle..middle + RING as usize];
    let sum: f32 = ring.iter().map(|p| (p.x * p.x + p.z * p.z).sqrt()).sum();
    sum / RING as f32 / ARM_RADIUS
}
