//! The sea's finest waves (ENV-32): those shorter than the queried sea has, summed on the GPU and
//! drawn only. No query knows of them.
//!
//! Three square layers repeat over the sea ([`LAYERS`]), each with its own band of wavelengths, so
//! that no wave is drawn twice and none is one the queried sea has. A layer is an inverse Fourier
//! transform of 256 by 256: [`Spectrum`] has its waves' amplitudes and phases from the wind the
//! queried waves were drawn from, `rows` turns them to the frame's time and transforms along x, and
//! `columns` along z, into a texture of height, the two slopes and the fold, with mips.
//!
//! The height is kept small, [`HEIGHT_RMS_M`] and never past [`DETAIL_REACH_M`], since a boat does
//! not feel it. The slopes are the wind's own, and what a pixel cannot show of them goes to its
//! roughness: [`lost`] says how much that is for each mip.

use euc_env_water::{OceanSurface, OceanWaveState, WindSea, GRAVITY};
use euc_math::{Rng, StreamId};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::RenderError;
use euc_rhi::{
    AddressMode, BindGroup, BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, Format, PipelineDesc, PipelineHandle, RhiError, SampleKind,
    Sampler, SamplerDesc, ShaderLibrary, ShaderStages, StorageAccess, Texture, TextureDesc,
    TextureRegion, TextureUsage, ViewDimension,
};

use crate::ocean_foam::{fold_gain, white_share};
use crate::water_gpu::WATER_SIN_COS_WGSL;

/// Sums the sea's finest waves.
pub const OCEAN_DETAIL_PASS: &str = "env.ocean_detail";

/// Texels along a side of a layer.
pub(crate) const RES: usize = 256;
/// Wave counts a tile, either way along an axis, go this far: a wave has 4 texels at least.
const MOST: usize = RES / 4;
/// Rows of wave counts, `-MOST..=MOST`.
const ROWS: usize = 2 * MOST + 1;
/// Mips of a layer: 256 to 2 texels.
pub(crate) const MIPS: usize = 8;
/// No detail stands farther from the queried sea.
pub(crate) const DETAIL_REACH_M: f64 = 0.15;
/// The most the layers' heights together are, root mean square.
const HEIGHT_RMS_M: f64 = 0.035;
/// The layers repeat after this long. Each wave's frequency is a whole number of turns in it, so the
/// shader's phases are exact however long the world has run.
const PERIOD_S: f64 = 1024.0;
/// Samples the sampler takes along a stretched pixel.
pub(crate) const ANISOTROPY: u16 = 8;

const TAU: f64 = std::f64::consts::TAU;
const PHASE_STREAM: StreamId = StreamId::from_name("env32.phases");

/// One layer: the metres it repeats after, and the wavelengths it has.
pub(crate) struct Layer {
    pub tile_m: f64,
    pub shortest_m: f64,
    pub longest_m: f64,
}

/// The first has what the queried sea leaves over 9 m, which is nothing in a light wind.
/// `r.env.ocean_cascades` counts them from the first.
pub(crate) const LAYERS: [Layer; 3] = [
    Layer {
        tile_m: 250.0,
        shortest_m: 9.0,
        longest_m: f64::INFINITY,
    },
    Layer {
        tile_m: 37.0,
        shortest_m: 1.25,
        longest_m: 9.0,
    },
    Layer {
        tile_m: 5.0,
        shortest_m: 0.08,
        longest_m: 1.25,
    },
];

/// What a sea's detail is made from: its wind, and the shortest wave a query has of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DetailSea {
    wind_sea: WindSea,
    end_m: f64,
}

impl DetailSea {
    /// `None` for a sea no wind raises.
    pub fn of(state: &OceanWaveState) -> Option<Self> {
        let wind_sea = state.wind_sea?;
        // Waves shorter than the grid holds stay in the sum, so either may have the shortest.
        let grid = (state.cascade.as_ref())
            .map(|grid| 4.0 * euc_env_water::CASCADE_TILE_M / f64::from(grid.res));
        let end_m = (state.waves.iter())
            .map(|w| f64::from(w.wavelength_m))
            .fold(grid.unwrap_or(f64::INFINITY), f64::min);
        Some(Self { wind_sea, end_m })
    }

    /// Whether `surface`, or the one it turns from, has any.
    pub fn any(surface: &OceanSurface) -> bool {
        let from = surface.from.as_ref().map(|(from, _)| from);
        std::iter::once(&surface.now)
            .chain(from)
            .any(|s| s.wind_sea.is_some())
    }
}

/// The waves of a sea's three layers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spectrum {
    /// Amplitudes in metres: a layer after the other, [`ROWS`] rows of z's wave count and in each
    /// one of x's.
    amplitude: Vec<f32>,
    /// What heights are multiplied by to stay within [`HEIGHT_RMS_M`].
    pub height_scale: f32,
    pub any: [bool; 3],
}

/// A wave count of a layer from its place along an axis.
fn count(i: usize) -> f64 {
    i as f64 - MOST as f64
}

