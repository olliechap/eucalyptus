// UI quads: one instance per draw command, drawn in list order with alpha blending.
// Every colour is straight-alpha sRGB, as in the draw list. Shapes and their coverage follow
// `raster.rs`: a pixel's centre is shaded, signed-distance boxes, discs and arcs get one pixel
// of anti-aliasing, glyphs and images are read nearest, glyph shadows sum a tent of taps, and
// distance-field glyphs are read bilinearly by hand.

struct Globals {
    // Target size in pixels.
    size: vec2<f32>,
    // 0: write the sRGB values as they are. 1: write linear values (sRGB or float targets).
    mode: u32,
    // Linear white in mode 1: 1.0, or on a float target the paper white over 80 nits.
    white: f32,
    // The view's projection terms m[2].z, m[3].z, m[2].w, m[3].w, for hiding occluded runs;
    // all zero when there is no scene depth to test.
    proj: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var page: texture_2d<f32>;
@group(1) @binding(1) var image: texture_2d<f32>;
@group(2) @binding(0) var scene_depth: texture_depth_2d;

struct Instance {
    // Shape rect (x, y, w, h); a circle's centre, radius and stroke; an arc's centre, radius
    // and band width.
    @location(0) a: vec4<f32>,
    // A rounded box's inner rect, a glyph's atlas texels or an image's UV rect; an arc's
    // sine and cosine of its middle angle and of half its sweep.
    @location(1) b: vec4<f32>,
    // The drawn area inside the clip: x0, y0, x1, y1.
    @location(2) region: vec4<f32>,
    @location(3) color: vec4<f32>,
    // A rounded box's border colour.
    @location(4) color2: vec4<f32>,
    // Kind, then per kind: radius, inner radius, border width; a box shadow's radius and
    // standard deviation; a glyph shadow's blur; 1 for an arc that is a whole ring; a turned
    // image's angle and pivot (its smooth level is in `clip_radii.z`); an image's smooth level,
    // negative for nearest; a polygon triangle's three sides, 1 for one that shows.
    @location(5) params: vec4<f32>,
    // `DrawCmd::Occlude`: anchor x, y, depth in metres, 1 when set.
    @location(6) occluder: vec4<f32>,
    // The rounded clips in force, x, y, w, h each, and their radii in `clip_radii.xy`; a radius
    // of 0 is no clip.
    @location(7) clip_a: vec4<f32>,
    @location(8) clip_b: vec4<f32>,
    @location(9) clip_radii: vec4<f32>,
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) a: vec4<f32>,
    @location(1) @interpolate(flat) b: vec4<f32>,
    @location(2) @interpolate(flat) region: vec4<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) color2: vec4<f32>,
    @location(5) @interpolate(flat) params: vec4<f32>,
    @location(6) @interpolate(flat) clip_a: vec4<f32>,
    @location(7) @interpolate(flat) clip_b: vec4<f32>,
    @location(8) @interpolate(flat) clip_radii: vec4<f32>,
}

@vertex
fn vs(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    // One pixel larger than the region; the fragment test below decides exactly.
    let lo = inst.region.xy - vec2<f32>(1.0);
    let hi = inst.region.zw + vec2<f32>(1.0);
    let px = mix(lo, hi, corners[index]);
    var out: VsOut;
    if hidden(inst.occluder) {
        out.pos = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return out;
    }
    out.pos = vec4<f32>(
        px.x / globals.size.x * 2.0 - 1.0,
        1.0 - px.y / globals.size.y * 2.0,
        0.0,
        1.0,
    );
    out.a = inst.a;
    out.b = inst.b;
    out.region = inst.region;
    out.color = inst.color;
    out.color2 = inst.color2;
    out.params = inst.params;
    out.clip_a = inst.clip_a;
    out.clip_b = inst.clip_b;
    out.clip_radii = inst.clip_radii;
    return out;
}

