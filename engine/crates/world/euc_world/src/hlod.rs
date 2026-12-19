//! The cooked HLOD descriptor (`MHLD`): what stands in for a cell's descendants when they are
//! not all active. The cook (`euc_world_cook`) writes one for every cell at level 1 and above
//! that has content below it; the runtime reads it to draw the proxy.
//!
//! A proxy is up to two payloads of its cell in the world manifest:
//!
//! - [`HLOD_MESH_KIND`] (`"hlod"`): the proxy mesh, a regular cooked mesh (`MSH2`, with
//!   meshlets) that geometry draws like any other. Its positions are metres from the cell's
//!   [`hlod_origin`]. Submesh `k` is drawn with material `k` of the descriptor. A proxy made of
//!   impostors alone has no mesh.
//! - [`HLOD_DESC_KIND`] (`"hlod_desc"`): this descriptor.
//! - [`HLOD_ATLAS_KIND`] (`"hlod_atlas"`): the proxy's baked material atlas ([`HlodAtlas`],
//!   `MHAT`), when the cook baked one (WPART-16). A proxy with an atlas has one submesh, its
//!   first UV set is the atlas's, and it names no material.
//!
//! From the impostor level up (level 2 by default), an object that has an impostor asset is
//! not merged into the mesh: the descriptor lists where to draw its impostor. The impostor
//! assets are baked by geometry and are only named here.
//!
//! Layout, version 3, little-endian: 96 bytes, then 16 bytes per material, then 56 bytes per
//! impostor. Version 2 had no atlas fields and is refused:
//!
//! ```text
//!  0  magic "MHLD"
//!  4  version u16
//!  6  material count u16
//!  8  cell u64 (CellId bits; level 1 or above)
//! 16  mesh asset id, 16 bytes; zero when the proxy has no mesh
//! 32  source count u32: the placed objects the proxy stands for
//! 36  triangle count u32
//! 40  error f32: how far the proxy's surface may be from the content's, in metres
//! 44  bounds min, 3 x f32, from the cell's HLOD origin
//! 56  bounds max, 3 x f32
//! 68  impostor count u32
//! 72  atlas asset id, 16 bytes; zero when the proxy has no atlas
//! 88  emissive scale f32: the emission the emissive atlas's 1.0 stands for; 0 without one
//! 92  atlas side u16, in texels; 0 without an atlas
//! 94  2 zero bytes
//! 96  material asset ids, 16 bytes each, strictly ascending; the zero id is the default material
//!     impostors, 56 bytes each: asset id (16), position 3 x f32 from the cell's HLOD origin,
//!     rotation 4 x f32 (x, y, z, w), scale 3 x f32; ascending by asset id, then by the
//!     numbers in that order
//! ```
//!
//! A descriptor has one valid encoding, and [`HlodDesc::decode`] refuses anything else without
//! panicking.
//!
//! The atlas container (`MHAT`, version 1), little-endian: 28 bytes, then the textures:
//!
//! ```text
//!  0  magic "MHAT"
//!  4  version u16
//!  6  side u16, in texels: a power of two from 64 to 4096
//!  8  flags u16: bit 0, an emissive texture follows
//! 10  2 zero bytes
//! 12  albedo, normal, orm and emissive lengths, u32 each; emissive 0 without the flag
//! 28  the albedo, normal, orm and emissive textures, each a cooked texture (MTEX), in order
//! ```
//!
//! Albedo and emissive are sRGB, normal and orm linear. The normal is `xyz * 0.5 + 0.5` in the
//! proxy's space, which is world orientation, so a proxy needs no tangents; orm is occlusion,
//! roughness and metallic, its alpha kept for the night mask (WPART-43). The emissive texture
//! holds emission over the descriptor's emissive scale. The container is exactly its length.

use euc_asset_db::AssetId;
use euc_math::{DVec3, WorldPos};

use crate::manifest::payload_kind_hash;
use crate::{CellId, GridDesc, WorldError};

