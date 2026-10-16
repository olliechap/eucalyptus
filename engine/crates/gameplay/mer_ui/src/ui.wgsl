// UI quads: one instance per draw command, drawn in list order with alpha blending.
// Every colour is straight-alpha sRGB, as in the draw list. Shapes and their coverage follow
// `raster.rs`: a pixel's centre is shaded, signed-distance boxes and discs get one pixel of
// anti-aliasing, glyphs and images are read nearest.

struct Globals {
    // Target size in pixels.
    size: vec2<f32>,
    // 0: write the sRGB values as they are. 1: write linear values (sRGB or float targets).
    mode: u32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var page: texture_2d<f32>;
@group(1) @binding(1) var image: texture_2d<f32>;

struct Instance {
    // Shape rect (x, y, w, h); a circle's centre, radius and stroke.
    @location(0) a: vec4<f32>,
    // A rounded box's inner rect, a glyph's atlas texels or an image's UV rect.
    @location(1) b: vec4<f32>,
    // The drawn area inside the clip: x0, y0, x1, y1.
    @location(2) region: vec4<f32>,
    @location(3) color: vec4<f32>,
    // A rounded box's border colour.
    @location(4) color2: vec4<f32>,
    // Kind, then per kind: radius, inner radius, border width.
    @location(5) params: vec4<f32>,
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) a: vec4<f32>,
    @location(1) @interpolate(flat) b: vec4<f32>,
    @location(2) @interpolate(flat) region: vec4<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) color2: vec4<f32>,
    @location(5) @interpolate(flat) params: vec4<f32>,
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
    return out;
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

fn inside(r: vec4<f32>, p: vec2<f32>) -> bool {
    return p.x >= r.x && p.y >= r.y && p.x < r.x + r.z && p.y < r.y + r.w;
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
            let dims = vec2<i32>(textureDimensions(image));
            let x = clamp(i32(floor(u * f32(dims.x))), 0, dims.x - 1);
            let y = clamp(i32(floor(v * f32(dims.y))), 0, dims.y - 1);
            let t = textureLoad(image, vec2<i32>(x, y), 0);
            out = vec4<f32>(t.rgb * in.color.rgb, t.a * in.color.a);
        }
        default: {}
    }
    if out.a <= 0.0 {
        discard;
    }
    out = clamp(out, vec4<f32>(0.0), vec4<f32>(1.0));
    if globals.mode == 1u {
        out = vec4<f32>(srgb_to_linear(out.rgb), out.a);
    }
    return out;
}
