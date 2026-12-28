//! WGSL for the post passes. Each source is appended to the renderer's view prelude (group 0)
//! and, for fullscreen passes, its fullscreen triangle.

/// Uniforms shared by every post pass (group 1, last binding), and the exposure state.
pub const COMMON_WGSL: &str = r#"
// POST-31: the bloom chain holds the bloom at an eighth of its value, the first level clamped to
// BLOOM_CHAIN_LARGEST, so the additive up passes that sum up to eight levels (BLOOM_MAX_LEVELS)
// stay within a half float's range on every device; its readers multiply back. A power of two,
// so the scale is exact in floating point.
const BLOOM_CHAIN_SCALE: f32 = 0.125;
const BLOOM_CHAIN_LARGEST: f32 = 8000.0;
struct PostParams {
    // EV100 at the first histogram bin, 1 / EV range, metering mode, 0.
    hist: vec4<f32>,
    // Low share, high share, compensation in stops, 1 for a fixed EV100.
    meter: vec4<f32>,
    // Min EV100, max EV100, speed up, speed down (stops per second).
    adapt: vec4<f32>,
    // Fixed EV100, 0, 0, 0.
    fixed: vec4<f32>,
    // Clip gamma, max history, depth tolerance, 1 to resolve at the render size (before a
    // spatial upscaler, POST-06).
    taa: vec4<f32>,
    // Threshold, knee, intensity, 0 (the view's level count is in its flags).
    bloom: vec4<f32>,
    // LUT scale, LUT offset, output encoding (0 linear, 1 sRGB, 2 scRGB, 3 HDR10), debug view.
    tone: vec4<f32>,
    // Sharpen strength, flash limiter's most rise per sixtieth of a second (0 off), 1 to apply
    // the colour filter, the flash limiter's smallest change counted as half a flash.
    access: vec4<f32>,
    // The colour-vision filter (`access::ColorFilter`): the first plane's matrix by rows, with
    // the separation in w (a colour with `dot(separation, rgb) < 0` takes the second plane),
    // then the second plane's matrix by rows (w unused).
    filter0: vec4<f32>,
    filter1: vec4<f32>,
    filter2: vec4<f32>,
    filter3: vec4<f32>,
    filter4: vec4<f32>,
    filter5: vec4<f32>,
    // Depth of field: focus distance in metres, the circle of confusion at infinity and its
    // cap (diameters, in shares of the view height), gather rings.
    dof: vec4<f32>,
    // Motion blur: half the share of the frame the shutter is open, the longest blur (share of
    // the view height), how much of the camera's motion blurs, taps.
    mblur: vec4<f32>,
    // Chromatic aberration strength, vignette intensity, vignette falloff, grain intensity
    // (each 0 when off).
    lens0: vec4<f32>,
    // Flare intensity, flare threshold, dirt intensity, flare ghosts.
    lens1: vec4<f32>,
    // Bokeh highlight weight, how much of objects' motion blurs, frame number, 1 to limit colours by render pixel.
    fx: vec4<f32>,
    // HDR output: paper white in nits, headroom (peak over paper white). The colour limit: steps
    // between a channel's darkest and brightest shade (0 off), dither (POST-35).
    hdr: vec4<f32>,
    // Balls in which TAA drops its history this frame (POST-44): the centre in the scene's local
    // space and the radius. Bits 4 to 7 of the view's first flag say how many.
    drops: array<vec4<f32>, 8>,
};
struct ViewFlags {
    // History valid (TAA: bit 1 also when last frame's thin-feature lock is valid, bit 2 when
    // the colour history is the compact `Rg11b10Ufloat`, bits 4 to 7 the balls in `drops`), exposure snap, reactive mask bound,
    // bloom levels: those the first level holds, and in bits 8 up those the lens's level holds.
    flags: vec4<u32>,
};

// TAA's packed history length and lock (`TAA_AUX`'s green, and the colour history's alpha when
// it has one; POST-22, POST-23): the history length n in steps of `taa_history_step` (POST-39),
// a whole number of them from 1 to 127, plus half the thin-feature lock, which steps by 1/8. So
// 16 * alpha is the integer 16 n + 8 lock, exact in a half float (`taa_history_alpha` on the
// CPU).
fn taa_history_alpha(n: f32, lock: f32) -> f32 {
    return n + 0.5 * lock;
}
fn taa_history_code(alpha: f32) -> f32 {
    return round(max(alpha, 0.0) * 16.0);
}
// How many steps a frame of history is, for the longest history `most` (`r.post`'s
// `max_history`): as fine as 127 steps allow, so the parts of a sample TAAU counts add up.
fn taa_history_step(most: f32) -> f32 {
    return max(floor(127.0 / max(most, 1.0)), 1.0);
}
// The history length of a packed value, in steps.
fn taa_history_n(alpha: f32) -> f32 {
    return floor(taa_history_code(alpha) / 16.0);
}
// The thin-feature lock of a packed value.
fn taa_history_lock(alpha: f32) -> f32 {
    let code = taa_history_code(alpha);
    return (code - 16.0 * floor(code / 16.0)) / 8.0;
}
struct ExposureState {
    ev100: f32,
    exposure: f32,
    time: f32,
    valid: f32,
    target_ev100: f32,
    metered_ev100: f32,
    // The flash limiter's gain this frame and the mean displayed luminance it allowed.
    flash_gain: f32,
    flash_mean: f32,
    // The flash limiter's count (`access::FlashLimiter`): the brightest value since the last
    // fall began, the darkest since the last rise began, the last change's direction (1, -1 or
    // 0), how many changes are held, then the times of the last six on the limiter's own clock,
    // newest last; then that clock, which only moves forward.
    flash_peak: f32,
    flash_trough: f32,
    flash_dir: f32,
    flash_count: f32,
    flash_turns: array<f32, 6>,
    flash_clock: f32,
    flash_pad: f32,
};
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
"#;

/// Luminance histogram: 256 bins of EV100, weighted by the metering mode.
pub const HISTOGRAM_WGSL: &str = r#"
@group(1) @binding(0) var hdr_tex: texture_2d<f32>;
@group(1) @binding(1) var<storage, read_write> histogram: array<atomic<u32>, 256>;
@group(1) @binding(2) var<uniform> params: PostParams;

var<workgroup> local_bins: array<atomic<u32>, 256>;

fn metering_weight(p: vec2<u32>, size: vec2<u32>) -> u32 {
    let mode = u32(params.hist.z);
    if (mode == 0u) {
        return 16u;
    }
    let half_size = vec2<f32>(size) * 0.5;
    let d = length((vec2<f32>(p) + 0.5 - half_size) / max(half_size.y, 1.0));
    if (mode == 1u) {
        return 1u + u32(15.0 * (1.0 - smoothstep(0.0, 1.2, d)));
    }
    return select(0u, 16u, d < 0.2);
}

@compute @workgroup_size(16, 16)
fn cs_histogram(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    atomicStore(&local_bins[li], 0u);
    workgroupBarrier();
    // The render rectangle: the scene may be allocated larger (POST-18).
    let size = vec2<u32>(u_view.viewport.xy);
    if (gid.x < size.x && gid.y < size.y) {
        let c = max(hdr_finite(textureLoad(hdr_tex, vec2<i32>(gid.xy), 0).rgb), vec3<f32>(0.0));
        let ev = log2(max(dot(c, LUMA), 1e-10) * 8.0);
        let t = clamp((ev - params.hist.x) * params.hist.y, 0.0, 0.99999);
        let w = metering_weight(gid.xy, size);
        if (w > 0u) {
            atomicAdd(&local_bins[u32(t * 256.0)], w);
        }
    }
    workgroupBarrier();
    let v = atomicLoad(&local_bins[li]);
    if (v > 0u) {
        atomicAdd(&histogram[li], v);
    }
}
"#;

/// Meters the histogram and adapts the view's exposure state toward it.
pub const EXPOSURE_WGSL: &str = r#"
@group(1) @binding(0) var<storage, read> histogram: array<u32, 256>;
@group(1) @binding(1) var<storage, read_write> state: ExposureState;
@group(1) @binding(2) var<uniform> params: PostParams;
@group(1) @binding(3) var<uniform> view_flags: ViewFlags;

var<workgroup> bins: array<u32, 256>;

// `access::FLASH_RISE_REFERENCE_HZ`, `FLASH_MAX_STEP_S` and `FLASH_WINDOW_S`; the six changes held
// are `2 * FLASH_MAX_PER_WINDOW`.
const FLASH_RISE_REFERENCE_HZ: f32 = 60.0;
const FLASH_MAX_STEP_S: f32 = 0.1;
const FLASH_WINDOW_S: f32 = 1.0;

fn flash_turn(dir: f32, shown: f32, time: f32) {
    state.flash_dir = dir;
    state.flash_peak = shown;
    state.flash_trough = shown;
    for (var i = 0u; i < 5u; i = i + 1u) {
        state.flash_turns[i] = state.flash_turns[i + 1u];
    }
    state.flash_turns[5] = time;
    state.flash_count = min(state.flash_count + 1.0, 6.0);
}

// Counts a rise or fall of at least `ratio` since the last turning point
// (`FlashLimiter::track`).
fn flash_track(shown: f32, time: f32, ratio: f32) {
    if (state.flash_peak <= 0.0) {
        state.flash_peak = shown;
        state.flash_trough = shown;
        return;
    }
    if (state.flash_dir >= 0.0) {
        state.flash_peak = max(state.flash_peak, shown);
        if (shown * ratio < state.flash_peak) {
            flash_turn(-1.0, shown, time);
        } else if (state.flash_dir == 0.0 && shown > state.flash_trough * ratio) {
            flash_turn(1.0, shown, time);
        }
    } else {
        state.flash_trough = min(state.flash_trough, shown);
        if (shown > state.flash_trough * ratio) {
            flash_turn(1.0, shown, time);
        }
    }
}

