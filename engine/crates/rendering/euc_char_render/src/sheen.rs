//! The cloth shading model (CHAR-44): the soft pale edge that fuzz gives wool, felt, velvet and
//! brushed cotton.
//!
//! Any part of a character takes a [`ClothSheen`]
//! ([`crate::Characters::set_part_sheen`]). The model word's parameter holds its roughness and
//! the metallic slot its amount, so cloth is never metal. A material graph uses the model by its
//! number alone, `shading_model` 5: its `metallic` output is then the amount, and the parameter
//! 0 a graph writes means a roughness of 0.7.
//!
//! Lighting ([`CLOTH_WGSL`]) adds a lobe of upright fibres (Estevez and Kulla's inverted
//! Gaussian, with Neubelt and Pettineo's visibility) to the standard model. Its colour is half
//! white and half the fabric's, so black velvet keeps its edge. The standard model is first
//! scaled by one less a fitted bound on the share of light the lobe sends back, for the view or
//! the light, whichever is larger. So a fabric never returns more than arrives where the
//! standard model does not, and swapping view and light changes nothing. Below a roughness of
//! 0.5 the lobe alone would return too much at grazing angles, and above 0.8 the dark middle of a
//! fabric shrinks to a small spot that slides over it, which is why the range is 0.5 to 0.8.
//!
//! The lobe is even all round the normal: satin, silk and brushed cloth, whose shine follows
//! the thread, are CHAR-49. Area lights, the sky and bounced light shade a fabric as the
//! standard dielectric (CHAR-50).

use euc_renderer::{ModelWeather, ShadingModelDesc};
use serde::{Deserialize, Serialize};

/// The cloth model's id in the model word. Characters hold 1 to 3 and `euc_materials`' leaves 4.
pub const CLOTH_MODEL_ID: u8 = 5;
/// Parameter bits cloth uses: the sheen's roughness, 1 to 127, and 0 for 0.7.
pub const CLOTH_PARAM_BITS: u8 = 7;

/// The cloth model's evaluation in the lighting resolve (see `euc_renderer::shading_model`).
pub const CLOTH_WGSL: &str = r#"
const CLOTH_PI: f32 = 3.14159265;

fn cloth_roughness(param: u32) -> f32 {
    let p = param & 127u;
    // A select evaluates both: for 0 the first is off the range but finite.
    return select(0.5 + (f32(p) - 1.0) / 420.0, 0.7, p == 0u);
}

// At least the share of light the lobe below sends towards a view at cosine c, and below 1.
fn cloth_albedo(c: f32, r: f32) -> f32 {
    let x = 1.0 - c;
    let t = 2.0 * r - 1.0;
    let k0 = 0.036 + t * (0.148 - 0.035 * t);
    let k1 = 0.878 + t * (-0.251 + 0.191 * t);
    let k2 = -1.843 + t * (1.490 - 1.326 * t);
    let k3 = 1.871 + t * (-1.961 + 1.484 * t);
    return k0 + x * (k1 + x * (k2 + x * k3));
}

fn cloth_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let nv = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let r = cloth_roughness(param);
    let amount = clamp(slot, 0.0, 1.0);
    let nh = clamp(dot(n, normalize(v + l)), 0.0, 1.0);
    let inv = 1.0 / (r * r);
    let d = (2.0 + inv) * pow(max(1.0 - nh * nh, 1e-7), 0.5 * inv) / (2.0 * CLOTH_PI);
    let vis = 1.0 / (4.0 * (nl + nv - nl * nv));
    let tint = vec3<f32>(0.5) + 0.5 * clamp(base, vec3<f32>(0.0), vec3<f32>(1.0));
    let most = amount * max(tint.x, max(tint.y, tint.z));
    let keep = 1.0 - most * max(cloth_albedo(nv, r), cloth_albedo(min(nl, 1.0), r));
    return brdf_cos(n, v, l, base, roughness, 0.0) * keep + tint * (amount * d * vis * nl);
}
"#;

/// The cloth model's description, for the materials registry.
pub fn cloth_shading_model() -> ShadingModelDesc {
    ShadingModelDesc {
        id: CLOTH_MODEL_ID,
        name: "cloth".into(),
        uses_metallic_slot: true,
        param_bits: CLOTH_PARAM_BITS,
        lit_from_behind: false,
        weather: ModelWeather {
            darkens: 60,
            smooths: 40,
            snow: false,
        },
        extra_gbuffer_bytes: 0,
        wgsl: CLOTH_WGSL.into(),
        direct_entry: "cloth_direct".into(),
        resources: Vec::new(),
    }
}

/// The fuzz on a fabric, seen as a pale edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClothSheen {
    /// 0 none to 1 the most; velvet about 1, wool 0.5, smooth cotton 0.1.
    pub amount: f32,
    /// 0.5 a narrow edge to 0.8 a wide bloom. Clamped to that range.
    pub roughness: f32,
}

impl ClothSheen {
    /// Both numbers are finite and the amount is in 0..=1.
    pub fn is_valid(&self) -> bool {
        self.roughness.is_finite() && (0.0..=1.0).contains(&self.amount)
    }

    /// The model word's parameter: the roughness in 127 steps, 1 to 127. 0 is kept for a
    /// material graph, which can only write 0, and means 0.7.
    pub fn param(&self) -> u32 {
        1 + ((self.roughness.clamp(0.5, 0.8) - 0.5) * 420.0).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roughness_goes_in_the_parameter() {
        let sheen = |roughness| ClothSheen {
            amount: 1.0,
            roughness,
        };
        for (roughness, param) in [(0.0, 1), (0.5, 1), (0.65, 64), (0.8, 127), (9.0, 127)] {
            assert_eq!(sheen(roughness).param(), param, "roughness {roughness}");
            assert!(param <= cloth_shading_model().max_param());
        }
    }
}
