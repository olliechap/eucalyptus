//! Foam on the open sea (ENV-32): white where its finest waves fold over, drying over [`DRIES_S`].
//!
//! How far the waves fold comes from the layers' own transform (`ocean_detail.rs`): 0 on flat water
//! and 1 where the surface would turn over. Water is white from [`FOLD_FROM`], wholly from
//! [`FOLD_ALL`]. What a texel or a pixel is too wide to show of the folds has a known variance, so
//! [`FOLD_WGSL`] gives the share of it that is white, and a sea is as white far off as near.
//! [`fold_gain`] sets the folds so that a wind whitens as much of the sea as it is seen to.
//!
//! Foam outlasts the crest that made it. A map of [`MAP_RES`] squared about each view's eye keeps
//! what is left of it, fixed to the world and wrapped round as the eye moves. It is dropped when the
//! eye or the time jumps and when the sea changes. Off the map foam is only where the folds are now.
//!
//! Its light is the rivers' and lakes' (ENV-40) and its pattern its own ([`SEA_FOAM_WGSL`], ENV-49):
//! strands about holes, drawn out along the wind. Where all the water is white the holes are still
//! there, so [`mean_cover`] of it is.

use euc_renderer::deferred::create_pipeline;
use euc_renderer::RenderError;
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, Format, PipelineDesc, PipelineHandle, RhiError, Sampler,
    SamplerKind, ShaderLibrary, ShaderStages, Texture, TextureDesc, TextureUsage,
};

use crate::ocean_detail::DetailDraw;

/// Texels along a side of a view's map of foam, and what one is across.
pub(crate) const MAP_RES: u32 = 512;
pub(crate) const TEXEL_M: f64 = 0.4;
/// White water is gone this long after its fold.
pub(crate) const DRIES_S: f64 = 4.0;
/// Water folded this far starts to be white, and this far is all white: the surface's Jacobian under
/// 0.6 and at 0.2.
const FOLD_FROM: f64 = 0.4;
const FOLD_ALL: f64 = 0.8;
/// A hurricane leaves the rest of the sea dark.
const MOST_WHITE: f64 = 0.25;
/// A map older than this is dropped.
const OLDEST_S: f64 = 1.0;

/// Updates a view's map of the sea's foam.
pub const OCEAN_FOAM_PASS: &str = "env.ocean_foam";

