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
//! - Rain that falls now ([`RainFall`], ENV-47) rings in the puddles and runs down the walls:
//!   `env_rained`, called over the water. It moves nothing where no rain falls.
//! - Snow covers `k = s(0.04 n, 0.04 n + 0.01, snow) s(0.5, 0.8, up)`, `snow` in metres and `n`
//!   the puddles' noise, so under 5 cm it lies in patches: albedo 0.85, roughness 0.8, metallic
//!   0. From 2 to 25 cm the normal leans to straight up, as snow buries what it lies on. Call
//!   `env_snow` last, over the water.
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

/// `env_wetness`, `env_rained`, `env_snow` and `env_puddle_cover` over `EnvSurfacePixel`, `EnvSurfaceTakes`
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

// Soaked, 0 to 1; the share of a full puddle, 0 to 1 (final); the snow's depth in metres.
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

// Thin snow lies in patches; at 5 cm it covers all it can lie on.
fn env_snow_cover(snow: f32, up: f32, cell: vec2<i32>, frac: vec2<f32>) -> f32 {
    let depth = env_unit(snow);
    if (depth <= 0.0 || up <= 0.5) {
        return 0.0;
    }
    let bare = 0.04 * env_puddle_noise(cell, frac);
    return env_step(bare, bare + 0.01, depth) * env_step(0.5, 0.8, up);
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

// The rain falling on a pixel now (`RainFall`): the rate in mm/h, the share of it that reaches
// the pixel, seconds on the rain's clock, the pixel's height in metres on the runs' pattern, and
// how many metres of the surface the pixel spans.
struct EnvRain {
    rate: f32,
    open: f32,
    seconds: f32,
    height: f32,
    footprint: f32,
};

// The share of the rain's strength: all of it from 50 mm/h.
fn env_rain_share(rate: f32) -> f32 {
    return env_unit(sqrt(max(rate, 0.0) / 50.0));
}

// The slope of the water along x and z, and the mean square of what is too fine for the pixel.
struct EnvRainRings {
    slope: vec2<f32>,
    lost: f32,
};

// The remainder of a division rounded down.
fn env_mod(v: i32, n: i32) -> i32 {
    let m = v % n;
    return select(m, m + n, m < 0);
}

// Rings where drops land. In each layer a cell of 0.35 m has one drop each 0.7 s, or none, and its
// ring runs out at 0.15 m/s to 10.5 cm. The drop is within 7 cm of the cell's middle, so the
// ring never leaves its cell. 20 cells are 7 m, so the grid is whole from any anchor.
fn env_rain_rings(cell: vec2<i32>, frac: vec2<f32>, rate: f32, seconds: f32, footprint: f32) -> EnvRainRings {
    let share = env_rain_share(rate);
    var out = EnvRainRings(vec2<f32>(0.0), 0.0);
    let seven = vec2<i32>(env_mod(cell.x, 7), env_mod(cell.y, 7));
    let block = (cell - seven) / 7;
    // Two crests 3 cm apart go flat as they come from 4 pixels each to 2.
    let keep = 1.0 - env_step(0.0075, 0.015, footprint);
    // Past that a whole ring is less than a pixel, and what it adds is its mean.
    let mean = env_step(0.03, 0.12, footprint);
    for (var layer = 0u; layer < 2u; layer = layer + 1u) {
        let at = vec2<f32>(seven) + frac + vec2<f32>(0.175 * f32(layer));
        let index = floor(at / 0.35);
        let grid = block * 20 + vec2<i32>(index);
        let seed = 0x51a7e3b9u + layer * 0x3c6ef372u;
        let beat = seconds / 0.7 + env_lattice(grid, seed);
        let age = fract(beat);
        let drop = seed ^ (u32(env_mod(i32(floor(beat)), 240) + 1) * 0x9e3779b1u);
        if (env_lattice(grid, drop) < share) {
            let place = vec2<f32>(env_lattice(grid, drop ^ 0x2545f491u), env_lattice(grid, drop ^ 0x6c078965u));
            let away = at - (index + vec2<f32>(0.5)) * 0.35 - (place - vec2<f32>(0.5)) * 0.1398;
            let r = length(away);
            // From the ring's outer edge, 0, to its inner one, 1.
            let s = (0.105 * age - r) / 0.06;
            if (s > 0.0 && s < 1.0 && r > 1e-4) {
                let rise = 4.0 * s * (1.0 - s);
                let steep = 0.35 * (1.0 - age) * rise * rise;
                let x = fract(2.0 * s) * 2.0 - 1.0;
                let wave = 4.0 * x * (1.0 - abs(x));
                out.slope = out.slope + away / r * (steep * wave * keep);
                out.lost = out.lost + 0.53 * steep * steep * (1.0 - keep * keep) * (1.0 - mean);
            }
        }
        out.lost = out.lost + 2.015e-4 * share * mean;
    }
    return out;
}

// Water running down a wall: how much runs here, 0 to 1, and the lean of the normal along x and z,
// at most 1. World noise 4 cm across and 60 cm down on the axis the wall faces least, sliding down
// at 0.2 m/s. None where `up` is 0.5 or more.
fn env_rain_runs(cell: vec2<i32>, frac: vec2<f32>, height: f32, normal: vec3<f32>, rate: f32, seconds: f32, footprint: f32) -> vec3<f32> {
    let strength = env_rain_share(rate) * (1.0 - env_step(0.3, 0.5, normal.y));
    if (strength <= 0.0) {
        return vec3<f32>(0.0);
    }
    let along_x = abs(normal.x) < abs(normal.z);
    let whole = select(cell.y, cell.x, along_x);
    let across = select(frac.y, frac.x, along_x) * 25.0;
    let column = whole * 25 + i32(floor(across));
    let down = (height + 0.2 * seconds) / 0.6;
    let row = i32(floor(down));
    let seed = select(0x1b873593u, 0x85ebca6bu, along_x);
    let above = env_mod(row + 1, 56);
    let here = env_mod(row, 56);
    let f = vec2<f32>(fract(across), fract(down));
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = env_lattice(vec2<i32>(column, here), seed);
    let b = env_lattice(vec2<i32>(column + 1, here), seed);
    let c = env_lattice(vec2<i32>(column, above), seed);
    let d = env_lattice(vec2<i32>(column + 1, above), seed);
    let amount = env_step(0.5, 0.8, env_lerp(env_lerp(a, b, u.x), env_lerp(c, d, u.x), u.y));
    let rise = 4.0 * f.x * (1.0 - f.x) * env_lerp(b - a, d - c, u.y);
    // Runs finer than two pixels go flat and leave their mean.
    let keep = 1.0 - env_step(0.01, 0.02, footprint);
    let lean = -rise * amount * keep * strength;
    let runs = env_lerp(0.274, amount, keep) * strength;
    return vec3<f32>(runs, select(0.0, lean, along_x), select(lean, 0.0, along_x));
}

// The pixel under falling rain, over its water: `pixel` as `env_wetness` left it, `up` its normal's
// y before that.
fn env_rained(pixel: EnvSurfacePixel, up: f32, takes: EnvSurfaceTakes, w: EnvSurfaceWeather, threshold: f32, cell: vec2<i32>, frac: vec2<f32>, rain: EnvRain) -> EnvSurfacePixel {
    var p = pixel;
    let water = env_unit(takes.water) * env_unit(rain.open);
    if (!(rain.rate > 0.0 && water > 0.0)) {
        return p;
    }
    let c = env_puddle_cover(w.puddle, up, threshold, cell, frac) * water * env_unit(takes.puddles);
    if (c > 0.0) {
        let rings = env_rain_rings(cell, frac, rain.rate, rain.seconds, rain.footprint);
        p.normal = normalize(p.normal - vec3<f32>(rings.slope.x, 0.0, rings.slope.y) * c);
        let alpha = p.roughness * p.roughness;
        p.roughness = env_unit(sqrt(sqrt(alpha * alpha + rings.lost * c * c)));
    }
    let film = env_unit(w.wetness) * water;
    if (film > 0.0 && up < 0.5) {
        let runs = env_rain_runs(cell, frac, rain.height, p.normal, rain.rate, rain.seconds, rain.footprint);
        p.roughness = p.roughness * (1.0 - 0.5 * runs.x * film);
        p.normal = normalize(p.normal + vec3<f32>(runs.y, 0.0, runs.z) * (0.1 * film));
    }
    return p;
}

// The pixel under its snow. Apply it last.
fn env_snow(pixel: EnvSurfacePixel, takes: EnvSurfaceTakes, w: EnvSurfaceWeather, cell: vec2<i32>, frac: vec2<f32>) -> EnvSurfacePixel {
    var p = env_clean_pixel(pixel);
    let k = env_snow_cover(w.snow, p.normal.y, cell, frac) * env_unit(takes.snow);
    p.albedo = p.albedo + (vec3<f32>(0.85) - p.albedo) * k;
    p.roughness = env_lerp(p.roughness, 0.8, k);
    p.metallic = env_lerp(p.metallic, 0.0, k);
    let buried = env_step(0.02, 0.25, env_unit(w.snow)) * k;
    if (buried > 0.0) {
        p.normal = normalize(p.normal + (vec3<f32>(0.0, 1.0, 0.0) - p.normal) * buried);
    }
    return p;
}

// A pixel of a shading model other than the standard one, under both: only its albedo and its
// roughness change. `model` is its `ModelWeather`: how much darker and how much smoother it is
// soaked, 0 to 1, and 1 where snow lies on it. It has no puddles.
fn env_model_weather(pixel: EnvSurfacePixel, model: vec3<f32>, takes: EnvSurfaceTakes, w: EnvSurfaceWeather, cell: vec2<i32>, frac: vec2<f32>) -> EnvSurfacePixel {
    var p = env_clean_pixel(pixel);
    let film = env_wet_film(w.wetness, p.normal.y) * env_unit(takes.water);
    let k = env_snow_cover(w.snow, p.normal.y, cell, frac) * env_unit(takes.snow) * model.z;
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

/// The weather on a pixel: dry to soaked and the share of a full puddle (already scaled by the
/// ground's capacity), each 0 to 1, and the snow's depth in metres.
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

fn snow_cover(snow: f32, up: f32, xz: [f64; 2]) -> f32 {
    let depth = unit(snow);
    if depth <= 0.0 || up <= 0.5 {
        return 0.0;
    }
    let bare = 0.04 * puddle_noise(xz);
    step(bare, bare + 0.01, depth) * step(0.5, 0.8, up)
}

/// The rain falling on a pixel now (ENV-47): `EnvRain`. The default is none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RainFall {
    /// Millimetres an hour.
    pub rate_mmph: f32,
    /// The share of it that reaches the pixel, 0 to 1: less than 1 under cover.
    pub open: f32,
    /// Seconds on the rain's clock, which may wrap each [`RAIN_CYCLE_S`].
    pub seconds: f32,
    /// The pixel's world height, which may wrap each [`RAIN_CYCLE_M`].
    pub height_m: f32,
    /// How many metres of the surface the pixel spans, the longer way.
    pub footprint_m: f32,
}

/// The rings and the runs come round again after this long: 240 drops, and the runs' 56 rows of
/// 0.6 m at 0.2 m/s.
pub const RAIN_CYCLE_S: f64 = 168.0;
/// The height the runs' pattern repeats at.
pub const RAIN_CYCLE_M: f64 = 33.6;

/// `env_rain_rings`: the slope of a puddle along x and z where drops land, and the mean square of
/// the slopes too fine for the pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RainRings {
    pub slope: [f32; 2],
    pub lost: f32,
}

