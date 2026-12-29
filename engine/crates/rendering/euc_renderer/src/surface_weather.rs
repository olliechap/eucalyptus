//! Water, puddles and snow on a surface (ENV-09): pure functions of a G-buffer pixel and the
//! weather on it, in WGSL ([`SURFACE_WEATHER_WGSL`]) with a CPU twin, so whoever can reach the
//! renderer (materials, terrain, particles) can wet a surface the way the environment's
//! surface pass does without naming the environment. The WGSL declares no bindings.
//!
//! The formulas are ENV-09's: `sat` clamps to 0..1, `s(a, b, x)` is smoothstep, `up` the
//! pixel normal's y, `r` its roughness and `m` its metallic.
//!
//! - Porosity `p = sat((r - 0.5) / 0.4) (1 - m)` and the wet film `w = wetness (0.5 + 0.5
//!   sat(up))` darken the albedo by `mix(1, mix(1, 0.2, p), w)` and the roughness by the same
//!   with half of `w` (Lagarde 2013).
//! - A puddle covers `c = s(t, t + 0.2, puddle (0.5 + n)) s(0.90, 0.98, up)`, with `n` two
//!   octaves of value noise anchored to the world and `t` the puddle threshold. Under it the
//!   albedo is as at `w = 1`, the roughness 0.05, the metallic 0 and the normal straight up.
//! - Snow covers `k = s(0, 0.05, snow) s(0.5, 0.8, up)`: albedo 0.85, roughness 0.8, metallic 0.
//!   Call `env_snow` last, over the water.
//!
//! What the surface takes of it ([`SurfaceTakes`], ENV-35) scales the film, `c` and `k`, and may
//! give the porosity, which metal still loses. It comes from the instance's material
//! ([`crate::MaterialWeather`]), or, where a pixel has no instance, from the standard model's
//! parameter ([`refusal_param`]). A surface of another shading model takes
//! [`crate::ModelWeather`] through `env_model_weather`, which leaves the model its own values.
//!
//! The puddle is final: a caller never scales it by shelter, capacity or exposure, which the
//! weather's clipmap already did (`reviews/wthr09-ruling.md`).

use crate::shading_model::ModelWeather;

/// `env_wetness`, `env_snow` and `env_puddle_cover` over `EnvSurfacePixel`, `EnvSurfaceTakes`
/// and `EnvSurfaceWeather`. The world position is split into the whole metre `cell` (from an
/// integer anchor near the camera) and the fraction `frac` within it, so the puddles' noise
/// loses no bits far from the origin. No bindings, and every name starts with `env_` or `Env`.
pub const SURFACE_WEATHER_WGSL: &str = r#"
struct EnvSurfacePixel {
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
};

// Each 0 to 1: soaked, the share of a full puddle (final), the share of the deepest snow.
struct EnvSurfaceWeather {
    wetness: f32,
    puddle: f32,
    snow: f32,
};

// What the surface takes: its porosity (below 0, a guess from its roughness), and the shares, 0
// to 1, of the water, of the puddles in that water, and of the snow.
struct EnvSurfaceTakes {
    porosity: f32,
    water: f32,
    puddles: f32,
    snow: f32,
};

fn env_takes_all() -> EnvSurfaceTakes {
    return EnvSurfaceTakes(-1.0, 1.0, 1.0, 1.0);
}

// From the standard model's parameter, where a pixel has no instance (`refusal_param`).
fn env_takes_param(param: u32) -> EnvSurfaceTakes {
    return EnvSurfaceTakes(
        -1.0,
        f32(7u - (param & 7u)) / 7.0,
        select(1.0, 0.0, (param & 64u) != 0u),
        f32(7u - ((param >> 3u) & 7u)) / 7.0,
    );
}

// From a material's flag word (`MaterialWeather`). `moves` is true for what is skinned: it takes
// puddles and snow only when the material says so.
fn env_takes_material(flags: u32, moves: bool) -> EnvSurfaceTakes {
    let porosity = (flags >> 16u) & 15u;
    let puddles = select((flags & 0x200000u) == 0u, (flags & 0x800000u) != 0u, moves);
    let snow = select((flags & 0x400000u) == 0u, (flags & 0x1000000u) != 0u, moves);
    return EnvSurfaceTakes(
        select(f32(porosity) - 1.0, -14.0, porosity == 0u) / 14.0,
        select(1.0, 0.0, (flags & 0x100000u) != 0u),
        select(0.0, 1.0, puddles),
        select(0.0, 1.0, snow),
    );
}

// Clamped to 0..1, and 0 for NaN.
fn env_unit(v: f32) -> f32 {
    return select(0.0, min(v, 1.0), v > 0.0);
}

