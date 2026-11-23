//! `.mlane`: one cell's cooked lane chunk as bytes (NAV-06).

use euc_math::{DVec3, Vec3, WorldPos};

use crate::lane::{
    ChunkConnector, ChunkJunction, ChunkLane, JunctionId, LaneChunk, LaneChunkKey, LaneKey,
    LaneKind,
};
use crate::NavError;

/// The first four bytes of a lane chunk.
pub const MLANE_MAGIC: [u8; 4] = *b"MLNE";
/// The `.mlane` version this build writes and reads.
pub const MLANE_VERSION: u16 = 1;
/// File extension of a cooked lane chunk.
pub const MLANE_EXTENSION: &str = "mlane";

const HEADER_LEN: usize = 52;
const LANE_FIXED_LEN: usize = 32;
const CONNECTOR_FIXED_LEN: usize = 36;
const JUNCTION_FIXED_LEN: usize = 24;
const NO_NEIGHBOUR: u16 = u16::MAX;

fn push_v3(out: &mut Vec<u8>, v: Vec3) {
    for c in [v.x, v.y, v.z] {
        out.extend_from_slice(&c.to_le_bytes());
    }
}

impl LaneChunk {
    /// The chunk as `.mlane` bytes, little-endian:
    ///
    /// | Offset | Field |
    /// |---|---|
    /// | 0 | magic `"MLNE"` |
    /// | 4 | version `u16`, reserved `u16` (zero) |
    /// | 8 | chunk key `u64` |
    /// | 16 | origin `[f64; 3]` |
    /// | 40 | lane, connector and junction counts, `u32` each |
    ///
    /// then each lane (`road u32`, `lane u8`, `reverse u8`, `kind u8`, zero `u8`, `width f32`,
    /// `speed limit f32`, `s_entry f32`, `s_exit f32`, `left u16`, `right u16` (`0xFFFF` for
    /// none), `point count u32`, points `[f32; 3]`), each connector (`from road u32`, `from lane
    /// u8`, `from reverse u8`, `to lane u8`, `to reverse u8`, `to road u32`, `from_s f32`,
    /// `to_s f32`, `junction u32`, `arm_in u8`, three zero bytes, `min radius f32`, `point count
    /// u32`, points) and each junction (`id u32`, `pos [f32; 3]`, `radius f32`, `signal arm
    /// count u32`, arms `u8`).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&MLANE_MAGIC);
        out.extend_from_slice(&MLANE_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.key.0.to_le_bytes());
        for c in [self.origin.0.x, self.origin.0.y, self.origin.0.z] {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for n in [
            self.lanes.len(),
            self.connectors.len(),
            self.junctions.len(),
        ] {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        for lane in &self.lanes {
            out.extend_from_slice(&lane.key.road.to_le_bytes());
            out.extend_from_slice(&[
                lane.key.lane,
                u8::from(lane.key.reverse),
                lane.kind.code(),
                0,
            ]);
            for v in [
                lane.width_m,
                lane.speed_limit_mps,
                lane.s_entry_m,
                lane.s_exit_m,
            ] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for side in [lane.left, lane.right] {
                out.extend_from_slice(&side.unwrap_or(NO_NEIGHBOUR).to_le_bytes());
            }
            out.extend_from_slice(&(lane.points.len() as u32).to_le_bytes());
            for p in &lane.points {
                push_v3(&mut out, *p);
            }
        }
        for c in &self.connectors {
            out.extend_from_slice(&c.from.road.to_le_bytes());
            out.extend_from_slice(&[
                c.from.lane,
                u8::from(c.from.reverse),
                c.to.lane,
                u8::from(c.to.reverse),
            ]);
            out.extend_from_slice(&c.to.road.to_le_bytes());
            out.extend_from_slice(&c.from_s_m.to_le_bytes());
            out.extend_from_slice(&c.to_s_m.to_le_bytes());
            out.extend_from_slice(&c.junction.0.to_le_bytes());
            out.extend_from_slice(&[c.arm_in, 0, 0, 0]);
            out.extend_from_slice(&c.min_radius_m.to_le_bytes());
            out.extend_from_slice(&(c.points.len() as u32).to_le_bytes());
            for p in &c.points {
                push_v3(&mut out, *p);
            }
        }
        for j in &self.junctions {
            out.extend_from_slice(&j.id.0.to_le_bytes());
            push_v3(&mut out, j.pos);
            out.extend_from_slice(&j.radius_m.to_le_bytes());
            out.extend_from_slice(&(j.signal_arms.len() as u32).to_le_bytes());
            out.extend_from_slice(&j.signal_arms);
        }
        out
    }

    /// Reads `.mlane` bytes. Anything that is not exactly one valid chunk is an error; it never
    /// panics and never allocates more than the bytes given can fill.
    pub fn decode(bytes: &[u8]) -> Result<LaneChunk, NavError> {
        let bad = NavError::BadLaneChunk;
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MLANE_MAGIC {
            return Err(bad("not a lane chunk"));
        }
        if r.u16()? != MLANE_VERSION {
            return Err(bad("unknown version"));
        }
        if r.u16()? != 0 {
            return Err(bad("reserved bytes are not zero"));
        }
        let key = LaneChunkKey(r.u64()?);
        let origin = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
        let lane_count = r.u32()? as usize;
        let connector_count = r.u32()? as usize;
        let junction_count = r.u32()? as usize;
        debug_assert_eq!(r.at, HEADER_LEN);
        if lane_count > r.left() / LANE_FIXED_LEN
            || connector_count > r.left() / CONNECTOR_FIXED_LEN
            || junction_count > r.left() / JUNCTION_FIXED_LEN
        {
            return Err(bad("a count is larger than the chunk"));
        }
        let mut lanes = Vec::with_capacity(lane_count);
        for _ in 0..lane_count {
            let road = r.u32()?;
            let [lane, reverse, kind, zero] = r.array::<4>()?;
            if reverse > 1 || zero != 0 {
                return Err(bad("a lane's flags are malformed"));
            }
            let kind = LaneKind::from_code(kind).ok_or(bad("unknown lane kind"))?;
            let (width_m, speed_limit_mps, s_entry_m, s_exit_m) =
                (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
            let side = |v: u16| (v != NO_NEIGHBOUR).then_some(v);
            let (left, right) = (side(r.u16()?), side(r.u16()?));
            let points = r.points()?;
            lanes.push(ChunkLane {
                key: LaneKey {
                    road,
                    lane,
                    reverse: reverse == 1,
                },
                kind,
                width_m,
                speed_limit_mps,
                s_entry_m,
                s_exit_m,
                points,
                left,
                right,
            });
        }
        let mut connectors = Vec::with_capacity(connector_count);
        for _ in 0..connector_count {
            let from_road = r.u32()?;
            let [from_lane, from_rev, to_lane, to_rev] = r.array::<4>()?;
            if from_rev > 1 || to_rev > 1 {
                return Err(bad("a connector's flags are malformed"));
            }
            let to_road = r.u32()?;
            let (from_s_m, to_s_m) = (r.f32()?, r.f32()?);
            let junction = JunctionId(r.u32()?);
            let [arm_in, a, b, c] = r.array::<4>()?;
            if a != 0 || b != 0 || c != 0 {
                return Err(bad("reserved bytes are not zero"));
            }
            let min_radius_m = r.f32()?;
            let points = r.points()?;
            connectors.push(ChunkConnector {
                from: LaneKey {
                    road: from_road,
                    lane: from_lane,
                    reverse: from_rev == 1,
                },
                from_s_m,
                to: LaneKey {
                    road: to_road,
                    lane: to_lane,
                    reverse: to_rev == 1,
                },
                to_s_m,
                junction,
                arm_in,
                min_radius_m,
                points,
            });
        }
        let mut junctions = Vec::with_capacity(junction_count);
        for _ in 0..junction_count {
            let id = JunctionId(r.u32()?);
            let pos = r.v3()?;
            let radius_m = r.f32()?;
            let arms = r.u32()? as usize;
            if arms > r.left() {
                return Err(bad("a junction's arm count is larger than the chunk"));
            }
            let signal_arms = r.take(arms)?.to_vec();
            junctions.push(ChunkJunction {
                id,
                pos,
                radius_m,
                signal_arms,
            });
        }
        if r.left() != 0 {
            return Err(bad("bytes after the last record"));
        }
        let chunk = LaneChunk {
            key,
            origin,
            lanes,
            connectors,
            junctions,
        };
        chunk.validate()?;
        Ok(chunk)
    }
}

/// A cursor over chunk bytes. Every read is checked; floats must be finite.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], NavError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(NavError::BadLaneChunk("the chunk ends early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NavError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, NavError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, NavError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, NavError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, NavError> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(NavError::BadLaneChunk("a number is not finite"))
        }
    }

    fn f64(&mut self) -> Result<f64, NavError> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(NavError::BadLaneChunk("a number is not finite"))
        }
    }

    fn v3(&mut self) -> Result<Vec3, NavError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn points(&mut self) -> Result<Vec<Vec3>, NavError> {
        let n = self.u32()? as usize;
        if n < 2 || n > self.left() / 12 {
            return Err(NavError::BadLaneChunk("a point count is wrong"));
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.v3()?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk() -> LaneChunk {
        LaneChunk {
            key: LaneChunkKey(0x0123_4567_89ab_cdef),
            origin: WorldPos(DVec3::new(64.0, 0.0, -192.0)),
            lanes: vec![
                ChunkLane {
                    key: LaneKey {
                        road: 3,
                        lane: 0,
                        reverse: false,
                    },
                    kind: LaneKind::Car,
                    width_m: 3.5,
                    speed_limit_mps: 13.9,
                    s_entry_m: 0.0,
                    s_exit_m: 20.0,
                    points: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.5, 0.0)],
                    left: None,
                    right: Some(1),
                },
                ChunkLane {
                    key: LaneKey {
                        road: 3,
                        lane: 1,
                        reverse: false,
                    },
                    kind: LaneKind::Bus,
                    width_m: 3.5,
                    speed_limit_mps: 13.9,
                    s_entry_m: 0.0,
                    s_exit_m: 20.0,
                    points: vec![
                        Vec3::new(0.0, 0.0, 3.5),
                        Vec3::new(10.0, 0.2, 3.5),
                        Vec3::new(20.0, 0.5, 3.5),
                    ],
                    left: Some(0),
                    right: None,
                },
            ],
            connectors: vec![ChunkConnector {
                from: LaneKey {
                    road: 3,
                    lane: 0,
                    reverse: false,
                },
                from_s_m: 20.0,
                to: LaneKey {
                    road: 4,
                    lane: 1,
                    reverse: true,
                },
                to_s_m: 50.0,
                junction: JunctionId(9),
                arm_in: 2,
                min_radius_m: 8.5,
                points: vec![Vec3::new(20.0, 0.5, 0.0), Vec3::new(26.0, 0.5, 6.0)],
            }],
            junctions: vec![ChunkJunction {
                id: JunctionId(9),
                pos: Vec3::new(26.0, 0.5, 0.0),
                radius_m: 6.0,
                signal_arms: vec![0, 2],
            }],
        }
    }

    #[test]
    fn a_chunk_round_trips_through_its_bytes() {
        let c = chunk();
        let bytes = c.encode();
        assert_eq!(&bytes[..4], b"MLNE");
        assert_eq!(
            bytes.len(),
            HEADER_LEN + (32 + 24) + (32 + 36) + (36 + 24) + (24 + 2)
        );
        assert_eq!(LaneChunk::decode(&bytes), Ok(c));
    }

    #[test]
    fn decode_refuses_damaged_chunks() {
        let good = chunk().encode();
        let damaged = |at: usize, value: u8| {
            let mut b = good.clone();
            b[at] = value;
            LaneChunk::decode(&b)
        };
        for (at, value) in [
            (0, b'X'),   // magic
            (4, 9),      // version
            (6, 1),      // reserved
            (40, 200),   // lane count past the chunk
            (44, 200),   // connector count past the chunk
            (48, 200),   // junction count past the chunk
            (57, 2),     // reverse flag
            (58, 7),     // lane kind
            (59, 1),     // lane padding
            (63, 0xFF),  // width becomes NaN
            (75, 0xC1),  // s_exit becomes negative
            (76, 5),     // left neighbour out of range
            (80, 1),     // point count 1
            (80, 0xFF),  // point count past the chunk
        ] {
            assert!(
                matches!(damaged(at, value), Err(NavError::BadLaneChunk(_))),
                "byte {at}"
            );
        }
        for cut in [0, 3, 51, 52, 60, good.len() - 1] {
            assert!(LaneChunk::decode(&good[..cut]).is_err(), "cut {cut}");
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(LaneChunk::decode(&longer).is_err());
        // The origin's x becomes infinite.
        let mut inf = good.clone();
        inf[22] = 0xF0;
        inf[23] = 0x7F;
        assert!(LaneChunk::decode(&inf).is_err());
    }
}
