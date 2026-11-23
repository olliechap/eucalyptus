//! The edit log (TERR-12): a document's history of [`TerrainEdit`]s as bytes, for saving a
//! session's edits, replaying them on another machine and sending them to a collaborator.
//! Applying a decoded log to the same document gives the same sources, bit for bit.
//!
//! Little-endian throughout:
//!
//! | Field | Type |
//! |---|---|
//! | magic `MTED` | `[u8; 4]` |
//! | version (1) | `u16` |
//! | edit count | `u32` |
//! | edits | a tag `u8`, then its body |
//!
//! | Tag | Edit | Body |
//! |---|---|---|
//! | 0 | stroke | op `u8` (0 raise, 1 lower, 2 smooth, 3 flatten + height `f32`, 4 paint + layer `u16`, 5 hole + cut `u8`), radius, falloff, strength `f32`, sample count `u32`, samples (`x`, `z` `f64`, pressure `f32`) |
//! | 1 | place spline | id `u32`, kind `u8`, point count `u32`, points (`x y z` `f64`, width, bank `f32`), profile point count `u32`, profile points (edge, offset, height, u `f32`), `v_length` `f32`, lane count `u32`, lanes (offset, width `f32`, direction `u8`, speed `f32`, kind `u8`), surface layer `u16`, shoulder flag `u8` + layer `u16`, falloff `f32`, priority `i16` |
//! | 2 | remove spline | id `u32` |
//! | 3 | place foliage | count `u32`, placements (type `u16`, `x y z` `f64`, rotation `x y z w` `f32`, scale `f32`) |
//! | 4 | erase foliage | min `x z`, max `x z` `f64` |
//!
//! The reader refuses unknown tags, a count the bytes left cannot hold, a float that is not
//! finite and trailing bytes. Whether an edit applies is the document's check.

use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    FoliagePlacement, LaneDesc, LaneDirection, LaneKind, ProfilePoint, RoadProfile, SplineKind,
    SplinePoint, SplineRoad, TerrainLayerId,
};

use crate::{BrushOp, BrushStroke, ScatterExclusion, StrokeSample, TerrainCookError, TerrainEdit};

pub const EDIT_LOG_MAGIC: [u8; 4] = *b"MTED";
pub const EDIT_LOG_VERSION: u16 = 1;