@compute @workgroup_size(256)
fn cs_exposure(@builtin(local_invocation_index) li: u32) {
    bins[li] = histogram[li];
    workgroupBarrier();
    if (li != 0u) {
        return;
    }
    var total = 0.0;
    for (var i = 0u; i < 256u; i = i + 1u) {
        total = total + f32(bins[i]);
    }
    let low = total * params.meter.x;
    let high = total * (1.0 - params.meter.y);
    var seen = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < 256u; i = i + 1u) {
        let c = f32(bins[i]);
        let start = seen;
        seen = seen + c;
        let take = max(min(seen, high) - max(start, low), 0.0);
        let ev = params.hist.x + (f32(i) + 0.5) / (256.0 * params.hist.y);
        sum = sum + take * ev;
        weight = weight + take;
    }
    let time = u_view.params.z;
    var metered = state.metered_ev100;
    if (weight > 0.0) {
        metered = sum / weight;
    }
    var target_ev = clamp(metered, params.adapt.x, params.adapt.y);
    let fixed = params.meter.w > 0.5;
    if (fixed) {
        target_ev = params.fixed.x;
    }
    var ev = target_ev;
    if (!fixed && state.valid > 0.5 && view_flags.flags.y == 0u) {
        var dt = time - state.time;
        if (dt <= 0.0) {
            dt = 1.0 / 60.0;
        }
        dt = min(dt, 1.0);
        let speed = select(params.adapt.w, params.adapt.z, target_ev > state.ev100);
        ev = state.ev100 + (target_ev - state.ev100) * (1.0 - exp(-dt * speed));
    }
    state.ev100 = ev;
    state.exposure = 0.18 / (exp2(ev) * 0.125) * exp2(params.meter.z);
    // The flash limiter (`access::FlashLimiter`): the metered scene luminance times the new
    // exposure is the mean displayed luminance. A rise faster than the limit a sixtieth of a
    // second, or one that would start a flash past the most a second allows, dims this frame.
    let shown = exp2(metered) * 0.125 * state.exposure;
    var gain = 1.0;
    let rise = params.access.y;
    if (rise > 0.0) {
        // A frame at the same time as the last, or earlier, allows no rise and does not age the
        // count (`FlashLimiter::step` with a `dt` of 0): the limiter's clock only moves forward.
        let step_s = max(time - state.time, 0.0);
        let clock = state.flash_clock + step_s;
        state.flash_clock = clock;
        var allowed = 3.0e38;
        if (state.valid > 0.5 && view_flags.flags.y == 0u && state.flash_mean > 0.0) {
            // Per sixtieth of a second, and never more than `rise` in one frame.
            let per_time = pow(1.0 + rise, min(step_s, FLASH_MAX_STEP_S) * FLASH_RISE_REFERENCE_HZ);
            allowed = state.flash_mean * min(per_time, 1.0 + rise);
        }
        let held = u32(state.flash_count);
        var recent = 0u;
        for (var i = 0u; i < 6u; i = i + 1u) {
            let age = clock - state.flash_turns[i];
            if (i + held >= 6u && age >= 0.0 && age < FLASH_WINDOW_S) {
                recent = recent + 1u;
            }
        }
        if (state.flash_peak > 0.0 && state.flash_dir <= 0.0 && recent + 1u >= 6u) {
            allowed = min(allowed, state.flash_trough * (1.0 + 0.99 * params.access.w));
        }
        if (shown > allowed) {
            gain = allowed / shown;
        }
        flash_track(shown * gain, clock, 1.0 + params.access.w);
    }
    state.flash_gain = gain;
    state.flash_mean = shown * gain;
    state.time = time;
    state.valid = 1.0;
    state.target_ev100 = target_ev;
    state.metered_ev100 = metered;
}
"#;

/// POST-30: post's entry rule for every colour it reads, standalone so a test can run it beside
/// its CPU twin [`crate::hdr_finite`]. Every post pipeline's source starts with it.
pub const HDR_FINITE_WGSL: &str = r#"
// POST-30: post's entry rule. A colour channel post reads that is not finite goes no further:
// NaN becomes 0 and an infinity the largest finite half float (65504, with its sign), as does any
// finite value beyond it, so history, bloom, the proxy and the grade see a defined, hue-keeping
// value whatever the scene wrote (SwiftShader writes +Inf for a lit value past a half float's
// range where lavapipe writes 65504). Tested from the bits, since a compiler may assume floats
// are finite; `hdr_finite` in `color.rs` is its CPU twin.
const HDR_LARGEST: f32 = 65504.0;

fn hdr_finite_channel(v: f32) -> f32 {
    let bits = bitcast<u32>(v);
    if ((bits & 0x7f800000u) == 0x7f800000u) {
        if ((bits & 0x007fffffu) != 0u) {
            return 0.0;
        }
        return select(HDR_LARGEST, -HDR_LARGEST, (bits & 0x80000000u) != 0u);
    }
    return clamp(v, -HDR_LARGEST, HDR_LARGEST);
}

fn hdr_finite(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(hdr_finite_channel(c.r), hdr_finite_channel(c.g), hdr_finite_channel(c.b));
}

fn hdr_finite4(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(hdr_finite(c.rgb), hdr_finite_channel(c.a));
}
"#;

/// TAA's rounding for a compact colour history (POST-23), standalone so a test can run it beside
/// its CPU twin `taa_compact_round`. The TAA pipeline's source starts with it.
pub const COMPACT_ROUND_WGSL: &str = r#"
// A compact colour history (`Rg11b10Ufloat`, POST-23) keeps 6 mantissa bits in red and green
// and 5 in blue, up to 65024 and 64512. Devices convert to it by rounding to nearest or toward
// zero; toward zero would pull every stored history down by up to a step a frame. So TAA rounds
// to nearest itself (ties to even) and writes only values the format holds exactly: clamped to
// the largest finite value, with the step and its reciprocal exact powers of two built from bits
// (WGSL's exp2 and division are not exact), and NaN, 0 and below sent to 0.
fn compact_pow2(e: i32) -> f32 {
    return bitcast<f32>(u32(e + 127) << 23u);
}

fn compact_round_channel(v: f32, bits: i32, largest: f32) -> f32 {
    if (!(v > 0.0)) {
        return 0.0;
    }
    let c = min(v, largest);
    // The exponent from the bits, held at the smallest normal (2^-14) for denormals.
    let e = max(i32((bitcast<u32>(c) >> 23u) & 0xffu) - 127, -14);
    return round(c * compact_pow2(bits - e)) * compact_pow2(e - bits);
}

fn compact_round(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        compact_round_channel(c.r, 6, 65024.0),
        compact_round_channel(c.g, 6, 65024.0),
        compact_round_channel(c.b, 5, 64512.0),
    );
}
"#;

/// Temporal anti-aliasing: reprojects history by the motion vectors (closest depth in 3x3, or
/// the camera for the sky), clips it to the current 3x3 colour box in YCoCg, drops it where the
/// depth says the surface was hidden, and blends by history length.
pub const TAA_WGSL: &str = r#"
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_depth_2d;
@group(1) @binding(2) var motion_tex: texture_2d<f32>;
@group(1) @binding(3) var history_tex: texture_2d<f32>;
// `TAA_AUX` (Rg16Float, POST-23): `history_distance` of the closest depth, then the packed
// history length and lock (`taa_history_alpha`).
@group(1) @binding(4) var history_aux: texture_2d<f32>;
@group(1) @binding(5) var reactive_tex: texture_2d<f32>;
@group(1) @binding(6) var lin: sampler;
@group(1) @binding(7) var<storage, read> state: ExposureState;
@group(1) @binding(8) var<uniform> params: PostParams;
@group(1) @binding(9) var<uniform> view_flags: ViewFlags;
// The motion last frame's thin-feature locks were set with (Rg16Float); the lock itself is
// packed with the history length in `history_aux` (`taa_history_alpha`, POST-23).
@group(1) @binding(10) var lock_history: texture_2d<f32>;
// The G-buffer's base colour and emitted light, while bit 3 of the flags is set (POST-38).
@group(1) @binding(11) var albedo_tex: texture_2d<f32>;
@group(1) @binding(12) var emissive_tex: texture_2d<f32>;

struct TaaOut {
    // Colour, then `taa_history_alpha` of the history length and the lock (1 when set, falling
    // by LOCK_DECAY a frame), which a compact colour history drops.
    @location(0) color: vec4<f32>,
    // `history_distance` of the closest depth, then `taa_history_alpha` again (`TAA_AUX`).
    @location(1) aux: vec2<f32>,
    // The motion the lock was set with. Under render scale, what the surface moved of its own
    // (`own_motion`), kept for every pixel and not only a locked one (POST-41).
    @location(2) lock_motion: vec2<f32>,
};

// A thin-feature lock lasts eight frames past the last ridge: long enough for the jitter to land
// on a feature a fifth of a render pixel wide again.
const LOCK_DECAY: f32 = 0.125;
// A lock ends when the pixel's motion differs from the motion it was set with by more than half
// an output pixel: the feature moved on, and a lock left behind would trail it.
const LOCK_MAX_DIVERGENCE: f32 = 0.5;
// Under render scale (POST-41): how far apart, in output pixels a frame, two surfaces' own motion
// is before one is taken to have moved off the other, and the most a surface that stands still
// shows. The history a moving thing leaves on the ground it uncovers was a trail for forty frames.
const OWN_MOTION_APART: f32 = 0.2;
const OWN_MOTION_STILL: f32 = 0.1;
// How far a pixel stands out from both its neighbours, as a share of the largest of the three, to
// be a thin feature of the surface (POST-38): in depth, base colour and emitted light.
const SURFACE_SHARE: vec3<f32> = vec3<f32>(0.002, 0.1, 0.1);

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// View distance of a reverse-Z depth; very large for the sky.
fn view_distance(d: f32) -> f32 {
    if (d <= 0.0) {
        return 1e30;
    }
    let near = u_view.params.x;
    let far = u_view.params.y;
    if (u_view.camera_pos.w == 0.0) {
        return near + (1.0 - d) * (far - near);
    }
    if (far == 0.0) {
        return near / d;
    }
    return near * far / (near + d * (far - near));
}

// The reverse-Z depth at a view distance.
fn device_depth(distance: f32) -> f32 {
    let near = u_view.params.x;
    let far = u_view.params.y;
    if (u_view.camera_pos.w == 0.0) {
        return 1.0 - (distance - near) / (far - near);
    }
    if (far == 0.0) {
        return near / distance;
    }
    return near * (far - distance) / (distance * (far - near));
}

// The depth history (`TAA_AUX`'s red, a half float, POST-22) holds the linear view distance,
// which half floats keep to 2^-11 of itself up to 65 km, not the device depth (which loses its precision
// near an orthographic camera and far from a perspective one). 0 is the sky; a surface is kept
// at least 1e-4 m so it never reads as sky, and past HISTORY_DISTANCE_MAX it reads as that.
const HISTORY_DISTANCE_MAX: f32 = 65504.0;

fn history_distance(d: f32) -> f32 {
    if (d <= 0.0) {
        return 0.0;
    }
    return clamp(view_distance(d), 1e-4, HISTORY_DISTANCE_MAX);
}

fn ndc_of(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
}