/// How much of the water is white where the waves fold it `fold` far and those too fine to be seen
/// add a normal spread of variance `lost`: the mean of a ramp from [`FOLD_FROM`] to [`FOLD_ALL`].
pub(crate) const FOLD_WGSL: &str = r#"
// The mean of how far a normal variable stands over `z`.
fn fold_over(z: f32) -> f32 {
    let x = abs(z);
    let t = 1.0 / (1.0 + 0.2316419 * x);
    let bell = 0.3989422804 * exp(-0.5 * x * x);
    let tail = bell * t * (0.31938153 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
    return max(bell - x * tail, 0.0) + max(-z, 0.0);
}

fn fold_white(fold: f32, lost: f32) -> f32 {
    let spread = sqrt(max(lost, 1e-6));
    let share = spread / (FOLD_ALL - FOLD_FROM);
    return clamp(share * (fold_over((FOLD_FROM - fold) / spread) - fold_over((FOLD_ALL - fold) / spread)), 0.0, 1.0);
}
"#;

pub(crate) fn fold_wgsl() -> String {
    format!("const FOLD_FROM: f32 = {FOLD_FROM};\nconst FOLD_ALL: f32 = {FOLD_ALL};\n{FOLD_WGSL}")
}

/// The CPU copy of [`FOLD_WGSL`]'s `fold_white` over water that is not folded.
fn mean_white(spread: f64) -> f64 {
    let over = |z: f64| {
        let t = 1.0 / (1.0 + 0.2316419 * z);
        let bell = 0.398_942_280_4 * (-0.5 * z * z).exp();
        let series = -1.821_255_978 + t * 1.330_274_429;
        let series = -0.356_563_782 + t * (1.781_477_937 + t * series);
        (bell - z * bell * t * (0.319_381_53 + t * series)).max(0.0)
    };
    spread / (FOLD_ALL - FOLD_FROM) * (over(FOLD_FROM / spread) - over(FOLD_ALL / spread))
}

/// The share of a sea that is white in a wind, as seen from ships: Monahan and O'Muircheartaigh's
/// 3.84e-6 U^3.41 (1980), and no more than [`MOST_WHITE`].
pub(crate) fn white_share(wind_mps: f64) -> f64 {
    (3.84e-6 * wind_mps.powf(3.41)).min(MOST_WHITE)
}

/// What folds of variance `folds` are multiplied by for a share `white` of the sea to be white. The
/// layers are drawn from a spectrum whose fine waves are as steep in any wind, and they have only
/// the sea's finest: by themselves they would whiten a sixtieth to a two-hundredth of what is seen,
/// and hardly more in a storm.
pub(crate) fn fold_gain(white: f64, folds: f64) -> f64 {
    if !(white > 1e-6 && folds > 1e-9) {
        return 0.0;
    }
    let (mut low, mut high) = (0.02f64, 2.0f64);
    for _ in 0..30 {
        let middle = 0.5 * (low + high);
        if mean_white(middle) < white {
            low = middle;
        } else {
            high = middle;
        }
    }
    high / folds.sqrt()
}

/// How far the pattern is drawn out along the wind.
pub(crate) const STREAK: f64 = 2.2;
/// The part of wholly white water that is its holes. Water a little white has all its white in strands.
const HOLES: f64 = 0.35;
/// How white the bubbles under fresh foam make the water in its holes.
const BUBBLES: f64 = 0.12;

/// The sea's foam: a net of strands with holes of 80 cm, 30 cm and 11 cm, longer along the wind. Fresh
/// foam has small holes, and as it dries they open and the strands between them thin.
pub(crate) const SEA_FOAM_WGSL: &str = r#"
// 1 on the lines where the noise passes its middle, falling away on both sides.
fn foam_strand(q: vec2<f32>, count: i32, seed: u32) -> f32 {
    return 1.0 - abs(2.0 * foam_noise(q, count, seed) - 1.0);
}

// How much of a pixel `wide` metres wide is foam where a share `amount` of the water is white. `q` is
// on the pattern, its x along the wind and in units of FOAM_STREAK metres. Holes finer than the pixel
// are left out, and past the widest it is their mean.
fn sea_foam(q: vec2<f32>, amount: f32, wide: f32) -> f32 {
    let fresh = smoothstep(0.2, 1.0, amount);
    let white = clamp(amount, 0.0, 1.0);
    let strands = white * (1.0 - FOAM_HOLES * white);
    let shown = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.4, 0.15, 0.06), vec3<f32>(1.6, 0.6, 0.24), vec3<f32>(wide));
    var cover = strands;
    if (shown.x > 0.0 && amount > 0.0) {
        let bent = q + 0.8 * (vec2<f32>(foam_noise(q, 48, 0x3c6ef372u), foam_noise(q, 48, 0xdaa66d2bu)) - vec2<f32>(0.5));
        let part = mix(vec3<f32>(0.55, 0.3, 0.15), vec3<f32>(0.15, 0.4, 0.45), fresh) * shown;
        var over = part.x * (foam_strand(bent, 80, 0x9e3779b9u) - 0.64);
        if (shown.y > 0.0) {
            over = over + part.y * (foam_strand(bent, 210, 0x7f4a7c15u) - 0.64);
        }
        if (shown.z > 0.0) {
            over = over + part.z * (foam_strand(bent, 560, 0x51a7e3b9u) - 0.64);
        }
        // Spread so that every value from 0 to 1 is about as common, whichever scales are in it.
        let even = smoothstep(-0.34, 0.34, 0.625 * over / length(part));
        // How far a ramp 0.35 wide comes down those values for its mean to be the share asked for.
        let down = select(strands + 0.175, sqrt(0.7 * strands), strands < 0.175);
        cover = mix(strands, clamp((even + down - 1.0) / 0.35, 0.0, 1.0), shown.x);
    }
    return 1.0 - (1.0 - cover) * (1.0 - FOAM_BUBBLES * fresh);
}
"#;