// One tap of the scene's reverse-Z depth at the anchor: true when the scene is nearer.
fn hidden(o: vec4<f32>) -> bool {
    let p = globals.proj;
    if o.w < 0.5 || all(p == vec4<f32>(0.0)) {
        return false;
    }
    // View space z is -depth: clip z = p.x * z + p.y, clip w = p.z * z + p.w.
    let w = p.w - p.z * o.z;
    if w <= 0.0 {
        return false;
    }
    let ndc = (p.y - p.x * o.z) / w;
    let dims = vec2<f32>(textureDimensions(scene_depth));
    let at = clamp(o.xy / globals.size * dims, vec2<f32>(0.0), dims - vec2<f32>(1.0));
    let scene = textureLoad(scene_depth, vec2<i32>(at), 0);
    return scene > ndc * 1.0001;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// Coverage of a rounded box at a pixel centre: one pixel of anti-aliasing.
fn coverage(r: vec4<f32>, radius: f32, p: vec2<f32>) -> f32 {
    if r.z <= 0.0 || r.w <= 0.0 {
        return 0.0;
    }
    let c = vec2<f32>(r.x + r.z * 0.5, r.y + r.w * 0.5);
    let q = abs(p - c) - r.zw * 0.5 + vec2<f32>(radius);
    let outside = length(max(q, vec2<f32>(0.0)));
    let d = outside + min(max(q.x, q.y), 0.0) - radius;
    return clamp(0.5 - d, 0.0, 1.0);
}

// `draw::erf`: the error function as a polynomial, in the same order as the CPU.
fn erf_poly(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    let t2 = t * t;
    let v = 1.0 - 1.0 / (t2 * t2);
    return select(v, -v, x < 0.0);
}

// `draw::shadow_row`: the Gaussian's integral across the rounded box's span on one row.
fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(corner * corner - delta * delta, 0.0));
    let k = 0.70710677 / sigma;
    return 0.5 * (erf_poly((x + curved) * k) - erf_poly((x - curved) * k));
}

// `draw::box_shadow_coverage`: the rounded box blurred by a Gaussian of `sigma` pixels.
fn box_shadow_coverage(r: vec4<f32>, corner: f32, sigma: f32, p: vec2<f32>) -> f32 {
    if r.z <= 0.0 || r.w <= 0.0 {
        return 0.0;
    }
    let half = r.zw * 0.5;
    let q = p - (r.xy + half);
    let low = q.y - half.y;
    let high = q.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    let norm = 1.0 / (2.5066283 * sigma);
    var v = 0.0;
    for (var i = 0u; i < 4u; i = i + 1u) {
        let t = start + step * (f32(i) + 0.5);
        let g = exp(-(t * t) / (2.0 * sigma * sigma)) * norm;
        v = v + shadow_row(q.x, q.y - t, sigma, corner, half) * g * step;
    }
    return clamp(v, 0.0, 1.0);
}

fn inside(r: vec4<f32>, p: vec2<f32>) -> bool {
    return p.x >= r.x && p.y >= r.y && p.x < r.x + r.z && p.y < r.y + r.w;
}

// One atlas tap of a glyph shadow: 0 outside the glyph's texel box `uv`. The bias is
// `draw::SHADOW_TAP_BIAS`: it keeps taps that sum to a whole number off the texel edge, where
// this GPU's last bit and the CPU's would pick different texels.
fn shadow_tap(uv: vec4<f32>, t: vec2<f32>) -> f32 {
    let f = floor(t + vec2<f32>(1.0 / 128.0));
    if f.x < uv.x || f.y < uv.y || f.x >= uv.x + uv.z || f.y >= uv.y + uv.w {
        return 0.0;
    }
    let dims = textureDimensions(page);
    let c = vec2<u32>(u32(f.x), u32(f.y));
    if c.x >= dims.x || c.y >= dims.y {
        return 0.0;
    }
    return textureLoad(page, c, 0).r;
}

// `draw::shadow_coverage`: a tent of taps `blur / k` apart, at most 4 on each side.
fn shadow_coverage(rect: vec4<f32>, uv: vec4<f32>, blur: f32, p: vec2<f32>) -> f32 {
    let u = uv.x + (p.x - rect.x) / rect.z * uv.z;
    let v = uv.y + (p.y - rect.y) / rect.w * uv.w;
    if blur <= 0.0 {
        return shadow_tap(uv, vec2<f32>(u, v));
    }
    let k = clamp(i32(ceil(blur)), 1, 4);
    let step = blur / f32(k);
    var sum = 0.0;
    for (var j = -k; j <= k; j++) {
        let wy = f32(k + 1 - abs(j));
        for (var i = -k; i <= k; i++) {
            let wx = f32(k + 1 - abs(i));
            sum += wx * wy * shadow_tap(uv, vec2<f32>(u + f32(i) * step, v + f32(j) * step));
        }
    }
    let norm = f32((k + 1) * (k + 1));
    return sum / (norm * norm);
}