fn rain_share(rate: f32) -> f32 {
    unit((rate.max(0.0) / 50.0).sqrt())
}

/// The drop in cell `grid` of `layer` at a time, whether it falls or not: its age, 0 to 1, whether
/// it falls, and its place about the cell's middle in metres.
fn rain_drop(grid: [i32; 2], layer: u32, share: f32, seconds: f32) -> (f32, bool, [f32; 2]) {
    let seed = 0x51a7_e3b9u32.wrapping_add(layer.wrapping_mul(0x3c6e_f372));
    let beat = seconds / 0.7 + lattice(grid, seed);
    let number = (beat.floor() as i32).rem_euclid(240) + 1;
    let drop = seed ^ (number as u32).wrapping_mul(0x9e37_79b1);
    let place = [0x2545_f491, 0x6c07_8965].map(|s| (lattice(grid, drop ^ s) - 0.5) * 0.1398);
    (beat - beat.floor(), lattice(grid, drop) < share, place)
}

/// The rings of the drops landing at the world position `xz`: the twin of `env_rain_rings`.
pub fn env_rain_rings(xz: [f64; 2], rate_mmph: f32, seconds: f32, footprint_m: f32) -> RainRings {
    let share = rain_share(rate_mmph);
    let whole = xz.map(f64::floor);
    let cell = whole.map(|v| v as i64 as i32);
    let seven = cell.map(|c| c.rem_euclid(7));
    let keep = 1.0 - step(0.0075, 0.015, footprint_m);
    let mean = step(0.03, 0.12, footprint_m);
    let mut out = RainRings::default();
    for layer in 0..2u32 {
        let at = [0, 1].map(|a| seven[a] as f32 + (xz[a] - whole[a]) as f32 + 0.175 * layer as f32);
        let index = at.map(|v| (v / 0.35).floor());
        let grid = [0, 1].map(|a| {
            let block = cell[a].wrapping_sub(seven[a]) / 7;
            block.wrapping_mul(20).wrapping_add(index[a] as i32)
        });
        let (age, falls, place) = rain_drop(grid, layer, share, seconds);
        let from = [0, 1].map(|a| at[a] - (index[a] + 0.5) * 0.35 - place[a]);
        let r = (from[0] * from[0] + from[1] * from[1]).sqrt();
        let s = (0.105 * age - r) / 0.06;
        if falls && s > 0.0 && s < 1.0 && r > 1e-4 {
            let rise = 4.0 * s * (1.0 - s);
            let steep = 0.35 * (1.0 - age) * rise * rise;
            let x = (2.0 * s).fract() * 2.0 - 1.0;
            let wave = 4.0 * x * (1.0 - x.abs());
            for (slope, from) in out.slope.iter_mut().zip(from) {
                *slope += from / r * (steep * wave * keep);
            }
            out.lost += 0.53 * steep * steep * (1.0 - keep * keep) * (1.0 - mean);
        }
        out.lost += 2.015e-4 * share * mean;
    }
    out
}

