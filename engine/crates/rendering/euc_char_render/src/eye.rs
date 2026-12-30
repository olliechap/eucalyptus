//! The eye shading model (CHAR-03): a wet cornea over a sclera and an iris seen through it.
//!
//! An eye is a character of its own (an eyeball mesh posed by the eye joint) with an
//! [`EyeProfile`] ([`crate::Characters::set_eye`]). Its mesh follows the common eye UV
//! convention: a planar projection from the front with the iris centred on `(0.5, 0.5)`, its
//! radius [`EyeProfile::iris_radius_uv`]. The material gives the sclera's colour and the tear
//! film's roughness ([`EyeProfile::standard_material`]).
//!
//! The character draw makes the iris in the G-buffer:
//! - **Iris parallax.** The iris lies [`EyeProfile::iris_depth_mm`] behind the cornea at its
//!   centre, falling to zero at the limbus. The view ray refracted by the cornea
//!   ([`CORNEA_IOR`]) travels that depth before it reaches the iris, so the draw moves the iris
//!   lookup along the ray's tangent offset, turned into UV with the screen-space derivative
//!   frame of the surface. The iris then shifts towards the viewer as the eye turns away, as it
//!   does through a real cornea.
//! - **Iris and pupil.** The albedo is the material's sclera outside the iris, the profile's
//!   iris colour inside it, and black in the pupil ([`EyeProfile::pupil_size`] of the iris
//!   radius), with a soft limbus ring ([`EyeProfile::limbus`]) between them.
//! - The metallic slot holds the iris mask (1 in the iris and pupil, 0 on the sclera); the eye
//!   is a dielectric, so the slot is free.
//!
//! Lighting ([`EYE_WGSL`]) then evaluates, per light:
//! - the sclera as a Lambertian diffuse;
//! - the iris by the light refracted through the cornea (the **refraction approximation**):
//!   Fresnel transmission in, the cosine of the refracted direction against the cornea's normal
//!   (standing in for the iris plane), and Fresnel transmission out, normalised by
//!   [`EYE_IRIS_NORM`] so it adds no energy over the hemisphere, like the teeth wrap. The iris
//!   therefore stays lit when the light comes from the side, where a plain cosine would be
//!   dark;
//! - the **wet highlight**, the tear film's GGX specular, over both, at the material's
//!   roughness.
//!
//! One Fresnel serves both: the tear film's [`EYE_F0`] (CHAR-15), so the highlight reflects
//! what the iris lobe does not transmit.
//!
//! Transmission through the sclera, caustics on the iris and the eye's ambient occlusion are
//! not modelled. The chamber's depth is in world metres, so a scaled eyeball keeps the
//! profile's millimetres. A material graph that names the eye model gets its lighting with the
//! graph's metallic as the iris mask, but no iris, pupil or parallax: only this crate's draw
//! makes those, from the profile.

use euc_renderer::{MaterialParams, ModelWeather, ShadingModelDesc};

/// The eye model's id in the model word.
pub const EYE_MODEL_ID: u8 = 2;
/// Parameter bits the eye uses: none, everything per pixel is in the G-buffer.
pub const EYE_PARAM_BITS: u8 = 0;
/// The cornea's index of refraction: the refraction of the view ray and of the light.
pub const CORNEA_IOR: f32 = 1.376;
/// The tear film's (n ≈ 1.336) reflectance at normal incidence: the Fresnel of the wet highlight
/// and of the iris lobe's transmission alike.
pub const EYE_F0: f32 = 0.0207;
/// The deepest iris [`EyeProfile::iris_depth_mm`] encodes.
pub const IRIS_DEPTH_MAX_MM: f32 = 5.0;
/// `2 ∫₀¹ cos_t(μ)(1 − F(μ)) dμ`, refracted by [`CORNEA_IOR`] with [`EYE_F0`]'s Fresnel: the iris
/// lobe's hemisphere integral over Lambert's. Lighting divides the lobe by it, so the iris adds
/// no energy over the hemisphere.
pub const EYE_IRIS_NORM: f32 = 1.3368;

/// The eye model's evaluation in the lighting resolve (see `euc_renderer::shading_model`).
pub const EYE_WGSL: &str = r#"
const EYE_PI: f32 = 3.14159265;
const EYE_IOR: f32 = 1.376;
const EYE_F0: f32 = 0.0207;
const EYE_IRIS_NORM: f32 = 1.3368;

// Schlick's Fresnel reflectance of the tear film at cosine `c`.
fn eye_fresnel(c: f32) -> f32 {
    return EYE_F0 + (1.0 - EYE_F0) * pow(1.0 - clamp(c, 0.0, 1.0), 5.0);
}

