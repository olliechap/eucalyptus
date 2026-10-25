//! Physical light units and the CPU mirror of the shading maths (LIGHT-D4).
//!
//! Lighting works in linear radiometric-looking photometric units: luminous power in lumens
//! (lm), luminous intensity in candela (cd = lm/sr), illuminance in lux (lx = lm/m²) and
//! luminance in nits (cd/m²). The HDR target holds luminance; exposure is post's job.
//!
//! The functions here match the WGSL in [`crate::shaders`] term for term, so tests can predict
//! what a pixel should hold.

use std::f32::consts::PI;

use euc_math::Vec3;

/// Luminous intensity of an isotropic point light: `I = Φ / 4π`.
pub fn point_intensity_cd(lumens: f32) -> f32 {
    lumens / (4.0 * PI)
}

/// Luminous power of an isotropic point light of `candela`.
pub fn point_lumens(candela: f32) -> f32 {
    candela * 4.0 * PI
}

/// Solid angle of a cone with half-angle `outer_angle_rad`.
pub fn cone_solid_angle(outer_angle_rad: f32) -> f32 {
    2.0 * PI * (1.0 - outer_angle_rad.clamp(1e-4, PI).cos())
}

/// Luminous intensity of a spot light whose power leaves through a cone of half-angle
/// `outer_angle_rad`: `I = Φ / 2π(1 − cos θ)`. Narrowing the cone makes it brighter.
pub fn spot_intensity_cd(lumens: f32, outer_angle_rad: f32) -> f32 {
    lumens / cone_solid_angle(outer_angle_rad)
}

/// Luminous power of a spot light of `candela` over its cone.
pub fn spot_lumens(candela: f32, outer_angle_rad: f32) -> f32 {
    candela * cone_solid_angle(outer_angle_rad)
}

/// Illuminance `distance` metres from a source of `candela`, facing it: `E = I / d²`.
pub fn illuminance_lux(candela: f32, distance_m: f32) -> f32 {
    candela / (distance_m * distance_m).max(1e-8)
}

/// Luminance of a white Lambertian surface lit by `lux`: `L = ρE / π`.
pub fn lambert_luminance_nits(albedo: f32, lux: f32) -> f32 {
    albedo * lux / PI
}

/// Illuminance a Lambertian surface of `albedo` needs to show `nits`.
pub fn lux_for_luminance(albedo: f32, nits: f32) -> f32 {
    nits * PI / albedo.max(1e-8)
}

/// Luminance of a uniformly emitting sphere of radius `radius_m` with power `lumens`:
/// `L = Φ / 4π²r²`.
pub fn sphere_luminance_nits(lumens: f32, radius_m: f32) -> f32 {
    lumens / (4.0 * PI * PI * (radius_m * radius_m).max(1e-8))
}

/// Luminance of a flat Lambertian emitter of `area_m2` per face giving `lumens` in total:
/// `L = Φ / (π A sides)`.
pub fn area_luminance_nits(lumens: f32, area_m2: f32, two_sided: bool) -> f32 {
    let sides = if two_sided { 2.0 } else { 1.0 };
    lumens / (PI * area_m2.max(1e-8) * sides)
}

/// Luminous power of a flat Lambertian emitter of `nits` and `area_m2` per face:
/// `Φ = π L A sides`.
pub fn area_lumens(nits: f32, area_m2: f32, two_sided: bool) -> f32 {
    let sides = if two_sided { 2.0 } else { 1.0 };
    PI * nits * area_m2 * sides
}

/// Rec. 709 luminance of a linear colour.
pub fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// The linear Rec. 709 colour of a black body at `kelvin` (clamped to 1667–25000 K), scaled to
/// luminance 1. Planckian locus from Kim et al. 2002.
pub fn kelvin_to_rgb(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1667.0, 25000.0) as f64;
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.266_123_9e9 / t3 - 0.234_358_9e6 / t2 + 0.877_695_6e3 / t + 0.179_910
    } else {
        -3.025_846_9e9 / t3 + 2.107_037_9e6 / t2 + 0.222_634_7e3 / t + 0.240_390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.106_381_4 * x3 - 1.348_110_20 * x2 + 2.185_558_32 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x3 - 1.374_185_93 * x2 + 2.091_370_15 * x - 0.167_488_67
    } else {
        3.081_758_0 * x3 - 5.873_386_70 * x2 + 3.751_129_97 * x - 0.370_014_83
    };
    let (cx, cy, cz) = (x / y, 1.0, (1.0 - x - y) / y);
    let r = 3.240_454_2 * cx - 1.537_138_5 * cy - 0.498_531_4 * cz;
    let g = -0.969_266_0 * cx + 1.876_010_8 * cy + 0.041_556_0 * cz;
    let b = 0.055_643_4 * cx - 0.204_025_9 * cy + 1.057_225_2 * cz;
    let rgb = [r.max(0.0) as f32, g.max(0.0) as f32, b.max(0.0) as f32];
    let l = luminance(rgb).max(1e-6);
    rgb.map(|c| c / l)
}