/// Payload kind of a cell's HLOD proxy mesh.
pub const HLOD_MESH_KIND: u64 = payload_kind_hash("hlod");
/// Payload kind of a cell's HLOD descriptor.
pub const HLOD_DESC_KIND: u64 = payload_kind_hash("hlod_desc");
/// Payload kind of a cell's baked HLOD material atlas (WPART-16).
pub const HLOD_ATLAS_KIND: u64 = payload_kind_hash("hlod_atlas");
pub const HLOD_DESC_MAGIC: [u8; 4] = *b"MHLD";
pub const HLOD_DESC_VERSION: u16 = 3;
pub const HLOD_ATLAS_MAGIC: [u8; 4] = *b"MHAT";
pub const HLOD_ATLAS_VERSION: u16 = 1;
/// The smallest and largest atlas side, in texels.
pub const HLOD_ATLAS_MIN_PX: u16 = 64;
pub const HLOD_ATLAS_MAX_PX: u16 = 4096;

const HEADER_LEN: usize = 96;
const ATLAS_HEADER_LEN: usize = 28;
const IMPOSTOR_LEN: usize = 56;

/// Where a cell's HLOD proxy positions are measured from: the centre of the cell on the ground
/// plane, at height 0.
pub fn hlod_origin(cell: CellId, grid: &GridDesc) -> WorldPos {
    let bounds = cell.bounds(grid);
    WorldPos(DVec3::new(
        (bounds.min.0.x + bounds.max.0.x) * 0.5,
        0.0,
        (bounds.min.0.z + bounds.max.0.z) * 0.5,
    ))
}

/// One object drawn as an impostor in a cell's HLOD proxy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HlodImpostor {
    /// The object's impostor asset, baked by geometry.
    pub asset: AssetId,
    /// The object's position, in metres from the cell's [`hlod_origin`].
    pub position: [f32; 3],
    /// The object's rotation, a unit quaternion as x, y, z, w.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl HlodImpostor {
    fn numbers(&self) -> [f32; 10] {
        let (p, r, s) = (self.position, self.rotation, self.scale);
        [p[0], p[1], p[2], r[0], r[1], r[2], r[3], s[0], s[1], s[2]]
    }

    /// The order impostors are stored in: by asset, then by position, rotation and scale.
    pub fn order(&self, other: &HlodImpostor) -> std::cmp::Ordering {
        self.asset.cmp(&other.asset).then_with(|| {
            self.numbers()
                .iter()
                .zip(other.numbers())
                .map(|(a, b)| a.total_cmp(&b))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    }
}

/// A cell's HLOD descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct HlodDesc {
    /// The cell whose descendants the proxy stands for. Level 1 or above.
    pub cell: CellId,
    /// The proxy mesh: the cell's [`HLOD_MESH_KIND`] payload. [`AssetId::NONE`] when the proxy
    /// is impostors alone; it then has no triangle and no material.
    pub mesh: AssetId,
    /// The placed objects the proxy stands for.
    pub source_count: u32,
    pub triangle_count: u32,
    /// How far the proxy's surface may be from the content's, in metres, summed over every
    /// level of simplification below it.
    pub error_m: f32,
    /// Bounds of the proxy mesh, in metres from the cell's [`hlod_origin`].
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// The material of each submesh of the proxy mesh, strictly ascending. The zero id is the
    /// default material.
    pub materials: Vec<AssetId>,
    /// The objects drawn as impostors, in [`HlodImpostor::order`].
    pub impostors: Vec<HlodImpostor>,
    /// The proxy's baked material atlas: the cell's [`HLOD_ATLAS_KIND`] payload.
    /// [`AssetId::NONE`] when the proxy has none; with one, the proxy has a mesh and no
    /// material.
    pub atlas: AssetId,
    /// The atlas's side in texels; 0 without an atlas.
    pub atlas_px: u16,
    /// The emission the emissive texture's 1.0 stands for; 0 when the atlas has no emissive
    /// texture.
    pub emissive_scale: f32,
}

/// Whether `px` is an atlas side: a power of two from 64 to 4096.
pub fn is_hlod_atlas_px(px: u16) -> bool {
    px.is_power_of_two() && (HLOD_ATLAS_MIN_PX..=HLOD_ATLAS_MAX_PX).contains(&px)
}