/// Water running down a wall of `normal` at the world position `p`: how much runs there, 0 to 1,
/// and the lean of the normal along x and z. The twin of `env_rain_runs`.
pub fn env_rain_runs(
    p: [f64; 3],
    normal: [f32; 3],
    rate_mmph: f32,
    seconds: f32,
    footprint_m: f32,
) -> [f32; 3] {
    let strength = rain_share(rate_mmph) * (1.0 - step(0.3, 0.5, normal[1]));
    if strength <= 0.0 {
        return [0.0; 3];
    }
    let along_x = normal[0].abs() < normal[2].abs();
    let (along, seed) = if along_x {
        (p[0], 0x85eb_ca6b)
    } else {
        (p[2], 0x1b87_3593)
    };
    let across = (along - along.floor()) as f32 * 25.0;
    let column = (along.floor() as i64 as i32)
        .wrapping_mul(25)
        .wrapping_add(across.floor() as i32);
    let down = (p[1].rem_euclid(RAIN_CYCLE_M) as f32 + 0.2 * seconds) / 0.6;
    let row = down.floor() as i32;
    let f = [across - across.floor(), down - down.floor()];
    let u = f.map(|f| f * f * (3.0 - 2.0 * f));
    let at = |column: i32, row: i32| lattice([column, row.rem_euclid(56)], seed);
    let next = column.wrapping_add(1);
    let (a, b) = (at(column, row), at(next, row));
    let (c, d) = (at(column, row + 1), at(next, row + 1));
    let amount = step(0.5, 0.8, lerp(lerp(a, b, u[0]), lerp(c, d, u[0]), u[1]));
    let rise = 4.0 * f[0] * (1.0 - f[0]) * lerp(b - a, d - c, u[1]);
    let keep = 1.0 - step(0.01, 0.02, footprint_m);
    let lean = -rise * amount * keep * strength;
    let runs = lerp(0.274, amount, keep) * strength;
    if along_x {
        [runs, lean, 0.0]
    } else {
        [runs, 0.0, lean]
    }
}

