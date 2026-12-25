//! The UI domain (MAT-18): a material that shades one pixel of a UI quad from its uv and tint.
//! The UI renderer (`euc_ui`) draws a material quad in its place in the draw list with
//! [`crate::UI_TEMPLATE_WGSL`]'s entries: [`MaterialRuntime::ui_draw`] gives the pipeline and
//! the instance's group 3.
//!
//! This module is the contract between the two crates. A material quad is an instance in the
//! UI's own format ([`ui_instance_layout`]), and a UI material's pipeline has the UI's groups
//! 0 to 2 ([`ui_globals_layout_desc`], [`ui_textures_layout_desc`], [`ui_depth_layout_desc`]),
//! so the UI renderer's bound groups stay bound when it switches to a material's pipeline. The
//! UI renderer makes its own layouts from these. [`twin`] is the template's colour on the CPU.
//!
//! [`MaterialRuntime::ui_draw`]: crate::MaterialRuntime::ui_draw

use euc_rhi::{
    BindGroup, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, PipelineHandle,
    ShaderStages, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

/// Bytes of one UI instance: ten `vec4<f32>` (the quad, its uv rect, the region inside the
/// clip, the tint, a second colour, the kind and its parameters, the occluder, two rounded clips
/// and their radii).
pub const UI_INSTANCE_BYTES: u64 = 160;

/// A UI instance's kind (`params.x`) for a material quad. The UI's own shader never draws it.
pub const UI_KIND_MATERIAL: f32 = 10.0;

/// The UI's instance buffer: one instance a quad, ten `Float32x4` at locations 0 to 9.
pub fn ui_instance_layout() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: UI_INSTANCE_BYTES,
        step: VertexStepMode::Instance,
        attributes: (0..10)
            .map(|i| VertexAttribute {
                location: i,
                format: VertexFormat::Float32x4,
                offset: u64::from(i) * 16,
            })
            .collect(),
    }
}

/// `euc_ui.globals`, group 0: the target size, the colour mode, the white and the view's
/// projection terms (`MatUiGlobals` in the template, `Globals` in the UI's shader).
pub fn ui_globals_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "euc_ui.globals",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::VERTEX_FRAGMENT,
            BindingType::UniformBuffer,
        )],
    )
}

/// `euc_ui.textures`, group 1: the UI's glyph page and image. A material reads neither.
pub fn ui_textures_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "euc_ui.textures",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
        ],
    )
}

/// `euc_ui.scene_depth`, group 2: the scene's depth the UI hides occluded runs with. A
/// material reads none.
pub fn ui_depth_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "euc_ui.scene_depth",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::VERTEX,
            BindingType::DEPTH_2D,
        )],
    )
}

/// What the UI renderer binds to draw one material's quads this frame: the pipeline for its
/// target format and group 3. Valid until the next `begin_frame`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiMaterialDraw {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
}

/// The CPU twin of [`crate::UI_TEMPLATE_WGSL`], term for term.
pub mod twin {
    /// `mat_ui_linear`: an sRGB-encoded value to linear.
    pub fn srgb_decode(c: f32) -> f32 {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    /// `mat_ui_srgb`: a linear value to sRGB.
    pub fn srgb_encode(c: f32) -> f32 {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }

    /// `mat_ui_shade`: a material's linear colour and opacity as the UI writes a colour, with
    /// straight alpha. On a linear target (`linear`: sRGB or float formats) the colour times
    /// `white`, never negative; on a plain `Unorm` target the colour, kept between 0 and 1,
    /// sRGB-encoded.
    pub fn shade(color: [f32; 3], opacity: f32, linear: bool, white: f32) -> [f32; 4] {
        let a = opacity.clamp(0.0, 1.0);
        let rgb = if linear {
            color.map(|c| c.max(0.0) * white)
        } else {
            color.map(|c| srgb_encode(c.clamp(0.0, 1.0)))
        };
        [rgb[0], rgb[1], rgb[2], a]
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use super::*;

    #[test]
    fn the_twin_matches_the_template() {
        let t = crate::UI_TEMPLATE_WGSL;
        assert!(t.contains("if (c <= 0.04045) {") && t.contains("pow((c + 0.055) / 1.055, 2.4)"));
        assert!(
            t.contains("if (c <= 0.0031308) {") && t.contains("1.055 * pow(c, 1.0 / 2.4) - 0.055")
        );
        assert!(t.contains("@group(0) @binding(0) var<uniform> u_ui: MatUiGlobals;"));
        assert!(t.contains(&format!(
            "const UI_KIND_MATERIAL: f32 = {UI_KIND_MATERIAL:.1};"
        )));
        // Ten vec4s at locations 0 to 9, as the layout says.
        for location in 0..10 {
            assert!(
                t.contains(&format!("@location({location}) ")),
                "location {location}"
            );
        }
        let layout = ui_instance_layout();
        assert_eq!(layout.attributes.len(), 10);
        assert_eq!(layout.stride, 10 * 16);
    }

    #[test]
    fn shade_writes_linear_or_srgb_as_the_ui_does() {
        // Round trips, and the curve's two pieces meet.
        for c in [0.0, 0.002, 0.04045, 0.2, 0.5, 1.0] {
            assert!((srgb_decode(srgb_encode(c)) - c).abs() < 1e-5, "{c}");
        }
        assert!((srgb_encode(0.003_130_8) - 0.040_45).abs() < 1e-4);
        // A linear target takes the colour times the white; a Unorm one its sRGB values.
        assert_eq!(
            shade([0.5, 2.0, -1.0], 0.25, true, 2.0),
            [1.0, 4.0, 0.0, 0.25]
        );
        let unorm = shade([0.2, 2.0, -1.0], 3.0, false, 2.0);
        assert!((unorm[0] - srgb_encode(0.2)).abs() < 1e-6);
        for (got, want) in unorm[1..].iter().zip([1.0, 0.0, 1.0]) {
            assert!((got - want).abs() < 1e-6, "{unorm:?}");
        }
    }
}