impl HlodDesc {
    fn check(&self) -> Result<(), String> {
        if self.cell.level() == 0 {
            return Err("a level 0 cell has nothing below it to stand for".into());
        }
        if self.mesh == AssetId::NONE {
            if self.impostors.is_empty() {
                return Err("neither a proxy mesh nor an impostor".into());
            }
            if self.triangle_count != 0 || !self.materials.is_empty() {
                return Err("triangles or materials without a proxy mesh".into());
            }
        }
        if !self.error_m.is_finite() || self.error_m < 0.0 {
            return Err("the error is not a finite distance".into());
        }
        let finite = self
            .bounds_min
            .iter()
            .chain(&self.bounds_max)
            .all(|v| v.is_finite());
        if !finite || (0..3).any(|i| self.bounds_min[i] > self.bounds_max[i]) {
            return Err("the bounds are not a box".into());
        }
        if self.materials.len() > usize::from(u16::MAX) {
            return Err("more than 65,535 materials".into());
        }
        if !self.materials.windows(2).all(|w| w[0] < w[1]) {
            return Err("the materials are not strictly ascending".into());
        }
        for impostor in &self.impostors {
            if impostor.asset == AssetId::NONE {
                return Err("an impostor with no asset".into());
            }
            if !impostor.numbers().iter().all(|v| v.is_finite()) {
                return Err("an impostor's transform is not finite".into());
            }
        }
        if !self.impostors.windows(2).all(|w| w[0].order(&w[1]).is_le()) {
            return Err("the impostors are not in order".into());
        }
        if u32::try_from(self.impostors.len()).is_err() {
            return Err("more than 2^32 impostors".into());
        }
        if self.atlas == AssetId::NONE {
            if self.atlas_px != 0 || self.emissive_scale.to_bits() != 0 {
                return Err("an atlas side or emissive scale without an atlas".into());
            }
        } else {
            if self.mesh == AssetId::NONE {
                return Err("an atlas without a proxy mesh".into());
            }
            if !self.materials.is_empty() {
                return Err("an atlas proxy names materials".into());
            }
            if !is_hlod_atlas_px(self.atlas_px) {
                return Err("the atlas side is not a power of two from 64 to 4096".into());
            }
            if !self.emissive_scale.is_finite() || self.emissive_scale.is_sign_negative() {
                return Err("the emissive scale is not a finite value of 0 or more".into());
            }
        }
        Ok(())
    }

    fn bad(&self, reason: String) -> WorldError {
        WorldError::PayloadDecode {
            cell: self.cell,
            kind: "hlod_desc",
            reason,
        }
    }

    /// The descriptor's bytes. An `Err` names what no descriptor may hold.
    pub fn encode(&self) -> Result<Vec<u8>, WorldError> {
        self.check().map_err(|reason| self.bad(reason))?;
        let mut out = Vec::with_capacity(
            HEADER_LEN + 16 * self.materials.len() + IMPOSTOR_LEN * self.impostors.len(),
        );
        out.extend(HLOD_DESC_MAGIC);
        out.extend(HLOD_DESC_VERSION.to_le_bytes());
        out.extend((self.materials.len() as u16).to_le_bytes());
        out.extend(self.cell.to_bits().to_le_bytes());
        out.extend(self.mesh.to_bytes());
        out.extend(self.source_count.to_le_bytes());
        out.extend(self.triangle_count.to_le_bytes());
        out.extend(self.error_m.to_le_bytes());
        for v in self.bounds_min.iter().chain(&self.bounds_max) {
            out.extend(v.to_le_bytes());
        }
        out.extend((self.impostors.len() as u32).to_le_bytes());
        out.extend(self.atlas.to_bytes());
        out.extend(self.emissive_scale.to_le_bytes());
        out.extend(self.atlas_px.to_le_bytes());
        out.extend([0u8; 2]);
        for material in &self.materials {
            out.extend(material.to_bytes());
        }
        for impostor in &self.impostors {
            out.extend(impostor.asset.to_bytes());
            for v in impostor.numbers() {
                out.extend(v.to_le_bytes());
            }
        }
        Ok(out)
    }

