//! Part surfaces (CHAR-20): how each part of a character ([`crate::Characters::set_part_materials`])
//! draws, by its material's domain.
//!
//! - **Opaque**: the character's G-buffer and shadow draws, as before.
//! - **Alpha-cut** (hair cards, lace, foliage on gear): the same G-buffer draw, and a shadow draw
//!   with a fragment stage, both dropping the pixels whose opacity is below the part's cutoff. The
//!   opacity is the material's base colour alpha, times the instance tint's alpha, times the
//!   alpha of the part's coverage texture ([`PartCoverage`]).
//! - **Translucent** (glasses, a visor): no G-buffer or shadow draw. The part's skinned triangles
//!   go into the renderer's translucency queue ([`euc_renderer::TranslucentQueue`]), sorted back
//!   to front with the scene's other translucent surfaces by the character's posed bounding
//!   sphere, and shaded with the renderer's `translucent_shade` through the forward-lighting
//!   contract, as the default translucent material is: the material entry's base colour and
//!   opacity, the tint, the coverage texture's alpha, and the character's fade.
//!
//! The domain comes from the part's material ([`part_domain`]): translucent when the GPU scene
//! material has [`euc_renderer::MATERIAL_FLAG_TRANSLUCENT`] (a translucent material from
//! `euc_materials` sets it); alpha-cut when the part has a coverage with a cutoff above 0;
//! opaque otherwise. Every part is still skinned once, from the character's one copy.

use euc_renderer::MATERIAL_FLAG_TRANSLUCENT;
use euc_rhi::Texture;

/// A part's coverage: a texture whose alpha multiplies the part's opacity, and the opacity below
/// which an opaque part's pixels are cut. Like [`crate::CharacterNormalMap`], the character holds
/// it rather than its material, since the GPU scene's materials name no textures; the app passes
/// the texture and cutoff the part's material names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartCoverage {
    /// Its alpha (sampled at the part's first UV set, linear and repeating) multiplies the
    /// opacity; `None` is 1 everywhere.
    pub texture: Option<Texture>,
    /// 0 to 1. Above 0, an opaque part is alpha-cut: pixels whose opacity is below it are not
    /// drawn, in the G-buffer or the shadows. A translucent part ignores it.
    pub cutoff: f32,
}

impl PartCoverage {
    /// An alpha-cut part: `texture`'s alpha below `cutoff` is a hole.
    pub fn cut(texture: Texture, cutoff: f32) -> Self {
        Self {
            texture: Some(texture),
            cutoff,
        }
    }

    /// A translucent part's opacity scaled by `texture`'s alpha, with no cut.
    pub fn opacity(texture: Texture) -> Self {
        Self {
            texture: Some(texture),
            cutoff: 0.0,
        }
    }

    /// The cutoff is finite and in 0..=1.
    pub fn is_valid(&self) -> bool {
        self.cutoff.is_finite() && (0.0..=1.0).contains(&self.cutoff)
    }
}

/// How a part draws ([`part_domain`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PartDomain {
    /// The G-buffer and shadow draws.
    #[default]
    Opaque,
    /// The G-buffer and shadow draws, with pixels below the coverage's cutoff dropped.
    AlphaCut,
    /// The translucency queue only: no G-buffer, depth or shadow.
    Translucent,
}

/// The domain of a part whose material has the GPU scene flags `material_flags` (as uploaded)
/// and whose coverage is `coverage`.
pub fn part_domain(material_flags: u32, coverage: Option<PartCoverage>) -> PartDomain {
    if material_flags & MATERIAL_FLAG_TRANSLUCENT != 0 {
        PartDomain::Translucent
    } else if coverage.is_some_and(|c| c.cutoff > 0.0) {
        PartDomain::AlphaCut
    } else {
        PartDomain::Opaque
    }
}

/// The opacity the shaders test and blend: the material's base colour alpha, the tint's alpha,
/// the coverage texture's alpha and what the fade leaves (translucent parts only; an opaque
/// character's fade is its dither), each clamped to 0..=1. The CPU twin of `char_opacity`.
pub fn part_opacity(material_alpha: f32, tint_alpha: f32, coverage_alpha: f32, fade: f32) -> f32 {
    let c = |v: f32| v.clamp(0.0, 1.0);
    c(material_alpha) * c(tint_alpha) * c(coverage_alpha) * (1.0 - c(fade))
}

/// The coverage texture beside the normal map in group 3 of every character pipeline that has a
/// fragment stage, and the opacity it feeds.
pub(crate) const COVERAGE_WGSL: &str = r#"
@group(3) @binding(2) var char_coverage_tex: texture_2d<f32>;

// `part_opacity`: material alpha, tint alpha, coverage alpha, and what the fade leaves.
fn char_opacity(slot: u32, coverage: f32, fade: f32) -> f32 {
    let material = materials[instance_material(slot)];
    return clamp(material.base_color.a, 0.0, 1.0) * clamp(instance_tint(slot).a, 0.0, 1.0)
        * clamp(coverage, 0.0, 1.0) * (1.0 - clamp(fade, 0.0, 1.0));
}
"#;

