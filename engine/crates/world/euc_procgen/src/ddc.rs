//! The proc DDC: node results kept in the asset pipeline's derived-data cache (PROC-04).
//!
//! The evaluator's [`ProcCache`](crate::ProcCache) lives as long as one evaluator. A
//! [`ProcDdc`] puts every piece an offline run computes into a
//! [`DerivedDataCache`], local disk with an optional shared cache behind it, so a later process,
//! another machine or the cook farm reads it back instead of computing it again.
//!
//! An entry's key is the piece's memo key (the node's type and version, id, parameters and the
//! keys of everything upstream, the seed, the resolution, the mode, the tile, the rectangle and
//! the domains of the global nodes upstream) under the step name [`PROC_DDC_STEP`] and the
//! format version [`PROC_DDC_VERSION`]. The value is the piece's outputs in a small binary
//! format: fields with their bytes split into planes, then cut into 64 KiB blocks, each
//! zstd-compressed where that makes it smaller.
//!
//! A cache is never the reason a run fails: an entry that cannot be read is a miss, and one
//! that cannot be written is counted and skipped.

use std::sync::{Arc, Mutex, PoisonError};

use euc_compress::BlockDecoder;
use euc_ddc::{CacheKey, DerivedDataCache};

use crate::field::MAX_FIELD_SAMPLES;
use crate::{
    Field, GenSpline, GridRect, NodeOutputs, OutputElementId, PinData, Placement, PlacementSet,
    PointSet, ProcError, ScatterPoint, SplineClass, SplineSet, SplineVertex,
};

/// The step name proc DDC keys are made under.
pub const PROC_DDC_STEP: &str = "euc.procgen.piece";

/// The version of the entry format and of what goes into a key. Bump it when either changes:
/// every entry made before is then a miss. A node's own output change bumps the node's
/// `@version`, not this.
pub const PROC_DDC_VERSION: u32 = 2;

/// The raw bytes one compressed block holds at most. Matches `euc_compress`'s decode window.
const BLOCK: usize = 64 * 1024;
/// zstd level for proc entries: written once on a cook, read many times.
const LEVEL: u8 = 3;
const MAGIC: &[u8; 4] = b"EPGO";

/// What the proc DDC did since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcDdcStats {
    /// Pieces read from the cache.
    pub hits: u64,
    /// Pieces asked for and not there.
    pub misses: u64,
    /// Pieces written.
    pub puts: u64,
    /// Entries that were there but could not be decoded; each counts as a miss too.
    pub rejected: u64,
    /// Writes the cache refused (a full or read-only disk). The run carries on without them.
    pub put_errors: u64,
    /// Encoded bytes read and written.
    pub bytes_read: u64,
    pub bytes_written: u64,
}

/// Node results in a [`DerivedDataCache`]. Give it to [`Evaluator::with_ddc`]; offline runs
/// then read a piece from it before computing the piece, and write every piece they compute.
///
/// [`Evaluator::with_ddc`]: crate::Evaluator::with_ddc
pub struct ProcDdc {
    ddc: Arc<DerivedDataCache>,
    stats: Mutex<ProcDdcStats>,
}

impl ProcDdc {
    pub fn new(ddc: Arc<DerivedDataCache>) -> Self {
        Self {
            ddc,
            stats: Mutex::new(ProcDdcStats::default()),
        }
    }

    pub fn ddc(&self) -> &Arc<DerivedDataCache> {
        &self.ddc
    }

