//! Character rendering: the draw of skinned characters into the renderer's G-buffer with its
//! standard material ([`CharacterFeature`]), from the vertices geometry's compute skinning pass
//! writes ([`euc_geometry::Skinning`]), a skin preset for that material ([`SkinProfile`]), and
//! the pre-integrated skin shading model characters with a profile draw with ([`skin`],
//! CHAR-02), the eye and teeth shading models ([`eye`], [`teeth`], CHAR-03), and the cloth
//! shading model any part's fabric can take ([`sheen`], CHAR-44); all four are in
//! [`shading_models`]. Geometry's CPU skinning ([`skin_point`], [`skin_normal`]) is re-exported
//! as the test oracle. A character's cape or skirt can be simulated cloth ([`CharacterCloth`],
//! CHAR-11). Characters and costumes are not authored here.
//!
//! The joint palette is the GPU scene's: [`Characters::set_pose`] takes a plain slice of joint
//! matrices (model space, already multiplied by the inverse bind matrices), so this crate does
//! not depend on `euc_animation`. Animation's `SkinningPalette` is camera-relative world space;
//! the game client writes an animated ECS character's [`CharacterPose`] in model space
//! (`euc_client::install_character_poses`, CHAR-18).
//!
//! Crowd bodies (CHAR-07, the spec's LOD2) are drawn from animation textures instead: an
//! [`AnimTexture`] holds a skeleton's clips as bone palettes at 30 Hz (`.manimtex` v1, baked by
//! `euc_client::bake_crowd_atlas`), and [`Crowds`] members are hidden scene instances with a clip
//! and a phase, skinned in the vertex shader and drawn one instanced draw per crowd mesh in the
//! `char.crowd` pass. An ECS entity with a [`CrowdCharacter`] and a [`CrowdFrame`] is drawn that
//! way, and as a character only while it has no `CrowdFrame`.
//!
//! Far and over-cap crowd members (past the LOD table's impostor distance, or past
//! `r.char.lod2_cap`) draw as geometry's impostors instead (CHAR-08): a crowd mesh names an
//! impostor baked from [`crowd_posed_mesh`] ([`Crowds::use_impostors`],
//! [`Crowds::set_impostor`]), and its far members are placements of it.
//!
//! Crowd members cast shadows as characters do (CHAR-25, [`CrowdDesc::cast_shadow`]): bodies
//! depth only into the renderer's shadow views ([`CROWD_SHADOW_PASS`]) and into lighting's maps
//! through [`CharacterFeature::casters`], and impostor members through their group's shadows.
//!
//! An ECS character or crowd body takes its LOD table row from its [`CharacterTier`] component
//! (CHAR-29), `Active` without one: a game marks its pawn `Player`, and
//! `euc_client::install_population_tiers` writes population members' tiers.
//!
//! A crowd member dissolves between its body and its impostor with the renderer's screen door:
//! over a band past the impostor distance (CHAR-28, `r.char.crowd_fade_pct`), and over
//! `r.char.crowd_switch_frames` frames when `r.char.lod2_cap` or its tier turns it (CHAR-31),
//! the cap staying a hard count ([`Crowds::switch_stats`]).
//!
//! A crowd mesh with submeshes (up to [`MAX_CROWD_PARTS`]) draws one instanced draw a part, each
//! in the material its pedestrian's outfit gives ([`Crowds::add_part_variants`],
//! [`Crowds::look_parts`]), and an outfit may have its own impostor bake
//! ([`Crowds::set_outfit_impostor`]); shadows draw the whole mesh (CHAR-32), split per part
//! when a part is alpha-cut. A crowd mesh's part can take CHAR-20's coverage
//! ([`Crowds::set_part_coverage`]): it is cut on bodies, in the renderer's shadow views and
//! lighting's maps, on the promoted character, and in an impostor baked masked (CHAR-35). A
//! member with a skin profile ([`Crowds::set_skin`], or its entity's [`CharacterSkin`]) draws
//! its first part with the skin model, its family and its mesh's bind-pose curvature, as its
//! promoted character does (CHAR-33).
//! A member fading out of a clip ([`Crowds::set_fade_from`], or its entity's [`CrowdClipFade`])
//! draws the mix of its two clips' palettes, blended once a frame into rows its atlas reserves
//! and read as a one-frame clip, with no shader change (ANIM-27).

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod anim_texture;
mod appearance;
mod blob;
mod casters;
mod components;
mod crowd;
pub mod eye;
mod feature;
mod lod;
mod lut;
pub mod normal_map;
pub mod part_maps;
pub mod parts;
mod sample;
pub mod sheen;
pub mod skin;
pub mod teeth;

