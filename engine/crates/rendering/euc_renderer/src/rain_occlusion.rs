//! The rain occlusion contract (ENV-34): how a feature that owns rain, particles or surfaces
//! knows what stands under a roof, without naming the feature that draws the map. The renderer
//! defines the names, the layout, the WGSL ([`RAIN_OCCLUSION_WGSL`]) and its CPU twin
//! ([`rain_covered`]). An environment feature draws the scene from straight above, keeps the
//! height of the topmost surface over each 0.125 m of the 256 m about the camera, and publishes
//! both names in every view but shadows while there is a map. A view with no publisher has
//! neither name: [`RainReads::declare`] then declares nothing, and a reader draws as it would
//! with no rain.
//!
//! It is geometry seen from above, not the weather's shelter mask: it knows an awning put up a
//! second ago, and nothing of the water that already lies on the ground.

use euc_math::{Vec3, WorldPos};
use euc_rhi::{BindGroupLayoutEntry, BindingType, Buffer, ShaderStages, Texture};

use crate::graph::{BufferRead, GraphBuffer, GraphTexture, PassBuilder, PassContext, TextureRead};

/// `R32Float`, [`RAIN_MAP_SIDE`] square: the world height in metres of the topmost surface,
/// [`RAIN_MAP_OPEN`] where there is none. Column x runs along +X, row y along +Z.
pub const RAIN_OCCLUSION: &str = "rain.occlusion";
/// Uniform, [`RainMap::BYTES`]: where the map lies, and what falls.
pub const RAIN_PARAMS: &str = "rain.params";
/// Texels along a side of the map.
pub const RAIN_MAP_SIDE: u32 = 2048;
/// Metres along a side of the map.
pub const RAIN_MAP_M: f32 = 256.0;
/// Metres along a side of a texel.
pub const RAIN_MAP_TEXEL_M: f32 = RAIN_MAP_M / RAIN_MAP_SIDE as f32;
/// The height of a texel nothing stands on.
pub const RAIN_MAP_OPEN: f32 = -1.0e9;
/// `rain_surface` answers less than this where rain meets nothing.
pub const RAIN_NOWHERE: f32 = -1.0e8;
/// How far over a point a surface must be to cover it, in metres: a surface does not cover
/// itself.
pub const RAIN_COVER_GAP_M: f32 = 0.1;

/// `rain_covered(p)`: the share of the rain at `p` (in metres from the GPU scene's origin, as
/// `u_view.camera_pos` is) that something over it keeps off, 0 to 1, and 0 past the map's edge.
/// `rain_surface(xz)`: the height in metres from the scene's origin of the surface rain meets in
/// the texel that holds `xz`; below [`RAIN_NOWHERE`] where there is none, or past the edge.
/// `rain_mapped(xz)`: whether the map says anything there.
/// The includer binds `rain_map_tex` and `rain_params` ([`rain_layout_entries`]).
pub const RAIN_OCCLUSION_WGSL: &str = r#"
struct RainParams {
    // The map's least corner (x, z) and the height 0 of the scene's origin, a texel's side.
    map: vec4<f32>,
    // Rain and snow in millimetres of water an hour.
    rate: vec4<f32>,
};

fn rain_over(at: vec2<i32>, y: f32) -> f32 {
    return select(0.0, 1.0, textureLoad(rain_map_tex, at, 0).x > y);
}

fn rain_covered(p: vec3<f32>) -> f32 {
    let u = (p.xz - rain_params.map.xy) / rain_params.map.w - vec2<f32>(0.5);
    let last = f32(textureDimensions(rain_map_tex).x) - 1.0;
    if (!(all(u >= vec2<f32>(0.0)) && all(u < vec2<f32>(last)))) {
        return 0.0;
    }
    let whole = floor(u);
    let f = u - whole;
    let at = vec2<i32>(whole);
    let y = p.y + rain_params.map.z + 0.1;
    let a = rain_over(at, y);
    let b = rain_over(at + vec2<i32>(1, 0), y);
    let c = rain_over(at + vec2<i32>(0, 1), y);
    let d = rain_over(at + vec2<i32>(1, 1), y);
    return (a * (1.0 - f.x) + b * f.x) * (1.0 - f.y) + (c * (1.0 - f.x) + d * f.x) * f.y;
}