pub(crate) fn sea_foam_wgsl() -> String {
    format!(
        "const FOAM_STREAK: f32 = {STREAK};\nconst FOAM_HOLES: f32 = {HOLES};\n\
         const FOAM_BUBBLES: f32 = {BUBBLES};\n{SEA_FOAM_WGSL}"
    )
}

/// The mean of [`SEA_FOAM_WGSL`]'s `sea_foam` where a share `amount` of the water is white.
#[cfg(test)]
pub(crate) fn mean_cover(amount: f64) -> f64 {
    let fresh = ((amount - 0.2) / 0.8).clamp(0.0, 1.0);
    let fresh = fresh * fresh * (3.0 - 2.0 * fresh);
    1.0 - (1.0 - amount * (1.0 - HOLES * amount)) * (1.0 - BUBBLES * fresh)
}

const MAP_WGSL: &str = r#"
struct FoamFrame {
    // As `OceanView` has them.
    detail: array<vec4<f32>, 3>,
    detail_lost: array<vec4<f32>, 6>,
    // The first texel's middle from the anchor; how much of the white has dried since the last map;
    // the folds' gain.
    first: vec4<f32>,
    // Where the first texel is in the map; the last map's first texel from this one's, in texels.
    at: vec4<i32>,
};
@group(0) @binding(0) var<uniform> ocean: FoamFrame;
@group(0) @binding(1) var ocean_detail: texture_2d_array<f32>;
@group(0) @binding(2) var ocean_repeat: sampler;
@group(0) @binding(3) var last: texture_2d<f32>;
@group(0) @binding(4) var next: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn settle(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = vec2<i32>(id.xy);
    let q = ocean.first.xy + vec2<f32>(cell) * MAP_TEXEL;
    var fold = 0.0;
    var lost = 0.0;
    for (var i = 0u; i < 3u; i = i + 1u) {
        let d = ocean.detail[i];
        if (d.z > 0.0) {
            let mip = max(log2(MAP_TEXEL * d.z * 256.0), 0.0);
            fold = fold + textureSampleLevel(ocean_detail, ocean_repeat, d.xy + q * d.z, i, mip).w;
            lost = lost + ocean_lost(i, mip);
        }
    }
    let gain = ocean.first.w;
    var white = fold_white(gain * fold, gain * gain * lost);
    let place = (cell + ocean.at.xy) % MAP_RES;
    let was = cell - ocean.at.zw;
    if (all(was >= vec2<i32>(0)) && all(was < vec2<i32>(MAP_RES))) {
        white = max(white, textureLoad(last, place, 0).x - ocean.first.z);
    }
    textureStore(next, place, vec4<f32>(white, 0.0, 0.0, 0.0));
}
"#;

/// The foam in a pixel of the sea.
pub(crate) const FOAM_DRAW_WGSL: &str = r#"
@group(1) @binding(9) var ocean_foam: texture_2d<f32>;