/// Translucent parts: the deformed vertices drawn with `translucent_shade`. Group 2 is
/// [`euc_renderer::translucent_layout_desc`], whose binding 0 holds the character's visible list
/// (the draw words of [`crate::feature`]), and group 3 the character's surface maps.
pub(crate) const TRANSLUCENT_PART_WGSL: &str = r#"
struct CharTlOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) slot: u32,
    @location(3) @interpolate(flat) fade: f32,
    @location(4) world: vec3<f32>,
    @location(5) tangent: vec4<f32>,
    @location(6) @interpolate(flat) normal_map: vec2<u32>,
};

@vertex
fn vs_char_translucent(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) previous: vec3<f32>,
    @location(4) tangent: vec4<f32>,
) -> CharTlOut {
    let base = {DRAW_WORDS}u * instance;
    let slot = visible[base] & SLOT_MASK;
    let world = instance_point(slot, position);
    var out: CharTlOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.normal = instance_normal(slot, normal);
    out.uv = uv;
    out.slot = slot;
    out.fade = bitcast<f32>(visible[base + 1u]);
    out.world = world;
    out.tangent = instance_tangent(slot, tangent);
    out.normal_map = vec2<u32>(visible[base + 6u], visible[base + 7u]);
    return out;
}

@fragment
fn fs_char_translucent(in: CharTlOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    let map_texel = textureSample(char_normal_tex, char_normal_sampler, in.uv).rgb;
    let coverage = textureSample(char_coverage_tex, char_normal_sampler, in.uv).a;
    let part_texels = char_part_texels(in.uv);
    let slot = in.slot;
    if (view_fades() && view_faded_out(in.clip, instance_flags(slot))) {
        discard;
    }
    let material = materials[instance_material(slot)];
    let tint = instance_tint(slot);
    var n = normalize(in.normal);
    let map_strength = bitcast<f32>(in.normal_map.x);
    if (map_strength > 0.0) {
        let tn = char_unpack_normal(map_texel, map_strength, (in.normal_map.y & 1u) != 0u);
        n = normalize(char_perturb_normal(n, in.tangent, tn, dp1, dp2, duv1, duv2));
    }
    if (!front) {
        n = -n;
    }
    var s: TranslucentSurface;
    s.base_color = material.base_color.rgb * tint.rgb;
    s.opacity = char_opacity(slot, coverage, in.fade);
    s.emissive = material.emissive.rgb + instance_emission(slot);
    s.roughness = material.params.x;
    s.metallic = material.params.y;
    // The part's maps (CHAR-39), each only when its bit is set; the colour's alpha is not read.
    let bits = in.normal_map.y;
    if ((bits & PART_MAP_COLOR_BIT) != 0u) {
        s.base_color = s.base_color * part_texels.color;
    }
    if ((bits & PART_MAP_MR_BIT) != 0u) {
        s.roughness = s.roughness * part_texels.mr.g;
        s.metallic = s.metallic * part_texels.mr.b;
    }
    if ((bits & PART_MAP_EMISSIVE_BIT) != 0u) {
        s.emissive = material.emissive.rgb * part_texels.emissive + instance_emission(slot);
    }
    s.normal = n;
    s.view_dir = tl_view_dir(in.world);
    s.position = in.world;
    s.pixel = in.clip.xy;
    return fwd_fog_apply(translucent_shade(s, TRANSLUCENT_DEFAULT_OPTIONS), in.world, in.clip.xy);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::MATERIAL_FLAG_TWO_SIDED;

    #[test]
    fn the_material_decides_translucency_and_the_cutoff_decides_the_cut() {
        let none = None;
        let cut = Some(PartCoverage {
            texture: None,
            cutoff: 0.5,
        });
        let uncut = Some(PartCoverage {
            texture: None,
            cutoff: 0.0,
        });
        assert_eq!(part_domain(0, none), PartDomain::Opaque);
        assert_eq!(
            part_domain(MATERIAL_FLAG_TWO_SIDED, uncut),
            PartDomain::Opaque
        );
        assert_eq!(part_domain(0, cut), PartDomain::AlphaCut);
        assert_eq!(
            part_domain(MATERIAL_FLAG_TRANSLUCENT, cut),
            PartDomain::Translucent
        );
        assert_eq!(
            part_domain(MATERIAL_FLAG_TRANSLUCENT, none),
            PartDomain::Translucent
        );
    }

    #[test]
    fn opacity_multiplies_and_clamps() {
        assert_eq!(part_opacity(0.5, 1.0, 1.0, 0.0), 0.5);
        assert_eq!(part_opacity(0.5, 0.5, 0.5, 0.5), 0.0625);
        assert_eq!(part_opacity(2.0, 1.0, 1.0, -1.0), 1.0);
        assert_eq!(part_opacity(1.0, 1.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn cutoffs_outside_zero_to_one_are_invalid() {
        for (cutoff, valid) in [
            (0.0, true),
            (0.5, true),
            (1.0, true),
            (-0.1, false),
            (1.1, false),
            (f32::NAN, false),
        ] {
            let c = PartCoverage {
                texture: None,
                cutoff,
            };
            assert_eq!(c.is_valid(), valid, "{cutoff}");
        }
    }
}
