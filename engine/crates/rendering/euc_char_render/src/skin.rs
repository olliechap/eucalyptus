//! The pre-integrated skin shading model (CHAR-02): its description for the materials
//! registry, its evaluation in the lighting resolve, the lookup table it reads, and the
//! per-vertex curvature characters write into its slot.
//!
//! A skinned character writes the G-buffer's model word as id [`SKIN_MODEL_ID`] with its
//! profile's family in parameter bits 0..4 (bits 4..7 are kept for CHAR-09 and written as 0),
//! and its curvature in the metallic slot: `clamp(curvature / SKIN_CURVATURE_MAX_INV_M, 0, 1)`.
//! Skin is a dielectric, so the slot is free. Lighting evaluates the pre-integrated diffuse
//! from layer `family` of the table [`SKIN_LUT`] by `n·l` and curvature, plus the standard GGX
//! specular of a dielectric. Transmission and the subsurface blur are later work (CHAR-09).
//!
//! The table is one `Rgba16Float` texture array of [`SKIN_LUT_SIZE`] × [`SKIN_LUT_SIZE`] texels
//! and [`SKIN_LUT_FAMILIES`] layers. Column `i` is `n·l = 2 (i + 0.5) / SIZE − 1`; row `j` is the
//! slot value `(j + 0.5) / SIZE`, so curvature `slot × SKIN_CURVATURE_MAX_INV_M`. Each texel is
//! Penner's ring integral of the clamped cosine under a diffusion profile, normalised by the
//! profile's own integral, so it never adds energy ([`skin_lut_layer`]). The weight along the
//! ring is `exp(−d/s) + exp(−d/3s)`, `r·R(r)` of a Burley-shaped profile, with `s` the family's
//! mean free path per channel and no albedo scaling; CHAR-14 aligns it with CHAR-09's kernel.

use euc_renderer::{ModelWeather, ShadingModelDesc, ShadingModelResource};

/// The skin model's id in the model word, assigned by the CHAR-02 review.
pub const SKIN_MODEL_ID: u8 = 1;
/// Parameter bits skin uses: 0..4 the family, 4..7 reserved for CHAR-09.
pub const SKIN_PARAM_BITS: u8 = 7;
/// Curvature that fills the metallic slot, in 1/m: a radius of 2.5 mm, the tightest a face
/// needs (ear rims and nostrils are 2 to 5 mm). Shared by the encoder, the table's curvature
/// axis and the evaluator; changing it changes the table, so it is a format constant.
pub const SKIN_CURVATURE_MAX_INV_M: f32 = 400.0;
/// Texels along each axis of the table.
pub const SKIN_LUT_SIZE: u32 = 256;
/// Profile families, one table layer each.
pub const SKIN_LUT_FAMILIES: u32 = 16;
/// The table's name in the render graph, where lighting looks it up.
pub const SKIN_LUT: &str = "char.skin_lut";
/// Samples along the ring per texel.
const RING_SAMPLES: usize = 128;

/// The skin model's evaluation in the lighting resolve (see `euc_renderer::shading_model`).
pub const SKIN_WGSL: &str = r#"
const SKIN_PI: f32 = 3.14159265;

fn skin_lut_at(x: i32, y: i32, layer: i32, last: vec2<i32>) -> vec3<f32> {
    return textureLoad(skin_lut, clamp(vec2<i32>(x, y), vec2<i32>(0), last), layer, 0).rgb;
}

// The pre-integrated diffuse falloff of `family` at `nl` and the slot's curvature, bilinear
// between texel centres. Without the table (the 1 x 1 fallback), the plain clamped cosine.
fn skin_falloff(nl: f32, slot: f32, family: u32) -> vec3<f32> {
    let dims = textureDimensions(skin_lut);
    if (dims.x < 2u) {
        return vec3<f32>(max(nl, 0.0));
    }
    let size = vec2<f32>(dims);
    let f = vec2<f32>((clamp(nl, -1.0, 1.0) * 0.5 + 0.5) * size.x, clamp(slot, 0.0, 1.0) * size.y) - 0.5;
    let i = vec2<i32>(floor(f));
    let t = f - floor(f);
    let last = vec2<i32>(dims) - 1;
    let layer = i32(min(family, textureNumLayers(skin_lut) - 1u));
    let a = mix(skin_lut_at(i.x, i.y, layer, last), skin_lut_at(i.x + 1, i.y, layer, last), t.x);
    let b = mix(skin_lut_at(i.x, i.y + 1, layer, last), skin_lut_at(i.x + 1, i.y + 1, layer, last), t.x);
    return mix(a, b, t.y);
}

