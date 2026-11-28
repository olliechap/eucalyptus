//! Lightmaps at run time (LGT-21): the cooked atlas `euc_lighting_bake` makes (LGT-20's `MLMP`,
//! read here so a game can load it without the bake crate), the receivers that place a GPU-scene
//! instance in an atlas, and the CPU twins of what the lightmap pass and the resolve do with it.
//!
//! An atlas texel holds, like a probe, everything arriving at its surface but the direct sun and
//! point lights: the irradiance `E` in lux about the face normal, the luminance-weighted mean
//! direction `q` of that light with `a = 0.5 + 0.5 n_face·q` beside it, and a shadow mask: the
//! share of the texel that sees each static light, the sun first when the bake had one, then the
//! bake scene's first point lights. A shading normal `n` sees `E (0.5 + 0.5 n·q) / a`
//! ([`lightmap_irradiance`]).

use euc_asset_format::{CookedTexture, TextureFormat};
use euc_ecs::Component;
use euc_renderer::InstanceId;

use crate::LightingError;

/// Lights a shadow mask holds: the sun, then point lights.
pub const SHADOW_MASK_LIGHTS: usize = 4;
/// Most rects one atlas may hold.
pub const MAX_LIGHTMAP_RECTS: u32 = 1 << 20;
/// The least `a` the directional term divides by. A texel's light arrives from above its face, so
/// `n_face·q ≥ 0` and `a ≥ 0.5`; only block compression and the padding fill go below, by a few
/// hundredths, so this floor never changes a sound texel and keeps a damaged one finite.
pub const MIN_REBALANCE: f32 = 0.25;

const LIGHTMAP_MAGIC: [u8; 4] = *b"MLMP";
const VERSION: u16 = 1;

/// A cooked lightmap atlas: `euc_lighting_bake`'s lightmap bake step's output (`MLMP` v1).
#[derive(Clone, Debug, PartialEq)]
pub struct Lightmap {
    pub width: u32,
    pub height: u32,
    /// Per instance, `[x, y, side]` in texels.
    pub rects: Vec<[u32; 3]>,
    /// The shadow mask's first channel is the sun.
    pub shadow_sun: bool,
    /// Point lights in the shadow mask after the sun, the bake scene's first ones.
    pub shadow_points: u32,
    /// BC6H unsigned, one level: irradiance in lux.
    pub irradiance: CookedTexture,
    /// BC7 linear, one level: `q × 0.5 + 0.5`, and `0.5 + 0.5 n_face·q` in alpha.
    pub direction: CookedTexture,
    /// BC7 linear, one level: the shadow mask.
    pub shadow: CookedTexture,
}

/// `[scale_u, scale_v, offset_u, offset_v]` of `rect` in a `width × height` atlas.
pub fn rect_scale_offset(rect: [u32; 3], width: u32, height: u32) -> [f32; 4] {
    let [x, y, side] = rect;
    [
        side as f32 / width as f32,
        side as f32 / height as f32,
        x as f32 / width as f32,
        y as f32 / height as f32,
    ]
}

impl Lightmap {
    /// An atlas of this size, rects and mask channels with no texels: a streamed atlas's layout
    /// before any key is loaded (LGT-37).
    pub fn layout(
        width: u32,
        height: u32,
        rects: Vec<[u32; 3]>,
        shadow_sun: bool,
        shadow_points: u32,
    ) -> Self {
        let texture = |format| CookedTexture {
            name: "layout".into(),
            format,
            usage: euc_asset_format::TextureUsage::Linear,
            width,
            height,
            mips: vec![Vec::new()],
        };
        Self {
            width,
            height,
            rects,
            shadow_sun,
            shadow_points,
            irradiance: texture(TextureFormat::Bc6h),
            direction: texture(TextureFormat::Bc7),
            shadow: texture(TextureFormat::Bc7),
        }
    }