fn normalized(n: [f32; 3]) -> [f32; 3] {
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n.map(|v| v / l)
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
        p.normal = leaned_up(p.normal, c);
    }
    p
}

/// `n` a share `k` of the way to straight up.
fn leaned_up([x, y, z]: [f32; 3], k: f32) -> [f32; 3] {
    normalized([x - x * k, y + (1.0 - y) * k, z - z * k])
}

/// The pixel under falling rain, over its water: the twin of `env_rained`. `p` is as
/// [`env_wetness`] left it, `up` its normal's y before that, and `xz` the world position. Where no
/// rain falls it gives the pixel back bit for bit.
pub fn env_rained(
    p: SurfacePixel,
    up: f32,
    takes: SurfaceTakes,
    w: SurfaceWeather,
    puddle_threshold: f32,
    xz: [f64; 2],
    rain: RainFall,
) -> SurfacePixel {
    let mut p = p;
    let water = unit(takes.water) * unit(rain.open);
    let falls = rain.rate_mmph > 0.0 && water > 0.0;
    if !falls {
        return p;
    }
    let c = puddle_cover(w.puddle, up, puddle_threshold, xz) * water * unit(takes.puddles);
    if c > 0.0 {
        let rings = env_rain_rings(xz, rain.rate_mmph, rain.seconds, rain.footprint_m);
        let [x, y, z] = p.normal;
        p.normal = normalized([x - rings.slope[0] * c, y, z - rings.slope[1] * c]);
        let alpha = p.roughness * p.roughness;
        p.roughness = unit((alpha * alpha + rings.lost * c * c).sqrt().sqrt());
    }
    let film = unit(w.wetness) * water;
    if film > 0.0 && up < 0.5 {
        let at = [xz[0], f64::from(rain.height_m), xz[1]];
        let runs = env_rain_runs(at, p.normal, rain.rate_mmph, rain.seconds, rain.footprint_m);
        p.roughness *= 1.0 - 0.5 * runs[0] * film;
        let [x, y, z] = p.normal;
        p.normal = normalized([x + runs[1] * (0.1 * film), y, z + runs[2] * (0.1 * film)]);
    }
    p
}