// The white the map has at `q`, and how much of it to go by: none past the map's edge.
fn foam_kept(q: vec2<f32>) -> vec2<f32> {
    let at = (q - ocean.foam_map.xy) / MAP_TEXEL;
    let far = max(abs(at.x - 0.5 * f32(MAP_RES)), abs(at.y - 0.5 * f32(MAP_RES))) / (0.5 * f32(MAP_RES));
    let part = 1.0 - smoothstep(0.8, 0.98, far);
    if (part <= 0.0) {
        return vec2<f32>(0.0);
    }
    let low = floor(at);
    let t = at - low;
    let first = vec2<i32>(low) + vec2<i32>(ocean.foam_map.zw);
    var white: vec4<f32>;
    for (var i = 0; i < 4; i = i + 1) {
        white[i] = textureLoad(ocean_foam, (first + vec2<i32>(i & 1, i >> 1u)) % MAP_RES, 0).x;
    }
    return vec2<f32>(mix(mix(white.x, white.y, t.x), mix(white.z, white.w, t.x), t.y), part);
}

// The foam at `q` along the wind of the sea now, `i` 0, or of the one it turns from.
fn foam_along(i: u32, q: vec2<f32>, amount: f32, wide: f32) -> f32 {
    let s = ocean.streaks[i];
    let at = vec2<f32>(dot(q, s.xy) / FOAM_STREAK, dot(q, vec2<f32>(-s.y, s.x)));
    return sea_foam(at + s.zw, amount, wide);
}

// How much of the pixel is foam: that of the folds `s` has now, and of those that were.
fn ocean_white(s: OceanPoint, q: vec2<f32>, wide: f32) -> f32 {
    var amount = 0.0;
    if (ocean.foam.w > 0.0) {
        amount = fold_white(ocean.foam.w * s.fold, ocean.foam.w * ocean.foam.w * s.lost_fold);
        let kept = foam_kept(q);
        amount = max(amount, kept.x * kept.y);
    }
    let foot = water_foot(0u, q);
    var white = 0.0;
    if (amount > 0.0) {
        white = foam_along(0u, q, amount, wide);
        let turning = ocean.level.z;
        if (turning > 0.0 && any(ocean.streaks[0].xy != ocean.streaks[1].xy)) {
            white = mix(white, foam_along(1u, q, amount, wide), turning);
        }
    }
    if (foot.x > 0.0) {
        white = 1.0 - (1.0 - white) * (1.0 - water_foam_running(q, foot, ocean.foam.xyz, wide));
    }
    return white;
}
"#;

pub(crate) fn map_consts() -> String {
    format!("const MAP_RES: i32 = {MAP_RES};\nconst MAP_TEXEL: f32 = {TEXEL_M};\n")
}

fn map_wgsl() -> String {
    format!(
        "{}{}{}{MAP_WGSL}",
        map_consts(),
        crate::ocean_gpu::OCEAN_LOST_WGSL,
        fold_wgsl()
    )
}

/// A texel of the world.
type Cell = [i64; 2];

/// The first cell of the map about `anchor`, which is by the eye.
fn first_cell(anchor: [f64; 2]) -> Cell {
    anchor.map(|v| (v / TEXEL_M).floor() as i64 - i64::from(MAP_RES) / 2)
}

/// A view's map: what it was last made into, and for when and where.
pub(crate) struct FoamView {
    maps: [Texture; 2],
    uniform: Buffer,
    /// The layers' texture, and what writes each map from the other.
    groups: Option<(Texture, [BindGroup; 2])>,
    /// Which of the two holds the foam, its first cell, its time and [`DetailDraw::change`].
    held: Option<(usize, Cell, f64, u64)>,
}

/// Where the view's map is for its draw: the first texel's middle from the anchor, and its place in
/// the map.
pub(crate) type FoamAt = [f32; 4];

pub(crate) struct Foam {
    layout: BindGroupLayout,
    pipeline: PipelineHandle,
    sampler: Sampler,
}

