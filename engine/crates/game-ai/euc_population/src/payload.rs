//! The cooked per-cell population payloads (POP-10): a leaf cell's district raster and polygon
//! overrides (`.mdist`) and its spawn capacity (`.mpopcap`).
//!
//! Both are little-endian: four magic bytes, a `u16` version, a `u16` that must be 0, the
//! cell's bits, then the body. Decoding refuses anything that is not exactly one valid payload,
//! never panics, and never allocates more than the bytes given can fill.

use euc_world::{CellId, GridDesc};

use crate::{
    CellCapacity, DistrictId, DistrictPolygon, DistrictRaster, PopulationError, TileCapacity,
    DISTRICT_RASTER_SIDE,
};

/// `.mdist` magic.
pub const DISTRICT_CELL_MAGIC: [u8; 4] = *b"MDST";
/// `.mdist` version this build writes and reads.
pub const DISTRICT_CELL_VERSION: u16 = 1;
/// `.mpopcap` magic.
pub const CAPACITY_CELL_MAGIC: [u8; 4] = *b"MPCP";
/// `.mpopcap` version this build writes and reads.
pub const CAPACITY_CELL_VERSION: u16 = 1;

const HEADER_LEN: usize = 16;
const TEXELS: usize = DISTRICT_RASTER_SIDE * DISTRICT_RASTER_SIDE;
/// District, priority and corner count.
const POLYGON_FIXED_LEN: usize = 2 + 4 + 4;
const POINT_LEN: usize = 16;
const TILES: usize = 16;

/// One leaf cell's cooked districts: its raster and the polygon overrides that reach into it,
/// clipped to the cell (`.mdist`).
#[derive(Clone, Debug, PartialEq)]
pub struct DistrictCellData {
    pub cell: CellId,
    pub raster: DistrictRaster,
    /// In priority order for ties: a later polygon wins over an earlier one of equal priority.
    pub polygons: Vec<DistrictPolygon>,
}

