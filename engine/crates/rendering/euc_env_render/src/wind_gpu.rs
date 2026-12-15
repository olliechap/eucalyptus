//! The followed wind volume evaluated on the GPU (ENV-13): `env.wind` runs `WindField::sample`
//! at every texel of the wind texture from the field's [`WindFrame`], with
//! [`crate::WindVolume::rebuild`] as its CPU reference.
//!
//! The gust and turbulence patterns hash 64-bit lattice coordinates (SplitMix64), done here
//! on pairs of `u32`. The lattice coordinate `(x − direction · speed · travel) / scale` is
//! large when the world is far from the origin or the wind has travelled for hours, so its
//! integer part is split off exactly: the volume's corner in `f64` on the CPU, the travelled
//! part by an exact two-product on the GPU, leaving small fractions in `f32`.

use euc_math::{Vec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{PrepareContext, RenderError};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device,
    PipelineDesc, PipelineHandle, ShaderStages, StorageAccess, Texture, ViewDimension,
};
use euc_weather::{WindField, WindFrame};

use crate::wind::WindTexture;

/// The wind pass, as it appears in timings.
pub const WIND_PASS: &str = "env.wind";

const UNIFORM_BYTES: u64 = 17 * 16;

const WIND_WGSL: &str = r#"
struct WindFlowGpu {
    // Unit direction, speed at the reference height.
    dir: vec4<f32>,
    // travel_s / gust scale as a pair of floats, one over the gust scale, unused.
    travel: vec4<f32>,
    // Fractions of the corner's gust lattice x and z, gust scale / turbulence scale as a pair.
    base: vec4<f32>,
    // Integer parts of the corner's gust lattice x and z.
    base_i: vec4<i32>,
    // gust key ^ salt, turbulence key ^ salt, as (lo, hi) pairs.
    keys: vec4<u32>,
};
struct WindUniform {
    // Texels x, y, z; flags (1: region factors, 2: the field follows weather, so it turns).
    vol: vec4<u32>,
    // Texel size in metres, gust boost.
    cell: vec4<f32>,
    // Gust strength, turbulence strength, turn, unused.
    prof: vec4<f32>,
    // The corner's region coordinate in x and z, one over the region cell, unused.
    reg: vec4<f32>,
    // Regions wide, high; height profile points; unused.
    dims: vec4<u32>,
    // Gust time lattice and turbulence time lattice, 64-bit (lo, hi).
    time: vec4<u32>,
    // Their fractions.
    time_f: vec4<f32>,
    flows: array<WindFlowGpu, 2>,
};

@group(0) @binding(0) var<uniform> wind: WindUniform;
@group(0) @binding(1) var<storage, read> heights: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> factors: array<vec2<f32>>;
@group(0) @binding(3) var wind_out: texture_storage_3d<rgba32float, write>;

// 64-bit arithmetic on (lo, hi).
fn mul32(a: u32, b: u32) -> vec2<u32> {
    let al = a & 0xffffu;
    let ah = a >> 16u;
    let bl = b & 0xffffu;
    let bh = b >> 16u;
    let ll = al * bl;
    let lh = al * bh;
    let hl = ah * bl;
    let hh = ah * bh;
    let mid = (ll >> 16u) + (lh & 0xffffu) + (hl & 0xffffu);
    return vec2<u32>((ll & 0xffffu) | (mid << 16u), hh + (lh >> 16u) + (hl >> 16u) + (mid >> 16u));
}
fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let p = mul32(a.x, b.x);
    return vec2<u32>(p.x, p.y + a.x * b.y + a.y * b.x);
}
fn shr64(a: vec2<u32>, n: u32) -> vec2<u32> {
    return vec2<u32>((a.x >> n) | (a.y << (32u - n)), a.y >> n);
}
fn add64(a: vec2<u32>, d: i32) -> vec2<u32> {
    let dl = bitcast<u32>(d);
    let dh = select(0u, 0xffffffffu, d < 0);
    let lo = a.x + dl;
    let carry = select(0u, 1u, lo < a.x);
    return vec2<u32>(lo, a.y + dh + carry);
}
fn wide(i: i32) -> vec2<u32> {
    return vec2<u32>(bitcast<u32>(i), select(0u, 0xffffffffu, i < 0));
}

// euc_weather's hash: the SplitMix64 finaliser of a lattice point.
fn wind_hash(key: vec2<u32>, x: vec2<u32>, z: vec2<u32>, t: vec2<u32>) -> vec2<u32> {
    var h = key
        ^ mul64(x, vec2<u32>(0x7f4a7c15u, 0x9e3779b9u))
        ^ mul64(z, vec2<u32>(0x27d4eb4fu, 0xc2b2ae3du))
        ^ mul64(t, vec2<u32>(0x9e3779f9u, 0x165667b1u));
    h = h ^ shr64(h, 30u);
    h = mul64(h, vec2<u32>(0x1ce4e5b9u, 0xbf58476du));
    h = h ^ shr64(h, 27u);
    h = mul64(h, vec2<u32>(0x133111ebu, 0x94d049bbu));
    return h ^ shr64(h, 31u);
}

