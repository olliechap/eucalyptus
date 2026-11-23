//! Navigation's spawn capacity export (POP-10): how much sidewalk and drivable lane a lane
//! chunk puts in each square tile of its cell, which population's cook turns into a cell's
//! `.mpopcap` without re-deriving it from the lanes.

use euc_math::Vec3;

use crate::{LaneChunk, LaneKind};

/// Most tiles along a side that [`LaneChunk::tile_capacity`] measures.
pub const MAX_CAPACITY_TILES_PER_SIDE: u32 = 256;

/// What a chunk's lanes put in one tile.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LaneTileCapacity {
    /// Sidewalk area: each sidewalk lane's length in the tile times its width, m². Sidewalks
    /// that overlap are counted twice.
    pub sidewalk_m2: f32,
    /// Length of drivable lanes in the tile, m: car and bus lanes, each direction counted.
    pub lane_m: f32,
}

impl LaneChunk {
    /// The chunk's sidewalk area and drivable lane length in each of `tiles_per_side` by
    /// `tiles_per_side` square tiles of `tile_size_m`, laid from the chunk's origin along +X
    /// and +Z, row-major (`z * tiles_per_side + x`). A lane is cut where it crosses a tile
    /// edge and each piece counts in the tile its middle is in; pieces outside every tile
    /// count nowhere. Bike, tram, rail and parking lanes and junction curves add nothing.
    /// Empty for a tile size that is not positive and finite, or no tiles or more than
    /// [`MAX_CAPACITY_TILES_PER_SIDE`] a side.
    pub fn tile_capacity(&self, tile_size_m: f32, tiles_per_side: u32) -> Vec<LaneTileCapacity> {
        if !(tile_size_m > 0.0 && tile_size_m.is_finite())
            || tiles_per_side == 0
            || tiles_per_side > MAX_CAPACITY_TILES_PER_SIDE
        {
            return Vec::new();
        }
        let n = tiles_per_side as usize;
        let mut tiles = vec![LaneTileCapacity::default(); n * n];
        let mut cuts: Vec<f32> = Vec::new();
        for lane in &self.lanes {
            let (sidewalk, drivable) = match lane.kind {
                LaneKind::Sidewalk => (true, false),
                LaneKind::Car | LaneKind::Bus => (false, true),
                _ => continue,
            };
            for w in lane.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                // Where the segment crosses a tile edge, as a fraction of it.
                cuts.clear();
                cuts.extend([0.0, 1.0]);
                for (from, to) in [(a.x, b.x), (a.z, b.z)] {
                    let (from, to) = (from / tile_size_m, to / tile_size_m);
                    let (lo, hi) = (from.min(to), from.max(to));
                    if !(lo.is_finite() && hi.is_finite()) || hi - lo > (2 * n) as f32 {
                        continue;
                    }
                    let mut edge = lo.floor() + 1.0;
                    while edge < hi {
                        cuts.push((edge - from) / (to - from));
                        edge += 1.0;
                    }
                }
                cuts.sort_by(f32::total_cmp);
                for t in cuts.windows(2) {
                    let (p, q) = (lerp(a, b, t[0]), lerp(a, b, t[1]));
                    let length = (q - p).length();
                    let mid = (p + q) * 0.5;
                    let (x, z) = (mid.x / tile_size_m, mid.z / tile_size_m);
                    if !(x >= 0.0 && z >= 0.0 && x < n as f32 && z < n as f32) {
                        continue;
                    }
                    let tile = &mut tiles[z as usize * n + x as usize];
                    if sidewalk {
                        tile.sidewalk_m2 += length * lane.width_m;
                    }
                    if drivable {
                        tile.lane_m += length;
                    }
                }
            }
        }
        tiles
    }
}

fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChunkLane, LaneChunkKey, LaneKey};
    use euc_math::{DVec3, WorldPos};

    fn lane(kind: LaneKind, width_m: f32, points: Vec<Vec3>) -> ChunkLane {
        ChunkLane {
            key: LaneKey {
                road: 1,
                lane: 0,
                reverse: false,
            },
            kind,
            width_m,
            speed_limit_mps: 10.0,
            s_entry_m: 0.0,
            s_exit_m: 1.0,
            points,
            left: None,
            right: None,
        }
    }

    #[test]
    fn lanes_are_measured_tile_by_tile() {
        let chunk = LaneChunk {
            key: LaneChunkKey(1),
            origin: WorldPos(DVec3::new(-64.0, 0.0, 128.0)),
            lanes: vec![
                // A car lane along z = 10 from x = 4 to 60.
                lane(
                    LaneKind::Car,
                    3.5,
                    vec![Vec3::new(4.0, 0.0, 10.0), Vec3::new(60.0, 0.0, 10.0)],
                ),
                // A 2 m sidewalk along x = 40 from z = 0 to 64, past the cell's far edge.
                lane(
                    LaneKind::Sidewalk,
                    2.0,
                    vec![Vec3::new(40.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 80.0)],
                ),
                // A diagonal bus lane through the cell's middle, and a bike lane, which counts
                // nowhere.
                lane(
                    LaneKind::Bus,
                    3.0,
                    vec![Vec3::new(20.0, 0.0, 44.0), Vec3::new(44.0, 0.0, 20.0)],
                ),
                lane(
                    LaneKind::Bike,
                    1.5,
                    vec![Vec3::new(1.0, 0.0, 1.0), Vec3::new(60.0, 0.0, 1.0)],
                ),
            ],
            connectors: Vec::new(),
            junctions: Vec::new(),
        };
        // Two tiles of 32 m a side: (0, 0), (1, 0), (0, 1), (1, 1).
        let tiles = chunk.tile_capacity(32.0, 2);
        assert_eq!(tiles.len(), 4);
        let diagonal = (12.0f32 * 12.0 * 2.0).sqrt();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        // The car lane: 28 m in (0, 0), 28 m in (1, 0). The bus lane: half its length in
        // (1, 0) and half in (0, 1), through the corner they share with the other two.
        assert!(near(tiles[0].lane_m, 28.0), "{tiles:?}");
        assert!(near(tiles[1].lane_m, 28.0 + diagonal), "{tiles:?}");
        assert!(near(tiles[2].lane_m, diagonal), "{tiles:?}");
        assert!(near(tiles[3].lane_m, 0.0), "{tiles:?}");
        // The sidewalk: 32 m in each of (1, 0) and (1, 1), times 2 m; the 16 m past the cell
        // count nowhere.
        assert!(near(tiles[1].sidewalk_m2, 64.0) && near(tiles[3].sidewalk_m2, 64.0));
        assert!(near(tiles[0].sidewalk_m2, 0.0) && near(tiles[2].sidewalk_m2, 0.0));
        // Bad tiles measure nothing.
        assert!(chunk.tile_capacity(0.0, 2).is_empty());
        assert!(chunk.tile_capacity(f32::NAN, 2).is_empty());
        assert!(chunk.tile_capacity(32.0, 0).is_empty());
        assert!(chunk
            .tile_capacity(32.0, MAX_CAPACITY_TILES_PER_SIDE + 1)
            .is_empty());
    }
}
