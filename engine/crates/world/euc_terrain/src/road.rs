//! Terrain splines as data: roads, rivers, paths and rail, and the per-cell road data the cook
//! writes for navigation's lane graph (TERR-07).
//!
//! A [`SplineRoad`] is authored; `euc_terrain_cook` turns it into flattened and painted source
//! tiles, mesh chunks and one [`RoadCellData`] per cell it crosses. Nothing here runs per
//! frame.

use euc_world::{CellId, GridDesc};

use crate::{SplineKind, SplinePoint, TerrainError, TerrainLayerId};

/// Most control points a spline may have.
pub const MAX_SPLINE_POINTS: usize = 4096;
/// Widest a spline may be at a control point, in metres.
pub const MAX_SPLINE_WIDTH_M: f32 = 256.0;
/// Steepest bank a control point may have, in radians (about 34 degrees).
pub const MAX_SPLINE_BANK_RAD: f32 = 0.6;

/// Which way traffic runs on a lane, relative to the direction its spline was drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LaneDirection {
    Forward,
    Backward,
    Both,
}

/// What may use a lane.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LaneKind {
    Car,
    Bus,
    Bike,
    Tram,
    Rail,
    Sidewalk,
    Parking,
}

/// One lane of a road, the same along its whole length.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneDesc {
    /// The lane's centre, in metres to the right of the spline (negative is left), facing the
    /// way the spline was drawn.
    pub offset_m: f32,
    pub width_m: f32,
    pub direction: LaneDirection,
    pub speed_limit_mps: f32,
    pub kind: LaneKind,
}

/// One point of a road's cross-section.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ProfilePoint {
    /// Where across the road: −1 is the left edge, 0 the centre and 1 the right edge, so the
    /// profile follows the road's width.
    pub edge: f32,
    /// Metres added to that, to the right (a kerb 0.3 m outside the right edge is `edge: 1.0,
    /// offset_m: 0.3`).
    pub offset_m: f32,
    /// Metres above the road surface.
    pub height_m: f32,
    /// Texture coordinate across the road.
    pub u: f32,
}

/// A road's cross-section, extruded along its spline into the road mesh: points from left to
/// right, joined by faces. Two points in the same place make a hard edge.
#[derive(Clone, PartialEq, Debug)]
pub struct RoadProfile {
    pub points: Vec<ProfilePoint>,
    /// Metres of road one repeat of the texture covers along the spline.
    pub v_length_m: f32,
}

impl RoadProfile {
    /// A flat strip from edge to edge, `lift_m` above the surface.
    pub fn flat(lift_m: f32) -> RoadProfile {
        let point = |edge: f32| ProfilePoint {
            edge,
            offset_m: 0.0,
            height_m: lift_m,
            u: (edge + 1.0) * 0.5,
        };
        RoadProfile {
            points: vec![point(-1.0), point(1.0)],
            v_length_m: 8.0,
        }
    }
}

/// A road, river, path or rail line: a curve through control points with a width and a bank
/// at each, that flattens and paints the terrain under it at cook time (TERRAIN-D6).
///
/// The curve is a centripetal Catmull-Rom spline through `points`. Positive bank lowers the
/// right edge, facing the way the spline was drawn. A `Path` paints but does not move the
/// ground.
#[derive(Clone, PartialEq, Debug)]
pub struct SplineRoad {
    /// The spline's id in its world. Lane records carry it.
    pub id: u32,
    pub kind: SplineKind,
    pub points: Vec<SplinePoint>,
    pub profile: RoadProfile,
    pub lanes: Vec<LaneDesc>,
    /// The layer painted under the spline.
    pub surface_layer: TerrainLayerId,
    /// The layer painted over the falloff beside it, fading out, if any.
    pub shoulder_layer: Option<TerrainLayerId>,
    /// Metres beside the spline over which the ground blends back to its own height.
    pub flatten_falloff_m: f32,
    /// Where splines overlap, the greater priority wins; the greater id on a tie.
    pub priority: i16,
}

