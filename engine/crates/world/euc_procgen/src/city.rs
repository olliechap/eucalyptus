//! A city's layout as a generated value (PROC-13): districts with their zoning, the planar road
//! graph, blocks (its bounded faces, inset from the roads) and lots, and junctions.
//!
//! Everything is on the millimetre lattice of [`crate::geom2d`]. Blocks, lots and junctions have
//! ids from the node and their geometry (a block's anchor half-edge, a lot's split path, a
//! junction's point), never from their order. Blocks and junctions are kept in id order; lots
//! are grouped by block, in block order, and in id order within a block.

use crate::geom2d::{PlanarGraph, Polygon, P2};
use crate::{OutputElementId, ProcError};

/// What a district is for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum LandUse {
    Residential,
    Commercial,
    Industrial,
    Civic,
    Park,
}

impl LandUse {
    pub const ALL: [LandUse; 5] = [
        LandUse::Residential,
        LandUse::Commercial,
        LandUse::Industrial,
        LandUse::Civic,
        LandUse::Park,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LandUse::Residential => "residential",
            LandUse::Commercial => "commercial",
            LandUse::Industrial => "industrial",
            LandUse::Civic => "civic",
            LandUse::Park => "park",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.name() == text)
    }

    fn code(self) -> u8 {
        self as u8
    }
}

/// A district's zoning, which each of its lots carries.
#[derive(Clone, PartialEq, Debug)]
pub struct Zoning {
    pub use_: LandUse,
    /// 0 to 1.
    pub density: f32,
    /// Fewest and most floors.
    pub floors: (u8, u8),
    /// Free text for now; the style kits bind them (PROC-14).
    pub era: String,
    pub style: String,
    /// Population's profile key for the district.
    pub profile: String,
}

impl Default for Zoning {
    fn default() -> Self {
        Self {
            use_: LandUse::Residential,
            density: 0.5,
            floors: (1, 4),
            era: String::new(),
            style: String::new(),
            profile: String::new(),
        }
    }
}

/// A district: a simple polygon, its zoning and the lot sizes its blocks are split to.
#[derive(Clone, PartialEq, Debug)]
pub struct District {
    pub name: String,
    pub polygon: Polygon,
    pub zoning: Zoning,
    pub min_lot_m2: f64,
    pub max_lot_m2: f64,
    pub min_frontage_m: f64,
}

/// What became of a block.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BlockKind {
    /// Split into lots.
    Subdivided,
    /// In a park district: one lot, the whole block.
    Park,
    /// Smaller than its district's least lot: no lots.
    Small,
    /// In no district: no lots.
    Outside,
    /// Its face has a hole (a road ring inside it): no lots.
    Irregular,
    /// The inset or the split failed, for the reason given: no lots.
    Unbuildable(String),
}

impl BlockKind {
    fn code(&self) -> u8 {
        match self {
            BlockKind::Subdivided => 0,
            BlockKind::Park => 1,
            BlockKind::Small => 2,
            BlockKind::Outside => 3,
            BlockKind::Irregular => 4,
            BlockKind::Unbuildable(_) => 5,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            BlockKind::Subdivided => "subdivided",
            BlockKind::Park => "park",
            BlockKind::Small => "small",
            BlockKind::Outside => "outside",
            BlockKind::Irregular => "irregular",
            BlockKind::Unbuildable(_) => "unbuildable",
        }
    }
}

/// A bounded face of the road graph.
#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub id: OutputElementId,
    /// The face in [`CityLayout::road_graph`].
    pub face: u32,
    /// The ground lots stand on: the face inset from its roads by half their width and the
    /// sidewalk, anticlockwise, with the points the lot cuts added; the face itself when there
    /// is no inset (an `Outside`, `Irregular` or `Unbuildable` block). Lots tile it exactly.
    pub polygon: Vec<P2>,
    /// Per edge of `polygon` (edge `i` from point `i`): whether it faces a street.
    pub frontage: Vec<bool>,
    pub kind: BlockKind,
    pub district: Option<u16>,
    /// The block's lots: `lots[first..end]`.
    pub lots: (u32, u32),
}