/// Windowed inverse-square falloff (Karis 2013): `(1 − (d/r)⁴)² / d²`, zero at `range_m`.
pub fn distance_attenuation(distance_m: f32, range_m: f32) -> f32 {
    let d2 = distance_m * distance_m;
    let ratio = d2 / (range_m * range_m).max(1e-8);
    let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
    window * window / d2.max(1e-4)
}

/// Scale and offset that turn a cosine to the spot axis into a 0..1 cone factor.
pub fn spot_scale_offset(inner_angle_rad: f32, outer_angle_rad: f32) -> (f32, f32) {
    let cos_outer = outer_angle_rad.cos();
    let cos_inner = inner_angle_rad.min(outer_angle_rad).cos();
    let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
    (scale, -cos_outer * scale)
}

/// Smooth cone falloff between the inner and outer angles, squared.
pub fn spot_attenuation(cos_to_axis: f32, scale: f32, offset: f32) -> f32 {
    let a = (cos_to_axis * scale + offset).clamp(0.0, 1.0);
    a * a
}

/// The surface the BRDF shades: linear base colour, perceptual roughness, metalness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceParams {
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
}

/// Outgoing luminance per lux of light arriving along `l` (unit, towards the light) at a
/// surface with normal `n`, seen along `v` (unit, towards the eye): Lambert diffuse plus GGX
/// specular with height-correlated Smith visibility and Schlick Fresnel, times `n·l`.
pub fn brdf_cos(n: Vec3, v: Vec3, l: Vec3, surface: &SurfaceParams) -> [f32; 3] {
    let nl = n.dot(l).max(0.0);
    if nl <= 0.0 {
        return [0.0; 3];
    }
    let nv = n.dot(v).abs().max(1e-4);
    let h = (v + l).normalize_or_zero();
    let nh = n.dot(h).clamp(0.0, 1.0);
    let vh = v.dot(h).clamp(0.0, 1.0);
    let roughness = surface.roughness.clamp(0.045, 1.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let f = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (PI * f * f);
    let gv = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
    let gl = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
    let vis = 0.5 / (gv + gl).max(1e-5);
    let fresnel_weight = (1.0 - vh).powi(5);
    let mut out = [0.0; 3];
    for (i, value) in out.iter_mut().enumerate() {
        let base = surface.base_color[i];
        let f0 = 0.04 * (1.0 - surface.metallic) + base * surface.metallic;
        let fresnel = f0 + (1.0 - f0) * fresnel_weight;
        let diffuse = base * (1.0 - surface.metallic) / PI;
        *value = (diffuse + d * vis * fresnel) * nl;
    }
    out
}

/// Irradiance on a surface with normal `n` from a sky that is `up` above the horizon and `down`
/// below it (both radiance): `E = π(up(1 + n_y) + down(1 − n_y)) / 2`. Exact for this sky.
pub fn hemisphere_irradiance(up: [f32; 3], down: [f32; 3], n: Vec3) -> [f32; 3] {
    let t = 0.5 + 0.5 * n.y.clamp(-1.0, 1.0);
    [0, 1, 2].map(|i| PI * (up[i] * t + down[i] * (1.0 - t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(a: f32, b: f32) -> f32 {
        (a - b).abs() / b.abs().max(1e-12)
    }

    #[test]
    fn forward_brdf_matches_brdf_cos() {
        // The translucency pass's BRDF (REND-07) is this one split into diffuse and specular.
        use euc_renderer::translucency::twin;
        let base = [0.9, 0.5, 0.1];
        let n = Vec3::new(0.0, 0.0, 1.0);
        // A unit vector at `cos` to n, `azimuth` round it.
        let at = |cos: f32, azimuth: f32| {
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            Vec3::new(sin * azimuth.cos(), sin * azimuth.sin(), cos)
        };
        let mut checked = 0;
        for nl in [0.05, 0.3, 0.7, 1.0] {
            for nv in [0.05, 0.3, 0.7, 1.0] {
                for azimuth in [0.0, 1.3] {
                    let (l, v) = (at(nl, 0.0), at(nv, azimuth));
                    for roughness in [0.0, 0.045, 0.3, 0.7, 1.0] {
                        for metallic in [0.0, 1.0] {
                            let surface = SurfaceParams {
                                base_color: base,
                                roughness,
                                metallic,
                            };
                            let want = brdf_cos(n, v, l, &surface);
                            let (d, s) = twin::brdf(n, v, l, base, roughness, metallic);
                            for i in 0..3 {
                                let got = d[i] + s[i];
                                assert!(
                                    (got - want[i]).abs() <= 1e-5 * want[i].abs().max(1.0),
                                    "nl {nl} nv {nv} az {azimuth} r {roughness} m {metallic}: \
                                     {got} vs {}",
                                    want[i]
                                );
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 320);
    }

    #[test]
    fn unit_conversions_round_trip() {
        // A 1000 lm bulb: 79.577 cd, 7.9577 lx at 1 m... at √10 m.
        let cd = point_intensity_cd(1000.0);
        assert!(rel(cd, 79.577_47) < 1e-5);
        assert!(rel(point_lumens(cd), 1000.0) < 1e-5);
        assert!(rel(illuminance_lux(cd, 10f32.sqrt()), 7.957_747) < 1e-5);
        // A 60° spot (30° half-angle) puts the same power into 0.8418 sr.
        let spot = spot_intensity_cd(1000.0, 30f32.to_radians());
        assert!(rel(spot, 1000.0 / 0.841_787_2) < 1e-5);
        assert!(rel(spot_lumens(spot, 30f32.to_radians()), 1000.0) < 1e-5);
        // A hemisphere cone is half the sphere: twice the point intensity.
        assert!(rel(spot_intensity_cd(1000.0, PI / 2.0), 2.0 * cd) < 1e-5);
        // 100 000 lx sun on 18% grey reads 5730 nits, and back.
        let nits = lambert_luminance_nits(0.18, 100_000.0);
        assert!(rel(nits, 5_729.578) < 1e-5);
        assert!(rel(lux_for_luminance(0.18, nits), 100_000.0) < 1e-5);
        // A 1 cm sphere of 1000 lm.
        assert!(rel(sphere_luminance_nits(1000.0, 0.01), 253_302.97) < 1e-4);
    }

    #[test]
    fn area_units_round_trip() {
        // A 2 m² one-sided panel of 1000 lm shows 159.15 nits.
        let nits = area_luminance_nits(1000.0, 2.0, false);
        assert!(rel(nits, 159.154_94) < 1e-5);
        assert!(rel(area_lumens(nits, 2.0, false), 1000.0) < 1e-5);
        // Two faces share the power.
        assert!(rel(area_luminance_nits(1000.0, 2.0, true), nits * 0.5) < 1e-6);
        assert!(rel(area_lumens(nits, 2.0, true), 2000.0) < 1e-5);
    }

    #[test]
    fn colour_temperature_is_white_near_6500k_and_warm_below() {
        let d65 = kelvin_to_rgb(6504.0);
        for c in d65 {
            assert!((c - 1.0).abs() < 0.06, "{d65:?}");
        }
        let tungsten = kelvin_to_rgb(2700.0);
        assert!(tungsten[0] > tungsten[1] && tungsten[1] > tungsten[2]);
        assert!((luminance(tungsten) - 1.0).abs() < 1e-4);
        let sky = kelvin_to_rgb(12_000.0);
        assert!(sky[2] > sky[0]);
    }

    #[test]
    fn falloff_is_inverse_square_inside_the_range_and_zero_at_it() {
        let near = distance_attenuation(1.0, 100.0);
        let far = distance_attenuation(2.0, 100.0);
        assert!(rel(near / far, 4.0) < 1e-3);
        assert_eq!(distance_attenuation(10.0, 10.0), 0.0);
        assert!(distance_attenuation(9.0, 10.0) < distance_attenuation(5.0, 10.0));
        let (scale, offset) = spot_scale_offset(0.3, 0.5);
        assert_eq!(spot_attenuation(0.3f32.cos() + 0.01, scale, offset), 1.0);
        assert_eq!(spot_attenuation(0.6f32.cos(), scale, offset), 0.0);
        assert!(spot_attenuation(0.4f32.cos(), scale, offset) > 0.0);
    }

    #[test]
    fn brdf_conserves_energy_for_a_white_rough_surface() {
        // Integrate the cosine-weighted BRDF over the hemisphere for a white Lambertian surface:
        // the diffuse part reflects at most (1 - F) of the light.
        let surface = SurfaceParams {
            base_color: [1.0; 3],
            roughness: 1.0,
            metallic: 0.0,
        };
        let n = Vec3::Y;
        let v = Vec3::new(0.0, 1.0, 0.0);
        let steps = 128;
        let mut total = 0.0;
        for i in 0..steps {
            for j in 0..steps * 2 {
                let theta = (i as f32 + 0.5) / steps as f32 * PI / 2.0;
                let phi = (j as f32 + 0.5) / (steps * 2) as f32 * 2.0 * PI;
                let l = Vec3::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                );
                let d_omega = theta.sin() * (PI / 2.0 / steps as f32) * (PI / steps as f32);
                total += brdf_cos(n, v, l, &surface)[0] * d_omega;
            }
        }
        assert!(total > 0.95 && total < 1.08, "albedo {total}");
        let e = hemisphere_irradiance([1.0; 3], [0.0; 3], Vec3::Y);
        assert!(rel(e[0], PI) < 1e-6);
        let side = hemisphere_irradiance([1.0; 3], [0.0; 3], Vec3::X);
        assert!(rel(side[0], PI / 2.0) < 1e-6);
    }
}