fn uv_of(ndc: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// Screen-UV motion of a point at `depth` that moves only with the camera.
fn camera_motion(uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let p = u_view.inv_view_proj * vec4<f32>(ndc_of(uv), depth, 1.0);
    let prev = u_view.prev_view_proj * p;
    if (abs(prev.w) < 1e-12) {
        return vec2<f32>(0.0);
    }
    return uv - uv_of(prev.xy / prev.w);
}

// The least half-width of the clip box in chroma (Co and Cg), as a share of the box's luma
// (POST-24). Where the 3x3 is all grey, or two colours that differ only in luma, the box is thin
// in chroma, and a history a few codes off in hue (a compact history's rounding, the Catmull-Rom
// lobes) scaled the whole of `h - centre`, luma too, down onto it: an edge pixel's luma fell to
// the box centre on one frame and grew back on the next. 1/16 is twice the floor that settled
// the masked card on lavapipe (1/32) and about five times a compact history's rounding of a grey.
const CLIP_CHROMA_FLOOR: f32 = 0.0625;

// Clips `h` toward the box centre until it is inside the box.
fn clip_aabb(h: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> vec3<f32> {
    let centre = 0.5 * (hi + lo);
    var extent = 0.5 * (hi - lo) + vec3<f32>(1e-6);
    let least = CLIP_CHROMA_FLOOR * max(centre.x, 0.0);
    extent = vec3<f32>(extent.x, max(extent.yz, vec2<f32>(least)));
    let v = h - centre;
    let unit = abs(v / extent);
    let m = max(unit.x, max(unit.y, unit.z));
    if (m > 1.0) {
        return centre + v / m;
    }
    return h;
}

// Catmull-Rom history sample from nine bilinear taps. `size` is the history's drawn size; in a
// history allocated larger (TAA at the render size under dynamic resolution, POST-18) `inset`
// keeps the taps inside the drawn rectangle and `scale` (drawn over allocated size) maps them
// into the texture.
fn sample_history(uv: vec2<f32>, size: vec2<f32>, scale: vec2<f32>, inset: bool) -> vec3<f32> {
    let pos = uv * size;
    let t1 = floor(pos - 0.5) + 0.5;
    let f = pos - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    var t0 = (t1 - 1.0) / size;
    var t3 = (t1 + 2.0) / size;
    var t12 = (t1 + w2 / w12) / size;
    if (inset) {
        let lo = 0.5 / size;
        let hi = vec2<f32>(1.0) - lo;
        t0 = clamp(t0, lo, hi) * scale;
        t3 = clamp(t3, lo, hi) * scale;
        t12 = clamp(t12, lo, hi) * scale;
    }
    var c = vec3<f32>(0.0);
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t0.x, t0.y), 0.0).rgb * w0.x * w0.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t12.x, t0.y), 0.0).rgb * w12.x * w0.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t3.x, t0.y), 0.0).rgb * w3.x * w0.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t0.x, t12.y), 0.0).rgb * w0.x * w12.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t12.x, t12.y), 0.0).rgb * w12.x * w12.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t3.x, t12.y), 0.0).rgb * w3.x * w12.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t0.x, t3.y), 0.0).rgb * w0.x * w3.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t12.x, t3.y), 0.0).rgb * w12.x * w3.y;
    c = c + textureSampleLevel(history_tex, lin, vec2<f32>(t3.x, t3.y), 0.0).rgb * w3.x * w3.y;
    return max(c, vec3<f32>(0.0));
}

// Whether the render pixel is brighter or darker than both its neighbours on an axis, by more
// than a quarter of its own luminance: a feature about one render pixel wide or less.
fn is_ridge(p: vec2<i32>, last: vec2<i32>) -> bool {
    let c = dot(hdr_finite(textureLoad(color_tex, p, 0).rgb), LUMA);
    let l = dot(hdr_finite(textureLoad(color_tex, clamp(p - vec2<i32>(1, 0), vec2<i32>(0), last), 0).rgb), LUMA);
    let r = dot(hdr_finite(textureLoad(color_tex, clamp(p + vec2<i32>(1, 0), vec2<i32>(0), last), 0).rgb), LUMA);
    let u = dot(hdr_finite(textureLoad(color_tex, clamp(p - vec2<i32>(0, 1), vec2<i32>(0), last), 0).rgb), LUMA);
    let d = dot(hdr_finite(textureLoad(color_tex, clamp(p + vec2<i32>(0, 1), vec2<i32>(0), last), 0).rgb), LUMA);
    let t = 0.25 * max(c, 1e-6);
    return (sign(c - l) == sign(c - r) && abs(c - l) > t && abs(c - r) > t)
        || (sign(c - u) == sign(c - d) && abs(c - u) > t && abs(c - d) > t);
}

// A pixel's depth, and the luminance of its base colour and of the light it emits.
fn surface_at(p: vec2<i32>, last: vec2<i32>) -> vec3<f32> {
    let q = clamp(p, vec2<i32>(0), last);
    return vec3<f32>(
        textureLoad(depth_tex, q, 0),
        dot(textureLoad(albedo_tex, q, 0).rgb, LUMA),
        dot(hdr_finite(textureLoad(emissive_tex, q, 0).rgb), LUMA),
    );
}

// Whether the surface at `c` itself stands out from both its neighbours `a` and `b` on an axis, the
// same way: in depth (over a plane one is nearer and one farther, and at an object's edge one is
// its own), in base colour or in emitted light.
fn surface_ridge(a: vec3<f32>, c: vec3<f32>, b: vec3<f32>) -> bool {
    let least = min(abs(c - a), abs(c - b));
    return any(((c - a) * (c - b) > vec3<f32>(0.0)) & (least > SURFACE_SHARE * max(c, max(a, b))));
}

// Whether a ridge in the lit colour is a thin feature of the surface, such as a wire or a painted
// line, and not of the light on it (POST-38). The motion vectors follow the surface, so a lock on
// a moving shadow's ragged edge would outlast the shadow and leave a trail of dots.
fn is_surface_feature(p: vec2<i32>, last: vec2<i32>) -> bool {
    if ((view_flags.flags.x & 8u) == 0u) {
        return true;
    }
    let c = surface_at(p, last);
    // No shadow falls on the sky, and the G-buffer does not hold its stars.
    if (c.x <= 0.0) {
        return true;
    }
    return surface_ridge(surface_at(p - vec2<i32>(1, 0), last), c, surface_at(p + vec2<i32>(1, 0), last))
        || surface_ridge(surface_at(p - vec2<i32>(0, 1), last), c, surface_at(p + vec2<i32>(0, 1), last));
}

// Weight of a sample `d` output pixels from where it is wanted: a Gaussian, a little wider than
// Blackman-Harris (2.29). At half scale only one frame in four lands near an output pixel, and
// with the narrower filter two pixels side by side on an edge met such different samples that the
// edge showed as a row of dots (POST-39).
const SAMPLE_FALLOFF: f32 = 1.5;
// What the weights of samples one output pixel apart sum to: pi / SAMPLE_FALLOFF.
const SAMPLE_AREA: f32 = 2.0943951;
fn sample_weight(d: vec2<f32>) -> f32 {
    return exp(-SAMPLE_FALLOFF * dot(d, d));
}

// A pixel just uncovered under render scale has one frame's samples, often of one bright speck
// that is really beside it, and showed as a single bright dot for some frames (POST-47). So its
// first frame leans on what is around it: a filter this much wider, counted as one near sample,
// which later frames outweigh. And until it holds this many near samples, a sample that stands
// alone among its 3x3 counts only in part.
const AROUND_WIDER: f32 = 2.0;
const AROUND_WEIGHT: f32 = 1.0;
const YOUNG_SAMPLES: f32 = 3.0;

// Whether a surface at view distance `found` (last frame's closest depth here) is in this frame's
// depth two render pixels from `p`, just outside the 3x3 (POST-24). The closest depth of a 3x3
// steps between two surfaces as the jitter moves a nearer surface's edge in and out of it; with
// the nearer surface still beside the 3x3 the history is not uncovered, and is kept and clipped.
// Under render scale (`scaled`) a nearer surface that moves otherwise than this pixel does has
// moved off it (POST-41): uncovered, however near it still is.
fn nearer_beside(p: vec2<i32>, last: vec2<i32>, found: f32, scaled: bool, motion: vec2<f32>) -> bool {
    for (var dy = -2; dy <= 2; dy = dy + 1) {
        for (var dx = -2; dx <= 2; dx = dx + 1) {
            if (abs(dx) < 2 && abs(dy) < 2) {
                continue;
            }
            let q = clamp(p + vec2<i32>(dx, dy), vec2<i32>(0), last);
            let distance = history_distance(textureLoad(depth_tex, q, 0));
            if (distance > 0.0 && abs(distance - found) <= params.taa.z * found + 0.01) {
                if (!scaled) {
                    return true;
                }
                let apart = (textureLoad(motion_tex, q, 0).xy - motion) * u_view.output.xy;
                if (length(apart) <= OWN_MOTION_APART) {
                    return true;
                }
            }
        }
    }
    return false;
}

struct Resolved {
    color: vec4<f32>,
    aux: vec2<f32>,
    lock_motion: vec2<f32>,
};

// Whether the point at `depth` behind `uv` is in a ball whose history the game dropped (POST-44).
fn is_dropped(uv: vec2<f32>, depth: f32, count: u32) -> bool {
    if (depth <= 0.0) {
        return false;
    }
    let p = u_view.inv_view_proj * vec4<f32>(ndc_of(uv), depth, 1.0);
    let at = p.xyz / p.w;
    for (var i = 0u; i < count; i = i + 1u) {
        let ball = params.drops[i];
        if (distance(at, ball.xyz) <= ball.w) {
            return true;
        }
    }
    return false;
}