fn wind_lerp(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

fn unit(bits: u32) -> f32 {
    return f32(bits >> 8u) / 8388608.0 - 1.0;
}
fn wind_smooth(t: f32) -> f32 {
    return t * t * (3.0 - 2.0 * t);
}

// euc_weather's value_noise at integer lattice (x, z, t) plus fractions f.
fn wind_noise(key: vec2<u32>, x: i32, z: i32, t: vec2<u32>, f: vec3<f32>) -> vec2<f32> {
    let s = vec3<f32>(wind_smooth(f.x), wind_smooth(f.y), wind_smooth(f.z));
    var a: array<f32, 8>;
    var b: array<f32, 8>;
    for (var c = 0u; c < 8u; c = c + 1u) {
        let h = wind_hash(
            key,
            wide(x + i32(c & 1u)),
            wide(z + i32((c >> 1u) & 1u)),
            add64(t, i32((c >> 2u) & 1u)),
        );
        a[c] = unit(h.x);
        b[c] = unit(h.y);
    }
    let ax = wind_lerp(wind_lerp(a[0], a[1], s.x), wind_lerp(a[2], a[3], s.x), s.y);
    let at = wind_lerp(wind_lerp(a[4], a[5], s.x), wind_lerp(a[6], a[7], s.x), s.y);
    let bx = wind_lerp(wind_lerp(b[0], b[1], s.x), wind_lerp(b[2], b[3], s.x), s.y);
    let bt = wind_lerp(wind_lerp(b[4], b[5], s.x), wind_lerp(b[6], b[7], s.x), s.y);
    return vec2<f32>(wind_lerp(ax, at, s.z), wind_lerp(bx, bt, s.z));
}

fn height_factor(h: f32) -> f32 {
    let n = wind.dims.z;
    let first = heights[0];
    if (h <= first.x) {
        return first.y;
    }
    for (var i = 1u; i < n; i = i + 1u) {
        let a = heights[i - 1u];
        let b = heights[i];
        if (h <= b.x) {
            return a.y + (b.y - a.y) * ((h - a.x) / (b.x - a.x));
        }
    }
    return heights[n - 1u].y;
}

fn two_prod(a: f32, b: f32) -> vec2<f32> {
    let p = a * b;
    return vec2<f32>(p, fma(a, b, -p));
}

// A lattice coordinate as (integer, fraction in [0, 1)).
struct Lattice {
    i: i32,
    f: f32,
};
fn normalized(i: i32, g: f32) -> Lattice {
    let fl = floor(g);
    return Lattice(i + i32(fl), g - fl);
}

// The gust lattice coordinate along one axis: (corner + local) / scale − travelled, where the
// travelled part is q · (th + tl) and q = component · speed, exactly as a pair.
fn gust_axis(base_i: i32, base_f: f32, local: f32, inv_scale: f32, component: f32, speed: f32, th: f32, tl: f32) -> Lattice {
    let q = two_prod(component, speed);
    let p = two_prod(q.x, th);
    let pi = floor(p.x);
    let rest = (p.x - pi) + p.y + q.x * tl + q.y * th;
    return normalized(base_i - i32(pi), base_f + local * inv_scale - rest);
}

// The turbulence lattice coordinate: the gust one times gust scale / turbulence scale.
fn turbulence_axis(g: Lattice, rh: f32, rl: f32) -> Lattice {
    let gi = f32(g.i);
    let p = two_prod(gi, rh);
    let pi = floor(p.x);
    let rest = (p.x - pi) + p.y + gi * rl + g.f * rh + g.f * rl;
    return normalized(i32(pi), rest);
}

// euc_weather's flow without the turbulence speed: velocity and gust.
fn flow(k: u32, altitude: f32, local: vec2<f32>, sf: f32, gf: f32) -> vec4<f32> {
    let fl = wind.flows[k];
    let speed = fl.dir.w * sf;
    let mean = speed * height_factor(altitude);
    if (mean <= 0.0) {
        return vec4<f32>(0.0);
    }
    let d = fl.dir.xyz;
    let gx = gust_axis(fl.base_i.x, fl.base.x, local.x, fl.travel.z, d.x, speed, fl.travel.x, fl.travel.y);
    let gz = gust_axis(fl.base_i.y, fl.base.y, local.y, fl.travel.z, d.z, speed, fl.travel.x, fl.travel.y);
    let g = wind_noise(
        fl.keys.xy, gx.i, gz.i, wind.time.xy, vec3<f32>(gx.f, gz.f, wind.time_f.x));
    let gust = wind.prof.x * gf * g.x + wind.cell.w;
    let tx = turbulence_axis(gx, fl.base.z, fl.base.w);
    let tz = turbulence_axis(gz, fl.base.z, fl.base.w);
    let tn = wind_noise(
        fl.keys.zw, tx.i, tz.i, wind.time.zw, vec3<f32>(tx.f, tz.f, wind.time_f.y));
    let across = vec3<f32>(-d.z, 0.0, d.x);
    let turbulent = (across * tn.x + vec3<f32>(0.0, 1.0, 0.0) * (tn.y * 0.5)) * (wind.prof.y * gf * mean);
    let along = d * (mean * max(1.0 + gust, 0.0));
    return vec4<f32>(along + turbulent, gust);
}

@compute @workgroup_size(4, 4, 4)
fn cs_wind(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id >= wind.vol.xyz)) {
        return;
    }
    let local = (vec3<f32>(id) + vec3<f32>(0.5)) * wind.cell.xyz;
    var sf = 1.0;
    var gf = 1.0;
    if ((wind.vol.w & 1u) != 0u) {
        let w = wind.dims.x;
        let h = wind.dims.y;
        let cx = clamp(wind.reg.x + local.x * wind.reg.z, 0.0, f32(w - 1u));
        let cz = clamp(wind.reg.y + local.z * wind.reg.z, 0.0, f32(h - 1u));
        let x0 = min(u32(floor(cx)), w - 1u);
        let x1 = min(x0 + 1u, w - 1u);
        let z0 = min(u32(floor(cz)), h - 1u);
        let z1 = min(z0 + 1u, h - 1u);
        let tx = cx - f32(x0);
        let tz = cz - f32(z0);
        let a = factors[z0 * w + x0];
        let b = factors[z0 * w + x1];
        let c = factors[z1 * w + x0];
        let d = factors[z1 * w + x1];
        sf = wind_lerp(wind_lerp(a.x, b.x, tx), wind_lerp(c.x, d.x, tx), tz);
        gf = wind_lerp(wind_lerp(a.y, b.y, tx), wind_lerp(c.y, d.y, tx), tz);
    }
    var out = flow(0u, local.y, local.xz, sf, gf);
    let turn = wind.prof.z;
    if ((wind.vol.w & 2u) != 0u && turn > 0.0) {
        let next = flow(1u, local.y, local.xz, sf, gf);
        let w = turn * turn * (3.0 - 2.0 * turn);
        out = out + (next - out) * w;
    }
    textureStore(wind_out, vec3<i32>(id), out);
}
"#;

