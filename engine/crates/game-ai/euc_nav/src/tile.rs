//! Navmesh tiles: shared vertices, convex polygons of up to six vertices with neighbour
//! codes, a detail mesh for surface heights, a BV-tree for spatial queries, and the off-mesh
//! links authored with the tile.

use euc_math::{Vec3, WorldPos};
use euc_memory::{ArenaView, CellArena, MemoryError};

use crate::geom::{fan_height, tri_height, v3};
use crate::{AgentProfile, AreaId, NavError, NavLayer, NavTileKey};

/// Most vertices of one polygon.
pub const MAX_VERTS_PER_POLY: usize = 6;

/// Neighbour code with this bit set: the edge lies on the tile border, side in the low bits.
pub(crate) const EXTERNAL: u16 = 0x8000;

/// What lies across one polygon edge, as baked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeNeighbour {
    /// A wall or ledge.
    None,
    /// Another polygon of the same tile.
    Internal(u16),
    /// The tile border; side 0 is -x, 1 is +z, 2 is +x and 3 is -z. The neighbouring tile is
    /// found when tiles are stitched.
    External(u8),
}

/// A convex polygon of a tile, inside on the positive side of every edge (see the crate's
/// `side` convention). Edge `i` runs from vertex `i` to vertex `i + 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPoly {
    /// Indices into the tile's vertices.
    pub verts: [u16; MAX_VERTS_PER_POLY],
    /// Per edge: 0 for none, `1 + poly` for an internal neighbour, `0x8000 | side` for the
    /// tile border.
    pub neis: [u16; MAX_VERTS_PER_POLY],
    pub vert_count: u8,
    pub area: AreaId,
}

impl NavPoly {
    /// The polygon's vertex indices.
    pub fn vert_indices(&self) -> &[u16] {
        &self.verts[..usize::from(self.vert_count).min(MAX_VERTS_PER_POLY)]
    }

    /// What lies across edge `edge`.
    pub fn neighbour(&self, edge: usize) -> EdgeNeighbour {
        match self.neis.get(edge).copied().unwrap_or(0) {
            0 => EdgeNeighbour::None,
            n if n & EXTERNAL != 0 => EdgeNeighbour::External((n & 0x3) as u8),
            n => EdgeNeighbour::Internal(n - 1),
        }
    }
}

/// A polygon's slice of the detail mesh. Triangle indices below the polygon's vertex count
/// name polygon vertices; the rest name detail vertices from `vert_base`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DetailMesh {
    pub vert_base: u32,
    pub vert_count: u16,
    pub tri_base: u32,
    pub tri_count: u16,
}

/// A BV-tree node with quantised bounds. A leaf has `index >= 0` (the polygon); an inner
/// node has `-index` as the number of nodes to skip past its subtree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BvNode {
    pub min: [u16; 3],
    pub max: [u16; 3],
    pub index: i32,
}

/// An off-mesh connection: a jump, drop, vault, ladder, door and so on.
#[derive(Clone, Debug, PartialEq)]
pub struct NavLink {
    pub kind: NavLinkKind,
    pub start: WorldPos,
    pub end: WorldPos,
    /// How far from `start` and `end` the mesh is searched for the polygons the link joins.
    pub radius_m: f32,
    pub bidirectional: bool,
    /// Cost added to the link's length, in metres of plain ground.
    pub cost: f32,
    /// Area the link counts as for filters.
    pub area: AreaId,
    /// Animation the mover plays to traverse it.
    pub anim_tag: Option<String>,
    /// Door or elevator whose state enables the link.
    pub gate: Option<crate::GateId>,
    /// How far above its higher end a [`NavLinkKind::Climb`] passes, in metres: over a parapet,
    /// or over a fence between two floors. Zero for every other kind.
    pub lip_m: f32,
}

impl NavLink {
    /// A link of `kind` from `start` to `end` with a 0.5 m snap radius and no extra cost.
    pub fn new(kind: NavLinkKind, start: WorldPos, end: WorldPos, bidirectional: bool) -> Self {
        Self {
            kind,
            start,
            end,
            radius_m: 0.5,
            bidirectional,
            cost: 0.0,
            area: AreaId::WALKABLE,
            anim_tag: None,
            gate: None,
            lip_m: 0.0,
        }
    }