    /// `[scale_u, scale_v, offset_u, offset_v]`: an instance's lightmap UV `uv` is at
    /// `uv × scale + offset` in the atlas.
    pub fn scale_offset(&self, instance: usize) -> [f32; 4] {
        rect_scale_offset(self.rects[instance], self.width, self.height)
    }

    /// Mask channels in use: the sun's, then the point lights'.
    pub fn mask_channels(&self) -> usize {
        usize::from(self.shadow_sun) + self.shadow_points as usize
    }

    /// `magic "MLMP", version u16`, width u32, height u32, a sun flag byte, shadow points u32,
    /// counted rects (x, y, side u32), then the irradiance, direction and shadow textures, each
    /// a length u32 and its `MTEX` bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Vec::new();
        let u32 = |w: &mut Vec<u8>, v: u32| w.extend_from_slice(&v.to_le_bytes());
        w.extend_from_slice(&LIGHTMAP_MAGIC);
        w.extend_from_slice(&VERSION.to_le_bytes());
        u32(&mut w, self.width);
        u32(&mut w, self.height);
        w.push(u8::from(self.shadow_sun));
        u32(&mut w, self.shadow_points);
        u32(&mut w, self.rects.len() as u32);
        for r in &self.rects {
            for v in r {
                u32(&mut w, *v);
            }
        }
        for t in [&self.irradiance, &self.direction, &self.shadow] {
            let bytes = t.encode();
            u32(&mut w, bytes.len() as u32);
            w.extend_from_slice(&bytes);
        }
        w
    }

    /// Reads [`Self::encode`] and checks it; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, LightingError> {
        let bad = |why: &str| LightingError::BadLightmap(why.to_string());
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != LIGHTMAP_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
            return Err(bad("not a lightmap of this version"));
        }
        let (width, height) = (r.u32()?, r.u32()?);
        let shadow_sun = match r.take(1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(bad("bad sun flag")),
        };
        let shadow_points = r.u32()?;
        let count = r.u32()?;
        if count > MAX_LIGHTMAP_RECTS || count as usize * 12 > bytes.len() - r.at {
            return Err(bad("a list is longer than the bytes"));
        }
        let mut rects = Vec::with_capacity(count as usize);
        for _ in 0..count {
            rects.push([r.u32()?, r.u32()?, r.u32()?]);
        }
        let mut texture = || -> Result<CookedTexture, LightingError> {
            let len = r.u32()? as usize;
            CookedTexture::decode(r.take(len)?).map_err(|e| bad(&e.to_string()))
        };
        let (irradiance, direction, shadow) = (texture()?, texture()?, texture()?);
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        let lightmap = Self {
            width,
            height,
            rects,
            shadow_sun,
            shadow_points,
            irradiance,
            direction,
            shadow,
        };
        lightmap.check()?;
        Ok(lightmap)
    }

    /// Refuses an atlas whose textures do not match it, whose rects leave it, or whose mask
    /// holds more than [`SHADOW_MASK_LIGHTS`].
    pub fn check(&self) -> Result<(), LightingError> {
        let bad = |why: &str| Err(LightingError::BadLightmap(why.to_string()));
        if self.width == 0 || self.height == 0 {
            return bad("the atlas is empty");
        }
        let sized = |t: &CookedTexture, f| {
            t.format == f && t.width == self.width && t.height == self.height && t.mips.len() == 1
        };
        if !sized(&self.irradiance, TextureFormat::Bc6h)
            || !sized(&self.direction, TextureFormat::Bc7)
            || !sized(&self.shadow, TextureFormat::Bc7)
        {
            return bad("the textures do not match the atlas");
        }
        if self.rects.iter().any(|[x, y, s]| {
            u64::from(*x) + u64::from(*s) > u64::from(self.width)
                || u64::from(*y) + u64::from(*s) > u64::from(self.height)
        }) {
            return bad("a rect is outside the atlas");
        }
        if self.mask_channels() > SHADOW_MASK_LIGHTS {
            return bad("a shadow mask holds four lights");
        }
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LightingError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len());
        let end =
            end.ok_or_else(|| LightingError::BadLightmap("the bytes are truncated".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], LightingError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, LightingError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
}