/// The wind pass's pipeline and buffers.
pub(crate) struct WindGpu {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    uniform: Buffer,
    heights: (Buffer, u64),
    factors: (Buffer, u64),
}

/// `value` split into an integer part and a fraction in `[0, 1)`.
fn split(value: f64) -> (i64, f32) {
    let v = if value.is_finite() { value } else { 0.0 };
    let i = v.floor();
    (i as i64, (v - i) as f32)
}

/// `value` as a pair of floats whose sum is it to about 48 bits.
fn pair(value: f64) -> (f32, f32) {
    let hi = value as f32;
    (hi, (value - f64::from(hi)) as f32)
}

impl WindGpu {
    /// Frees its buffers (REND-55).
    pub(crate) fn destroy(self, device: &Device) {
        for buffer in [self.uniform, self.heights.0, self.factors.0] {
            device.destroy_buffer(buffer);
        }
    }
}

impl WindGpu {
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let device = ctx.device;
        let comp = ShaderStages::COMPUTE;
        let entries = [
            BindingType::UniformBuffer,
            BindingType::STORAGE_READ,
            BindingType::STORAGE_READ,
            BindingType::StorageTexture {
                format: WindTexture::FORMAT,
                access: StorageAccess::WriteOnly,
                dimension: ViewDimension::D3,
            },
        ]
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, comp, *ty))
        .collect();
        let layout =
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(WIND_PASS, entries))?;
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: WIND_PASS.to_string(),
                shader: ctx.shaders.stage(WIND_WGSL, "cs_wind"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
        )?;
        let storage = |label: &str, size: u64| {
            device.create_buffer(&BufferDesc::new(
                label,
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
        };
        Ok(Self {
            pipeline,
            layout,
            uniform: device.create_buffer(&BufferDesc::new(
                "env.wind",
                UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            heights: (storage("env.wind_heights", 256)?, 256),
            factors: (storage("env.wind_factors", 256)?, 256),
        })
    }

    /// Writes `bytes` into `slot`, growing it when it is too small.
    fn fill(
        device: &Device,
        slot: &mut (Buffer, u64),
        label: &str,
        bytes: &[u8],
    ) -> Result<(), RenderError> {
        let need = (bytes.len() as u64).max(16).next_power_of_two();
        if need > slot.1 {
            device.destroy_buffer(slot.0);
            slot.0 = device.create_buffer(&BufferDesc::new(
                label,
                need,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            slot.1 = need;
        }
        if !bytes.is_empty() {
            device.write_buffer(slot.0, 0, bytes)?;
        }
        Ok(())
    }

    /// Evaluates `field` at game time `t` over the volume of `size` texels whose minimum
    /// corner is `corner`, `extent_m` across, into `texture`.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        device: &Device,
        field: &WindField,
        t: f64,
        corner: WorldPos,
        size: [u32; 3],
        extent_m: Vec3,
        texture: Texture,
    ) -> Result<(), RenderError> {
        let frame: WindFrame = field.frame(t);
        let p = field.profile();
        let cell = Vec3::new(
            extent_m.x / size[0] as f32,
            extent_m.y / size[1] as f32,
            extent_m.z / size[2] as f32,
        );
        let heights: Vec<u8> = p
            .height_profile
            .iter()
            .flat_map(|h| h.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        Self::fill(device, &mut self.heights, "env.wind_heights", &heights)?;
        let mut words: Vec<u32> = Vec::with_capacity((UNIFORM_BYTES / 4) as usize);
        let f = |v: f32| v.to_bits();
        let regions = frame.regions.as_ref().filter(|r| !r.factors.is_empty());
        let flags = u32::from(regions.is_some()) | (u32::from(frame.regions.is_some()) << 1);
        words.extend([size[0], size[1], size[2], flags]);
        words.extend([f(cell.x), f(cell.y), f(cell.z), f(frame.gust_boost)]);
        words.extend([
            f(p.gust_strength),
            f(p.turbulence_strength),
            f(frame.turn),
            0,
        ]);
        let (x0, z0) = (corner.0.x, corner.0.z);
        match regions {
            Some(r) => {
                words.extend([
                    f(((x0 - r.origin_x_m) / r.cell_m - 0.5) as f32),
                    f(((z0 - r.origin_z_m) / r.cell_m - 0.5) as f32),
                    f((1.0 / r.cell_m) as f32),
                    0,
                ]);
                words.extend([r.width, r.height, p.height_profile.len() as u32, 0]);
                let bytes: Vec<u8> = r
                    .factors
                    .iter()
                    .flat_map(|(a, b)| [a.to_le_bytes(), b.to_le_bytes()].concat())
                    .collect();
                Self::fill(device, &mut self.factors, "env.wind_factors", &bytes)?;
            }
            None => {
                words.extend([0, 0, 0, 0]);
                words.extend([1, 1, p.height_profile.len() as u32, 0]);
            }
        }
        let gt = frame.t_game_s / f64::from(p.gust_period_s);
        let (gti, gtf) = split(gt);
        let (tti, ttf) = split(gt * 2.0);
        words.extend([
            gti as u32,
            (gti >> 32) as u32,
            tti as u32,
            (tti >> 32) as u32,
        ]);
        words.extend([f(gtf), f(ttf), 0, 0]);
        let gs = f64::from(p.gust_scale_m);
        let ratio = pair(gs / f64::from(p.turbulence_scale_m));
        for flow in frame.flows {
            let d = flow.direction;
            words.extend([f(d.x), f(d.y), f(d.z), f(flow.speed_m_s)]);
            let travel = pair(flow.travel_s / gs);
            words.extend([f(travel.0), f(travel.1), f((1.0 / gs) as f32), 0]);
            let (bxi, bxf) = split(x0 / gs);
            let (bzi, bzf) = split(z0 / gs);
            words.extend([f(bxf), f(bzf), f(ratio.0), f(ratio.1)]);
            words.extend([bxi as i32 as u32, bzi as i32 as u32, 0, 0]);
            let gk = frame.gust_key ^ flow.salt;
            let tk = frame.turbulence_key ^ flow.salt;
            words.extend([gk as u32, (gk >> 32) as u32, tk as u32, (tk >> 32) as u32]);
        }
        debug_assert_eq!(words.len() as u64 * 4, UNIFORM_BYTES);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        device.write_buffer(self.uniform, 0, &bytes)?;
        let group = BindGroupDesc::sequential(
            WIND_PASS,
            self.layout,
            vec![
                BindingResource::buffer(self.uniform),
                BindingResource::buffer(self.heights.0),
                BindingResource::buffer(self.factors.0),
                BindingResource::Texture(texture),
            ],
        );
        let pipeline = self.pipeline;
        device.submit_with(WIND_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(WIND_PASS));
            encoder.set_pipeline(pipeline);
            encoder.bind_transient(0, &group);
            encoder.dispatch(
                size[0].div_ceil(4),
                size[1].div_ceil(4),
                size[2].div_ceil(4),
            );
            encoder.end_compute_pass();
        });
        Ok(())
    }
}