    /// A climb from `start` up to `lip_m` above the higher end, across, and down to `end`, with
    /// the tag `climb`. Its cost is what that way is longer than the straight line, so searches
    /// count the metres climbed.
    pub fn climb(start: WorldPos, end: WorldPos, lip_m: f32, bidirectional: bool) -> Self {
        let d = end.relative_to(start);
        let across = (d.x * d.x + d.z * d.z).sqrt();
        let way = d.y.abs() + 2.0 * lip_m + across;
        Self {
            cost: (way - d.length()).max(0.0),
            anim_tag: Some("climb".into()),
            lip_m,
            ..Self::new(NavLinkKind::Climb, start, end, bidirectional)
        }
    }

    pub(crate) fn validate(&self) -> Result<(), NavError> {
        let finite = |p: WorldPos| p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite();
        if !(finite(self.start) && finite(self.end)) {
            return Err(NavError::Corrupt("link end is not finite".into()));
        }
        if !(self.radius_m.is_finite() && self.radius_m > 0.0) {
            return Err(NavError::Corrupt("link radius must be above 0".into()));
        }
        if !(self.cost.is_finite() && self.cost >= 0.0) {
            return Err(NavError::Corrupt("link cost must be 0 or more".into()));
        }
        if usize::from(self.area.0) >= AreaId::COUNT {
            return Err(NavError::Corrupt("link area".into()));
        }
        if !(self.lip_m.is_finite() && self.lip_m >= 0.0) {
            return Err(NavError::Corrupt("link lip must be 0 or more".into()));
        }
        if self.lip_m > 0.0 && self.kind != NavLinkKind::Climb {
            return Err(NavError::Corrupt("only a climb link has a lip".into()));
        }
        if matches!(self.kind, NavLinkKind::Custom(n) if n > NavLinkKind::MAX_CUSTOM) {
            return Err(NavError::Corrupt(format!(
                "custom link kinds go up to {}",
                NavLinkKind::MAX_CUSTOM
            )));
        }
        Ok(())
    }
}

/// The kind of an off-mesh link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavLinkKind {
    Jump,
    Drop,
    Vault,
    Ladder,
    Door,
    Elevator,
    VehicleEntry,
    Teleport,
    /// Up a wall, over its top and, past a parapet or a fence, down the far side. Every filter
    /// allows it unless told not to ([`crate::QueryFilter::without_link`]).
    Climb,
    /// A game's own kind, 0 to [`NavLinkKind::MAX_CUSTOM`].
    Custom(u8),
}

impl NavLinkKind {
    /// The highest custom kind; a link with a higher one is refused.
    pub const MAX_CUSTOM: u8 = 22;

    /// The kind's bit in [`crate::QueryFilter::link_mask`].
    pub fn bit(self) -> u32 {
        1 << self.code().min(31)
    }

    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Jump => 0,
            Self::Drop => 1,
            Self::Vault => 2,
            Self::Ladder => 3,
            Self::Door => 4,
            Self::Elevator => 5,
            Self::VehicleEntry => 6,
            Self::Teleport => 7,
            Self::Custom(n) => 8 + u32::from(n.min(Self::MAX_CUSTOM)),
            Self::Climb => 31,
        }
    }

    pub(crate) fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::Jump,
            1 => Self::Drop,
            2 => Self::Vault,
            3 => Self::Ladder,
            4 => Self::Door,
            5 => Self::Elevator,
            6 => Self::VehicleEntry,
            7 => Self::Teleport,
            8..=30 => Self::Custom((code - 8) as u8),
            31 => Self::Climb,
            _ => return None,
        })
    }
}

/// Everything a tile is made from; `euc_nav_build` fills it and [`NavTile::from_parts`]
/// checks it and builds the BV-tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileParts {
    pub key: Option<NavTileKey>,
    pub origin: WorldPos,
    pub agent: AgentProfile,
    /// Width of the tile square, in metres; the tile covers `[0, size]` on x and z locally.
    pub size_m: f32,
    pub verts: Vec<[f32; 3]>,
    pub polys: Vec<NavPoly>,
    pub detail_meshes: Vec<DetailMesh>,
    pub detail_verts: Vec<[f32; 3]>,
    pub detail_tris: Vec<[u8; 4]>,
    pub links: Vec<NavLink>,
}