// Runs at the output size. The colour, depth, motion and reactive inputs are at the render size
// (`u_view.viewport`), the history at the output size (`u_view.output`). Only the reconstruction
// filter is behind `scaled` (TAAU): the nearer-surface rule, the thin-feature lock and its
// release run at native resolution too (POST-14).
// Without `keep_lock` (`fs_taa_nolock`) no lock is read or written.
fn resolve(pos: vec4<f32>, scaled: bool, keep_lock: bool) -> Resolved {
    // Before a spatial upscaler TAA resolves at the render size, its history there too.
    let at_render = params.taa.w != 0.0;
    let out_size = select(u_view.output.xy, u_view.viewport.xy, at_render);
    let out_last = vec2<i32>(out_size) - vec2<i32>(1);
    // Last frame's drawn history: at the render size it is last frame's render rectangle of a
    // history allocated at the view's largest render scale (POST-18).
    let hist_size = select(u_view.output.xy, u_view.prev_viewport.xy, at_render);
    let hist_last = vec2<i32>(hist_size) - vec2<i32>(1);
    let hist_scale = select(vec2<f32>(1.0), u_view.prev_viewport.xy / u_view.alloc.xy, at_render);
    let size = u_view.viewport.xy;
    let last = vec2<i32>(size) - vec2<i32>(1);
    let uv = pos.xy / out_size;
    // Where this output pixel's centre is in render pixels, and the render pixel it falls in.
    let rp = uv * size;
    let p = clamp(vec2<i32>(rp), vec2<i32>(0), last);
    let ratio = select(u_view.output.zw, vec2<f32>(1.0), at_render);
    var filtered = vec3<f32>(0.0);
    var filter_sum = 0.0;
    var around = vec3<f32>(0.0);
    var around_sum = 0.0;
    // The brightest luma of the 3x3 and the next.
    var brightest = 0.0;
    var second = 0.0;
    let exposure = max(state.exposure, 1e-12);
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var lo = vec3<f32>(1e30);
    var hi = vec3<f32>(-1e30);
    var nearest = -1.0;
    var nearest_p = p;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let q = clamp(p + vec2<i32>(dx, dy), vec2<i32>(0), last);
            let raw = hdr_finite(textureLoad(color_tex, q, 0).rgb);
            if (scaled) {
                // Where the sample landed in the scene: the pixel centre less the jitter.
                // How far, in output pixels, from this output pixel's centre.
                let d = (vec2<f32>(q) + vec2<f32>(0.5) - u_view.jitter.xy - rp) / ratio;
                let w = sample_weight(d);
                filtered = filtered + raw * w;
                filter_sum = filter_sum + w;
                let wide = sample_weight(d / AROUND_WIDER);
                around = around + raw * wide;
                around_sum = around_sum + wide;
            }
            let c = to_ycocg(raw * exposure);
            m1 = m1 + c;
            m2 = m2 + c * c;
            lo = min(lo, c);
            hi = max(hi, c);
            second = max(second, min(c.x, brightest));
            brightest = max(brightest, c.x);
            let d = textureLoad(depth_tex, q, 0);
            if (d > nearest) {
                nearest = d;
                nearest_p = q;
            }
        }
    }
    let mean = m1 / 9.0;
    let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let gamma = params.taa.x;
    let box_lo = max(lo, mean - gamma * sigma);
    let box_hi = min(hi, mean + gamma * sigma);

    var current = hdr_finite(textureLoad(color_tex, p, 0).rgb);
    if (scaled) {
        current = filtered / max(filter_sum, 1e-6);
    }
    // The closest depth of the 3x3, here and in the stored history depth, so a jittered edge
    // does not flip between surfaces and read as a disocclusion every frame.
    let depth = nearest;
    var motion = textureLoad(motion_tex, nearest_p, 0).xy;
    if (nearest <= 0.0) {
        motion = camera_motion(uv, 0.0);
    }
    // What the surface moved of its own, less the camera's part, in screen UV. The lock history
    // holds last frame's while that was drawn under render scale too.
    var own_motion = vec2<f32>(0.0);
    if (scaled && nearest > 0.0) {
        own_motion = motion - camera_motion(uv, nearest);
    }
    let own_kept = scaled && any(u_view.prev_viewport.xy != u_view.output.xy);
    let prev_uv = uv - motion;
    var history = current;
    let steps = taa_history_step(params.taa.y);
    var hist_len = 0.0;
    var lock = 0.0;
    var lock_motion = vec2<f32>(0.0);
    // Where the reactive mask is set (particles, animated textures) the lock ends: the history
    // there is not the thin feature it was set for.
    var reactive = 0.0;
    if (view_flags.flags.z != 0u) {
        reactive = clamp(textureLoad(reactive_tex, p, 0).r, 0.0, 1.0);
    }
    let inside = all(prev_uv >= vec2<f32>(0.0)) && all(prev_uv <= vec2<f32>(1.0));
    if ((view_flags.flags.x & 1u) != 0u && inside) {
        let prev_p = clamp(vec2<i32>(prev_uv * hist_size), vec2<i32>(0), hist_last);
        // Last frame's view distance here (0 for the sky).
        let prev_aux = textureLoad(history_aux, prev_p, 0).rg;
        let prev_distance = prev_aux.r;
        let prev_alpha = prev_aux.g;
        // Last frame's lock counts only while its lock history is valid (bit 1 of the flags).
        let lock_valid = keep_lock && (view_flags.flags.x & 2u) != 0u;
        let prev_lock = select(0.0, taa_history_lock(prev_alpha), lock_valid);
        lock_motion = textureLoad(lock_history, prev_p, 0).xy;
        var stays = length((motion - lock_motion) * out_size) <= LOCK_MAX_DIVERGENCE;
        if (own_kept) {
            stays = length((own_motion - lock_motion) * out_size) <= OWN_MOTION_APART;
            if (depth > 0.0 && prev_distance > 0.0) {
                // The camera moves a surface at last frame's depth past this one.
                let there = camera_motion(uv, device_depth(prev_distance));
                let apart = (camera_motion(uv, depth) - there) * out_size;
                stays = stays && length(apart) <= LOCK_MAX_DIVERGENCE;
            }
        }
        let lock_live = prev_lock > 0.0 && reactive <= 0.0 && stays;
        lock = select(0.0, prev_lock, lock_live);
        var force_clip = false;
        // Where this surface was last frame, if it did not move: its depth then.
        var visible = (depth <= 0.0) == (prev_distance <= 0.0);
        if (visible && depth > 0.0) {
            let world = u_view.inv_view_proj * vec4<f32>(ndc_of(uv), depth, 1.0);
            let prev_clip = u_view.prev_view_proj * vec4<f32>(world.xyz / world.w, 1.0);
            // Clamped as the history stores it.
            let expected = clamp(
                view_distance(prev_clip.z / prev_clip.w),
                1e-4,
                HISTORY_DISTANCE_MAX,
            );
            let found = prev_distance;
            visible = abs(found - expected) <= params.taa.z * expected + 0.01;
            if (!visible) {
                if (lock_live && found < expected) {
                    // A locked thin feature in front that this frame's samples missed is not a
                    // disocclusion.
                    visible = true;
                } else if (found < expected && nearer_beside(p, last, found, scaled, motion)) {
                    // A nearer surface's jittered edge (an alpha-cut card's, POST-24) left the
                    // 3x3 but is still beside it: not a disocclusion. Dropping the history here
                    // showed the edge pixel's one aliased sample whenever the jitter moved it.
                    visible = true;
                    force_clip = true;
                } else if (found > expected) {
                    // Last frame saw something farther here: a surface moved in front, or a
                    // jittered sample hit a thin feature it missed last frame. Keep the history
                    // but clip it to this frame's neighbourhood, which holds the new surface. A
                    // reset here made thin features flicker and kept the history short in motion.
                    visible = true;
                    force_clip = true;
                }
            }
        }
        // Something that moved was drawn here last frame and what is here now stands still: just
        // uncovered, also where the two are too close for the depth test, such as a foot on the
        // ground (POST-41).
        if (own_kept && lock_valid && length(own_motion * out_size) < OWN_MOTION_STILL
            && length(lock_motion * out_size) > OWN_MOTION_APART) {
            visible = false;
        }
        // One thing was put in another's place: what either of them covers starts again.
        let drops = (view_flags.flags.x >> 4u) & 15u;
        if (drops != 0u && (is_dropped(uv, depth, drops)
            || (prev_distance > 0.0 && is_dropped(uv, device_depth(prev_distance), drops)))) {
            visible = false;
        }
        if (visible) {
            hist_len = taa_history_n(prev_alpha) / steps;
            let h = to_ycocg(sample_history(prev_uv, hist_size, hist_scale, at_render) * exposure);
            var clipped = clip_aabb(h, box_lo, box_hi);
            if (lock > 0.0 && !force_clip) {
                // A thin feature the jittered samples missed this frame keeps its history.
                clipped = h;
            }
            history = from_ycocg(clipped) / exposure;
        } else {
            lock = 0.0;
        }
    }
    // How much this frame's samples say about this output pixel: one frame's worth at native
    // resolution, and under render scale the sum of their weights, scaled so that a frame counts
    // the render scale on average (half at 0.5). The history length counts the same measure, so
    // the history is the weighted mean of every sample so far (POST-39). Counting each frame
    // whole kept the first frame's share large for good, and its far samples stayed as dots.
    let said = select(1.0, filter_sum / (SAMPLE_AREA * ratio.x), scaled);
    let n = min(hist_len + said, params.taa.y);
    if (scaled && hist_len <= 0.0) {
        let beside = around / max(around_sum, 1e-6);
        current = (filtered + AROUND_WEIGHT * beside) / (filter_sum + AROUND_WEIGHT);
    }
    let young = min(YOUNG_SAMPLES, params.taa.y);
    if (scaled && n < young) {
        let most = mix(second, brightest, n / young);
        current = current * min(1.0, most / max(to_ycocg(current * exposure).x, 1e-6));
    }
    var alpha = 1.0;
    if (hist_len > 0.0) {
        alpha = said / n;
    }
    alpha = max(alpha, reactive);
    // Anti-flicker: weight samples brighter than white down by their exposed luminance.
    let wc = alpha / (1.0 + max(dot(current * exposure, LUMA) - 1.0, 0.0));
    let wh = (1.0 - alpha) / (1.0 + max(dot(history * exposure, LUMA) - 1.0, 0.0));
    let blended = (current * wc + history * wh) / max(wc + wh, 1e-6);
    // A jittered sample lands on a feature thinner than a pixel only now and then, and the
    // frames between would clip it away. A ridge in this frame's samples locks the pixel's
    // history against clipping for a while, unless the reactive mask is set there.
    var next_lock = max(lock - LOCK_DECAY, 0.0);
    if (reactive <= 0.0 && is_ridge(p, last) && is_surface_feature(p, last)) {
        next_lock = 1.0;
        lock_motion = select(motion, own_motion, scaled);
    } else if (scaled && next_lock <= 0.0) {
        lock_motion = own_motion;
    }
    if (!keep_lock) {
        next_lock = 0.0;
    }
    var stored = max(blended, vec3<f32>(0.0));
    if ((view_flags.flags.x & 4u) != 0u) {
        stored = compact_round(stored);
    }
    // At least a step longer each frame, however far its samples were.
    let length = clamp(max(round(n * steps), hist_len * steps + 1.0), 1.0, params.taa.y * steps);
    let packed = taa_history_alpha(length, next_lock);
    var out: Resolved;
    out.color = vec4<f32>(stored, packed);
    out.aux = vec2<f32>(history_distance(depth), packed);
    out.lock_motion = lock_motion;
    return out;
}

// TAA and TAAU in one pipeline: the reconstruction filter runs when the view renders below its
// output size.
@fragment
fn fs_taa(@builtin(position) pos: vec4<f32>) -> TaaOut {
    let r = resolve(
        pos,
        params.taa.w == 0.0 && any(u_view.viewport.xy != u_view.output.xy),
        true,
    );
    var out: TaaOut;
    out.color = r.color;
    out.aux = r.aux;
    out.lock_motion = r.lock_motion;
    return out;
}

struct TaaOutNoLock {
    @location(0) color: vec4<f32>,
    @location(1) aux: vec2<f32>,
};

// Native TAA without the thin-feature lock (`r.post.taa_lock_native` off, POST-17): the lock
// history is the zero dummy and no lock is read, and none is written: the packed history length
// carries a lock of 0.
@fragment
fn fs_taa_nolock(@builtin(position) pos: vec4<f32>) -> TaaOutNoLock {
    let r = resolve(pos, false, false);
    var out: TaaOutNoLock;
    out.color = r.color;
    out.aux = r.aux;
    return out;
}
"#;