/// Writes edits as an edit log.
pub fn encode_edits<'a>(edits: impl IntoIterator<Item = &'a TerrainEdit>) -> Vec<u8> {
    let edits: Vec<&TerrainEdit> = edits.into_iter().collect();
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(&EDIT_LOG_MAGIC);
    w.u16(EDIT_LOG_VERSION);
    w.u32(edits.len() as u32);
    for edit in edits {
        match edit {
            TerrainEdit::Stroke(stroke) => {
                w.u8(0);
                match stroke.op {
                    BrushOp::Raise => w.u8(0),
                    BrushOp::Lower => w.u8(1),
                    BrushOp::Smooth => w.u8(2),
                    BrushOp::Flatten { height_m } => {
                        w.u8(3);
                        w.f32(height_m);
                    }
                    BrushOp::Paint { layer } => {
                        w.u8(4);
                        w.u16(layer.0);
                    }
                    BrushOp::Hole { cut } => {
                        w.u8(5);
                        w.u8(u8::from(cut));
                    }
                }
                w.f32(stroke.radius_m);
                w.f32(stroke.falloff);
                w.f32(stroke.strength);
                w.u32(stroke.samples.len() as u32);
                for s in &stroke.samples {
                    w.f64(s.x);
                    w.f64(s.z);
                    w.f32(s.pressure);
                }
            }
            TerrainEdit::PlaceSpline(spline) => {
                w.u8(1);
                w.u32(spline.id);
                w.u8(match spline.kind {
                    SplineKind::Road => 0,
                    SplineKind::River => 1,
                    SplineKind::Path => 2,
                    SplineKind::Rail => 3,
                });
                w.u32(spline.points.len() as u32);
                for p in &spline.points {
                    w.f64(p.pos.0.x);
                    w.f64(p.pos.0.y);
                    w.f64(p.pos.0.z);
                    w.f32(p.width_m);
                    w.f32(p.bank_rad);
                }
                w.u32(spline.profile.points.len() as u32);
                for p in &spline.profile.points {
                    w.f32(p.edge);
                    w.f32(p.offset_m);
                    w.f32(p.height_m);
                    w.f32(p.u);
                }
                w.f32(spline.profile.v_length_m);
                w.u32(spline.lanes.len() as u32);
                for lane in &spline.lanes {
                    w.f32(lane.offset_m);
                    w.f32(lane.width_m);
                    w.u8(match lane.direction {
                        LaneDirection::Forward => 0,
                        LaneDirection::Backward => 1,
                        LaneDirection::Both => 2,
                    });
                    w.f32(lane.speed_limit_mps);
                    w.u8(LANE_KINDS
                        .iter()
                        .position(|k| *k == lane.kind)
                        .unwrap_or(0) as u8);
                }
                w.u16(spline.surface_layer.0);
                match spline.shoulder_layer {
                    Some(layer) => {
                        w.u8(1);
                        w.u16(layer.0);
                    }
                    None => {
                        w.u8(0);
                        w.u16(0);
                    }
                }
                w.f32(spline.flatten_falloff_m);
                w.0.extend_from_slice(&spline.priority.to_le_bytes());
            }
            TerrainEdit::RemoveSpline { id } => {
                w.u8(2);
                w.u32(*id);
            }
            TerrainEdit::PlaceFoliage(placements) => {
                w.u8(3);
                w.u32(placements.len() as u32);
                for p in placements {
                    w.u16(p.type_index);
                    w.f64(p.position.0.x);
                    w.f64(p.position.0.y);
                    w.f64(p.position.0.z);
                    w.f32(p.rotation.x);
                    w.f32(p.rotation.y);
                    w.f32(p.rotation.z);
                    w.f32(p.rotation.w);
                    w.f32(p.scale);
                }
            }
            TerrainEdit::EraseFoliage(zone) => {
                w.u8(4);
                w.f64(zone.min[0]);
                w.f64(zone.min[1]);
                w.f64(zone.max[0]);
                w.f64(zone.max[1]);
            }
        }
    }
    w.0
}

const LANE_KINDS: [LaneKind; 7] = [
    LaneKind::Car,
    LaneKind::Bus,
    LaneKind::Bike,
    LaneKind::Tram,
    LaneKind::Rail,
    LaneKind::Sidewalk,
    LaneKind::Parking,
];

