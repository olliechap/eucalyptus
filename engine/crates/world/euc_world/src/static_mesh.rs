//! The cooked static meshes of a cell (`MSTM`): meshes placed in the world that never move,
//! which a client draws as the renderer's compact static instances (REND-31,
//! `euc_world_render::WorldStatics`). The cook writes one payload of kind
//! [`STATIC_MESHES_KIND`] per cell (and per data layer) that has any; a server never loads it.
//!
//! Layout, version 1, little-endian: a 20-byte header, then 88 bytes a mesh:
//!
//! ```text
//!  0  magic "MSTM"
//!  4  version u16
//!  6  zero u16
//!  8  cell u64 (CellId bits)
//! 16  mesh count u32
//! 20  meshes, 88 bytes each:
//!       mesh asset id (16), material asset id (16; zero is the default material),
//!       position 3 x f64 (world metres), rotation 4 x f32 (x, y, z, w), scale 3 x f32,
//!       flags u32 (the renderer's instance flags)
//! ```
//!
//! A payload has one valid encoding, and [`StaticMeshes::decode`] refuses anything else without
//! panicking.

use euc_asset_db::AssetId;
use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::manifest::payload_kind_hash;
use crate::{CellId, WorldError};

/// Payload kind of a cell's static meshes.
pub const STATIC_MESHES_KIND: u64 = payload_kind_hash("static_meshes");
/// The name [`STATIC_MESHES_KIND`] is hashed from.
pub const STATIC_MESHES_NAME: &str = "static_meshes";
pub const STATIC_MESHES_MAGIC: [u8; 4] = *b"MSTM";
pub const STATIC_MESHES_VERSION: u16 = 1;

const HEADER_LEN: usize = 20;
const MESH_LEN: usize = 88;
/// How far a rotation's length may be from 1.
const ROTATION_TOLERANCE: f32 = 1.0e-3;

/// One placed static mesh.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StaticMesh {
    /// The cooked mesh. Never [`AssetId::NONE`].
    pub mesh: AssetId,
    /// The material it is drawn with; [`AssetId::NONE`] is the default material.
    pub material: AssetId,
    pub position: WorldPos,
    /// A unit quaternion.
    pub rotation: Quat,
    /// Finite and non-zero on every axis; negative mirrors.
    pub scale: Vec3,
    /// The renderer's instance flags (shadow casting and the like).
    pub flags: u32,
}

impl StaticMesh {
    fn check(&self) -> Result<(), String> {
        if self.mesh == AssetId::NONE {
            return Err("a mesh with the zero asset id".into());
        }
        let p = self.position.0;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err("a position that is not finite".into());
        }
        let q = self.rotation;
        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        if !len.is_finite() || (len - 1.0).abs() > ROTATION_TOLERANCE {
            return Err("a rotation that is not a unit quaternion".into());
        }
        let s = self.scale;
        if [s.x, s.y, s.z].iter().any(|v| !v.is_finite() || *v == 0.0) {
            return Err("a scale that is zero or not finite".into());
        }
        Ok(())
    }
}

/// A cell's static meshes, as one payload.
#[derive(Clone, PartialEq, Debug)]
pub struct StaticMeshes {
    pub cell: CellId,
    pub meshes: Vec<StaticMesh>,
}

impl StaticMeshes {
    fn bad(cell: CellId, reason: String) -> WorldError {
        WorldError::PayloadDecode {
            cell,
            kind: STATIC_MESHES_NAME,
            reason,
        }
    }

