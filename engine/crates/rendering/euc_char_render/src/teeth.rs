//! The teeth shading model (CHAR-03): enamel that lets light through.
//!
//! Teeth are a character of their own (the teeth and gums mesh, posed by the jaw) with a
//! [`TeethProfile`] ([`crate::Characters::set_teeth`]). The model word's parameter holds the
//! profile's translucency in four bits; the metallic slot keeps the material's metallic (0), as
//! for the standard model.
//!
//! Lighting ([`TEETH_WGSL`]) evaluates a wrapped diffuse, `max((n·l + w) / (1 + w)², 0)` with
//! `w = translucency / 2`, so light reaches a little past the terminator the way it scatters
//! through enamel and dentine, normalised so the wrap adds no energy over the hemisphere (near the terminator a single
//! direction can return more than it receives); and the standard GGX
//! specular of a dielectric over it. The mouth's own darkening comes from the scene's shadows
//! and ambient occlusion, not from the model.

use euc_renderer::{MaterialParams, ModelWeather, ShadingModelDesc};

/// The teeth model's id in the model word.
pub const TEETH_MODEL_ID: u8 = 3;
/// Parameter bits teeth use: the translucency, 0 to 15.
pub const TEETH_PARAM_BITS: u8 = 4;

/// The teeth model's evaluation in the lighting resolve (see `euc_renderer::shading_model`).
pub const TEETH_WGSL: &str = r#"
const TEETH_PI: f32 = 3.14159265;

fn teeth_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let w = f32(param & 15u) / 30.0;
    let wrapped = max((dot(n, l) + w) / ((1.0 + w) * (1.0 + w)), 0.0);
    return base / TEETH_PI * wrapped + brdf_cos(n, v, l, vec3<f32>(0.0), roughness, 0.0);
}
"#;

/// The teeth model's description, for the materials registry.
pub fn teeth_shading_model() -> ShadingModelDesc {
    ShadingModelDesc {
        id: TEETH_MODEL_ID,
        name: "teeth".into(),
        uses_metallic_slot: false,
        param_bits: TEETH_PARAM_BITS,
        lit_from_behind: false,
        weather: ModelWeather::DRY,
        extra_gbuffer_bytes: 0,
        wgsl: TEETH_WGSL.into(),
        direct_entry: "teeth_direct".into(),
        resources: Vec::new(),
    }
}

/// Teeth: their material and how much light passes through them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeethProfile {
    /// Linear enamel colour.
    pub albedo: [f32; 3],
    pub roughness: f32,
    /// 0 opaque to 1 the widest wrap (half a unit of `n·l` past the terminator).
    pub translucency: f32,
}

impl TeethProfile {
    /// Teeth of `albedo` with a typical enamel roughness and translucency.
    pub fn with_albedo(albedo: [f32; 3]) -> Self {
        Self {
            albedo,
            roughness: 0.3,
            translucency: 0.5,
        }
    }

    /// The model word's parameter: the translucency in sixteen steps.
    pub fn param(&self) -> u32 {
        (self.translucency.clamp(0.0, 1.0) * 15.0).round() as u32
    }

    /// The standard material the teeth draw with: their albedo and roughness, no metal.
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
    fn translucency_quantises_into_the_parameter() {
        let teeth = |t| TeethProfile {
            translucency: t,
            ..TeethProfile::with_albedo([0.9; 3])
        };
        assert_eq!(teeth(0.0).param(), 0);
        assert_eq!(teeth(0.5).param(), 8);
        assert_eq!(teeth(1.0).param(), 15);
        assert_eq!(teeth(3.0).param(), 15);
        assert!(teeth_shading_model().max_param() >= teeth(1.0).param());
    }
}