#[cfg(feature = "tools")]
pub use agent_surface::{CharSurface, CHAR_VIEW_SIZE};
pub use anim_texture::{
    AnimTexture, AnimTextureClip, AnimTextureError, CrowdClip, ANIMTEX_MAGIC, ANIMTEX_VERSION,
    CROWD_BAKE_HZ, MAX_ANIMTEX_DIM,
};
pub use appearance::{
    appearance_variant, CrowdVariant, CrowdVariantTable, APPEARANCE_SALT, MAX_VARIANTS,
    VARIANT_TABLE_VERSION,
};
pub use blob::{
    blob_coverage, BlobId, BlobShadow, BlobShadowStats, BlobShadows, BLOB_APPLY_PASS, BLOB_MASK,
    BLOB_MASK_PASS,
};
pub use components::{
    CharacterBlobShadow, CharacterMorphWeights, CharacterParts, CharacterPose, CharacterSkin,
    CrowdCharacter, CrowdClipFade, CrowdFrame, PartLook, SkinnedCharacter,
};
pub use crowd::{
    crowd_posed_mesh, crowd_skin_wgsl, CrowdAtlasId, CrowdBandStats, CrowdClipFadeStats, CrowdDesc,
    CrowdFadeFrom, CrowdForm, CrowdId, CrowdImpostorStats, CrowdLook, CrowdMeshId,
    CrowdRenderBatch, CrowdShadowStats, CrowdStats, CrowdSwitchStats, CrowdVariantsId, Crowds,
    CROWD_CLIP_FADE_ROWS, CROWD_GROUP_FADE_SHIFT, CROWD_GROUP_NO_SHADOW, CROWD_GROUP_VARIANT_SHIFT,
    CROWD_IMPOSTOR_SCOPE, CROWD_PASS, CROWD_SHADOW_PASS, CROWD_SKIN_WGSL, MAX_CROWD_PARTS,
};
pub use euc_geometry::{
    morph_point, skin_normal, skin_normal_dq, skin_point, skin_point_dq, skin_vertex_rows,
    MorphTarget, MorphTargets, PassTimings, SkinWeights, Skinning, SkinningMethod,
};
pub use eye::{
    eye_shading_model, iris_mask, EyeProfile, CORNEA_IOR, EYE_F0, EYE_IRIS_NORM, EYE_MODEL_ID,
    EYE_PARAM_BITS, EYE_WGSL, IRIS_DEPTH_MAX_MM,
};
pub use feature::cloth::{
    CharacterCloth, CharacterClothDesc, ClothLodMesh, ClothPart, ClothPose, ClothStats, ClothUse,
};
pub use feature::{
    CharacterDebugView, CharacterDesc, CharacterFeature, CharacterId, CharacterLodMesh,
    CharacterLods, CharacterMeshId, CharacterStats, Characters, SkinFamilyConflict, SkinnedVertex,
    DEFORMED, DEFORMED_STRIDE, PROFILE_PALETTE,
};
pub use lod::{
    screen_distance, CharacterLod, CharacterLodChain, CharacterTier, LOD_HYSTERESIS,
    REFERENCE_FOV_Y_DEG,
};
pub use normal_map::{perturb_normal, unpack_normal, CharacterNormalMap};
pub use part_maps::{apply_part_maps, PartMaps, PartSurface, PartTexels};
pub use parts::{part_domain, part_opacity, PartCoverage, PartDomain};
pub use sample::{middle_ring_ratio, twist_arm_mesh, twist_pose, ARM_LENGTH, ARM_RADIUS};
pub use sheen::{cloth_shading_model, ClothSheen, CLOTH_MODEL_ID, CLOTH_PARAM_BITS, CLOTH_WGSL};
pub use skin::{
    curvature_slot, skin_lut_layer, skin_lut_sample, skin_param, skin_shading_model,
    vertex_curvature, SKIN_CURVATURE_MAX_INV_M, SKIN_LUT, SKIN_LUT_FAMILIES, SKIN_LUT_SIZE,
    SKIN_MODEL_ID, SKIN_PARAM_BITS, SKIN_WGSL,
};
pub use teeth::{teeth_shading_model, TeethProfile, TEETH_MODEL_ID, TEETH_PARAM_BITS, TEETH_WGSL};

use euc_renderer::{MaterialParams, RenderError, ShadingModelDesc};

/// The character shading models, for the materials registry: skin, eye, teeth and cloth.
pub fn shading_models() -> Vec<ShadingModelDesc> {
    vec![
        skin_shading_model(),
        eye_shading_model(),
        teeth_shading_model(),
        cloth_shading_model(),
    ]
}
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
    #[error("a skin profile's mean free path must be finite and positive")]
    InvalidSkin,
    #[error("a normal map's strength must be finite and not negative")]
    InvalidNormalMap,
    #[error("a mesh's LODs: {0}")]
    InvalidLods(String),
    #[error("a part coverage's cutoff must be finite and in 0..=1")]
    InvalidCoverage,
    #[error("a fabric's sheen needs an amount in 0..=1 and a finite roughness")]
    InvalidSheen,
    #[error(
        "a blob shadow's radius must be finite and positive, its strength in 0..=1 and its \
         heights finite and not negative"
    )]
    InvalidBlobShadow,
    #[error("unknown blob shadow {0:?}")]
    UnknownBlob(BlobId),
    #[error("a simulated garment: {0}")]
    InvalidCloth(String),
    #[error("part {part} of a mesh with {parts} parts")]
    UnknownPart { part: u32, parts: usize },
    #[error("unknown crowd mesh {0:?}")]
    UnknownCrowdMesh(CrowdMeshId),
    #[error("unknown crowd member {0:?}")]
    UnknownCrowd(CrowdId),
    #[error("unknown animation texture {0:?}")]
    UnknownAtlas(CrowdAtlasId),
    #[error("a crowd mesh uses joint {mesh}, but its animation texture has {atlas} joints")]
    CrowdJoints { mesh: u32, atlas: u16 },
    #[error("crowd impostors need a table: call Crowds::use_impostors first")]
    NoImpostorTable,
    #[error("unknown crowd variant table {0:?}")]
    UnknownVariants(CrowdVariantsId),
    #[error("{0}")]
    Variants(String),
    #[error(transparent)]
    AnimTexture(#[from] AnimTextureError),
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error(transparent)]
    Rhi(#[from] RhiError),
}

/// A character's skin. `albedo` and `roughness` make its standard material
/// ([`Self::standard_material`]); with [`Characters::set_skin`] the character also draws with the
/// skin shading model, whose table layer `family` is made from `mean_free_path_mm`.
/// `transmission` is kept for CHAR-09.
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