impl SplineRoad {
    /// Checks that the cook can use the spline.
    pub fn validate(&self) -> Result<(), TerrainError> {
        let bad = |reason| TerrainError::BadSpline {
            id: self.id,
            reason,
        };
        if self.points.len() < 2 {
            return Err(bad("fewer than two points"));
        }
        if self.points.len() > MAX_SPLINE_POINTS {
            return Err(bad("more than 4096 points"));
        }
        for point in &self.points {
            let p = point.pos.0;
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return Err(bad("a point is not a number"));
            }
            if !(point.width_m > 0.0 && point.width_m <= MAX_SPLINE_WIDTH_M) {
                return Err(bad("a width is not between 0 and 256 m"));
            }
            if point.bank_rad.is_nan() || point.bank_rad.abs() > MAX_SPLINE_BANK_RAD {
                return Err(bad("a bank is steeper than 0.6 rad"));
            }
        }
        if self.points.windows(2).any(|pair| {
            let (a, b) = (pair[0].pos.0, pair[1].pos.0);
            a.x == b.x && a.z == b.z
        }) {
            return Err(bad("two points in a row are above one another"));
        }
        if !(self.flatten_falloff_m >= 0.0 && self.flatten_falloff_m <= MAX_SPLINE_WIDTH_M) {
            return Err(bad("the falloff is not between 0 and 256 m"));
        }
        if self.surface_layer == TerrainLayerId::NONE
            || self.shoulder_layer == Some(TerrainLayerId::NONE)
        {
            return Err(bad("a layer is the unused marker"));
        }
        if self.lanes.len() > usize::from(u8::MAX) {
            return Err(bad("more than 255 lanes"));
        }
        for lane in &self.lanes {
            if !(lane.offset_m.is_finite()
                && lane.width_m > 0.0
                && lane.width_m.is_finite()
                && lane.speed_limit_mps >= 0.0
                && lane.speed_limit_mps.is_finite())
            {
                return Err(bad("a lane has a bad offset, width or speed limit"));
            }
        }
        if self.profile.points.len() < 2 {
            return Err(bad("the profile has fewer than two points"));
        }
        if !(self.profile.v_length_m > 0.0 && self.profile.v_length_m.is_finite()) {
            return Err(bad("the profile's texture length is not positive"));
        }
        for point in &self.profile.points {
            if !(point.edge >= -1.0
                && point.edge <= 1.0
                && point.offset_m.is_finite()
                && point.height_m.is_finite()
                && point.u.is_finite())
            {
                return Err(bad("a profile point is out of range"));
            }
        }
        Ok(())
    }
}

/// One lane's run through one cell.
#[derive(Clone, PartialEq, Debug)]
pub struct LaneRecord {
    /// [`SplineRoad::id`].
    pub spline_id: u32,
    /// The lane's index in [`SplineRoad::lanes`].
    pub lane: u8,
    pub kind: LaneKind,
    pub direction: LaneDirection,
    pub width_m: f32,
    pub speed_limit_mps: f32,
    /// Distance along the spline where this run starts and ends, in metres.
    pub s_start_m: f32,
    pub s_end_m: f32,
    /// The lane's centre line from `s_start_m` to `s_end_m`: at least two points, as offsets
    /// from [`RoadCellData::origin`].
    pub points: Vec<[f32; 3]>,
}

/// One road's mouth at a junction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct JunctionArmRecord {
    pub spline_id: u32,
    /// Distance along the spline of the mouth, where the road's lanes stop.
    pub s_m: f32,
    /// True when the spline runs away from the junction as its distance grows.
    pub leaves: bool,
}

/// A place where roads meet. Lanes stop at its arms; navigation joins them across it.
#[derive(Clone, PartialEq, Debug)]
pub struct JunctionRecord {
    /// The junction's index in its world's cook.
    pub id: u32,
    /// Its centre, as an offset from [`RoadCellData::origin`].
    pub pos: [f32; 3],
    /// Distance from the centre to the arms' mouths.
    pub radius_m: f32,
    /// At least two arms, anticlockwise seen from above.
    pub arms: Vec<JunctionArmRecord>,
}

/// The road data of one leaf cell: its lane runs and the junctions centred in it. Read by
/// navigation as data (no crate edge) to build the lane graph.
#[derive(Clone, PartialEq, Debug)]
pub struct RoadCellData {
    pub cell: CellId,
    pub lanes: Vec<LaneRecord>,
    pub junctions: Vec<JunctionRecord>,
}

/// The first four bytes of a cooked road data payload.
pub const ROAD_DATA_MAGIC: [u8; 4] = *b"MTRD";
/// The road data version this build writes and reads.
pub const ROAD_DATA_VERSION: u16 = 1;

