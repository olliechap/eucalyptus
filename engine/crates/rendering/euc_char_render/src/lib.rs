//! Character rendering: the draw of skinned characters into the renderer's G-buffer with its
//! standard material ([`CharacterFeature`]), from the vertices geometry's compute skinning pass
//! writes ([`euc_geometry::Skinning`]), and a simple skin preset for that material
//! ([`SkinProfile`]). Geometry's CPU skinning ([`skin_point`], [`skin_normal`]) is re-exported
//! as the test oracle. Characters and costumes are not authored here.
//!
//! The joint palette is the GPU scene's: [`Characters::set_pose`] takes a plain slice of joint
//! matrices (model space, already multiplied by the inverse bind matrices), which is what
//! animation's `SkinningPalette` holds, so this crate does not depend on `euc_animation`.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod components;
mod feature;
mod lod;
mod sample;

#[cfg(feature = "tools")]
pub use agent_surface::{CharSurface, CHAR_VIEW_SIZE};
pub use components::{CharacterMorphWeights, CharacterPose, SkinnedCharacter};
pub use euc_geometry::{
    morph_point, skin_normal, skin_normal_dq, skin_point, skin_point_dq, MorphTarget, MorphTargets,
    PassTimings, SkinWeights, Skinning, SkinningMethod,
};
pub use feature::{
    CharacterDebugView, CharacterDesc, CharacterFeature, CharacterId, CharacterMeshId,
    CharacterStats, Characters, SkinnedVertex, DEFORMED, DEFORMED_STRIDE,
};
pub use lod::{
    screen_distance, CharacterLod, CharacterLodChain, CharacterTier, REFERENCE_FOV_Y_DEG,
};
pub use sample::{middle_ring_ratio, twist_arm_mesh, twist_pose, ARM_LENGTH, ARM_RADIUS};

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

    #[test]
    fn skin_profile_maps_to_a_rough_dielectric() {
        let material = SkinProfile::with_albedo([0.7, 0.5, 2.0]).standard_material();
        assert_eq!(material.base_color, [0.7, 0.5, 1.0, 1.0]);
        assert_eq!(material.metallic, 0.0);
        assert_eq!(material.roughness, 0.5);
    }
}