impl Spectrum {
    pub fn new(sea: Option<&DetailSea>) -> Self {
        let mut out = Self {
            amplitude: vec![0.0; LAYERS.len() * ROWS * ROWS],
            height_scale: 1.0,
            any: [false; 3],
        };
        let Some(sea) = sea else { return out };
        let wind = sea.wind_sea.wind.direction;
        let mut variance = 0.0;
        for (n, layer) in LAYERS.iter().enumerate() {
            let step = TAU / layer.tile_m;
            let longest = layer.longest_m.min(sea.end_m);
            for row in 0..ROWS {
                for column in 0..ROWS {
                    let m = [count(column), count(row)];
                    let length = m[0].hypot(m[1]);
                    let toward = m[0] * f64::from(wind.x) + m[1] * f64::from(wind.y);
                    if toward <= 0.0 {
                        continue;
                    }
                    let wavelength = layer.tile_m / length;
                    if wavelength < layer.shortest_m || wavelength >= longest {
                        continue;
                    }
                    // The spectrum over wavenumbers, spread by cos^2 about the wind.
                    let k = step * length;
                    let omega = (GRAVITY * k).sqrt();
                    let over_k = sea.wind_sea.density(omega) * GRAVITY / (2.0 * omega) / k;
                    let share = toward / length;
                    let wave = over_k * (2.0 / std::f64::consts::PI) * share * share * step * step;
                    out.amplitude[(n * ROWS + row) * ROWS + column] = (2.0 * wave).sqrt() as f32;
                    out.any[n] |= wave > 0.0;
                    variance += wave;
                }
            }
        }
        if variance > 0.0 {
            out.height_scale = (HEIGHT_RMS_M / variance.sqrt()).min(1.0) as f32;
        }
        out
    }
}

/// For each layer, the mean square slope that a mip has lost, and all of it for the last; for two seas
/// the mean product, since their waves have the same phases. `between` counts what is lost to a filtered
/// read too.
fn lost(a: &Spectrum, b: &Spectrum, between: bool) -> [[f64; MIPS]; 3] {
    std::array::from_fn(|n| {
        let step = TAU / LAYERS[n].tile_m;
        let (mut kept, mut all) = ([0.0f64; MIPS], 0.0);
        for i in 0..ROWS * ROWS {
            let [a, b] = [a, b].map(|s| f64::from(s.amplitude[n * ROWS * ROWS + i]));
            if a * b == 0.0 {
                continue;
            }
            let m = [count(i % ROWS), count(i / ROWS)];
            let steep = 0.5 * a * b * step * step * (m[0] * m[0] + m[1] * m[1]);
            // Each mip is the mean of four texels of the last: a wave keeps the cosine of half the
            // turn between them, along each axis. Reading between texels takes some more, on average.
            let mut left = 1.0;
            for (mip, sum) in kept.iter_mut().enumerate() {
                let half = std::f64::consts::PI / RES as f64 * f64::from(1 << mip);
                let read = m.map(|m| {
                    if between {
                        (2.0 + (2.0 * m * half).cos()) / 3.0
                    } else {
                        1.0
                    }
                });
                *sum += steep * left * left * read[0] * read[1];
                all += if mip == 0 { steep } else { 0.0 };
                left *= (m[0] * half).cos() * (m[1] * half).cos();
            }
        }
        std::array::from_fn(|mip| all - if mip == MIPS - 1 { 0.0 } else { kept[mip] })
    })
}

/// Each wave's phase in turns, and its turns in [`PERIOD_S`]. The same for every sea, so that one
/// turns into another wave by wave.
fn wave_clock() -> impl Iterator<Item = [f32; 2]> {
    let mut rng = Rng::stream(1, PHASE_STREAM);
    (0..LAYERS.len() * ROWS * ROWS).map(move |i| {
        let (column, row) = (i % ROWS, i / ROWS % ROWS);
        let k = TAU / LAYERS[i / (ROWS * ROWS)].tile_m * count(column).hypot(count(row));
        let turns = ((GRAVITY * k).sqrt() * PERIOD_S / TAU).round();
        // 24 bits, which the shader takes as a whole number.
        let phase = (rng.f64() * f64::from(1 << 24)).floor() / f64::from(1 << 24);
        [phase as f32, turns as f32]
    })
}

/// The share of [`PERIOD_S`] that `time_s` is into it, of 2^32.
fn period_share(time_s: f64) -> u32 {
    ((time_s / PERIOD_S).rem_euclid(1.0) * 4_294_967_296.0) as u64 as u32
}

/// The two transforms. Every wave is `a cos(k . x - w t + p)`, the real part of one complex term,
/// so the four fields' spectra are made Hermitian and packed two to a complex transform.
const TRANSFORM_WGSL: &str = r#"
struct DetailFrame {
    // The share of the period, of 2^32; the share of the sea now; the height scales of the sea now
    // and of the one it turns from.
    time: u32,
    now: f32,
    scale: vec2<f32>,
};
@group(0) @binding(0) var<uniform> frame: DetailFrame;
// For each wave: its amplitude in the sea now and in the one it turns from, its phase in turns, and
// its turns in a period.
@group(0) @binding(1) var waves: texture_2d_array<f32>;
// The rows' transforms: height and fold, then the slopes.
@group(0) @binding(2) var<storage, read_write> work: array<vec4<f32>>;