impl DistrictCellData {
    /// The cook step: `cell`'s raster and every polygon of `polygons` (in authoring order)
    /// clipped to the cell's square on `grid`. Polygons that miss the cell are left out, so
    /// each cell carries only what can change a lookup inside it.
    pub fn cook(
        grid: &GridDesc,
        cell: CellId,
        raster: DistrictRaster,
        polygons: &[DistrictPolygon],
    ) -> Result<DistrictCellData, PopulationError> {
        if !(cell.level() == 0 && cell.slab() == 0 && grid.contains_cell(cell)) {
            return Err(PopulationError::NotALeafCell(cell));
        }
        let bounds = cell.bounds(grid);
        let (min, max) = (
            [bounds.min.0.x, bounds.min.0.z],
            [bounds.max.0.x, bounds.max.0.z],
        );
        let polygons = polygons
            .iter()
            .filter_map(|polygon| {
                let points = clip_to_square(&polygon.points, min, max);
                (points.len() >= 3 && twice_area(&points) != 0.0).then_some(DistrictPolygon {
                    district: polygon.district,
                    priority: polygon.priority,
                    points,
                })
            })
            .collect();
        Ok(DistrictCellData {
            cell,
            raster,
            polygons,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let points: usize = self.polygons.iter().map(|p| p.points.len()).sum();
        let mut out = Vec::with_capacity(
            HEADER_LEN
                + TEXELS * 2
                + 4
                + self.polygons.len() * POLYGON_FIXED_LEN
                + points * POINT_LEN,
        );
        header(
            &mut out,
            DISTRICT_CELL_MAGIC,
            DISTRICT_CELL_VERSION,
            self.cell,
        );
        for texel in &self.raster.texels {
            out.extend_from_slice(&texel.0.to_le_bytes());
        }
        out.extend_from_slice(&(self.polygons.len() as u32).to_le_bytes());
        for polygon in &self.polygons {
            out.extend_from_slice(&polygon.district.0.to_le_bytes());
            out.extend_from_slice(&polygon.priority.to_le_bytes());
            out.extend_from_slice(&(polygon.points.len() as u32).to_le_bytes());
            for p in &polygon.points {
                out.extend_from_slice(&p[0].to_le_bytes());
                out.extend_from_slice(&p[1].to_le_bytes());
            }
        }
        out
    }

    /// Reads `.mdist` bytes. Corners must be finite; whether the polygons are usable is the
    /// map's check ([`crate::DistrictMap::set_cell_polygons`]).
    pub fn decode(bytes: &[u8]) -> Result<DistrictCellData, PopulationError> {
        let mut r = Reader::open(bytes, DISTRICT_CELL_MAGIC, DISTRICT_CELL_VERSION, ".mdist")?;
        let cell = CellId::from_bits(r.u64()?);
        let mut raster = DistrictRaster::filled(DistrictId(0));
        for texel in &mut raster.texels {
            *texel = DistrictId(r.u16()?);
        }
        let count = r.u32()? as usize;
        if count > r.left() / POLYGON_FIXED_LEN {
            return Err(r.bad("more polygons than bytes"));
        }
        let mut polygons = Vec::with_capacity(count);
        for _ in 0..count {
            let district = DistrictId(r.u16()?);
            let priority = r.i32()?;
            let corners = r.u32()? as usize;
            if corners > r.left() / POINT_LEN {
                return Err(r.bad("more corners than bytes"));
            }
            let mut points = Vec::with_capacity(corners);
            for _ in 0..corners {
                let p = [r.f64()?, r.f64()?];
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return Err(r.bad("a corner is not finite"));
                }
                points.push(p);
            }
            polygons.push(DistrictPolygon {
                district,
                priority,
                points,
            });
        }
        r.finish()?;
        Ok(DistrictCellData {
            cell,
            raster,
            polygons,
        })
    }
}

/// One leaf cell's cooked spawn capacity (`.mpopcap`): per 32 m spawn tile, sidewalk area and
/// lane length, measured from navigation's lane data by the world's cook.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityCellData {
    pub cell: CellId,
    pub capacity: CellCapacity,
}