/// Reads an edit log written by [`encode_edits`].
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<TerrainEdit>, TerrainCookError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != EDIT_LOG_MAGIC {
        return Err(bad("wrong magic"));
    }
    if r.u16()? != EDIT_LOG_VERSION {
        return Err(bad("unknown version"));
    }
    let count = r.count(1)?;
    let mut edits = Vec::with_capacity(count);
    for _ in 0..count {
        let edit = match r.u8()? {
            0 => {
                let op = match r.u8()? {
                    0 => BrushOp::Raise,
                    1 => BrushOp::Lower,
                    2 => BrushOp::Smooth,
                    3 => BrushOp::Flatten { height_m: r.f32()? },
                    4 => BrushOp::Paint {
                        layer: TerrainLayerId(r.u16()?),
                    },
                    5 => BrushOp::Hole {
                        cut: r.flag()?,
                    },
                    _ => return Err(bad("unknown brush op")),
                };
                let radius_m = r.f32()?;
                let falloff = r.f32()?;
                let strength = r.f32()?;
                let n = r.count(20)?;
                let mut samples = Vec::with_capacity(n);
                for _ in 0..n {
                    samples.push(StrokeSample {
                        x: r.f64()?,
                        z: r.f64()?,
                        pressure: r.f32()?,
                    });
                }
                TerrainEdit::Stroke(BrushStroke {
                    op,
                    samples,
                    radius_m,
                    falloff,
                    strength,
                })
            }
            1 => {
                let id = r.u32()?;
                let kind = match r.u8()? {
                    0 => SplineKind::Road,
                    1 => SplineKind::River,
                    2 => SplineKind::Path,
                    3 => SplineKind::Rail,
                    _ => return Err(bad("unknown spline kind")),
                };
                let n = r.count(32)?;
                let mut points = Vec::with_capacity(n);
                for _ in 0..n {
                    points.push(SplinePoint {
                        pos: WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?)),
                        width_m: r.f32()?,
                        bank_rad: r.f32()?,
                    });
                }
                let n = r.count(16)?;
                let mut profile = Vec::with_capacity(n);
                for _ in 0..n {
                    profile.push(ProfilePoint {
                        edge: r.f32()?,
                        offset_m: r.f32()?,
                        height_m: r.f32()?,
                        u: r.f32()?,
                    });
                }
                let v_length_m = r.f32()?;
                let n = r.count(14)?;
                let mut lanes = Vec::with_capacity(n);
                for _ in 0..n {
                    let offset_m = r.f32()?;
                    let width_m = r.f32()?;
                    let direction = match r.u8()? {
                        0 => LaneDirection::Forward,
                        1 => LaneDirection::Backward,
                        2 => LaneDirection::Both,
                        _ => return Err(bad("unknown lane direction")),
                    };
                    let speed_limit_mps = r.f32()?;
                    let kind = *LANE_KINDS
                        .get(usize::from(r.u8()?))
                        .ok_or(bad("unknown lane kind"))?;
                    lanes.push(LaneDesc {
                        offset_m,
                        width_m,
                        direction,
                        speed_limit_mps,
                        kind,
                    });
                }
                let surface_layer = TerrainLayerId(r.u16()?);
                let has_shoulder = r.flag()?;
                let shoulder = TerrainLayerId(r.u16()?);
                let flatten_falloff_m = r.f32()?;
                let priority = i16::from_le_bytes([r.u8()?, r.u8()?]);
                TerrainEdit::PlaceSpline(SplineRoad {
                    id,
                    kind,
                    points,
                    profile: RoadProfile {
                        points: profile,
                        v_length_m,
                    },
                    lanes,
                    surface_layer,
                    shoulder_layer: has_shoulder.then_some(shoulder),
                    flatten_falloff_m,
                    priority,
                })
            }
            2 => TerrainEdit::RemoveSpline { id: r.u32()? },
            3 => {
                let n = r.count(46)?;
                let mut placements = Vec::with_capacity(n);
                for _ in 0..n {
                    let type_index = r.u16()?;
                    let position = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
                    let rotation = Quat {
                        x: r.f32()?,
                        y: r.f32()?,
                        z: r.f32()?,
                        w: r.f32()?,
                    };
                    placements.push(FoliagePlacement {
                        type_index,
                        position,
                        rotation,
                        scale: r.f32()?,
                    });
                }
                TerrainEdit::PlaceFoliage(placements)
            }
            4 => TerrainEdit::EraseFoliage(ScatterExclusion {
                min: [r.f64()?, r.f64()?],
                max: [r.f64()?, r.f64()?],
            }),
            _ => return Err(bad("unknown edit tag")),
        };
        edits.push(edit);
    }
    if r.at != bytes.len() {
        return Err(bad("trailing bytes"));
    }
    Ok(edits)
}

fn bad(reason: &'static str) -> TerrainCookError {
    TerrainCookError::EditLogDecode(reason)
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], TerrainCookError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(bad("truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], TerrainCookError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, TerrainCookError> {
        Ok(self.take(1)?[0])
    }
    fn flag(&mut self) -> Result<bool, TerrainCookError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(bad("a flag is not 0 or 1")),
        }
    }
    fn u16(&mut self) -> Result<u16, TerrainCookError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, TerrainCookError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    /// A count of items of at least `min_size` bytes each, refused when the bytes left
    /// cannot hold them.
    fn count(&mut self, min_size: usize) -> Result<usize, TerrainCookError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_size) > self.bytes.len() - self.at {
            return Err(bad("a count is larger than the bytes left"));
        }
        Ok(n)
    }
    fn f32(&mut self) -> Result<f32, TerrainCookError> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(bad("a number is not finite"))
        }
    }
    fn f64(&mut self) -> Result<f64, TerrainCookError> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(bad("a number is not finite"))
        }
    }
}
