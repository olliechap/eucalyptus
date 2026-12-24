//! Colour, metal-rough and emissive maps on character parts (CHAR-39): the textures a glTF
//! character's materials name, held per part by the character as its normal map
//! ([`crate::normal_map`]) and coverage ([`crate::parts`]) are, until the material path
//! (CHAR-23, after MAT-08) reads them from the material itself.
//!
//! The semantics are `euc_materials`' standard material (glTF's): the colour map's RGB
//! multiplies the base colour factor (and the tint), the metal-rough map's G multiplies the
//! roughness and its B the metallic, and the emissive map's RGB multiplies the emissive factor,
//! with the instance's emission added after. Colour and emissive are sRGB textures and
//! metal-rough linear, so the sampled texels are linear in all three. The colour map's alpha is
//! not read: a part's opacity stays its coverage's ([`crate::PartCoverage`]), which a game gives
//! the same texture for a masked or blended material.
//!
//! The maps sit in group 3 of every character pipeline with a fragment stage, at bindings 4, 5
//! and 6 beside the normal map and the coverage, and each is applied only when its presence bit
//! is set in the draw's normal-map flags word, so a part without a map draws bit for bit what
//! it drew before. Limits: the first UV set only, no occlusion map, no texture transform.
//!
//! [`apply_part_maps`] is the CPU twin the tests hold the draw to.

use euc_rhi::{
    BindGroupEntry, BindGroupLayoutEntry, BindingResource, BindingType, Sampler, ShaderStages,
    Texture,
};

/// A part's colour, metal-rough and emissive maps. Every texture belongs to the game: the
/// feature neither frees nor streams it. An empty set is the same as none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PartMaps {
    /// sRGB: RGB multiplies the material's base colour and the tint. Alpha is not read.
    pub base_color: Option<Texture>,
    /// Linear: G multiplies the roughness and B the metallic (glTF).
    pub metallic_roughness: Option<Texture>,
    /// sRGB: RGB multiplies the material's emissive. The instance's emission is added after.
    pub emissive: Option<Texture>,
}

/// The colour map's presence bit in a draw's normal-map flags word (bit 0 is the normal map's
/// two-channel flag).
pub(crate) const PART_MAP_COLOR_BIT: u32 = 1 << 1;
/// The metal-rough map's presence bit.
pub(crate) const PART_MAP_MR_BIT: u32 = 1 << 2;
/// The emissive map's presence bit.
pub(crate) const PART_MAP_EMISSIVE_BIT: u32 = 1 << 3;

impl PartMaps {
    /// A colour map only.
    pub fn base_color(texture: Texture) -> Self {
        Self {
            base_color: Some(texture),
            ..Self::default()
        }
    }

    /// No map is set.
    pub fn is_empty(&self) -> bool {
        self.base_color.is_none() && self.metallic_roughness.is_none() && self.emissive.is_none()
    }

    /// The presence bits the draw words carry.
    pub(crate) fn draw_bits(&self) -> u32 {
        let bit = |t: Option<Texture>, b| if t.is_some() { b } else { 0 };
        bit(self.base_color, PART_MAP_COLOR_BIT)
            | bit(self.metallic_roughness, PART_MAP_MR_BIT)
            | bit(self.emissive, PART_MAP_EMISSIVE_BIT)
    }

    /// The textures bound at 4, 5 and 6: each map, or `stand_in` where there is none.
    pub(crate) fn bound(&self, stand_in: Texture) -> [Texture; 3] {
        [
            self.base_color.unwrap_or(stand_in),
            self.metallic_roughness.unwrap_or(stand_in),
            self.emissive.unwrap_or(stand_in),
        ]
    }
}

/// The surface values the maps change, as the draw has them before the maps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartSurface {
    /// Linear base colour: the material's factor times the tint.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// The material's emissive factor, without the instance's emission.
    pub emissive: [f32; 3],
}

/// The linear texels a part's maps give at one pixel; `None` for a map the part does not have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartTexels {
    pub base_color: Option<[f32; 3]>,
    pub metallic_roughness: Option<[f32; 3]>,
    pub emissive: Option<[f32; 3]>,
}

