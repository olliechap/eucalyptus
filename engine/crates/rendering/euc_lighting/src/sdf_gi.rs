//! SDF GI in the resolve (LGT-41): the blend of the screen probes' diffuse indirect light with
//! the baked fallback, as a CPU twin of `RESOLVE_WGSL`'s arithmetic, the GI's reach, and the
//! GI's GPU memory.
//!
//! The resolve of the view the GI caches follow reads `lighting.screen_probes.diffuse` (rgb
//! irradiance, a validity weight). The weight it gives the probes is their validity times a fade
//! over the last [`SDF_GI_FADE`] of the reach (where the clipmap and the radiance cache end); the
//! rest is the baked fallback (a lightmap where one is drawn, else the probes or the sky). Where
//! the fallback is only the sky the probes' validity does not count, only whether any probe
//! serves the pixel (LGT-42): the sky is no answer indoors, and a crease's few agreeing probes
//! are. GTAO darkens the fallback; the probes' rays already see the occluders near them, so
//! GTAO darkens them only when `r.gi.screen_probe_gtao` is on. Without reflection captures the
//! specular's environment (the probes or the sky) is scaled by the screen probes' irradiance
//! over that source's, never brightened, and the probes' light beyond it is added as even
//! radiance ([`sdf_gi_specular`]), so a sealed room does not reflect the sky and a room lit by
//! its own lamps reflects them.

use std::f32::consts::PI;

use euc_rhi::{Buffer, Device, Texture};

use crate::radiance_cache::{RadianceCacheSettings, RADIANCE_CACHE_LEVELS};
use crate::sdf_clipmap::{ClipmapSettings, CLIPMAP_LEVELS};
use crate::settings::LightingSettings;

/// The share of the reach over which SDF GI fades to the baked fallback.
pub const SDF_GI_FADE: f32 = 0.2;

/// How far from the camera SDF GI reaches, metres: the smaller of the clipmap's and the
/// radiance cache's coarsest half side. Past it rays find neither field nor cache.
pub fn sdf_gi_reach_m(s: &LightingSettings) -> f32 {
    let clip = ClipmapSettings {
        resolution: s.sdf_clipmap_resolution,
        voxel_m: s.sdf_clipmap_voxel_m,
        update_cells: s.sdf_clipmap_update_cells,
    }
    .clamped();
    let rc = RadianceCacheSettings::from_lighting(s).clamped();
    let clip_half = clip.voxel(CLIPMAP_LEVELS - 1) * f64::from(clip.resolution) * 0.5;
    let rc_half = rc.spacing(RADIANCE_CACHE_LEVELS - 1) * f64::from(rc.probes) * 0.5;
    clip_half.min(rc_half) as f32
}

/// The weight of the screen probes at a pixel: their validity (0 to 1) where the fallback is
/// `baked` light (a lightmap or probes), else 1 wherever any probe serves it (validity above 0),
/// times a fade from 1 to 0 over the last [`SDF_GI_FADE`] of `reach_m` by the pixel's distance
/// from the camera. A reach of 0 fades nothing.
pub fn sdf_gi_weight(validity: f32, distance_m: f32, reach_m: f32, baked: bool) -> f32 {
    let mut v = validity.clamp(0.0, 1.0);
    if !baked {
        v = if v > 0.0 { 1.0 } else { 0.0 };
    }
    if reach_m <= 0.0 {
        return v;
    }
    let fade = ((reach_m - distance_m) / (SDF_GI_FADE * reach_m)).clamp(0.0, 1.0);
    v * fade
}

/// What the resolve knows at one pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfGiPixel {
    /// `lighting.screen_probes.diffuse` there: irradiance and validity.
    pub probes: [f32; 4],
    /// The baked fallback's irradiance: the lightmap's, or the probes' or the sky's.
    pub fallback: [f32; 3],
    /// Whether the fallback is baked light (a lightmap or probes), not only the sky.
    pub baked: bool,
    /// Distance from the camera, metres.
    pub distance_m: f32,
    /// The material's baked occlusion (the albedo target's alpha).
    pub material_ao: f32,
    /// GTAO there, 1 without it.
    pub gtao: f32,
}