// One texel of a distance-field glyph, clamped into its texel box `uv`.
fn field_texel(uv: vec4<f32>, i: i32, j: i32) -> vec4<f32> {
    let x0 = i32(uv.x);
    let y0 = i32(uv.y);
    let x = clamp(i, x0, x0 + i32(uv.z) - 1);
    let y = clamp(j, y0, y0 + i32(uv.w) - 1);
    return textureLoad(page, vec2<i32>(x, y), 0);
}

// `draw::field_coverage`: the field read bilinearly by hand, then the median's outline with one
// pixel of anti-aliasing, or with `blur` the true distance under a Gaussian edge.
fn field_coverage(rect: vec4<f32>, uv: vec4<f32>, range: f32, blur: f32, p: vec2<f32>) -> f32 {
    if rect.z <= 0.0 || rect.w <= 0.0 || uv.z < 1.0 || uv.w < 1.0 {
        return 0.0;
    }
    let u = uv.x + (p.x - rect.x) / rect.z * uv.z - 0.5;
    let v = uv.y + (p.y - rect.y) / rect.w * uv.w - 0.5;
    let fu = floor(u);
    let fv = floor(v);
    let tu = u - fu;
    let tv = v - fv;
    let i = i32(fu);
    let j = i32(fv);
    let a = field_texel(uv, i, j);
    let b = field_texel(uv, i + 1, j);
    let c = field_texel(uv, i, j + 1);
    let d = field_texel(uv, i + 1, j + 1);
    let top = a + (b - a) * tu;
    let bottom = c + (d - c) * tu;
    let t = top + (bottom - top) * tv;
    let scale = rect.z / uv.z;
    if blur <= 0.0 {
        let m = max(min(t.x, t.y), min(max(t.x, t.y), t.z));
        let dist = (m - 0.5) * range * scale;
        return clamp(dist + 0.5, 0.0, 1.0);
    }
    let dist = (t.w - 0.5) * range * scale;
    // Held to the field's reach, so the edge fades out before the glyph's box ends.
    let reach = max((range * 0.5 - 1.0) * scale, 0.0);
    let sigma = min(max(blur * 0.5, 0.5), max(reach * 0.5, 0.01));
    let k = 0.70710677 / sigma;
    let low = 0.5 - 0.5 * erf_poly(reach * k);
    return clamp((0.5 + 0.5 * erf_poly(dist * k) - low) / (1.0 - 2.0 * low), 0.0, 1.0);
}

// `draw::arc_distance`: the signed distance to an arc band with round ends.
fn arc_distance(d: vec2<f32>, radius: f32, width: f32, frame: vec4<f32>, full: bool) -> f32 {
    let half_width = width * 0.5;
    if full {
        return abs(sqrt(d.x * d.x + d.y * d.y) - radius) - half_width;
    }
    let qy = d.x * frame.x - d.y * frame.y;
    let qx = abs(d.x * frame.y + d.y * frame.x);
    if frame.w * qx > frame.z * qy {
        let e = vec2<f32>(qx - frame.z * radius, qy - frame.w * radius);
        return sqrt(e.x * e.x + e.y * e.y) - half_width;
    }
    return abs(sqrt(qx * qx + qy * qy) - radius) - half_width;
}

// `shape::Clip::coverage`: what the rounded clips let through at a pixel centre.
fn clip_coverage(in: VsOut, p: vec2<f32>) -> f32 {
    var c = 1.0;
    if in.clip_radii.x > 0.0 {
        c = coverage(in.clip_a, in.clip_radii.x, p);
    }
    if in.clip_radii.y > 0.0 {
        c = c * coverage(in.clip_b, in.clip_radii.y, p);
    }
    return c;
}

// `shape::dither`: interleaved gradient noise, half an 8-bit step either way.
fn dither(p: vec2<f32>) -> f32 {
    let f = fract(0.06711056 * p.x + 0.00583715 * p.y);
    return (fract(52.982918 * f) - 0.5) / 255.0;
}

// `shape::gradient_color`: premultiplied between two colours along `axis`.
fn gradient_color(r: vec4<f32>, axis: vec2<f32>, from_c: vec4<f32>, to_c: vec4<f32>, p: vec2<f32>) -> vec4<f32> {
    let c = r.xy + r.zw * 0.5;
    var t = 0.0;
    if any(axis != vec2<f32>(0.0)) {
        t = clamp(dot(p - c, axis) + 0.5, 0.0, 1.0);
    }
    let a = from_c.a + (to_c.a - from_c.a) * t;
    if a <= 0.0 {
        return vec4<f32>(0.0);
    }
    let n = dither(p);
    let f = from_c.rgb * from_c.a;
    let rgb = clamp((f + (to_c.rgb * to_c.a - f) * t) / a + n, vec3<f32>(0.0), vec3<f32>(1.0));
    if a < 1.0 {
        return vec4<f32>(rgb, clamp(a + n, 0.0, 1.0));
    }
    return vec4<f32>(rgb, a);
}

