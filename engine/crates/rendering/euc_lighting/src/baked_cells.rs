//! A streamed world's baked lighting as cell payloads (LGT-37): what the cell bake (LGT-22)
//! writes beside a cell's other payloads and what the run time reads as the cell activates.
//!
//! - [`BakedCellLighting`] (`baked_lighting`, `MBLC`): one per baked cell, small, read with the
//!   cell. Its time keys (the direction toward the sun at each key's time, and the asset of the
//!   key's payload), its probe grid and atlas layout, its receivers (each lightmapped instance's
//!   index in the cell's `static_meshes` payload and its rect) and casters (the cell's other
//!   static instances), and the static lights its shadow channels name.
//! - [`BakedKeyLighting`] (`baked_lighting_key`, `MBLK`): one per cell and key, that key's probe
//!   volume (`MPRB`) and atlas (`MLMP`). World partition does not read it with the cell: the
//!   streamer asks for the keys the sun wants.
//!
//! An interior carries the same two (WPART-46): its own instances, an atlas and no probes.
//!
//! Both layouts are little endian, magic and version first, with one valid encoding each, and
//! decoding refuses damaged bytes without panicking.

use euc_math::{DVec3, Vec3, WorldPos};

use crate::lightmap::Lightmap;
use crate::probes::{ProbeVolume, PROBE_SHADOW_LIGHTS};
use crate::time_keys::MAX_TIME_KEYS;
use crate::LightingError;

/// The index payload kind's name (its `payload_kind_hash` is what manifests store).
pub const BAKED_LIGHTING_NAME: &str = "baked_lighting";
/// The per-key payload kind's name.
pub const BAKED_LIGHTING_KEY_NAME: &str = "baked_lighting_key";

const CELL_MAGIC: [u8; 4] = *b"MBLC";
const KEY_MAGIC: [u8; 4] = *b"MBLK";
/// Version of both layouts.
pub const BAKED_CELLS_VERSION: u16 = 1;
/// Most receivers or casters one cell lists.
const MAX_INSTANCES: u32 = 1 << 20;

/// A static light one of the cell's shadow channels names: light `index` of cell `cell`'s
/// `static_lighting` payload (cell bits as world partition packs them), at `position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakedChannelLight {
    pub cell: u64,
    pub index: u32,
    pub position: WorldPos,
}

/// A lightmapped instance: its index in the cell's `static_meshes` payload and its rect in the
/// cell's atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BakedReceiver {
    pub instance: u32,
    pub rect: u32,
}

/// What every key's probe volume of a cell shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakedProbeGrid {
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub dims: [u32; 3],
    pub shadow_sun: bool,
    pub shadow_points: u32,
}

impl BakedProbeGrid {
    pub fn of(volume: &ProbeVolume) -> Self {
        Self {
            origin: volume.origin,
            spacing_m: volume.spacing_m,
            dims: volume.dims,
            shadow_sun: volume.shadow_sun,
            shadow_points: volume.shadow_points,
        }
    }
}

/// What every key's atlas of a cell shares.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedAtlasLayout {
    pub width: u32,
    pub height: u32,
    pub rects: Vec<[u32; 3]>,
    pub shadow_sun: bool,
    pub shadow_points: u32,
}

impl BakedAtlasLayout {
    pub fn of(lightmap: &Lightmap) -> Self {
        Self {
            width: lightmap.width,
            height: lightmap.height,
            rects: lightmap.rects.clone(),
            shadow_sun: lightmap.shadow_sun,
            shadow_points: lightmap.shadow_points,
        }
    }

    /// An atlas with this layout and no texels, for `LightingHandle::add_streamed_lightmap`.
    pub fn to_lightmap(&self) -> Lightmap {
        Lightmap::layout(
            self.width,
            self.height,
            self.rects.clone(),
            self.shadow_sun,
            self.shadow_points,
        )
    }
}

