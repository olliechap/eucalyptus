//! The post-process domain (MAT-17): a material that says what one pixel of a view becomes,
//! from the view's colour and depth. Post (`euc_post`) draws a view's post materials in order
//! over its HDR image, before the exposure and the grade, each as one full-screen pass with
//! [`crate::POST_TEMPLATE_WGSL`]'s entries; [`MaterialRuntime::post_draw`] gives the pipeline
//! and the instance's group 3, and the caller binds the inputs (group 1) and the draw's block
//! (group 2) with the layouts below. [`twin`] is the template's blend on the CPU.
//!
//! [`MaterialRuntime::post_draw`]: crate::MaterialRuntime::post_draw

use euc_rhi::{
    BindGroup, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, Format, PipelineHandle,
    SamplerKind, ShaderStages,
};

/// The format of the target a post material draws into: the view's HDR.
pub const POST_FORMAT: Format = Format::Rgba16Float;

/// The size of the draw's block (`MatPostFrame` in the template).
pub const POST_FRAME_BYTES: u64 = 16;

/// `materials.post_inputs`, group 1 of every post pipeline: binding 0 the view's HDR colour
/// (filterable), 1 the opaque scene's depth, 2 a filtering sampler (linear, clamped to the
/// edge, which the caller makes).
pub fn post_inputs_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "materials.post_inputs",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::DEPTH_2D),
            BindGroupLayoutEntry::new(
                2,
                ShaderStages::FRAGMENT,
                BindingType::Sampler(SamplerKind::Filtering),
            ),
        ],
    )
}

/// `materials.post_frame`, group 2 of every post pipeline: binding 0 the draw's block, a
/// uniform buffer of [`POST_FRAME_BYTES`] ([`post_frame_bytes`]).
pub fn post_frame_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "materials.post_frame",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::FRAGMENT,
            BindingType::UniformBuffer,
        )],
    )
}

/// The draw's block for a material drawn at `weight` (0 to 1, clamped by the shader).
pub fn post_frame_bytes(weight: f32) -> [u8; POST_FRAME_BYTES as usize] {
    let mut bytes = [0u8; POST_FRAME_BYTES as usize];
    bytes[..4].copy_from_slice(&weight.to_le_bytes());
    bytes
}

/// What a caller binds to draw one post material this frame: the pipeline and group 3. Valid
/// until the next `begin_frame`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostDraw {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
}

/// The CPU twin of [`crate::POST_TEMPLATE_WGSL`], term for term.
pub mod twin {
    /// How far along the view the sky is, in metres (`POST_SKY_DEPTH_M`): what
    /// `material.scene_depth`'s `linear` reads where nothing was drawn.
    pub const SKY_DEPTH_M: f32 = 1_000_000.0;

    /// `mat_post_blend`: the material's colour (`emissive`, never negative) over `scene` by
    /// `opacity` times the draw's `weight`, each kept between 0 and 1. The scene's alpha stays.
    pub fn blend(scene: [f32; 4], emissive: [f32; 3], opacity: f32, weight: f32) -> [f32; 4] {
        let t = opacity.clamp(0.0, 1.0) * weight.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a * (1.0 - t) + b * t;
        [
            mix(scene[0], emissive[0].max(0.0)),
            mix(scene[1], emissive[1].max(0.0)),
            mix(scene[2], emissive[2].max(0.0)),
            scene[3],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use super::*;

    #[test]
    fn the_twin_constants_match_the_template() {
        assert!(crate::POST_TEMPLATE_WGSL.contains(&format!(
            "const POST_SKY_DEPTH_M: f32 = {:.1};",
            SKY_DEPTH_M
        )));
        // The template's groups are these layouts' bindings.
        let inputs = post_inputs_layout_desc();
        for (binding, name) in [(0, "post_color"), (1, "post_depth"), (2, "post_sampler")] {
            assert!(inputs.entries.iter().any(|e| e.binding == binding));
            assert!(crate::POST_TEMPLATE_WGSL
                .contains(&format!("@group(1) @binding({binding}) var {name}:")));
        }
        assert!(crate::POST_TEMPLATE_WGSL
            .contains("@group(2) @binding(0) var<uniform> u_post: MatPostFrame;"));
        assert_eq!(post_frame_layout_desc().entries.len(), 1);
    }

    #[test]
    fn a_blend_is_the_scene_until_opacity_and_weight_bring_the_material_in() {
        let scene = [2.0, 1.0, 0.5, 0.25];
        let red = [4.0, 0.0, 0.0];
        assert_eq!(blend(scene, red, 0.0, 1.0), scene);
        assert_eq!(blend(scene, red, 1.0, 0.0), scene);
        assert_eq!(blend(scene, red, 1.0, 1.0), [4.0, 0.0, 0.0, 0.25]);
        assert_eq!(blend(scene, red, 0.5, 1.0), [3.0, 0.5, 0.25, 0.25]);
        // Opacity and weight multiply, and each is kept between 0 and 1.
        assert_eq!(blend(scene, red, 0.5, 0.5), blend(scene, red, 0.25, 1.0));
        assert_eq!(blend(scene, red, 3.0, -1.0), scene);
        assert_eq!(blend(scene, red, 3.0, 9.0), [4.0, 0.0, 0.0, 0.25]);
        // A negative colour is none.
        assert_eq!(blend(scene, [-1.0; 3], 1.0, 1.0), [0.0, 0.0, 0.0, 0.25]);
    }

    #[test]
    fn the_frame_block_holds_the_weight() {
        let bytes = post_frame_bytes(0.625);
        assert_eq!(bytes.len() as u64, POST_FRAME_BYTES);
        assert_eq!(f32::from_le_bytes(bytes[..4].try_into().unwrap()), 0.625);
        assert!(bytes[4..].iter().all(|b| *b == 0));
    }
}