/// A baked tile. Geometry is tile-local `f32` around a `WorldPos` origin.
#[derive(Clone, Debug, PartialEq)]
pub struct NavTile {
    pub(crate) key: NavTileKey,
    pub(crate) origin: WorldPos,
    pub(crate) agent: AgentProfile,
    pub(crate) size_m: f32,
    pub(crate) verts: TileArray<[f32; 3]>,
    pub(crate) polys: TileArray<NavPoly>,
    pub(crate) detail_meshes: TileArray<DetailMesh>,
    pub(crate) detail_verts: TileArray<[f32; 3]>,
    pub(crate) detail_tris: TileArray<[u8; 4]>,
    /// Off-mesh links hold strings (their animation tag), so they stay on the heap: a few per
    /// tile at most, against thousands of vertices and polygons.
    pub(crate) links: Vec<NavLink>,
    pub(crate) bv: TileArray<BvNode>,
    pub(crate) bmin: [f32; 3],
    pub(crate) bmax: [f32; 3],
    pub(crate) quant: f32,
}

impl NavTile {
    /// Checks the parts and builds the BV-tree. Refuses bad indices, areas and sizes.
    pub fn from_parts(parts: TileParts) -> Result<Self, NavError> {
        let key = parts.key.unwrap_or(NavTileKey {
            x: 0,
            z: 0,
            layer: parts.agent.layer,
        });
        if !(parts.size_m.is_finite() && parts.size_m > 0.0) {
            return Err(NavError::Corrupt("tile size must be above 0".into()));
        }
        if parts.polys.len() > usize::from(u16::MAX) || parts.verts.len() > usize::from(u16::MAX) {
            return Err(NavError::TooLarge(format!(
                "{} polygons and {} vertices in one tile; the limit is {} each",
                parts.polys.len(),
                parts.verts.len(),
                u16::MAX
            )));
        }
        let finite = |v: &[f32; 3]| v.iter().all(|x| x.is_finite());
        if !parts.verts.iter().all(finite) || !parts.detail_verts.iter().all(finite) {
            return Err(NavError::Corrupt("a vertex is not finite".into()));
        }
        let has_detail = !parts.detail_meshes.is_empty();
        if has_detail && parts.detail_meshes.len() != parts.polys.len() {
            return Err(NavError::Corrupt("one detail mesh per polygon".into()));
        }
        // Each polygon's detail triangles are its own: overlapping ranges are refused before
        // any triangle is read, so the check below reads each triangle at most once and costs
        // time linear in the tile's bytes (NAV-15).
        if has_detail {
            let mut ranges: Vec<(u64, u64, usize)> = parts
                .detail_meshes
                .iter()
                .enumerate()
                .filter(|(_, d)| d.tri_count > 0)
                .map(|(i, d)| {
                    let start = u64::from(d.tri_base);
                    (start, start + u64::from(d.tri_count), i)
                })
                .collect();
            ranges.sort_unstable();
            for pair in ranges.windows(2) {
                if pair[1].0 < pair[0].1 {
                    return Err(NavError::Corrupt(format!(
                        "polygons {} and {} share detail triangles",
                        pair[0].2, pair[1].2
                    )));
                }
            }
        }
        for (i, p) in parts.polys.iter().enumerate() {
            let n = usize::from(p.vert_count);
            if !(3..=MAX_VERTS_PER_POLY).contains(&n) {
                return Err(NavError::Corrupt(format!("polygon {i} has {n} vertices")));
            }
            if p.vert_indices()
                .iter()
                .any(|&v| usize::from(v) >= parts.verts.len())
            {
                return Err(NavError::Corrupt(format!("polygon {i} vertices")));
            }
            for e in 0..n {
                match p.neighbour(e) {
                    EdgeNeighbour::Internal(q) if usize::from(q) >= parts.polys.len() => {
                        return Err(NavError::Corrupt(format!("polygon {i} neighbour")));
                    }
                    _ => {}
                }
            }
            if usize::from(p.area.0) >= AreaId::COUNT {
                return Err(NavError::Corrupt(format!("polygon {i} area")));
            }
            if has_detail {
                let d = parts.detail_meshes[i];
                let vend = d.vert_base as usize + usize::from(d.vert_count);
                let tend = d.tri_base as usize + usize::from(d.tri_count);
                if vend > parts.detail_verts.len() || tend > parts.detail_tris.len() {
                    return Err(NavError::Corrupt(format!("polygon {i} detail mesh")));
                }
                let limit = n + usize::from(d.vert_count);
                for t in &parts.detail_tris[d.tri_base as usize..tend] {
                    if t[..3].iter().any(|&k| usize::from(k) >= limit) {
                        return Err(NavError::Corrupt(format!("polygon {i} detail triangle")));
                    }
                }
            }
        }
        for link in &parts.links {
            link.validate()?;
        }
        let mut bmin = [f32::INFINITY; 3];
        let mut bmax = [f32::NEG_INFINITY; 3];
        for v in &parts.verts {
            for k in 0..3 {
                bmin[k] = bmin[k].min(v[k]);
                bmax[k] = bmax[k].max(v[k]);
            }
        }
        if parts.verts.is_empty() {
            bmin = [0.0; 3];
            bmax = [0.0; 3];
        }
        let extent = (0..3).map(|k| bmax[k] - bmin[k]).fold(1e-3f32, f32::max);
        let quant = 65_000.0 / extent;
        let mut tile = Self {
            key,
            origin: parts.origin,
            agent: parts.agent,
            size_m: parts.size_m,
            verts: parts.verts.into(),
            polys: parts.polys.into(),
            detail_meshes: parts.detail_meshes.into(),
            detail_verts: parts.detail_verts.into(),
            detail_tris: parts.detail_tris.into(),
            links: parts.links,
            bv: TileArray::default(),
            bmin,
            bmax,
            quant,
        };
        tile.bv = tile.build_bv().into();
        Ok(tile)
    }

