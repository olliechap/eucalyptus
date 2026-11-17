//! A cell's cooked nav tiles and their payload: `MNVC`, a version, the cell, then the tiles
//! as `.mnav` bytes, which `euc_nav` reads. Little-endian.

use euc_nav::{decode_tiles, encode_tiles, NavError, NavTile};
use euc_world::CellId;

use crate::NavCellLayout;

/// The first four bytes of a nav cell payload.
pub const NAV_CELL_MAGIC: [u8; 4] = *b"MNVC";
/// The payload version this build writes and the newest it reads.
pub const NAV_CELL_VERSION: u16 = 1;

const HEADER_LEN: usize = 4 + 2 + 8;

/// One leaf cell's cooked nav tiles: every agent layer's tiles together, in the order the
/// cook wrote them.
#[derive(Clone, Debug)]
pub struct NavCellData {
    pub cell: CellId,
    pub tiles: Vec<NavTile>,
}

impl NavCellData {
    /// The payload bytes. The same tiles in the same order give the same bytes.
    pub fn encode(&self) -> Vec<u8> {
        let tiles: Vec<&NavTile> = self.tiles.iter().collect();
        let body = encode_tiles(&tiles);
        let mut out = Vec::with_capacity(HEADER_LEN + body.len());
        out.extend_from_slice(&NAV_CELL_MAGIC);
        out.extend_from_slice(&NAV_CELL_VERSION.to_le_bytes());
        out.extend_from_slice(&self.cell.to_bits().to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// Reads a payload. Refuses bytes that are not one, a newer version, and tiles that do
    /// not hold together; never panics on damaged bytes. It does not check that the tiles
    /// belong to the cell: [`Self::check`] does, against a layout.
    pub fn decode(bytes: &[u8]) -> Result<NavCellData, NavError> {
        if bytes.len() < 4 || bytes[..4] != NAV_CELL_MAGIC {
            return Err(NavError::BadMagic);
        }
        if bytes.len() < HEADER_LEN {
            return Err(NavError::Truncated);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version == 0 || version > NAV_CELL_VERSION {
            return Err(NavError::BadVersion(version));
        }
        let mut cell = [0u8; 8];
        cell.copy_from_slice(&bytes[6..HEADER_LEN]);
        let bits = u64::from_le_bytes(cell);
        Ok(NavCellData {
            cell: CellId::from_bits(bits),
            tiles: decode_tiles(&bytes[HEADER_LEN..])?,
        })
    }

    /// Checks that every tile is a tile of `cell` on `layout`: the cell can hold nav tiles,
    /// each tile's key is one of the cell's, its size is the layout's, it starts where the
    /// layout puts that key, and no key and agent layer comes twice.
    pub fn check(&self, layout: &NavCellLayout) -> Result<(), NavError> {
        let bad = |why: String| Err(NavError::Corrupt(why));
        if !layout.holds(self.cell) {
            return bad(format!("cell {} cannot hold nav tiles", self.cell));
        }
        for (at, tile) in self.tiles.iter().enumerate() {
            let key = tile.key();
            if layout.cell_of(key) != Some(self.cell) {
                return bad(format!("tile {key:?} is not a tile of cell {}", self.cell));
            }
            if tile.size_m() != layout.tile_size_m() {
                return bad(format!(
                    "tile {key:?} is {} m wide, not the world's {} m",
                    tile.size_m(),
                    layout.tile_size_m()
                ));
            }
            let (origin, want) = (tile.origin(), layout.tile_origin(key));
            if origin.0.x != want.0.x || origin.0.z != want.0.z {
                return bad(format!("tile {key:?} does not start where its key says"));
            }
            if self.tiles[..at].iter().any(|other| other.key() == key) {
                return bad(format!("tile {key:?} comes twice"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use euc_nav::{AgentProfile, AreaId, NavLayer, NavPoly, NavTileKey, TileParts};
    use euc_world::GridDesc;

    pub(crate) fn layout() -> NavCellLayout {
        // 16 leaf cells of 64 m, four 16 m tiles along each.
        NavCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap(), 16.0).unwrap()
    }

    pub(crate) fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    /// A tile of one square polygon at `height` that fills the tile at `(x, z)`, open to its
    /// neighbours on all four sides.
    pub(crate) fn square_tile(layout: &NavCellLayout, x: i32, z: i32, height: f32) -> NavTile {
        let key = NavTileKey {
            x,
            z,
            layer: NavLayer(0),
        };
        let size = layout.tile_size_m();
        NavTile::from_parts(TileParts {
            key: Some(key),
            origin: layout.tile_origin(key),
            agent: AgentProfile::default(),
            size_m: size,
            verts: vec![
                [0.0, height, 0.0],
                [0.0, height, size],
                [size, height, size],
                [size, height, 0.0],
            ],
            polys: vec![NavPoly {
                verts: [0, 1, 2, 3, 0, 0],
                neis: [0x8000, 0x8001, 0x8002, 0x8003, 0, 0],
                vert_count: 4,
                area: AreaId::WALKABLE,
            }],
            ..TileParts::default()
        })
        .unwrap()
    }

    /// Cell (9, 7) with two of its sixteen tiles.
    fn data() -> NavCellData {
        let layout = layout();
        NavCellData {
            cell: cell(9, 7),
            tiles: vec![
                square_tile(&layout, 36, 28, 0.0),
                square_tile(&layout, 39, 31, 2.0),
            ],
        }
    }

    #[test]
    fn the_payload_round_trips() {
        let data = data();
        let bytes = data.encode();
        assert_eq!(&bytes[..4], b"MNVC");
        assert_eq!(bytes, data.encode(), "the same bytes every time");
        let back = NavCellData::decode(&bytes).unwrap();
        assert_eq!(back.cell, data.cell);
        assert_eq!(back.tiles, data.tiles);
        back.check(&layout()).unwrap();
        // A cell with nothing walkable is a payload with no tiles.
        let empty = NavCellData {
            cell: cell(0, 0),
            tiles: Vec::new(),
        };
        let back = NavCellData::decode(&empty.encode()).unwrap();
        assert!(back.tiles.is_empty());
        back.check(&layout()).unwrap();
    }

    #[test]
    fn cut_and_damaged_payloads_are_refused_without_panicking() {
        let bytes = data().encode();
        for cut in 0..bytes.len() {
            assert!(NavCellData::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut wrong = bytes.clone();
        wrong[0] = b'X';
        assert_eq!(NavCellData::decode(&wrong).err(), Some(NavError::BadMagic));
        assert_eq!(NavCellData::decode(b"MNV").err(), Some(NavError::BadMagic));
        assert_eq!(
            NavCellData::decode(b"MNVC\x01").err(),
            Some(NavError::Truncated)
        );
        for version in [0u16, 2, 900] {
            let mut newer = bytes.clone();
            newer[4..6].copy_from_slice(&version.to_le_bytes());
            assert_eq!(
                NavCellData::decode(&newer).err(),
                Some(NavError::BadVersion(version))
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(NavCellData::decode(&longer).is_err());
        // Every single-byte change either still decodes or is refused: none panics.
        for at in 0..bytes.len() {
            let mut flipped = bytes.clone();
            flipped[at] ^= 0xA5;
            let _ = NavCellData::decode(&flipped).map(|data| data.check(&layout()));
        }
    }

    #[test]
    fn tiles_outside_their_cell_are_refused() {
        let layout = layout();
        data().check(&layout).unwrap();
        let refused = |change: &dyn Fn(&mut NavCellData), why: &str| {
            let mut data = data();
            change(&mut data);
            match data.check(&layout) {
                Err(NavError::Corrupt(reason)) => assert!(reason.contains(why), "{reason}"),
                other => panic!("{why}: {other:?}"),
            }
        };
        // A neighbouring cell's key, and the same tiles under another cell.
        refused(
            &|data| data.tiles.push(square_tile(&layout, 40, 28, 0.0)),
            "not a tile of cell",
        );
        refused(&|data| data.cell = cell(9, 8), "not a tile of cell");
        refused(
            &|data| data.tiles.push(square_tile(&layout, 36, 28, 1.0)),
            "comes twice",
        );
        // Cells that cannot hold nav tiles.
        refused(
            &|data| data.cell = CellId::new(1, 4, 3, 0).unwrap(),
            "cannot hold",
        );
        refused(
            &|data| data.cell = CellId::new(0, 9, 7, 40).unwrap(),
            "cannot hold",
        );
        refused(&|data| data.cell = cell(700, 7), "cannot hold");
        // A tile of another size, and one that starts somewhere else.
        refused(
            &|data| {
                let mut parts = data.tiles[0].to_parts();
                parts.size_m = 32.0;
                data.tiles[0] = NavTile::from_parts(parts).unwrap();
            },
            "m wide",
        );
        refused(
            &|data| {
                let mut parts = data.tiles[0].to_parts();
                parts.origin.0.x += 16.0;
                data.tiles[0] = NavTile::from_parts(parts).unwrap();
            },
            "does not start",
        );
        // The same key on two agent layers is two tiles.
        let mut two_layers = data();
        let mut parts = two_layers.tiles[0].to_parts();
        parts.key = parts.key.map(|key| NavTileKey {
            layer: NavLayer(1),
            ..key
        });
        parts.agent.layer = NavLayer(1);
        two_layers.tiles.push(NavTile::from_parts(parts).unwrap());
        two_layers.check(&layout).unwrap();
    }
}