fn eye_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let nl = dot(n, l);
    let sclera = max(nl, 0.0);
    var iris = 0.0;
    if (nl > 0.0) {
        // The light refracted by the cornea, against its normal.
        let cos_t = sqrt(max(1.0 - (1.0 - nl * nl) / (EYE_IOR * EYE_IOR), 0.0));
        iris = cos_t * (1.0 - eye_fresnel(nl)) * (1.0 - eye_fresnel(dot(n, v))) / EYE_IRIS_NORM;
    }
    let diffuse = base / EYE_PI * mix(sclera, iris, clamp(slot, 0.0, 1.0));
    // Metallic 1 with base EYE_F0: the lobe's Fresnel is the tear film's, with no diffuse.
    return diffuse + brdf_cos(n, v, l, vec3<f32>(EYE_F0), roughness, 1.0);
}
"#;

/// The eye model's description, for the materials registry.
pub fn eye_shading_model() -> ShadingModelDesc {
    ShadingModelDesc {
        id: EYE_MODEL_ID,
        name: "eye".into(),
        uses_metallic_slot: true,
        param_bits: EYE_PARAM_BITS,
        lit_from_behind: false,
        weather: ModelWeather::DRY,
        extra_gbuffer_bytes: 0,
        wgsl: EYE_WGSL.into(),
        direct_entry: "eye_direct".into(),
        resources: Vec::new(),
    }
}

/// An eye: what its draw needs to make the iris, and its material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeProfile {
    /// Linear sclera colour.
    pub sclera: [f32; 3],
    /// Linear iris colour.
    pub iris: [f32; 3],
    /// The iris radius in UV units around `(0.5, 0.5)`, at most 0.5.
    pub iris_radius_uv: f32,
    /// The pupil's radius as a fraction of the iris's, 0 to 1.
    pub pupil_size: f32,
    /// The cornea's height over the iris at its centre, in millimetres (an adult's anterior
    /// chamber is about 2.5 to 3), up to [`IRIS_DEPTH_MAX_MM`]; 0 turns parallax off.
    pub iris_depth_mm: f32,
    /// Half the width of the soft rings at the limbus and the pupil, as a fraction of the iris
    /// radius.
    pub limbus: f32,
    /// The tear film's roughness: the wet highlight's.
    pub roughness: f32,
}

impl EyeProfile {
    /// A brown eye of typical proportions.
    pub fn with_iris(iris: [f32; 3]) -> Self {
        Self {
            sclera: [0.8, 0.77, 0.72],
            iris,
            iris_radius_uv: 0.16,
            pupil_size: 0.35,
            iris_depth_mm: 2.5,
            limbus: 0.08,
            roughness: 0.08,
        }
    }

    /// The standard material the eye draws with: the sclera and the tear film's roughness.
    pub fn standard_material(&self) -> MaterialParams {
        MaterialParams {
            base_color: [
                self.sclera[0].clamp(0.0, 1.0),
                self.sclera[1].clamp(0.0, 1.0),
                self.sclera[2].clamp(0.0, 1.0),
                1.0,
            ],
            emissive: [0.0; 3],
            roughness: self.roughness.clamp(0.0, 1.0),
            metallic: 0.0,
            occlusion: 1.0,
        }
    }

    /// The two words the draw reads: the iris colour (square root, so dark irises keep their
    /// steps) and pupil size as 8-bit units, then the iris radius, depth and limbus.
    pub fn draw_words(&self) -> [u32; 2] {
        let unit = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let pack =
            |a: f32, b: f32, c: f32, d: f32| unit(a) | unit(b) << 8 | unit(c) << 16 | unit(d) << 24;
        [
            pack(
                self.iris[0].max(0.0).sqrt(),
                self.iris[1].max(0.0).sqrt(),
                self.iris[2].max(0.0).sqrt(),
                self.pupil_size,
            ),
            pack(
                self.iris_radius_uv * 2.0,
                self.iris_depth_mm / IRIS_DEPTH_MAX_MM,
                self.limbus,
                0.0,
            ),
        ]
    }
}

/// The draw's iris: the G-buffer albedo and iris mask of an eye pixel. Shared by the
/// character draw's WGSL, which defines `eye_v` and `EYE_IOR` around it.
pub(crate) const EYE_SURFACE_WGSL: &str = r#"
struct EyeSurface {
    albedo: vec3<f32>,
    mask: f32,
};