const RES: u32 = 256u;
const MOST: i32 = 64;
const ROWS: u32 = 129u;

var<workgroup> a: array<vec4<f32>, 256>;
var<workgroup> b: array<vec4<f32>, 256>;

// Both of a pair of complex numbers by one.
fn turn(v: vec4<f32>, by: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(v.x * by.x - v.y * by.y, v.x * by.y + v.y * by.x, v.z * by.x - v.w * by.y, v.z * by.y + v.w * by.x);
}

// One of the 64 butterflies of a radix-4 step of a Stockham transform, `p` the length so far.
fn butterfly(i: u32, p: u32, v0: vec4<f32>, v1: vec4<f32>, v2: vec4<f32>, v3: vec4<f32>) -> array<vec4<f32>, 4> {
    let angle = 6.28318530718 * f32(i & (p - 1u)) / f32(4u * p);
    // The turns by twice and three times from the first's keep one rounding each.
    let u1 = turn(v1, water_sin_cos(angle).yx);
    let u2 = turn(v2, water_sin_cos(2.0 * angle).yx);
    let u3 = turn(v3, water_sin_cos(3.0 * angle).yx);
    let s = v0 + u2;
    let d = v0 - u2;
    let t = u1 + u3;
    let e = u1 - u3;
    let q = vec4<f32>(-e.y, e.x, -e.w, e.z);
    return array<vec4<f32>, 4>(s + t, d + q, s - t, d - q);
}

fn place(i: u32, p: u32) -> u32 {
    return ((i & ~(p - 1u)) << 2u) + (i & (p - 1u));
}

// The inverse transform of `a`, in place, by a workgroup of 64.
fn transform(i: u32) {
    var out: array<vec4<f32>, 4>;
    var j = 0u;
    workgroupBarrier();
    out = butterfly(i, 1u, a[i], a[i + 64u], a[i + 128u], a[i + 192u]);
    j = place(i, 1u);
    b[j] = out[0];
    b[j + 1u] = out[1];
    b[j + 2u] = out[2];
    b[j + 3u] = out[3];
    workgroupBarrier();
    out = butterfly(i, 4u, b[i], b[i + 64u], b[i + 128u], b[i + 192u]);
    j = place(i, 4u);
    a[j] = out[0];
    a[j + 4u] = out[1];
    a[j + 8u] = out[2];
    a[j + 12u] = out[3];
    workgroupBarrier();
    out = butterfly(i, 16u, a[i], a[i + 64u], a[i + 128u], a[i + 192u]);
    j = place(i, 16u);
    b[j] = out[0];
    b[j + 16u] = out[1];
    b[j + 32u] = out[2];
    b[j + 48u] = out[3];
    workgroupBarrier();
    out = butterfly(i, 64u, b[i], b[i + 64u], b[i + 128u], b[i + 192u]);
    j = place(i, 64u);
    a[j] = out[0];
    a[j + 64u] = out[1];
    a[j + 128u] = out[2];
    a[j + 192u] = out[3];
    workgroupBarrier();
}

// The wave count at a place along an axis of the transform.
fn count(i: u32) -> i32 {
    return select(i32(i), i32(i) - i32(RES), i > RES / 2u);
}

// The wave `m` of a layer: its cosine and sine now, its amplitude for height and that for slope.
fn wave(m: vec2<i32>, layer: u32) -> vec4<f32> {
    let w = textureLoad(waves, m + MOST, layer, 0);
    let turns = (u32(w.z * 16777216.0) << 8u) - u32(w.w) * frame.time;
    let sc = water_sin_cos(f32(bitcast<i32>(turns)) * 1.46291807927e-9);
    let was = 1.0 - frame.now;
    return vec4<f32>(sc.y, sc.x, frame.now * frame.scale.x * w.x + was * frame.scale.y * w.y, frame.now * w.x + was * w.y);
}

fn detail_step(layer: u32) -> f32 {
    return 6.28318530718 / select(select(5.0, 37.0, layer == 1u), 250.0, layer == 0u);
}

// Heights are this much larger while they are transformed, so that the fold beside them, which is
// larger by about the waves' wavenumber, does not take their last digits.
fn height_gain(layer: u32) -> f32 {
    return select(select(20.0, 2.0, layer == 1u), 0.5, layer == 0u);
}

// The spectra of (height + i fold, slope x + i slope z).
fn spectrum(m: vec2<i32>, layer: u32) -> vec4<f32> {
    if (max(abs(m.x), abs(m.y)) > MOST) {
        return vec4<f32>(0.0);
    }
    let k = vec2<f32>(m) * detail_step(layer);
    let one = wave(m, layer);
    let other = wave(-m, layer);
    let height = 0.5 * height_gain(layer) * vec2<f32>(one.x * one.z + other.x * other.z, one.y * one.z - other.y * other.z);
    let steep = 0.5 * vec2<f32>(one.x * one.w + other.x * other.w, one.y * one.w - other.y * other.w);
    let fold = length(k) * steep;
    return vec4<f32>(
        height + vec2<f32>(-fold.y, fold.x),
        -k.y * steep.x - k.x * steep.y,
        -k.y * steep.y + k.x * steep.x,
    );
}

