//! The cooked tile payload: the bytes of the `"terrain"` cell payload kind.
//!
//! Little-endian, no padding, fixed size for a resolution `n` (`q = n - 1`):
//!
//! | Offset | Field |
//! |---|---|
//! | 0 | magic `"MTRT"` |
//! | 4 | version `u16` |
//! | 6 | resolution `u16` (129 or 513) |
//! | 8 | cell `u64` ([`CellId::to_bits`]): a leaf cell, or a higher level for a far heightfield |
//! | 16 | sample spacing in metres `f32` |
//! | 20 | height scale `i8`: the step is `2^scale` metres |
//! | 21 | layer count `u8` (0 to 8) |
//! | 22 | reserved `u16`, zero |
//! | 24 | height offset `i32`, in steps |
//! | 28 | layer ids `[u16; 8]`, unused slots `0xFFFF` |
//! | 44 | heights `u16 × n²`, row-major |
//! | | normals `u16 × n²` (octahedral, 8 bits per axis) |
//! | | weights `[u8; 4] × n²`, plane 0, then plane 1 |
//! | | holes `q² / 8` bytes, one bit per quad |
//! | | quad materials `u8 × q²` |
//!
//! A 129² tile is 218,168 bytes. The payload is not compressed here: the package it is stored
//! in compresses each payload (world partition spec, Data formats).
//!
//! [`HeightfieldTile::decode`] never panics on any bytes, and `encode(decode(b)) == b` for
//! every `b` it accepts.

use euc_math::OctNormal16;
use euc_world::CellId;

use crate::tile::{
    HeightfieldTile, TileParts, HERO_TILE_RESOLUTION, MAX_TILE_LAYERS, TILE_RESOLUTION,
};
use crate::{TerrainError, TerrainLayerId};

/// The first four bytes of a cooked tile payload.
pub const TILE_MAGIC: [u8; 4] = *b"MTRT";
/// The payload version this build writes and reads.
pub const TILE_VERSION: u16 = 1;

const HEADER_LEN: usize = 44;

/// Bytes of a cooked tile payload of `resolution`, or `None` if no tile has that resolution.
pub fn payload_len(resolution: u16) -> Option<usize> {
    if resolution != TILE_RESOLUTION && resolution != HERO_TILE_RESOLUTION {
        return None;
    }
    let n = usize::from(resolution);
    let q = n - 1;
    Some(HEADER_LEN + n * n * (2 + 2 + 8) + q * q / 8 + q * q)
}

