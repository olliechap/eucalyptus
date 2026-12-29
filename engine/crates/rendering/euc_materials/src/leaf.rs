//! Thin surfaces that let light through (MAT-25): leaves, paper, cloth.
//!
//! [`crate::MaterialInstance::light_through`] picks this shading model for an instance of a
//! Surface or Masked material and gives it its amount. Light from the side a pixel's normal
//! faces is the standard model's. Light from behind arrives as diffuse light in the base
//! colour, times the amount, so a leaf seen against the sun is lit in its own green and casts
//! the same shadow it did. Point and spot lights pass through the same way; area lights, the sky
//! and bounced light treat the surface as opaque.

use euc_renderer::deferred::model_word;
use euc_renderer::{ModelWeather, ShadingModelDesc};

/// The leaf model's id. The character models hold 1 to 3.
pub const LEAF_MODEL_ID: u8 = 4;
/// All seven parameter bits hold the amount.
pub const LEAF_PARAM_BITS: u8 = 7;

/// The leaf model's direct light.
pub const LEAF_WGSL: &str = r#"
fn leaf_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let behind = max(-dot(n, l), 0.0) * f32(param & 127u) / 127.0;
    return brdf_cos(n, v, l, base, roughness, slot) + base * (1.0 - slot) / 3.14159265359 * behind;
}
"#;

/// The leaf model's description, for
/// [`crate::MaterialRuntime::register_shading_model`]. The client registers it.
pub fn leaf_shading_model() -> ShadingModelDesc {
    ShadingModelDesc {
        id: LEAF_MODEL_ID,
        name: "leaf".into(),
        uses_metallic_slot: false,
        param_bits: LEAF_PARAM_BITS,
        lit_from_behind: true,
        weather: ModelWeather {
            darkens: 10,
            smooths: 40,
            snow: true,
        },
        extra_gbuffer_bytes: 0,
        wgsl: LEAF_WGSL.into(),
        direct_entry: "leaf_direct".into(),
        resources: Vec::new(),
    }
}

/// The model word of a surface that lets `amount` of the light through; 0, the standard model,
/// for none. An amount too small for the parameter's steps counts as none.
pub fn leaf_model_word(amount: f32) -> u32 {
    let amount = if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        0.0
    };
    match (amount * 127.0).round() as u32 {
        0 => 0,
        param => model_word(LEAF_MODEL_ID, param),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::deferred::decode_model_word;

    #[test]
    fn the_amount_goes_in_the_parameter() {
        assert_eq!(leaf_model_word(0.0), 0);
        assert_eq!(leaf_model_word(f32::NAN), 0);
        assert_eq!(leaf_model_word(-1.0), 0);
        for (amount, param) in [(1.0, 127), (7.0, 127), (0.5, 64)] {
            let word = leaf_model_word(amount);
            assert_eq!(decode_model_word(word as f32), (LEAF_MODEL_ID, param));
        }
    }
}