/// Bloom: 13-tap downsample (the first applies the threshold) and a 3x3 tent upsample.
pub const BLOOM_WGSL: &str = r#"
@group(1) @binding(0) var src_tex: texture_2d<f32>;
@group(1) @binding(1) var lin: sampler;
@group(1) @binding(2) var<storage, read> state: ExposureState;
@group(1) @binding(3) var<uniform> params: PostParams;

fn src_at(uv: vec2<f32>) -> vec3<f32> {
    return hdr_finite(textureSampleLevel(src_tex, lin, uv, 0.0).rgb);
}

fn downsample13(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    let a = src_at(uv + t * vec2<f32>(-2.0, -2.0));
    let b = src_at(uv + t * vec2<f32>(0.0, -2.0));
    let c = src_at(uv + t * vec2<f32>(2.0, -2.0));
    let d = src_at(uv + t * vec2<f32>(-2.0, 0.0));
    let e = src_at(uv);
    let f = src_at(uv + t * vec2<f32>(2.0, 0.0));
    let g = src_at(uv + t * vec2<f32>(-2.0, 2.0));
    let h = src_at(uv + t * vec2<f32>(0.0, 2.0));
    let i = src_at(uv + t * vec2<f32>(2.0, 2.0));
    let j = src_at(uv + t * vec2<f32>(-1.0, -1.0));
    let k = src_at(uv + t * vec2<f32>(1.0, -1.0));
    let l = src_at(uv + t * vec2<f32>(-1.0, 1.0));
    let m = src_at(uv + t * vec2<f32>(1.0, 1.0));
    return e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
}

fn target_uv(pos: vec4<f32>, size: vec2<f32>) -> vec2<f32> {
    return pos.xy / size;
}

// The bilinear upscale when TAA does not run under render scale: render size to output size.
@fragment
fn fs_upscale(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // Inside the render rectangle of a scene that may be allocated larger (POST-18).
    return vec4<f32>(src_at(render_uv(pos.xy / u_view.output.xy)), 0.0);
}

// The `nearest` upscale: the render pixel an output pixel's centre lies in, unfiltered.
@fragment
fn fs_upscale_nearest(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(hdr_finite(textureLoad(src_tex, render_texel(pos.xy * u_view.output.zw), 0).rgb), 0.0);
}

@fragment
fn fs_down_first(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let out_size = vec2<f32>(textureDimensions(src_tex)) * 0.5;
    return first_level(downsample13(pos.xy / max(floor(out_size), vec2<f32>(1.0))));
}

// The light bloom's first level, a quarter of the output on each axis (POST-36): a tent over 8 by 8
// source pixels, in 16 taps of 2 by 2, so a small highlight's glow holds as it moves. Each texel
// covers exactly 4 by 4 pixels, whatever the output's size, so every tap lies on a pixel corner; the
// last one to three pixels of a side 4 does not divide have no texel and repeat the edge.
@fragment
fn fs_down_first_light(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(src_tex));
    let uv = pos.xy * 4.0 / size;
    let at = array<f32, 4>(-3.0, -1.0, 1.0, 3.0);
    let weight = array<f32, 4>(0.125, 0.375, 0.375, 0.125);
    var c = vec3<f32>(0.0);
    for (var y = 0u; y < 4u; y = y + 1u) {
        for (var x = 0u; x < 4u; x = x + 1u) {
            c = c + src_at(uv + vec2<f32>(at[x], at[y]) / size) * (weight[x] * weight[y]);
        }
    }
    return first_level(c);
}

// The light bloom's first level blurred by four bilinear samples half a texel out, for the composite:
// drawn as it is, a tiny highlight's few texels show as a square.
@fragment
fn fs_soften(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    let uv = pos.xy * t;
    let h = 0.5 * t;
    let c = src_at(uv - h) + src_at(uv + h) + src_at(uv + vec2<f32>(h.x, -h.y))
        + src_at(uv + vec2<f32>(-h.x, h.y));
    return vec4<f32>(c * 0.25, 1.0);
}

fn first_level(blurred: vec3<f32>) -> vec4<f32> {
    var c = blurred;
    let threshold = params.bloom.x;
    if (threshold > 0.0) {
        // Soft knee on exposed luminance.
        let l = dot(c, LUMA) * max(state.exposure, 1e-12);
        let knee = max(threshold * params.bloom.y, 1e-5);
        let soft = clamp(l - threshold + knee, 0.0, 2.0 * knee);
        let contribution = max(soft * soft / (4.0 * knee), l - threshold) / max(l, 1e-6);
        c = c * max(contribution, 0.0);
    }
    // Into the chain's scale (POST-31).
    let chain = clamp(c * BLOOM_CHAIN_SCALE, vec3<f32>(-BLOOM_CHAIN_LARGEST), vec3<f32>(BLOOM_CHAIN_LARGEST));
    return vec4<f32>(chain, 1.0);
}

@fragment
fn fs_down(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let out_size = max(floor(vec2<f32>(textureDimensions(src_tex)) * 0.5), vec2<f32>(1.0));
    return vec4<f32>(downsample13(pos.xy / out_size), 1.0);
}

fn tent(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    var c = src_at(uv) * 4.0;
    c = c + (src_at(uv + vec2<f32>(-t.x, 0.0)) + src_at(uv + vec2<f32>(t.x, 0.0))
        + src_at(uv + vec2<f32>(0.0, -t.y)) + src_at(uv + vec2<f32>(0.0, t.y))) * 2.0;
    c = c + src_at(uv - t) + src_at(uv + t) + src_at(uv + vec2<f32>(-t.x, t.y))
        + src_at(uv + vec2<f32>(t.x, -t.y));
    return c / 16.0;
}

// Drawn with additive blending onto the next larger level.
@fragment
fn fs_up(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let out_size = vec2<f32>(textureDimensions(src_tex)) * 2.0;
    return vec4<f32>(tent(pos.xy / out_size), 0.0);
}
"#;

/// Bloom composite at full resolution: blends the scene toward the averaged chain (threshold
/// 0, energy-conserving) or adds the thresholded part.
pub const COMPOSITE_WGSL: &str = r#"
@group(1) @binding(0) var scene_tex: texture_2d<f32>;
@group(1) @binding(1) var src_tex: texture_2d<f32>;
@group(1) @binding(2) var lin: sampler;
@group(1) @binding(3) var<uniform> params: PostParams;
@group(1) @binding(4) var<uniform> view_flags: ViewFlags;

fn src_at(uv: vec2<f32>) -> vec3<f32> {
    return hdr_finite(textureSampleLevel(src_tex, lin, uv, 0.0).rgb);
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let scene = hdr_finite4(textureLoad(scene_tex, vec2<i32>(pos.xy), 0));
    let uv = pos.xy / u_view.output.xy;
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    var b = src_at(uv) * 4.0;
    b = b + (src_at(uv + vec2<f32>(-t.x, 0.0)) + src_at(uv + vec2<f32>(t.x, 0.0))
        + src_at(uv + vec2<f32>(0.0, -t.y)) + src_at(uv + vec2<f32>(0.0, t.y))) * 2.0;
    b = b + src_at(uv - t) + src_at(uv + t) + src_at(uv + vec2<f32>(-t.x, t.y))
        + src_at(uv + vec2<f32>(t.x, -t.y));
    return blend_bloom(scene, b / 16.0);
}

// Four bilinear samples of the chain a pixel, half a texel out (POST-36), each texel over the 4 by 4
// pixels it was made from.
@fragment
fn fs_composite_light(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let scene = hdr_finite4(textureLoad(scene_tex, vec2<i32>(pos.xy), 0));
    let size = vec2<f32>(textureDimensions(src_tex));
    let uv = pos.xy / (4.0 * size);
    let h = 0.5 / size;
    let b = src_at(uv - h) + src_at(uv + h) + src_at(uv + vec2<f32>(h.x, -h.y))
        + src_at(uv + vec2<f32>(-h.x, h.y));
    return blend_bloom(scene, b * 0.25);
}

fn blend_bloom(scene: vec4<f32>, b: vec3<f32>) -> vec4<f32> {
    // Out of the chain's scale (POST-31).
    let bloom = b / (BLOOM_CHAIN_SCALE * max(f32(view_flags.flags.w & 0xffu), 1.0));
    let intensity = params.bloom.z;
    var c = scene.rgb + bloom * intensity;
    if (params.bloom.x <= 0.0) {
        c = mix(scene.rgb, bloom, intensity);
    }
    return vec4<f32>(c, scene.a);
}
"#;

/// Exposure, the baked grade-and-tonemap LUT, and the output encoding.
pub const TONEMAP_WGSL: &str = r#"
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var lut_tex: texture_3d<f32>;
@group(1) @binding(2) var lin: sampler;
@group(1) @binding(3) var<storage, read> state: ExposureState;
@group(1) @binding(4) var<uniform> params: PostParams;

const LUT_MIN_EV: f32 = -10.0;
const LUT_MAX_EV: f32 = 6.5;