@compute @workgroup_size(64)
fn rows(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let z = i32(group.x) - MOST;
    for (var n = i; n < RES; n = n + 64u) {
        a[n] = spectrum(vec2<i32>(count(n), z), group.y);
    }
    transform(i);
    let first = (group.y * ROWS + group.x) * RES;
    for (var n = i; n < RES; n = n + 64u) {
        work[first + n] = a[n];
    }
}

// Column `x` of a layer into `a`: height, fold and the slopes at each z.
fn column(x: u32, layer: u32, i: u32) {
    for (var n = i; n < RES; n = n + 64u) {
        let z = count(n);
        var v = vec4<f32>(0.0);
        if (abs(z) <= MOST) {
            v = work[(layer * ROWS + u32(z + MOST)) * RES + x];
        }
        a[n] = v;
    }
    transform(i);
    for (var n = i; n < RES; n = n + 64u) {
        a[n].x = a[n].x / height_gain(layer);
    }
}
"#;

const COLUMNS_WGSL: &str = r#"
@group(0) @binding(3) var detail_out: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(64)
fn columns(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    column(group.x, group.y, i);
    for (var n = i; n < RES; n = n + 64u) {
        // Height, the slopes, the fold.
        textureStore(detail_out, vec2<u32>(group.x, n), group.y, a[n].xzwy);
    }
}
"#;

const MIP_WGSL: &str = r#"
@group(0) @binding(0) var finer: texture_2d_array<f32>;
@group(0) @binding(1) var coarser: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn halve(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(coarser))) {
        return;
    }
    var sum = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        sum = sum + textureLoad(finer, 2u * id.xy + vec2<u32>(i & 1u, i >> 1u), id.z, 0);
    }
    textureStore(coarser, id.xy, id.z, 0.25 * sum);
}
"#;

fn transform_wgsl() -> String {
    format!("{WATER_SIN_COS_WGSL}{TRANSFORM_WGSL}")
}

const LAYERED: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: false },
    dimension: ViewDimension::D2Array,
    multisampled: false,
};

/// The layers as a surface's draw binds them, filtered.
pub(crate) const DETAIL_TEXTURE: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D2Array,
    multisampled: false,
};

const WRITTEN: BindingType = BindingType::StorageTexture {
    format: Format::Rgba16Float,
    access: StorageAccess::WriteOnly,
    dimension: ViewDimension::D2Array,
};

pub(crate) fn detail_sampler(device: &Device) -> Result<Sampler, RhiError> {
    device.create_sampler(&SamplerDesc {
        address: AddressMode::Repeat,
        anisotropy: ANISOTROPY,
        ..SamplerDesc::linear("env.ocean_detail")
    })
}

/// What a draw needs of a frame's detail besides the texture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DetailDraw {
    /// Layers that have waves, in [`LAYERS`]' order.
    pub on: [bool; 3],
    /// The mean square slope each layer's mips have lost, and of the fold, which is the slope's.
    pub lost: [[f32; MIPS]; 3],
    /// What the fold is multiplied by for foam ([`fold_gain`]), 0 for no
    /// foam.
    pub fold_gain: f32,
    /// Goes up when one sea takes another's place at once.
    pub change: u64,
    /// The sea shows its layers in place of itself.
    pub show: bool,
}

/// The layers on the GPU: made the first time a sea has any.
pub(crate) struct Detail {
    /// What the rows and the columns bind.
    steps: [BindGroup; 2],
    /// What each mip after the first binds.
    halves: Vec<BindGroup>,
    rows: PipelineHandle,
    columns: PipelineHandle,
    mip: PipelineHandle,
    frame: Buffer,
    work: Buffer,
    waves: Texture,
    pub texture: Texture,
    clock: Vec<[f32; 2]>,
    /// What `waves` was made from: the sea now and the one it turns from.
    seas: [Option<DetailSea>; 2],
    spectra: [Spectrum; 2],
    /// [`lost`] of the sea now, of the two, and of the one it turns from.
    lost: [[[f64; MIPS]; 3]; 3],
    change: u64,
    /// The time, share and layers `texture` was made for.
    held: Option<([u32; 2], [bool; 3])>,
}

