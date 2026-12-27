//! AMD FidelityFX Super Resolution 1 (POST-06): EASU, the edge-adaptive spatial upscale, and
//! RCAS, its sharpener, ported to Rust (the CPU reference) and WGSL ([`FSR_WGSL`]) from
//! `ffx_fsr1.h` v1.20210629 of GPUOpen-Effects/FidelityFX-FSR (MIT; the notice is in
//! `engine/licence_texts/fidelityfx-fsr.txt`, and below).
//!
//! Only the 32-bit (`*F`) paths are ported, with the header's approximate reciprocals (the
//! same bit tricks on both sides). The engine's additions: taps are read with integer loads
//! clamped to the image (the header's `textureGather` at the same texels), and HDR colour goes
//! through the header's reversible tonemapper (SRTM) at the view's exposure on the way in and
//! back out, as the header advises for linear HDR input.
//!
//! [`FsrUpscaler`] puts both passes behind [`crate::Upscaler`]: it is spatial, so post runs TAA
//! at the render size before it, and it sharpens, so post's own sharpening steps back and
//! `r.post.sharpen` becomes RCAS's strength.
//
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and / or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

use std::collections::HashMap;

use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::FULLSCREEN_WGSL;
use euc_renderer::{
    BufferRead, GraphTextureDesc, InsertionPoint, PassKind, PrepareContext, RenderError,
    RenderGraph, TextureRead, ViewId,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, ShaderStages, StoreOp,
};

use crate::upscaler::{UpscaleCaps, UpscaleInputs, Upscaler};

/// RCAS's limit on its negative lobe, "at the limit of providing unnatural results".
pub const FSR_RCAS_LIMIT: f32 = 0.25 - 1.0 / 16.0;
/// Keeps RCAS's limiters finite where the neighbours are all black or all white (an engine
/// addition: the header divides by zero there).
const RCAS_EPSILON: f32 = 1.0e-6;
/// The lowest render scale per axis: three times on each axis, as the render scale settings allow.
/// AMD made EASU for up to two times; past it the picture is a little worse, and still better than
/// bilinear except on a moving thin wire (POST-45), and a game that runs slow needs the room.
pub const FSR_MIN_SCALE: f32 = 0.33;

/// `APrxLoRcpF1`: a low-precision reciprocal from the float's bits.
pub fn rcp_lo(a: f32) -> f32 {
    f32::from_bits(0x7ef0_7ebb_u32.wrapping_sub(a.to_bits()))
}

/// `APrxMedRcpF1`: a reciprocal with one Newton step.
pub fn rcp_med(a: f32) -> f32 {
    let b = f32::from_bits(0x7ef1_9fff_u32.wrapping_sub(a.to_bits()));
    b * (-b * a + 2.0)
}

/// `APrxLoRsqF1`: a low-precision reciprocal square root.
pub fn rsq_lo(a: f32) -> f32 {
    f32::from_bits(0x5f34_7d74_u32.wrapping_sub(a.to_bits() >> 1))
}

fn sat(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn max3(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2])
}

/// `FsrSrtmF`: linear HDR (0 up) to 0..1, keeping the RGB ratio.
pub fn srtm(c: [f32; 3]) -> [f32; 3] {
    let k = 1.0 / (max3(c) + 1.0);
    c.map(|v| v * k)
}

/// `FsrSrtmInvF`: [`srtm`] undone.
pub fn srtm_inv(c: [f32; 3]) -> [f32; 3] {
    let k = 1.0 / (1.0 / 32768.0f32).max(1.0 - max3(c));
    c.map(|v| v * k)
}

/// Luma times two, as both passes take it.
fn luma2(c: [f32; 3]) -> f32 {
    c[2] * 0.5 + (c[0] * 0.5 + c[1])
}