impl HeightfieldTile {
    /// The tile as a cooked payload.
    pub fn encode(&self) -> Vec<u8> {
        let len = payload_len(self.resolution()).unwrap_or(HEADER_LEN);
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&TILE_MAGIC);
        out.extend_from_slice(&TILE_VERSION.to_le_bytes());
        out.extend_from_slice(&self.resolution().to_le_bytes());
        out.extend_from_slice(&self.cell().to_bits().to_le_bytes());
        out.extend_from_slice(&self.spacing_m().to_le_bytes());
        out.extend_from_slice(&self.height_scale_log2().to_le_bytes());
        out.push(self.layer_ids().len() as u8);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.height_offset_steps().to_le_bytes());
        for id in self.layer_id_slots() {
            out.extend_from_slice(&id.0.to_le_bytes());
        }
        for h in self.heights() {
            out.extend_from_slice(&h.to_le_bytes());
        }
        for n in self.normals() {
            out.extend_from_slice(&n.0.to_le_bytes());
        }
        for w in self.all_weights() {
            out.extend_from_slice(w);
        }
        out.extend_from_slice(self.holes());
        out.extend_from_slice(self.quad_material());
        debug_assert_eq!(out.len(), len);
        out
    }

    /// Reads a cooked payload. Any bytes that are not exactly one valid tile are an error.
    pub fn decode(bytes: &[u8]) -> Result<HeightfieldTile, TerrainError> {
        let bad = TerrainError::PayloadDecode;
        let header: &[u8; HEADER_LEN] = bytes
            .get(..HEADER_LEN)
            .and_then(|h| h.try_into().ok())
            .ok_or(bad("shorter than the header"))?;
        if header[..4] != TILE_MAGIC {
            return Err(bad("not a terrain tile"));
        }
        let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        if u16_at(4) != TILE_VERSION {
            return Err(bad("unknown version"));
        }
        let resolution = u16_at(6);
        let len = payload_len(resolution).ok_or(bad("resolution is not 129 or 513"))?;
        if bytes.len() != len {
            return Err(bad("wrong length for the resolution"));
        }
        if u16_at(22) != 0 {
            return Err(bad("reserved bytes are not zero"));
        }
        let mut word = [0u8; 8];
        word.copy_from_slice(&header[8..16]);
        let cell = CellId::from_bits(u64::from_le_bytes(word));
        let spacing_m = f32::from_le_bytes([header[16], header[17], header[18], header[19]]);
        let height_scale_log2 = header[20] as i8;
        let layer_count = usize::from(header[21]);
        let height_offset_steps =
            i32::from_le_bytes([header[24], header[25], header[26], header[27]]);
        if layer_count > MAX_TILE_LAYERS {
            return Err(bad("more than 8 layers"));
        }
        let mut layer_ids = Vec::with_capacity(layer_count);
        for slot in 0..MAX_TILE_LAYERS {
            let id = TerrainLayerId(u16_at(28 + slot * 2));
            if slot < layer_count {
                layer_ids.push(id);
            } else if id != TerrainLayerId::NONE {
                return Err(bad("an unused layer slot holds a layer"));
            }
        }

        let n = usize::from(resolution);
        let q = n - 1;
        let body = &bytes[HEADER_LEN..];
        let (heights, body) = body.split_at(n * n * 2);
        let (normals, body) = body.split_at(n * n * 2);
        let (weights, body) = body.split_at(n * n * 8);
        let (holes, quad_material) = body.split_at(q * q / 8);
        let u16s = |b: &[u8]| -> Vec<u16> {
            let (pairs, _) = b.as_chunks::<2>();
            pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect()
        };
        HeightfieldTile::new(TileParts {
            cell,
            resolution,
            spacing_m,
            height_scale_log2,
            height_offset_steps,
            heights: u16s(heights),
            normals: u16s(normals).into_iter().map(OctNormal16).collect(),
            weights: weights.as_chunks::<4>().0.to_vec(),
            layer_ids,
            holes: holes.to_vec(),
            quad_material: quad_material.to_vec(),
        })
        .map_err(|err| match err {
            TerrainError::BadTile(reason) => bad(reason),
            _ => bad("more than 8 layers"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::tests::tile_from;

    fn cell() -> CellId {
        CellId::new(0, 1234, 77, 0).unwrap()
    }

    #[test]
    fn payload_sizes_match_the_layout() {
        assert_eq!(payload_len(129), Some(218_168));
        assert_eq!(
            payload_len(513),
            Some(44 + 513 * 513 * 12 + 32_768 + 262_144)
        );
        assert_eq!(payload_len(128), None);
        assert_eq!(payload_len(0), None);
    }

    #[test]
    fn a_tile_round_trips_through_its_payload() {
        for resolution in [129, 513] {
            let tile = tile_from(cell(), resolution, |i, j| (i * 31 + j * 17) as u16);
            let bytes = tile.encode();
            assert_eq!(Some(bytes.len()), payload_len(resolution));
            let back = HeightfieldTile::decode(&bytes).unwrap();
            assert_eq!(back, tile);
            assert_eq!(back.encode(), bytes);
        }
    }

    #[test]
    fn the_header_is_laid_out_as_documented() {
        let bytes = tile_from(cell(), 129, |_, _| 0).encode();
        assert_eq!(&bytes[..4], b"MTRT");
        assert_eq!(&bytes[4..8], &[1, 0, 129, 0]);
        assert_eq!(bytes[8..16], cell().to_bits().to_le_bytes());
        assert_eq!(bytes[16..20], 1.0f32.to_le_bytes());
        assert_eq!(bytes[20] as i8, -4);
        assert_eq!(bytes[21], 2);
        assert_eq!(&bytes[22..24], &[0, 0]);
        assert_eq!(bytes[24..28], (-160i32).to_le_bytes());
        assert_eq!(&bytes[28..34], &[3, 0, 1, 0, 0xFF, 0xFF]);
    }

    #[test]
    fn decode_refuses_damaged_headers() {
        let good = tile_from(cell(), 129, |i, _| i as u16).encode();
        let damaged = |at: usize, value: u8| {
            let mut b = good.clone();
            b[at] = value;
            HeightfieldTile::decode(&b)
        };
        for (at, value) in [
            (0, b'X'),  // magic
            (4, 2),     // version
            (6, 130),   // resolution
            (14, 0x40), // cell slab
            (19, 0xFF), // spacing becomes NaN
            (20, 5),    // scale
            (21, 9),    // layer count
            (21, 1),    // slot 1 then holds a layer it should not
            (22, 1),    // reserved
            (30, 3),    // layer listed twice
        ] {
            assert!(
                matches!(damaged(at, value), Err(TerrainError::PayloadDecode(_))),
                "byte {at}"
            );
        }
        assert!(HeightfieldTile::decode(&good[..good.len() - 1]).is_err());
        let mut longer = good.clone();
        longer.push(0);
        assert!(HeightfieldTile::decode(&longer).is_err());
        assert!(HeightfieldTile::decode(&[]).is_err());
        assert!(HeightfieldTile::decode(b"MTRT").is_err());
        // A quad material past the tile's layers.
        let mut b = good.clone();
        let last = b.len() - 1;
        b[last] = 2;
        assert!(HeightfieldTile::decode(&b).is_err());
    }
}
