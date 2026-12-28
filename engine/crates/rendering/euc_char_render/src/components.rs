//! ECS components of a character (CHAR-01). An entity with a [`SkinnedCharacter`] and a
//! `WorldTransform` is drawn like a character spawned through the [`crate::Characters`] handle:
//! the feature's extract copies it into the render world, and its prepare spawns, moves, poses
//! and despawns the scene instance to match.
//!
//! The pose is a [`CharacterPose`], in model space. This crate does not link `euc_animation`
//! (CHAR-D5), so the game client writes it from animation: `euc_client::install_character_poses`
//! (CHAR-18) writes the pose drawn between ticks each frame, at `model_placement_of`. Animation's
//! `SkinningPalette` is the same pose in camera-relative world space, so it is not copied as it is.

use std::sync::Arc;

use euc_ecs::Component;
use euc_math::Vec3;
use euc_renderer::MaterialId;

use crate::{
    BlobShadow, CharacterMeshId, CharacterTier, ClothSheen, CrowdMeshId, PartCoverage, PartMaps,
    SkinProfile,
};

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
    /// The game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0. Other bits
    /// are ignored.
    pub user_flags: u32,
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
            user_flags: 0,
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
///
/// On an entity with a [`CrowdCharacter`], its crowd body's first part draws with this profile
/// too (CHAR-33).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterSkin(pub SkinProfile);

/// Draws the entity as a crowd body (CHAR-07): a member of [`crate::Crowds`] skinned from its
/// mesh's animation texture, while it also has a [`CrowdFrame`] and a `WorldTransform`. An
/// entity with a `SkinnedCharacter` too is drawn as a character only while it has no
/// `CrowdFrame`, so it is never drawn by both paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdCharacter {
    /// A mesh added with [`crate::Crowds::add_mesh`].
    pub mesh: CrowdMeshId,
    /// A standard material from the GPU scene, drawn opaque (CHAR-32 brings the rest).
    pub material: MaterialId,
    pub scale: Vec3,
    /// Whether it casts shadows, as a body and as an impostor (CHAR-25).
    pub cast_shadow: bool,
    /// Its agent's `appearance_seed` (CHAR-26): with a variant table bound to `mesh`, it wears
    /// the row the seed picks, as a crowd body, an impostor and, with a `SkinnedCharacter`, as a
    /// character. A game sets it in its population hook when it spawns the pedestrian.
    pub seed: Option<u64>,
    /// How it fades near the camera or in its way, as [`crate::Crowds::set_fade_flags`].
    pub fade_flags: u32,
    /// The game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0. Other bits
    /// are ignored.
    pub user_flags: u32,
}

impl CrowdCharacter {
    /// An unscaled crowd body that casts shadows.
    pub fn new(mesh: CrowdMeshId, material: MaterialId) -> Self {
        Self {
            mesh,
            material,
            scale: Vec3::ONE,
            cast_shadow: true,
            seed: None,
            fade_flags: 0,
            user_flags: 0,
        }
    }
}

/// What a [`CrowdCharacter`] draws this frame: the clip by its key (`euc_animation`'s
/// `crowd_clip_key`, found in the mesh's atlas with [`crate::AnimTexture::clip`]), the phase in
/// 0..1, and the model's turn about +Y in radians. The game client writes it from animation's
/// `PhaseOnly` (`euc_client::install_crowd_frames`); a key the atlas lacks draws the bind pose.
/// While the PhaseOnly crossfades, a [`CrowdClipFade`] beside it names the clip it fades out of
/// (ANIM-27).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdFrame {
    pub clip_key: u64,
    pub phase: f32,
    pub facing: f32,
}

/// The clip a [`CrowdCharacter`] with a [`CrowdFrame`] is fading out of (ANIM-27), by its key,
/// as [`crate::Crowds::set_fade_from`] takes it: its phase and its share (1 draws it alone, 0
/// is no fade). The game client writes it from animation's `PhaseOnly`
/// (`euc_client::install_crowd_frames`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdClipFade {
    pub clip_key: u64,
    pub phase: f32,
    pub weight: f32,
}

/// A soft round shadow under a [`SkinnedCharacter`] (CHAR-37), as
/// [`crate::Characters::set_blob_shadow`]. An entity with a [`CrowdCharacter`] and no
/// `CharacterBlobShadow` takes its crowd mesh's blob ([`crate::Crowds::set_blob_shadow`]) in both
/// forms, so a promoted pedestrian keeps its blob.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterBlobShadow(pub BlobShadow);

/// One part of a character: its material, maps, coverage and sheen (CHAR-47).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartLook {
    /// A standard material from the GPU scene, as [`crate::Characters::set_part_materials`].
    /// `None`, or an id the scene never gave out, is the [`SkinnedCharacter`]'s material.
    /// Do not name a removed material: the scene gives its id to the next one added, and the part
    /// would draw in that.
    pub material: Option<MaterialId>,
    /// As [`crate::Characters::set_part_maps`].
    pub maps: PartMaps,
    /// As [`crate::Characters::set_part_coverage`]. One that is not valid is none.
    pub coverage: Option<PartCoverage>,
    /// As [`crate::Characters::set_part_sheen`]. One that is not valid is none.
    pub sheen: Option<ClothSheen>,
}

/// The looks of a character's parts, by submesh of its mesh, beside a [`SkinnedCharacter`]
/// (CHAR-47): a red cape over a grey coat. Parts past the list draw in the character's material,
/// and looks past the mesh's parts do nothing. Share one between characters that dress alike.
///
/// A character that wears a crowd look (a [`CrowdCharacter`] with a seed, on a mesh with a
/// variant table) keeps the crowd's materials, coverage and maps, and this waits until the look
/// goes.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterParts(pub Arc<[PartLook]>);

impl CharacterParts {
    /// The looks, in the order of the mesh's submeshes.
    pub fn new(looks: impl Into<Arc<[PartLook]>>) -> Self {
        Self(looks.into())
    }
}

impl Component for CharacterParts {}
impl Component for SkinnedCharacter {}
impl Component for CharacterBlobShadow {}
impl Component for CrowdCharacter {}
impl Component for CrowdFrame {}
impl Component for CrowdClipFade {}
/// An entity with a [`SkinnedCharacter`] or a [`CrowdCharacter`] takes the LOD table row of its
/// `CharacterTier` component, and `Active` without one (CHAR-29). The game writes `Player` on its
/// player's pawn; `euc_client::install_population_tiers` writes population members' tiers.
impl Component for CharacterTier {}
impl Component for CharacterSkin {}
impl Component for CharacterPose {}
impl Component for CharacterMorphWeights {}