/// `FsrEasuSetF`: one bilinear corner's share of the edge direction and length.
#[allow(clippy::too_many_arguments)]
fn easu_set(
    dir: &mut [f32; 2],
    len: &mut f32,
    w: f32,
    la: f32,
    lb: f32,
    lc: f32,
    ld: f32,
    le: f32,
) {
    let dc = ld - lc;
    let cb = lc - lb;
    let mut len_x = rcp_lo(dc.abs().max(cb.abs()));
    let dir_x = ld - lb;
    dir[0] += dir_x * w;
    len_x = sat(dir_x.abs() * len_x);
    len_x *= len_x;
    *len += len_x * w;
    let ec = le - lc;
    let ca = lc - la;
    let mut len_y = rcp_lo(ec.abs().max(ca.abs()));
    let dir_y = le - la;
    dir[1] += dir_y * w;
    len_y = sat(dir_y.abs() * len_y);
    len_y *= len_y;
    *len += len_y * w;
}

/// `FsrEasuTapF`: one tap of the anisotropic, Lanczos-like kernel.
#[allow(clippy::too_many_arguments)]
fn easu_tap(
    acc: &mut [f32; 3],
    weight: &mut f32,
    off: [f32; 2],
    dir: [f32; 2],
    len: [f32; 2],
    lob: f32,
    clp: f32,
    c: [f32; 3],
) {
    let mut v = [
        off[0] * dir[0] + off[1] * dir[1],
        off[0] * -dir[1] + off[1] * dir[0],
    ];
    v = [v[0] * len[0], v[1] * len[1]];
    let d2 = (v[0] * v[0] + v[1] * v[1]).min(clp);
    let mut wb = 2.0 / 5.0 * d2 - 1.0;
    let mut wa = lob * d2 - 1.0;
    wb *= wb;
    wa *= wa;
    wb = 25.0 / 16.0 * wb - (25.0 / 16.0 - 1.0);
    let w = wb * wa;
    for i in 0..3 {
        acc[i] += c[i] * w;
    }
    *weight += w;
}

/// Where output pixel `ip`'s centre falls in the input, in input pixels with texel centres at
/// whole numbers (`FsrEasuCon`'s `con0`).
pub fn easu_position(ip: [u32; 2], input: [u32; 2], output: [u32; 2]) -> [f32; 2] {
    let s = [
        input[0] as f32 / output[0] as f32,
        input[1] as f32 / output[1] as f32,
    ];
    [
        ip[0] as f32 * s[0] + (0.5 * s[0] - 0.5),
        ip[1] as f32 * s[1] + (0.5 * s[1] - 0.5),
    ]
}

/// `FsrEasuF`: output pixel `ip` of an `input`-sized image upscaled to `output`. `load` reads
/// an input texel, clamped to the image by the caller.
pub fn easu(
    load: &dyn Fn(i32, i32) -> [f32; 3],
    input: [u32; 2],
    output: [u32; 2],
    ip: [u32; 2],
) -> [f32; 3] {
    let mut pp = easu_position(ip, input, output);
    let fp = [pp[0].floor(), pp[1].floor()];
    pp = [pp[0] - fp[0], pp[1] - fp[1]];
    let (fx, fy) = (fp[0] as i32, fp[1] as i32);
    let at = |dx: i32, dy: i32| load(fx + dx, fy + dy);
    //    b c
    //  e f g h
    //  i j k l
    //    n o
    let (b, c) = (at(0, -1), at(1, -1));
    let (e, f, g, h) = (at(-1, 0), at(0, 0), at(1, 0), at(2, 0));
    let (i, j, k, l) = (at(-1, 1), at(0, 1), at(1, 1), at(2, 1));
    let (n, o) = (at(0, 2), at(1, 2));
    let [bl, cl, el, fl, gl, hl, il, jl, kl, ll, nl, ol] =
        [b, c, e, f, g, h, i, j, k, l, n, o].map(luma2);
    let mut dir = [0.0f32; 2];
    let mut len = 0.0f32;
    let (px, py) = (pp[0], pp[1]);
    easu_set(
        &mut dir,
        &mut len,
        (1.0 - px) * (1.0 - py),
        bl,
        el,
        fl,
        gl,
        jl,
    );
    easu_set(&mut dir, &mut len, px * (1.0 - py), cl, fl, gl, hl, kl);
    easu_set(&mut dir, &mut len, (1.0 - px) * py, fl, il, jl, kl, nl);
    easu_set(&mut dir, &mut len, px * py, gl, jl, kl, ll, ol);
    let dir2 = [dir[0] * dir[0], dir[1] * dir[1]];
    let mut dir_r = dir2[0] + dir2[1];
    let zero = dir_r < 1.0 / 32768.0;
    dir_r = rsq_lo(dir_r);
    if zero {
        dir_r = 1.0;
        dir[0] = 1.0;
    }
    dir = [dir[0] * dir_r, dir[1] * dir_r];
    len *= 0.5;
    len *= len;
    let stretch = (dir[0] * dir[0] + dir[1] * dir[1]) * rcp_lo(dir[0].abs().max(dir[1].abs()));
    let len2 = [1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len];
    let lob = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp = rcp_lo(lob);
    let mut min4 = [0.0f32; 3];
    let mut max4 = [0.0f32; 3];
    for ch in 0..3 {
        min4[ch] = f[ch].min(g[ch]).min(j[ch]).min(k[ch]);
        max4[ch] = f[ch].max(g[ch]).max(j[ch]).max(k[ch]);
    }
    let mut acc = [0.0f32; 3];
    let mut w = 0.0f32;
    for (off, tap) in [
        ([0.0, -1.0], b),
        ([1.0, -1.0], c),
        ([-1.0, 1.0], i),
        ([0.0, 1.0], j),
        ([0.0, 0.0], f),
        ([-1.0, 0.0], e),
        ([1.0, 1.0], k),
        ([2.0, 1.0], l),
        ([2.0, 0.0], h),
        ([1.0, 0.0], g),
        ([1.0, 2.0], o),
        ([0.0, 2.0], n),
    ] {
        easu_tap(
            &mut acc,
            &mut w,
            [off[0] - px, off[1] - py],
            dir,
            len2,
            lob,
            clp,
            tap,
        );
    }
    let r = 1.0 / w;
    [0, 1, 2].map(|ch| max4[ch].min(min4[ch].max(acc[ch] * r)))
}