impl CapacityCellData {
    /// The cook step: `cell`'s capacity from what was measured in each of its 16 spawn tiles
    /// (row-major, as [`crate::SpawnTile::index_in_cell`]): sidewalk area and lane length,
    /// which navigation's lane chunk gives (`euc_nav::LaneChunk::tile_capacity`). Sidewalk
    /// area is capped at the tile's ground, which overlapping sidewalks can pass; anything
    /// not finite or negative is refused.
    pub fn cook(
        grid: &GridDesc,
        cell: CellId,
        measured: &[TileCapacity],
    ) -> Result<CapacityCellData, PopulationError> {
        if !(cell.level() == 0 && cell.slab() == 0 && grid.contains_cell(cell)) {
            return Err(PopulationError::NotALeafCell(cell));
        }
        if measured.len() != TILES {
            return Err(PopulationError::Invalid(format!(
                "{} spawn tiles measured for a cell of {TILES}",
                measured.len()
            )));
        }
        let side = crate::SpawnTile::size_m(grid);
        let area = (side * side) as f32;
        let mut tiles = [TileCapacity::default(); TILES];
        for (tile, m) in tiles.iter_mut().zip(measured) {
            if !(m.sidewalk_m2 >= 0.0
                && m.sidewalk_m2.is_finite()
                && m.lane_m >= 0.0
                && m.lane_m.is_finite())
            {
                return Err(PopulationError::Invalid(format!(
                    "measured spawn tile capacity {m:?} is negative or not a number"
                )));
            }
            *tile = TileCapacity {
                sidewalk_m2: m.sidewalk_m2.min(area),
                lane_m: m.lane_m,
            };
        }
        Ok(CapacityCellData {
            cell,
            capacity: CellCapacity { tiles },
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + TILES * 8);
        header(
            &mut out,
            CAPACITY_CELL_MAGIC,
            CAPACITY_CELL_VERSION,
            self.cell,
        );
        for tile in &self.capacity.tiles {
            out.extend_from_slice(&tile.sidewalk_m2.to_le_bytes());
            out.extend_from_slice(&tile.lane_m.to_le_bytes());
        }
        out
    }

    /// Reads `.mpopcap` bytes. Values must be finite and not negative.
    pub fn decode(bytes: &[u8]) -> Result<CapacityCellData, PopulationError> {
        let mut r = Reader::open(
            bytes,
            CAPACITY_CELL_MAGIC,
            CAPACITY_CELL_VERSION,
            ".mpopcap",
        )?;
        let cell = CellId::from_bits(r.u64()?);
        let mut tiles = [TileCapacity::default(); TILES];
        for tile in &mut tiles {
            let (sidewalk_m2, lane_m) = (r.f32()?, r.f32()?);
            if !(sidewalk_m2 >= 0.0
                && sidewalk_m2.is_finite()
                && lane_m >= 0.0
                && lane_m.is_finite())
            {
                return Err(r.bad("a tile's capacity is negative or not a number"));
            }
            *tile = TileCapacity {
                sidewalk_m2,
                lane_m,
            };
        }
        r.finish()?;
        Ok(CapacityCellData {
            cell,
            capacity: CellCapacity { tiles },
        })
    }
}

fn header(out: &mut Vec<u8>, magic: [u8; 4], version: u16, cell: CellId) {
    out.extend_from_slice(&magic);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&cell.to_bits().to_le_bytes());
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn open(
        bytes: &'a [u8],
        magic: [u8; 4],
        version: u16,
        what: &'static str,
    ) -> Result<Reader<'a>, PopulationError> {
        let mut r = Reader { bytes, at: 0, what };
        if r.take(4)? != magic {
            return Err(r.bad("wrong magic"));
        }
        let found = r.u16()?;
        if found != version {
            return Err(PopulationError::Invalid(format!(
                "{what} version {found}: this build reads version {version}"
            )));
        }
        if r.u16()? != 0 {
            return Err(r.bad("reserved bytes are not zero"));
        }
        Ok(r)
    }

    fn bad(&self, why: &str) -> PopulationError {
        PopulationError::Invalid(format!("{}: {why}", self.what))
    }

    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], PopulationError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| self.bad("ends early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], PopulationError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, PopulationError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, PopulationError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, PopulationError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, PopulationError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, PopulationError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, PopulationError> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    fn finish(&self) -> Result<(), PopulationError> {
        if self.left() == 0 {
            Ok(())
        } else {
            Err(self.bad("bytes after the end"))
        }
    }
}

fn twice_area(points: &[[f64; 2]]) -> f64 {
    let mut sum = 0.0;
    let mut j = points.len() - 1;
    for (i, pi) in points.iter().enumerate() {
        sum += points[j][0] * pi[1] - pi[0] * points[j][1];
        j = i;
    }
    sum
}