impl Detail {
    pub fn new(device: &Device, shaders: &ShaderLibrary) -> Result<Self, RenderError> {
        let layout = |label: &str, types: &[BindingType]| {
            let entries = types.iter().enumerate();
            let entry = |(i, ty): (usize, &BindingType)| {
                BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty)
            };
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(
                label,
                entries.map(entry).collect(),
            ))
        };
        let work = BindingType::StorageBuffer { read_only: false };
        let shared = [BindingType::UniformBuffer, LAYERED, work];
        let layouts = [
            layout("env.ocean_rows", &shared)?,
            layout(
                "env.ocean_columns",
                &[shared[0], shared[1], shared[2], WRITTEN],
            )?,
            layout("env.ocean_detail_mip", &[LAYERED, WRITTEN])?,
        ];
        let pipeline = |source: &str, stage: &str, layout| {
            create_pipeline(
                device,
                shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: format!("{OCEAN_DETAIL_PASS}.{stage}"),
                    shader: shaders.stage(source, stage),
                    layouts: vec![layout],
                    push_constant_bytes: 0,
                }),
            )
        };
        let transform = transform_wgsl();
        let mut desc = TextureDesc::d2(
            "env.ocean_waves",
            ROWS as u32,
            ROWS as u32,
            Format::Rgba32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        desc.array_layers = LAYERS.len() as u16;
        let waves = device.create_texture(&desc)?;
        let frame = device.create_buffer(&BufferDesc::new(
            OCEAN_DETAIL_PASS,
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let work = device.create_buffer(&BufferDesc::new(
            "env.ocean_detail_work",
            (LAYERS.len() * ROWS * RES * 16) as u64,
            BufferUsage::STORAGE,
        ))?;
        let texture = device.create_texture(&layers_desc(RES as u32, MIPS as u16))?;
        let group = |layout, bound| {
            let desc = BindGroupDesc::sequential(OCEAN_DETAIL_PASS, layout, bound);
            device.create_bind_group(&desc)
        };
        let of_mip = |mip| BindingResource::TextureMip { texture, mip };
        let shared = vec![
            BindingResource::buffer(frame),
            BindingResource::Texture(waves),
            BindingResource::buffer(work),
        ];
        let mut columns = shared.clone();
        columns.push(of_mip(0));
        let halve = |mip| group(layouts[2], vec![of_mip(mip - 1), of_mip(mip)]);
        let none = Spectrum::new(None);
        Ok(Self {
            steps: [group(layouts[0], shared)?, group(layouts[1], columns)?],
            halves: (1..MIPS as u32).map(halve).collect::<Result<_, _>>()?,
            rows: pipeline(&transform, "rows", layouts[0])?,
            columns: pipeline(&format!("{transform}{COLUMNS_WGSL}"), "columns", layouts[1])?,
            mip: pipeline(MIP_WGSL, "halve", layouts[2])?,
            frame,
            work,
            waves,
            texture,
            clock: wave_clock().collect(),
            seas: [None; 2],
            spectra: [none.clone(), none],
            lost: [[[0.0; MIPS]; 3]; 3],
            change: 0,
            held: None,
        })
    }

    /// Sums `surface`'s first `layers` layers at its time, unless the texture has them.
    pub fn run(
        &mut self,
        device: &Device,
        surface: &OceanSurface,
        layers: u32,
    ) -> Result<DetailDraw, RhiError> {
        let from = surface.from.as_ref();
        let want = [
            DetailSea::of(&surface.now),
            from.and_then(|(from, _)| DetailSea::of(from)),
        ];
        // A sea that is no longer turned from can stay: it has no share.
        let same = want[0] == self.seas[0] && (from.is_none() || want[1] == self.seas[1]);
        if !same {
            // A change of sea makes the last one the one turned from.
            let old = std::mem::replace(&mut self.seas, want);
            let mut have = std::mem::replace(
                &mut self.spectra,
                [Spectrum::new(None), Spectrum::new(None)],
            );
            for (i, sea) in want.iter().enumerate() {
                self.spectra[i] = match old.iter().position(|s| s == sea) {
                    Some(at) => std::mem::replace(&mut have[at], Spectrum::new(sea.as_ref())),
                    None => Spectrum::new(sea.as_ref()),
                };
            }
            let [a, b] = &self.spectra;
            self.lost = [(a, a), (a, b), (b, b)].map(|(a, b)| lost(a, b, true));
            if from.is_none() && old[0] != want[0] {
                self.change += 1;
            }
            self.write_waves(device)?;
            self.held = None;
        }
        let now = from.map_or(1.0, |(_, share)| 1.0 - *share) as f32;
        let [a, b] = &self.spectra;
        let turning = now < 1.0;
        let on =
            std::array::from_fn(|i| (i as u32) < layers && (a.any[i] || (turning && b.any[i])));
        let w = f64::from(now);
        let share = [w * w, 2.0 * w * (1.0 - w), (1.0 - w) * (1.0 - w)];
        let mut draw = DetailDraw {
            on,
            fold_gain: 0.0,
            change: self.change,
            show: false,
            lost: std::array::from_fn(|i| {
                std::array::from_fn(|mip| {
                    (0..3).map(|n| share[n] * self.lost[n][i][mip]).sum::<f64>() as f32
                })
            }),
        };
        let white = [0, 1].map(|i| {
            let wind = self.seas[i].map(|s| s.wind_sea);
            wind.map_or(0.0, |s| {
                white_share(f64::from(s.wind.speed_mps) * f64::from(s.amplitude_scale))
            })
        });
        let folds = (0..3).filter(|i| on[*i]).map(|i| draw.lost[i][MIPS - 1]);
        draw.fold_gain = fold_gain(
            w * white[0] + (1.0 - w) * white[1],
            f64::from(folds.sum::<f32>()),
        ) as f32;
        let time = period_share(surface.now.time_s);
        let key = Some(([time, now.to_bits()], on));
        if key == self.held || !on.contains(&true) {
            return Ok(draw);
        }
        let bytes: Vec<u8> = [
            time,
            now.to_bits(),
            a.height_scale.to_bits(),
            b.height_scale.to_bits(),
        ]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
        device.write_buffer(self.frame, 0, &bytes)?;
        device.submit_with(OCEAN_DETAIL_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(OCEAN_DETAIL_PASS));
            let steps = [(self.rows, ROWS), (self.columns, RES)];
            for ((pipeline, groups), group) in steps.into_iter().zip(self.steps) {
                encoder.set_pipeline(pipeline);
                encoder.set_bind_group(0, group);
                encoder.dispatch(groups as u32, LAYERS.len() as u32, 1);
            }
            encoder.set_pipeline(self.mip);
            for (mip, group) in (1..).zip(&self.halves) {
                encoder.set_bind_group(0, *group);
                let groups = (RES as u32 >> mip).div_ceil(8);
                encoder.dispatch(groups, groups, LAYERS.len() as u32);
            }
            encoder.end_compute_pass();
        });
        self.held = key;
        Ok(draw)
    }

    fn write_waves(&self, device: &Device) -> Result<(), RhiError> {
        let [now, from] = &self.spectra;
        let amplitudes = now.amplitude.iter().zip(&from.amplitude);
        let bytes: Vec<u8> = amplitudes
            .zip(&self.clock)
            .flat_map(|((now, from), [phase, turns])| [*now, *from, *phase, *turns])
            .flat_map(f32::to_le_bytes)
            .collect();
        for (i, layer) in bytes
            .as_chunks::<{ ROWS * ROWS * 16 }>()
            .0
            .iter()
            .enumerate()
        {
            let mut region = TextureRegion::full(ROWS as u32, ROWS as u32);
            region.origin[2] = i as u32;
            device.write_texture(self.waves, &region, layer, None)?;
        }
        Ok(())
    }

    /// Handles are not freed on drop.
    pub fn destroy(self, device: &Device) {
        for group in self.steps.into_iter().chain(self.halves) {
            device.destroy_bind_group(group);
        }
        device.destroy_buffer(self.frame);
        device.destroy_buffer(self.work);
        device.destroy_texture(self.waves);
        device.destroy_texture(self.texture);
    }
}