/// `FsrRcasF` without its optional denoise: pixel `ip` sharpened by `sharpness`, 0 (none) to 1
/// (the most, `FsrRcasCon` at 0 stops).
pub fn rcas(load: &dyn Fn(i32, i32) -> [f32; 3], ip: [i32; 2], sharpness: f32) -> [f32; 3] {
    let at = |dx: i32, dy: i32| load(ip[0] + dx, ip[1] + dy);
    let (b, d, e, f, h) = (at(0, -1), at(-1, 0), at(0, 0), at(1, 0), at(0, 1));
    let mut lobe = f32::MIN;
    for ch in 0..3 {
        let mn4 = b[ch].min(d[ch]).min(f[ch]).min(h[ch]);
        let mx4 = b[ch].max(d[ch]).max(f[ch]).max(h[ch]);
        // The header divides by these as they are; black or white neighbours would make 0 · ∞.
        let hit_min = mn4.min(e[ch]) * (1.0 / (4.0 * mx4).max(RCAS_EPSILON));
        let hit_max = (1.0 - mx4.max(e[ch])) * (1.0 / (4.0 * mn4 - 4.0).min(-RCAS_EPSILON));
        lobe = lobe.max((-hit_min).max(hit_max));
    }
    let lobe = (-FSR_RCAS_LIMIT).max(lobe.min(0.0)) * sharpness.clamp(0.0, 1.0);
    let rcp_l = rcp_med(4.0 * lobe + 1.0);
    [0, 1, 2].map(|ch| (lobe * b[ch] + lobe * d[ch] + lobe * h[ch] + lobe * f[ch] + e[ch]) * rcp_l)
}