impl Foam {
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        sampler: Sampler,
    ) -> Result<Self, RenderError> {
        let types = [
            BindingType::UniformBuffer,
            crate::ocean_detail::DETAIL_TEXTURE,
            BindingType::Sampler(SamplerKind::Filtering),
            BindingType::TEXTURE_2D_UNFILTERED,
            BindingType::StorageTexture {
                format: Format::R32Float,
                access: euc_rhi::StorageAccess::WriteOnly,
                dimension: euc_rhi::ViewDimension::D2,
            },
        ];
        let entries = types.iter().enumerate();
        let entry = |(i, ty): (usize, &BindingType)| {
            BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty)
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            OCEAN_FOAM_PASS,
            entries.map(entry).collect(),
        ))?;
        let pipeline = create_pipeline(
            device,
            shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: OCEAN_FOAM_PASS.into(),
                shader: shaders.stage(&map_wgsl(), "settle"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
        )?;
        Ok(Self {
            layout,
            pipeline,
            sampler,
        })
    }

    /// Brings `view`'s map to `time_s` about `anchor`. `lanes` is what `OceanView` says of the layers.
    pub fn update(
        &self,
        device: &Device,
        view: &mut FoamView,
        layers: Texture,
        (detail, lanes): (&DetailDraw, &[[f32; 4]]),
        anchor: [f64; 2],
        time_s: f64,
    ) -> Result<FoamAt, RhiError> {
        let cell = first_cell(anchor);
        let middle = [0, 1].map(|a| ((cell[a] as f64 + 0.5) * TEXEL_M - anchor[a]) as f32);
        let place = cell.map(|c| c.rem_euclid(i64::from(MAP_RES)) as i32);
        let at = [middle[0], middle[1], place[0] as f32, place[1] as f32];
        let reach = i64::from(MAP_RES);
        let last = view.held.take().and_then(|(held, from, then, of)| {
            let moved = [0, 1].map(|a| from[a] - cell[a]);
            let passed = time_s - then;
            let near = moved.iter().all(|m| m.abs() < reach);
            (near && (0.0..=OLDEST_S).contains(&passed) && of == detail.change)
                .then_some((held, moved, passed))
        });
        if let Some((held, [0, 0], passed)) = last
            && passed == 0.0
        {
            view.held = Some((held, cell, time_s, detail.change));
            return Ok(at);
        }
        // With no last map, one that lies nowhere near.
        let (held, moved, passed) = last.unwrap_or((1, [2 * reach; 2], 0.0));
        let to = 1 - held;
        let mut frame = lanes.to_vec();
        let dried = (passed / DRIES_S) as f32;
        frame.push([middle[0], middle[1], dried, detail.fold_gain]);
        frame.push(
            [place[0], place[1], moved[0] as i32, moved[1] as i32]
                .map(|v| f32::from_bits(v as u32)),
        );
        let bytes: Vec<u8> = frame
            .iter()
            .flatten()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .collect();
        device.write_buffer(view.uniform, 0, &bytes)?;
        let group = self.groups(device, view, layers)?[to];
        device.submit_with(OCEAN_FOAM_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(OCEAN_FOAM_PASS));
            encoder.set_pipeline(self.pipeline);
            encoder.set_bind_group(0, group);
            encoder.dispatch(MAP_RES / 8, MAP_RES / 8, 1);
            encoder.end_compute_pass();
        });
        view.held = Some((to, cell, time_s, detail.change));
        Ok(at)
    }

    /// The groups that write each of `view`'s maps from the other: kept until the layers are in
    /// another texture.
    fn groups(
        &self,
        device: &Device,
        view: &mut FoamView,
        layers: Texture,
    ) -> Result<[BindGroup; 2], RhiError> {
        if let Some((of, groups)) = view.groups
            && of == layers
        {
            return Ok(groups);
        }
        let group = |to: usize| {
            let bound = vec![
                BindingResource::buffer(view.uniform),
                BindingResource::Texture(layers),
                BindingResource::Sampler(self.sampler),
                BindingResource::Texture(view.maps[1 - to]),
                BindingResource::Texture(view.maps[to]),
            ];
            let desc = BindGroupDesc::sequential(OCEAN_FOAM_PASS, self.layout, bound);
            device.create_bind_group(&desc)
        };
        let groups = [group(0)?, group(1)?];
        if let Some((_, old)) = view.groups.replace((layers, groups)) {
            for group in old {
                device.destroy_bind_group(group);
            }
        }
        Ok(groups)
    }
}

