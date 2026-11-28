//! Run-time blending between baked time keys (LGT-36).
//!
//! A cell baked at several times of day (LGT-22) has a probe volume and a lightmap atlas per key.
//! At run time the renderer reads the two keys nearest the sun, blended by the rule LGT-31's relit
//! captures use for their sun terms ([`sun_key_shares`]), so probes, lightmaps and captures agree.
//! A key is named by the unit direction toward the sun at the time it was baked (from the game's
//! celestial model; below the horizon for a night key).
//!
//! Probes blend in a compute pass, `lighting.probe_blend`, into the one probe buffer every reader
//! uses: SH coefficients and shadow visibilities are linear, so the blend of the entries is the
//! blend of whatever a reader computes from them. Lightmaps blend in the lightmap pass, which reads
//! both keys' compressed atlases and blends the lit values, since the directional term is not
//! linear in the texels. [`blend_probe_entries`] and [`blend_lightmap_texel`] are the CPU twins.

use euc_math::Vec3;

use crate::captures::sun_key_shares;
use crate::lightmap::lightmap_irradiance;

/// Most keys a keyed set may hold: LGT-22's bake makes 1 to 8.
pub const MAX_TIME_KEYS: usize = 8;

/// The two baked keys lighting a sun and the second's weight: the blend is
/// `first·(1−weight) + second·weight`, with `first < second`. One key is `first == second`,
/// weight 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyBlend {
    pub first: usize,
    pub second: usize,
    pub weight: f32,
}

impl KeyBlend {
    /// Key `key` alone.
    pub fn single(key: usize) -> Self {
        Self {
            first: key,
            second: key,
            weight: 0.0,
        }
    }

    /// The two keys, `first` then `second`.
    pub fn keys(&self) -> [usize; 2] {
        [self.first, self.second]
    }

    /// The key with the larger share alone (the first on a tie): what blending off reads.
    pub fn nearest(&self) -> Self {
        Self::single(if self.weight > 0.5 {
            self.second
        } else {
            self.first
        })
    }

    /// The keys the blend reads: one when the weight is 0 or 1 or the keys are one.
    pub fn reads(&self) -> Vec<usize> {
        if self.first == self.second || self.weight <= 0.0 {
            vec![self.first]
        } else if self.weight >= 1.0 {
            vec![self.second]
        } else {
            vec![self.first, self.second]
        }
    }
}

fn is_present(present: &[bool], k: usize) -> bool {
    present.get(k).copied().unwrap_or(false)
}

/// The pair LGT-31's rule picks among the keys `present` names (a key past its end is absent):
/// the nearest key alone when the sun is on it or one key is present, else the two nearest by
/// angle, each weighted by the other's angle ([`sun_key_shares`]). `None` with no key present or
/// no sun direction.
pub fn key_blend(keys: &[Vec3], present: &[bool], to_sun: Vec3) -> Option<KeyBlend> {
    let loaded: Vec<usize> = (0..keys.len())
        .filter(|k| is_present(present, *k))
        .collect();
    let directions: Vec<Vec3> = loaded.iter().map(|k| keys[*k]).collect();
    match sun_key_shares(&directions, to_sun).as_slice() {
        [(i, _)] => Some(KeyBlend::single(loaded[*i])),
        [(i, si), (j, sj)] => {
            let (a, b) = (loaded[*i], loaded[*j]);
            Some(if a < b {
                KeyBlend {
                    first: a,
                    second: b,
                    weight: *sj,
                }
            } else {
                KeyBlend {
                    first: b,
                    second: a,
                    weight: *si,
                }
            })
        }
        _ => None,
    }
}