fn layers_desc(res: u32, mips: u16) -> TextureDesc {
    let mut desc = TextureDesc::d2(
        "env.ocean_detail",
        res,
        res,
        Format::Rgba16Float,
        TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
    );
    desc.array_layers = LAYERS.len() as u16;
    desc.mip_levels = mips;
    desc
}

/// One texel for a surface with no layers.
pub(crate) fn no_detail(device: &Device) -> Result<Texture, RhiError> {
    device.create_texture(&layers_desc(1, 1))
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        OceanCascade, OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterShape, WaterWorld,
    };
    use euc_math::Vec2;

    use super::*;

    fn sea(speed_mps: f32, seed: u64, res: Option<u32>) -> OceanSettings {
        let wind = OceanWind {
            direction: Vec2::new(0.8, 0.6),
            speed_mps,
        };
        OceanSettings {
            cascade: res.map(|res| OceanCascade { res }),
            ..OceanSettings::wind_sea(2.0, seed, wind)
        }
    }

    fn world(settings: OceanSettings) -> WaterWorld {
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(settings, 0, 0).unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
            .unwrap();
        world
    }

    fn spectrum(speed_mps: f32, res: Option<u32>) -> (OceanSurface, Spectrum) {
        let surface = world(sea(speed_mps, 5, res)).ocean_surface(0, 0.0).unwrap();
        let sea = DetailSea::of(&surface.now).unwrap();
        (surface, Spectrum::new(Some(&sea)))
    }

    /// The waves of a layer: their counts and amplitudes.
    fn waves(spectrum: &Spectrum, layer: usize) -> impl Iterator<Item = ([f64; 2], f64)> + '_ {
        let all = spectrum.amplitude[layer * ROWS * ROWS..][..ROWS * ROWS].iter();
        all.enumerate()
            .map(|(i, a)| ([count(i % ROWS), count(i / ROWS)], f64::from(*a)))
            .filter(|(_, a)| *a > 0.0)
    }

    /// No wave is in two layers or in the queried sea too, and the heights stay small.
    #[test]
    fn no_wave_is_drawn_twice() {
        for speed in [1.0, 5.0, 10.0, 20.0, 30.0] {
            for res in [None, Some(64), Some(256)] {
                let (surface, spectrum) = spectrum(speed, res);
                let queried = surface.now.waves.iter().map(|w| f64::from(w.wavelength_m));
                // The grid's shortest is 4 of its cells.
                let grid = res.map_or(f64::INFINITY, |res| 1_000.0 / f64::from(res));
                let shortest_m = queried.fold(grid, f64::min);
                let mut variance = 0.0;
                for (n, layer) in LAYERS.iter().enumerate() {
                    let mut lengths = [f64::INFINITY, 0.0f64];
                    for (m, a) in waves(&spectrum, n) {
                        let length = layer.tile_m / m[0].hypot(m[1]);
                        lengths = [lengths[0].min(length), lengths[1].max(length)];
                        assert!(m[0].abs().max(m[1].abs()) <= MOST as f64);
                        variance += 0.5 * a * a;
                    }
                    println!("{speed} m/s {res:?} layer {n}: {lengths:?} m");
                    assert!(lengths[0] >= layer.shortest_m);
                    assert!(lengths[1] < layer.longest_m.min(shortest_m));
                    assert_eq!(spectrum.any[n], lengths[1] > 0.0);
                }
                let rms = variance.sqrt() * f64::from(spectrum.height_scale);
                println!("  heights' rms {rms:.4} m of {:.4}", variance.sqrt());
                assert!(rms <= HEIGHT_RMS_M * 1.000_001);
            }
        }
    }

    /// `rows` then the same `columns` as the texture is made with, into a buffer.
    const OUT_WGSL: &str = r#"