/// What the draw writes from `surface`, the texels and the instance's emission: the CPU twin of
/// `char_part_maps_gbuffer`. The returned emissive includes `instance_emission`; without a map
/// every other value is `surface`'s exactly.
pub fn apply_part_maps(
    surface: PartSurface,
    texels: PartTexels,
    instance_emission: [f32; 3],
) -> PartSurface {
    let mul = |a: [f32; 3], b: [f32; 3]| [a[0] * b[0], a[1] * b[1], a[2] * b[2]];
    let mut out = surface;
    if let Some(t) = texels.base_color {
        out.base_color = mul(surface.base_color, t);
    }
    if let Some(t) = texels.metallic_roughness {
        out.roughness = surface.roughness * t[1];
        out.metallic = surface.metallic * t[2];
    }
    let emissive = texels
        .emissive
        .map_or(surface.emissive, |t| mul(surface.emissive, t));
    out.emissive = [
        emissive[0] + instance_emission[0],
        emissive[1] + instance_emission[1],
        emissive[2] + instance_emission[2],
    ];
    out
}

/// Group 3's map bindings, for both of its layouts (`char.normal_map` and `char.crowd_cut`).
pub(crate) fn part_map_layout_entries() -> [BindGroupLayoutEntry; 3] {
    [4, 5, 6].map(|b| BindGroupLayoutEntry::new(b, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D))
}

/// Group 3's entries: the normal map and its sampler at 0 and 1, the coverage at 2, a crowd
/// cut's record at 3 when there is one, and the three maps at 4 to 6.
pub(crate) fn group3_entries(
    normal: Texture,
    sampler: Sampler,
    coverage: Texture,
    record: Option<BindingResource>,
    maps: [Texture; 3],
) -> Vec<BindGroupEntry> {
    let entry = |binding, resource| BindGroupEntry { binding, resource };
    let mut entries = vec![
        entry(0, BindingResource::Texture(normal)),
        entry(1, BindingResource::Sampler(sampler)),
        entry(2, BindingResource::Texture(coverage)),
    ];
    entries.extend(record.map(|r| entry(3, r)));
    entries.extend(
        maps.into_iter()
            .zip(4..)
            .map(|(t, b)| entry(b, BindingResource::Texture(t))),
    );
    entries
}

/// The maps' bindings and functions, for every source that includes the draw's fragments.
/// Needs the normal map's sampler (`NORMAL_MAP_WGSL`) and the scene's materials.
pub(crate) const PART_MAPS_WGSL: &str = r#"
@group(3) @binding(4) var char_color_tex: texture_2d<f32>;
@group(3) @binding(5) var char_mr_tex: texture_2d<f32>;
@group(3) @binding(6) var char_emissive_tex: texture_2d<f32>;

const PART_MAP_COLOR_BIT: u32 = {PART_MAP_COLOR_BIT}u;
const PART_MAP_MR_BIT: u32 = {PART_MAP_MR_BIT}u;
const PART_MAP_EMISSIVE_BIT: u32 = {PART_MAP_EMISSIVE_BIT}u;

struct CharPartTexels {
    color: vec3<f32>,
    mr: vec3<f32>,
    emissive: vec3<f32>,
};

// Sampled before any branch: the mips come from the UV derivatives.
fn char_part_texels(uv: vec2<f32>) -> CharPartTexels {
    var t: CharPartTexels;
    t.color = textureSample(char_color_tex, char_normal_sampler, uv).rgb;
    t.mr = textureSample(char_mr_tex, char_normal_sampler, uv).rgb;
    t.emissive = textureSample(char_emissive_tex, char_normal_sampler, uv).rgb;
    return t;
}

// `apply_part_maps` on a G-buffer texel: each map only when its bit is set.
fn char_part_maps_gbuffer(gb: GBufferOut, t: CharPartTexels, bits: u32, slot: u32) -> GBufferOut {
    var out = gb;
    if ((bits & PART_MAP_COLOR_BIT) != 0u) {
        out.albedo = vec4<f32>(out.albedo.rgb * t.color, out.albedo.a);
    }
    if ((bits & PART_MAP_MR_BIT) != 0u) {
        out.normal_material.z = out.normal_material.z * t.mr.g;
        out.normal_material.w = out.normal_material.w * t.mr.b;
    }
    if ((bits & PART_MAP_EMISSIVE_BIT) != 0u) {
        let material = materials[instance_material(slot)];
        out.emissive = vec4<f32>(material.emissive.rgb * t.emissive + instance_emission(slot), out.emissive.a);
    }
    return out;
}
"#;