/// An atlas added with [`crate::LightingHandle::add_lightmap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LightmapId(pub u32);

/// Places a GPU-scene instance in a lightmap: the receiver the bake gave rect `rect`. A static,
/// unskinned instance drawn with the mesh the bake used, its second UV set holding the bake's
/// lightmap UVs, at the transform it was baked at. `rect: None` names an instance the bake held
/// only as a caster: it gets no lightmap (probes light it), but under `r.shadow.method = baked`
/// it leaves the shadow maps of the lights the lightmap's mask holds, as receivers do. Not
/// `Reflect`: it holds runtime handles, like `EmissiveMeshLight`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapReceiver {
    pub instance: InstanceId,
    pub lightmap: LightmapId,
    pub rect: Option<u32>,
    /// How many of the geometry's LODs, finest first, hold the atlas layout in their second UV
    /// set (LGT-23): a LOD simplified from the lightmapped mesh keeps it, since simplification
    /// keeps every stream of the vertices it keeps. The lightmap pass draws these LODs; pixels
    /// the G-buffer holds at a coarser one take the probes. [`Self::new`] and [`Self::caster`]
    /// give `u32::MAX`, every LOD.
    pub lods: u32,
}

impl Component for LightmapReceiver {}

impl LightmapReceiver {
    pub fn new(instance: InstanceId, lightmap: LightmapId, rect: u32) -> Self {
        Self {
            instance,
            lightmap,
            rect: Some(rect),
            lods: u32::MAX,
        }
    }

    /// An instance baked only as a caster.
    pub fn caster(instance: InstanceId, lightmap: LightmapId) -> Self {
        Self {
            instance,
            lightmap,
            rect: None,
            lods: u32::MAX,
        }
    }

    /// Only the first `lods` LODs hold the layout (at least one).
    pub fn with_lods(self, lods: u32) -> Self {
        Self {
            lods: lods.max(1),
            ..self
        }
    }
}

/// The irradiance a shading normal `n` (unit) sees at a texel of irradiance `e` (about its face
/// normal) and direction texel `direction` (`q × 0.5 + 0.5`, `a`): `e (0.5 + 0.5 n·q) / a`, the
/// lightmap pass's directional term.
pub fn lightmap_irradiance(e: [f32; 3], direction: [f32; 4], n: [f32; 3]) -> [f32; 3] {
    let q = [0, 1, 2].map(|k| direction[k] * 2.0 - 1.0);
    let nq = n[0] * q[0] + n[1] * q[1] + n[2] * q[2];
    let k = (0.5 + 0.5 * nq).max(0.0) / direction[3].max(MIN_REBALANCE);
    e.map(|c| c * k)
}

/// One texel of the lightmap pass's target (`lighting.lightmap`, Rgba32Uint), as the resolve
/// reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapTexel {
    /// The irradiance the G-buffer's normal sees, in lux.
    pub irradiance: [f32; 3],
    /// The index of its lightmap among the frame's uploaded ones, `None` for a pixel without one.
    pub lightmap: Option<u32>,
    /// The shadow mask, its channels as the lightmap holds them.
    pub mask: [f32; 4],
}

impl LightmapTexel {
    /// Reads the four words: `pack2x16float(E.rg)`, `pack2x16float(E.b, 0)` in the low half and
    /// the lightmap's index + 1 in the high half, `pack4x8unorm(mask)`, 0.
    pub fn from_words(w: [u32; 4]) -> Self {
        let index = w[1] >> 16;
        Self {
            irradiance: [
                f16_to_f32(w[0] as u16),
                f16_to_f32((w[0] >> 16) as u16),
                f16_to_f32(w[1] as u16),
            ],
            lightmap: index.checked_sub(1),
            mask: [0, 1, 2, 3].map(|k| ((w[2] >> (8 * k)) & 0xff) as f32 / 255.0),
        }
    }
}