fn rain_mapped(xz: vec2<f32>) -> bool {
    let at = (xz - rain_params.map.xy) / rain_params.map.w;
    let side = f32(textureDimensions(rain_map_tex).x);
    return all(at >= vec2<f32>(0.0)) && all(at < vec2<f32>(side));
}

fn rain_surface(xz: vec2<f32>) -> f32 {
    if (!rain_mapped(xz)) {
        return -1.0e9;
    }
    let at = floor((xz - rain_params.map.xy) / rain_params.map.w);
    return textureLoad(rain_map_tex, vec2<i32>(at), 0).x - rain_params.map.z;
}
"#;

/// Where the map lies in the world, and what falls on it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RainMap {
    /// The world x and z of the map's least corner, on a whole texel.
    pub corner: [f64; 2],
    pub rain_mmph: f32,
    pub snow_mmph: f32,
}

impl RainMap {
    pub const BYTES: u64 = 32;

    /// The map about `eye`, snapped to whole texels.
    pub fn about(eye: WorldPos) -> Self {
        let texel = f64::from(RAIN_MAP_TEXEL_M);
        let corner =
            [eye.0.x, eye.0.z].map(|v| (v / texel).floor() * texel - f64::from(RAIN_MAP_M) * 0.5);
        Self {
            corner,
            ..Self::default()
        }
    }