// `shape::Triangle::coverage` for the side from `a` to `b`: a side of the polygon gets one pixel
// of anti-aliasing; on a cut each pixel belongs to one of the triangles beside it, which holds
// because both do the same sums and differ only in sign.
fn side_coverage(a: vec2<f32>, b: vec2<f32>, outer: bool, p: vec2<f32>) -> f32 {
    let ahead = a.x < b.x || (a.x == b.x && a.y <= b.y);
    let from_p = select(b, a, ahead);
    let to_p = select(a, b, ahead);
    let e = to_p - from_p;
    let len = max(sqrt(e.x * e.x + e.y * e.y), 1.0e-6);
    let s = (e.x * (p.y - from_p.y) - e.y * (p.x - from_p.x)) / len;
    let d = select(-s, s, ahead);
    if outer {
        return clamp(d + 0.5, 0.0, 1.0);
    }
    if d < 0.0 || (d == 0.0 && !ahead) {
        return 0.0;
    }
    return 1.0;
}

// `shape::bilinear`: one level, clamped to its edge, premultiplied.
fn image_bilinear(level: i32, uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(image, level));
    let at = uv * vec2<f32>(dims) - vec2<f32>(0.5);
    let f = floor(at);
    let t = at - f;
    let i = vec2<i32>(f);
    let hi = dims - vec2<i32>(1);
    let zero = vec2<i32>(0);
    let a = textureLoad(image, clamp(i, zero, hi), level);
    let b = textureLoad(image, clamp(i + vec2<i32>(1, 0), zero, hi), level);
    let c = textureLoad(image, clamp(i + vec2<i32>(0, 1), zero, hi), level);
    let d = textureLoad(image, clamp(i + vec2<i32>(1, 1), zero, hi), level);
    let pa = vec4<f32>(a.rgb * a.a, a.a);
    let pb = vec4<f32>(b.rgb * b.a, b.a);
    let pc = vec4<f32>(c.rgb * c.a, c.a);
    let pd = vec4<f32>(d.rgb * d.a, d.a);
    let top = pa + (pb - pa) * t.x;
    let bottom = pc + (pd - pc) * t.x;
    return top + (bottom - top) * t.y;
}

// `shape::smooth_sample`: bilinear in the two levels either side of `lod`.
fn image_smooth(uv: vec2<f32>, lod: f32) -> vec4<f32> {
    let base = floor(lod);
    var c = image_bilinear(i32(base), uv);
    if lod > base {
        let next = image_bilinear(i32(base) + 1, uv);
        c = c + (next - c) * (lod - base);
    }
    if c.a <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, c.a);
}