impl FoamView {
    pub fn new(device: &Device) -> Result<Self, RhiError> {
        let map = || {
            device.create_texture(&TextureDesc::d2(
                OCEAN_FOAM_PASS,
                MAP_RES,
                MAP_RES,
                Format::R32Float,
                TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
            ))
        };
        Ok(Self {
            maps: [map()?, map()?],
            uniform: device.create_buffer(&BufferDesc::new(
                OCEAN_FOAM_PASS,
                11 * 16,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            groups: None,
            held: None,
        })
    }

    /// The map as it stands.
    pub fn map(&self) -> Option<Texture> {
        self.held.as_ref().map(|(at, ..)| self.maps[*at])
    }

    /// Handles are not freed on drop.
    pub fn destroy(self, device: &Device) {
        for group in self.groups.into_iter().flat_map(|(_, groups)| groups) {
            device.destroy_bind_group(group);
        }
        for map in self.maps {
            device.destroy_texture(map);
        }
        device.destroy_buffer(self.uniform);
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        OceanCascade, OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterShape, WaterWorld,
    };
    use euc_math::Vec2;

    use super::*;
    use crate::ocean::detail_lanes;
    use crate::ocean_detail::{detail_sampler, Detail};
    use crate::water_gpu::{probe, WATER_FOAM_WGSL};

    /// The ramp's mean over the spread, summed.
    fn white(fold: f64, lost: f64) -> f64 {
        let spread = lost.max(1e-6).sqrt();
        let (mut sum, mut all) = (0.0, 0.0);
        for i in -600..=600 {
            let z = f64::from(i) / 100.0;
            let bell = (-0.5 * z * z).exp();
            let at = (fold + spread * z - FOLD_FROM) / (FOLD_ALL - FOLD_FROM);
            sum += bell * at.clamp(0.0, 1.0);
            all += bell;
        }
        sum / all
    }

    #[test]
    fn white_is_the_mean_of_the_ramp() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let source = format!(
            "{}@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
             if (id.x < arrayLength(&probe_in)) {{\n\
             probe_out[id.x] = vec4<f32>(fold_white(probe_in[id.x].x, probe_in[id.x].y));\n}}\n}}\n",
            fold_wgsl()
        );
        let points: Vec<[f32; 2]> = (0..60)
            .flat_map(|i| [0.0, 1e-4, 0.01, 0.03, 0.2].map(|lost| [i as f32 * 0.03 - 0.6, lost]))
            .collect();
        let bytes = points
            .iter()
            .flat_map(|p| [p[0], p[1], 0.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<u8>>();
        let got = probe(&device, &source, &[0; 16], None, &bytes);
        for ([fold, lost], got) in points.iter().zip(got) {
            let want = white(f64::from(*fold), f64::from(*lost));
            assert!(
                (f64::from(got[0]) - want).abs() <= 1e-3,
                "{fold}, {lost}: {} for {want}",
                got[0]
            );
        }
    }

    /// The pattern covers [`mean_cover`] of the water, seen from near or far, and goes round without
    /// a seam. In wholly white water it still has holes, and it is longer along the wind.
    #[test]
    fn a_seas_foam_covers_its_share_and_keeps_its_holes() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        const MAIN: &str = "
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                if (id.x < arrayLength(&probe_in)) {
                    let a = probe_in[id.x];
                    probe_out[id.x] = vec4<f32>(sea_foam(a.xy, a.z, a.w), sea_foam(a.xy + vec2<f32>(64.0, -128.0), a.z, a.w), 0.0, 0.0);
                }
            }";
        let source = format!("{WATER_FOAM_WGSL}{}{MAIN}", sea_foam_wgsl());
        let ask = |points: &[[f32; 4]]| {
            let bytes = points.iter().flatten().flat_map(|v| v.to_le_bytes());
            probe(
                &device,
                &source,
                &[0; 16],
                None,
                &bytes.collect::<Vec<u8>>(),
            )
        };
        const SIDE: usize = 256;
        // Every 25 cm of the pattern.
        let over = |amount: f32, wide: f32| -> Vec<[f32; 4]> {
            (0..SIDE * SIDE)
                .map(|i| {
                    [
                        (i % SIDE) as f32 * 0.25,
                        (i / SIDE) as f32 * 0.25,
                        amount,
                        wide,
                    ]
                })
                .collect()
        };
        for wide in [0.001, 0.12, 0.3, 0.8, 2.0] {
            for amount in [0.0, 0.1, 0.3, 0.5, 0.7, 0.9, 1.0] {
                let got = ask(&over(amount, wide));
                let cover = got.iter().map(|g| g[0]).sum::<f32>() / got.len() as f32;
                let want = mean_cover(f64::from(amount)) as f32;
                println!("{amount} of the water, {wide} m a pixel: {cover:.3} for {want:.3}");
                assert!((cover - want).abs() <= 0.06, "{cover} for {want}");
                let round = got.iter().map(|g| (g[0] - g[1]).abs()).fold(0.0, f32::max);
                assert!(round <= 1e-2, "{round}");
            }
        }
        let whole: Vec<f32> = ask(&over(1.0, 0.001)).iter().map(|g| g[0]).collect();
        let share = |of: &dyn Fn(f32) -> bool| {
            whole.iter().filter(|v| of(**v)).count() as f32 / whole.len() as f32
        };
        let (holes, strands) = (share(&|v| v < 0.4), share(&|v| v > 0.9));
        println!("wholly white water: {holes:.3} holes, {strands:.3} strands");
        assert!(holes > 0.15 && strands > 0.4);
        // Half dried, the mean change over 20 cm along the wind and across it.
        let mut points = Vec::new();
        for [x, y, amount, wide] in over(0.5, 0.001) {
            let along = 0.2 / STREAK as f32;
            points
                .extend([[x, y], [x + along, y], [x, y + 0.2]].map(|[x, y]| [x, y, amount, wide]));
        }
        let got = ask(&points);
        let change = |i: usize| {
            let steps = got.chunks(3).map(|c| (c[i][0] - c[0][0]).abs());
            steps.sum::<f32>() / (got.len() / 3) as f32
        };
        let (along, across) = (change(1), change(2));
        println!("20 cm along the wind changes it by {along:.3}, across it by {across:.3}");
        assert!(across > 1.3 * along);
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    fn world(speed_mps: f32, grid: bool) -> WaterWorld {
        let wind = OceanWind {
            direction: Vec2::new(0.8, 0.6),
            speed_mps,
        };
        let settings = OceanSettings {
            cascade: grid.then_some(OceanCascade { res: 64 }),
            ..OceanSettings::wind_sea(0.0, 5, wind)
        };
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(settings, 0, 0).unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
            .unwrap();
        world
    }