fn skin_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let diffuse = base / SKIN_PI * skin_falloff(dot(n, l), slot, param & 15u);
    return diffuse + brdf_cos(n, v, l, vec3<f32>(0.0), roughness, 0.0);
}
"#;

/// The skin model's description, for the materials registry (`MaterialRuntime::
/// register_shading_model` in `euc_materials`), which hands it to lighting.
pub fn skin_shading_model() -> ShadingModelDesc {
    ShadingModelDesc {
        id: SKIN_MODEL_ID,
        name: "skin".into(),
        uses_metallic_slot: true,
        param_bits: SKIN_PARAM_BITS,
        lit_from_behind: false,
        // Skin holds no water: it only shines.
        weather: ModelWeather {
            darkens: 0,
            smooths: 40,
            snow: false,
        },
        extra_gbuffer_bytes: 0,
        wgsl: SKIN_WGSL.into(),
        direct_entry: "skin_direct".into(),
        resources: vec![ShadingModelResource {
            graph_name: SKIN_LUT.into(),
            wgsl_name: "skin_lut".into(),
        }],
    }
}

/// The skin parameter of `family`: its low four bits, with CHAR-09's bits 0.
pub fn skin_param(family: u8) -> u32 {
    u32::from(family & 15)
}

/// The metallic slot of a curvature in 1/m.
pub fn curvature_slot(curvature_inv_m: f32) -> f32 {
    if curvature_inv_m.is_nan() {
        return 0.0;
    }
    (curvature_inv_m / SKIN_CURVATURE_MAX_INV_M).clamp(0.0, 1.0)
}

/// Each vertex's curvature in 1/m (the mesh's units are metres): the mean over its edges of
/// `|(n_j − n_i)·(p_j − p_i)| / |p_j − p_i|²`, which is `1/r` everywhere on a sphere of radius
/// `r`. Computed once from the bind pose, so it works in any shading variant (no screen-space
/// derivatives). `normals` may be empty, then the mesh's area-weighted normals are used.
pub fn vertex_curvature(positions: &[[f32; 3]], normals: &[[f32; 3]], indices: &[u32]) -> Vec<f32> {
    let n = positions.len();
    let computed;
    let normals = if normals.len() == n {
        normals
    } else {
        computed =
            euc_renderer::MeshData::new(positions.to_vec(), indices.to_vec()).computed_normals();
        &computed[..]
    };
    let mut sum = vec![0.0f64; n];
    let mut count = vec![0u32; n];
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| {
        f64::from(a[0]) * f64::from(b[0])
            + f64::from(a[1]) * f64::from(b[1])
            + f64::from(a[2]) * f64::from(b[2])
    };
    for tri in indices.as_chunks::<3>().0 {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            let (a, b) = (a as usize, b as usize);
            if a >= n || b >= n {
                continue;
            }
            let dp = sub(positions[b], positions[a]);
            let len2 = dot(dp, dp);
            if len2 <= 1e-20 {
                continue;
            }
            let k = (dot(sub(normals[b], normals[a]), dp) / len2).abs();
            for v in [a, b] {
                sum[v] += k;
                count[v] += 1;
            }
        }
    }
    sum.iter()
        .zip(&count)
        .map(|(s, c)| {
            if *c == 0 {
                0.0
            } else {
                (s / f64::from(*c)) as f32
            }
        })
        .collect()
}