// An image at `uv`: nearest, or, when `smooth_lod` is not negative, smooth at that level.
fn image_at(uv: vec2<f32>, smooth_lod: f32) -> vec4<f32> {
    if smooth_lod >= 0.0 {
        return image_smooth(uv, smooth_lod);
    }
    let dims = vec2<i32>(textureDimensions(image));
    let x = clamp(i32(floor(uv.x * f32(dims.x))), 0, dims.x - 1);
    let y = clamp(i32(floor(uv.y * f32(dims.y))), 0, dims.y - 1);
    return textureLoad(image, vec2<i32>(x, y), 0);
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.pos.xy;
    if p.x < in.region.x || p.y < in.region.y || p.x >= in.region.z || p.y >= in.region.w {
        discard;
    }
    let kind = u32(in.params.x + 0.5);
    var out = vec4<f32>(0.0);
    switch kind {
        case 0u: {
            out = in.color;
        }
        case 1u: {
            let outer = coverage(in.a, in.params.y, p);
            if in.params.w <= 0.0 {
                out = vec4<f32>(in.color.rgb, in.color.a * outer);
            } else {
                // The fill inside the border, then the border ring over it, as one layer.
                let inner = coverage(in.b, in.params.z, p);
                var fill = 0.0;
                if inside(in.b, p) {
                    fill = inner;
                }
                let ring = max(outer - inner, 0.0);
                let fa = in.color.a * fill;
                let ba = in.color2.a * ring;
                let a = ba + fa * (1.0 - ba);
                if a > 0.0 {
                    out = vec4<f32>((in.color2.rgb * ba + in.color.rgb * fa * (1.0 - ba)) / a, a);
                }
            }
        }
        case 2u: {
            var d = length(p - in.a.xy) - in.a.z;
            if in.a.w > 0.0 {
                d = abs(d) - in.a.w * 0.5;
            }
            out = vec4<f32>(in.color.rgb, in.color.a * clamp(0.5 - d, 0.0, 1.0));
        }
        case 3u: {
            let u = in.b.x + (p.x - in.a.x) / in.a.z * in.b.z;
            let v = in.b.y + (p.y - in.a.y) / in.a.w * in.b.w;
            let t = vec2<u32>(u32(max(u, 0.0)), u32(max(v, 0.0)));
            let dims = textureDimensions(page);
            var c = 0.0;
            if t.x < dims.x && t.y < dims.y {
                c = textureLoad(page, t, 0).r;
            }
            out = vec4<f32>(in.color.rgb, in.color.a * c);
        }
        case 4u: {
            let u = in.b.x + (p.x - in.a.x) / in.a.z * in.b.z;
            let v = in.b.y + (p.y - in.a.y) / in.a.w * in.b.w;
            let t = image_at(vec2<f32>(u, v), in.params.y);
            out = vec4<f32>(t.rgb * in.color.rgb, t.a * in.color.a);
        }
        case 5u: {
            let c = shadow_coverage(in.a, in.b, in.params.y, p);
            out = vec4<f32>(in.color.rgb, in.color.a * c);
        }
        case 6u: {
            let d = arc_distance(p - in.a.xy, in.a.z, in.a.w, in.b, in.params.y > 0.5);
            out = vec4<f32>(in.color.rgb, in.color.a * clamp(0.5 - d, 0.0, 1.0));
        }
        case 7u: {
            // `draw::line_distance`: a stroke from a.xy to a.zw with round ends.
            let e = in.a.zw - in.a.xy;
            let w = p - in.a.xy;
            let len2 = dot(e, e);
            var t = 0.0;
            if len2 > 0.0 {
                t = clamp(dot(w, e) / len2, 0.0, 1.0);
            }
            let d = length(w - e * t) - in.params.y * 0.5;
            out = vec4<f32>(in.color.rgb, in.color.a * clamp(0.5 - d, 0.0, 1.0));
        }
        case 8u: {
            // `draw::turned_sample`: undo the turn about the pivot, then read as an image.
            let a = in.params.y;
            let s = sin(a);
            let c = cos(a);
            let d = p - in.params.zw;
            let q = in.params.zw + vec2<f32>(c * d.x + s * d.y, -s * d.x + c * d.y);
            if inside(in.a, q) {
                let u = in.b.x + (q.x - in.a.x) / in.a.z * in.b.z;
                let v = in.b.y + (q.y - in.a.y) / in.a.w * in.b.w;
                let t = image_at(vec2<f32>(u, v), in.clip_radii.z);
                var cover = 1.0;
                if in.color2.w > 0.5 {
                    cover = clamp(in.color2.z - length(p - in.color2.xy) + 0.5, 0.0, 1.0);
                }
                out = vec4<f32>(t.rgb * in.color.rgb, t.a * in.color.a * cover);
            }
        }
        case 9u: {
            let c = box_shadow_coverage(in.a, in.params.y, in.params.z, p);
            out = vec4<f32>(in.color.rgb, in.color.a * c);
        }
        case 11u: {
            let c = field_coverage(in.a, in.b, in.params.y, in.params.z, p);
            out = vec4<f32>(in.color.rgb, in.color.a * c);
        }
        case 12u: {
            let c = gradient_color(in.a, in.b.xy, in.color, in.color2, p);
            out = vec4<f32>(c.rgb, c.a * coverage(in.a, in.params.y, p));
        }
        case 13u: {
            let c0 = side_coverage(in.a.xy, in.a.zw, in.params.y > 0.5, p);
            let c1 = side_coverage(in.a.zw, in.b.xy, in.params.z > 0.5, p);
            let c2 = side_coverage(in.b.xy, in.a.xy, in.params.w > 0.5, p);
            out = vec4<f32>(in.color.rgb, in.color.a * min(c0, min(c1, c2)));
        }
        default: {}
    }
    out.a = out.a * clip_coverage(in, p);
    if out.a <= 0.0 {
        discard;
    }
    out = clamp(out, vec4<f32>(0.0), vec4<f32>(1.0));
    if globals.mode == 1u {
        out = vec4<f32>(srgb_to_linear(out.rgb) * globals.white, out.a);
    }
    return out;
}