/// The whole FSR 1 path on the CPU, as [`FsrUpscaler`] runs it: `image` (`input` texels of
/// linear HDR, row by row) at `exposure` into the SRTM space, EASU to `output`, RCAS at
/// `sharpness` (skipped at 0), and back out of SRTM and the exposure.
pub fn fsr_upscale(
    image: &[[f32; 3]],
    input: [u32; 2],
    output: [u32; 2],
    exposure: f32,
    sharpness: f32,
) -> Vec<[f32; 3]> {
    let exposure = exposure.max(1e-12);
    let to_srtm: Vec<[f32; 3]> = image
        .iter()
        .map(|c| srtm(c.map(|v| v.max(0.0) * exposure)))
        .collect();
    let load_in = |x: i32, y: i32| {
        let x = x.clamp(0, input[0] as i32 - 1) as usize;
        let y = y.clamp(0, input[1] as i32 - 1) as usize;
        to_srtm[y * input[0] as usize + x]
    };
    let mut up = Vec::with_capacity((output[0] * output[1]) as usize);
    for y in 0..output[1] {
        for x in 0..output[0] {
            up.push(easu(&load_in, input, output, [x, y]));
        }
    }
    let sharp = if sharpness > 0.0 {
        let load_up = |x: i32, y: i32| {
            let x = x.clamp(0, output[0] as i32 - 1) as usize;
            let y = y.clamp(0, output[1] as i32 - 1) as usize;
            up[y * output[0] as usize + x]
        };
        (0..output[1] as i32)
            .flat_map(|y| (0..output[0] as i32).map(move |x| [x, y]))
            .map(|p| rcas(&load_up, p, sharpness))
            .collect()
    } else {
        up
    };
    sharp
        .into_iter()
        .map(|c| srtm_inv(c).map(|v| v / exposure))
        .collect()
}

/// EASU and RCAS in WGSL, the same formulas as the functions above. Group 0: the source, the
/// exposure state (its second float is the exposure), the parameters.
pub const FSR_WGSL: &str = r#"
struct FsrParams {
    // Input width and height, output width and height.
    sizes: vec4<f32>,
    // RCAS sharpness (0 to 1), 1 when the EASU pass hands its result to RCAS (SRTM space out),
    // 0, 0.
    opts: vec4<f32>,
};
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> exposure_state: array<f32>;
@group(0) @binding(2) var<uniform> fsr: FsrParams;

const FSR_RCAS_LIMIT: f32 = 0.1875;

fn rcp_lo(a: f32) -> f32 { return bitcast<f32>(0x7ef07ebbu - bitcast<u32>(a)); }
fn rcp_med(a: f32) -> f32 {
    let b = bitcast<f32>(0x7ef19fffu - bitcast<u32>(a));
    return b * (-b * a + 2.0);
}
fn rsq_lo(a: f32) -> f32 { return bitcast<f32>(0x5f347d74u - (bitcast<u32>(a) >> 1u)); }
fn max3(c: vec3<f32>) -> f32 { return max(max(c.r, c.g), c.b); }
fn srtm(c: vec3<f32>) -> vec3<f32> { return c * (1.0 / (max3(c) + 1.0)); }
fn srtm_inv(c: vec3<f32>) -> vec3<f32> { return c * (1.0 / max(1.0 / 32768.0, 1.0 - max3(c))); }
fn luma2(c: vec3<f32>) -> f32 { return c.b * 0.5 + (c.r * 0.5 + c.g); }
fn exposure() -> f32 { return max(exposure_state[1], 1e-12); }

fn load_clamped(p: vec2<i32>, size: vec2<f32>) -> vec3<f32> {
    let last = vec2<i32>(size) - vec2<i32>(1);
    return textureLoad(src_tex, clamp(p, vec2<i32>(0), last), 0).rgb;
}
// An EASU input texel in the SRTM space.
fn easu_in(p: vec2<i32>) -> vec3<f32> {
    return srtm(max(load_clamped(p, fsr.sizes.xy), vec3<f32>(0.0)) * exposure());
}

struct EasuAcc { dir: vec2<f32>, len: f32 };

fn easu_set(acc: EasuAcc, w: f32, la: f32, lb: f32, lc: f32, ld: f32, le: f32) -> EasuAcc {
    var o = acc;
    let dc = ld - lc;
    let cb = lc - lb;
    var len_x = rcp_lo(max(abs(dc), abs(cb)));
    let dir_x = ld - lb;
    o.dir.x = o.dir.x + dir_x * w;
    len_x = clamp(abs(dir_x) * len_x, 0.0, 1.0);
    len_x = len_x * len_x;
    o.len = o.len + len_x * w;
    let ec = le - lc;
    let ca = lc - la;
    var len_y = rcp_lo(max(abs(ec), abs(ca)));
    let dir_y = le - la;
    o.dir.y = o.dir.y + dir_y * w;
    len_y = clamp(abs(dir_y) * len_y, 0.0, 1.0);
    len_y = len_y * len_y;
    o.len = o.len + len_y * w;
    return o;
}