/// One layer of the table for a family whose mean free path is `mean_free_path_mm` (red,
/// green, blue): row-major, row `j` the curvature, column `i` `n·l` (see the module docs).
pub fn skin_lut_layer(mean_free_path_mm: [f32; 3]) -> Vec<[f32; 3]> {
    let size = SKIN_LUT_SIZE as usize;
    let mut out = vec![[0.0f32; 3]; size * size];
    let shape: [f64; 3] = mean_free_path_mm.map(|mm| (f64::from(mm) * 1e-3).max(1e-6));
    // Per channel: the ring angles, their cos and sin, and the profile's weight there.
    let mut cos_x = vec![0.0f64; RING_SAMPLES];
    let mut sin_x = vec![0.0f64; RING_SAMPLES];
    let mut weight = vec![0.0f64; RING_SAMPLES];
    for j in 0..size {
        let curvature = (j as f64 + 0.5) / size as f64 * f64::from(SKIN_CURVATURE_MAX_INV_M);
        let radius = 1.0 / curvature;
        for (c, s) in shape.iter().enumerate() {
            // The profile is below e^-10 of its peak past 30 s along the chord.
            let half = (30.0 * s / (2.0 * radius)).min(1.0).asin() * 2.0;
            let half = half.min(std::f64::consts::PI);
            let step = 2.0 * half / RING_SAMPLES as f64;
            let mut total = 0.0;
            for k in 0..RING_SAMPLES {
                let x = -half + (k as f64 + 0.5) * step;
                let d = 2.0 * radius * (x * 0.5).sin().abs();
                let w = (-d / s).exp() + (-d / (3.0 * s)).exp();
                cos_x[k] = x.cos();
                sin_x[k] = x.sin();
                weight[k] = w;
                total += w;
            }
            for i in 0..size {
                let nl = 2.0 * (i as f64 + 0.5) / size as f64 - 1.0;
                let (cos_t, sin_t) = (nl, (1.0 - nl * nl).max(0.0).sqrt());
                let value = if total > 0.0 {
                    let mut acc = 0.0;
                    for k in 0..RING_SAMPLES {
                        // cos(θ + x), clamped: the light the ring point at angle x receives.
                        let lit = cos_t * cos_x[k] - sin_t * sin_x[k];
                        acc += weight[k] * lit.max(0.0);
                    }
                    acc / total
                } else {
                    nl.max(0.0)
                };
                out[j * size + i][c] = value as f32;
            }
        }
    }
    out
}