    pub fn stats(&self) -> ProcDdcStats {
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self, f: impl FnOnce(&mut ProcDdcStats)) {
        f(&mut self.stats.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// The cache key of the piece whose memo key is `piece`.
    pub fn key(piece: &[u8; 32]) -> CacheKey {
        CacheKey::builder(PROC_DDC_STEP, PROC_DDC_VERSION)
            .hash("piece", *piece)
            .finish()
    }

    /// Reads one entry's bytes as [`ProcDdc`] reads every entry it gets from the cache, which
    /// may be shared with other machines. Never panics; an `Err` is what the cache counts as
    /// rejected. Public for tools that inspect a cache and for the fuzz targets (VER-07).
    pub fn decode_entry(entry: &[u8]) -> Result<NodeOutputs, ProcError> {
        decode(entry)
    }

    /// The entry [`ProcDdc`] writes for a piece's outputs: what [`Self::decode_entry`] reads.
    pub fn encode_entry(outputs: &NodeOutputs) -> Result<Vec<u8>, ProcError> {
        encode(outputs)
    }

    /// The piece's outputs, if the cache has a whole entry for it.
    pub(crate) fn get(&self, piece: &[u8; 32]) -> Option<NodeOutputs> {
        let Some(bytes) = self.ddc.get(&Self::key(piece)) else {
            self.count(|s| s.misses += 1);
            return None;
        };
        match decode(&bytes) {
            Ok(outputs) => {
                self.count(|s| {
                    s.hits += 1;
                    s.bytes_read += bytes.len() as u64;
                });
                Some(outputs)
            }
            Err(_) => {
                self.count(|s| {
                    s.rejected += 1;
                    s.misses += 1;
                });
                None
            }
        }
    }

    /// Stores a computed piece. A value the format cannot hold, or a write the cache refuses,
    /// is counted and dropped.
    pub(crate) fn put(&self, piece: &[u8; 32], outputs: &NodeOutputs) {
        let Ok(bytes) = encode(outputs) else {
            self.count(|s| s.put_errors += 1);
            return;
        };
        match self.ddc.put(&Self::key(piece), &bytes) {
            Ok(()) => self.count(|s| {
                s.puts += 1;
                s.bytes_written += bytes.len() as u64;
            }),
            Err(_) => self.count(|s| s.put_errors += 1),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Entry format.

const TAG_SCALAR: u8 = 0;
const TAG_SEED: u8 = 1;
const TAG_HEIGHTFIELD: u8 = 2;
const TAG_MASK: u8 = 3;
const TAG_POINTS: u8 = 4;
const TAG_PLACEMENTS: u8 = 5;
const TAG_SPLINES: u8 = 6;
const TAG_CITY: u8 = 7;

fn put_rect(out: &mut Vec<u8>, rect: GridRect) {
    out.extend(rect.x.to_le_bytes());
    out.extend(rect.z.to_le_bytes());
    out.extend(rect.w.to_le_bytes());
    out.extend(rect.h.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
}

/// A field's samples as four planes: every sample's lowest byte, then the next, and so on.
/// Neighbouring samples share their high bytes, so the planes compress far better than the
/// samples do.
fn put_planes(out: &mut Vec<u8>, data: &[f32]) {
    let start = out.len();
    out.resize(start + data.len() * 4, 0);
    let planes = &mut out[start..];
    for (index, value) in data.iter().enumerate() {
        for (plane, byte) in value.to_bits().to_le_bytes().into_iter().enumerate() {
            planes[plane * data.len() + index] = byte;
        }
    }
}

/// The raw (uncompressed) form of a piece's outputs. Every kind of value has a form here: a
/// new kind of `PinData` does not compile until it has one.
fn encode_raw(outputs: &NodeOutputs) -> Result<Vec<u8>, ProcError> {
    let mut out = Vec::new();
    let pins: Vec<(&str, &PinData)> = outputs.iter().collect();
    out.extend((pins.len() as u32).to_le_bytes());
    for (name, data) in pins {
        put_str(&mut out, name);
        match data {
            PinData::Scalar(value) => {
                out.push(TAG_SCALAR);
                out.extend(value.to_bits().to_le_bytes());
            }
            PinData::Seed(value) => {
                out.push(TAG_SEED);
                out.extend(value.to_le_bytes());
            }
            PinData::Heightfield(field) | PinData::Mask(field) => {
                out.push(if matches!(data, PinData::Heightfield(_)) {
                    TAG_HEIGHTFIELD
                } else {
                    TAG_MASK
                });
                put_rect(&mut out, field.rect());
                put_planes(&mut out, field.data());
            }
            PinData::PointSet(set) => {
                out.push(TAG_POINTS);
                put_rect(&mut out, set.rect());
                out.extend(set.resolution_m().to_bits().to_le_bytes());
                out.extend((set.len() as u64).to_le_bytes());
                for point in set.items() {
                    out.extend(point.id.0.to_le_bytes());
                    out.extend(point.x.to_bits().to_le_bytes());
                    out.extend(point.z.to_bits().to_le_bytes());
                    out.extend(point.yaw.to_bits().to_le_bytes());
                    out.extend(point.scale.to_bits().to_le_bytes());
                    out.extend(point.variant.to_le_bytes());
                }
            }
            PinData::Placements(set) => {
                out.push(TAG_PLACEMENTS);
                put_rect(&mut out, set.rect());
                out.extend(set.resolution_m().to_bits().to_le_bytes());
                out.extend((set.len() as u64).to_le_bytes());
                for placement in set.items() {
                    out.extend(placement.id.0.to_le_bytes());
                    put_str(&mut out, &placement.template);
                    for value in placement.pos {
                        out.extend(value.to_bits().to_le_bytes());
                    }
                    out.extend(placement.yaw.to_bits().to_le_bytes());
                    out.extend(placement.scale.to_bits().to_le_bytes());
                    for value in placement.up {
                        out.extend(value.to_bits().to_le_bytes());
                    }
                }
            }
            PinData::SplineSet(set) => {
                out.push(TAG_SPLINES);
                put_rect(&mut out, set.rect());
                out.extend(set.resolution_m().to_bits().to_le_bytes());
                out.extend((set.len() as u64).to_le_bytes());
                for spline in set.splines() {
                    spline.write_bits(&mut out);
                }
            }
            PinData::CityLayout(city) => {
                out.push(TAG_CITY);
                let bits = city.to_bits();
                out.extend((bits.len() as u64).to_le_bytes());
                out.extend(bits);
            }
        }
    }
    Ok(out)
}

/// A piece's outputs as a cache entry: the raw form cut into blocks, each compressed where
/// that is smaller.
pub(crate) fn encode(outputs: &NodeOutputs) -> Result<Vec<u8>, ProcError> {
    let raw = encode_raw(outputs)?;
    let mut out = Vec::with_capacity(raw.len() / 2 + 32);
    out.extend(MAGIC);
    out.extend((raw.len() as u64).to_le_bytes());
    let mut packed = Vec::with_capacity(BLOCK);
    for block in raw.chunks(BLOCK) {
        packed.clear();
        let compressed = euc_compress::compress_zstd(block, LEVEL, None, &mut packed).is_ok()
            && packed.len() < block.len();
        out.push(u8::from(compressed));
        let stored: &[u8] = if compressed { &packed } else { block };
        out.extend((stored.len() as u32).to_le_bytes());
        out.extend(stored);
    }
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

fn bad(reason: &str) -> ProcError {
    ProcError::Field(format!("proc DDC entry: {reason}"))
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], ProcError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| bad("ends early"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ProcError> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }

    fn u8(&mut self) -> Result<u8, ProcError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, ProcError> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, ProcError> {
        self.array().map(u64::from_le_bytes)
    }

    fn i64(&mut self) -> Result<i64, ProcError> {
        self.array().map(i64::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32, ProcError> {
        self.u32().map(f32::from_bits)
    }

    fn f64(&mut self) -> Result<f64, ProcError> {
        self.u64().map(f64::from_bits)
    }

    fn str(&mut self) -> Result<String, ProcError> {
        let len = self.u32()? as usize;
        String::from_utf8(self.take(len)?.to_vec()).map_err(|_| bad("a name is not UTF-8"))
    }

    fn rect(&mut self) -> Result<GridRect, ProcError> {
        Ok(GridRect::new(
            self.i64()?,
            self.i64()?,
            self.u32()?,
            self.u32()?,
        ))
    }

    /// An element count, refused when the bytes left cannot hold that many of `each` bytes.
    fn count(&mut self, each: usize) -> Result<usize, ProcError> {
        let count = self.u64()?;
        let left = (self.bytes.len() - self.at) as u64;
        if count.saturating_mul(each as u64) > left {
            return Err(bad("a count runs past the end"));
        }
        Ok(count as usize)
    }

    fn field(&mut self) -> Result<Field, ProcError> {
        let rect = self.rect()?;
        if rect.sample_count() > MAX_FIELD_SAMPLES {
            return Err(bad("a field is too large"));
        }
        let samples = rect.sample_count() as usize;
        let planes = self.take(samples.checked_mul(4).ok_or_else(|| bad("overflow"))?)?;
        let data = (0..samples)
            .map(|index| {
                f32::from_bits(u32::from_le_bytes([
                    planes[index],
                    planes[samples + index],
                    planes[2 * samples + index],
                    planes[3 * samples + index],
                ]))
            })
            .collect();
        Field::from_data(rect, data)
    }
}

fn decode_raw(raw: &[u8]) -> Result<NodeOutputs, ProcError> {
    let mut r = Reader { bytes: raw, at: 0 };
    let pins = r.u32()?;
    let mut outputs = NodeOutputs::new();
    for _ in 0..pins {
        let name = r.str()?;
        let data = match r.u8()? {
            TAG_SCALAR => PinData::Scalar(r.f64()?),
            TAG_SEED => PinData::Seed(r.u64()?),
            TAG_HEIGHTFIELD => PinData::Heightfield(Arc::new(r.field()?)),
            TAG_MASK => PinData::Mask(Arc::new(r.field()?)),
            TAG_POINTS => {
                let (rect, resolution_m) = (r.rect()?, r.f32()?);
                // id, x, z, yaw, scale, variant: 36 bytes.
                let count = r.count(36)?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(ScatterPoint {
                        id: OutputElementId(r.u64()?),
                        x: r.f64()?,
                        z: r.f64()?,
                        yaw: r.f32()?,
                        scale: r.f32()?,
                        variant: r.u32()?,
                    });
                }
                PinData::PointSet(Arc::new(PointSet::new(rect, resolution_m, items)?))
            }
            TAG_PLACEMENTS => {
                let (rect, resolution_m) = (r.rect()?, r.f32()?);
                let count = r.count(56)?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(Placement {
                        id: OutputElementId(r.u64()?),
                        template: r.str()?,
                        pos: [r.f64()?, r.f64()?, r.f64()?],
                        yaw: r.f32()?,
                        scale: r.f32()?,
                        up: [r.f32()?, r.f32()?, r.f32()?],
                    });
                }
                PinData::Placements(Arc::new(PlacementSet::new(rect, resolution_m, items)?))
            }
            TAG_SPLINES => {
                let (rect, resolution_m) = (r.rect()?, r.f32()?);
                let count = r.count(26)?;
                let mut splines = Vec::with_capacity(count);
                for _ in 0..count {
                    let id = OutputElementId(r.u64()?);
                    let class = SplineClass::from_code(r.u8()?)
                        .ok_or_else(|| bad("unknown spline kind"))?;
                    let tag = r.str()?;
                    let lanes_each_way = r.u8()?;
                    let speed_limit_mps = r.f32()?;
                    let points = r.count(32)?;
                    let mut vertices = Vec::with_capacity(points);
                    for _ in 0..points {
                        vertices.push(SplineVertex {
                            pos: [r.f64()?, r.f64()?, r.f64()?],
                            width_m: r.f32()?,
                            bank_rad: r.f32()?,
                        });
                    }
                    splines.push(GenSpline {
                        id,
                        class,
                        tag,
                        lanes_each_way,
                        speed_limit_mps,
                        points: vertices,
                    });
                }
                PinData::SplineSet(Arc::new(SplineSet::new(rect, resolution_m, splines)?))
            }
            TAG_CITY => {
                let len = r.u64()?;
                let len = usize::try_from(len).map_err(|_| bad("a city layout too long"))?;
                PinData::CityLayout(Arc::new(crate::city::CityLayout::from_bits(r.take(len)?)?))
            }
            _ => return Err(bad("unknown value kind")),
        };
        outputs.set(&name, data);
    }
    if r.at != raw.len() {
        return Err(bad("bytes after the last value"));
    }
    Ok(outputs)
}

/// A cache entry back into a piece's outputs.
pub(crate) fn decode(entry: &[u8]) -> Result<NodeOutputs, ProcError> {
    let mut r = Reader {
        bytes: entry,
        at: 0,
    };
    if r.take(4)? != MAGIC {
        return Err(bad("not a proc DDC entry"));
    }
    let total = r.u64()?;
    // Raw bytes are at most a few fields of MAX_FIELD_SAMPLES; refuse a length no entry holds
    // before allocating it.
    if total > 64 * MAX_FIELD_SAMPLES {
        return Err(bad("too large"));
    }
    let total = total as usize;
    // Every block takes at least its 5-byte head, so a length whose blocks the bytes left
    // cannot head is refused before anything is reserved, and the raw bytes grow a block at a
    // time as blocks decode rather than all at once from the stated length (TERR-30).
    if total.div_ceil(BLOCK).saturating_mul(5) > entry.len() - r.at {
        return Err(bad("more blocks than the entry holds"));
    }
    let mut raw = Vec::with_capacity(total.min(BLOCK));
    let mut decoder = BlockDecoder::new().map_err(|err| bad(&err.to_string()))?;
    let mut filled = 0;
    while filled < total {
        let size = BLOCK.min(total - filled);
        let compressed = r.u8()?;
        let len = r.u32()? as usize;
        let stored = r.take(len)?;
        raw.resize(filled + size, 0);
        let dst = &mut raw[filled..filled + size];
        match compressed {
            0 if stored.len() == size => dst.copy_from_slice(stored),
            1 => decoder
                .decompress_zstd(stored, dst, None)
                .map_err(|err| bad(&err.to_string()))?,
            _ => return Err(bad("a block is malformed")),
        }
        filled += size;
    }
    if r.at != entry.len() {
        return Err(bad("bytes after the last block"));
    }
    decode_raw(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_outputs() -> NodeOutputs {
        let rect = GridRect::new(-3, 7, 300, 260);
        let smooth = Field::from_fn(rect, |x, z| (x as f32 * 0.01).sin() * 40.0 + z as f32 * 0.1);
        let mask = Field::from_fn(rect, |x, _| if x > 20 { 1.0 } else { 0.0 });
        let points = PointSet::new(
            GridRect::new(0, 0, 8, 8),
            2.0,
            vec![
                ScatterPoint {
                    id: OutputElementId(7),
                    x: 3.5,
                    z: 1.25,
                    yaw: 0.5,
                    scale: 1.5,
                    variant: 2,
                },
                ScatterPoint {
                    id: OutputElementId(3),
                    x: 9.0,
                    z: 0.5,
                    yaw: -0.0,
                    scale: f32::MIN_POSITIVE,
                    variant: 0,
                },
            ],
        )
        .expect("points");
        let placements = PlacementSet::new(
            GridRect::new(0, 0, 8, 8),
            2.0,
            vec![Placement {
                id: OutputElementId(11),
                template: "rock/ä".into(),
                pos: [1.0, -2.5, 15.75],
                yaw: 1.0,
                scale: 0.75,
                up: [0.6, 0.8, 0.0],
            }],
        )
        .expect("placements");
        let splines = SplineSet::new(
            GridRect::new(0, 0, 8, 8),
            2.0,
            vec![GenSpline {
                id: OutputElementId(5),
                class: SplineClass::Rail,
                tag: "line".into(),
                lanes_each_way: 0,
                speed_limit_mps: 0.0,
                points: vec![
                    SplineVertex {
                        pos: [0.5, 1.0, -3.0],
                        width_m: 3.0,
                        bank_rad: -0.25,
                    },
                    SplineVertex {
                        pos: [40.0, 2.0, 7.0],
                        width_m: 3.5,
                        bank_rad: 0.0,
                    },
                ],
            }],
        )
        .expect("splines");
        NodeOutputs::new()
            .with("height", PinData::Heightfield(Arc::new(smooth)))
            .with("mask", PinData::Mask(Arc::new(mask)))
            .with("value", PinData::Scalar(-0.0))
            .with("seed", PinData::Seed(u64::MAX))
            .with("points", PinData::PointSet(Arc::new(points)))
            .with("placements", PinData::Placements(Arc::new(placements)))
            .with("splines", PinData::SplineSet(Arc::new(splines)))
            .with("city", PinData::CityLayout(Arc::new(sample_city())))
    }

    /// A small layout with one of each part, so every field is written.
    fn sample_city() -> crate::city::CityLayout {
        use crate::city::*;
        use crate::geom2d::{node_segments, PlanarGraph, Polygon, Seg, P2};
        let sq = [
            P2::new(0, 0),
            P2::new(100_000, 0),
            P2::new(100_000, 80_000),
            P2::new(0, 80_000),
        ];
        let segs: Vec<Seg> = (0..4)
            .map(|i| Seg {
                a: sq[i],
                b: sq[(i + 1) % 4],
                label: 0,
            })
            .collect();
        let (noded, _) = node_segments(&segs, |a, _| a).expect("noded");
        let zoning = Zoning {
            use_: LandUse::Commercial,
            density: 0.75,
            floors: (2, 9),
            era: "1920s".into(),
            style: "brick/ü".into(),
            profile: "shops".into(),
        };
        CityLayout {
            districts: vec![District {
                name: "old town".into(),
                polygon: Polygon::new(sq.to_vec()).expect("square"),
                zoning: zoning.clone(),
                min_lot_m2: 300.0,
                max_lot_m2: 2000.0,
                min_frontage_m: 8.0,
            }],
            road_graph: PlanarGraph::build(&noded),
            edges: vec![RoadEdge {
                road: OutputElementId(9),
                width_m: 7.5,
            }],
            blocks: vec![Block {
                id: OutputElementId(21),
                face: 1,
                polygon: vec![
                    P2::new(5_000, 5_000),
                    P2::new(95_000, 5_000),
                    P2::new(50_000, 75_000),
                ],
                frontage: vec![true, false, true],
                kind: BlockKind::Unbuildable("a reason".into()),
                district: Some(0),
                lots: (0, 1),
            }],
            lots: vec![Lot {
                id: OutputElementId(22),
                block: 0,
                polygon: vec![
                    P2::new(5_000, 5_000),
                    P2::new(95_000, 5_000),
                    P2::new(50_000, 75_000),
                ],
                frontage: vec![true, false, false],
                frontage_m: 90.0,
                district: 0,
                zoning,
                oversize: true,
                seed: u64::MAX,
            }],
            junctions: vec![Junction {
                id: OutputElementId(23),
                vertex: 2,
                kind: JunctionKind::NWay(6),
                roads: vec![OutputElementId(9), OutputElementId(10)],
            }],
        }
    }

    fn same(a: &NodeOutputs, b: &NodeOutputs) -> bool {
        let names = |o: &NodeOutputs| o.iter().map(|(n, _)| n.to_string()).collect::<Vec<_>>();
        names(a) == names(b)
            && a.iter().zip(b.iter()).all(|((_, x), (_, y))| match (x, y) {
                (PinData::Scalar(x), PinData::Scalar(y)) => x.to_bits() == y.to_bits(),
                (PinData::Heightfield(x), PinData::Heightfield(y))
                | (PinData::Mask(x), PinData::Mask(y)) => x.same_bits(y),
                (PinData::PointSet(x), PinData::PointSet(y)) => x.same_bits(y),
                (PinData::Placements(x), PinData::Placements(y)) => x.same_bits(y),
                (PinData::SplineSet(x), PinData::SplineSet(y)) => x.same_bits(y),
                (PinData::CityLayout(x), PinData::CityLayout(y)) => x.same_bits(y),
                (x, y) => x == y,
            })
    }

    #[test]
    fn every_value_kind_round_trips_to_the_bit() {
        let outputs = sample_outputs();
        let entry = encode(&outputs).expect("encodes");
        assert!(same(&decode(&entry).expect("decodes"), &outputs));
        // The mask compresses; the entry is smaller than its samples.
        let samples = 300 * 260 * 4 * 2;
        assert!(entry.len() < samples, "{} bytes", entry.len());
        // An empty result is a valid entry too.
        let empty = encode(&NodeOutputs::new()).expect("encodes");
        assert!(decode(&empty).expect("decodes").iter().next().is_none());
    }

    /// Each set kind alone in an entry, its elements as small as they come: the count check
    /// must allow exactly the bytes an element takes (it once asked 40 bytes of a 36-byte
    /// point, so a point set that was most of its entry never hit).
    #[test]
    fn a_set_of_the_smallest_elements_round_trips_alone() {
        let rect = GridRect::new(0, 0, 64, 64);
        let id = |i: u64| OutputElementId(i + 1);
        let points = PointSet::new(
            rect,
            1.0,
            (0..200)
                .map(|i| ScatterPoint {
                    id: id(i),
                    x: (i % 64) as f64,
                    z: (i / 64) as f64,
                    yaw: 0.0,
                    scale: 1.0,
                    variant: 0,
                })
                .collect(),
        )
        .expect("points");
        let placements = PlacementSet::new(
            rect,
            1.0,
            (0..200)
                .map(|i| Placement {
                    id: id(i),
                    template: String::new(),
                    pos: [(i % 64) as f64, 0.0, (i / 64) as f64],
                    yaw: 0.0,
                    scale: 1.0,
                    up: Placement::UPRIGHT,
                })
                .collect(),
        )
        .expect("placements");
        let splines = SplineSet::new(
            rect,
            1.0,
            (0..50)
                .map(|i| GenSpline {
                    id: id(i),
                    class: SplineClass::Road,
                    tag: String::new(),
                    lanes_each_way: 0,
                    speed_limit_mps: 0.0,
                    points: vec![
                        SplineVertex {
                            pos: [1.0, 0.0, i as f64],
                            width_m: 1.0,
                            bank_rad: 0.0,
                        },
                        SplineVertex {
                            pos: [9.0, 0.0, i as f64],
                            width_m: 1.0,
                            bank_rad: 0.0,
                        },
                    ],
                })
                .collect(),
        )
        .expect("splines");
        for data in [
            PinData::PointSet(Arc::new(points)),
            PinData::Placements(Arc::new(placements)),
            PinData::SplineSet(Arc::new(splines)),
        ] {
            let outputs = NodeOutputs::new().with("set", data);
            let entry = encode(&outputs).expect("encodes");
            assert!(same(&decode(&entry).expect("decodes"), &outputs));
        }
    }

    #[test]
    fn a_damaged_entry_is_refused_not_misread() {
        let entry = encode(&sample_outputs()).expect("encodes");
        for cut in [0, 3, 4, 12, entry.len() / 2, entry.len() - 1] {
            assert!(decode(&entry[..cut]).is_err(), "cut at {cut}");
        }
        let mut longer = entry.clone();
        longer.push(0);
        assert!(decode(&longer).is_err());
        let mut wrong = entry.clone();
        wrong[0] ^= 1;
        assert!(decode(&wrong).is_err());
        // A huge stated length is refused before anything is allocated.
        let mut huge = entry;
        huge[4..12].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(decode(&huge).is_err());
    }

    /// TERR-30: a length under the cap whose blocks the entry cannot head is refused before
    /// the raw bytes are reserved; the raw bytes grow a block at a time as blocks decode.
    #[test]
    fn a_length_the_blocks_cannot_hold_is_refused_before_reserving() {
        let mut entry = MAGIC.to_vec();
        entry.extend_from_slice(&(64 * MAX_FIELD_SAMPLES).to_le_bytes());
        entry.extend_from_slice(&[0; 64]);
        let Err(err) = decode(&entry) else {
            panic!("decoded a 16 GiB entry from 76 bytes");
        };
        assert!(err.to_string().contains("more blocks"), "{err}");
    }

    /// The key bytes are a format: a change here empties every proc entry, local and shared.
    #[test]
    fn keys_are_pinned() {
        let key = ProcDdc::key(&[7u8; 32]);
        let mut h = blake3::Hasher::new();
        for field in [
            b"euc.ddc key v1".as_slice(),
            PROC_DDC_STEP.as_bytes(),
            &PROC_DDC_VERSION.to_le_bytes(),
            b"piece",
            &[7u8; 32],
        ] {
            h.update(&(field.len() as u64).to_le_bytes());
            h.update(field);
        }
        assert_eq!(key.0, *h.finalize().as_bytes());
        assert_ne!(key, ProcDdc::key(&[8u8; 32]));
    }
}
