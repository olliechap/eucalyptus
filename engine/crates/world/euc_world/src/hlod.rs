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
//!
//! From the impostor level up (level 2 by default), an object that has an impostor asset is
//! not merged into the mesh: the descriptor lists where to draw its impostor. The impostor
//! assets are baked by geometry and are only named here.
//!
//! Layout, version 2, little-endian: 72 bytes, then 16 bytes per material, then 56 bytes per
//! impostor:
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
//! 72  material asset ids, 16 bytes each, strictly ascending; the zero id is the default material
//!     impostors, 56 bytes each: asset id (16), position 3 x f32 from the cell's HLOD origin,
//!     rotation 4 x f32 (x, y, z, w), scale 3 x f32; ascending by asset id, then by the
//!     numbers in that order
//! ```
//!
//! A descriptor has one valid encoding, and [`HlodDesc::decode`] refuses anything else without
//! panicking.

use euc_asset_db::AssetId;
use euc_math::{DVec3, WorldPos};

use crate::manifest::payload_kind_hash;
use crate::{CellId, GridDesc, WorldError};

/// Payload kind of a cell's HLOD proxy mesh.
pub const HLOD_MESH_KIND: u64 = payload_kind_hash("hlod");
/// Payload kind of a cell's HLOD descriptor.
pub const HLOD_DESC_KIND: u64 = payload_kind_hash("hlod_desc");
pub const HLOD_DESC_MAGIC: [u8; 4] = *b"MHLD";
pub const HLOD_DESC_VERSION: u16 = 2;

const HEADER_LEN: usize = 72;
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
        };
        desc.check().map_err(|reason| desc.bad(reason))?;
        Ok(desc)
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
        }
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
        assert_eq!(bytes.len(), 72 + 3 * 16 + 3 * 56);
        assert_eq!(&bytes[..4], b"MHLD");
        assert_eq!(HlodDesc::decode(&bytes).unwrap(), desc);
        let none = HlodDesc {
            materials: Vec::new(),
            impostors: Vec::new(),
            ..desc
        };
        let bytes = none.encode().unwrap();
        assert_eq!(bytes.len(), 72);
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
            patch(72 + 16, &[0u8; 16]),
            // The second impostor moved before the first; an impostor with no asset.
            patch(72 + 48 + 56 + 16, &1.0f32.to_le_bytes()),
            patch(72 + 48, &[0u8; 16]),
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
                let keep = (rng.range_u32(4..73) as usize).min(bytes.len());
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
    fn the_origin_is_the_cell_centre_on_the_ground() {
        let grid = GridDesc::default();
        let cell = CellId::new(1, 254, 259, 0).unwrap();
        let origin = hlod_origin(cell, &grid);
        let bounds = cell.bounds(&grid);
        assert_eq!(origin.0.x, bounds.min.0.x + 128.0);
        assert_eq!(origin.0.z, bounds.min.0.z + 128.0);
        assert_eq!(origin.0.y, 0.0);
        assert_ne!(HLOD_MESH_KIND, HLOD_DESC_KIND);
    }
}