/// The CPU twin of the WGSL lookup (`skin_falloff`) on one layer, before the f16 rounding the
/// texture adds.
pub fn skin_lut_sample(layer: &[[f32; 3]], nl: f32, slot: f32) -> [f32; 3] {
    let size = SKIN_LUT_SIZE as i32;
    let fx = (nl.clamp(-1.0, 1.0) * 0.5 + 0.5) * size as f32 - 0.5;
    let fy = slot.clamp(0.0, 1.0) * size as f32 - 0.5;
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
    let at = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, size - 1), y.clamp(0, size - 1));
        layer[(y * size + x) as usize]
    };
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
    };
    let a = lerp(at(x0, y0), at(x0 + 1, y0), tx);
    let b = lerp(at(x0, y0 + 1), at(x0 + 1, y0 + 1), tx);
    lerp(a, b, ty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::{decode_model_word, model_word, MODEL_PARAM_BITS};

    #[test]
    fn skin_lut_has_no_nan_and_energy_le_one() {
        let layer = skin_lut_layer([1.0, 0.45, 0.25]);
        let size = SKIN_LUT_SIZE as usize;
        assert_eq!(layer.len(), size * size);
        for (k, texel) in layer.iter().enumerate() {
            for v in texel {
                assert!(v.is_finite(), "texel {k} is {texel:?}");
                // A falloff above 1 would reflect more than the clamped cosine lets in.
                assert!((0.0..=1.0 + 1e-6).contains(v), "texel {k} is {texel:?}");
            }
        }
        // Nearly flat skin is the clamped cosine; tight curvature wraps light past the
        // terminator, red (the longest path) furthest.
        let flat = skin_lut_sample(&layer, 0.5, 0.0);
        assert!(
            (flat[0] - 0.5).abs() < 0.01 && (flat[2] - 0.5).abs() < 0.01,
            "{flat:?}"
        );
        let wrapped = skin_lut_sample(&layer, -0.1, 1.0);
        assert!(wrapped[0] > 0.01, "{wrapped:?}");
        assert!(
            wrapped[0] > wrapped[1] && wrapped[1] > wrapped[2],
            "{wrapped:?}"
        );
        assert_eq!(skin_lut_sample(&layer, -1.0, 0.0)[0], 0.0);
    }

    /// The table texel at `(i, j)` integrated independently: the clamped cosine under the
    /// profile over the whole ring by the midpoint rule on many samples, rather than over the
    /// table's truncated window (review note N5).
    fn reference_texel(path_mm: f64, i: usize, j: usize) -> f64 {
        let size = SKIN_LUT_SIZE as f64;
        let nl = 2.0 * (i as f64 + 0.5) / size - 1.0;
        let theta = nl.acos();
        let radius = 1.0 / ((j as f64 + 0.5) / size * f64::from(SKIN_CURVATURE_MAX_INV_M));
        let s = path_mm * 1e-3;
        let n = 200_000;
        let (mut lit, mut total) = (0.0, 0.0);
        for k in 0..n {
            let x = -std::f64::consts::PI + (k as f64 + 0.5) * std::f64::consts::TAU / n as f64;
            let d = 2.0 * radius * (x / 2.0).sin().abs();
            let w = (-d / s).exp() + (-d / (3.0 * s)).exp();
            lit += w * (theta + x).cos().max(0.0);
            total += w;
        }
        lit / total
    }

    #[test]
    #[allow(clippy::needless_range_loop)]
    fn skin_lut_matches_an_independent_integral() {
        let path = [1.0f32, 0.45, 0.25];
        let layer = skin_lut_layer(path);
        let size = SKIN_LUT_SIZE as usize;
        for (i, j) in [
            (10, 255),
            (100, 255),
            (120, 200),
            (127, 128),
            (140, 40),
            (200, 255),
            (60, 5),
        ] {
            for c in 0..3 {
                let want = reference_texel(f64::from(path[c]), i, j);
                let got = f64::from(layer[j * size + i][c]);
                assert!(
                    (got - want).abs() < 2e-3,
                    "texel ({i}, {j}) channel {c}: {got} against {want}"
                );
            }
        }
    }

    #[test]
    #[allow(clippy::needless_range_loop)]
    fn skin_lut_rises_with_n_dot_l_and_wraps_more_with_curvature() {
        let layer = skin_lut_layer([1.0, 0.45, 0.25]);
        let size = SKIN_LUT_SIZE as usize;
        for j in 0..size {
            for i in 1..size {
                for c in 0..3 {
                    assert!(
                        layer[j * size + i][c] >= layer[j * size + i - 1][c] - 1e-6,
                        "row {j} falls at column {i} channel {c}"
                    );
                }
            }
        }
        // Past the terminator (n·l < 0) a tighter curve lets in more light.
        for i in 0..size / 2 {
            for j in 1..size {
                for c in 0..3 {
                    assert!(
                        layer[j * size + i][c] >= layer[(j - 1) * size + i][c] - 1e-6,
                        "column {i} falls at row {j} channel {c}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_registered_model_layout_fits() {
        // Skin is the only model the engine registers today.
        let skin = skin_shading_model();
        assert!((1..=14).contains(&skin.id));
        assert!(u32::from(skin.param_bits) <= MODEL_PARAM_BITS);
        assert_eq!(skin.extra_gbuffer_bytes, 0);
        let word = model_word(skin.id, skin.max_param());
        let alpha = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(word as f32));
        assert_eq!(decode_model_word(alpha), (skin.id, skin.max_param()));
        assert_eq!(skin_param(0xff), 15, "only the family bits are written");
    }

    #[test]
    fn sphere_vertices_have_the_inverse_radius_as_curvature() {
        let r = 0.05f32;
        let (mut positions, mut normals, mut indices) = (Vec::new(), Vec::new(), Vec::new());
        let (rings, segments) = (8u32, 12u32);
        for i in 0..=rings {
            let theta = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..segments {
                let phi = std::f32::consts::TAU * j as f32 / segments as f32;
                let n = [
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                ];
                positions.push(n.map(|v| v * r));
                normals.push(n);
            }
        }
        for i in 0..rings {
            for j in 0..segments {
                let a = i * segments + j;
                let b = i * segments + (j + 1) % segments;
                indices.extend([a, a + segments, b, b, a + segments, b + segments]);
            }
        }
        for k in vertex_curvature(&positions, &normals, &indices) {
            assert!((k - 1.0 / r).abs() < 1e-3, "{k}");
        }
        assert_eq!(curvature_slot(20.0), 0.05);
        assert_eq!(curvature_slot(1e9), 1.0);
        assert_eq!(curvature_slot(f32::NAN), 0.0);
    }
}