fn easu_tap(off: vec2<f32>, dir: vec2<f32>, len: vec2<f32>, lob: f32, clp: f32) -> f32 {
    var v = vec2<f32>(off.x * dir.x + off.y * dir.y, off.x * -dir.y + off.y * dir.x);
    v = v * len;
    let d2 = min(v.x * v.x + v.y * v.y, clp);
    var wb = 2.0 / 5.0 * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb = wb * wb;
    wa = wa * wa;
    wb = 25.0 / 16.0 * wb - (25.0 / 16.0 - 1.0);
    return wb * wa;
}

@fragment
fn fs_easu(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let ip = floor(pos.xy);
    let s = fsr.sizes.xy / fsr.sizes.zw;
    var pp = ip * s + (0.5 * s - vec2<f32>(0.5));
    let fp = floor(pp);
    pp = pp - fp;
    let q = vec2<i32>(fp);
    let b = easu_in(q + vec2<i32>(0, -1));
    let c = easu_in(q + vec2<i32>(1, -1));
    let e = easu_in(q + vec2<i32>(-1, 0));
    let f = easu_in(q);
    let g = easu_in(q + vec2<i32>(1, 0));
    let h = easu_in(q + vec2<i32>(2, 0));
    let i = easu_in(q + vec2<i32>(-1, 1));
    let j = easu_in(q + vec2<i32>(0, 1));
    let k = easu_in(q + vec2<i32>(1, 1));
    let l = easu_in(q + vec2<i32>(2, 1));
    let n = easu_in(q + vec2<i32>(0, 2));
    let o = easu_in(q + vec2<i32>(1, 2));
    let bl = luma2(b); let cl = luma2(c); let el = luma2(e); let fl = luma2(f);
    let gl = luma2(g); let hl = luma2(h); let il = luma2(i); let jl = luma2(j);
    let kl = luma2(k); let ll = luma2(l); let nl = luma2(n); let ol = luma2(o);
    var acc = EasuAcc(vec2<f32>(0.0), 0.0);
    acc = easu_set(acc, (1.0 - pp.x) * (1.0 - pp.y), bl, el, fl, gl, jl);
    acc = easu_set(acc, pp.x * (1.0 - pp.y), cl, fl, gl, hl, kl);
    acc = easu_set(acc, (1.0 - pp.x) * pp.y, fl, il, jl, kl, nl);
    acc = easu_set(acc, pp.x * pp.y, gl, jl, kl, ll, ol);
    var dir = acc.dir;
    var len = acc.len;
    let dir2 = dir * dir;
    var dir_r = dir2.x + dir2.y;
    let zero = dir_r < 1.0 / 32768.0;
    dir_r = rsq_lo(dir_r);
    if (zero) {
        dir_r = 1.0;
        dir.x = 1.0;
    }
    dir = dir * dir_r;
    len = len * 0.5;
    len = len * len;
    let stretch = (dir.x * dir.x + dir.y * dir.y) * rcp_lo(max(abs(dir.x), abs(dir.y)));
    let len2 = vec2<f32>(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp = rcp_lo(lob);
    let min4 = min(min(f, g), min(j, k));
    let max4 = max(max(f, g), max(j, k));
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    var w = 0.0;
    w = easu_tap(vec2<f32>(0.0, -1.0) - pp, dir, len2, lob, clp); sum = sum + b * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(1.0, -1.0) - pp, dir, len2, lob, clp); sum = sum + c * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(-1.0, 1.0) - pp, dir, len2, lob, clp); sum = sum + i * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(0.0, 1.0) - pp, dir, len2, lob, clp); sum = sum + j * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(0.0, 0.0) - pp, dir, len2, lob, clp); sum = sum + f * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(-1.0, 0.0) - pp, dir, len2, lob, clp); sum = sum + e * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(1.0, 1.0) - pp, dir, len2, lob, clp); sum = sum + k * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(2.0, 1.0) - pp, dir, len2, lob, clp); sum = sum + l * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(2.0, 0.0) - pp, dir, len2, lob, clp); sum = sum + h * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(1.0, 0.0) - pp, dir, len2, lob, clp); sum = sum + g * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(1.0, 2.0) - pp, dir, len2, lob, clp); sum = sum + o * w; wsum = wsum + w;
    w = easu_tap(vec2<f32>(0.0, 2.0) - pp, dir, len2, lob, clp); sum = sum + n * w; wsum = wsum + w;
    let pix = min(max4, max(min4, sum * (1.0 / wsum)));
    if (fsr.opts.y != 0.0) {
        return vec4<f32>(pix, 1.0);
    }
    return vec4<f32>(srtm_inv(pix) / exposure(), 1.0);
}