    struct Sea {
        device: Device,
        detail: Detail,
        foam: Foam,
        view: FoamView,
    }

    impl Sea {
        fn new() -> Option<Self> {
            let device = Device::headless_for_test()?;
            let shaders = ShaderLibrary::new();
            let sampler = detail_sampler(&device).unwrap();
            Some(Self {
                detail: Detail::new(&device, &shaders).unwrap(),
                foam: Foam::new(&device, &shaders, sampler).unwrap(),
                view: FoamView::new(&device).unwrap(),
                device,
            })
        }

        /// The map at a tick about `anchor`, from its first cell on.
        fn map(&mut self, world: &WaterWorld, tick: u64, anchor: [f64; 2]) -> Vec<f32> {
            let surface = world.ocean_surface(tick, 0.0).unwrap();
            let draw = self.detail.run(&self.device, &surface, 3).unwrap();
            let lanes = detail_lanes(&draw, anchor);
            let layers = self.detail.texture;
            let time_s = surface.now.time_s;
            let at = self
                .foam
                .update(
                    &self.device,
                    &mut self.view,
                    layers,
                    (&draw, &lanes),
                    anchor,
                    time_s,
                )
                .unwrap();
            let texels = self.device.read_texture_f32(self.view.map().unwrap());
            let texels = texels.unwrap();
            let res = MAP_RES as usize;
            let place = |i: usize, a: usize| (i + at[2 + a] as usize) % res;
            (0..res * res)
                .map(|i| texels[place(i / res, 1) * res + place(i % res, 0)][0])
                .collect()
        }
    }

