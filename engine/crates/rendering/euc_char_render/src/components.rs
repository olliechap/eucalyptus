//! ECS components of a character (CHAR-01). An entity with a [`SkinnedCharacter`] and a
//! `WorldTransform` is drawn like a character spawned through the [`crate::Characters`] handle:
//! the feature's extract copies it into the render world, and its prepare spawns, moves, poses
//! and despawns the scene instance to match.
//!
//! The pose is a [`CharacterPose`], in model space. This crate does not link `euc_animation`
//! (CHAR-D5), so the game client writes it from animation: `euc_client::install_character_poses`
//! (CHAR-18) writes the pose drawn between ticks each frame, at `model_placement_of`. Animation's
//! `SkinningPalette` is the same pose in camera-relative world space, so it is not copied as it is.

use euc_ecs::Component;
use euc_math::Vec3;
use euc_renderer::MaterialId;

use crate::{CharacterMeshId, SkinProfile};

/// Draws the entity as a skinned character at its `WorldTransform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedCharacter {
    /// A mesh added with [`crate::Characters::add_mesh`].
    pub mesh: CharacterMeshId,
    /// A standard material from the GPU scene.
    pub material: MaterialId,
    pub scale: Vec3,
    pub cast_shadow: bool,
    /// 0 solid to 1 gone, as [`crate::Characters::set_fade`].
    pub fade: f32,
    /// How it fades near the camera or in its way, as [`crate::Characters::set_fade_flags`].
    pub fade_flags: u32,
}

impl SkinnedCharacter {
    /// An unscaled, solid character that casts shadows.
    pub fn new(mesh: CharacterMeshId, material: MaterialId) -> Self {
        Self {
            mesh,
            material,
            scale: Vec3::ONE,
            cast_shadow: true,
            fade: 0.0,
            fade_flags: 0,
        }
    }
}

/// The joint palette of a [`SkinnedCharacter`]: per joint, three rows of four, row-major, in
/// model space and already multiplied by the inverse bind matrix, as
/// [`crate::Characters::set_pose_rows`] takes. Model space is the instance's: the entity's drawn
/// position, rotation and scale are applied on top. Without one the character keeps its bind
/// pose. For an animated entity the game client writes it (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterPose {
    pub rows: Vec<[f32; 12]>,
}

/// The morph weights of a [`SkinnedCharacter`] whose mesh has morph targets
/// ([`crate::Characters::set_mesh_morphs`]): one a target, in order, as
/// [`crate::Characters::set_morph_weights`] takes. Whatever runs animation copies
/// `AnimClip::sample_morph_weights` into it. Without one the weights stay as they were.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterMorphWeights(pub Vec<f32>);

/// Draws a [`SkinnedCharacter`] with the skin shading model and this profile, as
/// [`crate::Characters::set_skin`]. Without one the character uses the standard model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterSkin(pub SkinProfile);

impl Component for SkinnedCharacter {}
impl Component for CharacterSkin {}
impl Component for CharacterPose {}
impl Component for CharacterMorphWeights {}