/// Clips a polygon to the square from `min` to `max` (Sutherland–Hodgman, one side at a time).
/// A concave polygon may come out with edges doubled back along the square's sides; they
/// cancel in the map's even-odd test, so every point strictly inside the square reads as it
/// did before. Repeated corners are dropped.
fn clip_to_square(points: &[[f64; 2]], min: [f64; 2], max: [f64; 2]) -> Vec<[f64; 2]> {
    let mut out = points.to_vec();
    // (axis, bound, keep the side above the bound)
    for (axis, bound, above) in [
        (0, min[0], true),
        (0, max[0], false),
        (1, min[1], true),
        (1, max[1], false),
    ] {
        if out.is_empty() {
            break;
        }
        let inside = |p: &[f64; 2]| {
            if above {
                p[axis] >= bound
            } else {
                p[axis] <= bound
            }
        };
        let input = std::mem::take(&mut out);
        let mut prev = input[input.len() - 1];
        for &cur in &input {
            let (pin, cin) = (inside(&prev), inside(&cur));
            if cin != pin {
                let t = (bound - prev[axis]) / (cur[axis] - prev[axis]);
                let mut cut = [
                    prev[0] + (cur[0] - prev[0]) * t,
                    prev[1] + (cur[1] - prev[1]) * t,
                ];
                cut[axis] = bound;
                out.push(cut);
            }
            if cin {
                out.push(cur);
            }
            prev = cur;
        }
    }
    out.dedup();
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::DistrictMap;
    use euc_math::{DVec3, WorldPos};

    pub(crate) fn grid() -> GridDesc {
        // 16 leaf cells of 64 m a side; cell (8, 8) starts at the world origin.
        GridDesc::new(64.0, 3, 4, 64.0).unwrap()
    }

    pub(crate) fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    /// A raster of two districts: `west` on the cell's four western columns, `east` on the rest.
    pub(crate) fn halves(west: u16, east: u16) -> DistrictRaster {
        let mut raster = DistrictRaster::filled(DistrictId(east));
        for z in 0..DISTRICT_RASTER_SIDE {
            for x in 0..DISTRICT_RASTER_SIDE / 2 {
                raster.set(x, z, DistrictId(west));
            }
        }
        raster
    }

    /// A concave "L" across cells (8, 8), (9, 8) and (8, 9), and a triangle inside (8, 8).
    fn polygons() -> Vec<DistrictPolygon> {
        vec![
            DistrictPolygon {
                district: DistrictId(7),
                priority: 1,
                points: vec![
                    [10.0, 10.0],
                    [100.0, 10.0],
                    [100.0, 30.0],
                    [30.0, 30.0],
                    [30.0, 100.0],
                    [10.0, 100.0],
                ],
            },
            DistrictPolygon {
                district: DistrictId(9),
                priority: 1,
                points: vec![[20.0, 5.0], [50.0, 5.0], [35.0, 50.0]],
            },
        ]
    }

    pub(crate) fn capacity() -> CapacityCellData {
        let mut tiles = [TileCapacity::default(); TILES];
        for (i, tile) in tiles.iter_mut().enumerate() {
            *tile = TileCapacity {
                sidewalk_m2: 10.0 * i as f32,
                lane_m: 2.5 * i as f32,
            };
        }
        CapacityCellData {
            cell: cell(9, 8),
            capacity: CellCapacity { tiles },
        }
    }

    #[test]
    fn district_payload_round_trips() {
        let grid = grid();
        let data = DistrictCellData::cook(&grid, cell(8, 8), halves(1, 2), &polygons()).unwrap();
        assert_eq!(data.polygons.len(), 2);
        let bytes = data.encode();
        assert_eq!(&bytes[..4], b"MDST");
        assert_eq!(DistrictCellData::decode(&bytes).unwrap(), data);
        // Cooking twice gives the same bytes.
        let again = DistrictCellData::cook(&grid, cell(8, 8), halves(1, 2), &polygons()).unwrap();
        assert_eq!(again.encode(), bytes);
        // A cell the polygons miss carries none; a cell that is not a leaf is refused.
        let far = DistrictCellData::cook(&grid, cell(12, 12), halves(1, 2), &polygons()).unwrap();
        assert!(far.polygons.is_empty());
        assert!(
            DistrictCellData::cook(&grid, cell(8, 8).parent().unwrap(), halves(1, 2), &[]).is_err()
        );
    }

    #[test]
    fn capacity_payload_round_trips() {
        let data = capacity();
        let bytes = data.encode();
        assert_eq!(&bytes[..4], b"MPCP");
        assert_eq!(bytes.len(), HEADER_LEN + TILES * 8);
        assert_eq!(CapacityCellData::decode(&bytes).unwrap(), data);
    }

    #[test]
    fn capacity_cook_caps_sidewalk_at_the_tile_and_refuses_bad_measures() {
        let grid = grid();
        // 16 m spawn tiles: 256 m² of ground each.
        let mut measured = [TileCapacity {
            sidewalk_m2: 40.0,
            lane_m: 32.0,
        }; TILES];
        measured[3].sidewalk_m2 = 300.0;
        let data = CapacityCellData::cook(&grid, cell(9, 8), &measured).unwrap();
        assert_eq!(data.capacity.tiles[3].sidewalk_m2, 256.0);
        assert_eq!(data.capacity.tiles[0].sidewalk_m2, 40.0);
        assert_eq!(data.capacity.tiles[15].lane_m, 32.0);
        assert!(CapacityCellData::cook(&grid, cell(9, 8), &measured[..15]).is_err());
        measured[0].lane_m = f32::NAN;
        assert!(CapacityCellData::cook(&grid, cell(9, 8), &measured).is_err());
        assert!(
            CapacityCellData::cook(&grid, cell(99, 8), &[TileCapacity::default(); TILES]).is_err()
        );
    }

    #[test]
    fn cooked_polygons_read_as_the_whole_polygons_inside_their_cell() {
        let grid = grid();
        let whole = polygons();
        let mut reference = DistrictMap::new(grid, DistrictId(0));
        for polygon in &whole {
            reference.add_polygon(polygon.clone()).unwrap();
        }
        let mut cooked = DistrictMap::new(grid, DistrictId(0));
        for (x, y) in [(8, 8), (9, 8), (8, 9), (9, 9)] {
            let data = DistrictCellData::cook(
                &grid,
                cell(x, y),
                DistrictRaster::filled(DistrictId(0)),
                &whole,
            )
            .unwrap();
            let decoded = DistrictCellData::decode(&data.encode()).unwrap();
            cooked
                .set_cell_polygons(decoded.cell, decoded.polygons)
                .unwrap();
        }
        // Every point of a 0.37 m lattice, edges and corners of the cells included.
        let mut checked = 0;
        for i in 0..340 {
            for j in 0..340 {
                let pos = WorldPos(DVec3::new(
                    0.37 * f64::from(i) + 0.013,
                    0.0,
                    0.37 * f64::from(j) + 0.013,
                ));
                assert_eq!(
                    cooked.district_at(pos),
                    reference.district_at(pos),
                    "{pos:?}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 340 * 340);
    }

    #[test]
    fn damaged_payloads_are_refused_without_panicking() {
        let grid = grid();
        let district = DistrictCellData::cook(&grid, cell(8, 8), halves(1, 2), &polygons())
            .unwrap()
            .encode();
        let capacity = capacity().encode();
        for bytes in [&district, &capacity] {
            let decode = |b: &[u8]| {
                if b.starts_with(b"MDST") {
                    DistrictCellData::decode(b).map(|_| ())
                } else {
                    CapacityCellData::decode(b).map(|_| ())
                }
            };
            assert!(decode(bytes).is_ok());
            // Every cut, and every byte flipped, is refused or decodes; nothing panics.
            for len in 0..bytes.len() {
                assert!(decode(&bytes[..len]).is_err(), "cut at {len}");
            }
            for at in 0..bytes.len() {
                let mut damaged = bytes.to_vec();
                damaged[at] ^= 0xff;
                let _ = decode(&damaged);
            }
            let mut longer = bytes.to_vec();
            longer.push(0);
            assert!(decode(&longer).is_err());
            let mut newer = bytes.to_vec();
            newer[4] = 2;
            let err = decode(&newer).unwrap_err().to_string();
            assert!(err.contains("version 2"), "{err}");
        }
        // A capacity that is not a number, and a polygon count past the bytes, are refused.
        let mut nan = capacity.clone();
        nan[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(CapacityCellData::decode(&nan).is_err());
        let mut many = district.clone();
        let at = HEADER_LEN + TEXELS * 2;
        many[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(DistrictCellData::decode(&many).is_err());
    }
}