    /// Reads a descriptor. Never panics, whatever the bytes.
    pub fn decode(bytes: &[u8]) -> Result<HlodDesc, WorldError> {
        let fail = |cell: u64, reason: &str| WorldError::PayloadDecode {
            cell: CellId::from_bits(cell),
            kind: "hlod_desc",
            reason: reason.to_string(),
        };
        let Some(header) = bytes.get(..HEADER_LEN) else {
            return Err(fail(0, "shorter than its header"));
        };
        let at = |from: usize| -> [u8; 4] {
            let mut out = [0u8; 4];
            out.copy_from_slice(&header[from..from + 4]);
            out
        };
        let u32_at = |from: usize| u32::from_le_bytes(at(from));
        let f32_at = |from: usize| f32::from_le_bytes(at(from));
        if header[..4] != HLOD_DESC_MAGIC {
            return Err(fail(0, "not an HLOD descriptor"));
        }
        let version = u16::from_le_bytes([header[4], header[5]]);
        if version != HLOD_DESC_VERSION {
            return Err(fail(0, "written by another version"));
        }
        let material_count = usize::from(u16::from_le_bytes([header[6], header[7]]));
        let mut cell = [0u8; 8];
        cell.copy_from_slice(&header[8..16]);
        let cell = u64::from_le_bytes(cell);
        if header[94..96] != [0, 0] {
            return Err(fail(cell, "its reserved bytes are not zero"));
        }
        let impostor_count = u32_at(68) as usize;
        let impostors_at = HEADER_LEN + 16 * material_count;
        // In u64, so no count can overflow.
        let expected = impostors_at as u64 + IMPOSTOR_LEN as u64 * impostor_count as u64;
        if bytes.len() as u64 != expected {
            return Err(fail(cell, "its length does not match its counts"));
        }
        let id_at = |from: usize| -> AssetId {
            let mut out = [0u8; 16];
            out.copy_from_slice(&bytes[from..from + 16]);
            AssetId::from_bytes(out)
        };
        let body_f32 = |from: usize| -> f32 {
            let mut out = [0u8; 4];
            out.copy_from_slice(&bytes[from..from + 4]);
            f32::from_le_bytes(out)
        };
        let impostors = (0..impostor_count)
            .map(|i| {
                let at = impostors_at + IMPOSTOR_LEN * i;
                let n = |k: usize| body_f32(at + 16 + 4 * k);
                HlodImpostor {
                    asset: id_at(at),
                    position: [n(0), n(1), n(2)],
                    rotation: [n(3), n(4), n(5), n(6)],
                    scale: [n(7), n(8), n(9)],
                }
            })
            .collect();
        let desc = HlodDesc {
            cell: CellId::from_bits(cell),
            mesh: id_at(16),
            source_count: u32_at(32),
            triangle_count: u32_at(36),
            error_m: f32_at(40),
            bounds_min: [f32_at(44), f32_at(48), f32_at(52)],
            bounds_max: [f32_at(56), f32_at(60), f32_at(64)],
            materials: (0..material_count)
                .map(|i| id_at(HEADER_LEN + 16 * i))
                .collect(),
            impostors,
            atlas: id_at(72),
            atlas_px: u16::from_le_bytes([header[92], header[93]]),
            emissive_scale: f32_at(88),
        };
        desc.check().map_err(|reason| desc.bad(reason))?;
        Ok(desc)
    }
}

/// A proxy's baked material atlas (`MHAT`): four cooked textures (`MTEX`) of one side, read in
/// place. The textures are not decoded here; a renderer decodes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HlodAtlas<'a> {
    /// The side of every texture's top level, in texels.
    pub px: u16,
    /// Base colour, sRGB.
    pub albedo: &'a [u8],
    /// The surface normal in the proxy's space as `xyz * 0.5 + 0.5`, linear.
    pub normal: &'a [u8],
    /// Occlusion, roughness and metallic, linear; alpha is kept for the night mask.
    pub orm: &'a [u8],
    /// Emission over the descriptor's emissive scale, sRGB; only where a source emits.
    pub emissive: Option<&'a [u8]>,
}