@fragment
fn fs_rcas(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let sp = vec2<i32>(floor(pos.xy));
    let size = fsr.sizes.zw;
    let b = load_clamped(sp + vec2<i32>(0, -1), size);
    let d = load_clamped(sp + vec2<i32>(-1, 0), size);
    let e = load_clamped(sp, size);
    let f = load_clamped(sp + vec2<i32>(1, 0), size);
    let h = load_clamped(sp + vec2<i32>(0, 1), size);
    let mn4 = min(min(b, d), min(f, h));
    let mx4 = max(max(b, d), max(f, h));
    let hit_min = min(mn4, e) * (vec3<f32>(1.0) / max(4.0 * mx4, vec3<f32>(1e-6)));
    let hit_max = (vec3<f32>(1.0) - max(mx4, e))
        * (vec3<f32>(1.0) / min(4.0 * mn4 - vec3<f32>(4.0), vec3<f32>(-1e-6)));
    let lobe3 = max(-hit_min, hit_max);
    let lobe = max(-FSR_RCAS_LIMIT, min(max3(lobe3), 0.0)) * clamp(fsr.opts.x, 0.0, 1.0);
    let rcp_l = rcp_med(4.0 * lobe + 1.0);
    let pix = (lobe * b + lobe * d + lobe * h + lobe * f + e) * rcp_l;
    return vec4<f32>(srtm_inv(pix) / exposure(), 1.0);
}
"#;

/// FSR 1 as a plugin: `post.fsr.easu` from the render size to the output, then `post.fsr.rcas`
/// when there is sharpening to do. Spatial, so post runs its TAA at the render size first.
#[derive(Default)]
pub struct FsrUpscaler {
    gpu: Option<FsrGpu>,
    /// Each view's parameters buffer.
    params: HashMap<ViewId, Buffer>,
}

struct FsrGpu {
    layout: BindGroupLayout,
    easu: PipelineHandle,
    rcas: PipelineHandle,
}

impl FsrUpscaler {
    pub const NAME: &'static str = "fsr";

    pub fn new() -> Self {
        Self::default()
    }
}

/// FSR's caps: 33% to 100%, spatial, sharpening.
pub const FSR_CAPS: UpscaleCaps = UpscaleCaps {
    min_scale: FSR_MIN_SCALE,
    max_scale: 1.0,
    temporal: false,
    sharpens: true,
    needs_exposure: true,
    added_latency_ms: 0.0,
};

/// The parameters block: sizes, then sharpness and whether EASU hands over to RCAS.
fn params_bytes(inputs: &UpscaleInputs, to_rcas: bool) -> Vec<u8> {
    let [rw, rh] = inputs.render_size;
    let [ow, oh] = inputs.output_size;
    [
        rw as f32,
        rh as f32,
        ow as f32,
        oh as f32,
        inputs.sharpness.clamp(0.0, 1.0),
        if to_rcas { 1.0 } else { 0.0 },
        0.0,
        0.0,
    ]
    .iter()
    .flat_map(|v| v.to_le_bytes())
    .collect()
}

impl Upscaler for FsrUpscaler {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Runs wherever post runs: plain fragment shaders, no extension.
    fn caps(&self, _device: &Device) -> Option<UpscaleCaps> {
        Some(FSR_CAPS)
    }