/// A lot.
#[derive(Clone, PartialEq, Debug)]
pub struct Lot {
    pub id: OutputElementId,
    /// Index of its block.
    pub block: u32,
    /// Anticlockwise, from its least point.
    pub polygon: Vec<P2>,
    /// Per edge: whether it faces a street.
    pub frontage: Vec<bool>,
    /// The longest run of consecutive street edges, in metres.
    pub frontage_m: f32,
    pub district: u16,
    pub zoning: Zoning,
    /// Larger than its district's largest lot, because no cut could keep both sides buildable.
    pub oversize: bool,
    /// Seeds whatever is built on the lot; depends on the graph's seed, unlike the id.
    pub seed: u64,
}

impl Lot {
    pub fn area_m2(&self) -> f64 {
        crate::geom2d::twice_area(&self.polygon) as f64 / 2.0e6
    }
}

/// How roads meet at a vertex of the graph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JunctionKind {
    DeadEnd,
    T,
    Cross,
    /// Five or more arms.
    NWay(u8),
    /// Roads that cross with their surfaces more than the height gap apart: one passes over.
    Overpass,
}

impl JunctionKind {
    fn code(self) -> (u8, u8) {
        match self {
            JunctionKind::DeadEnd => (0, 0),
            JunctionKind::T => (1, 0),
            JunctionKind::Cross => (2, 0),
            JunctionKind::NWay(n) => (3, n),
            JunctionKind::Overpass => (4, 0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            JunctionKind::DeadEnd => "dead_end",
            JunctionKind::T => "t",
            JunctionKind::Cross => "cross",
            JunctionKind::NWay(_) => "n_way",
            JunctionKind::Overpass => "overpass",
        }
    }
}

/// A vertex of the road graph where roads meet or end.
#[derive(Clone, PartialEq, Debug)]
pub struct Junction {
    pub id: OutputElementId,
    pub vertex: u32,
    pub kind: JunctionKind,
    /// The splines that meet there, in id order.
    pub roads: Vec<OutputElementId>,
}

/// The road an edge of the graph belongs to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RoadEdge {
    pub road: OutputElementId,
    /// The road's width along the edge, metres.
    pub width_m: f32,
}

/// A city's layout.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct CityLayout {
    pub districts: Vec<District>,
    /// The roads' centrelines as a planar graph; each edge's label indexes `edges`.
    pub road_graph: PlanarGraph,
    pub edges: Vec<RoadEdge>,
    pub blocks: Vec<Block>,
    pub lots: Vec<Lot>,
    pub junctions: Vec<Junction>,
}