impl<'a> HlodAtlas<'a> {
    /// Reads an atlas container. Never panics, whatever the bytes.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, WorldError> {
        let fail = |reason: &str| WorldError::PayloadDecode {
            cell: CellId::from_bits(0),
            kind: "hlod_atlas",
            reason: reason.to_string(),
        };
        let Some(header) = bytes.get(..ATLAS_HEADER_LEN) else {
            return Err(fail("shorter than its header"));
        };
        if header[..4] != HLOD_ATLAS_MAGIC {
            return Err(fail("not an HLOD atlas"));
        }
        let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let u32_at = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        if u16_at(4) != HLOD_ATLAS_VERSION {
            return Err(fail("written by another version"));
        }
        let px = u16_at(6);
        if !is_hlod_atlas_px(px) {
            return Err(fail("the side is not a power of two from 64 to 4096"));
        }
        let flags = u16_at(8);
        if flags > 1 || u16_at(10) != 0 {
            return Err(fail("unknown flags or reserved bytes"));
        }
        let emissive = flags & 1 == 1;
        let lengths = [u32_at(12), u32_at(16), u32_at(20), u32_at(24)];
        if lengths[..3].contains(&0) || (lengths[3] != 0) != emissive {
            return Err(fail("a texture's length does not match the flags"));
        }
        // In u64, so no length can overflow.
        let total: u64 = lengths.iter().map(|l| u64::from(*l)).sum();
        if bytes.len() as u64 != ATLAS_HEADER_LEN as u64 + total {
            return Err(fail("its length does not match its textures"));
        }
        let mut at = ATLAS_HEADER_LEN;
        let mut blobs: [&'a [u8]; 4] = [&[]; 4];
        for (blob, len) in blobs.iter_mut().zip(lengths) {
            *blob = &bytes[at..at + len as usize];
            at += len as usize;
        }
        if blobs
            .iter()
            .any(|blob| !blob.is_empty() && !blob.starts_with(b"MTEX"))
        {
            return Err(fail("a texture is not a cooked texture"));
        }
        Ok(Self {
            px,
            albedo: blobs[0],
            normal: blobs[1],
            orm: blobs[2],
            emissive: emissive.then_some(blobs[3]),
        })
    }