/// A cell's baked lighting index (`MBLC`).
#[derive(Clone, Debug, PartialEq)]
pub struct BakedCellLighting {
    /// Unit directions toward the sun at each key's time, 1 to [`MAX_TIME_KEYS`].
    pub keys: Vec<Vec3>,
    /// Each key's `baked_lighting_key` payload asset.
    pub key_assets: Vec<u128>,
    pub probes: Option<BakedProbeGrid>,
    pub lightmap: Option<BakedAtlasLayout>,
    pub receivers: Vec<BakedReceiver>,
    pub casters: Vec<u32>,
    /// The static lights of the shadow channels after the sun, in channel order.
    pub channel_lights: Vec<BakedChannelLight>,
}

/// One key of a cell's baked lighting (`MBLK`).
#[derive(Clone, Debug, PartialEq)]
pub struct BakedKeyLighting {
    pub key: u8,
    pub probes: Option<ProbeVolume>,
    pub lightmap: Option<Lightmap>,
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend(v.to_le_bytes());
    }
    fn pos(&mut self, p: WorldPos) {
        for v in [p.0.x, p.0.y, p.0.z] {
            self.f64(v);
        }
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

fn bad(why: &str) -> LightingError {
    LightingError::BadProbeVolume(format!("baked lighting payload: {why}"))
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LightingError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.bytes.len())
            .ok_or_else(|| bad("truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], LightingError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, LightingError> {
        Ok(self.take(1)?[0])
    }
    fn flag(&mut self) -> Result<bool, LightingError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(bad("a flag is not 0 or 1")),
        }
    }
    fn u32(&mut self) -> Result<u32, LightingError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, LightingError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn u128(&mut self) -> Result<u128, LightingError> {
        Ok(u128::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, LightingError> {
        let v = f32::from_le_bytes(self.array()?);
        v.is_finite()
            .then_some(v)
            .ok_or_else(|| bad("a number is not finite"))
    }
    fn f64(&mut self) -> Result<f64, LightingError> {
        let v = f64::from_le_bytes(self.array()?);
        v.is_finite()
            .then_some(v)
            .ok_or_else(|| bad("a number is not finite"))
    }
    fn pos(&mut self) -> Result<WorldPos, LightingError> {
        Ok(WorldPos(DVec3::new(self.f64()?, self.f64()?, self.f64()?)))
    }
    fn count(&mut self, each: usize, most: u32) -> Result<usize, LightingError> {
        let n = self.u32()?;
        if n > most || n as usize * each > self.bytes.len() - self.at {
            return Err(bad("a list is longer than the bytes"));
        }
        Ok(n as usize)
    }
    fn header(&mut self, magic: [u8; 4]) -> Result<(), LightingError> {
        if self.take(4)? != magic || u16::from_le_bytes(self.array()?) != BAKED_CELLS_VERSION {
            return Err(bad("not a baked lighting payload of this version"));
        }
        Ok(())
    }
    fn end(&self) -> Result<(), LightingError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(bad("trailing bytes"))
        }
    }
}