/// [`PART_MAPS_WGSL`] with its constants filled in.
pub(crate) fn part_maps_wgsl() -> String {
    PART_MAPS_WGSL
        .replace("{PART_MAP_COLOR_BIT}", &PART_MAP_COLOR_BIT.to_string())
        .replace("{PART_MAP_MR_BIT}", &PART_MAP_MR_BIT.to_string())
        .replace(
            "{PART_MAP_EMISSIVE_BIT}",
            &PART_MAP_EMISSIVE_BIT.to_string(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_rhi::RawHandle;

    fn raw(index: u32) -> RawHandle {
        RawHandle {
            index,
            generation: 1,
        }
    }

    fn surface() -> PartSurface {
        PartSurface {
            base_color: [0.8, 0.5, 0.25],
            roughness: 0.6,
            metallic: 0.4,
            emissive: [0.5, 0.25, 1.0],
        }
    }

    #[test]
    fn no_map_keeps_the_surface_and_adds_the_emission() {
        let out = apply_part_maps(surface(), PartTexels::default(), [0.25, 0.0, 0.5]);
        assert_eq!(out.base_color, surface().base_color);
        assert_eq!(out.roughness, surface().roughness);
        assert_eq!(out.metallic, surface().metallic);
        assert_eq!(out.emissive, [0.75, 0.25, 1.5]);
    }

    #[test]
    fn each_map_multiplies_its_factor() {
        let texels = PartTexels {
            base_color: Some([0.5, 1.0, 0.0]),
            metallic_roughness: Some([0.9, 0.5, 0.25]),
            emissive: Some([1.0, 0.0, 0.5]),
        };
        let out = apply_part_maps(surface(), texels, [0.25, 0.25, 0.25]);
        assert_eq!(out.base_color, [0.4, 0.5, 0.0]);
        // G is roughness and B metallic; R (occlusion in glTF's packing) is not read.
        assert_eq!(out.roughness, 0.3);
        assert_eq!(out.metallic, 0.1);
        assert_eq!(out.emissive, [0.75, 0.25, 0.75]);
    }

    #[test]
    fn presence_bits_leave_the_two_channel_bit_alone() {
        let t = Texture::from_raw(raw(7));
        assert_eq!(PartMaps::default().draw_bits(), 0);
        assert!(PartMaps::default().is_empty());
        let all = PartMaps {
            base_color: Some(t),
            metallic_roughness: Some(t),
            emissive: Some(t),
        };
        assert_eq!(all.draw_bits(), 0b1110);
        assert_eq!(all.draw_bits() & 1, 0);
        assert_eq!(PartMaps::base_color(t).draw_bits(), PART_MAP_COLOR_BIT);
        assert!(!PartMaps::base_color(t).is_empty());
        let white = Texture::from_raw(raw(1));
        assert_eq!(PartMaps::base_color(t).bound(white), [t, white, white]);
    }

    #[test]
    fn the_maps_sit_at_four_to_six_of_group_three() {
        let wgsl = part_maps_wgsl();
        for (b, name) in [
            (4, "char_color_tex"),
            (5, "char_mr_tex"),
            (6, "char_emissive_tex"),
        ] {
            assert!(wgsl.contains(&format!("@group(3) @binding({b}) var {name}")));
        }
        assert!(!wgsl.contains("{PART_MAP"));
        let bindings: Vec<u32> = part_map_layout_entries()
            .iter()
            .map(|e| e.binding)
            .collect();
        assert_eq!(bindings, [4, 5, 6]);
        let t = Texture::from_raw(raw(3));
        let s = Sampler::from_raw(raw(2));
        let plain: Vec<u32> = group3_entries(t, s, t, None, [t; 3])
            .iter()
            .map(|e| e.binding)
            .collect();
        assert_eq!(plain, [0, 1, 2, 4, 5, 6]);
        let record = BindingResource::Texture(t);
        let cut: Vec<u32> = group3_entries(t, s, t, Some(record), [t; 3])
            .iter()
            .map(|e| e.binding)
            .collect();
        assert_eq!(cut, [0, 1, 2, 3, 4, 5, 6]);
    }
}