    /// The container's bytes: what [`Self::parse`] reads back.
    pub fn encode(&self) -> Vec<u8> {
        let emissive = self.emissive.unwrap_or(&[]);
        let blobs = [self.albedo, self.normal, self.orm, emissive];
        let mut out =
            Vec::with_capacity(ATLAS_HEADER_LEN + blobs.iter().map(|b| b.len()).sum::<usize>());
        out.extend(HLOD_ATLAS_MAGIC);
        out.extend(HLOD_ATLAS_VERSION.to_le_bytes());
        out.extend(self.px.to_le_bytes());
        out.extend(u16::from(self.emissive.is_some()).to_le_bytes());
        out.extend([0u8; 2]);
        for blob in blobs {
            out.extend((blob.len() as u32).to_le_bytes());
        }
        for blob in blobs {
            out.extend(blob);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    fn sample() -> HlodDesc {
        HlodDesc {
            cell: CellId::new(2, 5, 9, 0).unwrap(),
            mesh: AssetId(77),
            source_count: 31,
            triangle_count: 1200,
            error_m: 0.75,
            bounds_min: [-200.0, -3.0, -256.0],
            bounds_max: [256.0, 80.5, 190.0],
            materials: vec![AssetId::NONE, AssetId(4), AssetId(9)],
            impostors: vec![impostor(3, 10.0), impostor(3, 20.0), impostor(8, -5.0)],
            atlas: AssetId::NONE,
            atlas_px: 0,
            emissive_scale: 0.0,
        }
    }

    /// A proxy with a baked atlas: one submesh, no material.
    fn with_atlas() -> HlodDesc {
        HlodDesc {
            materials: Vec::new(),
            atlas: AssetId(0xA7),
            atlas_px: 512,
            emissive_scale: 3.5,
            ..sample()
        }
    }

    /// A stand-in cooked texture: the magic and some bytes.
    fn mtex(fill: u8, len: usize) -> Vec<u8> {
        let mut out = b"MTEX".to_vec();
        out.resize(len, fill);
        out
    }

    fn impostor(asset: u128, x: f32) -> HlodImpostor {
        HlodImpostor {
            asset: AssetId(asset),
            position: [x, 2.0, -40.0],
            rotation: [0.0, 0.6, 0.0, 0.8],
            scale: [1.0, 2.0, 1.0],
        }
    }

    /// A proxy of impostors alone.
    fn meshless() -> HlodDesc {
        HlodDesc {
            mesh: AssetId::NONE,
            triangle_count: 0,
            materials: Vec::new(),
            ..sample()
        }
    }

    #[test]
    fn a_descriptor_reads_back_what_was_written() {
        let desc = sample();
        let bytes = desc.encode().unwrap();
        assert_eq!(bytes.len(), 96 + 3 * 16 + 3 * 56);
        assert_eq!(&bytes[..4], b"MHLD");
        assert_eq!(HlodDesc::decode(&bytes).unwrap(), desc);
        let none = HlodDesc {
            materials: Vec::new(),
            impostors: Vec::new(),
            ..desc
        };
        let bytes = none.encode().unwrap();
        assert_eq!(bytes.len(), 96);
        assert_eq!(HlodDesc::decode(&bytes).unwrap(), none);
        // A proxy of impostors alone has no mesh, and two objects may share a place.
        let mut only = meshless();
        only.impostors.insert(1, only.impostors[0]);
        assert_eq!(HlodDesc::decode(&only.encode().unwrap()).unwrap(), only);
    }

    #[test]
    fn what_no_descriptor_may_hold_is_refused_both_ways() {
        let bad = [
            HlodDesc {
                cell: CellId::new(0, 1, 1, 0).unwrap(),
                ..sample()
            },
            HlodDesc {
                mesh: AssetId::NONE,
                ..sample()
            },
            HlodDesc {
                impostors: Vec::new(),
                ..meshless()
            },
            HlodDesc {
                triangle_count: 3,
                ..meshless()
            },
            HlodDesc {
                impostors: vec![impostor(0, 1.0)],
                ..sample()
            },
            HlodDesc {
                impostors: vec![impostor(3, f32::NAN)],
                ..sample()
            },
            HlodDesc {
                impostors: vec![impostor(8, 1.0), impostor(3, 1.0)],
                ..sample()
            },
            HlodDesc {
                impostors: vec![impostor(3, 2.0), impostor(3, 1.0)],
                ..sample()
            },
            HlodDesc {
                error_m: f32::NAN,
                ..sample()
            },
            HlodDesc {
                error_m: -1.0,
                ..sample()
            },
            HlodDesc {
                bounds_min: [300.0, 0.0, 0.0],
                ..sample()
            },
            HlodDesc {
                bounds_max: [f32::INFINITY, 0.0, 0.0],
                ..sample()
            },
            HlodDesc {
                materials: vec![AssetId(4), AssetId(4)],
                ..sample()
            },
            HlodDesc {
                materials: vec![AssetId(9), AssetId(4)],
                ..sample()
            },
        ];
        for desc in bad {
            let err = desc.encode().unwrap_err();
            assert!(
                matches!(&err, WorldError::PayloadDecode { cell, kind: "hlod_desc", .. } if *cell == desc.cell),
                "{err}"
            );
        }
        // The same faults written into good bytes are refused by the reader.
        let good = sample().encode().unwrap();
        let patch = |at: usize, with: &[u8]| {
            let mut bytes = good.clone();
            bytes[at..at + with.len()].copy_from_slice(with);
            bytes
        };
        for bytes in [
            patch(0, b"MHLX"),
            patch(4, &1u16.to_le_bytes()),
            patch(6, &2u16.to_le_bytes()),
            patch(8, &CellId::new(0, 1, 1, 0).unwrap().to_bits().to_le_bytes()),
            patch(16, &[0u8; 16]),
            patch(40, &f32::NAN.to_le_bytes()),
            patch(44, &1.0e9f32.to_le_bytes()),
            patch(68, &1u32.to_le_bytes()),
            patch(68, &u32::MAX.to_le_bytes()),
            // An atlas side or emissive scale with no atlas; the reserved bytes.
            patch(88, &1.0f32.to_le_bytes()),
            patch(92, &512u16.to_le_bytes()),
            patch(94, &[1]),
            patch(96 + 16, &[0u8; 16]),
            // The second impostor moved before the first; an impostor with no asset.
            patch(96 + 48 + 56 + 16, &1.0f32.to_le_bytes()),
            patch(96 + 48, &[0u8; 16]),
        ] {
            assert!(HlodDesc::decode(&bytes).is_err());
        }
    }

    #[test]
    fn every_truncation_and_random_bytes_are_refused_without_a_panic() {
        let good = sample().encode().unwrap();
        for len in 0..good.len() {
            assert!(HlodDesc::decode(&good[..len]).is_err(), "{len}");
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(HlodDesc::decode(&longer).is_err());
        let mut rng = Rng::stream(0x48_4C_4F_44, StreamId(1));
        for case in 0..20_000 {
            let len = rng.range_u32(0..320) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            // Half the cases keep a valid start, so the checks behind the magic run; a quarter
            // are good bytes with one byte changed.
            if case % 2 == 0 {
                let keep = (rng.range_u32(4..97) as usize).min(bytes.len());
                bytes[..keep].copy_from_slice(&good[..keep]);
            }
            if case % 4 == 1 {
                bytes = good.clone();
                let at = rng.range_u32(0..good.len() as u32) as usize;
                bytes[at] ^= 1 << rng.range_u32(0..8);
            }
            if let Ok(desc) = HlodDesc::decode(&bytes) {
                // Whatever reads back is a descriptor with exactly these bytes.
                assert_eq!(desc.encode().unwrap(), bytes);
            }
        }
    }

    #[test]
    fn a_v3_descriptor_with_an_atlas_reads_back() {
        let desc = with_atlas();
        let bytes = desc.encode().unwrap();
        assert_eq!(&bytes[4..6], &3u16.to_le_bytes());
        assert_eq!(bytes.len(), 96 + 3 * 56);
        assert_eq!(&bytes[72..88], &AssetId(0xA7).to_bytes());
        assert_eq!(&bytes[88..92], &3.5f32.to_le_bytes());
        assert_eq!(&bytes[92..94], &512u16.to_le_bytes());
        assert_eq!(HlodDesc::decode(&bytes).unwrap(), desc);
        // No emissive texture: a scale of 0.
        let plain = HlodDesc {
            emissive_scale: 0.0,
            atlas_px: 64,
            ..with_atlas()
        };
        assert_eq!(HlodDesc::decode(&plain.encode().unwrap()).unwrap(), plain);
    }

    #[test]
    fn version_2_descriptors_are_refused() {
        // A version 2 descriptor as WPART-20 wrote it: the 72-byte header, no atlas fields.
        let desc = sample();
        let v3 = desc.encode().unwrap();
        let mut v2 = v3[..72].to_vec();
        v2[4..6].copy_from_slice(&2u16.to_le_bytes());
        v2.extend_from_slice(&v3[96..]);
        let err = HlodDesc::decode(&v2).unwrap_err();
        assert!(err.to_string().contains("another version"), "{err}");
        // The v3 bytes with only the version changed back are refused too.
        let mut relabelled = v3.clone();
        relabelled[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(HlodDesc::decode(&relabelled).is_err());
    }

    #[test]
    fn an_atlas_descriptor_with_materials_or_no_mesh_is_refused() {
        let bad = [
            HlodDesc {
                materials: vec![AssetId(4)],
                ..with_atlas()
            },
            HlodDesc {
                mesh: AssetId::NONE,
                triangle_count: 0,
                ..with_atlas()
            },
            HlodDesc {
                atlas_px: 0,
                ..with_atlas()
            },
            HlodDesc {
                atlas_px: 32,
                ..with_atlas()
            },
            HlodDesc {
                atlas_px: 768,
                ..with_atlas()
            },
            HlodDesc {
                atlas_px: 8192,
                ..with_atlas()
            },
            HlodDesc {
                emissive_scale: -1.0,
                ..with_atlas()
            },
            HlodDesc {
                emissive_scale: f32::INFINITY,
                ..with_atlas()
            },
            HlodDesc {
                atlas_px: 512,
                ..sample()
            },
            HlodDesc {
                emissive_scale: 1.0,
                ..sample()
            },
        ];
        for desc in bad {
            assert!(desc.encode().is_err(), "{desc:?}");
        }
        // The same faults written into good bytes are refused by the reader.
        let good = with_atlas().encode().unwrap();
        let patch = |at: usize, with: &[u8]| {
            let mut bytes = good.clone();
            bytes[at..at + with.len()].copy_from_slice(with);
            bytes
        };
        for bytes in [
            patch(16, &[0u8; 16]),
            patch(88, &(-2.0f32).to_le_bytes()),
            patch(92, &100u16.to_le_bytes()),
            patch(92, &0u16.to_le_bytes()),
        ] {
            assert!(HlodDesc::decode(&bytes).is_err());
        }
        // An atlas proxy that names a material.
        let mut named = good[..96].to_vec();
        named[6..8].copy_from_slice(&1u16.to_le_bytes());
        named.extend_from_slice(&AssetId(4).to_bytes());
        named.extend_from_slice(&good[96..]);
        assert!(HlodDesc::decode(&named).is_err());
    }

    #[test]
    fn an_atlas_container_reads_back_and_refuses_damage() {
        let (albedo, normal, orm, emissive) = (mtex(1, 40), mtex(2, 33), mtex(3, 21), mtex(4, 9));
        let atlas = HlodAtlas {
            px: 256,
            albedo: &albedo,
            normal: &normal,
            orm: &orm,
            emissive: Some(&emissive),
        };
        let good = atlas.encode();
        assert_eq!(good.len(), 28 + 40 + 33 + 21 + 9);
        assert_eq!(&good[..4], b"MHAT");
        assert_eq!(HlodAtlas::parse(&good).unwrap(), atlas);
        let plain = HlodAtlas {
            emissive: None,
            ..atlas
        };
        let plain_bytes = plain.encode();
        assert_eq!(HlodAtlas::parse(&plain_bytes).unwrap(), plain);
        for len in 0..good.len() {
            assert!(HlodAtlas::parse(&good[..len]).is_err(), "{len}");
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(HlodAtlas::parse(&longer).is_err());
        let patch = |at: usize, with: &[u8]| {
            let mut bytes = good.clone();
            bytes[at..at + with.len()].copy_from_slice(with);
            bytes
        };
        for bytes in [
            patch(0, b"MHAX"),
            patch(4, &2u16.to_le_bytes()),
            patch(6, &100u16.to_le_bytes()),
            patch(6, &32u16.to_le_bytes()),
            patch(8, &0u16.to_le_bytes()),
            patch(8, &3u16.to_le_bytes()),
            patch(10, &[1]),
            patch(12, &0u32.to_le_bytes()),
            patch(24, &u32::MAX.to_le_bytes()),
            patch(28, b"XTEX"),
        ] {
            assert!(HlodAtlas::parse(&bytes).is_err());
        }
        let mut rng = Rng::stream(0x4D48_4154, StreamId(2));
        for case in 0..20_000 {
            let len = rng.range_u32(0..200) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            if case % 2 == 0 {
                let keep = (rng.range_u32(4..29) as usize).min(bytes.len());
                bytes[..keep].copy_from_slice(&good[..keep]);
            }
            if case % 4 == 1 {
                bytes = good.clone();
                let at = rng.range_u32(0..good.len() as u32) as usize;
                bytes[at] ^= 1 << rng.range_u32(0..8);
            }
            if let Ok(atlas) = HlodAtlas::parse(&bytes) {
                // Whatever reads back is an atlas with exactly these bytes.
                assert_eq!(atlas.encode(), bytes);
            }
        }
    }

    #[test]
    fn the_origin_is_the_cell_centre_on_the_ground() {
        let grid = GridDesc::default();
        let cell = CellId::new(1, 254, 259, 0).unwrap();
        let origin = hlod_origin(cell, &grid);
        let bounds = cell.bounds(&grid);
        assert_eq!(origin.0.x, bounds.min.0.x + 128.0);
        assert_eq!(origin.0.z, bounds.min.0.z + 128.0);
        assert_eq!(origin.0.y, 0.0);
        assert_ne!(HLOD_MESH_KIND, HLOD_DESC_KIND);
        assert_ne!(HLOD_ATLAS_KIND, HLOD_DESC_KIND);
        assert_ne!(HLOD_ATLAS_KIND, HLOD_MESH_KIND);
    }
}