/// The pixel under its snow: the twin of `env_snow`. Apply it last, over the water. `xz` is the
/// world position in metres.
pub fn env_snow(
    p: SurfacePixel,
    takes: SurfaceTakes,
    w: SurfaceWeather,
    xz: [f64; 2],
) -> SurfacePixel {
    let mut p = clean(p);
    let k = snow_cover(w.snow, p.normal[1], xz) * unit(takes.snow);
    p.albedo = p.albedo.map(|a| lerp(a, 0.85, k));
    p.roughness = lerp(p.roughness, 0.8, k);
    p.metallic = lerp(p.metallic, 0.0, k);
    let buried = step(0.02, 0.25, unit(w.snow)) * k;
    if buried > 0.0 {
        p.normal = leaned_up(p.normal, buried);
    }
    p
}

/// A pixel of a shading model other than the standard one under its water and its snow: the twin
/// of `env_model_weather`. Its normal and its metallic slot stay as they are.
pub fn env_model_weather(
    p: SurfacePixel,
    model: ModelWeather,
    takes: SurfaceTakes,
    w: SurfaceWeather,
    xz: [f64; 2],
) -> SurfacePixel {
    let mut p = clean(p);
    let [darkens, smooths, snows] = model.shares();
    let film = wet_film(w.wetness, p.normal[1]) * unit(takes.water);
    let k = snow_cover(w.snow, p.normal[1], xz) * unit(takes.snow) * snows;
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

    /// Somewhere in the world, where it does not matter.
    const HERE: [f64; 2] = [3.0, 4.0];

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
    // The place within the cell, the rain's height and what a pixel spans.
    frac: vec4<f32>,
    // mm/h, the share that arrives, seconds.
    rain: vec4<f32>,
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
    let rain = EnvRain(i.rain.x, i.rain.y, i.rain.z, i.frac.z, i.frac.w);
    let soaked = env_wetness(p, takes, w, i.weather.w, i.cell.xy, i.frac.xy);
    let rained = env_rained(soaked, p.normal.y, takes, w, i.weather.w, i.cell.xy, i.frac.xy, rain);
    var o = env_snow(rained, takes, w, i.cell.xy, i.frac.xy);
    if (i.cell.z == 4) {
        o = env_model_weather(p, vec3<f32>(0.1, 0.4, 1.0), takes, w, i.cell.xy, i.frac.xy);
    } else if (i.cell.z == 5) {
        let rings = env_rain_rings(i.cell.xy, i.frac.xy, rain.rate, rain.seconds, rain.footprint);
        o.albedo = vec3<f32>(rings.slope, rings.lost);
        o.normal = env_rain_runs(i.cell.xy, i.frac.xy, rain.height, p.normal, rain.rate, rain.seconds, rain.footprint);
        o.roughness = 0.0;
        o.metallic = 0.0;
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
        let mut bytes = Vec::with_capacity(N * 96);
        let (mut covered, mut ringing) = (0, 0);
        for _ in 0..N {
            let (p, w, t, xz) = (rng.pixel(), rng.weather(), rng.unit(), rng.xz());
            covered += usize::from(puddle_cover(w.puddle, p.normal[1], t, xz) > 0.0);
            let (kind, bits) = (rng.bits() % 6, rng.bits() as u32);
            let rain = RainFall {
                rate_mmph: [0.0, rng.range(0.0, 60.0)][usize::from(rng.unit() < 0.7)],
                open: rng.unit(),
                seconds: rng.range(0.0, RAIN_CYCLE_S as f32),
                height_m: rng.range(0.0, RAIN_CYCLE_M as f32),
                footprint_m: [0.001, rng.range(0.0, 0.03)][usize::from(rng.unit() < 0.5)],
            };
            let (word, takes) = match kind {
                0 | 5 => (0, ALL),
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
            want.push(match kind {
                4 => env_model_weather(p, LEAF, takes, w, xz),
                5 => {
                    let rings = env_rain_rings(xz, rain.rate_mmph, rain.seconds, rain.footprint_m);
                    ringing += usize::from(rings.slope != [0.0; 2]);
                    let at = [xz[0], f64::from(rain.height_m), xz[1]];
                    let [rate, seconds, wide] = [rain.rate_mmph, rain.seconds, rain.footprint_m];
                    SurfacePixel {
                        albedo: [rings.slope[0], rings.slope[1], rings.lost],
                        normal: env_rain_runs(at, p.normal, rate, seconds, wide),
                        roughness: 0.0,
                        metallic: 0.0,
                    }
                }
                _ => {
                    let soaked = env_wetness(p, takes, w, t, xz);
                    let rained = env_rained(soaked, p.normal[1], takes, w, t, xz, rain);
                    env_snow(rained, takes, w, xz)
                }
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
            let frac = xz.map(|v| (v - v.floor()) as f32);
            for v in frac.into_iter().chain([rain.height_m, rain.footprint_m]) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in [rain.rate_mmph, rain.open, rain.seconds, 0.0] {
                bytes.extend_from_slice(&v.to_le_bytes());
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
        println!(
            "{N} inputs, {covered} with a puddle, {ringing} in a ring, worst difference {worst:e}"
        );
        assert!(covered > N / 10, "only {covered} inputs hold a puddle");
        assert!(ringing > 50, "only {ringing} inputs lie in a ring");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    #[test]
    fn dry_is_the_identity() {
        let mut rng = Rng(1);
        for _ in 0..10_000 {
            let (p, t, xz) = (rng.pixel(), rng.unit(), rng.xz());
            let dry = SurfaceWeather::default();
            assert_eq!(bits(env_wetness(p, ALL, dry, t, xz)), bits(p));
            assert_eq!(bits(env_snow(p, ALL, dry, xz)), bits(p));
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
        assert_eq!(bits(env_snow(p, none, full, HERE)), bits(p));
        assert_eq!(bits(env_model_weather(p, LEAF, none, full, HERE)), bits(p));
        assert_eq!(
            bits(env_model_weather(p, ModelWeather::DRY, ALL, full, HERE)),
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
        let o = env_model_weather(p, LEAF, ALL, wet(1.0, 1.0, 0.0), HERE);
        assert!((o.albedo[0] / p.albedo[0] - 0.9).abs() <= 1e-6);
        assert!((o.roughness / p.roughness - 0.6).abs() <= 1e-6);
        assert_eq!((o.metallic, o.normal), (p.metallic, p.normal));
        let o = env_model_weather(p, LEAF, ALL, full, HERE);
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
                bits(env_snow(p, ALL, wet(0.0, 0.0, 1.0), HERE)),
                bits(p),
                "up {up}"
            );
        }
        for up in [0.8, 0.9, 1.0] {
            let p = SurfacePixel {
                metallic: 1.0,
                ..rough(up)
            };
            // 5 cm covers the ground whole.
            for snow in [0.05, 1.0] {
                let o = env_snow(p, ALL, wet(0.0, 0.0, snow), HERE);
                for a in o.albedo {
                    assert!((a - 0.85).abs() <= 1e-6, "up {up}: albedo {a}");
                }
                assert!((o.roughness - 0.8).abs() <= 1e-6);
                assert!(o.metallic.abs() <= 1e-6);
                assert_eq!(o.normal[1] > 0.999, snow > 0.25 || up > 0.999, "{o:?}");
            }
        }
        // Half that lies in patches.
        let albedo = |snow: f32, i: u32| {
            let xz = [f64::from(i % 64) * 0.2, f64::from(i / 64) * 0.2];
            env_snow(rough(1.0), ALL, wet(0.0, 0.0, snow), xz).albedo[0]
        };
        let share = |f: &dyn Fn(f32) -> bool| (0..4096).filter(|i| f(albedo(0.02, *i))).count();
        let (white, bare) = (share(&|a| a > 0.84), share(&|a| a < 0.61));
        println!("2 cm of snow: {white} white, {bare} bare of 4096");
        assert!(white > 300 && bare > 300);
        // Deeper snow is never darker anywhere.
        for i in 0..4096 {
            let mut last = 0.0;
            for cm in 0..=60 {
                let now = albedo(cm as f32 * 0.005, i);
                assert!(now >= last - 1e-6, "at {i}, {cm} half-centimetres");
                last = now;
            }
        }
    }

    #[test]
    fn deep_snow_lies_smooth() {
        let mut rng = Rng(3);
        for _ in 0..2_000 {
            // A bumped floor: normals up to 37 degrees off.
            let p = rough(rng.range(0.8, 1.0));
            let up = |snow| env_snow(p, ALL, wet(0.0, 0.0, snow), HERE).normal[1];
            assert_eq!(up(0.02), p.normal[1]);
            assert!(up(0.12) >= p.normal[1]);
            assert!(up(0.25) > 0.9999, "{}", up(0.25));
        }
    }

    // ----- the rain -----

    const MM: [f32; 3] = [2.5, 10.0, 50.0];

    #[test]
    fn more_rain_more_rings() {
        for (rate, want) in MM.into_iter().zip([0.2236, 0.4472, 1.0]) {
            let share = rain_share(rate);
            let falls = (0..10_000)
                .filter(|i| rain_drop([i % 100 - 50, i / 100], 0, share, 12.3).1)
                .count();
            let got = falls as f32 / 10_000.0;
            println!("{rate} mm/h: {got} of the cells ring");
            assert!((got - want).abs() <= 0.02, "{rate} mm/h: {got}");
        }
    }

    #[test]
    fn a_ring_stays_in_its_cell() {
        // Every drop's ring at its widest ends before its cell does, so of the cells' edges only the
        // other layer's rings show.
        for i in 0..1_000 {
            for layer in 0..2 {
                for t in 0..40 {
                    let (age, _, place) = rain_drop([i, -i], layer, 1.0, t as f32 * 0.0531);
                    for at in place {
                        assert!(at.abs() + 0.105 * age <= 0.175, "{at} at {age}");
                    }
                }
            }
        }
        // And where both layers' edges cross, nothing at all does.
        for i in 0..1_000 {
            let xz = [f64::from(i % 40) * 0.35, f64::from(i / 40) * 0.35 + 0.175];
            for t in 0..20 {
                let rings = env_rain_rings(xz, 50.0, t as f32 * 0.0731, 0.001);
                assert_eq!(rings, RainRings::default(), "{xz:?} at {t}");
            }
        }
    }

    #[test]
    fn rings_keep_their_energy_and_come_round_again() {
        let mut rng = Rng(77);
        let at: Vec<_> = (0..65_536)
            .map(|_| (rng.xz(), rng.range(0.0, RAIN_CYCLE_S as f32)))
            .collect();
        for rate in MM {
            let energy = [0.001, 0.01, 0.02, 0.1].map(|wide| {
                let sum: f32 = at
                    .iter()
                    .map(|(xz, t)| {
                        let r = env_rain_rings(*xz, rate, *t, wide);
                        r.slope[0] * r.slope[0] + r.slope[1] * r.slope[1] + r.lost
                    })
                    .sum();
                sum / at.len() as f32
            });
            println!("{rate} mm/h: mean square slope {energy:?}");
            for e in energy {
                assert!((e / energy[0] - 1.0).abs() < 0.1, "{energy:?}");
            }
        }
        for (xz, t) in &at[..4_096] {
            let (now, later) = [*t, *t + RAIN_CYCLE_S as f32]
                .map(|t| env_rain_rings(*xz, 20.0, t, 0.001).slope)
                .into();
            for (a, b) in now.into_iter().zip(later) {
                assert!((a - b).abs() <= 1e-3, "{xz:?} at {t}: {now:?} {later:?}");
            }
        }
    }

    #[test]
    fn runs_go_down_the_walls() {
        let walls = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        let mut rng = Rng(5);
        let (mut wet, mut leans, mut mean) = (0, 0, 0.0);
        const N: usize = 8_000;
        for i in 0..N {
            let ([x, z], y) = (rng.xz(), f64::from(rng.range(-20.0, 60.0)));
            let t = rng.range(0.0, 160.0);
            let wall = walls[i % 4];
            let now = env_rain_runs([x, y, z], wall, 50.0, t, 0.001);
            let later = env_rain_runs([x, y - 0.2, z], wall, 50.0, t + 1.0, 0.001);
            for (a, b) in now.into_iter().zip(later) {
                assert!((a - b).abs() <= 1e-3, "{now:?} then {later:?}");
            }
            assert!(now[1].hypot(now[2]) <= 1.0);
            // The lean is along the wall.
            assert_eq!(now[1] * wall[0] + now[2] * wall[2], 0.0);
            wet += usize::from(now[0] > 0.5);
            leans += usize::from(now[1].hypot(now[2]) > 0.2);
            mean += now[0] / N as f32;
            // Half as steep as a floor or flatter, none runs.
            assert_eq!(
                env_rain_runs([x, y, z], normal_up(0.5, 0.3), 50.0, t, 0.001),
                [0.0; 3]
            );
        }
        println!("{wet} of {N} run, {leans} lean, mean {mean}");
        assert!(wet > N / 10 && wet < N / 2 && leans > N / 20);
        // From afar a wall is as smooth as its runs are on the whole.
        let far = env_rain_runs([1.0, 2.0, 3.0], walls[0], 50.0, 1.0, 0.1);
        assert_eq!([far[1], far[2]], [0.0; 2]);
        assert!((far[0] - mean).abs() < 0.02, "{far:?} for {mean}");
    }

    #[test]
    fn no_rain_is_the_identity() {
        let mut rng = Rng(11);
        for _ in 0..10_000 {
            let (p, w, t, xz) = (rng.pixel(), rng.weather(), rng.unit(), rng.xz());
            for (rate_mmph, open) in [(0.0, 1.0), (30.0, 0.0)] {
                let rain = RainFall {
                    rate_mmph,
                    open,
                    seconds: 3.0,
                    ..RainFall::default()
                };
                assert_eq!(
                    bits(env_rained(p, p.normal[1], ALL, w, t, xz, rain)),
                    bits(p)
                );
            }
        }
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
            let rain = RainFall {
                rate_mmph: pick(),
                open: pick(),
                seconds: rng.range(0.0, 168.0),
                height_m: rng.range(0.0, 33.6),
                footprint_m: rng.range(0.0, 0.1),
            };
            let soaked = env_wetness(p, takes, w, t, xz);
            let rained = env_rained(soaked, unit_normal(p.normal)[1], takes, w, t, xz, rain);
            let o = env_snow(rained, takes, w, xz);
            for v in o.albedo.into_iter().chain([o.roughness, o.metallic]) {
                assert!((0.0..=1.0).contains(&v), "{p:?} {w:?} {t}: {o:?}");
            }
            let l = o.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((l - 1.0).abs() < 1e-3, "{p:?} {w:?} {t}: {o:?}");
        }
    }
}