    /// The uniform for a GPU scene whose origin is `origin`.
    pub fn to_bytes(&self, origin: WorldPos) -> [u8; 32] {
        let [x, y, z] = self.place(origin);
        let values = [
            x,
            y,
            z,
            RAIN_MAP_TEXEL_M,
            self.rain_mmph,
            self.snow_mmph,
            0.0,
            0.0,
        ];
        let mut out = [0u8; 32];
        for (chunk, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn place(&self, origin: WorldPos) -> [f32; 3] {
        [
            (self.corner[0] - origin.0.x) as f32,
            (self.corner[1] - origin.0.z) as f32,
            origin.0.y as f32,
        ]
    }
}

/// The WGSL `rain_covered` on the CPU: `heights` is the map's texels, row by row, and `p` is in
/// metres from `origin`.
pub fn rain_covered(map: &RainMap, heights: &[f32], origin: WorldPos, p: Vec3) -> f32 {
    let side = RAIN_MAP_SIDE as usize;
    let [x, z, base] = map.place(origin);
    let u = [p.x - x, p.z - z].map(|v| v / RAIN_MAP_TEXEL_M - 0.5);
    let last = (side - 1) as f32;
    if heights.len() < side * side || !u.iter().all(|v| (0.0..last).contains(v)) {
        return 0.0;
    }
    let [i, j] = u.map(|v| v as usize);
    let [fx, fz] = u.map(|v| v - v.floor());
    let y = p.y + base + RAIN_COVER_GAP_M;
    let over = |i: usize, j: usize| f32::from(u8::from(heights[j * side + i] > y));
    let near = over(i, j) * (1.0 - fx) + over(i + 1, j) * fx;
    let far = over(i, j + 1) * (1.0 - fx) + over(i + 1, j + 1) * fx;
    near * (1.0 - fz) + far * fz
}

/// The WGSL `rain_surface` on the CPU, as [`rain_covered`] is.
pub fn rain_surface(map: &RainMap, heights: &[f32], origin: WorldPos, x: f32, z: f32) -> f32 {
    let side = RAIN_MAP_SIDE as usize;
    let [corner_x, corner_z, base] = map.place(origin);
    let at = [x - corner_x, z - corner_z].map(|v| (v / RAIN_MAP_TEXEL_M).floor());
    if heights.len() < side * side || !at.iter().all(|v| (0.0..side as f32).contains(v)) {
        return RAIN_MAP_OPEN;
    }
    let [i, j] = at.map(|v| v as usize);
    heights[j * side + i] - base
}

/// The bindings [`RAIN_OCCLUSION_WGSL`] reads: `first` the map, `first + 1` its parameters.
pub fn rain_layout_entries(first: u32, visibility: ShaderStages) -> [BindGroupLayoutEntry; 2] {
    [
        BindGroupLayoutEntry::new(first, visibility, BindingType::TEXTURE_2D_UNFILTERED),
        BindGroupLayoutEntry::new(first + 1, visibility, BindingType::UniformBuffer),
    ]
}

/// A reader's use of its view's published map. Declared in setup, resolved in the executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct RainReads(Option<(GraphTexture, GraphBuffer)>);

impl RainReads {
    /// Declares a read of [`RAIN_OCCLUSION`] and [`RAIN_PARAMS`] when the pass's view has both;
    /// otherwise nothing.
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self {
        let (Some(map), Some(params)) = (pass.texture(RAIN_OCCLUSION), pass.buffer(RAIN_PARAMS))
        else {
            return Self::default();
        };
        Self(Some((
            pass.read_texture(map, TextureRead::Sampled),
            pass.read_buffer(params, BufferRead::Uniform),
        )))
    }

    /// The view has a map published for it.
    pub fn published(&self) -> bool {
        self.0.is_some()
    }

    /// The map and its parameters, when published.
    pub fn resolve(&self, ctx: &PassContext<'_>) -> Option<(Texture, Buffer)> {
        let (map, params) = self.0?;
        Some((ctx.texture(map)?, ctx.buffer(params)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    #[test]
    fn the_map_snaps_to_whole_texels() {
        let eye = WorldPos(DVec3::new(90_000.07, 3.0, -7.03));
        let map = RainMap::about(eye);
        assert_eq!(map.corner, [89_872.0, -135.125]);
        for (v, e) in map.corner.iter().zip([eye.0.x, eye.0.z]) {
            assert_eq!((v * 8.0).fract(), 0.0);
            assert!((e - v - 128.0).abs() <= 0.125);
        }
    }

    #[test]
    fn a_roof_covers_what_is_under_it_and_not_itself() {
        let side = RAIN_MAP_SIDE as usize;
        let origin = WorldPos(DVec3::new(1_000.0, 50.0, -2_000.0));
        let map = RainMap::about(origin);
        let mut heights = vec![RAIN_MAP_OPEN; side * side];
        // A roof at a world height of 54 m over the 4 m about the origin.
        for j in 1008..1040 {
            heights[j * side + 1008..j * side + 1040].fill(54.0);
        }
        let covered =
            |x: f32, y: f32, z: f32| rain_covered(&map, &heights, origin, Vec3::new(x, y, z));
        assert_eq!(covered(0.3, 0.0, -0.4), 1.0);
        assert_eq!(covered(1.9, 3.8, 1.9), 1.0);
        assert_eq!(covered(0.3, 4.0, -0.4), 0.0, "the roof's own top");
        assert_eq!(covered(0.3, 6.0, -0.4), 0.0);
        assert_eq!(covered(2.2, 0.0, 0.0), 0.0);
        assert_eq!(covered(2.0, 0.0, 0.0), 0.5, "half way across the edge");
        assert_eq!(covered(500.0, 0.0, 0.0), 0.0, "past the map");
        assert_eq!(covered(f32::NAN, 0.0, 0.0), 0.0);

        let surface = |x: f32, z: f32| rain_surface(&map, &heights, origin, x, z);
        assert_eq!(surface(1.99, -1.99), 4.0);
        assert!(surface(2.01, 0.0) < RAIN_NOWHERE);
        assert!(surface(500.0, 0.0) < RAIN_NOWHERE && surface(f32::NAN, 0.0) < RAIN_NOWHERE);
    }

    #[test]
    fn the_wgsl_and_the_twin_share_their_gap() {
        assert!(RAIN_OCCLUSION_WGSL.contains(&format!("rain_params.map.z + {RAIN_COVER_GAP_M:.1}")));
    }
}