/// An IEEE half's value.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let mant = f32::from(h & 0x3ff);
    let v = match exp {
        0 => mant * (2.0f32).powi(-24),
        31 => {
            if mant == 0.0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        e => (1.0 + mant / 1024.0) * (2.0f32).powi(e - 15),
    };
    sign * v
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_asset_format::TextureUsage;

    fn texture(format: TextureFormat, side: u32) -> CookedTexture {
        CookedTexture {
            name: "t".into(),
            format,
            usage: TextureUsage::Linear,
            width: side,
            height: side,
            mips: vec![vec![7; (side * side) as usize]],
        }
    }

    fn sample() -> Lightmap {
        Lightmap {
            width: 8,
            height: 8,
            rects: vec![[0, 0, 4], [4, 4, 4]],
            shadow_sun: true,
            shadow_points: 2,
            irradiance: texture(TextureFormat::Bc6h, 8),
            direction: texture(TextureFormat::Bc7, 8),
            shadow: texture(TextureFormat::Bc7, 8),
        }
    }

    #[test]
    fn the_format_round_trips_and_damage_never_panics() {
        let lightmap = sample();
        let bytes = lightmap.encode();
        assert_eq!(Lightmap::decode(&bytes).unwrap(), lightmap);
        for cut in 0..bytes.len() {
            assert!(Lightmap::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0xa5;
            let _ = Lightmap::decode(&damaged);
        }
        assert_eq!(lightmap.scale_offset(1), [0.5, 0.5, 0.5, 0.5]);
        assert_eq!(lightmap.mask_channels(), 3);
    }

    #[test]
    fn bad_atlases_are_refused() {
        let mut outside = sample();
        outside.rects.push([6, 6, 4]);
        assert!(outside.check().is_err());
        let mut five = sample();
        five.shadow_points = 4;
        assert!(five.check().is_err());
        let mut wrong = sample();
        wrong.direction.format = TextureFormat::Bc6h;
        assert!(wrong.check().is_err());
    }

    #[test]
    fn the_directional_term_is_the_irradiance_on_the_face_normal() {
        // q leans 0.6 toward +x on a floor (n_face = +y, q·n_face = 0.5): a = 0.75.
        let q = [0.6f32, 0.5, 0.0];
        let a = 0.5 + 0.5 * q[1];
        let dir = [q[0] * 0.5 + 0.5, q[1] * 0.5 + 0.5, 0.5, a];
        let e = [10.0, 20.0, 30.0];
        let on_face = lightmap_irradiance(e, dir, [0.0, 1.0, 0.0]);
        for k in 0..3 {
            assert!((on_face[k] - e[k]).abs() < 1e-4);
        }
        let toward = lightmap_irradiance(e, dir, [0.6, 0.8, 0.0]);
        let away = lightmap_irradiance(e, dir, [-0.6, 0.8, 0.0]);
        assert!(toward[0] > on_face[0] && away[0] < on_face[0]);
        // A damaged alpha never divides by less than the floor.
        assert!(
            lightmap_irradiance(e, [0.5, 1.0, 0.5, 0.0], [0.0, 1.0, 0.0])[0]
                <= 10.0 / MIN_REBALANCE
        );
    }

    #[test]
    fn target_texels_unpack() {
        // 1.0 and 2.0 as halves: 0x3c00, 0x4000; 0.5: 0x3800.
        let t = LightmapTexel::from_words([0x4000_3c00, (3 << 16) | 0x3800, 0xff00_80ff, 0]);
        assert_eq!(t.irradiance, [1.0, 2.0, 0.5]);
        assert_eq!(t.lightmap, Some(2));
        assert_eq!(t.mask[0], 1.0);
        assert!((t.mask[1] - 128.0 / 255.0).abs() < 1e-6);
        assert_eq!(t.mask[2], 0.0);
        assert_eq!(t.mask[3], 1.0);
        assert_eq!(LightmapTexel::from_words([0; 4]).lightmap, None);
    }
}