fn env_lerp(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

fn env_step(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// The unit normal: itself when it already is one, straight up when it has no direction.
fn env_unit_normal(n: vec3<f32>) -> vec3<f32> {
    let l = dot(n, n);
    if (!(l > 1e-12 && l < 1e12)) {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    if (abs(l - 1.0) < 1e-3) {
        return n;
    }
    return n / sqrt(l);
}

fn env_clean_pixel(p: EnvSurfacePixel) -> EnvSurfacePixel {
    var o: EnvSurfacePixel;
    o.albedo = vec3<f32>(env_unit(p.albedo.x), env_unit(p.albedo.y), env_unit(p.albedo.z));
    o.normal = env_unit_normal(p.normal);
    o.roughness = env_unit(p.roughness);
    o.metallic = env_unit(p.metallic);
    return o;
}

fn env_lattice(at: vec2<i32>, seed: u32) -> f32 {
    var h = (bitcast<u32>(at.x) * 0x8da6b343u) ^ (bitcast<u32>(at.y) * 0xd8163841u) ^ seed;
    h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
    h = (h ^ (h >> 12u)) * 0x297a2d39u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 16777216.0;
}

fn env_value_noise(at: vec2<i32>, f: vec2<f32>, seed: u32) -> f32 {
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = env_lattice(at, seed);
    let b = env_lattice(at + vec2<i32>(1, 0), seed);
    let c = env_lattice(at + vec2<i32>(0, 1), seed);
    let d = env_lattice(at + vec2<i32>(1, 1), seed);
    return env_lerp(env_lerp(a, b, u.x), env_lerp(c, d, u.x), u.y);
}

// Two octaves, periods 2 m and 0.5 m, in 0..1.
fn env_puddle_noise(cell: vec2<i32>, frac: vec2<f32>) -> f32 {
    let coarse = (vec2<f32>(cell & vec2<i32>(1)) + frac) * 0.5;
    let half_m = floor(frac * 2.0);
    let fine = frac * 2.0 - half_m;
    let a = env_value_noise(cell >> vec2<u32>(1u), coarse, 0x9e3779b9u);
    let b = env_value_noise(cell * 2 + vec2<i32>(half_m), fine, 0x7f4a7c15u);
    return (2.0 * a + b) / 3.0;
}

// How much of the pixel a puddle covers, 0 to 1; 0 at `puddle` 0 whatever the threshold.
fn env_puddle_cover(puddle: f32, up: f32, threshold: f32, cell: vec2<i32>, frac: vec2<f32>) -> f32 {
    let level = env_unit(puddle);
    if (level <= 0.0 || up <= 0.9) {
        return 0.0;
    }
    let t = env_unit(threshold);
    let n = env_puddle_noise(cell, frac);
    return env_step(t, t + 0.2, level * (0.5 + n)) * env_step(0.9, 0.98, up);
}

fn env_wet_film(wetness: f32, up: f32) -> f32 {
    return env_unit(wetness) * (0.5 + 0.5 * env_unit(up));
}

fn env_snow_cover(snow: f32, up: f32) -> f32 {
    return env_step(0.0, 0.05, env_unit(snow)) * env_step(0.5, 0.8, up);
}

// The pixel under its water: the wet film, then the puddle.
fn env_wetness(pixel: EnvSurfacePixel, takes: EnvSurfaceTakes, w: EnvSurfaceWeather, threshold: f32, cell: vec2<i32>, frac: vec2<f32>) -> EnvSurfacePixel {
    var p = env_clean_pixel(pixel);
    let up = p.normal.y;
    let guess = env_unit((p.roughness - 0.5) / 0.4);
    let porosity = select(env_unit(takes.porosity), guess, takes.porosity < 0.0) * (1.0 - p.metallic);
    let soaked = env_lerp(1.0, 0.2, porosity);
    let water = env_unit(takes.water);
    let film = env_wet_film(w.wetness, up) * water;
    let c = env_puddle_cover(w.puddle, up, threshold, cell, frac) * water * env_unit(takes.puddles);
    p.albedo = p.albedo * env_lerp(env_lerp(1.0, soaked, film), soaked, c);
    p.roughness = env_lerp(p.roughness * env_lerp(1.0, soaked, 0.5 * film), 0.05, c);
    p.metallic = env_lerp(p.metallic, 0.0, c);
    if (c > 0.0) {
        p.normal = normalize(p.normal + (vec3<f32>(0.0, 1.0, 0.0) - p.normal) * c);
    }
    return p;
}

// The pixel under its snow. Apply it last.
fn env_snow(pixel: EnvSurfacePixel, takes: EnvSurfaceTakes, w: EnvSurfaceWeather) -> EnvSurfacePixel {
    var p = env_clean_pixel(pixel);
    let k = env_snow_cover(w.snow, p.normal.y) * env_unit(takes.snow);
    p.albedo = p.albedo + (vec3<f32>(0.85) - p.albedo) * k;
    p.roughness = env_lerp(p.roughness, 0.8, k);
    p.metallic = env_lerp(p.metallic, 0.0, k);
    return p;
}

// A pixel of a shading model other than the standard one, under both: only its albedo and its
// roughness change. `model` is its `ModelWeather`: how much darker and how much smoother it is
// soaked, 0 to 1, and 1 where snow lies on it. It has no puddles.
fn env_model_weather(pixel: EnvSurfacePixel, model: vec3<f32>, takes: EnvSurfaceTakes, w: EnvSurfaceWeather) -> EnvSurfacePixel {
    var p = env_clean_pixel(pixel);
    let film = env_wet_film(w.wetness, p.normal.y) * env_unit(takes.water);
    let k = env_snow_cover(w.snow, p.normal.y) * env_unit(takes.snow) * model.z;
    p.albedo = p.albedo * (1.0 - model.x * film);
    p.albedo = p.albedo + (vec3<f32>(0.85) - p.albedo) * k;
    p.roughness = env_lerp(p.roughness * (1.0 - model.y * film), 0.8, k);
    return p;
}
"#;

/// What the weather changes of a G-buffer pixel: linear albedo, the world normal, roughness and
/// metallic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePixel {
    pub albedo: [f32; 3],
    pub normal: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
}

/// The weather on a pixel, each 0 to 1: dry to soaked, the share of a full puddle (already
/// scaled by the ground's capacity), and the share of the deepest snow the model lets lie.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceWeather {
    pub wetness: f32,
    pub puddle: f32,
    pub snow: f32,
}

/// What a surface takes of the weather (ENV-35): `EnvSurfaceTakes`. The default takes it all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceTakes {
    /// How much water the surface soaks up, 0 to 1. `None` is a guess from its roughness.
    pub porosity: Option<f32>,
    /// The share of the water, puddles included.
    pub water: f32,
    /// The share of that water's puddles.
    pub puddles: f32,
    pub snow: f32,
}

