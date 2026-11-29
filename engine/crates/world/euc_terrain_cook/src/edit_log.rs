//! The edit log (TERR-12): a document's history of [`TerrainEdit`]s as bytes, for saving a
//! session's edits, replaying them on another machine and sending them to a collaborator.
//! Applying a decoded log to the same document gives the same sources, bit for bit.
//!
//! Little-endian throughout:
//!
//! | Field | Type |
//! |---|---|
//! | magic `MTED` | `[u8; 4]` |
//! | version (1, or 2 when an edit erodes) | `u16` |
//! | edit count | `u32` |
//! | edits | a tag `u8`, then its body |
//!
//! | Tag | Edit | Body |
//! |---|---|---|
//! | 0 | stroke | op `u8` (0 raise, 1 lower, 2 smooth, 3 flatten + height `f32`, 4 paint + layer `u16`, 5 hole + cut `u8`, 6 erode + erosion), radius, falloff, strength `f32`, sample count `u32`, samples (`x`, `z` `f64`, pressure `f32`) |
//! | 1 | place spline | id `u32`, kind `u8`, point count `u32`, points (`x y z` `f64`, width, bank `f32`), profile point count `u32`, profile points (edge, offset, height, u `f32`), `v_length` `f32`, lane count `u32`, lanes (offset, width `f32`, direction `u8`, speed `f32`, kind `u8`), surface layer `u16`, shoulder flag `u8` + layer `u16`, falloff `f32`, priority `i16` |
//! | 2 | remove spline | id `u32` |
//! | 3 | place foliage | count `u32`, placements (type `u16`, `x y z` `f64`, rotation `x y z w` `f32`, scale `f32`) |
//! | 4 | erase foliage | min `x z`, max `x z` `f64` |
//! | 5 | erode a region (version 2) | min `x z`, max `x z` `f64`, erosion, strength `f32` |
//!
//! An erosion (version 2) is a kind `u8` (0 thermal, 1 hydraulic), iterations `u16`, then the
//! talus slope or the rain `f32`. A log with no erosion is written as version 1, byte for byte
//! what TERR-12 wrote, so its stroke hash and the cache keys that hold one do not move; the
//! reader reads both versions and refuses erosion in a version-1 log.
//!
//! The reader refuses unknown tags, a count the bytes left cannot hold (each edit takes at
//! least 5 bytes), a float that is not finite and trailing bytes. It reserves no more memory
//! for a count than the bytes left hold (TERR-30). Whether an edit applies is the document's check.

use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    FoliagePlacement, LaneDesc, LaneDirection, LaneKind, ProfilePoint, RoadProfile, SplineKind,
    SplinePoint, SplineRoad, TerrainLayerId,
};

use crate::{
    BrushOp, BrushStroke, ErodeRegion, Erosion, ScatterExclusion, StrokeSample, TerrainCookError,
    TerrainEdit,
};

pub const EDIT_LOG_MAGIC: [u8; 4] = *b"MTED";
/// The newest version: 2, with erosion (TERR-25).
pub const EDIT_LOG_VERSION: u16 = 2;

/// Whether the edit needs version 2.
fn erodes(edit: &TerrainEdit) -> bool {
    matches!(
        edit,
        TerrainEdit::Erode(_)
            | TerrainEdit::Stroke(BrushStroke {
                op: BrushOp::Erode(_),
                ..
            })
    )
}

/// Writes edits as an edit log.
pub fn encode_edits<'a>(edits: impl IntoIterator<Item = &'a TerrainEdit>) -> Vec<u8> {
    let edits: Vec<&TerrainEdit> = edits.into_iter().collect();
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(&EDIT_LOG_MAGIC);
    w.u16(if edits.iter().any(|e| erodes(e)) {
        EDIT_LOG_VERSION
    } else {
        1
    });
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
                    BrushOp::Erode(erosion) => {
                        w.u8(6);
                        w.erosion(erosion);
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
                    w.u8(LANE_KINDS.iter().position(|k| *k == lane.kind).unwrap_or(0) as u8);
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
            TerrainEdit::Erode(region) => {
                w.u8(5);
                w.f64(region.min[0]);
                w.f64(region.min[1]);
                w.f64(region.max[0]);
                w.f64(region.max[1]);
                w.erosion(region.erosion);
                w.f32(region.strength);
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

/// The fewest bytes an edit takes: a remove-spline tag and its id, or a place-foliage tag and
/// an empty count (TERR-30).
const MIN_EDIT_BYTES: usize = 5;

/// Reads an edit log written by [`encode_edits`].
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<TerrainEdit>, TerrainCookError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != EDIT_LOG_MAGIC {
        return Err(bad("wrong magic"));
    }
    let version = r.u16()?;
    if !(1..=EDIT_LOG_VERSION).contains(&version) {
        return Err(bad("unknown version"));
    }
    let v2 = |r: &mut Reader<'_>| -> Result<Erosion, TerrainCookError> {
        if version < 2 {
            return Err(bad("erosion in a version-1 log"));
        }
        r.erosion()
    };
    let count = r.count(MIN_EDIT_BYTES)?;
    let mut edits = r.vec(count);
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
                    5 => BrushOp::Hole { cut: r.flag()? },
                    6 => BrushOp::Erode(v2(&mut r)?),
                    _ => return Err(bad("unknown brush op")),
                };
                let radius_m = r.f32()?;
                let falloff = r.f32()?;
                let strength = r.f32()?;
                let n = r.count(20)?;
                let mut samples = r.vec(n);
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
                let mut points = r.vec(n);
                for _ in 0..n {
                    points.push(SplinePoint {
                        pos: WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?)),
                        width_m: r.f32()?,
                        bank_rad: r.f32()?,
                    });
                }
                let n = r.count(16)?;
                let mut profile = r.vec(n);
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
                let mut lanes = r.vec(n);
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
                let mut placements = r.vec(n);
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
            5 => {
                if version < 2 {
                    return Err(bad("erosion in a version-1 log"));
                }
                let min = [r.f64()?, r.f64()?];
                let max = [r.f64()?, r.f64()?];
                let erosion = r.erosion()?;
                TerrainEdit::Erode(ErodeRegion {
                    min,
                    max,
                    erosion,
                    strength: r.f32()?,
                })
            }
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
    fn erosion(&mut self, erosion: Erosion) {
        match erosion {
            Erosion::Thermal {
                iterations,
                talus_slope,
            } => {
                self.u8(0);
                self.u16(iterations);
                self.f32(talus_slope);
            }
            Erosion::Hydraulic {
                iterations,
                rain_m_per_s,
            } => {
                self.u8(1);
                self.u16(iterations);
                self.f32(rain_m_per_s);
            }
        }
    }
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
    fn erosion(&mut self) -> Result<Erosion, TerrainCookError> {
        let kind = self.u8()?;
        let iterations = self.u16()?;
        let value = self.f32()?;
        match kind {
            0 => Ok(Erosion::Thermal {
                iterations,
                talus_slope: value,
            }),
            1 => Ok(Erosion::Hydraulic {
                iterations,
                rain_m_per_s: value,
            }),
            _ => Err(bad("unknown erosion kind")),
        }
    }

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
    /// An empty vector for a checked count of `T`s, reserving no more than the bytes left
    /// would hold as `T`s, so a count of small encoded items never reserves more memory than
    /// the input has bytes (TERR-30). A vector that needs more grows as its items decode.
    fn vec<T>(&self, count: usize) -> Vec<T> {
        Vec::with_capacity(count.min((self.bytes.len() - self.at) / size_of::<T>().max(1)))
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