const HEADER_LEN: usize = 24;
const LANE_FIXED_LEN: usize = 28;
const JUNCTION_FIXED_LEN: usize = 24;
const ARM_LEN: usize = 12;

impl RoadCellData {
    /// The world position the records' offsets are from: the cell's centre on the ground
    /// plane, at height 0.
    pub fn origin(cell: CellId, grid: &GridDesc) -> euc_math::WorldPos {
        let centre = cell.bounds(grid).center();
        euc_math::WorldPos(euc_math::DVec3::new(centre.0.x, 0.0, centre.0.z))
    }

    /// The payload, little-endian:
    ///
    /// | Offset | Field |
    /// |---|---|
    /// | 0 | magic `"MTRD"` |
    /// | 4 | version `u16`, reserved `u16` (zero) |
    /// | 8 | cell `u64` |
    /// | 16 | lane count `u32`, junction count `u32` |
    ///
    /// then each lane (`spline_id u32`, `lane u8`, `kind u8`, `direction u8`, zero `u8`,
    /// `width f32`, `speed limit f32`, `s_start f32`, `s_end f32`, `point count u32`, points
    /// `[f32; 3]`) and each junction (`id u32`, `pos [f32; 3]`, `radius f32`, `arm count u32`,
    /// arms of `spline_id u32`, `s f32`, `leaves u8`, three zero bytes).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&ROAD_DATA_MAGIC);
        out.extend_from_slice(&ROAD_DATA_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.cell.to_bits().to_le_bytes());
        out.extend_from_slice(&(self.lanes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.junctions.len() as u32).to_le_bytes());
        for lane in &self.lanes {
            out.extend_from_slice(&lane.spline_id.to_le_bytes());
            out.extend_from_slice(&[
                lane.lane,
                lane_kind_code(lane.kind),
                direction_code(lane.direction),
                0,
            ]);
            for v in [
                lane.width_m,
                lane.speed_limit_mps,
                lane.s_start_m,
                lane.s_end_m,
            ] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&(lane.points.len() as u32).to_le_bytes());
            for v in lane.points.iter().flatten() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for junction in &self.junctions {
            out.extend_from_slice(&junction.id.to_le_bytes());
            for v in junction.pos.iter().chain([&junction.radius_m]) {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&(junction.arms.len() as u32).to_le_bytes());
            for arm in &junction.arms {
                out.extend_from_slice(&arm.spline_id.to_le_bytes());
                out.extend_from_slice(&arm.s_m.to_le_bytes());
                out.extend_from_slice(&[u8::from(arm.leaves), 0, 0, 0]);
            }
        }
        out
    }

    /// Reads a payload. Any bytes that are not exactly one valid payload are an error; it
    /// never panics, and never allocates more than the bytes given can fill.
    pub fn decode(bytes: &[u8]) -> Result<RoadCellData, TerrainError> {
        let bad = TerrainError::PayloadDecode;
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != ROAD_DATA_MAGIC {
            return Err(bad("not road data"));
        }
        if r.u16()? != ROAD_DATA_VERSION {
            return Err(bad("unknown version"));
        }
        if r.u16()? != 0 {
            return Err(bad("reserved bytes are not zero"));
        }
        let cell = CellId::from_bits(r.u64()?);
        if cell.level() != 0 || cell.slab() != 0 {
            return Err(bad("cell is not a level-0, slab-0 cell"));
        }
        let lane_count = r.u32()? as usize;
        let junction_count = r.u32()? as usize;
        debug_assert_eq!(r.at, HEADER_LEN);
        // A count the remaining bytes cannot hold is refused before anything is allocated.
        if lane_count > r.left() / LANE_FIXED_LEN || junction_count > r.left() / JUNCTION_FIXED_LEN
        {
            return Err(bad("a count is larger than the payload"));
        }
        let mut lanes = Vec::with_capacity(lane_count);
        for _ in 0..lane_count {
            let spline_id = r.u32()?;
            let [lane, kind, direction, zero] = r.array::<4>()?;
            if zero != 0 {
                return Err(bad("reserved bytes are not zero"));
            }
            let kind = lane_kind_from(kind).ok_or(bad("unknown lane kind"))?;
            let direction = direction_from(direction).ok_or(bad("unknown lane direction"))?;
            let width_m = r.f32()?;
            let speed_limit_mps = r.f32()?;
            let s_start_m = r.f32()?;
            let s_end_m = r.f32()?;
            if !(width_m > 0.0
                && speed_limit_mps >= 0.0
                && s_start_m >= 0.0
                && s_end_m >= s_start_m)
            {
                return Err(bad("a lane has a bad width, speed limit or span"));
            }
            let point_count = r.u32()? as usize;
            if point_count < 2 || point_count > r.left() / 12 {
                return Err(bad("a lane's point count is wrong"));
            }
            let mut points = Vec::with_capacity(point_count);
            for _ in 0..point_count {
                points.push([r.f32()?, r.f32()?, r.f32()?]);
            }
            lanes.push(LaneRecord {
                spline_id,
                lane,
                kind,
                direction,
                width_m,
                speed_limit_mps,
                s_start_m,
                s_end_m,
                points,
            });
        }
        let mut junctions = Vec::with_capacity(junction_count);
        for _ in 0..junction_count {
            let id = r.u32()?;
            let pos = [r.f32()?, r.f32()?, r.f32()?];
            let radius_m = r.f32()?;
            if radius_m <= 0.0 {
                return Err(bad("a junction's radius is not positive"));
            }
            let arm_count = r.u32()? as usize;
            if arm_count < 2 || arm_count > r.left() / ARM_LEN {
                return Err(bad("a junction's arm count is wrong"));
            }
            let mut arms = Vec::with_capacity(arm_count);
            for _ in 0..arm_count {
                let spline_id = r.u32()?;
                let s_m = r.f32()?;
                let [leaves, a, b, c] = r.array::<4>()?;
                if leaves > 1 || a != 0 || b != 0 || c != 0 || s_m < 0.0 {
                    return Err(bad("a junction arm is malformed"));
                }
                arms.push(JunctionArmRecord {
                    spline_id,
                    s_m,
                    leaves: leaves == 1,
                });
            }
            junctions.push(JunctionRecord {
                id,
                pos,
                radius_m,
                arms,
            });
        }
        if r.left() != 0 {
            return Err(bad("bytes after the last record"));
        }
        Ok(RoadCellData {
            cell,
            lanes,
            junctions,
        })
    }
}