impl BakedCellLighting {
    /// Refuses an index whose lists do not agree.
    pub fn check(&self) -> Result<(), LightingError> {
        if self.keys.is_empty() || self.keys.len() > MAX_TIME_KEYS {
            return Err(bad("1 to 8 time keys"));
        }
        if self.key_assets.len() != self.keys.len() {
            return Err(bad("a payload a key"));
        }
        if self
            .keys
            .iter()
            .any(|k| !(k.x.is_finite() && k.y.is_finite() && k.z.is_finite()) || k.length() < 1e-6)
        {
            return Err(bad("a key's direction is not a direction"));
        }
        if let Some(p) = &self.probes {
            let channels = usize::from(p.shadow_sun) + p.shadow_points as usize;
            if channels > PROBE_SHADOW_LIGHTS
                || !(p.spacing_m.is_finite() && p.spacing_m > 0.0)
                || p.dims.contains(&0)
                || p.dims
                    .iter()
                    .try_fold(1u64, |n, d| n.checked_mul(u64::from(*d)))
                    .is_none_or(|n| n > u64::from(crate::probes::MAX_PROBES))
            {
                return Err(bad("an unsound probe grid"));
            }
        }
        match &self.lightmap {
            Some(l) => {
                l.to_lightmap().check()?;
                if self
                    .receivers
                    .iter()
                    .any(|r| r.rect as usize >= l.rects.len())
                {
                    return Err(bad("a receiver's rect is not in the atlas"));
                }
            }
            None if !self.receivers.is_empty() || !self.casters.is_empty() => {
                return Err(bad("receivers without an atlas"));
            }
            None => {}
        }
        let points = self
            .probes
            .map(|p| p.shadow_points)
            .into_iter()
            .chain(self.lightmap.as_ref().map(|l| l.shadow_points))
            .max()
            .unwrap_or(0);
        if self.channel_lights.len() != points as usize {
            return Err(bad("the channel lights do not match the channels"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&CELL_MAGIC);
        w.0.extend(BAKED_CELLS_VERSION.to_le_bytes());
        w.u8(self.keys.len() as u8);
        for (k, asset) in self.keys.iter().zip(&self.key_assets) {
            for v in [k.x, k.y, k.z] {
                w.f32(v);
            }
            w.0.extend(asset.to_le_bytes());
        }
        w.u8(u8::from(self.probes.is_some()) | (u8::from(self.lightmap.is_some()) << 1));
        if let Some(p) = &self.probes {
            w.pos(p.origin);
            w.f32(p.spacing_m);
            for d in p.dims {
                w.u32(d);
            }
            w.u8(u8::from(p.shadow_sun));
            w.u32(p.shadow_points);
        }
        if let Some(l) = &self.lightmap {
            w.u32(l.width);
            w.u32(l.height);
            w.u8(u8::from(l.shadow_sun));
            w.u32(l.shadow_points);
            w.u32(l.rects.len() as u32);
            for r in &l.rects {
                for v in r {
                    w.u32(*v);
                }
            }
        }
        w.u32(self.receivers.len() as u32);
        for r in &self.receivers {
            w.u32(r.instance);
            w.u32(r.rect);
        }
        w.u32(self.casters.len() as u32);
        for c in &self.casters {
            w.u32(*c);
        }
        w.u32(self.channel_lights.len() as u32);
        for l in &self.channel_lights {
            w.u64(l.cell);
            w.u32(l.index);
            w.pos(l.position);
        }
        w.0
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LightingError> {
        let mut r = Reader { bytes, at: 0 };
        r.header(CELL_MAGIC)?;
        let n = r.u8()? as usize;
        if n == 0 || n > MAX_TIME_KEYS {
            return Err(bad("1 to 8 time keys"));
        }
        let mut keys = Vec::with_capacity(n);
        let mut key_assets = Vec::with_capacity(n);
        for _ in 0..n {
            keys.push(Vec3::new(r.f32()?, r.f32()?, r.f32()?));
            key_assets.push(r.u128()?);
        }
        let flags = r.u8()?;
        if flags > 3 {
            return Err(bad("unknown flags"));
        }
        let probes = if flags & 1 != 0 {
            Some(BakedProbeGrid {
                origin: r.pos()?,
                spacing_m: r.f32()?,
                dims: [r.u32()?, r.u32()?, r.u32()?],
                shadow_sun: r.flag()?,
                shadow_points: r.u32()?,
            })
        } else {
            None
        };
        let lightmap = if flags & 2 != 0 {
            let (width, height) = (r.u32()?, r.u32()?);
            let shadow_sun = r.flag()?;
            let shadow_points = r.u32()?;
            let count = r.count(12, crate::lightmap::MAX_LIGHTMAP_RECTS)?;
            let mut rects = Vec::with_capacity(count);
            for _ in 0..count {
                rects.push([r.u32()?, r.u32()?, r.u32()?]);
            }
            Some(BakedAtlasLayout {
                width,
                height,
                rects,
                shadow_sun,
                shadow_points,
            })
        } else {
            None
        };
        let count = r.count(8, MAX_INSTANCES)?;
        let mut receivers = Vec::with_capacity(count);
        for _ in 0..count {
            receivers.push(BakedReceiver {
                instance: r.u32()?,
                rect: r.u32()?,
            });
        }
        let count = r.count(4, MAX_INSTANCES)?;
        let mut casters = Vec::with_capacity(count);
        for _ in 0..count {
            casters.push(r.u32()?);
        }
        let count = r.count(36, PROBE_SHADOW_LIGHTS as u32)?;
        let mut channel_lights = Vec::with_capacity(count);
        for _ in 0..count {
            channel_lights.push(BakedChannelLight {
                cell: r.u64()?,
                index: r.u32()?,
                position: r.pos()?,
            });
        }
        r.end()?;
        let out = Self {
            keys,
            key_assets,
            probes,
            lightmap,
            receivers,
            casters,
            channel_lights,
        };
        out.check()?;
        Ok(out)
    }

    /// Refuses a key that does not belong to this cell: its probes and atlas must be there
    /// exactly when the cell has them, on the cell's grid and layout.
    pub fn check_key(&self, key: &BakedKeyLighting) -> Result<(), LightingError> {
        if key.key as usize >= self.keys.len() {
            return Err(bad("a key the cell does not have"));
        }
        match (&self.probes, &key.probes) {
            (None, None) => {}
            (Some(grid), Some(v)) if BakedProbeGrid::of(v) == *grid => {}
            _ => return Err(bad("the key's probes do not match the cell's grid")),
        }
        match (&self.lightmap, &key.lightmap) {
            (None, None) => {}
            (Some(layout), Some(l)) if BakedAtlasLayout::of(l) == *layout => {}
            _ => return Err(bad("the key's atlas does not match the cell's layout")),
        }
        Ok(())
    }
}

impl BakedKeyLighting {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&KEY_MAGIC);
        w.0.extend(BAKED_CELLS_VERSION.to_le_bytes());
        w.u8(self.key);
        w.u8(u8::from(self.probes.is_some()) | (u8::from(self.lightmap.is_some()) << 1));
        if let Some(p) = &self.probes {
            w.bytes(&p.to_bytes());
        }
        if let Some(l) = &self.lightmap {
            w.bytes(&l.encode());
        }
        w.0
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LightingError> {
        let mut r = Reader { bytes, at: 0 };
        r.header(KEY_MAGIC)?;
        let key = r.u8()?;
        if key as usize >= MAX_TIME_KEYS {
            return Err(bad("a key past the last"));
        }
        let flags = r.u8()?;
        if flags > 3 {
            return Err(bad("unknown flags"));
        }
        let probes = if flags & 1 != 0 {
            let n = r.count(1, u32::MAX)?;
            Some(ProbeVolume::from_bytes(r.take(n)?)?)
        } else {
            None
        };
        let lightmap = if flags & 2 != 0 {
            let n = r.count(1, u32::MAX)?;
            Some(Lightmap::decode(r.take(n)?)?)
        } else {
            None
        };
        r.end()?;
        // One valid encoding: what decodes encodes to the same bytes.
        let out = Self {
            key,
            probes,
            lightmap,
        };
        if out.encode() != bytes {
            return Err(bad("not the payload's one encoding"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probes::ShL2;
    use euc_asset_format::{CookedTexture, TextureFormat, TextureUsage};

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn volume(seed: f32) -> ProbeVolume {
        let mut v = ProbeVolume::new(at(1.0, 0.5, 1.0), 2.0, [2, 2, 3]);
        for (i, p) in v.probes.iter_mut().enumerate() {
            *p = ShL2 {
                coeffs: [[seed + i as f32, 0.5, 0.25]; 9],
            };
        }
        v.valid[1] = false;
        v.shadow_sun = true;
        v.shadow_points = 1;
        v.shadow = vec![[0.5, 0.25, 0.0, 0.0]; v.len()];
        // As `MPRB` holds it (the channels are 8-bit).
        ProbeVolume::from_bytes(&v.to_bytes()).unwrap()
    }

    fn atlas() -> Lightmap {
        let t = |format| CookedTexture {
            name: "t".into(),
            format,
            usage: TextureUsage::Linear,
            width: 8,
            height: 8,
            mips: vec![vec![3; 64]],
        };
        Lightmap {
            width: 8,
            height: 8,
            rects: vec![[0, 0, 4], [4, 0, 4]],
            shadow_sun: true,
            shadow_points: 1,
            irradiance: t(TextureFormat::Bc6h),
            direction: t(TextureFormat::Bc7),
            shadow: t(TextureFormat::Bc7),
        }
    }

    fn cell() -> BakedCellLighting {
        BakedCellLighting {
            keys: vec![Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.6, 0.8, 0.0)],
            key_assets: vec![7, 0xabcd_ef01_2345_6789_0000_1111_2222_3333],
            probes: Some(BakedProbeGrid::of(&volume(0.0))),
            lightmap: Some(BakedAtlasLayout::of(&atlas())),
            receivers: vec![
                BakedReceiver {
                    instance: 3,
                    rect: 0,
                },
                BakedReceiver {
                    instance: 5,
                    rect: 1,
                },
            ],
            casters: vec![0, 1, 2, 4],
            channel_lights: vec![BakedChannelLight {
                cell: 0x0123_4567,
                index: 2,
                position: at(3.0, 4.5, -2.25),
            }],
        }
    }

    #[test]
    fn payloads_read_back_and_refuse_damage() {
        let c = cell();
        let bytes = c.encode();
        assert_eq!(BakedCellLighting::decode(&bytes).unwrap(), c);
        let k = BakedKeyLighting {
            key: 1,
            probes: Some(volume(2.0)),
            lightmap: Some(atlas()),
        };
        let key_bytes = k.encode();
        assert_eq!(BakedKeyLighting::decode(&key_bytes).unwrap(), k);
        for (bytes, cell) in [(&bytes, true), (&key_bytes, false)] {
            let decode = |b: &[u8]| {
                if cell {
                    BakedCellLighting::decode(b).map(|_| ())
                } else {
                    BakedKeyLighting::decode(b).map(|_| ())
                }
            };
            for cut in 0..bytes.len() {
                assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
            }
            let mut longer = bytes.clone();
            longer.push(0);
            assert!(decode(&longer).is_err());
            // Every flipped byte either fails or decodes to something sound; never panics.
            for i in 0..bytes.len() {
                let mut damaged = bytes.clone();
                damaged[i] ^= 0x5a;
                let _ = decode(&damaged);
            }
        }
        // A cell without probes or an atlas is sound and small.
        let bare = BakedCellLighting {
            probes: None,
            lightmap: None,
            receivers: Vec::new(),
            casters: Vec::new(),
            channel_lights: Vec::new(),
            ..cell()
        };
        assert_eq!(BakedCellLighting::decode(&bare.encode()).unwrap(), bare);
        // Lists that disagree are refused.
        let mut wrong = cell();
        wrong.key_assets.pop();
        assert!(BakedCellLighting::decode(&wrong.encode()).is_err());
        let mut wrong = cell();
        wrong.receivers[0].rect = 9;
        assert!(BakedCellLighting::decode(&wrong.encode()).is_err());
    }

    #[test]
    fn a_key_must_match_its_cell() {
        let c = cell();
        let good = BakedKeyLighting {
            key: 0,
            probes: Some(volume(1.0)),
            lightmap: Some(atlas()),
        };
        c.check_key(&good).unwrap();
        let mut other = volume(1.0);
        other.spacing_m = 4.0;
        for bad in [
            BakedKeyLighting {
                key: 2,
                ..good.clone()
            },
            BakedKeyLighting {
                probes: None,
                ..good.clone()
            },
            BakedKeyLighting {
                probes: Some(other),
                ..good.clone()
            },
            BakedKeyLighting {
                lightmap: Some(Lightmap {
                    rects: vec![[0, 0, 4]],
                    ..atlas()
                }),
                ..good.clone()
            },
        ] {
            assert!(c.check_key(&bad).is_err(), "{bad:?}");
        }
    }
}