impl CityLayout {
    /// The layout's bytes, the same on every machine.
    pub fn to_bits(&self) -> Vec<u8> {
        let mut w = Vec::new();
        put_u32(&mut w, self.districts.len() as u32);
        for d in &self.districts {
            put_str(&mut w, &d.name);
            put_points(&mut w, &d.polygon.points);
            put_zoning(&mut w, &d.zoning);
            for v in [d.min_lot_m2, d.max_lot_m2, d.min_frontage_m] {
                w.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        let g = &self.road_graph;
        put_points(&mut w, &g.vertices);
        put_u32(&mut w, g.half_edges.len() as u32);
        for h in &g.half_edges {
            for v in [h.origin, h.next, h.prev, h.face] {
                put_u32(&mut w, v);
            }
        }
        put_u32(&mut w, g.labels.len() as u32);
        for l in &g.labels {
            put_u32(&mut w, *l);
        }
        put_u32(&mut w, g.faces.len() as u32);
        for f in &g.faces {
            put_u32(&mut w, f.outer);
            put_u32(&mut w, f.holes.len() as u32);
            for h in &f.holes {
                put_u32(&mut w, *h);
            }
        }
        put_u32(&mut w, self.edges.len() as u32);
        for e in &self.edges {
            put_u64(&mut w, e.road.0);
            w.extend_from_slice(&e.width_m.to_bits().to_le_bytes());
        }
        put_u32(&mut w, self.blocks.len() as u32);
        for b in &self.blocks {
            put_u64(&mut w, b.id.0);
            put_u32(&mut w, b.face);
            put_points(&mut w, &b.polygon);
            put_flags(&mut w, &b.frontage);
            w.push(b.kind.code());
            if let BlockKind::Unbuildable(reason) = &b.kind {
                put_str(&mut w, reason);
            }
            put_u32(&mut w, b.district.map_or(u32::MAX, u32::from));
            put_u32(&mut w, b.lots.0);
            put_u32(&mut w, b.lots.1);
        }
        put_u32(&mut w, self.lots.len() as u32);
        for l in &self.lots {
            put_u64(&mut w, l.id.0);
            put_u32(&mut w, l.block);
            put_points(&mut w, &l.polygon);
            put_flags(&mut w, &l.frontage);
            w.extend_from_slice(&l.frontage_m.to_bits().to_le_bytes());
            put_u32(&mut w, u32::from(l.district));
            put_zoning(&mut w, &l.zoning);
            w.push(u8::from(l.oversize));
            put_u64(&mut w, l.seed);
        }
        put_u32(&mut w, self.junctions.len() as u32);
        for j in &self.junctions {
            put_u64(&mut w, j.id.0);
            put_u32(&mut w, j.vertex);
            let (k, n) = j.kind.code();
            w.push(k);
            w.push(n);
            put_u32(&mut w, j.roads.len() as u32);
            for r in &j.roads {
                put_u64(&mut w, r.0);
            }
        }
        w
    }

    /// Reads [`CityLayout::to_bits`].
    pub fn from_bits(bytes: &[u8]) -> Result<Self, ProcError> {
        let mut r = Reader { bytes, at: 0 };
        let mut out = CityLayout::default();
        for _ in 0..r.count(8)? {
            let name = r.str()?;
            let polygon = Polygon {
                points: r.points()?,
            };
            let zoning = r.zoning()?;
            let (a, b, c) = (r.f64()?, r.f64()?, r.f64()?);
            out.districts.push(District {
                name,
                polygon,
                zoning,
                min_lot_m2: a,
                max_lot_m2: b,
                min_frontage_m: c,
            });
        }
        let g = &mut out.road_graph;
        g.vertices = r.points()?;
        for _ in 0..r.count(16)? {
            g.half_edges.push(crate::geom2d::HalfEdge {
                origin: r.u32()?,
                next: r.u32()?,
                prev: r.u32()?,
                face: r.u32()?,
            });
        }
        for _ in 0..r.count(4)? {
            g.labels.push(r.u32()?);
        }
        for _ in 0..r.count(8)? {
            let outer = r.u32()?;
            let mut holes = Vec::new();
            for _ in 0..r.count(4)? {
                holes.push(r.u32()?);
            }
            g.faces.push(crate::geom2d::Face { outer, holes });
        }
        for _ in 0..r.count(12)? {
            out.edges.push(RoadEdge {
                road: OutputElementId(r.u64()?),
                width_m: r.f32()?,
            });
        }
        for _ in 0..r.count(20)? {
            let id = OutputElementId(r.u64()?);
            let face = r.u32()?;
            let polygon = r.points()?;
            let frontage = r.flags()?;
            let kind = match r.u8()? {
                0 => BlockKind::Subdivided,
                1 => BlockKind::Park,
                2 => BlockKind::Small,
                3 => BlockKind::Outside,
                4 => BlockKind::Irregular,
                5 => BlockKind::Unbuildable(r.str()?),
                _ => return Err(bad("a block kind")),
            };
            let district = match r.u32()? {
                u32::MAX => None,
                d => Some(u16::try_from(d).map_err(|_| bad("a district"))?),
            };
            let lots = (r.u32()?, r.u32()?);
            out.blocks.push(Block {
                id,
                face,
                polygon,
                frontage,
                kind,
                district,
                lots,
            });
        }
        for _ in 0..r.count(20)? {
            let id = OutputElementId(r.u64()?);
            let block = r.u32()?;
            let polygon = r.points()?;
            let frontage = r.flags()?;
            let frontage_m = r.f32()?;
            let district = u16::try_from(r.u32()?).map_err(|_| bad("a district"))?;
            let zoning = r.zoning()?;
            let oversize = r.u8()? != 0;
            let seed = r.u64()?;
            out.lots.push(Lot {
                id,
                block,
                polygon,
                frontage,
                frontage_m,
                district,
                zoning,
                oversize,
                seed,
            });
        }
        for _ in 0..r.count(18)? {
            let id = OutputElementId(r.u64()?);
            let vertex = r.u32()?;
            let kind = match (r.u8()?, r.u8()?) {
                (0, _) => JunctionKind::DeadEnd,
                (1, _) => JunctionKind::T,
                (2, _) => JunctionKind::Cross,
                (3, n) => JunctionKind::NWay(n),
                (4, _) => JunctionKind::Overpass,
                _ => return Err(bad("a junction kind")),
            };
            let mut roads = Vec::new();
            for _ in 0..r.count(8)? {
                roads.push(OutputElementId(r.u64()?));
            }
            out.junctions.push(Junction {
                id,
                vertex,
                kind,
                roads,
            });
        }
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(out)
    }

    /// True when both layouts are the same to the bit.
    pub fn same_bits(&self, other: &CityLayout) -> bool {
        self.to_bits() == other.to_bits()
    }

    /// A hash of the layout's bytes.
    pub fn content_hash(&self) -> [u8; 32] {
        *blake3::hash(&self.to_bits()).as_bytes()
    }

    /// The memory the layout takes, roughly, for cache accounting.
    pub fn byte_size(&self) -> u64 {
        let pts = |n: usize| n as u64 * 16;
        pts(self.road_graph.vertices.len())
            + self.road_graph.half_edges.len() as u64 * 16
            + self.edges.len() as u64 * 16
            + self
                .blocks
                .iter()
                .map(|b| 64 + pts(b.polygon.len()) + b.frontage.len() as u64)
                .sum::<u64>()
            + self
                .lots
                .iter()
                .map(|l| 128 + pts(l.polygon.len()) + l.frontage.len() as u64)
                .sum::<u64>()
            + self.junctions.len() as u64 * 48
    }

    /// The lots of block `b`.
    pub fn lots_of(&self, b: usize) -> &[Lot] {
        let (s, e) = self.blocks[b].lots;
        &self.lots[s as usize..e as usize]
    }

    /// The ground the layout covers: `[x, z]` near and far corners in metres, from the road
    /// graph and the districts.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        let pts = self
            .road_graph
            .vertices
            .iter()
            .chain(self.districts.iter().flat_map(|d| d.polygon.points.iter()));
        for p in pts {
            let m = p.to_m();
            for k in 0..2 {
                min[k] = min[k].min(m[k]);
                max[k] = max[k].max(m[k]);
            }
        }
        (min, max)
    }
}

fn bad(what: &str) -> ProcError {
    ProcError::Format(format!("a city layout is damaged: {what}"))
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(w: &mut Vec<u8>, v: u64) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_str(w: &mut Vec<u8>, s: &str) {
    put_u32(w, s.len() as u32);
    w.extend_from_slice(s.as_bytes());
}

fn put_points(w: &mut Vec<u8>, pts: &[P2]) {
    put_u32(w, pts.len() as u32);
    for p in pts {
        w.extend_from_slice(&p.x.to_le_bytes());
        w.extend_from_slice(&p.z.to_le_bytes());
    }
}

fn put_flags(w: &mut Vec<u8>, flags: &[bool]) {
    put_u32(w, flags.len() as u32);
    w.extend(flags.iter().map(|f| u8::from(*f)));
}

fn put_zoning(w: &mut Vec<u8>, z: &Zoning) {
    w.push(z.use_.code());
    w.extend_from_slice(&z.density.to_bits().to_le_bytes());
    w.push(z.floors.0);
    w.push(z.floors.1);
    put_str(w, &z.era);
    put_str(w, &z.style);
    put_str(w, &z.profile);
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], ProcError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len());
        let end = end.ok_or_else(|| bad("too short"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, ProcError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, ProcError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }

    fn u64(&mut self) -> Result<u64, ProcError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }

