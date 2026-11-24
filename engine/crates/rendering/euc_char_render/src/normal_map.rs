//! Normal maps in the character draw (CHAR-16): a character's tangent-space normal map,
//! sampled by `char.gbuffer` through the tangent frame geometry's compute skinning writes with
//! each deformed vertex (REND-05), so the map's detail turns with the joints.
//!
//! The scene's standard material holds factors only, and the textured materials of
//! `euc_materials` are a crate this one does not link, so the map is the character's, set with
//! [`crate::Characters::set_normal_map`] from a texture the app uploaded (such as with
//! [`euc_renderer::upload_cooked_texture`]): the same texture a material of the character's
//! names as its `normal_map`. The frame and unpacking are `euc_materials`' (`mat_unpack_normal`,
//! `mat_unpack_normal_rg` and `mat_perturb_normal`): glTF's convention, the bitangent
//! `cross(n, t) * w`, so the map's +Y points where V decreases; a mesh without tangents (zero
//! in the deformed vertex) takes its frame from the surface's screen differences.
//!
//! [`unpack_normal`] and [`perturb_normal`] are the CPU twins the tests hold the draw to.

use euc_math::Vec3;
use euc_renderer::UploadedTexture;
use euc_rhi::Texture;

/// A character's normal map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterNormalMap {
    /// A filterable 2D texture: RGB holds the tangent-space normal, or RG only when
    /// `two_channel` (BC5 uploaded as it is).
    pub texture: Texture,
    /// Z is rebuilt from X and Y in the shader.
    pub two_channel: bool,
    /// Scales the map's X and Y: 0 flat, 1 as authored (glTF's `normalTexture.scale`).
    pub strength: f32,
}

impl CharacterNormalMap {
    /// A map at `strength` 1.
    pub fn new(texture: Texture) -> Self {
        Self {
            texture,
            two_channel: false,
            strength: 1.0,
        }
    }

    /// A map from a texture [`euc_renderer::upload_cooked_texture`] made, which says whether Z
    /// is rebuilt in the shader.
    pub fn from_uploaded(uploaded: UploadedTexture, strength: f32) -> Self {
        Self {
            texture: uploaded.texture,
            two_channel: uploaded.two_channel,
            strength,
        }
    }

    /// Whether `strength` is finite and not negative, which [`crate::Characters::set_normal_map`]
    /// asks.
    pub fn is_valid(&self) -> bool {
        self.strength.is_finite() && self.strength >= 0.0
    }

    /// The draw's two words: `strength` as `f32` bits, and bit 0 for a two-channel map. A
    /// strength of 0 is drawn as no map, so it costs nothing and leaves the normal exact.
    pub(crate) fn draw_words(&self) -> [u32; 2] {
        [self.strength.to_bits(), u32::from(self.two_channel)]
    }
}

/// A normal-map texel (each channel 0 to 1) to a unit tangent-space normal at `strength`:
/// `mat_unpack_normal`, or `mat_unpack_normal_rg` when `two_channel` (blue ignored).
pub fn unpack_normal(texel: [f32; 3], strength: f32, two_channel: bool) -> Vec3 {
    let x = texel[0] * 2.0 - 1.0;
    let y = texel[1] * 2.0 - 1.0;
    let z = if two_channel {
        (1.0 - (x * x + y * y)).max(1e-4).sqrt()
    } else {
        (texel[2] * 2.0 - 1.0).max(1e-4)
    };
    Vec3::new(x * strength, y * strength, z).normalize_or_zero()
}

/// The world normal a front face draws for tangent-space normal `tangent_normal` (unit), with
/// the surface's unit world normal `n` and its world tangent (`xyz`, bitangent sign in `w`).
/// `mat_perturb_normal`'s stored-tangent frame; `None` when the tangent gives no frame (zero,
/// along the normal or without a sign), where the draw falls back to screen differences.
pub fn perturb_normal(n: Vec3, tangent: [f32; 4], tangent_normal: Vec3) -> Option<Vec3> {
    let t = Vec3::new(tangent[0], tangent[1], tangent[2]);
    let along = t - n * n.dot(t);
    if along.dot(along) <= 1e-12 || tangent[3] == 0.0 {
        return None;
    }
    let t = along.normalize_or_zero();
    let sign = if tangent[3] >= 0.0 { 1.0 } else { -1.0 };
    let b = n.cross(t) * sign;
    Some((t * tangent_normal.x + b * tangent_normal.y + n * tangent_normal.z).normalize_or_zero())
}

