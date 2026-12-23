//! The runtime tile grid: tile slots with generations, stitching across tile edges, off-mesh
//! links and their gates, and connected components for O(1) "can never reach" answers.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::{Vec3, WorldPos};

use crate::geom::v3;
use crate::tile::EdgeNeighbour;
use crate::{
    AreaId, NavError, NavLayer, NavLink, NavPoly, NavTile, NavTileKey, PolyRef, QueryFilter,
};

/// A door or elevator whose state switches the links it gates on and off.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct GateId(pub u32);

/// An off-mesh link registered with a [`NavMesh`]. Ids are handed out in order and not reused,
/// so a stale id never names another link.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct LinkId(pub u32);

/// One way out of a polygon: through a portal on edge `edge`, or along a link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Conn {
    pub to: PolyRef,
    /// The polygon edge, or `u8::MAX` for a link.
    pub edge: u8,
    /// Portal (or link start, twice) in this tile's local metres.
    pub a: Vec3,
    pub b: Vec3,
    /// The link and whether it is walked from end to start.
    pub link: Option<(LinkId, bool)>,
}

/// A registered link. It is live while it is in the mesh's map: a tile's baked links leave
/// with the tile and a runtime link when it is removed (NAV-15).
#[derive(Clone, Debug)]
struct LinkEntry {
    link: NavLink,
    layer: NavLayer,
    owner: Option<NavTileKey>,
    ends: Option<(PolyRef, WorldPos, PolyRef, WorldPos)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Slot {
    pub tile: Option<Arc<NavTile>>,
    pub generation: u16,
    pub conns: Vec<Vec<Conn>>,
    pub components: Vec<u32>,
}

/// The tiles in play for every layer, with queries across them.
#[derive(Clone, Debug, Default)]
pub struct NavMesh {
    pub(crate) slots: Vec<Slot>,
    index: BTreeMap<NavTileKey, u32>,
    links: BTreeMap<LinkId, LinkEntry>,
    /// The id the next link gets.
    next_link: u32,
    gates: BTreeMap<GateId, bool>,
    version: u64,
}

fn opposite(side: u8) -> u8 {
    (side + 2) % 4
}

fn neighbour_key(key: NavTileKey, side: u8) -> NavTileKey {
    let (dx, dz) = match side {
        0 => (-1, 0),
        1 => (0, 1),
        2 => (1, 0),
        _ => (0, -1),
    };
    NavTileKey {
        x: key.x.wrapping_add(dx),
        z: key.z.wrapping_add(dz),
        layer: key.layer,
    }
}

impl NavMesh {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts every change to tiles and links, so callers can tell when to re-check paths.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Adds a tile, stitches it to the loaded tiles beside it and connects its links.
    pub fn add_tile(&mut self, tile: Arc<NavTile>) -> Result<(), NavError> {
        self.swap_tiles(&[], vec![tile]).map(|_| ())
    }

    /// Removes the tile at `key`. Handles into it stop resolving.
    pub fn remove_tile(&mut self, key: NavTileKey) -> Result<Arc<NavTile>, NavError> {
        let mut removed = self.swap_tiles(&[key], Vec::new())?;
        removed.pop().ok_or(NavError::UnknownTile(key))
    }