    fn i64(&mut self) -> Result<i64, ProcError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }

    fn f32(&mut self) -> Result<f32, ProcError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn f64(&mut self) -> Result<f64, ProcError> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A count of items each at least `each` bytes, checked against what is left.
    fn count(&mut self, each: usize) -> Result<usize, ProcError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(each) > self.bytes.len() - self.at {
            return Err(bad("a count runs past the end"));
        }
        Ok(n)
    }

    fn str(&mut self) -> Result<String, ProcError> {
        let n = self.count(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("text"))
    }

    fn points(&mut self) -> Result<Vec<P2>, ProcError> {
        let n = self.count(16)?;
        (0..n)
            .map(|_| Ok(P2::new(self.i64()?, self.i64()?)))
            .collect()
    }

    fn flags(&mut self) -> Result<Vec<bool>, ProcError> {
        let n = self.count(1)?;
        Ok(self.take(n)?.iter().map(|b| *b != 0).collect())
    }

    fn zoning(&mut self) -> Result<Zoning, ProcError> {
        let use_ = *LandUse::ALL
            .get(self.u8()? as usize)
            .ok_or_else(|| bad("a land use"))?;
        let density = self.f32()?;
        let floors = (self.u8()?, self.u8()?);
        Ok(Zoning {
            use_,
            density,
            floors,
            era: self.str()?,
            style: self.str()?,
            profile: self.str()?,
        })
    }
}