fn srgb_encode(x: vec3<f32>) -> vec3<f32> {
    let c = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn srgb_decode(x: vec3<f32>) -> vec3<f32> {
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

// The 4 by 4 ordered dither's threshold at a pixel, inside 0..1 (`color::dither_threshold`).
fn dither_threshold(p: vec2<u32>) -> f32 {
    let q = p & vec2<u32>(3u);
    let x = q.x ^ q.y;
    let m = ((x & 1u) << 3u) | ((q.y & 1u) << 2u) | (x & 2u) | (q.y >> 1u);
    return (f32(m) + 0.5) / 16.0;
}

// The exposed colour of one texel (edges repeat), squeezed into 0..1 by `x / (1 + x)` for
// sharpening (`access::sharpen_proxy`).
fn proxy_at(p: vec2<i32>, gain: f32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(color_tex));
    let q = clamp(p, vec2<i32>(0), size - vec2<i32>(1));
    let c = max(hdr_finite(textureLoad(color_tex, q, 0).rgb) * state.exposure * gain, vec3<f32>(0.0));
    return c / (vec3<f32>(1.0) + c);
}

// The PQ (SMPTE ST 2084) signal for a luminance in nits (`output::pq_encode`).
fn pq_encode(nits: vec3<f32>) -> vec3<f32> {
    let y = pow(clamp(nits / 10000.0, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(0.15930176));
    return pow((vec3<f32>(0.8359375) + 18.851563 * y) / (vec3<f32>(1.0) + 18.6875 * y), vec3<f32>(78.84375));
}

// The grain's noise for a pixel and a frame, in -1..1 (`effects::grain_noise`).
fn grain_noise(p: vec2<u32>, frame: u32) -> f32 {
    var h = (p.x * 0x9E3779B1u) ^ (p.y * 0x85EBCA77u) ^ (frame * 0xC2B2AE3Du);
    h = h ^ (h >> 15u);
    h = h * 0x2C1B3C6Du;
    h = h ^ (h >> 12u);
    h = h * 0x297A2D39u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 8388608.0 - 1.0;
}

// The graded colour of a proxy value, in linear display values: the one LUT read a pixel.
fn grade_proxy(y: vec3<f32>) -> vec3<f32> {
    let c = max(y / max(vec3<f32>(1.0) - y, vec3<f32>(1e-6)), vec3<f32>(1e-10));
    let enc = clamp((log2(c / 0.18) - LUT_MIN_EV) / (LUT_MAX_EV - LUT_MIN_EV), vec3<f32>(0.0), vec3<f32>(1.0));
    return textureSampleLevel(lut_tex, lin, enc * params.tone.x + params.tone.y, 0.0).rgb;
}

// The range step after the colour-vision filter (`access::fit_range`): below 0, mix towards the
// colour's Rec.709 luminance until the least channel is 0; above 1, scale by 1 over the largest.
fn fit_range(c: vec3<f32>) -> vec3<f32> {
    var out = c;
    let lo = min(out.r, min(out.g, out.b));
    if (lo < 0.0) {
        let l = dot(out, LUMA);
        if (l <= 0.0) {
            return vec3<f32>(0.0);
        }
        out = out + (vec3<f32>(l) - out) * (-lo / (l - lo));
    }
    let hi = max(out.r, max(out.g, out.b));
    if (hi > 1.0) {
        out = out / hi;
    }
    return max(out, vec3<f32>(0.0));
}

@fragment
fn fs_tonemap(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let texel = hdr_finite4(textureLoad(color_tex, p, 0));
    var gain = 1.0;
    if (params.access.y > 0.0 && state.flash_gain > 0.0) {
        gain = state.flash_gain;
    }
    var y = proxy_at(p, gain);
    // Contrast-adaptive sharpening before the grade (`access::cas_sharpen_hdr`), on the proxy.
    let strength = params.access.x;
    if (strength > 0.0) {
        let n = proxy_at(p + vec2<i32>(0, -1), gain);
        let s = proxy_at(p + vec2<i32>(0, 1), gain);
        let e = proxy_at(p + vec2<i32>(1, 0), gain);
        let w = proxy_at(p + vec2<i32>(-1, 0), gain);
        let mn = min(y, min(min(n, s), min(e, w)));
        let mx = max(y, max(max(n, s), max(e, w)));
        let amp = sqrt(clamp(min(mn, vec3<f32>(1.0) - mx) / max(mx, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
        let wgt = amp * (-1.0 / mix(8.0, 5.0, clamp(strength, 0.0, 1.0)));
        y = clamp((y + wgt * (n + s + e + w)) / (vec3<f32>(1.0) + 4.0 * wgt), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    var out = grade_proxy(y);
    // The colour-vision correction and simulation, one matrix per simulation plane, then the
    // hue-preserving range step (`access::ColorFilter::apply`).
    if (params.access.z > 0.5) {
        let sep = vec3<f32>(params.filter0.w, params.filter1.w, params.filter2.w);
        var f = vec3<f32>(
            dot(params.filter0.xyz, out),
            dot(params.filter1.xyz, out),
            dot(params.filter2.xyz, out),
        );
        if (dot(sep, out) < 0.0) {
            f = vec3<f32>(
                dot(params.filter3.xyz, out),
                dot(params.filter4.xyz, out),
                dot(params.filter5.xyz, out),
            );
        }
        out = fit_range(f);
    }
    // Film grain (`effects::apply_grain`): strongest in the midtones, none at black or white.
    if (params.lens0.w > 0.0) {
        let l = clamp(dot(out, LUMA), 0.0, 1.0);
        let n = grain_noise(vec2<u32>(pos.xy), u32(params.fx.z));
        out = clamp(out + vec3<f32>(n * params.lens0.w * 2.0 * sqrt(l * (1.0 - l))), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    // Fewer colours (`color::ColorLimit::apply`): even steps of the encoded colour, dithered.
    if (params.hdr.z > 0.0) {
        var at = vec2<u32>(pos.xy);
        if (params.fx.w > 0.5) {
            at = vec2<u32>(render_texel(pos.xy * u_view.output.zw));
        }
        let shift = 0.5 + (dither_threshold(at) - 0.5) * params.hdr.w;
        out = srgb_decode(floor(srgb_encode(out) * params.hdr.z + shift) / params.hdr.z);
    }
    if (params.tone.w == 1.0) {
        // The history length, decoded from TAA's packed alpha (`taa_history_alpha`). TAA keeps a
        // colour history with an alpha while this view is on (POST-23).
        out = vec3<f32>(clamp(taa_history_n(texel.a) / (taa_history_step(params.taa.y) * max(params.taa.y, 1.0)), 0.0, 1.0));
    }
    // The output transform (`output::HdrOutput::encode`).
    if (params.tone.z > 1.5) {
        // HDR: the graded image at paper white, its highlights expanded to the peak.
        let m = max(out.r, max(out.g, out.b));
        let m2 = m * m;
        let nits = out * (1.0 + (params.hdr.y - 1.0) * m2 * m2) * params.hdr.x;
        if (params.tone.z > 2.5) {
            out = pq_encode(vec3<f32>(
                dot(vec3<f32>(0.6274039, 0.329283, 0.04331306), nits),
                dot(vec3<f32>(0.06909729, 0.9195404, 0.01136232), nits),
                dot(vec3<f32>(0.01639144, 0.08801331, 0.8955953), nits),
            ));
        } else {
            out = nits / 80.0;
        }
    } else if (params.tone.z > 0.5) {
        out = srgb_encode(out);
    }
    return vec4<f32>(out, 1.0);
}
"#;

/// View distance and camera reprojection for the depth of field and motion blur passes. TAA
/// carries its own copies, so its source is unchanged.
pub const DEPTH_WGSL: &str = r#"
// View distance of a reverse-Z depth; very large for the sky.
fn view_distance(d: f32) -> f32 {
    if (d <= 0.0) {
        return 1e30;
    }
    let near = u_view.params.x;
    let far = u_view.params.y;
    if (u_view.camera_pos.w == 0.0) {
        return near + (1.0 - d) * (far - near);
    }
    if (far == 0.0) {
        return near / d;
    }
    return near * far / (near + d * (far - near));
}

fn ndc_of(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
}

fn uv_of(ndc: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// Screen-UV motion of a point at `depth` that moves only with the camera.
fn camera_motion(uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let p = u_view.inv_view_proj * vec4<f32>(ndc_of(uv), depth, 1.0);
    let prev = u_view.prev_view_proj * p;
    if (abs(prev.w) < 1e-12) {
        return vec2<f32>(0.0);
    }
    return uv - uv_of(prev.xy / prev.w);
}
"#;

/// Depth of field: a half-resolution prefilter that keeps the nearest circle of confusion, a
/// ring gather in which a sample only counts where its own circle reaches, and a composite
/// over the sharp image. Circles of confusion are signed diameters in output pixels: negative
/// in front of the focus plane.
pub const DOF_WGSL: &str = r#"
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_depth_2d;
@group(1) @binding(2) var blur_tex: texture_2d<f32>;
@group(1) @binding(3) var lin: sampler;
@group(1) @binding(4) var<uniform> params: PostParams;

const TAU: f32 = 6.2831853;

// The signed circle of confusion at `uv`, as a diameter in output pixels
// (`DofSettings::coc` times the view height).
fn coc_px(uv: vec2<f32>) -> f32 {
    // The render size: the depth may be allocated larger (POST-18).
    let size = vec2<i32>(u_view.viewport.xy);
    let p = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    let d = view_distance(textureLoad(depth_tex, p, 0));
    let c = params.dof.y * (d - params.dof.x) / max(d, 1e-4);
    return clamp(c, -params.dof.z, params.dof.z) * u_view.output.y;
}

// Half resolution: the mean of the four texels, with the circle of confusion of the nearest of
// them, so a sharp foreground texel keeps its half-resolution texel sharp.
@fragment
fn fs_dof_prefilter(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let full = vec2<f32>(textureDimensions(color_tex));
    let half_size = max(floor(full * 0.5), vec2<f32>(1.0));
    let uv = pos.xy / half_size;
    let t = 0.5 / full;
    var color = vec3<f32>(0.0);
    var coc = 1e30;
    for (var i = 0; i < 4; i = i + 1) {
        let o = vec2<f32>(f32(i & 1) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0) * t;
        color = color + hdr_finite(textureSampleLevel(color_tex, lin, uv + o, 0.0).rgb) * 0.25;
        coc = min(coc, coc_px(uv + o));
    }
    return vec4<f32>(color, coc);
}

// The gather, at half resolution over the prefiltered image. Radii are in output pixels.
@fragment
fn fs_dof_blur(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(color_tex));
    let t = 1.0 / size;
    let uv = pos.xy / size;
    let centre = hdr_finite4(textureSampleLevel(color_tex, lin, uv, 0.0));
    let coc_c = centre.a;
    let max_r = 0.5 * params.dof.z * u_view.output.y;
    // How far this pixel gathers: its own blur radius, or that of a nearer, blurrier neighbour
    // whose circle reaches it (a blurred foreground spreads over a sharp background).
    var reach = abs(coc_c) * 0.5;
    for (var i = 0; i < 16; i = i + 1) {
        let r = max_r * select(0.4, 0.8, i >= 8);
        let a = (f32(i) + select(0.0, 0.5, i >= 8)) * TAU / 8.0;
        let s = hdr_finite4(textureSampleLevel(color_tex, lin, uv + vec2<f32>(cos(a), sin(a)) * r * 0.5 * t, 0.0));
        let rs = abs(s.a) * 0.5;
        if (s.a < coc_c && rs >= r * 0.9) {
            reach = max(reach, rs);
        }
    }
    if (reach < 0.5) {
        return vec4<f32>(centre.rgb, abs(coc_c));
    }
    let rings = max(i32(params.dof.w), 1);
    let luma_c = dot(centre.rgb, LUMA) + 1e-4;
    var sum = centre.rgb;
    var coc_sum = abs(coc_c);
    var weight = 1.0;
    for (var ring = 1; ring <= rings; ring = ring + 1) {
        let r = reach * f32(ring) / f32(rings);
        let n = 8 * ring;
        for (var k = 0; k < n; k = k + 1) {
            let a = (f32(k) + 0.5 * f32(ring & 1)) * TAU / f32(n);
            let s = hdr_finite4(textureSampleLevel(color_tex, lin, uv + vec2<f32>(cos(a), sin(a)) * r * 0.5 * t, 0.0));
            var rs = abs(s.a) * 0.5;
            // A sample behind this pixel blurs no further than this pixel does, so a blurred
            // background never spreads over a sharp foreground. Behind a blurred foreground it
            // shows through the foreground's own circle, so the foreground's edge is soft on
            // both sides.
            if (s.a > coc_c) {
                rs = select(min(rs, abs(coc_c) * 0.5), abs(coc_c) * 0.5, coc_c < 0.0);
            }
            // Counts where the sample's own circle reaches this pixel.
            var w = clamp(rs - r + 1.0, 0.0, 1.0);
            // Bokeh: a sample brighter than the centre weighs more, so highlights keep a disc.
            w = w * (1.0 + params.fx.x * clamp(dot(s.rgb, LUMA) / luma_c - 1.0, 0.0, 4.0));
            sum = sum + s.rgb * w;
            coc_sum = coc_sum + abs(s.a) * w;
            weight = weight + w;
        }
    }
    return vec4<f32>(sum / weight, coc_sum / weight);
}

// Full resolution: the sharp image where the circle of confusion is under a pixel, the gather
// where it is over two.
@fragment
fn fs_dof_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let sharp = hdr_finite4(textureLoad(color_tex, vec2<i32>(pos.xy), 0));
    let uv = pos.xy / u_view.output.xy;
    let blur = hdr_finite4(textureSampleLevel(blur_tex, lin, uv, 0.0));
    let radius = max(abs(coc_px(uv)), blur.a) * 0.5;
    return vec4<f32>(mix(sharp.rgb, blur.rgb, smoothstep(0.5, 2.0, radius)), sharp.a);
}
"#;

/// Motion blur after McGuire et al. 2012: each pixel's blur vector in output pixels, the longest
/// vector of each 16 pixel tile, the longest of each tile's neighbours, then a gather along it
/// that weighs each tap by depth order and by whether the tap's or the pixel's own blur
/// reaches.
pub const MOTION_BLUR_WGSL: &str = r#"
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_depth_2d;
// The G-buffer motion (velocity pass), the per-pixel blur vectors (tile and gather passes) or
// the tile maxima (neighbour pass).
@group(1) @binding(2) var vector_tex: texture_2d<f32>;
@group(1) @binding(3) var tile_tex: texture_2d<f32>;
@group(1) @binding(4) var lin: sampler;
@group(1) @binding(5) var<uniform> params: PostParams;

const TILE: i32 = 16;

// The blur vector of a pixel, in output pixels either side of it: half its motion while the
// shutter is open, with the camera's and objects' shares scaled, capped in length.
@fragment
fn fs_mblur_velocity(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / u_view.output.xy;
    let size = vec2<i32>(textureDimensions(vector_tex));
    let p = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    let depth = textureLoad(depth_tex, p, 0);
    let camera = camera_motion(uv, depth);
    var total = textureLoad(vector_tex, p, 0).xy;
    if (depth <= 0.0) {
        total = camera;
    }
    let motion = (total - camera) * params.fx.y + camera * params.mblur.z;
    var v = motion * u_view.output.xy * params.mblur.x;
    let len = length(v);
    let cap = params.mblur.y * u_view.output.y;
    if (len > cap) {
        v = v * (cap / len);
    }
    return vec4<f32>(v, 0.0, 0.0);
}

@fragment
fn fs_mblur_tiles(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(vector_tex)) - vec2<i32>(1);
    let base = vec2<i32>(pos.xy) * TILE;
    var best = vec2<f32>(0.0);
    var best_len = 0.0;
    for (var y = 0; y < TILE; y = y + 1) {
        for (var x = 0; x < TILE; x = x + 1) {
            let v = textureLoad(vector_tex, min(base + vec2<i32>(x, y), last), 0).xy;
            let l = dot(v, v);
            if (l > best_len) {
                best_len = l;
                best = v;
            }
        }
    }
    return vec4<f32>(best, 0.0, 0.0);
}

@fragment
fn fs_mblur_neighbors(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(vector_tex)) - vec2<i32>(1);
    let p = vec2<i32>(pos.xy);
    var best = vec2<f32>(0.0);
    var best_len = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let v = textureLoad(vector_tex, clamp(p + vec2<i32>(x, y), vec2<i32>(0), last), 0).xy;
            let l = dot(v, v);
            if (l > best_len) {
                best_len = l;
                best = v;
            }
        }
    }
    return vec4<f32>(best, 0.0, 0.0);
}

fn distance_at(q: vec2<f32>) -> f32 {
    // The render size: the depth may be allocated larger (POST-18).
    let size = vec2<i32>(u_view.viewport.xy);
    let uv = q / u_view.output.xy;
    let p = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    return view_distance(textureLoad(depth_tex, p, 0));
}

// 1 when `a` is nearer than `b` or level with it, falling to 0 as it drops behind.
fn in_front(a: f32, b: f32) -> f32 {
    return clamp(1.0 - (a - b) / (0.05 * min(a, b) + 0.01), 0.0, 1.0);
}

fn cone(d: f32, v: f32) -> f32 {
    return clamp(1.0 - d / max(v, 1e-3), 0.0, 1.0);
}

fn cylinder(d: f32, v: f32) -> f32 {
    return 1.0 - smoothstep(0.95 * v, 1.05 * v, d);
}

// Interleaved gradient noise: a fixed offset per pixel that hides the tap spacing.
fn tap_offset(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(0.06711056 * p.x + 0.00583715 * p.y)) - 0.5;
}

@fragment
fn fs_mblur(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let centre = hdr_finite4(textureLoad(color_tex, p, 0));
    let tiles = vec2<i32>(textureDimensions(tile_tex));
    let longest = textureLoad(tile_tex, clamp(p / TILE, vec2<i32>(0), tiles - vec2<i32>(1)), 0).xy;
    if (dot(longest, longest) < 0.25) {
        return centre;
    }
    let size = vec2<f32>(textureDimensions(color_tex));
    let last = vec2<i32>(size) - vec2<i32>(1);
    let own = length(textureLoad(vector_tex, p, 0).xy);
    let z = distance_at(pos.xy);
    let n = max(i32(params.mblur.w), 1);
    let offset = tap_offset(pos.xy);
    var weight = 1.0 / max(own, 1.0);
    var sum = centre.rgb * weight;
    for (var i = 0; i < n; i = i + 1) {
        let t = mix(-1.0, 1.0, (f32(i) + 0.5 + offset) / f32(n));
        let q = pos.xy + longest * t;
        let qi = clamp(vec2<i32>(q), vec2<i32>(0), last);
        let theirs = length(textureLoad(vector_tex, qi, 0).xy);
        let zs = distance_at(q);
        let d = length(q - pos.xy);
        // A nearer tap blurs over this pixel by its own motion; a farther one shows through
        // this pixel's own blur; two that both reach count twice.
        let w = in_front(zs, z) * cone(d, theirs) + in_front(z, zs) * cone(d, own)
            + cylinder(d, theirs) * cylinder(d, own) * 2.0;
        sum = sum + hdr_finite(textureSampleLevel(color_tex, lin, q / size, 0.0).rgb) * w;
        weight = weight + w;
    }
    return vec4<f32>(sum / weight, centre.a);
}
"#;

/// Lens effects on the HDR image after bloom: chromatic aberration, flare ghosts and lens dirt
/// from the blurred bright image, and the vignette (`LensSettings` has the CPU references).
pub const LENS_WGSL: &str = r#"
@group(1) @binding(0) var color_tex: texture_2d<f32>;
// A blurred copy of the image from the bloom chain, for the flare and the dirt.
@group(1) @binding(1) var bright_tex: texture_2d<f32>;
@group(1) @binding(2) var dirt_tex: texture_2d<f32>;
@group(1) @binding(3) var lin: sampler;
@group(1) @binding(4) var<storage, read> state: ExposureState;
@group(1) @binding(5) var<uniform> params: PostParams;
@group(1) @binding(6) var<uniform> view_flags: ViewFlags;

// The part of the blurred image whose exposed luminance is over the flare threshold.
fn bright_at(uv: vec2<f32>) -> vec3<f32> {
    // The chain's quarter-size level holds the sum of itself and the levels below it.
    let levels = max(f32(view_flags.flags.w >> 8u), 1.0);
    // Out of the chain's scale (POST-31).
    let s = hdr_finite(textureSampleLevel(bright_tex, lin, uv, 0.0).rgb) / (levels * BLOOM_CHAIN_SCALE);
    let l = dot(s, LUMA) * max(state.exposure, 1e-12);
    return s * (max(l - params.lens1.y, 0.0) / max(l, 1e-6));
}

@fragment
fn fs_lens(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / u_view.output.xy;
    let centre = hdr_finite4(textureLoad(color_tex, vec2<i32>(pos.xy), 0));
    var c = centre.rgb;
    let from_centre = uv - vec2<f32>(0.5);
    if (params.lens0.x > 0.0) {
        let o = from_centre * params.lens0.x * 2.0;
        c.r = hdr_finite(textureSampleLevel(color_tex, lin, uv - o, 0.0).rgb).r;
        c.b = hdr_finite(textureSampleLevel(color_tex, lin, uv + o, 0.0).rgb).b;
    }
    if (params.lens1.x > 0.0) {
        var scales = array<f32, 4>(1.0, 0.55, 1.6, 0.3);
        let ghosts = clamp(i32(params.lens1.w), 1, 4);
        var flare = vec3<f32>(0.0);
        for (var i = 0; i < ghosts; i = i + 1) {
            let g = vec2<f32>(0.5) - from_centre * scales[i];
            // A ghost fades toward the edge of the image it reads, so none pops in.
            let fade = clamp(1.0 - length(g - vec2<f32>(0.5)) * 2.0, 0.0, 1.0);
            flare = flare + bright_at(g) * fade * fade;
        }
        c = c + flare * params.lens1.x;
    }
    if (params.lens1.z > 0.0) {
        let mask = textureSampleLevel(dirt_tex, lin, uv, 0.0).r;
        c = c + bright_at(uv) * mask * params.lens1.z;
    }
    if (params.lens0.y > 0.0) {
        let n = from_centre * 2.0;
        let r = min(sqrt(dot(n, n) * 0.5), 1.0);
        c = c * (1.0 - params.lens0.y * pow(r, params.lens0.z));
    }
    return vec4<f32>(c, centre.a);
}
"#;

/// The grade baked on the GPU (POST-08): one compute dispatch writes the whole grading LUT, so a
/// grade that changes every frame (a post volume blend) costs no CPU bake and no upload. It is
/// `color::grade_color` in WGSL; the CPU bake stays as its reference.
pub const LUT_BAKE_WGSL: &str = r#"
struct GradeParams {
    // White balance gains, contrast.
    gains: vec4<f32>,
    // Lift per channel (the shared lift added in), saturation.
    lift: vec4<f32>,
    // One over gamma per channel (the shared gamma multiplied in), authored LUT weight.
    inv_gamma: vec4<f32>,
    // Gain per channel (the shared gain multiplied in), tonemapper (0 AgX, 1 ACES, 2 Neutral).
    gain: vec4<f32>,
    // The authored LUT's domain minimum, its size in texels.
    lut_min: vec4<f32>,
    // One over the authored LUT's domain range, where it applies (0 none, 1 display, 2 log).
    lut_inv_range: vec4<f32>,
    // Working space (0 Rec. 709, 1 Rec. 2020), texels a side of the baked LUT, 0, 0.
    misc: vec4<f32>,
};
@group(0) @binding(0) var out_lut: texture_storage_3d<rgba16float, write>;
@group(0) @binding(1) var look_lut: texture_3d<f32>;
@group(0) @binding(2) var lin: sampler;
@group(0) @binding(3) var<uniform> grade: GradeParams;

const MIDDLE_GREY: f32 = 0.18;
const LUT_MIN_EV: f32 = -10.0;
const LUT_MAX_EV: f32 = 6.5;
const LUMA_709: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const LUMA_2020: vec3<f32> = vec3<f32>(0.2627, 0.6780, 0.0593);

fn shaper_encode(x: vec3<f32>) -> vec3<f32> {
    let ev = log2(max(x, vec3<f32>(1e-10)) / MIDDLE_GREY);
    return clamp((ev - LUT_MIN_EV) / (LUT_MAX_EV - LUT_MIN_EV), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn shaper_decode(u: vec3<f32>) -> vec3<f32> {
    return MIDDLE_GREY * exp2(LUT_MIN_EV + clamp(u, vec3<f32>(0.0), vec3<f32>(1.0)) * (LUT_MAX_EV - LUT_MIN_EV));
}

// A matrix given by its rows, times a vector.
fn rows(r0: vec3<f32>, r1: vec3<f32>, r2: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(r0, v), dot(r1, v), dot(r2, v));
}

fn to_rec2020(c: vec3<f32>) -> vec3<f32> {
    return rows(
        vec3<f32>(0.6274039, 0.329283, 0.04331306),
        vec3<f32>(0.06909729, 0.9195404, 0.01136232),
        vec3<f32>(0.01639144, 0.08801331, 0.8955953),
        c,
    );
}

fn to_rec709(c: vec3<f32>) -> vec3<f32> {
    return rows(
        vec3<f32>(1.660491, -0.5876411, -0.07284986),
        vec3<f32>(-0.1245505, 1.1329, -0.00834942),
        vec3<f32>(-0.01815076, -0.1005789, 1.1187297),
        c,
    );
}

fn agx(c: vec3<f32>) -> vec3<f32> {
    let v = rows(
        vec3<f32>(0.84247906, 0.0784336, 0.079223745),
        vec3<f32>(0.042328242, 0.8784686, 0.07916613),
        vec3<f32>(0.042375655, 0.0784336, 0.879143),
        max(c, vec3<f32>(0.0)),
    );
    let t = shaper_encode(v);
    let t2 = t * t;
    let t4 = t2 * t2;
    let s = 15.5 * t4 * t2 - 40.14 * t4 * t + 31.96 * t4 - 6.868 * t2 * t + 0.4298 * t2
        + 0.1191 * t - vec3<f32>(0.00232);
    let o = rows(
        vec3<f32>(1.196879, -0.09802088, -0.09902974),
        vec3<f32>(-0.05289685, 1.1519031, -0.09896118),
        vec3<f32>(-0.052971635, -0.09804345, 1.1510737),
        s,
    );
    return min(pow(max(o, vec3<f32>(0.0)), vec3<f32>(2.2)), vec3<f32>(1.0));
}

fn aces_fitted(c: vec3<f32>) -> vec3<f32> {
    let v = rows(
        vec3<f32>(0.59719, 0.35458, 0.04823),
        vec3<f32>(0.076, 0.90834, 0.01566),
        vec3<f32>(0.0284, 0.13383, 0.83777),
        max(c, vec3<f32>(0.0)),
    );
    let f = (v * (v + vec3<f32>(0.0245786)) - vec3<f32>(0.000090537))
        / (v * (0.983729 * v + vec3<f32>(0.432951)) + vec3<f32>(0.238081));
    return clamp(
        rows(
            vec3<f32>(1.60475, -0.53108, -0.07367),
            vec3<f32>(-0.10208, 1.10813, -0.00605),
            vec3<f32>(-0.00327, -0.07276, 1.07602),
            f,
        ),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

fn pbr_neutral(color: vec3<f32>) -> vec3<f32> {
    let start = 0.8 - 0.04;
    let desaturation = 0.15;
    var c = max(color, vec3<f32>(0.0));
    let x = min(c.r, min(c.g, c.b));
    var offset = 0.04;
    if (x < 0.08) {
        offset = x - 6.25 * x * x;
    }
    c = c - vec3<f32>(offset);
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start) {
        return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    c = c * (new_peak / peak);
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return clamp(c + (vec3<f32>(new_peak) - c) * g, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_encode(x: vec3<f32>) -> vec3<f32> {
    let c = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn srgb_decode(x: vec3<f32>) -> vec3<f32> {
    let c = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// The authored LUT at `c` in its domain, trilinear between texel centres.
fn look(c: vec3<f32>) -> vec3<f32> {
    let n = grade.lut_min.w;
    let coord = clamp((c - grade.lut_min.xyz) * grade.lut_inv_range.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
    return textureSampleLevel(look_lut, lin, (coord * (n - 1.0) + vec3<f32>(0.5)) / n, 0.0).rgb;
}

fn grade_color(exposed: vec3<f32>) -> vec3<f32> {
    var c = max(exposed * grade.gains.xyz, vec3<f32>(0.0));
    let wide = grade.misc.x > 0.5;
    var luma = LUMA_709;
    if (wide) {
        c = max(to_rec2020(c), vec3<f32>(0.0));
        luma = LUMA_2020;
    }
    let contrast = grade.gains.w;
    if (contrast != 1.0) {
        c = MIDDLE_GREY * pow(max(c / MIDDLE_GREY, vec3<f32>(0.0)), vec3<f32>(max(contrast, 0.0)));
    }
    let saturation = grade.lift.w;
    if (saturation != 1.0) {
        let l = dot(c, luma);
        c = vec3<f32>(l) + (c - vec3<f32>(l)) * max(saturation, 0.0);
        if (!wide) {
            c = max(c, vec3<f32>(0.0));
        }
    }
    let weight = clamp(grade.inv_gamma.w, 0.0, 1.0);
    let space = grade.lut_inv_range.w;
    if (space > 1.5) {
        // A log LUT: scene light in, scene light out, both through the shaper.
        let enc = shaper_encode(c);
        c = shaper_decode(mix(enc, look(enc), weight));
    }
    if (wide) {
        // `color::fit_rec709`: back to the gamut's edge along the colour's own hue.
        c = to_rec709(c);
        let low = min(c.r, min(c.g, c.b));
        if (low < 0.0) {
            let l = max(dot(c, LUMA_709), 0.0);
            c = max(vec3<f32>(l) + (c - vec3<f32>(l)) * (l / (l - low)), vec3<f32>(0.0));
        }
    }
    var display = agx(c);
    let tonemapper = grade.gain.w;
    if (tonemapper > 1.5) {
        display = pbr_neutral(c);
    } else if (tonemapper > 0.5) {
        display = aces_fitted(c);
    }
    var enc = clamp(srgb_encode(display) + grade.lift.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
    enc = clamp(pow(enc, grade.inv_gamma.xyz) * grade.gain.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
    if (space > 0.5 && space < 1.5) {
        enc = clamp(mix(enc, look(enc), weight), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return srgb_decode(enc);
}

@compute @workgroup_size(4, 4, 4)
fn cs_bake(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = u32(grade.misc.y);
    if (id.x >= n || id.y >= n || id.z >= n) {
        return;
    }
    let u = vec3<f32>(id) / f32(n - 1u);
    textureStore(out_lut, vec3<i32>(id), vec4<f32>(grade_color(shaper_decode(u)), 1.0));
}
"#;

/// Group 2 of `post.marks` (POST-48): the ids, the depth, the motion, last frame's marks (one empty
/// texel when there are none) and a linear sampler. After `VIEW_WGSL`, `SCENE_WGSL` and
/// `USER_FLAGS_WGSL`.
pub const MARKS_WGSL: &str = r#"
@group(2) @binding(0) var ids_tex: texture_2d<u32>;
@group(2) @binding(1) var depth_tex: texture_depth_2d;
@group(2) @binding(2) var motion_tex: texture_2d<f32>;
@group(2) @binding(3) var history_tex: texture_2d<f32>;
@group(2) @binding(4) var lin: sampler;

// The marks are the mean of at most this many frames, twice the longest run of camera nudges.
const MARKS_FRAMES: f32 = 64.0;

@fragment
fn fs_marks(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / u_view.output.xy;
    let last = vec2<i32>(u_view.viewport.xy) - vec2<i32>(1);
    let middle = vec2<i32>(floor(uv * u_view.viewport.xy + u_view.jitter.xy));
    var now = vec3<f32>(0.0);
    var sum = 0.0;
    var least = vec3<f32>(1.0);
    var most = vec3<f32>(0.0);
    var nearest = -1.0;
    var nearest_px = clamp(middle, vec2<i32>(0), last);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let px = clamp(middle + vec2<i32>(x, y), vec2<i32>(0), last);
            let id = textureLoad(ids_tex, px, 0).x & SLOT_MASK;
            var marks = vec3<f32>(0.0);
            if (id != 0u) {
                let flags = vec3<u32>(user_flags(id - 1u));
                let bits = vec3<u32>(INSTANCE_USER_0, INSTANCE_USER_1, INSTANCE_USER_2);
                marks = select(vec3<f32>(0.0), vec3<f32>(1.0), (flags & bits) != vec3<u32>(0u));
            }
            // From the place to where this pixel's sample really was.
            let d = vec2<f32>(px) + vec2<f32>(0.5) - u_view.jitter.xy - uv * u_view.viewport.xy;
            let weight = exp(-2.0 * dot(d, d));
            now = now + marks * weight;
            sum = sum + weight;
            least = min(least, marks);
            most = max(most, marks);
            let depth = textureLoad(depth_tex, px, 0);
            if (depth > nearest) {
                nearest = depth;
                nearest_px = px;
            }
        }
    }
    now = now / sum;
    // The sky has no motion of its own: it takes the camera's.
    var motion = textureLoad(motion_tex, nearest_px, 0).xy;
    if (nearest <= 0.0) {
        let p = u_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
        let before = u_view.prev_view_proj * p;
        let ndc = before.xy / before.w;
        motion = uv - vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    }
    let from_uv = uv - motion;
    var frames = 0.0;
    var kept = vec3<f32>(0.0);
    if (all(from_uv >= vec2<f32>(0.0)) && all(from_uv <= vec2<f32>(1.0))) {
        let history = textureSampleLevel(history_tex, lin, from_uv, 0.0);
        frames = round(history.a * MARKS_FRAMES);
        // Where nothing near is marked now nothing was left behind, and the other way round.
        kept = clamp(history.rgb, least, most);
        // One nudge of the camera mostly moves a share by less than half. More is a mark that was put on
        // or taken off, or a thing that moved: the mean starts again.
        let apart = abs(kept - now);
        if (max(apart.x, max(apart.y, apart.z)) > 0.5) {
            frames = 0.0;
        }
    }
    frames = min(frames + 1.0, MARKS_FRAMES);
    return vec4<f32>(mix(kept, now, 1.0 / frames), frames / MARKS_FRAMES);
}
"#;