/// [`key_blend`], keeping `held` while its keys are present and the best pair's farther key is
/// not nearer the sun than the held pair's farther key by `hysteresis_deg`; a held pair's weight
/// follows the sun by the same rule between its two keys. A sun that hovers over a key then does
/// not swap the pair, and the keys it uploads, each frame. With no sun direction the held pair
/// stays. A hysteresis of 0 is [`key_blend`].
pub fn held_key_blend(
    held: Option<KeyBlend>,
    keys: &[Vec3],
    present: &[bool],
    to_sun: Vec3,
    hysteresis_deg: f32,
) -> Option<KeyBlend> {
    let held = held.filter(|h| {
        h.first < keys.len()
            && h.second < keys.len()
            && is_present(present, h.first)
            && is_present(present, h.second)
    });
    let to_sun = to_sun.normalize_or_zero();
    if to_sun == Vec3::ZERO {
        return held;
    }
    let best = key_blend(keys, present, to_sun)?;
    let Some(h) = held else {
        return Some(best);
    };
    if best.keys() == h.keys() || h.first == h.second || best.first == best.second {
        return Some(best);
    }
    let angle = |k: usize| {
        keys[k]
            .normalize_or_zero()
            .dot(to_sun)
            .clamp(-1.0, 1.0)
            .acos()
    };
    let far = |b: &KeyBlend| angle(b.first).max(angle(b.second));
    if far(&h) - far(&best) >= hysteresis_deg.max(0.0).to_radians() {
        return Some(best);
    }
    let (a, b) = (angle(h.first), angle(h.second));
    let weight = if a <= 1e-6 {
        0.0
    } else if b <= 1e-6 {
        1.0
    } else {
        a / (a + b)
    };
    Some(KeyBlend { weight, ..h })
}

/// The CPU twin of `lighting.probe_blend`: per component `a·(1−w) + b·w`, the probe buffer's
/// entries ([`crate::ProbeVolume::gpu_coefficients`]) of two keys blended. Weight 0 or less is
/// `a` and 1 or more is `b`, bit for bit; between, the GPU may fuse the multiply-add (one
/// rounding).
pub fn blend_probe_entries(a: &[[f32; 4]], b: &[[f32; 4]], weight: f32) -> Vec<[f32; 4]> {
    a.iter()
        .zip(b)
        .map(|(a, b)| {
            if weight <= 0.0 {
                *a
            } else if weight >= 1.0 {
                *b
            } else {
                std::array::from_fn(|c| a[c] * (1.0 - weight) + b[c] * weight)
            }
        })
        .collect()
}

/// What the lightmap pass samples from one key's atlas at a pixel: irradiance (lux), the
/// direction texel (`q × 0.5 + 0.5`, `a`) and the shadow mask.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightmapSample {
    pub irradiance: [f32; 3],
    pub direction: [f32; 4],
    pub mask: [f32; 4],
}

/// The CPU twin of the lightmap pass's blend: each key lit for shading normal `n`
/// ([`lightmap_irradiance`]), then `lit_a·(1−w) + lit_b·w`, and the masks the same way. A key
/// with no share is not read, so weight 0 is `a` alone and 1 is `b` alone, bit for bit.
pub fn blend_lightmap_texel(
    a: LightmapSample,
    b: LightmapSample,
    weight: f32,
    n: [f32; 3],
) -> ([f32; 3], [f32; 4]) {
    let mut lit = [0.0f32; 3];
    let mut mask = [0.0f32; 4];
    if weight < 1.0 {
        let l = lightmap_irradiance(a.irradiance, a.direction, n);
        lit = l.map(|c| c * (1.0 - weight));
        mask = a.mask.map(|c| c * (1.0 - weight));
    }
    if weight > 0.0 {
        let l = lightmap_irradiance(b.irradiance, b.direction, n);
        for c in 0..3 {
            lit[c] += l[c] * weight;
        }
        for (m, v) in mask.iter_mut().zip(b.mask) {
            *m += v * weight;
        }
    }
    (lit, mask)
}