    /// The payload's bytes. An `Err` names what no payload may hold.
    pub fn encode(&self) -> Result<Vec<u8>, WorldError> {
        let count = u32::try_from(self.meshes.len())
            .map_err(|_| Self::bad(self.cell, "more than u32::MAX meshes".into()))?;
        for mesh in &self.meshes {
            mesh.check()
                .map_err(|reason| Self::bad(self.cell, reason))?;
        }
        let mut out = Vec::with_capacity(HEADER_LEN + MESH_LEN * self.meshes.len());
        out.extend(STATIC_MESHES_MAGIC);
        out.extend(STATIC_MESHES_VERSION.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(self.cell.to_bits().to_le_bytes());
        out.extend(count.to_le_bytes());
        for mesh in &self.meshes {
            out.extend(mesh.mesh.to_bytes());
            out.extend(mesh.material.to_bytes());
            let p = mesh.position.0;
            for v in [p.x, p.y, p.z] {
                out.extend(v.to_le_bytes());
            }
            let q = mesh.rotation;
            let s = mesh.scale;
            for v in [q.x, q.y, q.z, q.w, s.x, s.y, s.z] {
                out.extend(v.to_le_bytes());
            }
            out.extend(mesh.flags.to_le_bytes());
        }
        Ok(out)
    }

    /// Reads a payload. Never panics, whatever the bytes.
    pub fn decode(bytes: &[u8]) -> Result<StaticMeshes, WorldError> {
        let none = CellId::from_bits(0);
        let Some(header) = bytes.get(..HEADER_LEN) else {
            return Err(Self::bad(none, "shorter than its header".into()));
        };
        if header[..4] != STATIC_MESHES_MAGIC {
            return Err(Self::bad(none, "not a static mesh payload".into()));
        }
        if u16::from_le_bytes([header[4], header[5]]) != STATIC_MESHES_VERSION {
            return Err(Self::bad(none, "written by another version".into()));
        }
        if header[6] != 0 || header[7] != 0 {
            return Err(Self::bad(none, "a reserved field is not zero".into()));
        }
        let cell = CellId::from_bits(u64::from_le_bytes(take(header, 8)));
        let count = u32::from_le_bytes(take(header, 16));
        // In u64, so no count can overflow.
        let expected = HEADER_LEN as u64 + MESH_LEN as u64 * u64::from(count);
        if bytes.len() as u64 != expected {
            return Err(Self::bad(
                cell,
                "its length does not match its count".into(),
            ));
        }
        let meshes = bytes[HEADER_LEN..]
            .as_chunks::<MESH_LEN>()
            .0
            .iter()
            .map(|m| {
                let f32_at = |at: usize| f32::from_le_bytes(take(m, at));
                let f64_at = |at: usize| f64::from_le_bytes(take(m, at));
                StaticMesh {
                    mesh: AssetId::from_bytes(take(m, 0)),
                    material: AssetId::from_bytes(take(m, 16)),
                    position: WorldPos(DVec3::new(f64_at(32), f64_at(40), f64_at(48))),
                    rotation: Quat {
                        x: f32_at(56),
                        y: f32_at(60),
                        z: f32_at(64),
                        w: f32_at(68),
                    },
                    scale: Vec3::new(f32_at(72), f32_at(76), f32_at(80)),
                    flags: u32::from_le_bytes(take(m, 84)),
                }
            })
            .collect::<Vec<_>>();
        for mesh in &meshes {
            mesh.check().map_err(|reason| Self::bad(cell, reason))?;
        }
        Ok(StaticMeshes { cell, meshes })
    }
}

/// `N` bytes of `bytes` from `at`; the caller has checked the length.
fn take<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    fn mesh(id: u128, x: f64) -> StaticMesh {
        StaticMesh {
            mesh: AssetId(id),
            material: AssetId(id + 1000),
            position: WorldPos(DVec3::new(100_000.0 + x, 12.5, -99_000.25)),
            rotation: Quat {
                x: 0.0,
                y: 0.6,
                z: 0.0,
                w: 0.8,
            },
            scale: Vec3::new(1.5, 1.5, 1.5),
            flags: 1,
        }
    }

    fn sample() -> StaticMeshes {
        StaticMeshes {
            cell: CellId::new(0, 7, 9, 0).unwrap(),
            meshes: vec![mesh(3, 0.0), mesh(4, 0.125), mesh(3, -7.0)],
        }
    }

    #[test]
    fn round_trips() {
        let payload = sample();
        let bytes = payload.encode().unwrap();
        assert_eq!(bytes.len(), HEADER_LEN + 3 * MESH_LEN);
        assert_eq!(StaticMeshes::decode(&bytes).unwrap(), payload);
        let empty = StaticMeshes {
            cell: payload.cell,
            meshes: Vec::new(),
        };
        let bytes = empty.encode().unwrap();
        assert_eq!(bytes.len(), HEADER_LEN);
        assert_eq!(StaticMeshes::decode(&bytes).unwrap(), empty);
    }

    #[test]
    fn refuses_what_no_payload_may_hold() {
        let bad = |edit: fn(&mut StaticMesh)| {
            let mut payload = sample();
            edit(&mut payload.meshes[1]);
            assert!(payload.encode().is_err());
        };
        bad(|m| m.mesh = AssetId::NONE);
        bad(|m| m.position.0.y = f64::NAN);
        bad(|m| m.rotation.w = 0.5);
        bad(|m| m.rotation.x = f32::INFINITY);
        bad(|m| m.scale.y = 0.0);
        bad(|m| m.scale.z = f32::NAN);
        // A mirror is allowed: the renderer stores it in the full layout.
        let mut payload = sample();
        payload.meshes[0].scale.x = -1.0;
        assert!(payload.encode().is_ok());
    }

    #[test]
    fn refuses_damaged_bytes() {
        let bytes = sample().encode().unwrap();
        let refused = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut b = bytes.clone();
            edit(&mut b);
            assert!(StaticMeshes::decode(&b).is_err());
        };
        refused(&|b| b[0] = b'X');
        refused(&|b| b[4] = 9);
        refused(&|b| b[6] = 1);
        refused(&|b| b[16] = 4);
        refused(&|b| b.push(0));
        // The second mesh's id to zero.
        refused(&|b| b[HEADER_LEN + MESH_LEN..HEADER_LEN + MESH_LEN + 16].fill(0));
        // The first mesh's rotation w to 2.
        refused(&|b| b[HEADER_LEN + 68..HEADER_LEN + 72].copy_from_slice(&2.0f32.to_le_bytes()));
    }

    #[test]
    fn never_panics_on_any_bytes() {
        let bytes = sample().encode().unwrap();
        for len in 0..bytes.len() {
            assert!(StaticMeshes::decode(&bytes[..len]).is_err());
        }
        let mut rng = Rng::stream(0x5747, StreamId(1));
        for _ in 0..2_000 {
            let mut b = bytes.clone();
            for _ in 0..1 + rng.next_u32() % 4 {
                let at = rng.next_u32() as usize % b.len();
                b[at] ^= 1 << (rng.next_u32() % 8);
            }
            // Either outcome is fine; it must not panic, and a success re-encodes to itself.
            if let Ok(payload) = StaticMeshes::decode(&b) {
                assert_eq!(payload.encode().unwrap(), b);
            }
        }
    }
}