    /// Removes the tiles at `remove` and adds `add` in one step, with links re-resolved and
    /// components recomputed once: how a streamed cell's tiles arrive and leave. Returns the
    /// removed tiles in the order of `remove`.
    ///
    /// Nothing changes if a key in `remove` is not loaded or is named twice, a tile in `add`
    /// has a key that is loaded and not in `remove`, or two tiles in `add` share a key.
    pub fn swap_tiles(
        &mut self,
        remove: &[NavTileKey],
        add: Vec<Arc<NavTile>>,
    ) -> Result<Vec<Arc<NavTile>>, NavError> {
        for (at, key) in remove.iter().enumerate() {
            if !self.index.contains_key(key) || remove[..at].contains(key) {
                return Err(NavError::UnknownTile(*key));
            }
        }
        for (at, tile) in add.iter().enumerate() {
            let key = tile.key();
            let stays = self.index.contains_key(&key) && !remove.contains(&key);
            if stays || add[..at].iter().any(|other| other.key() == key) {
                return Err(NavError::DuplicateTile(key));
            }
        }
        let free = self.slots.iter().filter(|s| s.tile.is_none()).count() + remove.len();
        if self.slots.len() + add.len().saturating_sub(free) > 1 << 24 {
            return Err(NavError::TooLarge("2^24 tiles".into()));
        }
        let new_links: usize = add.iter().map(|t| t.links.len()).sum();
        self.reserve_link_ids(new_links)?;
        let mut removed = Vec::with_capacity(remove.len());
        let mut gone = Vec::with_capacity(remove.len());
        for key in remove {
            let Some(slot) = self.index.remove(key) else {
                continue;
            };
            let s = &mut self.slots[slot as usize];
            if let Some(old) = s.tile.take() {
                removed.push(old);
            }
            s.conns.clear();
            s.components.clear();
            gone.push(slot);
        }
        if !gone.is_empty() {
            for other in &mut self.slots {
                for conns in &mut other.conns {
                    conns.retain(|c| !gone.contains(&c.to.tile_slot()));
                }
            }
            // A removed tile's baked links leave the mesh, so what it stores and what
            // `refresh` walks follow the loaded tiles, not the session's history.
            self.links
                .retain(|_, entry| !entry.owner.is_some_and(|owner| remove.contains(&owner)));
        }
        for tile in add {
            self.insert_tile(tile);
        }
        self.refresh();
        Ok(removed)
    }

    /// Puts a checked tile into a free slot and stitches it to the loaded tiles beside it.
    fn insert_tile(&mut self, tile: Arc<NavTile>) {
        let key = tile.key();
        let slot = match self.slots.iter().position(|s| s.tile.is_none()) {
            Some(i) => i,
            None => {
                self.slots.push(Slot::default());
                self.slots.len() - 1
            }
        };
        let s = &mut self.slots[slot];
        s.generation = s.generation.wrapping_add(1);
        s.conns = vec![Vec::new(); tile.polys.len()];
        s.components = vec![0; tile.polys.len()];
        s.tile = Some(tile.clone());
        self.index.insert(key, slot as u32);
        self.connect_internal(slot);
        for side in 0..4u8 {
            if let Some(&other) = self.index.get(&neighbour_key(key, side)) {
                self.stitch(slot, other as usize, side);
            }
        }
        for link in &tile.links {
            let id = self.take_link_id();
            self.links.insert(
                id,
                LinkEntry {
                    link: link.clone(),
                    layer: key.layer,
                    owner: Some(key),
                    ends: None,
                },
            );
        }
    }

    /// Refuses when `count` more links would run past the last id: ids are never reused.
    fn reserve_link_ids(&self, count: usize) -> Result<(), NavError> {
        if u64::from(self.next_link) + count as u64 > u64::from(u32::MAX) {
            return Err(NavError::TooLarge("2^32 link ids in one mesh".into()));
        }
        Ok(())
    }

    fn take_link_id(&mut self) -> LinkId {
        let id = LinkId(self.next_link);
        self.next_link += 1;
        id
    }

    /// Links registered now: the baked links of loaded tiles and the runtime links. What the
    /// mesh stores and what each refresh walks.
    pub fn link_count(&self) -> usize {
        self.links.len()
    }

    /// Swaps in a rebuilt tile in one step: the old one (if loaded) is removed and handles into
    /// it go stale.
    pub fn replace_tile(&mut self, tile: Arc<NavTile>) -> Result<(), NavError> {
        if self.index.contains_key(&tile.key()) {
            self.remove_tile(tile.key())?;
        }
        self.add_tile(tile)
    }

    /// The slot the tile at `key` is in, while it is loaded.
    pub(crate) fn slot_of(&self, key: NavTileKey) -> Option<u32> {
        self.index.get(&key).copied()
    }

    pub fn tile(&self, key: NavTileKey) -> Option<&NavTile> {
        let slot = *self.index.get(&key)?;
        self.slots.get(slot as usize)?.tile.as_deref()
    }

    /// Loaded tiles in slot order.
    pub fn tiles(&self) -> impl Iterator<Item = &NavTile> {
        self.slots.iter().filter_map(|s| s.tile.as_deref())
    }

    /// Number of polygons over every loaded tile.
    pub fn poly_count(&self) -> usize {
        self.tiles().map(|t| t.polys.len()).sum()
    }

    pub(crate) fn tiles_in(&self, layer: NavLayer) -> impl Iterator<Item = (u32, u16, &NavTile)> {
        self.slots.iter().enumerate().filter_map(move |(i, s)| {
            s.tile
                .as_deref()
                .filter(|t| t.key().layer == layer)
                .map(|t| (i as u32, s.generation, t))
        })
    }