@group(0) @binding(3) var<storage, read_write> detail_out: array<vec4<f32>>;

@compute @workgroup_size(64)
fn out(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    column(group.x, group.y, i);
    for (var n = i; n < RES; n = n + 64u) {
        detail_out[(group.y * RES + n) * RES + group.x] = a[n];
    }
}
"#;

    /// The detail's transform of its own frame before it is rounded to the texture: height, fold and
    /// the slopes, a layer after the other.
    fn transformed(device: &Device, detail: &Detail) -> Vec<[f32; 4]> {
        let storage = BindingType::StorageBuffer { read_only: false };
        let types = [BindingType::UniformBuffer, LAYERED, storage, storage];
        let entries = types.iter().enumerate();
        let entry = |(i, ty): (usize, &BindingType)| {
            BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty)
        };
        let desc = BindGroupLayoutDesc::new("test.out", entries.map(entry).collect());
        let layout = device.create_bind_group_layout(&desc).unwrap();
        let library = ShaderLibrary::new();
        let source = format!("{}{OUT_WGSL}", transform_wgsl());
        let pipeline = create_pipeline(
            device,
            &library,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.out".into(),
                shader: library.stage(&source, "out"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
        )
        .unwrap();
        let bytes = (LAYERS.len() * RES * RES * 16) as u64;
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC;
        let out = device
            .create_buffer(&BufferDesc::new("test.out", bytes, usage))
            .unwrap();
        let bound = vec![
            BindingResource::buffer(detail.frame),
            BindingResource::Texture(detail.waves),
            BindingResource::buffer(detail.work),
            BindingResource::buffer(out),
        ];
        let group = BindGroupDesc::sequential("test.out", layout, bound);
        let group = device.create_bind_group(&group).unwrap();
        device.submit_with("test.out", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("test.out"));
            encoder.set_pipeline(pipeline);
            encoder.set_bind_group(0, group);
            encoder.dispatch(RES as u32, LAYERS.len() as u32, 1);
            encoder.end_compute_pass();
        });
        let read = device.read_buffer(out, 0, bytes).unwrap();
        let floats: Vec<f32> = read
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        floats.as_chunks::<4>().0.to_vec()
    }

    /// The four fields of a layer summed wave by wave in `f64`, along x and then along z. `waves` has
    /// each wave's count, phase now in radians, and amplitude for height and for slope.
    fn direct(layer: &Layer, waves: &[([f64; 2], f64, [f64; 2])]) -> Vec<[f64; 4]> {
        let turns: Vec<(f64, f64)> = (0..RES)
            .map(|i| (TAU * i as f64 / RES as f64).sin_cos())
            .collect();
        let at = |m: f64, i: usize| turns[(m as i64 * i as i64).rem_euclid(RES as i64) as usize];
        // Height, fold and slopes as four complex sums; the real parts are the fields.
        let mut rows = vec![[[0.0f64; 2]; 4]; ROWS * RES];
        for (m, phase, [high, steep]) in waves {
            let step = TAU / layer.tile_m;
            let (s, c) = phase.sin_cos();
            let k = [m[0] * step, m[1] * step];
            let along = k[0].hypot(k[1]);
            let terms = [
                [high * c, high * s],
                [along * steep * c, along * steep * s],
                [-k[0] * steep * s, k[0] * steep * c],
                [-k[1] * steep * s, k[1] * steep * c],
            ];
            let row = (m[1] + MOST as f64) as usize;
            for x in 0..RES {
                let (s, c) = at(m[0], x);
                for (sum, [re, im]) in rows[row * RES + x].iter_mut().zip(terms) {
                    sum[0] += re * c - im * s;
                    sum[1] += re * s + im * c;
                }
            }
        }
        let mut out = vec![[0.0; 4]; RES * RES];
        for row in 0..ROWS {
            for z in 0..RES {
                let (s, c) = at(count(row), z);
                for x in 0..RES {
                    let sums = rows[row * RES + x];
                    for (field, [re, im]) in out[z * RES + x].iter_mut().zip(sums) {
                        *field += re * c - im * s;
                    }
                }
            }
        }
        out
    }

    /// The waves the shader sums at `time_s`, as the module's documentation has them.
    fn expected(
        detail: &Detail,
        layer: usize,
        now: f64,
        time_s: f64,
    ) -> Vec<([f64; 2], f64, [f64; 2])> {
        let time = f64::from(period_share(time_s)) / 4_294_967_296.0;
        let [a, b] = &detail.spectra;
        (0..ROWS * ROWS)
            .filter_map(|i| {
                let at = layer * ROWS * ROWS + i;
                let of = |s: &Spectrum| f64::from(s.amplitude[at]);
                let steep = now * of(a) + (1.0 - now) * of(b);
                let high = now * of(a) * f64::from(a.height_scale)
                    + (1.0 - now) * of(b) * f64::from(b.height_scale);
                let [phase, turns] = detail.clock[at].map(f64::from);
                let phase = TAU * (phase - turns * time).rem_euclid(1.0);
                (steep > 0.0).then_some(([count(i % ROWS), count(i / ROWS)], phase, [high, steep]))
            })
            .collect()
    }

    /// The transform against the direct sum, to 1e-5 root mean square of each field; the energy of
    /// the sum against its waves'; and the texture and its mips against both. Settled, three days in,
    /// and half way from one sea to another.
    #[test]
    fn the_transform_is_the_sum_of_its_waves() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut detail = Detail::new(&device, &ShaderLibrary::new()).unwrap();
        let mut world = world(sea(10.0, 5, Some(64)));
        world.set_ocean(sea(16.0, 9, None), 1_000, 600).unwrap();
        for (tick, now) in [(1_300, 0.5), (15_552_007, 1.0)] {
            let surface = world.ocean_surface(tick, 0.25).unwrap();
            let now = match &surface.from {
                Some((_, share)) => 1.0 - share,
                None => now,
            };
            let draw = detail.run(&device, &surface, 3).unwrap();
            assert!(draw.on.contains(&true));
            let got = transformed(&device, &detail);
            // What the mips have lost of the slope is what the table says.
            let [a, b] = &detail.spectra;
            let w = f64::from(now as f32);
            let tables = [
                (w * w, lost(a, a, false)),
                (2.0 * w * (1.0 - w), lost(a, b, false)),
                ((1.0 - w) * (1.0 - w), lost(b, b, false)),
            ];
            for n in 0..LAYERS.len() {
                let table = |mip: usize| -> f64 { tables.iter().map(|(s, t)| s * t[n][mip]).sum() };
                let all = table(MIPS - 1);
                for mip in 0..MIPS - 1 {
                    let data = device.read_texture(detail.texture, mip as u32, n as u32);
                    let texels = data.unwrap().to_f32().unwrap();
                    let sum: f32 = texels.iter().map(|t| t[1] * t[1] + t[2] * t[2]).sum();
                    let kept = f64::from(sum) / texels.len() as f64;
                    let off = (all - table(mip) - kept).abs() / all;
                    assert!(off <= 0.03, "layer {n} mip {mip}: {kept} of {all}, {off}");
                }
            }
            for (n, layer) in LAYERS.iter().enumerate() {
                let waves = expected(&detail, n, f64::from(now as f32), surface.now.time_s);
                assert_eq!(draw.on[n], !waves.is_empty());
                let want = direct(layer, &waves);
                let got = &got[n * RES * RES..][..RES * RES];
                let cells = (RES * RES) as f64;
                for (field, name) in ["height", "fold", "slope x", "slope z"].iter().enumerate() {
                    let sum = |f: &dyn Fn(usize) -> f64| (0..RES * RES).map(f).sum::<f64>() / cells;
                    let have = |i: usize| f64::from(got[i][field]);
                    let off = sum(&|i| (have(i) - want[i][field]).powi(2)).sqrt();
                    let rms = sum(&|i| want[i][field].powi(2)).sqrt();
                    let energy: f64 = waves
                        .iter()
                        .map(|(m, _, [high, steep])| {
                            let k = m.map(|m| m * TAU / layer.tile_m);
                            let of = [*high, steep * k[0].hypot(k[1]), steep * k[0], steep * k[1]];
                            0.5 * of[field] * of[field]
                        })
                        .sum();
                    let share = sum(&|i| have(i) * have(i)) / energy;
                    println!(
                        "tick {tick} layer {n} {name}: rms {rms:.5}, off by {:.2e} of it, {share:.7} of the energy",
                        off / rms
                    );
                    assert!(rms > 0.0 && off <= 1e-5 * rms);
                    assert!((share - 1.0).abs() <= 1e-5);
                }
            }
        }
        detail.destroy(&device);
    }
}