// The iris at `uv` on the cornea with normal `n`, seen along `v` (towards the viewer), given the
// surface's screen derivatives and the draw's two eye words.
fn eye_surface(uv: vec2<f32>, n: vec3<f32>, v: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>, sclera: vec3<f32>, w0: u32, w1: u32) -> EyeSurface {
    let colour = unpack4x8unorm(w0);
    let shape = unpack4x8unorm(w1);
    let radius = max(shape.x * 0.5, 1e-4);
    let depth = shape.y * EYE_DEPTH_MAX_M;
    let limbus = max(shape.z, 1e-3);
    var c = uv - vec2<f32>(0.5);
    let r0 = length(c) / radius;
    if (depth > 0.0 && r0 < 1.0 + limbus) {
        // The view ray refracted into the eye travels the chamber's depth here, which falls
        // from `depth` at the centre to 0 at the limbus, before it meets the iris.
        let nv = clamp(dot(n, v), 0.0, 1.0);
        let cos_t = sqrt(max(1.0 - (1.0 - nv * nv) / (EYE_IOR * EYE_IOR), 0.0));
        let refracted = -v / EYE_IOR + n * (nv / EYE_IOR - cos_t);
        let h = depth * max(1.0 - r0 * r0, 0.0);
        let offset = refracted * (h / max(cos_t, 0.1));
        let tangent = offset - n * dot(offset, n);
        // World to UV: the gradients of u and v in the surface's plane.
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        let det = dot(dp1, dp2perp);
        if (det != 0.0) {
            let gu = (dp2perp * duv1.x + dp1perp * duv2.x) / det;
            let gv = (dp2perp * duv1.y + dp1perp * duv2.y) / det;
            c = c + vec2<f32>(dot(tangent, gu), dot(tangent, gv));
        }
    }
    let r = length(c) / radius;
    let mask = 1.0 - smoothstep(1.0 - limbus, 1.0 + limbus, r);
    let pupil = 1.0 - smoothstep(colour.a - limbus, colour.a + limbus, r);
    let iris = colour.rgb * colour.rgb * (1.0 - pupil);
    return EyeSurface(mix(sclera, iris, mask), mask);
}
"#;

/// The iris mask of an eye pixel at UV distance `r` from the iris centre (in iris radii,
/// after parallax): the CPU twin of the draw's mask, for tests.
pub fn iris_mask(r: f32, limbus: f32) -> f32 {
    let limbus = limbus.max(1e-3);
    let (a, b) = (1.0 - limbus, 1.0 + limbus);
    let t = ((r - a) / (b - a)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_words_pack_the_profile() {
        let eye = EyeProfile {
            iris: [0.25, 0.0, 1.0],
            pupil_size: 0.4,
            iris_radius_uv: 0.2,
            iris_depth_mm: 2.5,
            limbus: 0.1,
            ..EyeProfile::with_iris([0.0; 3])
        };
        let [a, b] = eye.draw_words();
        assert_eq!(a & 255, 128, "sqrt(0.25) = 0.5");
        assert_eq!(a >> 8 & 255, 0);
        assert_eq!(a >> 16 & 255, 255);
        assert_eq!(a >> 24, 102);
        assert_eq!(b & 255, 102, "0.2 of 0.5");
        assert_eq!(b >> 8 & 255, 128, "2.5 of 5 mm");
        assert_eq!(b >> 16 & 255, 26);
        assert_eq!(b >> 24, 0);
    }

    #[test]
    fn iris_lobe_adds_no_energy() {
        let f0 = f64::from(EYE_F0);
        let ior = f64::from(CORNEA_IOR);
        let steps = 10_000;
        let integral: f64 = (0..steps)
            .map(|i| {
                let mu = (i as f64 + 0.5) / steps as f64;
                let cos_t = (1.0 - (1.0 - mu * mu) / (ior * ior)).max(0.0).sqrt();
                let fresnel = f0 + (1.0 - f0) * (1.0 - mu).powi(5);
                cos_t * (1.0 - fresnel)
            })
            .sum::<f64>()
            * 2.0
            / steps as f64;
        let normalised = integral / f64::from(EYE_IRIS_NORM);
        assert!(normalised <= 1.0 + 1e-3, "{normalised}");
        assert!(
            normalised >= 1.0 - 1e-3,
            "{normalised}: the constant has drifted"
        );
        // The shader's copies of the constants match.
        assert!(EYE_WGSL.contains(&format!("EYE_IRIS_NORM: f32 = {EYE_IRIS_NORM:?};")));
        assert!(EYE_WGSL.contains(&format!("EYE_IOR: f32 = {CORNEA_IOR:?};")));
        assert!(EYE_WGSL.contains(&format!("EYE_F0: f32 = {EYE_F0:?};")));
        // The iris lobe's Fresnel is the tear film's, not one of its own.
        assert!(EYE_WGSL
            .contains("return EYE_F0 + (1.0 - EYE_F0) * pow(1.0 - clamp(c, 0.0, 1.0), 5.0);"));
    }

    #[test]
    fn the_eye_f0_is_the_tear_films() {
        let tear_film: f32 = 1.336;
        let f0 = ((tear_film - 1.0) / (tear_film + 1.0)).powi(2);
        assert!((EYE_F0 - f0).abs() < 1e-4, "{f0}");
    }

    #[test]
    fn the_mask_is_one_inside_the_iris_and_zero_outside() {
        assert_eq!(iris_mask(0.0, 0.08), 1.0);
        assert_eq!(iris_mask(0.9, 0.08), 1.0);
        assert!((iris_mask(1.0, 0.08) - 0.5).abs() < 1e-6);
        assert_eq!(iris_mask(1.2, 0.08), 0.0);
    }
}