impl Default for SurfaceTakes {
    fn default() -> Self {
        Self {
            porosity: None,
            water: 1.0,
            puddles: 1.0,
            snow: 1.0,
        }
    }
}

impl SurfaceTakes {
    /// What a surface with no instance takes, from the standard model's parameter: the twin of
    /// `env_takes_param`.
    pub fn from_param(param: u32) -> Self {
        let share = |refused: u32| (7 - (refused & 7)) as f32 / 7.0;
        Self {
            porosity: None,
            water: share(param),
            puddles: if param & PARAM_NO_PUDDLES == 0 {
                1.0
            } else {
                0.0
            },
            snow: share(param >> 3),
        }
    }
}

/// The bit of the standard model's parameter that refuses puddles alone: foliage and impostors,
/// whose normals face up whatever the leaves do.
pub const PARAM_NO_PUDDLES: u32 = 64;

/// The standard model's parameter for a surface with no instance, such as terrain, that refuses
/// these shares (0 to 1) of the water and of the snow: each in sevenths, rounded, in bits 0 to 2
/// and 3 to 5. 0, which every other encoder writes, refuses nothing.
pub fn refusal_param(water: f32, snow: f32) -> u32 {
    let sevenths = |v: f32| (unit(v) * 7.0).round() as u32;
    sevenths(water) | sevenths(snow) << 3
}