    /// The tile's parts, for re-saving or rebuilding.
    pub fn to_parts(&self) -> TileParts {
        TileParts {
            key: Some(self.key),
            origin: self.origin,
            agent: self.agent.clone(),
            size_m: self.size_m,
            verts: self.verts.to_vec(),
            polys: self.polys.to_vec(),
            detail_meshes: self.detail_meshes.to_vec(),
            detail_verts: self.detail_verts.to_vec(),
            detail_tris: self.detail_tris.to_vec(),
            links: self.links.clone(),
        }
    }

    /// Moves the tile's bulk arrays (vertices, polygons, detail meshes and the BV-tree) into
    /// `arena`, a streamed cell's arena (NAV-18). The tile reads that one copy from then on,
    /// through views that keep the arena's pages, and their charge to the arena's tag, while
    /// the tile lives; nothing else about it changes, so queries over it give the same
    /// answers. Off-mesh links stay on the heap. Refused as the arena's
    /// [`CellArena::store_slice`] is (its reserve, or its tag's budget); the arrays already
    /// stored stay in the arena until it is released, as everything in a bump arena does.
    pub fn into_arena(self, arena: &CellArena) -> Result<NavTile, MemoryError> {
        Ok(NavTile {
            verts: self.verts.into_arena(arena)?,
            polys: self.polys.into_arena(arena)?,
            detail_meshes: self.detail_meshes.into_arena(arena)?,
            detail_verts: self.detail_verts.into_arena(arena)?,
            detail_tris: self.detail_tris.into_arena(arena)?,
            bv: self.bv.into_arena(arena)?,
            ..self
        })
    }

    /// Whether the tile's bulk arrays are in a cell's arena rather than on the heap (NAV-18).
    pub fn in_cell_arena(&self) -> bool {
        self.verts.in_arena()
            && self.polys.in_arena()
            && self.detail_meshes.in_arena()
            && self.detail_verts.in_arena()
            && self.detail_tris.in_arena()
            && self.bv.in_arena()
    }

    /// The bytes of the tile's bulk arrays that are in a cell's arena: what the `"nav"` payload
    /// kind counts to itself in the world's memory report (NAV-20).
    pub fn arena_bytes(&self) -> u64 {
        self.array_bytes(true)
    }

    /// The bytes the tile keeps on the heap: its bulk arrays when they are not in a cell's
    /// arena, and its off-mesh links (with their animation tags) always. What navigation
    /// charges to `MemTag::WorldNav` while it keeps the tile (NAV-20).
    pub fn heap_bytes(&self) -> u64 {
        let links: usize = self
            .links
            .iter()
            .map(|link| {
                std::mem::size_of::<NavLink>() + link.anim_tag.as_ref().map_or(0, String::len)
            })
            .sum();
        self.array_bytes(false) + links as u64
    }

