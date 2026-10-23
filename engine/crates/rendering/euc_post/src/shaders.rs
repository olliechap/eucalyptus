//! WGSL for the post passes. Each source is appended to the renderer's view prelude (group 0)
//! and, for fullscreen passes, its fullscreen triangle.

/// Uniforms shared by every post pass (group 1, last binding), and the exposure state.
pub const COMMON_WGSL: &str = r#"
struct PostParams {
    // EV100 at the first histogram bin, 1 / EV range, metering mode, 0.
    hist: vec4<f32>,
    // Low share, high share, compensation in stops, 1 for a fixed EV100.
    meter: vec4<f32>,
    // Min EV100, max EV100, speed up, speed down (stops per second).
    adapt: vec4<f32>,
    // Fixed EV100, 0, 0, 0.
    fixed: vec4<f32>,
    // Clip gamma, max history, depth tolerance, 0.
    taa: vec4<f32>,
    // Threshold, knee, intensity, 0 (the view's level count is in its flags).
    bloom: vec4<f32>,
    // LUT scale, LUT offset, 1 to encode sRGB, debug view.
    tone: vec4<f32>,
    // Sharpen strength, flash limiter's most rise per frame (0 off), 1 to apply the colour
    // filter, 0.
    access: vec4<f32>,
    // The colour-vision filter matrix, by rows (w unused).
    filter0: vec4<f32>,
    filter1: vec4<f32>,
    filter2: vec4<f32>,
};
struct ViewFlags {
    // History valid, exposure snap, reactive mask bound, bloom levels.
    flags: vec4<u32>,
};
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
    let size = textureDimensions(hdr_tex);
    if (gid.x < size.x && gid.y < size.y) {
        let c = max(textureLoad(hdr_tex, vec2<i32>(gid.xy), 0).rgb, vec3<f32>(0.0));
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
    // exposure is the mean displayed luminance; a rise past the limit dims this frame.
    let shown = exp2(metered) * 0.125 * state.exposure;
    var gain = 1.0;
    let rise = params.access.y;
    if (rise > 0.0 && state.valid > 0.5 && view_flags.flags.y == 0u && state.flash_mean > 0.0) {
        let allowed = state.flash_mean * (1.0 + rise);
        if (shown > allowed) {
            gain = allowed / shown;
        }
    }
    state.flash_gain = gain;
    state.flash_mean = shown * gain;
    state.time = time;
    state.valid = 1.0;
    state.target_ev100 = target_ev;
    state.metered_ev100 = metered;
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
@group(1) @binding(4) var history_depth: texture_2d<f32>;
@group(1) @binding(5) var reactive_tex: texture_2d<f32>;
@group(1) @binding(6) var lin: sampler;
@group(1) @binding(7) var<storage, read> state: ExposureState;
@group(1) @binding(8) var<uniform> params: PostParams;
@group(1) @binding(9) var<uniform> view_flags: ViewFlags;

struct TaaOut {
    @location(0) color: vec4<f32>,
    @location(1) depth: f32,
};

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

// Clips `h` toward the box centre until it is inside the box.
fn clip_aabb(h: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> vec3<f32> {
    let centre = 0.5 * (hi + lo);
    let extent = 0.5 * (hi - lo) + vec3<f32>(1e-6);
    let v = h - centre;
    let unit = abs(v / extent);
    let m = max(unit.x, max(unit.y, unit.z));
    if (m > 1.0) {
        return centre + v / m;
    }
    return h;
}

// Catmull-Rom history sample from nine bilinear taps.
fn sample_history(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let pos = uv * size;
    let t1 = floor(pos - 0.5) + 0.5;
    let f = pos - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (t1 - 1.0) / size;
    let t3 = (t1 + 2.0) / size;
    let t12 = (t1 + w2 / w12) / size;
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

@fragment
fn fs_taa(@builtin(position) pos: vec4<f32>) -> TaaOut {
    let p = vec2<i32>(pos.xy);
    let size = u_view.viewport.xy;
    let last = vec2<i32>(size) - vec2<i32>(1);
    let uv = pos.xy / size;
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
            let c = to_ycocg(textureLoad(color_tex, q, 0).rgb * exposure);
            m1 = m1 + c;
            m2 = m2 + c * c;
            lo = min(lo, c);
            hi = max(hi, c);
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

    let current = textureLoad(color_tex, p, 0).rgb;
    // The closest depth of the 3x3, here and in the stored history depth, so a jittered edge
    // does not flip between surfaces and read as a disocclusion every frame.
    let depth = nearest;
    var motion = textureLoad(motion_tex, nearest_p, 0).xy;
    if (nearest <= 0.0) {
        motion = camera_motion(uv, 0.0);
    }
    let prev_uv = uv - motion;
    var history = current;
    var hist_len = 0.0;
    let inside = all(prev_uv >= vec2<f32>(0.0)) && all(prev_uv <= vec2<f32>(1.0));
    if (view_flags.flags.x != 0u && inside) {
        let prev_p = clamp(vec2<i32>(prev_uv * size), vec2<i32>(0), last);
        let prev_depth = textureLoad(history_depth, prev_p, 0).r;
        // Where this surface was last frame, if it did not move: its depth then.
        var visible = (depth <= 0.0) == (prev_depth <= 0.0);
        if (visible && depth > 0.0) {
            let world = u_view.inv_view_proj * vec4<f32>(ndc_of(uv), depth, 1.0);
            let prev_clip = u_view.prev_view_proj * vec4<f32>(world.xyz / world.w, 1.0);
            let expected = view_distance(prev_clip.z / prev_clip.w);
            let found = view_distance(prev_depth);
            visible = abs(found - expected) <= params.taa.z * expected + 0.01;
        }
        if (visible) {
            hist_len = textureLoad(history_tex, prev_p, 0).a;
            let h = to_ycocg(sample_history(prev_uv, size) * exposure);
            history = from_ycocg(clip_aabb(h, box_lo, box_hi)) / exposure;
        }
    }
    let n = min(hist_len + 1.0, params.taa.y);
    var alpha = 1.0 / n;
    if (view_flags.flags.z != 0u) {
        alpha = max(alpha, clamp(textureLoad(reactive_tex, p, 0).r, 0.0, 1.0));
    }
    // Anti-flicker: weight samples brighter than white down by their exposed luminance.
    let wc = alpha / (1.0 + max(dot(current * exposure, LUMA) - 1.0, 0.0));
    let wh = (1.0 - alpha) / (1.0 + max(dot(history * exposure, LUMA) - 1.0, 0.0));
    let blended = (current * wc + history * wh) / max(wc + wh, 1e-6);
    var out: TaaOut;
    out.color = vec4<f32>(max(blended, vec3<f32>(0.0)), n);
    out.depth = depth;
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
    return textureSampleLevel(src_tex, lin, uv, 0.0).rgb;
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

@fragment
fn fs_down_first(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let out_size = vec2<f32>(textureDimensions(src_tex)) * 0.5;
    var c = downsample13(pos.xy / max(floor(out_size), vec2<f32>(1.0)));
    let threshold = params.bloom.x;
    if (threshold > 0.0) {
        // Soft knee on exposed luminance.
        let l = dot(c, LUMA) * max(state.exposure, 1e-12);
        let knee = max(threshold * params.bloom.y, 1e-5);
        let soft = clamp(l - threshold + knee, 0.0, 2.0 * knee);
        let contribution = max(soft * soft / (4.0 * knee), l - threshold) / max(l, 1e-6);
        c = c * max(contribution, 0.0);
    }
    return vec4<f32>(c, 1.0);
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
    return textureSampleLevel(src_tex, lin, uv, 0.0).rgb;
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let scene = textureLoad(scene_tex, vec2<i32>(pos.xy), 0);
    let uv = pos.xy / u_view.viewport.xy;
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    var b = src_at(uv) * 4.0;
    b = b + (src_at(uv + vec2<f32>(-t.x, 0.0)) + src_at(uv + vec2<f32>(t.x, 0.0))
        + src_at(uv + vec2<f32>(0.0, -t.y)) + src_at(uv + vec2<f32>(0.0, t.y))) * 2.0;
    b = b + src_at(uv - t) + src_at(uv + t) + src_at(uv + vec2<f32>(-t.x, t.y))
        + src_at(uv + vec2<f32>(t.x, -t.y));
    let bloom = b / (16.0 * max(f32(view_flags.flags.w), 1.0));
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

// The exposed colour of one texel (edges repeat), squeezed into 0..1 by `x / (1 + x)` for
// sharpening (`access::sharpen_proxy`).
fn proxy_at(p: vec2<i32>, gain: f32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(color_tex));
    let q = clamp(p, vec2<i32>(0), size - vec2<i32>(1));
    let c = max(textureLoad(color_tex, q, 0).rgb * state.exposure * gain, vec3<f32>(0.0));
    return c / (vec3<f32>(1.0) + c);
}

// The graded colour of a proxy value, in linear display values: the one LUT read a pixel.
fn grade_proxy(y: vec3<f32>) -> vec3<f32> {
    let c = max(y / max(vec3<f32>(1.0) - y, vec3<f32>(1e-6)), vec3<f32>(1e-10));
    let enc = clamp((log2(c / 0.18) - LUT_MIN_EV) / (LUT_MAX_EV - LUT_MIN_EV), vec3<f32>(0.0), vec3<f32>(1.0));
    return textureSampleLevel(lut_tex, lin, enc * params.tone.x + params.tone.y, 0.0).rgb;
}

@fragment
fn fs_tonemap(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let texel = textureLoad(color_tex, p, 0);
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
    // The colour-vision correction and simulation, one matrix.
    if (params.access.z > 0.5) {
        out = clamp(vec3<f32>(
            dot(params.filter0.xyz, out),
            dot(params.filter1.xyz, out),
            dot(params.filter2.xyz, out),
        ), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (params.tone.w == 1.0) {
        out = vec3<f32>(clamp(texel.a / max(params.taa.y, 1.0), 0.0, 1.0));
    }
    if (params.tone.z > 0.5) {
        out = srgb_encode(out);
    }
    return vec4<f32>(out, 1.0);
}
"#;