/// The draw's normal-map functions: group 3 holds the map and its sampler, and
/// `char_map_normal` turns the interpolated normal into the mapped one.
pub(crate) const NORMAL_MAP_WGSL: &str = r#"
@group(3) @binding(0) var char_normal_tex: texture_2d<f32>;
@group(3) @binding(1) var char_normal_sampler: sampler;

// `mat_unpack_normal` and `mat_unpack_normal_rg` (`normal_map::unpack_normal`).
fn char_unpack_normal(texel: vec3<f32>, strength: f32, two_channel: bool) -> vec3<f32> {
    let xy = texel.xy * 2.0 - 1.0;
    var z = max(texel.z * 2.0 - 1.0, 1e-4);
    if (two_channel) {
        z = sqrt(max(1.0 - dot(xy, xy), 1e-4));
    }
    return normalize(vec3<f32>(xy * strength, z));
}

// `mat_perturb_normal` for a front face (the character draw culls back faces): the stored
// tangent's frame (`normal_map::perturb_normal`), or without one the frame of the surface's
// screen differences. `n` is the unit world normal.
fn char_perturb_normal(n: vec3<f32>, tangent: vec4<f32>, tn: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    let along = tangent.xyz - n * dot(n, tangent.xyz);
    if (dot(along, along) > 1e-12 && tangent.w != 0.0) {
        let t = normalize(along);
        let b = cross(n, t) * select(-1.0, 1.0, tangent.w >= 0.0);
        return normalize(t * tn.x + b * tn.y + n * tn.z);
    }
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let len2 = max(dot(t, t), dot(b, b));
    if (len2 < 1e-20) {
        return n;
    }
    var scale = inverseSqrt(len2);
    if (dot(n, cross(dp1, dp2)) < 0.0) {
        scale = -scale;
    }
    // `b` points where V increases; the map's +Y is the other way.
    return normalize(t * scale * tn.x - b * scale * tn.y + n * tn.z);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-6
    }

    #[test]
    fn a_flat_texel_unpacks_to_z_and_strength_scales_the_tilt() {
        assert!(close(
            unpack_normal([0.5, 0.5, 1.0], 1.0, false),
            Vec3::new(0.0, 0.0, 1.0)
        ));
        assert!(close(
            unpack_normal([0.5, 0.5, 0.0], 1.0, true),
            Vec3::new(0.0, 0.0, 1.0)
        ));
        let full = unpack_normal([0.8, 0.5, 0.8], 1.0, false);
        let half = unpack_normal([0.8, 0.5, 0.8], 0.5, false);
        let none = unpack_normal([0.8, 0.5, 0.8], 0.0, false);
        assert!(full.x > half.x && half.x > 0.0);
        assert!(close(none, Vec3::new(0.0, 0.0, 1.0)));
        // Two-channel maps rebuild z, so the blue channel is not read.
        assert!(close(
            unpack_normal([0.8, 0.5, 0.0], 1.0, true),
            unpack_normal([0.8, 0.5, 1.0], 1.0, true)
        ));
    }

    #[test]
    fn the_frame_follows_the_tangent_and_its_sign() {
        let n = Vec3::new(0.0, 0.0, 1.0);
        let tilt = unpack_normal([0.8, 0.5, 0.8], 1.0, false);
        let along_x = perturb_normal(n, [1.0, 0.0, 0.0, 1.0], tilt).unwrap();
        assert!(along_x.x > 0.5 && along_x.y.abs() < 1e-6);
        // The tangent turned a quarter about the normal turns the mapped normal with it.
        let along_y = perturb_normal(n, [0.0, 1.0, 0.0, 1.0], tilt).unwrap();
        assert!(close(along_y, Vec3::new(along_x.y, along_x.x, along_x.z)));
        // Y follows the bitangent `cross(n, t) * w`.
        let up = unpack_normal([0.5, 0.8, 0.8], 1.0, false);
        let plus = perturb_normal(n, [1.0, 0.0, 0.0, 1.0], up).unwrap();
        let minus = perturb_normal(n, [1.0, 0.0, 0.0, -1.0], up).unwrap();
        assert!(plus.y > 0.5 && minus.y < -0.5);
        // A tangent off the surface is projected onto it.
        let tilted = perturb_normal(n, [1.0, 0.0, 3.0, 1.0], tilt).unwrap();
        assert!(close(tilted, along_x));
    }

    #[test]
    fn no_frame_without_a_tangent() {
        let n = Vec3::new(0.0, 1.0, 0.0);
        let tn = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(perturb_normal(n, [0.0; 4], tn), None);
        assert_eq!(perturb_normal(n, [0.0, 2.0, 0.0, 1.0], tn), None);
        assert_eq!(perturb_normal(n, [1.0, 0.0, 0.0, 0.0], tn), None);
    }
}