    pub(crate) fn resolve_slot(&self, poly: PolyRef) -> Option<(&Slot, &NavTile, usize)> {
        let slot = self.slots.get(poly.tile_slot() as usize)?;
        if slot.generation != poly.generation() {
            return None;
        }
        let tile = slot.tile.as_deref()?;
        let p = usize::from(poly.poly());
        if tile.key().layer != poly.layer() || p >= tile.polys.len() {
            return None;
        }
        Some((slot, tile, p))
    }

    /// The tile and polygon a handle names, if it is still live.
    pub fn resolve(&self, poly: PolyRef) -> Option<(&NavTile, &NavPoly)> {
        let (_, tile, p) = self.resolve_slot(poly)?;
        Some((tile, &tile.polys[p]))
    }

    /// True while the handle names a live polygon.
    pub fn is_valid(&self, poly: PolyRef) -> bool {
        self.resolve_slot(poly).is_some()
    }

    pub(crate) fn conns(&self, poly: PolyRef) -> &[Conn] {
        self.resolve_slot(poly)
            .map_or(&[][..], |(slot, _, p)| slot.conns[p].as_slice())
    }

    /// Polygons reachable in one step from `poly`, through portals and links.
    pub fn neighbours(&self, poly: PolyRef) -> Vec<PolyRef> {
        self.conns(poly).iter().map(|c| c.to).collect()
    }

    /// False when the polygons are in different connected components or either is stale.
    /// Links count whatever their gates say, so a shut door does not make a room unreachable.
    pub fn may_reach(&self, a: PolyRef, b: PolyRef) -> bool {
        match (self.resolve_slot(a), self.resolve_slot(b)) {
            (Some((sa, _, pa)), Some((sb, _, pb))) => sa.components[pa] == sb.components[pb],
            _ => false,
        }
    }

    /// The polygon's area, or [`AreaId::NULL`] for a stale handle.
    pub fn area_at(&self, poly: PolyRef) -> AreaId {
        self.resolve(poly).map_or(AreaId::NULL, |(_, p)| p.area)
    }

    /// Registers a runtime link on `layer`. It connects whenever the polygons at both ends are
    /// loaded.
    pub fn add_link(&mut self, layer: NavLayer, link: NavLink) -> Result<LinkId, NavError> {
        link.validate()?;
        self.reserve_link_ids(1)?;
        let id = self.take_link_id();
        self.links.insert(
            id,
            LinkEntry {
                link,
                layer,
                owner: None,
                ends: None,
            },
        );
        self.refresh();
        Ok(id)
    }

    /// Removes a runtime link. Links baked into a tile go with their tile.
    pub fn remove_link(&mut self, id: LinkId) -> Result<(), NavError> {
        if !self.links.get(&id).is_some_and(|e| e.owner.is_none()) {
            return Err(NavError::UnknownLink(id));
        }
        self.links.remove(&id);
        self.refresh();
        Ok(())
    }

    /// A live link.
    pub fn link(&self, id: LinkId) -> Option<&NavLink> {
        self.links.get(&id).map(|e| &e.link)
    }

    /// The polygons and snapped points a live link joins, when both ends are loaded.
    pub fn link_ends(&self, id: LinkId) -> Option<(PolyRef, WorldPos, PolyRef, WorldPos)> {
        self.links.get(&id).and_then(|e| e.ends)
    }

    /// Every live link with its id and whether both ends are on the mesh.
    pub fn links(&self) -> impl Iterator<Item = (LinkId, &NavLink, bool)> {
        self.links
            .iter()
            .map(|(id, e)| (*id, &e.link, e.ends.is_some()))
    }

    /// Opens or shuts a gate. Gates start open.
    pub fn set_gate_open(&mut self, gate: GateId, open: bool) {
        self.gates.insert(gate, open);
        self.version += 1;
    }

    pub fn gate_open(&self, gate: GateId) -> bool {
        self.gates.get(&gate).copied().unwrap_or(true)
    }

    /// True when `filter` allows the link and its gate is open.
    pub fn link_passable(&self, id: LinkId, filter: &QueryFilter) -> bool {
        self.link(id).is_some_and(|l| {
            filter.passes_link(l.kind)
                && filter.passes(l.area)
                && l.gate.is_none_or(|g| self.gate_open(g))
        })
    }