fn lane_kind_code(kind: LaneKind) -> u8 {
    match kind {
        LaneKind::Car => 0,
        LaneKind::Bus => 1,
        LaneKind::Bike => 2,
        LaneKind::Tram => 3,
        LaneKind::Rail => 4,
        LaneKind::Sidewalk => 5,
        LaneKind::Parking => 6,
    }
}

fn lane_kind_from(code: u8) -> Option<LaneKind> {
    Some(match code {
        0 => LaneKind::Car,
        1 => LaneKind::Bus,
        2 => LaneKind::Bike,
        3 => LaneKind::Tram,
        4 => LaneKind::Rail,
        5 => LaneKind::Sidewalk,
        6 => LaneKind::Parking,
        _ => return None,
    })
}

fn direction_code(direction: LaneDirection) -> u8 {
    match direction {
        LaneDirection::Forward => 0,
        LaneDirection::Backward => 1,
        LaneDirection::Both => 2,
    }
}

fn direction_from(code: u8) -> Option<LaneDirection> {
    Some(match code {
        0 => LaneDirection::Forward,
        1 => LaneDirection::Backward,
        2 => LaneDirection::Both,
        _ => return None,
    })
}

/// A cursor over payload bytes. Every read is checked; floats must be finite.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], TerrainError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(TerrainError::PayloadDecode("payload ends early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], TerrainError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, TerrainError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, TerrainError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, TerrainError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, TerrainError> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(TerrainError::PayloadDecode("a number is not finite"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, WorldPos};

    fn point(x: f64, z: f64) -> SplinePoint {
        SplinePoint {
            pos: WorldPos(DVec3::new(x, 5.0, z)),
            width_m: 7.0,
            bank_rad: 0.0,
        }
    }

    fn road() -> SplineRoad {
        SplineRoad {
            id: 7,
            kind: SplineKind::Road,
            points: vec![point(0.0, 0.0), point(50.0, 10.0), point(90.0, 60.0)],
            profile: RoadProfile::flat(0.02),
            lanes: vec![LaneDesc {
                offset_m: 1.75,
                width_m: 3.5,
                direction: LaneDirection::Forward,
                speed_limit_mps: 13.9,
                kind: LaneKind::Car,
            }],
            surface_layer: TerrainLayerId(1),
            shoulder_layer: Some(TerrainLayerId(2)),
            flatten_falloff_m: 4.0,
            priority: 0,
        }
    }

    #[test]
    fn validate_accepts_a_plain_road_and_names_what_is_wrong_with_others() {
        assert_eq!(road().validate(), Ok(()));
        type Change = Box<dyn Fn(&mut SplineRoad)>;
        let cases: Vec<Change> = vec![
            Box::new(|r| r.points.truncate(1)),
            Box::new(|r| r.points = vec![point(0.0, 0.0); MAX_SPLINE_POINTS + 1]),
            Box::new(|r| r.points[1].pos.0.y = f64::NAN),
            Box::new(|r| r.points[1].pos.0.x = f64::INFINITY),
            Box::new(|r| r.points[0].width_m = 0.0),
            Box::new(|r| r.points[0].width_m = 300.0),
            Box::new(|r| r.points[0].width_m = f32::NAN),
            Box::new(|r| r.points[2].bank_rad = 0.7),
            Box::new(|r| r.points[2].bank_rad = f32::NAN),
            Box::new(|r| r.points[1].pos = WorldPos(DVec3::new(0.0, 9.0, 0.0))),
            Box::new(|r| r.flatten_falloff_m = -1.0),
            Box::new(|r| r.flatten_falloff_m = f32::NAN),
            Box::new(|r| r.surface_layer = TerrainLayerId::NONE),
            Box::new(|r| r.shoulder_layer = Some(TerrainLayerId::NONE)),
            Box::new(|r| r.lanes[0].width_m = 0.0),
            Box::new(|r| r.lanes[0].offset_m = f32::NAN),
            Box::new(|r| r.lanes[0].speed_limit_mps = -1.0),
            Box::new(|r| r.profile.points.truncate(1)),
            Box::new(|r| r.profile.v_length_m = 0.0),
            Box::new(|r| r.profile.points[0].edge = -1.5),
            Box::new(|r| r.profile.points[1].height_m = f32::INFINITY),
        ];
        for (index, change) in cases.iter().enumerate() {
            let mut r = road();
            change(&mut r);
            assert!(
                matches!(r.validate(), Err(TerrainError::BadSpline { id: 7, .. })),
                "case {index}"
            );
        }
    }

    fn data() -> RoadCellData {
        RoadCellData {
            cell: CellId::new(0, 40, 41, 0).unwrap(),
            lanes: vec![
                LaneRecord {
                    spline_id: 7,
                    lane: 0,
                    kind: LaneKind::Car,
                    direction: LaneDirection::Forward,
                    width_m: 3.5,
                    speed_limit_mps: 13.9,
                    s_start_m: 12.0,
                    s_end_m: 40.5,
                    points: vec![[0.0, 5.0, 1.0], [10.0, 5.5, 2.0], [28.0, 6.0, 9.0]],
                },
                LaneRecord {
                    spline_id: 9,
                    lane: 3,
                    kind: LaneKind::Sidewalk,
                    direction: LaneDirection::Both,
                    width_m: 2.0,
                    speed_limit_mps: 0.0,
                    s_start_m: 0.0,
                    s_end_m: 3.0,
                    points: vec![[-1.0, 0.0, -1.0], [-4.0, 0.0, -1.0]],
                },
            ],
            junctions: vec![JunctionRecord {
                id: 2,
                pos: [3.0, 5.0, -8.0],
                radius_m: 6.5,
                arms: vec![
                    JunctionArmRecord {
                        spline_id: 7,
                        s_m: 40.5,
                        leaves: false,
                    },
                    JunctionArmRecord {
                        spline_id: 9,
                        s_m: 6.5,
                        leaves: true,
                    },
                ],
            }],
        }
    }

    #[test]
    fn road_data_round_trips_through_its_payload() {
        let data = data();
        let bytes = data.encode();
        assert_eq!(&bytes[..4], b"MTRD");
        assert_eq!(bytes.len(), 24 + (28 + 36) + (28 + 24) + (24 + 2 * 12));
        assert_eq!(RoadCellData::decode(&bytes), Ok(data));
        let empty = RoadCellData {
            cell: CellId::new(0, 0, 0, 0).unwrap(),
            lanes: vec![],
            junctions: vec![],
        };
        assert_eq!(RoadCellData::decode(&empty.encode()), Ok(empty));
    }

    #[test]
    fn every_lane_kind_and_direction_has_a_code() {
        for kind in [
            LaneKind::Car,
            LaneKind::Bus,
            LaneKind::Bike,
            LaneKind::Tram,
            LaneKind::Rail,
            LaneKind::Sidewalk,
            LaneKind::Parking,
        ] {
            assert_eq!(lane_kind_from(lane_kind_code(kind)), Some(kind));
        }
        assert_eq!(lane_kind_from(7), None);
        for direction in [
            LaneDirection::Forward,
            LaneDirection::Backward,
            LaneDirection::Both,
        ] {
            assert_eq!(direction_from(direction_code(direction)), Some(direction));
        }
        assert_eq!(direction_from(3), None);
    }

    #[test]
    fn decode_refuses_damaged_road_data() {
        let good = data().encode();
        let damaged = |at: usize, value: u8| {
            let mut b = good.clone();
            b[at] = value;
            RoadCellData::decode(&b)
        };
        for (at, value) in [
            (0, b'X'),  // magic
            (4, 9),     // version
            (6, 1),     // reserved
            (15, 0x10), // cell level
            (16, 200),  // lane count past the payload
            (20, 200),  // junction count past the payload
            (29, 7),    // lane kind
            (30, 3),    // lane direction
            (31, 1),    // lane padding
            (35, 0xFF), // width becomes NaN
            (48, 1),    // point count 1
            (48, 0xFF), // point count past the payload
        ] {
            assert!(
                matches!(damaged(at, value), Err(TerrainError::PayloadDecode(_))),
                "byte {at}"
            );
        }
        for cut in [0, 3, 23, 24, 60, good.len() - 1] {
            assert!(RoadCellData::decode(&good[..cut]).is_err(), "cut {cut}");
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(RoadCellData::decode(&longer).is_err());
        // The last arm's `leaves` byte and padding.
        let last = good.len() - 4;
        assert!(damaged(last, 2).is_err());
        assert!(damaged(last + 1, 1).is_err());
    }

    /// Where each `f32` of `data`'s payload is, in the order `encode` writes them.
    fn float_offsets(data: &RoadCellData) -> Vec<usize> {
        let mut offsets = Vec::new();
        let mut at = HEADER_LEN;
        for lane in &data.lanes {
            // spline id and four bytes, then width, speed limit, s start and s end.
            offsets.extend((0..4).map(|i| at + 8 + 4 * i));
            at += LANE_FIXED_LEN;
            offsets.extend((0..lane.points.len() * 3).map(|i| at + 4 * i));
            at += lane.points.len() * 12;
        }
        for junction in &data.junctions {
            // id, then the position and the radius.
            offsets.extend((0..4).map(|i| at + 4 + 4 * i));
            at += JUNCTION_FIXED_LEN;
            for _ in &junction.arms {
                offsets.push(at + 4);
                at += ARM_LEN;
            }
        }
        assert_eq!(at, data.encode().len());
        offsets
    }

    #[test]
    fn decode_refuses_every_non_finite_float() {
        let data = data();
        let good = data.encode();
        let offsets = float_offsets(&data);
        // Four per lane, three per point (three and two), four per junction, one per arm.
        assert_eq!(offsets.len(), 2 * 4 + (3 + 2) * 3 + 4 + 2);
        for at in offsets {
            // The offsets are the floats': each reads back as the value it was written.
            let original = f32::from_le_bytes(good[at..at + 4].try_into().unwrap());
            assert!(original.is_finite(), "byte {at}");
            for value in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut bytes = good.clone();
                bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
                assert!(
                    matches!(
                        RoadCellData::decode(&bytes),
                        Err(TerrainError::PayloadDecode(_))
                    ),
                    "{value} at byte {at}"
                );
            }
            // A finite change at the same place is not refused for being a number.
            let mut bytes = good.clone();
            bytes[at..at + 4].copy_from_slice(&(original + 1.0).to_le_bytes());
            assert!(RoadCellData::decode(&bytes).is_ok(), "byte {at}");
        }
    }

    #[test]
    fn the_origin_is_the_cell_centre_on_the_ground() {
        let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
        let origin = RoadCellData::origin(CellId::new(0, 8, 9, 0).unwrap(), &grid);
        assert_eq!(origin.0.x, 64.0);
        assert_eq!(origin.0.y, 0.0);
        assert_eq!(origin.0.z, 192.0);
    }
}