/// The occluded diffuse irradiance the resolve multiplies by `albedo × (1 − metallic) / π`:
/// `fallback × (1 − w) × ao + probes × w × ao_p`, with `ao` the material's occlusion times GTAO
/// and `ao_p` the material's alone, or times GTAO with `gtao_on_probes`.
pub fn sdf_gi_diffuse(px: &SdfGiPixel, reach_m: f32, gtao_on_probes: bool) -> [f32; 3] {
    let w = sdf_gi_weight(px.probes[3], px.distance_m, reach_m, px.baked);
    let ao = px.material_ao * px.gtao;
    let ao_p = if gtao_on_probes { ao } else { px.material_ao };
    let mut out = [0.0; 3];
    for (c, o) in out.iter_mut().enumerate() {
        *o = px.fallback[c] * (1.0 - w) * ao + px.probes[c] * w * ao_p;
    }
    out
}

/// The specular's environment light without reflection captures, as a factor on it and
/// radiance added: `env × factor + add`. The factor (LGT-42) is per channel the screen
/// probes' irradiance over the irradiance of that environment (`ambient`: the probes' or the
/// sky's) at the pixel's normal, at most 1, blended in by the weight `w`, so a sealed room does
/// not reflect the sky. The added radiance (LGT-44) is the probes' irradiance beyond the
/// environment's over π, times `w`: the room's own light (its emitters and bounces), reflected
/// as even radiance, which a rough surface's lobe sees and a white furnace needs.
pub fn sdf_gi_specular(probes: [f32; 4], ambient: [f32; 3], w: f32) -> ([f32; 3], [f32; 3]) {
    let factor = std::array::from_fn(|c| {
        let ratio = (probes[c] / ambient[c].max(1e-4)).clamp(0.0, 1.0);
        1.0 + (ratio - 1.0) * w
    });
    let add = std::array::from_fn(|c| (probes[c] - ambient[c]).max(0.0) * (w / PI));
    (factor, add)
}

/// SDF GI's GPU memory, bytes (LGT-41): what [`crate::LightingHandle::gi_memory`] reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GiMemory {
    /// The surface cache's atlas layers and buffers, the global clipmap included.
    pub surface_cache: u64,
    /// The radiance cache's probes.
    pub radiance_cache: u64,
    /// The screen probes' buffers and history.
    pub screen_probes: u64,
}

impl GiMemory {
    pub fn total(&self) -> u64 {
        self.surface_cache + self.radiance_cache + self.screen_probes
    }
}

/// Bytes of a live buffer, 0 for a stale handle.
pub(crate) fn buffer_bytes(device: &Device, buffer: Buffer) -> u64 {
    device.buffer_desc(buffer).map_or(0, |d| d.size)
}