    /// The bytes of the bulk arrays in an arena (`in_arena`) or on the heap.
    fn array_bytes(&self, in_arena: bool) -> u64 {
        fn bytes<T: Copy + Send + Sync>(values: &TileArray<T>, in_arena: bool) -> u64 {
            if values.in_arena() == in_arena {
                std::mem::size_of_val::<[T]>(values) as u64
            } else {
                0
            }
        }
        bytes(&self.verts, in_arena)
            + bytes(&self.polys, in_arena)
            + bytes(&self.detail_meshes, in_arena)
            + bytes(&self.detail_verts, in_arena)
            + bytes(&self.detail_tris, in_arena)
            + bytes(&self.bv, in_arena)
    }

    pub fn key(&self) -> NavTileKey {
        self.key
    }

    pub fn layer(&self) -> NavLayer {
        self.key.layer
    }

    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    /// Width of the tile square in metres.
    pub fn size_m(&self) -> f32 {
        self.size_m
    }

    /// The agent the tile was baked for.
    pub fn agent(&self) -> &AgentProfile {
        &self.agent
    }

    pub fn poly_count(&self) -> u32 {
        self.polys.len() as u32
    }

    pub fn polys(&self) -> &[NavPoly] {
        &self.polys
    }

    /// Shared vertices in tile-local metres.
    pub fn verts(&self) -> &[[f32; 3]] {
        &self.verts
    }

    /// The off-mesh links baked with the tile.
    pub fn links(&self) -> &[NavLink] {
        &self.links
    }

    /// The BV-tree over the polygons.
    pub fn bv_tree(&self) -> &[BvNode] {
        &self.bv
    }

    /// Detail triangles of all polygons.
    pub fn detail_tri_count(&self) -> usize {
        self.detail_tris.len()
    }

    /// A polygon's vertices in tile-local metres.
    pub fn poly_points(&self, poly: &NavPoly) -> Vec<Vec3> {
        poly.vert_indices()
            .iter()
            .map(|&i| v3(self.verts[usize::from(i)]))
            .collect()
    }

    pub(crate) fn poly_points_into(&self, poly: usize, off: Vec3, out: &mut [Vec3; 6]) -> usize {
        let p = &self.polys[poly];
        let idx = p.vert_indices();
        for (k, &i) in idx.iter().enumerate() {
            out[k] = v3(self.verts[usize::from(i)]) + off;
        }
        idx.len()
    }

    /// Surface height at tile-local `p` over polygon `poly`, from the detail mesh when there
    /// is one.
    pub(crate) fn height_at(&self, poly: usize, p: Vec3) -> Option<f32> {
        let mut pts = [Vec3::ZERO; 6];
        let n = self.poly_points_into(poly, Vec3::ZERO, &mut pts);
        if let Some(d) = self.detail_meshes.get(poly) {
            let point = |k: u8| {
                let k = usize::from(k);
                if k < n {
                    pts[k]
                } else {
                    v3(self.detail_verts[d.vert_base as usize + k - n])
                }
            };
            let start = d.tri_base as usize;
            for t in &self.detail_tris[start..start + usize::from(d.tri_count)] {
                if let Some(y) = tri_height(point(t[0]), point(t[1]), point(t[2]), p) {
                    return Some(y);
                }
            }
        }
        fan_height(&pts[..n], p)
    }

    fn quantise(&self, p: Vec3, up: bool) -> [u16; 3] {
        let q = |v: f32, lo: f32| {
            let x = (v - lo) * self.quant;
            let x = if up { x.ceil() } else { x.floor() };
            x.clamp(0.0, 65_535.0) as u16
        };
        [
            q(p.x, self.bmin[0]),
            q(p.y, self.bmin[1]),
            q(p.z, self.bmin[2]),
        ]
    }