    fn mean(map: &[f32]) -> f32 {
        map.iter().sum::<f32>() / map.len() as f32
    }

    /// More wind, more white, with the queried grid and without: what is seen at sea, and in a gale
    /// the foam that has not dried yet.
    #[test]
    fn a_stronger_wind_is_whiter() {
        let Some(mut sea) = Sea::new() else { return };
        let mut last = 0.0;
        for speed in [5.0f32, 10.0, 20.0] {
            let shares = [false, true].map(|grid| {
                let world = world(speed, grid);
                // Until it neither gains nor loses, two crests a second.
                let mut map = Vec::new();
                for i in 0..12 {
                    map = sea.map(&world, 600 + 30 * i, [0.0; 2]);
                }
                let drawn = map.iter().map(|w| mean_cover(f64::from(*w)) as f32);
                [mean(&map), drawn.sum::<f32>() / map.len() as f32]
            });
            let seen = white_share(f64::from(speed)) as f32;
            println!("{speed} m/s: {shares:?} of the sea is white, {seen} by observation");
            assert!(shares[0][0] > 1.5 * last);
            // The white water, and what is drawn of it.
            for share in shares.as_flattened() {
                assert!((0.7..1.7).contains(&(share / seen)), "{speed}");
            }
            last = shares[0][0];
        }
    }

    /// Foam dries by a quarter a second, goes with the world as the eye moves, and is only what
    /// the folds make when the eye or the time has jumped.
    #[test]
    fn foam_stays_and_dries() {
        let Some(mut sea) = Sea::new() else { return };
        let world = world(20.0, false);
        let first = sea.map(&world, 600, [0.0; 2]);
        // 15 ticks, and 10 cells along x.
        let second = sea.map(&world, 615, [4.0, 0.0]);
        let fresh = Sea::new().unwrap().map(&world, 615, [4.0, 0.0]);
        let res = MAP_RES as usize;
        let mut stayed = 0;
        for z in 0..res {
            for x in 0..res {
                let was = first.get(z * res + x + 10).filter(|_| x + 10 < res);
                let left = was.map_or(0.0, |w| w - 0.0625);
                let want = fresh[z * res + x].max(left);
                assert!((second[z * res + x] - want).abs() < 1e-5);
                stayed += u32::from(left > fresh[z * res + x]);
            }
        }
        println!("{stayed} texels are white from before");
        assert!(stayed > 100);
        // The same instant asked again, then a jump of the eye, and one of the time.
        assert_eq!(sea.map(&world, 615, [4.0, 0.0]), second);
        sea.map(&world, 616, [4_000.0, 0.0]);
        assert_eq!(sea.map(&world, 615, [4.0, 0.0]), fresh);
        sea.map(&world, 616, [4.0, 0.0]);
        sea.map(&world, 6_000, [4.0, 0.0]);
        sea.map(&world, 616, [4.0, 0.0]);
        assert_eq!(sea.map(&world, 615, [4.0, 0.0]), fresh);
    }
}