/// Bytes of a live texture's every mip and layer, 0 for a stale handle.
pub(crate) fn texture_bytes(device: &Device, texture: Texture) -> u64 {
    let Some(d) = device.texture_desc(texture) else {
        return 0;
    };
    let (bw, bh, _) = d.format.block_size();
    let block = u64::from(d.format.block_bytes());
    let mut total = 0;
    for mip in 0..u32::from(d.mip_levels.max(1)) {
        let w = (d.extent[0] >> mip).max(1);
        let h = (d.extent[1] >> mip).max(1);
        let z = (d.extent[2] >> mip).max(1);
        total += u64::from(w.div_ceil(bw)) * u64::from(h.div_ceil(bh)) * u64::from(z) * block;
    }
    total * u64::from(d.array_layers.max(1)) * u64::from(d.samples.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::QualityTier;

    #[test]
    fn the_weight_fades_with_validity_and_reach() {
        let baked = true;
        assert_eq!(sdf_gi_weight(1.0, 10.0, 100.0, baked), 1.0);
        assert_eq!(sdf_gi_weight(0.25, 10.0, 100.0, baked), 0.25);
        assert_eq!(sdf_gi_weight(2.0, 10.0, 100.0, baked), 1.0);
        assert_eq!(sdf_gi_weight(-1.0, 10.0, 100.0, baked), 0.0);
        // The last fifth of the reach fades linearly.
        assert_eq!(sdf_gi_weight(1.0, 80.0, 100.0, baked), 1.0);
        assert!((sdf_gi_weight(1.0, 90.0, 100.0, baked) - 0.5).abs() < 1e-6);
        assert_eq!(sdf_gi_weight(1.0, 100.0, 100.0, baked), 0.0);
        assert_eq!(sdf_gi_weight(1.0, 500.0, 100.0, baked), 0.0);
        assert_eq!(sdf_gi_weight(0.5, 500.0, 0.0, baked), 0.5);
        // With only the sky behind them, any probe serving the pixel is taken whole (LGT-42).
        assert_eq!(sdf_gi_weight(0.25, 10.0, 100.0, false), 1.0);
        assert_eq!(sdf_gi_weight(0.0, 10.0, 100.0, false), 0.0);
        assert!((sdf_gi_weight(0.25, 90.0, 100.0, false) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_specular_reflects_the_room_s_light() {
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4);
        // A sealed room: the probes see a tenth of the sky's light, so its reflection keeps a
        // tenth and nothing is added.
        let (f, a) = sdf_gi_specular([10.0, 20.0, 0.0, 1.0], [100.0, 100.0, 100.0], 1.0);
        assert!(near(f, [0.1, 0.2, 0.0]) && near(a, [0.0; 3]), "{f:?} {a:?}");
        // Outdoors beside a sunlit wall: the sky's reflection whole, and the light beyond the
        // sky's added as even radiance.
        let (f, a) = sdf_gi_specular([300.0, 100.0, 50.0, 1.0], [100.0, 100.0, 50.0], 1.0);
        assert!(
            near(f, [1.0; 3]) && near(a, [200.0 / PI, 0.0, 0.0]),
            "{f:?} {a:?}"
        );
        // No weight, no change; half the weight, half of each.
        let (f, a) = sdf_gi_specular([300.0; 4], [100.0; 3], 0.0);
        assert!(near(f, [1.0; 3]) && near(a, [0.0; 3]));
        let (f, a) = sdf_gi_specular([10.0; 4], [100.0; 3], 0.5);
        assert!(near(f, [0.55; 3]) && near(a, [0.0; 3]));
        // A white furnace under a black sky: its own light, E / π.
        let (f, a) = sdf_gi_specular([600.0; 4], [0.0; 3], 1.0);
        assert!(near(f, [1.0; 3]) && near(a, [600.0 / PI; 3]), "{f:?} {a:?}");
    }

    #[test]
    fn the_blend_keeps_energy() {
        let px = |validity: f32| SdfGiPixel {
            probes: [100.0, 50.0, 10.0, validity],
            fallback: [20.0, 40.0, 60.0],
            baked: true,
            distance_m: 5.0,
            material_ao: 1.0,
            gtao: 1.0,
        };
        assert_eq!(sdf_gi_diffuse(&px(0.0), 100.0, false), [20.0, 40.0, 60.0]);
        assert_eq!(sdf_gi_diffuse(&px(1.0), 100.0, false), [100.0, 50.0, 10.0]);
        let half = sdf_gi_diffuse(&px(0.5), 100.0, false);
        assert_eq!(half, [60.0, 45.0, 35.0]);
        for v in [0.0, 0.1, 0.3, 0.7, 1.0] {
            let out = sdf_gi_diffuse(&px(v), 100.0, false);
            for (c, o) in out.iter().enumerate() {
                let hi = px(v).probes[c].max(px(v).fallback[c]);
                let lo = px(v).probes[c].min(px(v).fallback[c]);
                assert!(*o <= hi + 1e-4 && *o >= lo - 1e-4, "{v} {c}");
            }
        }
        // GTAO darkens the fallback, and the probes only when asked.
        let occluded = SdfGiPixel {
            gtao: 0.5,
            material_ao: 0.8,
            ..px(0.5)
        };
        let a = sdf_gi_diffuse(&occluded, 100.0, false);
        assert!((a[0] - (20.0 * 0.5 * 0.4 + 100.0 * 0.5 * 0.8)).abs() < 1e-4);
        let b = sdf_gi_diffuse(&occluded, 100.0, true);
        assert!((b[0] - (20.0 * 0.5 * 0.4 + 100.0 * 0.5 * 0.4)).abs() < 1e-4);
    }

    #[test]
    fn the_reach_is_the_smaller_window() {
        // Medium: a 64-voxel clipmap of 0.5 m (32 m at the finest level, 256 m at the coarsest)
        // and 16 probes of 2 m (32 m, 256 m): half of 256 m.
        let medium = LightingSettings::for_tier(QualityTier::Medium);
        assert_eq!(sdf_gi_reach_m(&medium), 128.0);
        let high = LightingSettings::for_tier(QualityTier::High);
        assert_eq!(sdf_gi_reach_m(&high), 128.0);
        let small = LightingSettings {
            radiance_cache_probes: 8,
            ..medium
        };
        assert_eq!(sdf_gi_reach_m(&small), 64.0);
    }
}