/// Clamped to 0..1, and 0 for NaN.
fn unit(v: f32) -> f32 {
    if v > 0.0 {
        v.min(1.0)
    } else {
        0.0
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn unit_normal(n: [f32; 3]) -> [f32; 3] {
    let l = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
    if !(l > 1e-12 && l < 1e12) {
        return [0.0, 1.0, 0.0];
    }
    if (l - 1.0).abs() < 1e-3 {
        return n;
    }
    let l = l.sqrt();
    n.map(|v| v / l)
}

fn clean(p: SurfacePixel) -> SurfacePixel {
    SurfacePixel {
        albedo: p.albedo.map(unit),
        normal: unit_normal(p.normal),
        roughness: unit(p.roughness),
        metallic: unit(p.metallic),
    }
}

fn lattice([x, z]: [i32; 2], seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (z as u32).wrapping_mul(0xd816_3841) ^ seed;
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / 16_777_216.0
}

fn value_noise([x, z]: [i32; 2], f: [f32; 2], seed: u32) -> f32 {
    let u = f.map(|f| f * f * (3.0 - 2.0 * f));
    let (x1, z1) = (x.wrapping_add(1), z.wrapping_add(1));
    let (a, b) = (lattice([x, z], seed), lattice([x1, z], seed));
    let (c, d) = (lattice([x, z1], seed), lattice([x1, z1], seed));
    lerp(lerp(a, b, u[0]), lerp(c, d, u[0]), u[1])
}

/// The puddles' noise at a world position in metres: `env_puddle_noise`, in 0..1.
fn puddle_noise(xz: [f64; 2]) -> f32 {
    let whole = xz.map(f64::floor);
    // Whole metres as the shader's wrapping `i32`; not finite is 0.
    let cell = whole.map(|v| v as i64 as i32);
    let frac = [(xz[0] - whole[0]) as f32, (xz[1] - whole[1]) as f32].map(unit);
    let coarse = [
        ((cell[0] & 1) as f32 + frac[0]) * 0.5,
        ((cell[1] & 1) as f32 + frac[1]) * 0.5,
    ];
    let half_m = frac.map(|f| (f * 2.0).floor());
    let fine = [frac[0] * 2.0 - half_m[0], frac[1] * 2.0 - half_m[1]];
    let at = [
        cell[0].wrapping_mul(2).wrapping_add(half_m[0] as i32),
        cell[1].wrapping_mul(2).wrapping_add(half_m[1] as i32),
    ];
    let a = value_noise(cell.map(|c| c >> 1), coarse, 0x9e37_79b9);
    let b = value_noise(at, fine, 0x7f4a_7c15);
    (2.0 * a + b) / 3.0
}

/// How much of a pixel a puddle covers (`env_puddle_cover`): `puddle` is final, `up` the
/// normal's y and `xz` the world position in metres.
fn puddle_cover(puddle: f32, up: f32, threshold: f32, xz: [f64; 2]) -> f32 {
    let level = unit(puddle);
    if level <= 0.0 || up <= 0.9 {
        return 0.0;
    }
    let t = unit(threshold);
    step(t, t + 0.2, level * (0.5 + puddle_noise(xz))) * step(0.9, 0.98, up)
}

fn wet_film(wetness: f32, up: f32) -> f32 {
    unit(wetness) * (0.5 + 0.5 * unit(up))
}

fn snow_cover(snow: f32, up: f32) -> f32 {
    step(0.0, 0.05, unit(snow)) * step(0.5, 0.8, up)
}

/// The pixel under its water, the wet film and then the puddle: the twin of `env_wetness`.
/// `xz` is the world position in metres. A dry `w` gives the pixel back bit for bit; whatever
/// the input, every output is in range and the normal has unit length.
pub fn env_wetness(
    p: SurfacePixel,
    takes: SurfaceTakes,
    w: SurfaceWeather,
    puddle_threshold: f32,
    xz: [f64; 2],
) -> SurfacePixel {
    let mut p = clean(p);
    let up = p.normal[1];
    let guess = unit((p.roughness - 0.5) / 0.4);
    let porosity = takes.porosity.map_or(guess, unit) * (1.0 - p.metallic);
    let soaked = lerp(1.0, 0.2, porosity);
    let water = unit(takes.water);
    let film = wet_film(w.wetness, up) * water;
    let c = puddle_cover(w.puddle, up, puddle_threshold, xz) * water * unit(takes.puddles);
    let darken = lerp(lerp(1.0, soaked, film), soaked, c);
    p.albedo = p.albedo.map(|a| a * darken);
    p.roughness = lerp(p.roughness * lerp(1.0, soaked, 0.5 * film), 0.05, c);
    p.metallic = lerp(p.metallic, 0.0, c);
    if c > 0.0 {
        let n = [
            p.normal[0] - p.normal[0] * c,
            up + (1.0 - up) * c,
            p.normal[2] - p.normal[2] * c,
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        p.normal = n.map(|v| v / l);
    }
    p
}

/// The pixel under its snow: the twin of `env_snow`. Apply it last, over the water.
pub fn env_snow(p: SurfacePixel, takes: SurfaceTakes, w: SurfaceWeather) -> SurfacePixel {
    let mut p = clean(p);
    let k = snow_cover(w.snow, p.normal[1]) * unit(takes.snow);
    p.albedo = p.albedo.map(|a| lerp(a, 0.85, k));
    p.roughness = lerp(p.roughness, 0.8, k);
    p.metallic = lerp(p.metallic, 0.0, k);
    p
}

/// A pixel of a shading model other than the standard one under its water and its snow: the twin
/// of `env_model_weather`. Its normal and its metallic slot stay as they are.
pub fn env_model_weather(
    p: SurfacePixel,
    model: ModelWeather,
    takes: SurfaceTakes,
    w: SurfaceWeather,
) -> SurfacePixel {
    let mut p = clean(p);
    let [darkens, smooths, snows] = model.shares();
    let film = wet_film(w.wetness, p.normal[1]) * unit(takes.water);
    let k = snow_cover(w.snow, p.normal[1]) * unit(takes.snow) * snows;
    p.albedo = p.albedo.map(|a| lerp(a * (1.0 - darkens * film), 0.85, k));
    p.roughness = lerp(p.roughness * (1.0 - smooths * film), 0.8, k);
    p
}

#[cfg(test)]
mod tests {
    use euc_rhi::{
        BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
        BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
        ShaderLibrary, ShaderStages,
    };

    use super::*;
    use crate::scene::MaterialWeather;

    const ALL: SurfaceTakes = SurfaceTakes {
        porosity: None,
        water: 1.0,
        puddles: 1.0,
        snow: 1.0,
    };

    const LEAF: ModelWeather = ModelWeather {
        darkens: 10,
        smooths: 40,
        snow: true,
    };

    /// A small seeded stream (splitmix64).
    struct Rng(u64);

    impl Rng {
        fn bits(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn unit(&mut self) -> f32 {
            (self.bits() >> 40) as f32 / 16_777_216.0
        }

        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.unit()
        }

        /// A unit normal; half of them within about 30 degrees of straight up.
        fn normal(&mut self) -> [f32; 3] {
            let up = if self.unit() < 0.5 {
                self.range(0.86, 1.0)
            } else {
                self.range(-1.0, 1.0)
            };
            normal_up(up, self.range(0.0, std::f32::consts::TAU))
        }

        fn pixel(&mut self) -> SurfacePixel {
            SurfacePixel {
                albedo: [self.unit(), self.unit(), self.unit()],
                normal: self.normal(),
                roughness: self.unit(),
                metallic: if self.unit() < 0.7 { 0.0 } else { self.unit() },
            }
        }

        fn weather(&mut self) -> SurfaceWeather {
            SurfaceWeather {
                wetness: self.unit(),
                puddle: self.unit(),
                snow: if self.unit() < 0.5 {
                    0.0
                } else {
                    self.range(0.0, 0.1)
                },
            }
        }

        /// A world position up to 90 km out, on both sides of the origin.
        fn xz(&mut self) -> [f64; 2] {
            let mut axis = || (f64::from(self.unit()) - 0.5) * 180_000.0;
            [axis(), axis()]
        }
    }

    fn normal_up(up: f32, turn: f32) -> [f32; 3] {
        let side = (1.0 - up * up).max(0.0).sqrt();
        [side * turn.cos(), up, side * turn.sin()]
    }

    fn rough(up: f32) -> SurfacePixel {
        SurfacePixel {
            albedo: [0.6, 0.5, 0.4],
            normal: normal_up(up, 0.7),
            roughness: 0.9,
            metallic: 0.0,
        }
    }

    fn wet(wetness: f32, puddle: f32, snow: f32) -> SurfaceWeather {
        SurfaceWeather {
            wetness,
            puddle,
            snow,
        }
    }

    fn bits(p: SurfacePixel) -> [u32; 8] {
        let ([r, g, b], [x, y, z]) = (p.albedo, p.normal);
        [r, g, b, x, y, z, p.roughness, p.metallic].map(f32::to_bits)
    }

    const PROBE: &str = r#"
struct ProbeIn {
    albedo_rough: vec4<f32>,
    normal_metal: vec4<f32>,
    // wetness, puddle, snow, puddle threshold
    weather: vec4<f32>,
    cell: vec4<i32>,
    frac: vec4<f32>,
};
struct ProbeOut { albedo_rough: vec4<f32>, normal_metal: vec4<f32> };
@group(0) @binding(0) var<storage, read> probe_in: array<ProbeIn>;
@group(0) @binding(1) var<storage, read_write> probe_out: array<ProbeOut>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&probe_in)) {
        return;
    }
    let i = probe_in[id.x];
    var p: EnvSurfacePixel;
    p.albedo = i.albedo_rough.xyz;
    p.roughness = i.albedo_rough.w;
    p.normal = i.normal_metal.xyz;
    p.metallic = i.normal_metal.w;
    let w = EnvSurfaceWeather(i.weather.x, i.weather.y, i.weather.z);
    // cell.z says whose word cell.w is: nobody's, a parameter's, a material's, one that moves, or
    // a parameter under another model.
    let word = bitcast<u32>(i.cell.w);
    var takes = env_takes_all();
    if (i.cell.z == 1 || i.cell.z == 4) {
        takes = env_takes_param(word);
    } else if (i.cell.z >= 2) {
        takes = env_takes_material(word, i.cell.z == 3);
    }
    var o = env_snow(env_wetness(p, takes, w, i.weather.w, i.cell.xy, i.frac.xy), takes, w);
    if (i.cell.z == 4) {
        o = env_model_weather(p, vec3<f32>(0.1, 0.4, 1.0), takes, w);
    }
    probe_out[id.x].albedo_rough = vec4<f32>(o.albedo, o.roughness);
    probe_out[id.x].normal_metal = vec4<f32>(o.normal, o.metallic);
}
"#;

    #[test]
    fn the_wgsl_matches_the_twin() {
        const N: usize = 10_000;
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut rng = Rng(0x0045_4e56_3039);
        let mut want = Vec::with_capacity(N);
        let mut bytes = Vec::with_capacity(N * 80);
        let mut covered = 0;
        for _ in 0..N {
            let (p, w, t, xz) = (rng.pixel(), rng.weather(), rng.unit(), rng.xz());
            covered += usize::from(puddle_cover(w.puddle, p.normal[1], t, xz) > 0.0);
            let (kind, bits) = (rng.bits() % 5, rng.bits() as u32);
            let (word, takes) = match kind {
                0 => (0, ALL),
                1 | 4 => (bits & 127, SurfaceTakes::from_param(bits & 127)),
                // The material's other flags are ignored.
                _ => {
                    let weather = MaterialWeather::from_bits(bits);
                    (
                        weather.bits() | bits & 0xfe00_ffff,
                        weather.takes(kind == 3),
                    )
                }
            };
            want.push(if kind == 4 {
                env_model_weather(p, LEAF, takes, w)
            } else {
                env_snow(env_wetness(p, takes, w, t, xz), takes, w)
            });
            let [r, g, b] = p.albedo;
            let [x, y, z] = p.normal;
            for v in [r, g, b, p.roughness, x, y, z, p.metallic] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in [w.wetness, w.puddle, w.snow, t] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            // The position as the shader is handed it: whole metres, and the rest.
            for v in [
                xz[0].floor() as i32,
                xz[1].floor() as i32,
                kind as i32,
                word as i32,
            ] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in [xz[0] - xz[0].floor(), xz[1] - xz[1].floor(), 0.0, 0.0] {
                bytes.extend_from_slice(&(v as f32).to_le_bytes());
            }
        }
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.surface_weather",
                vec![
                    BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::STORAGE_READ),
                    BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
                ],
            ))
            .unwrap();
        let library = ShaderLibrary::new();
        let source = format!("{SURFACE_WEATHER_WGSL}{PROBE}");
        let pipeline = device.pipeline_cache().get_or_create_blocking(
            &PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.surface_weather".into(),
                shader: library.stage(&source, "main"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
            &library,
        );
        let buffer = |label: &str, size: usize, usage| {
            device
                .create_buffer(&BufferDesc::new(label, size as u64, usage))
                .unwrap()
        };
        let input = buffer(
            "test.surface_weather.in",
            bytes.len(),
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        );
        device.write_buffer(input, 0, &bytes).unwrap();
        let output = buffer(
            "test.surface_weather.out",
            N * 32,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        );
        let group = device
            .create_bind_group(&BindGroupDesc::sequential(
                "test.surface_weather",
                layout,
                vec![
                    BindingResource::buffer(input),
                    BindingResource::buffer(output),
                ],
            ))
            .unwrap();
        device.submit_with("test.surface_weather", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("test.surface_weather"));
            encoder.set_pipeline(pipeline);
            encoder.set_bind_group(0, group);
            encoder.dispatch((N as u32).div_ceil(64), 1, 1);
            encoder.end_compute_pass();
        });
        let read = device.read_buffer(output, 0, N as u64 * 32).unwrap();
        let got: Vec<f32> = read
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let mut worst = 0.0f32;
        for (i, (got, want)) in got.as_chunks::<8>().0.iter().zip(&want).enumerate() {
            let ([r, g, b], [x, y, z]) = (want.albedo, want.normal);
            let want = [r, g, b, want.roughness, x, y, z, want.metallic];
            for (g, w) in got.iter().zip(want) {
                let off = (g - w).abs();
                assert!(off <= 1e-4, "input {i}: {got:?} against {want:?}");
                worst = worst.max(off);
            }
        }
        println!("{N} inputs, {covered} with a puddle, worst difference {worst:e}");
        assert!(covered > N / 10, "only {covered} inputs hold a puddle");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    #[test]
    fn dry_is_the_identity() {
        let mut rng = Rng(1);
        for _ in 0..10_000 {
            let (p, t, xz) = (rng.pixel(), rng.unit(), rng.xz());
            let dry = SurfaceWeather::default();
            assert_eq!(bits(env_wetness(p, ALL, dry, t, xz)), bits(p));
            assert_eq!(bits(env_snow(p, ALL, dry)), bits(p));
        }
    }

    #[test]
    fn a_soaked_rough_dielectric_keeps_a_fifth_of_its_albedo() {
        let p = rough(1.0);
        let o = env_wetness(p, ALL, wet(1.0, 0.0, 0.0), 0.4, [3.0, 4.0]);
        for (o, p) in o.albedo.iter().zip(p.albedo) {
            assert!((o / p - 0.2).abs() <= 1e-6, "{} of the albedo", o / p);
        }
        // Half the film reaches the roughness.
        assert!((o.roughness - 0.9 * 0.6).abs() <= 1e-6, "{}", o.roughness);
        // A wall takes half the film a floor does.
        let wall = env_wetness(rough(0.0), ALL, wet(1.0, 0.0, 0.0), 0.4, [3.0, 4.0]);
        assert!((wall.albedo[0] / 0.6 - 0.6).abs() <= 1e-6);
    }

    #[test]
    fn material_weather_packs() {
        let choices = [None, Some(false), Some(true)];
        for step in 0..15 {
            for wets in [false, true] {
                for (puddles, snow) in choices
                    .into_iter()
                    .flat_map(|p| choices.into_iter().map(move |s| (p, s)))
                {
                    for porosity in [None, Some(step as f32 / 14.0)] {
                        let m = MaterialWeather {
                            porosity,
                            wets,
                            puddles,
                            snow,
                        };
                        assert_eq!(m.bits() & !0x01ff_0000, 0, "{m:?}: only its own bits");
                        assert_eq!(MaterialWeather::from_bits(m.bits() | 0xfff), m);
                    }
                }
            }
        }
        assert_eq!(MaterialWeather::default().bits(), 0);
        for i in 0..=1_000 {
            let porosity = i as f32 / 1_000.0;
            let m = MaterialWeather {
                porosity: Some(porosity),
                ..MaterialWeather::default()
            };
            let back = MaterialWeather::from_bits(m.bits()).porosity.unwrap();
            assert!(
                (back - porosity).abs() <= 1.0 / 28.0 + 1e-6,
                "{porosity}: {back}"
            );
        }
        // Odd numbers: clamped, and a NaN is none given.
        let of = |p| MaterialWeather {
            porosity: Some(p),
            ..MaterialWeather::default()
        };
        assert_eq!(of(f32::NAN).bits(), 0);
        assert_eq!(of(-3.0).takes(false).porosity, Some(0.0));
        assert_eq!(of(f32::INFINITY).takes(false).porosity, Some(1.0));
    }

    #[test]
    fn what_moves_takes_neither_puddles_nor_snow_unless_told() {
        let takes = |puddles, snow, moves| {
            let m = MaterialWeather {
                puddles,
                snow,
                ..MaterialWeather::default()
            };
            let t = m.takes(moves);
            (t.water, t.puddles, t.snow)
        };
        assert_eq!(takes(None, None, false), (1.0, 1.0, 1.0));
        assert_eq!(takes(None, None, true), (1.0, 0.0, 0.0));
        assert_eq!(takes(Some(true), None, true), (1.0, 1.0, 0.0));
        assert_eq!(takes(Some(false), Some(true), true), (1.0, 0.0, 1.0));
        assert_eq!(takes(Some(false), Some(false), false), (1.0, 0.0, 0.0));
    }

    #[test]
    fn a_refused_share_comes_back_within_half_a_seventh() {
        assert_eq!(refusal_param(0.0, 0.0), 0);
        assert_eq!(SurfaceTakes::from_param(0), ALL);
        for i in 0..=100 {
            let share = i as f32 / 100.0;
            let t = SurfaceTakes::from_param(refusal_param(share, 1.0 - share));
            assert!((1.0 - t.water - share).abs() <= 1.0 / 14.0 + 1e-6);
            assert!((t.snow - share).abs() <= 1.0 / 14.0 + 1e-6);
            assert_eq!(t.puddles, 1.0);
        }
        assert!(refusal_param(f32::NAN, 9.0) < PARAM_NO_PUDDLES);
        assert_eq!(SurfaceTakes::from_param(PARAM_NO_PUDDLES).puddles, 0.0);
    }

    #[test]
    fn a_surface_keeps_what_it_refuses() {
        let full = wet(1.0, 1.0, 1.0);
        let none = SurfaceTakes {
            porosity: Some(1.0),
            water: 0.0,
            puddles: 1.0,
            snow: 0.0,
        };
        let p = rough(1.0);
        assert_eq!(bits(env_wetness(p, none, full, 0.0, [3.0, 4.0])), bits(p));
        assert_eq!(bits(env_snow(p, none, full)), bits(p));
        assert_eq!(bits(env_model_weather(p, LEAF, none, full)), bits(p));
        assert_eq!(
            bits(env_model_weather(p, ModelWeather::DRY, ALL, full)),
            bits(p)
        );
        // Given, the porosity is used and not the roughness; metal still soaks up nothing.
        let given = |porosity, metallic| {
            let takes = SurfaceTakes {
                porosity: Some(porosity),
                ..ALL
            };
            let p = SurfacePixel { metallic, ..p };
            env_wetness(p, takes, wet(1.0, 0.0, 0.0), 0.4, [3.0, 4.0]).albedo[0] / p.albedo[0]
        };
        assert!((given(0.0, 0.0) - 1.0).abs() <= 1e-6);
        assert!((given(0.5, 0.0) - 0.6).abs() <= 1e-6);
        assert!((given(1.0, 0.0) - 0.2).abs() <= 1e-6);
        assert!((given(1.0, 1.0) - 1.0).abs() <= 1e-6);
        // A leaf: 10% darker and 40% smoother, its metallic slot its own.
        let p = SurfacePixel { metallic: 0.7, ..p };
        let o = env_model_weather(p, LEAF, ALL, wet(1.0, 1.0, 0.0));
        assert!((o.albedo[0] / p.albedo[0] - 0.9).abs() <= 1e-6);
        assert!((o.roughness / p.roughness - 0.6).abs() <= 1e-6);
        assert_eq!((o.metallic, o.normal), (p.metallic, p.normal));
        let o = env_model_weather(p, LEAF, ALL, full);
        assert!((o.albedo[0] - 0.85).abs() <= 1e-6 && (o.roughness - 0.8).abs() <= 1e-6);
    }

    #[test]
    fn metal_does_not_darken() {
        let p = SurfacePixel {
            metallic: 1.0,
            ..rough(1.0)
        };
        let o = env_wetness(p, ALL, wet(1.0, 0.0, 0.0), 0.4, [3.0, 4.0]);
        assert_eq!(bits(o), bits(p));
    }

    #[test]
    fn a_puddle_is_flat_and_smooth() {
        // Threshold 0.2 and a full puddle: level x (0.5 + n) is at least 0.5, past the 0.4 at
        // which the cover is whole.
        for i in 0..500 {
            let xz = [f64::from(i) * 0.37 - 80.0, f64::from(i) * -1.21];
            let p = SurfacePixel {
                metallic: 0.3,
                ..rough(0.985)
            };
            let o = env_wetness(p, ALL, wet(1.0, 1.0, 0.0), 0.2, xz);
            assert!((o.normal[1] - 1.0).abs() <= 1e-6, "{:?}", o.normal);
            assert!(o.normal[0].abs() <= 1e-6 && o.normal[2].abs() <= 1e-6);
            assert!((o.roughness - 0.05).abs() <= 1e-6, "{}", o.roughness);
            assert!(o.metallic.abs() <= 1e-6, "{}", o.metallic);
        }
        // The puddle darkens as soaked ground does even where the film is dry.
        let o = env_wetness(rough(1.0), ALL, wet(0.0, 1.0, 0.0), 0.2, [0.0, 0.0]);
        assert!((o.albedo[0] / 0.6 - 0.2).abs() <= 1e-6);
        // Puddles lie in patches: at the default threshold a half-full level covers some of
        // the ground and leaves some.
        let covers: Vec<f32> = (0..2_000)
            .map(|i| {
                puddle_cover(
                    0.5,
                    1.0,
                    0.4,
                    [f64::from(i % 50) * 0.3, f64::from(i / 50) * 0.3],
                )
            })
            .collect();
        assert!(covers.iter().any(|c| *c > 0.5) && covers.contains(&0.0));
    }

    #[test]
    fn no_puddle_on_a_slope() {
        for i in 0..=1_000 {
            let up = 0.9 - 1.9 * i as f32 / 1_000.0;
            let xz = [f64::from(i) * 0.61, f64::from(i) * 0.17];
            assert_eq!(puddle_cover(1.0, up, 0.0, xz), 0.0, "up {up}");
            let (with, without) = (
                env_wetness(rough(up), ALL, wet(1.0, 1.0, 0.0), 0.0, xz),
                env_wetness(rough(up), ALL, wet(1.0, 0.0, 0.0), 0.0, xz),
            );
            assert_eq!(bits(with), bits(without), "up {up}");
        }
        assert!(puddle_cover(1.0, 0.95, 0.0, [0.0, 0.0]) > 0.0);
    }

    #[test]
    fn snow_lies_on_what_faces_up() {
        for up in [-1.0, 0.0, 0.3, 0.5] {
            let p = rough(up);
            assert_eq!(
                bits(env_snow(p, ALL, wet(0.0, 0.0, 1.0))),
                bits(p),
                "up {up}"
            );
        }
        for up in [0.8, 0.9, 1.0] {
            let p = SurfacePixel {
                metallic: 1.0,
                ..rough(up)
            };
            // 5 cm of a metre covers the ground whole.
            for snow in [0.05, 1.0] {
                let o = env_snow(p, ALL, wet(0.0, 0.0, snow));
                for a in o.albedo {
                    assert!((a - 0.85).abs() <= 1e-6, "up {up}: albedo {a}");
                }
                assert!((o.roughness - 0.8).abs() <= 1e-6);
                assert!(o.metallic.abs() <= 1e-6);
                assert_eq!(o.normal, p.normal);
            }
        }
        let part = env_snow(rough(1.0), ALL, wet(0.0, 0.0, 0.02)).albedo[0];
        assert!(part > 0.6 && part < 0.85, "a dusting: {part}");
    }

    #[test]
    fn outputs_stay_in_range_for_any_input() {
        let odd = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            2.0,
            1e-30,
            1e30,
            -1e30,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        let mut rng = Rng(9);
        for _ in 0..50_000 {
            let mut pick = || {
                let r = rng.bits();
                if r & 3 == 0 {
                    odd[(r >> 8) as usize % odd.len()]
                } else {
                    rng.range(-2.0, 2.0)
                }
            };
            let p = SurfacePixel {
                albedo: [pick(), pick(), pick()],
                normal: [pick(), pick(), pick()],
                roughness: pick(),
                metallic: pick(),
            };
            let w = wet(pick(), pick(), pick());
            let t = pick();
            let xz = [f64::from(pick()) * 1e6, f64::from(pick())];
            let takes = SurfaceTakes {
                porosity: Some(pick()),
                water: pick(),
                puddles: pick(),
                snow: pick(),
            };
            let o = env_snow(env_wetness(p, takes, w, t, xz), takes, w);
            for v in o.albedo.into_iter().chain([o.roughness, o.metallic]) {
                assert!((0.0..=1.0).contains(&v), "{p:?} {w:?} {t}: {o:?}");
            }
            let l = o.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((l - 1.0).abs() < 1e-3, "{p:?} {w:?} {t}: {o:?}");
        }
    }
}
