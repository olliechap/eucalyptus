//! Character rendering: GPU linear-blend skinning in a compute pass and the draw of skinned
//! characters into the renderer's G-buffer with its standard material ([`CharacterFeature`]),
//! a simple skin preset for that material ([`SkinProfile`]), and CPU skinning of one point,
//! kept as the test oracle for the GPU path. Characters and costumes are not authored here.
//!
//! The joint palette is the GPU scene's: [`Characters::set_pose`] takes a plain slice of joint
//! matrices (model space, already multiplied by the inverse bind matrices), which is what
//! animation's `SkinningPalette` holds, so this crate does not depend on `euc_animation`.

#![forbid(unsafe_code)]

mod components;
mod feature;
mod timing;

pub use components::{CharacterPose, SkinnedCharacter};
pub use feature::{
    CharacterDebugView, CharacterDesc, CharacterFeature, CharacterId, CharacterMeshId,
    CharacterStats, Characters, SkinnedVertex, DEFORMED, DEFORMED_STRIDE,
};
pub use timing::PassTimings;

use euc_math::{Transform, Vec3};
use euc_renderer::{MaterialParams, RenderError};
use euc_rhi::RhiError;

/// Character rendering errors. None of them panic.
#[derive(Debug, thiserror::Error)]
pub enum CharacterError {
    #[error("a character mesh needs joints and weights")]
    NotSkinned,
    #[error("unknown character mesh {0:?}")]
    UnknownMesh(CharacterMeshId),
    #[error("unknown character {0:?}")]
    UnknownCharacter(CharacterId),
    #[error("the character feature has not skinned anything yet")]
    NotReady,
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error(transparent)]
    Rhi(#[from] RhiError),
}

/// Up to four joint influences of one vertex.
#[derive(Clone, Copy, Debug)]
pub struct SkinWeights {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

/// Linear-blend skinning of one point on the CPU. Weights are normalised by their sum; joints
/// past the end of `joints` are skipped. The GPU pass follows the same rules.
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

/// Linear-blend skinning of one normal on the CPU, by each joint's rotation and inverse scale,
/// normalised. Returns `normal` unchanged when no weight applies.
pub fn skin_normal(normal: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= f32::EPSILON {
        return normal;
    }
    let mut out = Vec3::ZERO;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let Some(t) = joints.get(*joint as usize) else {
            continue;
        };
        let scaled = Vec3::new(
            normal.x * safe_inverse(t.scale.x),
            normal.y * safe_inverse(t.scale.y),
            normal.z * safe_inverse(t.scale.z),
        );
        out = out + t.rotation.rotate(scaled) * (weight / sum);
    }
    let n = out.normalize_or_zero();
    if n == Vec3::ZERO {
        normal
    } else {
        n
    }
}

fn safe_inverse(v: f32) -> f32 {
    if v.abs() <= f32::EPSILON {
        0.0
    } else {
        1.0 / v
    }
}

/// A character's skin, mapped onto the renderer's standard material. The subsurface fields are
/// kept for the skin shading model that is still to do; today only `albedo` and `roughness`
/// reach the G-buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinProfile {
    /// Mean free path of light under the skin, red, green and blue, in millimetres.
    pub mean_free_path_mm: [f32; 3],
    /// Linear base colour.
    pub albedo: [f32; 3],
    pub roughness: f32,
    /// Light passing through thin skin (ears, fingers), red, green and blue.
    pub transmission: [f32; 3],
    /// Pre-integrated lookup family, 0 to 15.
    pub family: u8,
}

impl SkinProfile {
    /// A profile with `albedo` and a typical skin roughness and scattering distance.
    pub fn with_albedo(albedo: [f32; 3]) -> Self {
        Self {
            mean_free_path_mm: [1.0, 0.45, 0.25],
            albedo,
            roughness: 0.5,
            transmission: [0.0; 3],
            family: 0,
        }
    }

    /// The standard material this profile draws with: its albedo and roughness, no metal and no
    /// emission.
    pub fn standard_material(&self) -> MaterialParams {
        MaterialParams {
            base_color: [
                self.albedo[0].clamp(0.0, 1.0),
                self.albedo[1].clamp(0.0, 1.0),
                self.albedo[2].clamp(0.0, 1.0),
                1.0,
            ],
            emissive: [0.0; 3],
            roughness: self.roughness.clamp(0.0, 1.0),
            metallic: 0.0,
            occlusion: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::Quat;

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

    #[test]
    fn normals_turn_with_the_joint_and_ignore_translation() {
        let transform = Transform {
            translation: Vec3::new(5.0, 0.0, 0.0),
            rotation: Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2),
            scale: Vec3::ONE,
        };
        // Joint 3 does not exist, so it is skipped and the result is still unit length.
        let weights = SkinWeights {
            joints: [0, 3, 0, 0],
            weights: [1.0, 1.0, 0.0, 0.0],
        };
        let n = skin_normal(Vec3::X, &[transform], weights);
        assert!((n.y - 1.0).abs() < 1e-5 && n.x.abs() < 1e-5, "{n:?}");
        let none = SkinWeights {
            joints: [0; 4],
            weights: [0.0; 4],
        };
        assert_eq!(skin_normal(Vec3::Z, &[transform], none), Vec3::Z);
    }

    #[test]
    fn skin_profile_maps_to_a_rough_dielectric() {
        let material = SkinProfile::with_albedo([0.7, 0.5, 2.0]).standard_material();
        assert_eq!(material.base_color, [0.7, 0.5, 1.0, 1.0]);
        assert_eq!(material.metallic, 0.0);
        assert_eq!(material.roughness, 0.5);
    }
}