    fn connect_internal(&mut self, slot: usize) {
        let Some(tile) = self.slots[slot].tile.clone() else {
            return;
        };
        let generation = self.slots[slot].generation;
        let layer = tile.key().layer;
        for (p, poly) in tile.polys.iter().enumerate() {
            let n = usize::from(poly.vert_count);
            for e in 0..n {
                if let EdgeNeighbour::Internal(q) = poly.neighbour(e) {
                    let a = v3(tile.verts[usize::from(poly.verts[e])]);
                    let b = v3(tile.verts[usize::from(poly.verts[(e + 1) % n])]);
                    self.slots[slot].conns[p].push(Conn {
                        to: PolyRef::new(slot as u32, generation, q, layer),
                        edge: e as u8,
                        a,
                        b,
                        link: None,
                    });
                }
            }
        }
    }

    /// Connects the border polygons of tile `a` on `side` with tile `b`'s on the other side.
    fn stitch(&mut self, a: usize, b: usize, side: u8) {
        let (Some(ta), Some(tb)) = (self.slots[a].tile.clone(), self.slots[b].tile.clone()) else {
            return;
        };
        let (ga, gb) = (self.slots[a].generation, self.slots[b].generation);
        let layer = ta.key().layer;
        let off = tb.origin().relative_to(ta.origin());
        let tol = ta.agent.max_step_m.max(tb.agent.max_step_m).max(0.1) + 0.1;
        let along_z = side == 0 || side == 2;
        let edges = |t: &NavTile, want: u8, shift: Vec3| {
            let mut out = Vec::new();
            for (p, poly) in t.polys.iter().enumerate() {
                let n = usize::from(poly.vert_count);
                for e in 0..n {
                    if poly.neighbour(e) == EdgeNeighbour::External(want) {
                        let va = v3(t.verts[usize::from(poly.verts[e])]) + shift;
                        let vb = v3(t.verts[usize::from(poly.verts[(e + 1) % n])]) + shift;
                        out.push((p as u16, e as u8, va, vb));
                    }
                }
            }
            out
        };
        let ea = edges(&ta, side, Vec3::ZERO);
        let eb = edges(&tb, opposite(side), off);
        let axis = |v: Vec3| if along_z { v.z } else { v.x };
        let across = |v: Vec3| if along_z { v.x } else { v.z };
        let height = |p: Vec3, q: Vec3, at: f32| {
            let (pa, qa) = (axis(p), axis(q));
            let t = if (qa - pa).abs() > 1e-6 {
                ((at - pa) / (qa - pa)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.y + (q.y - p.y) * t
        };
        let point = |at: f32, line: f32, y: f32| {
            if along_z {
                Vec3::new(line, y, at)
            } else {
                Vec3::new(at, y, line)
            }
        };
        for &(pa, eda, a0, a1) in &ea {
            for &(pb, edb, b0, b1) in &eb {
                if (across(a0) - across(b0)).abs() > 0.01 {
                    continue;
                }
                let lo = axis(a0).min(axis(a1)).max(axis(b0).min(axis(b1)));
                let hi = axis(a0).max(axis(a1)).min(axis(b0).max(axis(b1)));
                if hi - lo < 0.01 {
                    continue;
                }
                let (ya_lo, ya_hi) = (height(a0, a1, lo), height(a0, a1, hi));
                let (yb_lo, yb_hi) = (height(b0, b1, lo), height(b0, b1, hi));
                if (ya_lo - yb_lo).abs() > tol || (ya_hi - yb_hi).abs() > tol {
                    continue;
                }
                let line = across(a0);
                let p_lo = point(lo, line, (ya_lo + yb_lo) * 0.5);
                let p_hi = point(hi, line, (ya_hi + yb_hi) * 0.5);
                self.slots[a].conns[usize::from(pa)].push(Conn {
                    to: PolyRef::new(b as u32, gb, pb, layer),
                    edge: eda,
                    a: p_lo,
                    b: p_hi,
                    link: None,
                });
                self.slots[b].conns[usize::from(pb)].push(Conn {
                    to: PolyRef::new(a as u32, ga, pa, layer),
                    edge: edb,
                    a: p_lo - off,
                    b: p_hi - off,
                    link: None,
                });
            }
        }
    }

    /// Re-resolves links, rebuilds their connections and recomputes components.
    fn refresh(&mut self) {
        self.version += 1;
        for slot in &mut self.slots {
            for conns in &mut slot.conns {
                conns.retain(|c| c.link.is_none());
            }
        }
        let filter = QueryFilter::default();
        let mut resolved = Vec::with_capacity(self.links.len());
        for (id, entry) in &self.links {
            let r = entry.link.radius_m;
            let ext = Vec3::new(r, r.max(1.5), r);
            let start = self.nearest_poly(entry.layer, entry.link.start, ext, &filter);
            let end = self.nearest_poly(entry.layer, entry.link.end, ext, &filter);
            resolved.push((
                *id,
                match (start, end) {
                    (Some((sp, s)), Some((ep, e))) => Some((sp, s, ep, e)),
                    _ => None,
                },
            ));
        }
        for (id, ends) in resolved {
            let Some(entry) = self.links.get_mut(&id) else {
                continue;
            };
            entry.ends = ends;
            let bidirectional = entry.link.bidirectional;
            let Some((sp, s, ep, e)) = ends else {
                continue;
            };
            self.push_link_conn(sp, s, ep, id, false);
            if bidirectional {
                self.push_link_conn(ep, e, sp, id, true);
            }
        }
        self.compute_components();
    }

    fn push_link_conn(&mut self, from: PolyRef, at: WorldPos, to: PolyRef, id: LinkId, rev: bool) {
        let slot = from.tile_slot() as usize;
        let Some(tile) = self.slots[slot].tile.clone() else {
            return;
        };
        let p = tile.local(at);
        if let Some(conns) = self.slots[slot].conns.get_mut(usize::from(from.poly())) {
            conns.push(Conn {
                to,
                edge: u8::MAX,
                a: p,
                b: p,
                link: Some((id, rev)),
            });
        }
    }

    fn compute_components(&mut self) {
        let mut offsets = Vec::with_capacity(self.slots.len());
        let mut total = 0usize;
        for s in &self.slots {
            offsets.push(total);
            total += s.conns.len();
        }
        let mut parent: Vec<u32> = (0..total as u32).collect();
        fn root(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                parent[i as usize] = parent[parent[i as usize] as usize];
                i = parent[i as usize];
            }
            i
        }
        for (si, s) in self.slots.iter().enumerate() {
            for (p, conns) in s.conns.iter().enumerate() {
                for c in conns {
                    let ts = c.to.tile_slot() as usize;
                    if ts >= self.slots.len() || self.slots[ts].tile.is_none() {
                        continue;
                    }
                    let a = root(&mut parent, (offsets[si] + p) as u32);
                    let b = root(&mut parent, (offsets[ts] + usize::from(c.to.poly())) as u32);
                    if a != b {
                        parent[a.max(b) as usize] = a.min(b);
                    }
                }
            }
        }
        for (si, s) in self.slots.iter_mut().enumerate() {
            let n = s.conns.len();
            s.components = (0..n)
                .map(|p| root(&mut parent, (offsets[si] + p) as u32))
                .collect();
        }
    }

    /// Number of connected components on `layer`.
    pub fn component_count(&self, layer: NavLayer) -> usize {
        let mut roots: Vec<u32> = self
            .slots
            .iter()
            .filter(|s| s.tile.as_ref().is_some_and(|t| t.key().layer == layer))
            .flat_map(|s| s.components.iter().copied())
            .collect();
        roots.sort_unstable();
        roots.dedup();
        roots.len()
    }

    /// Saves every tile as `.mnav` bytes. Runtime links and gate states are not saved.
    pub fn to_bytes(&self) -> Vec<u8> {
        let tiles: Vec<&NavTile> = self.tiles().collect();
        crate::format::write_mesh(&tiles)
    }

    /// Loads `.mnav` bytes. Refuses bad magic, old or newer versions and inconsistent data.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NavError> {
        let mut mesh = Self::new();
        for tile in crate::format::read_mesh(bytes)? {
            mesh.add_tile(Arc::new(tile))?;
        }
        Ok(mesh)
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), NavError> {
        std::fs::write(path, self.to_bytes()).map_err(|e| NavError::Io(e.to_string()))
    }

    pub fn load(path: &std::path::Path) -> Result<Self, NavError> {
        let bytes = std::fs::read(path).map_err(|e| NavError::Io(e.to_string()))?;
        Self::from_bytes(&bytes)
    }
}