/// What the time-key blend did (LGT-36), from [`crate::LightingHandle::time_key_stats`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimeKeyStats {
    /// The keyed probes' pair and weight in the probe buffer, `None` without keyed probes.
    pub probe_keys: Option<KeyBlend>,
    /// `lighting.probe_blend` passes run.
    pub probe_blends: u64,
    /// Each keyed atlas's pair and weight this frame.
    pub lightmap_keys: Vec<(crate::LightmapId, KeyBlend)>,
    /// Keys uploaded to the GPU, probe volumes and atlases.
    pub key_uploads: u64,
    /// The most keys any keyed set holds on the GPU now.
    pub resident_keys: u32,
    /// The direction toward the sun the keys followed last frame (`set_key_sun`'s, else the
    /// first directional light's): what a streamer picks the keys to load by (LGT-37).
    pub to_sun: Option<euc_math::Vec3>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arc(deg: f32) -> Vec3 {
        let r = deg.to_radians();
        Vec3::new(r.cos(), r.sin(), 0.0)
    }

    fn keys() -> Vec<Vec3> {
        // Out of order on purpose: the pair is ordered by index, not by angle.
        [10.0, 50.0, 30.0, 90.0, 70.0].map(arc).to_vec()
    }

    #[test]
    fn blend_follows_lgt31_shares() {
        let keys = keys();
        let all = vec![true; keys.len()];
        for step in 0..=200 {
            let sun = arc(step as f32 * 0.5);
            let blend = key_blend(&keys, &all, sun).unwrap();
            let shares = sun_key_shares(&keys, sun);
            let share = |k: usize| {
                shares
                    .iter()
                    .find(|(i, _)| *i == k)
                    .map_or(0.0, |(_, s)| *s)
            };
            assert!(blend.first <= blend.second);
            if shares.len() == 1 {
                assert_eq!(blend, KeyBlend::single(shares[0].0));
            } else {
                assert_ne!(blend.first, blend.second);
                assert_eq!(
                    blend.weight,
                    share(blend.second),
                    "sun at {}°",
                    step as f32 * 0.5
                );
                assert!((1.0 - blend.weight - share(blend.first)).abs() < 1e-6);
            }
        }
        // On a key: that key alone.
        assert_eq!(key_blend(&keys, &all, arc(30.0)), Some(KeyBlend::single(2)));
        // Between 10° and 30°, a quarter of the way: key 2 has a quarter.
        let b = key_blend(&keys, &all, arc(15.0)).unwrap();
        assert_eq!((b.first, b.second), (0, 2));
        assert!((b.weight - 0.25).abs() < 1e-4, "{}", b.weight);
        // One key: always it.
        for d in [0.0, 45.0, 170.0] {
            assert_eq!(
                key_blend(&keys[..1], &[true], arc(d)),
                Some(KeyBlend::single(0))
            );
        }
        assert_eq!(key_blend(&keys, &all, Vec3::ZERO), None);
        assert_eq!(key_blend(&[], &[], arc(10.0)), None);
    }

    #[test]
    fn absent_keys_are_skipped() {
        let keys = keys();
        // Key 2 (30°) is not loaded: the sun at 25° blends 10° and 50°.
        let present = [true, true, false, true, true];
        let b = key_blend(&keys, &present, arc(25.0)).unwrap();
        assert_eq!((b.first, b.second), (0, 1));
        assert!((b.weight - 15.0 / 40.0).abs() < 1e-4);
        assert_eq!(key_blend(&keys, &[false; 5], arc(25.0)), None);
        // A present list shorter than the keys leaves the rest absent.
        assert_eq!(
            key_blend(&keys, &[true], arc(60.0)),
            Some(KeyBlend::single(0))
        );
    }

    #[test]
    fn hysteresis_holds_the_pair_near_a_key() {
        let keys = keys();
        let all = vec![true; keys.len()];
        // Coming from 10°–30°, the sun passes 30° toward 50°.
        let held = key_blend(&keys, &all, arc(29.0));
        assert_eq!(held.map(|b| b.keys()), Some([0, 2]));
        let past = arc(30.3);
        assert_eq!(key_blend(&keys, &all, past).unwrap().keys(), [1, 2]);
        let kept = held_key_blend(held, &keys, &all, past, 1.0).unwrap();
        assert_eq!(kept.keys(), [0, 2]);
        // Its weight still follows the sun between its keys: nearly all key 2.
        assert!(kept.weight > 0.97 && kept.weight < 1.0, "{}", kept.weight);
        // Past the hysteresis the best pair takes over.
        let on = held_key_blend(Some(kept), &keys, &all, arc(31.5), 1.0).unwrap();
        assert_eq!(on.keys(), [1, 2]);
        // Zero hysteresis is the plain rule; an absent held key is let go; no sun holds.
        assert_eq!(
            held_key_blend(held, &keys, &all, past, 0.0),
            key_blend(&keys, &all, past)
        );
        let present = [false, true, true, true, true];
        assert_eq!(
            held_key_blend(held, &keys, &present, past, 5.0),
            key_blend(&keys, &present, past)
        );
        assert_eq!(held_key_blend(held, &keys, &all, Vec3::ZERO, 1.0), held);
        // Off: the key with the larger share.
        assert_eq!(kept.nearest(), KeyBlend::single(2));
        assert_eq!(
            KeyBlend {
                first: 0,
                second: 2,
                weight: 0.5
            }
            .nearest(),
            KeyBlend::single(0)
        );
    }

    #[test]
    fn probe_twin_end_keys_are_exact_and_the_midpoint_halves() {
        let a = vec![[1.25, -3.5, 0.1, 1.0], [7.0, 0.3, 2.0, 0.25]];
        let b = vec![[0.75, 2.5, 0.3, 1.0], [-1.0, 0.9, 6.0, 0.75]];
        assert_eq!(blend_probe_entries(&a, &b, 0.0), a);
        assert_eq!(blend_probe_entries(&a, &b, 1.0), b);
        let mid = blend_probe_entries(&a, &b, 0.5);
        for (m, (a, b)) in mid.iter().zip(a.iter().zip(&b)) {
            for c in 0..4 {
                assert!((m[c] - (a[c] + b[c]) / 2.0).abs() < 1e-6);
            }
        }
        // The validity word of a probe valid in both keys stays 1.
        assert_eq!(mid[0][3], 1.0);
    }

    #[test]
    fn lightmap_twin_blends_the_lit_values() {
        let a = LightmapSample {
            irradiance: [100.0, 80.0, 60.0],
            direction: [0.5, 1.0, 0.5, 1.0], // straight up
            mask: [1.0, 0.5, 0.0, 0.0],
        };
        let b = LightmapSample {
            irradiance: [40.0, 40.0, 40.0],
            direction: [1.0, 0.5, 0.5, 0.8], // along +x
            mask: [0.0, 0.5, 1.0, 0.0],
        };
        let n = [0.0, 1.0, 0.0];
        let la = lightmap_irradiance(a.irradiance, a.direction, n);
        let lb = lightmap_irradiance(b.irradiance, b.direction, n);
        assert_eq!(blend_lightmap_texel(a, b, 0.0, n), (la, a.mask));
        assert_eq!(blend_lightmap_texel(a, b, 1.0, n), (lb, b.mask));
        let (lit, mask) = blend_lightmap_texel(a, b, 0.5, n);
        for c in 0..3 {
            assert!((lit[c] - (la[c] + lb[c]) / 2.0).abs() < 1e-4);
        }
        assert_eq!(mask, [0.5, 0.5, 0.5, 0.0]);
        // Not the lit value of the mean texels: the directional term is not linear.
        let mean = LightmapSample {
            irradiance: std::array::from_fn(|c| (a.irradiance[c] + b.irradiance[c]) / 2.0),
            direction: std::array::from_fn(|c| (a.direction[c] + b.direction[c]) / 2.0),
            mask: [0.0; 4],
        };
        let wrong = lightmap_irradiance(mean.irradiance, mean.direction, n);
        assert!((wrong[0] - lit[0]).abs() > 1.0, "{wrong:?} {lit:?}");
    }
}