    /// Frees the gone view's parameters buffer (REND-46).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.params.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    fn destroy(&mut self, device: &Device) {
        for (_, buffer) in self.params.drain() {
            device.destroy_buffer(buffer);
        }
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let frag = ShaderStages::FRAGMENT;
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "post.fsr",
                vec![
                    BindGroupLayoutEntry::new(0, frag, BindingType::TEXTURE_2D_UNFILTERED),
                    BindGroupLayoutEntry::new(1, frag, BindingType::STORAGE_READ),
                    BindGroupLayoutEntry::new(2, frag, BindingType::UniformBuffer),
                ],
            ))?;
        let source = format!("{FULLSCREEN_WGSL}{FSR_WGSL}");
        let pipeline = |label: &str, entry: &str| {
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&source, "vs_fullscreen"));
            desc.fragment = Some(ctx.shaders.stage(&source, entry));
            desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
            desc.layouts = vec![layout];
            create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let easu = pipeline("post.fsr.easu", "fs_easu")?;
        let rcas = pipeline("post.fsr.rcas", "fs_rcas")?;
        self.gpu = Some(FsrGpu { layout, easu, rcas });
        Ok(())
    }

    fn add_passes(
        &mut self,
        device: &Device,
        graph: &mut RenderGraph,
        inputs: &UpscaleInputs,
        output: &str,
    ) {
        let Some(gpu) = &self.gpu else { return };
        let sharpen = inputs.sharpness > 0.0;
        let buffer = match self.params.get(&inputs.view) {
            Some(b) => *b,
            None => {
                let Ok(b) = device.create_buffer(&BufferDesc::new(
                    format!("post.fsr.params{}", inputs.view.0),
                    32,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                )) else {
                    return;
                };
                self.params.insert(inputs.view, b);
                b
            }
        };
        if device
            .write_buffer(buffer, 0, &params_bytes(inputs, sharpen))
            .is_err()
        {
            return;
        }
        let [ow, oh] = inputs.output_size;
        let easu_target = if sharpen {
            graph.create_texture(FSR_EASU, GraphTextureDesc::new(ow, oh, Format::Rgba16Float));
            FSR_EASU.to_string()
        } else {
            output.to_string()
        };
        let pass = |graph: &mut RenderGraph,
                    name: &str,
                    pipeline: PipelineHandle,
                    src: String,
                    dst: String| {
            let (layout, exposure, exposure_name) =
                (gpu.layout, inputs.exposure, inputs.exposure_name);
            graph.add_pass(name, InsertionPoint::Post, PassKind::Raster, move |pass| {
                let src = pass
                    .texture(&src)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(b) = pass.buffer(exposure_name) {
                    pass.read_buffer(b, BufferRead::Storage);
                }
                if let Some(dst) = pass.texture(&dst) {
                    pass.color_target(0, dst, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(src) = src.and_then(|t| ctx.texture(t)) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "post.fsr",
                        layout,
                        [
                            BindingResource::Texture(src),
                            BindingResource::buffer(exposure),
                            BindingResource::buffer(buffer),
                        ],
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            });
        };
        pass(
            graph,
            "post.fsr.easu",
            gpu.easu,
            inputs.color.clone(),
            easu_target.clone(),
        );
        if sharpen {
            pass(
                graph,
                "post.fsr.rcas",
                gpu.rcas,
                easu_target,
                output.to_string(),
            );
        }
    }
}

/// EASU's result when RCAS follows: the output size, in FSR's tonemapped space.
pub const FSR_EASU: &str = "post.fsr.easu";

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol * b.abs().max(1e-6)
    }

    #[test]
    fn the_reciprocals_are_the_headers() {
        for x in [0.01f32, 0.3, 1.0, 2.5, 17.0, 1000.0] {
            assert!(close(rcp_lo(x), 1.0 / x, 0.07), "rcp_lo {x}");
            // One Newton step from the magic number: within 0.4%.
            assert!(close(rcp_med(x), 1.0 / x, 0.004), "rcp_med {x}");
            assert!(close(rsq_lo(x), 1.0 / x.sqrt(), 0.05), "rsq_lo {x}");
        }
        // The magic numbers, bit for bit.
        assert_eq!(rcp_lo(1.0).to_bits(), 0x7ef0_7ebb - 1.0f32.to_bits());
        assert_eq!(rsq_lo(4.0).to_bits(), 0x5f34_7d74 - (4.0f32.to_bits() >> 1));
    }

    #[test]
    fn srtm_round_trips_and_keeps_the_ratio() {
        for c in [
            [0.0, 0.0, 0.0],
            [0.2, 0.5, 0.1],
            [3.0, 1.0, 0.5],
            [40.0, 20.0, 10.0],
        ] {
            let t = srtm(c);
            assert!(max3(t) < 1.0);
            let back = srtm_inv(t);
            for i in 0..3 {
                assert!(
                    (back[i] - c[i]).abs() <= 1e-4 * c[i].max(1.0),
                    "{c:?} {back:?}"
                );
            }
            if c[0] > 0.0 {
                assert!(close(t[1] / t[0], c[1] / c[0], 1e-5));
            }
        }
    }

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Vec<[f32; 3]> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect()
    }

    #[test]
    fn easu_keeps_flat_colour_and_stays_inside_its_four_nearest() {
        let flat = image(8, 8, |_, _| [0.3, 0.2, 0.1]);
        let load = |x: i32, y: i32| flat[(y.clamp(0, 7) * 8 + x.clamp(0, 7)) as usize];
        for y in 0..16 {
            for x in 0..16 {
                let c = easu(&load, [8, 8], [16, 16], [x, y]);
                for i in 0..3 {
                    assert!((c[i] - [0.3, 0.2, 0.1][i]).abs() < 1e-5, "{c:?}");
                }
            }
        }
        // A hard vertical edge: every output lies within its 2x2 neighbours (no ringing), and
        // stays sharper than a bilinear ramp.
        let edge = image(8, 8, |x, _| if x < 4 { [0.05; 3] } else { [0.8; 3] });
        let load = |x: i32, y: i32| edge[(y.clamp(0, 7) * 8 + x.clamp(0, 7)) as usize];
        let row: Vec<f32> = (0..16)
            .map(|x| easu(&load, [8, 8], [16, 16], [x, 5])[0])
            .collect();
        assert!(
            row.iter().all(|v| (0.05 - 1e-6..=0.8 + 1e-6).contains(v)),
            "{row:?}"
        );
        assert!(
            row.windows(2).all(|w| w[1] >= w[0] - 1e-6),
            "monotone {row:?}"
        );
        // Output pixels 7 and 8 straddle the edge: bilinear gives 0.33 and 0.52 there.
        assert!(row[6] < 0.1 && row[9] > 0.75, "{row:?}");
    }

    #[test]
    fn rcas_at_zero_changes_nothing_and_never_overshoots() {
        let img = image(8, 8, |x, y| {
            let v = ((x * 7 + y * 3) % 5) as f32 / 5.0 * 0.8 + 0.05;
            [v, v * 0.5, 0.2]
        });
        let load = |x: i32, y: i32| img[(y.clamp(0, 7) * 8 + x.clamp(0, 7)) as usize];
        for y in 0..8 {
            for x in 0..8 {
                let e = img[(y * 8 + x) as usize];
                let none = rcas(&load, [x, y], 0.0);
                for i in 0..3 {
                    // Only the resolve's approximate reciprocal: 0.4% at most. FsrUpscaler skips the
                    // pass at 0.
                    assert!(
                        (none[i] - e[i]).abs() < 4e-3 * e[i].max(0.01),
                        "{none:?} {e:?}"
                    );
                }
                let full = rcas(&load, [x, y], 1.0);
                assert!(
                    full.iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v)),
                    "{full:?}"
                );
            }
        }
        // All black and all white neighbours stay finite.
        let black = |_: i32, _: i32| [0.0f32; 3];
        assert!(rcas(&black, [0, 0], 1.0).iter().all(|v| v.is_finite()));
        let white = |_: i32, _: i32| [1.0f32; 3];
        assert!(rcas(&white, [0, 0], 1.0).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn fsr_upscale_keeps_flat_hdr_colour() {
        let img = image(16, 16, |_, _| [800.0, 400.0, 200.0]);
        let out = fsr_upscale(&img, [16, 16], [32, 32], 1.0 / 500.0, 0.5);
        assert_eq!(out.len(), 32 * 32);
        for c in out {
            assert!(
                close(c[0], 800.0, 2e-3) && close(c[2], 200.0, 2e-3),
                "{c:?}"
            );
        }
    }
}