    fn build_bv(&self) -> Vec<BvNode> {
        let mut items: Vec<BvNode> = self
            .polys
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut lo = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
                let mut hi = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
                for &v in p.vert_indices() {
                    let v = v3(self.verts[usize::from(v)]);
                    lo = Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z));
                    hi = Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z));
                }
                if let Some(d) = self.detail_meshes.get(i) {
                    let s = d.vert_base as usize;
                    for v in &self.detail_verts[s..s + usize::from(d.vert_count)] {
                        lo.y = lo.y.min(v[1]);
                        hi.y = hi.y.max(v[1]);
                    }
                }
                BvNode {
                    min: self.quantise(lo, false),
                    max: self.quantise(hi, true),
                    index: i as i32,
                }
            })
            .collect();
        let mut out = Vec::with_capacity(items.len() * 2);
        if !items.is_empty() {
            subdivide(&mut items, &mut out);
        }
        out
    }

    /// Polygons whose bounds overlap the tile-local box `lo..hi`.
    pub(crate) fn query_bv(&self, lo: Vec3, hi: Vec3, out: &mut Vec<u16>) {
        let qmin = self.quantise(lo, false);
        let qmax = self.quantise(hi, true);
        let mut i = 0;
        while i < self.bv.len() {
            let node = &self.bv[i];
            let overlap = (0..3).all(|k| node.min[k] <= qmax[k] && node.max[k] >= qmin[k]);
            let leaf = node.index >= 0;
            if leaf && overlap {
                out.push(node.index as u16);
            }
            if overlap || leaf {
                i += 1;
            } else {
                i += node.index.unsigned_abs() as usize;
            }
        }
    }

    /// Tile-local bounds of the vertices.
    pub(crate) fn bounds(&self) -> (Vec3, Vec3) {
        (v3(self.bmin), v3(self.bmax))
    }

    /// FNV-1a of the saved bytes; the same bake gives the same hash.
    pub fn content_hash(&self) -> u64 {
        let mut bytes = Vec::new();
        crate::format::write_tile(self, &mut bytes);
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    pub(crate) fn local(&self, pos: WorldPos) -> Vec3 {
        pos.relative_to(self.origin)
    }
}

fn subdivide(items: &mut [BvNode], out: &mut Vec<BvNode>) {
    if items.len() == 1 {
        out.push(items[0]);
        return;
    }
    let mut min = [u16::MAX; 3];
    let mut max = [0u16; 3];
    for it in items.iter() {
        for k in 0..3 {
            min[k] = min[k].min(it.min[k]);
            max[k] = max[k].max(it.max[k]);
        }
    }
    let at = out.len();
    out.push(BvNode { min, max, index: 0 });
    let axis = (0..3)
        .max_by_key(|&k| (max[k] - min[k], 3 - k))
        .unwrap_or(0);
    items.sort_by_key(|it| (u32::from(it.min[axis]) + u32::from(it.max[axis]), it.index));
    let mid = items.len() / 2;
    let (left, right) = items.split_at_mut(mid);
    subdivide(left, out);
    subdivide(right, out);
    let escape = (out.len() - at) as i32;
    out[at].index = -escape;
}

/// One of a tile's bulk arrays: on the heap, or in a streamed cell's arena behind a view that
/// keeps the arena's pages while it lives (NAV-18). Reads as a slice either way, so no query
/// knows where it is; equal when the values are.
#[derive(Clone)]
pub(crate) enum TileArray<T> {
    Heap(Box<[T]>),
    Arena(ArenaView<T>),
}

impl<T: Copy + Send + Sync> TileArray<T> {
    fn in_arena(&self) -> bool {
        matches!(self, TileArray::Arena(_))
    }

    /// The same values copied into `arena`, wherever they are now.
    fn into_arena(self, arena: &CellArena) -> Result<Self, MemoryError> {
        let stored = arena.store_slice(&self)?;
        let view = arena
            .view(stored)
            .expect("a handle reads back from the arena that made it");
        Ok(TileArray::Arena(view))
    }
}

impl<T> From<Vec<T>> for TileArray<T> {
    fn from(values: Vec<T>) -> Self {
        TileArray::Heap(values.into_boxed_slice())
    }
}

impl<T> Default for TileArray<T> {
    fn default() -> Self {
        TileArray::Heap(Box::default())
    }
}

impl<T> std::ops::Deref for TileArray<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self {
            TileArray::Heap(values) => values,
            TileArray::Arena(view) => view,
        }
    }
}

impl<'a, T> IntoIterator for &'a TileArray<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: PartialEq> PartialEq for TileArray<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for TileArray<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
