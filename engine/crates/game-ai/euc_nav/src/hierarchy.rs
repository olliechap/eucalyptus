//! Hierarchical pathfinding (NAV-08): an HPA*-style cluster graph over the loaded tiles, in two
//! levels, with windowed refinement into polygon corridors.
//!
//! **Level 1.** Each tile's polygons fall into clusters: the connected components under the
//! hierarchy's filter. Where a tile meets a neighbour, the crossings (stitched polygon pairs)
//! between the same two clusters that touch end to end form a run; a run up to
//! [`PORTAL_RUN_SPLIT_M`] long gets one portal node at its middle crossing, a longer one three
//! (first, middle, last). A portal node is shared by both tiles and sits at its crossing's
//! midpoint, where path.rs's cost model charges nothing for the step across. An off-mesh link
//! whose ends are in different tiles gets a node at each end and a directed edge between them
//! that costs what the polygon search charges. Inside a tile, every pair of a cluster's nodes is
//! joined by the exact directed cost of the polygon search restricted to the tile.
//!
//! **Level 2.** Tiles group into cells of [`HierarchyConfig::cell_tiles`] a side (by
//! `div_euclid` of the tile key). The level-1 nodes whose crossing or link joins two cells are
//! the level-2 nodes, joined inside a cell by the cheapest level-1 route restricted to the cell.
//!
//! **Queries.** [`HierarchicalQuery::plan`] snaps both ends, runs the plain polygon search when
//! the tiles are the same or neighbours, and otherwise searches level 1 (straight distance under
//! [`HierarchyConfig::level2_min_m`]) or level 2, expands the route to level-1 nodes and refines
//! the first window: the polygon search restricted to the next
//! [`HierarchyConfig::window_tiles`] route nodes' tiles and their neighbours.
//! [`HierarchicalQuery::refine_next`] refines the next window, so a mover has its first
//! segment at once. Refining window by window gives the same path as refining them all in turn.
//!
//! **Keeping up.** [`NavHierarchy`] is a value the caller owns, built for one layer and one
//! filter; [`NavHierarchy::sync`] rebuilds only the tiles that changed (added, removed, swapped,
//! or whose links or gates changed), their edge neighbours and the cells they are in. A query on
//! a hierarchy older than the mesh runs the plain search instead. Ruling:
//! `reviews/p5/nav08-ruling.md`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use euc_math::WorldPos;

use crate::path::Search;
use crate::{
    CorridorStep, NavLayer, NavMesh, NavTileKey, PathCorridor, PathFailure, PathGoal, PolyRef,
    QueryFilter,
};

/// A run of crossings longer than this gets three portal nodes instead of one.
pub const PORTAL_RUN_SPLIT_M: f32 = 8.0;

/// Crossings this close end to end are one run.
const RUN_GAP_M: f32 = 0.05;

/// How the hierarchy is built and queried.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HierarchyConfig {
    /// Tiles per level-2 cell side (structural: a streamed world passes its cell's tiles).
    pub cell_tiles: u32,
    /// `nav.hierarchy_level2_min_m`: straight distance from which a query searches level 2.
    pub level2_min_m: f32,
    /// `nav.hierarchy_window_tiles`: route nodes one refinement window covers.
    pub window_tiles: u32,
    /// Run the plain polygon search when the start and goal tiles are the same or neighbours.
    /// Tests turn it off to force the hierarchy.
    pub flat_when_adjacent: bool,
}

impl Default for HierarchyConfig {
    fn default() -> Self {
        Self {
            cell_tiles: 4,
            level2_min_m: 512.0,
            window_tiles: 4,
            flat_when_adjacent: true,
        }
    }
}

/// A node, named by what it is rather than by tile slots, so the same mesh gives the same keys
/// whatever order its tiles came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HierarchyNodeKey {
    /// A crossing between two tiles' polygons: `(tile, polygon, edge)` on each side, the lower
    /// tile first, and the crossing's midpoint in millimetres on x and z.
    Crossing {
        a: (NavTileKey, u16, u8),
        b: (NavTileKey, u16, u8),
        mid_mm: (i64, i64),
    },
    /// One end of an off-mesh link between tiles, named by the link's end points (bits).
    LinkEnd {
        start: [u64; 3],
        end: [u64; 3],
        at_end: bool,
    },
}

/// What a sync rebuilt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HierarchySyncStats {
    pub tiles_rebuilt: usize,
    pub cells_rebuilt: usize,
}

type CellKey = (i32, i32, u8);

/// A cost and the level-1 nodes of a route through a cell, each with the tile it leaves by.
type CellRoute = (f32, Vec<(u32, Option<NavTileKey>)>);

#[derive(Clone, Debug)]
struct NodeInfo {
    pos: WorldPos,
    /// The polygon on each side, by tile; one side for a link end.
    sides: Vec<(NavTileKey, PolyRef)>,
    /// A link end the link can be taken from.
    exit: bool,
}

/// One end of a link, as a tile's signature records it.
type LinkSig = (u32, u64, u64, bool);

#[derive(Clone, Debug, Default)]
struct TileEntry {
    slot: u32,
    generation: u16,
    links: Vec<LinkSig>,
    /// Cluster per polygon; `u32::MAX` for a polygon the filter refuses.
    clusters: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeVia {
    Tile(NavTileKey),
    Link,
    /// A level-2 edge inside a cell: the index of its level-1 path.
    Cell(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    to: u32,
    cost: f32,
    via: EdgeVia,
}

#[derive(Clone, Debug, Default)]
struct Graph {
    pos: Vec<WorldPos>,
    out: Vec<Vec<Edge>>,
}

impl Graph {
    fn len(&self) -> usize {
        self.pos.len()
    }
}

/// A cell edge: from, to, cost, and the level-1 nodes between (exclusive).
type CellEdge = (
    HierarchyNodeKey,
    HierarchyNodeKey,
    f32,
    Vec<HierarchyNodeKey>,
);

/// The cluster graph of one layer under one filter.
#[derive(Clone, Debug)]
pub struct NavHierarchy {
    layer: NavLayer,
    filter: QueryFilter,
    config: HierarchyConfig,
    version: Option<u64>,
    tiles: BTreeMap<NavTileKey, TileEntry>,
    /// Portal nodes per border, keyed by the lower and higher tile.
    borders: BTreeMap<(NavTileKey, NavTileKey), Vec<(HierarchyNodeKey, NodeInfo)>>,
    /// Link-end nodes, recomputed every sync.
    link_nodes: BTreeMap<HierarchyNodeKey, NodeInfo>,
    /// Link edges `(from, to, cost)`.
    link_edges: Vec<(HierarchyNodeKey, HierarchyNodeKey, f32)>,
    /// Intra-cluster edges per tile.
    tile_edges: BTreeMap<NavTileKey, Vec<(HierarchyNodeKey, HierarchyNodeKey, f32)>>,
    /// Level-2 edges per cell.
    cell_edges: BTreeMap<CellKey, Vec<CellEdge>>,
    // Compiled level 1.
    keys: Vec<HierarchyNodeKey>,
    infos: Vec<NodeInfo>,
    l1: Graph,
    tile_nodes: BTreeMap<NavTileKey, Vec<u32>>,
    // Compiled level 2.
    l2_of: Vec<u32>,
    l1_of: Vec<u32>,
    l2: Graph,
    cell_nodes: BTreeMap<CellKey, Vec<u32>>,
    l2_paths: Vec<Vec<u32>>,
}

fn key_bits(p: WorldPos) -> [u64; 3] {
    [p.0.x.to_bits(), p.0.y.to_bits(), p.0.z.to_bits()]
}

fn dist(a: WorldPos, b: WorldPos) -> f32 {
    a.relative_to(b).length()
}

fn neighbours4(key: NavTileKey) -> [NavTileKey; 4] {
    let at = |dx: i32, dz: i32| NavTileKey {
        x: key.x.wrapping_add(dx),
        z: key.z.wrapping_add(dz),
        layer: key.layer,
    };
    [at(-1, 0), at(1, 0), at(0, -1), at(0, 1)]
}

fn neighbours9(key: NavTileKey) -> impl Iterator<Item = NavTileKey> {
    (-1..=1).flat_map(move |dz| {
        (-1..=1).map(move |dx| NavTileKey {
            x: key.x.wrapping_add(dx),
            z: key.z.wrapping_add(dz),
            layer: key.layer,
        })
    })
}

impl NavHierarchy {
    /// An empty hierarchy for `layer` under `filter`; [`NavHierarchy::sync`] fills it.
    pub fn new(layer: NavLayer, filter: QueryFilter, config: HierarchyConfig) -> Self {
        Self {
            layer,
            filter,
            config: HierarchyConfig {
                cell_tiles: config.cell_tiles.max(1),
                window_tiles: config.window_tiles.max(1),
                ..config
            },
            version: None,
            tiles: BTreeMap::new(),
            borders: BTreeMap::new(),
            link_nodes: BTreeMap::new(),
            link_edges: Vec::new(),
            tile_edges: BTreeMap::new(),
            cell_edges: BTreeMap::new(),
            keys: Vec::new(),
            infos: Vec::new(),
            l1: Graph::default(),
            tile_nodes: BTreeMap::new(),
            l2_of: Vec::new(),
            l1_of: Vec::new(),
            l2: Graph::default(),
            cell_nodes: BTreeMap::new(),
            l2_paths: Vec::new(),
        }
    }

    /// A hierarchy built from the mesh's tiles on `layer`.
    pub fn build(
        mesh: &NavMesh,
        layer: NavLayer,
        filter: QueryFilter,
        config: HierarchyConfig,
    ) -> Self {
        let mut h = Self::new(layer, filter, config);
        h.sync(mesh);
        h
    }

    pub fn layer(&self) -> NavLayer {
        self.layer
    }

    pub fn filter(&self) -> &QueryFilter {
        &self.filter
    }

    pub fn config(&self) -> &HierarchyConfig {
        &self.config
    }

    /// Changes the query settings (the threshold and the window); the graph is unchanged.
    pub fn set_query_config(
        &mut self,
        level2_min_m: f32,
        window_tiles: u32,
        flat_when_adjacent: bool,
    ) {
        self.config.level2_min_m = level2_min_m;
        self.config.window_tiles = window_tiles.max(1);
        self.config.flat_when_adjacent = flat_when_adjacent;
    }

    /// True when the hierarchy matches the mesh as it is now.
    pub fn is_current(&self, mesh: &NavMesh) -> bool {
        self.version == Some(mesh.version())
    }

    /// Level-1 nodes, level-1 edges, level-2 nodes and level-2 edges.
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.l1.len(),
            self.l1.out.iter().map(Vec::len).sum(),
            self.l2.len(),
            self.l2.out.iter().map(Vec::len).sum(),
        )
    }

    /// Roughly what the hierarchy holds on the heap, in bytes.
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let info = size_of::<NodeInfo>() + 2 * size_of::<(NavTileKey, PolyRef)>();
        let edge = size_of::<Edge>();
        let tile = self
            .tiles
            .values()
            .map(|t| size_of::<TileEntry>() + t.clusters.len() * 4 + t.links.len() * 24)
            .sum::<usize>();
        let borders: usize = self
            .borders
            .values()
            .map(|v| v.len() * (size_of::<HierarchyNodeKey>() + info))
            .sum();
        let edges = |n: usize| n * (2 * size_of::<HierarchyNodeKey>() + 4);
        let tile_edges: usize = self.tile_edges.values().map(|v| edges(v.len())).sum();
        let cell_edges: usize = self
            .cell_edges
            .values()
            .flat_map(|v| v.iter())
            .map(|e| edges(1) + e.3.len() * size_of::<HierarchyNodeKey>())
            .sum();
        let compiled = self.keys.len() * (size_of::<HierarchyNodeKey>() + info + 8 + 12)
            + (self.l1.out.iter().map(Vec::len).sum::<usize>()
                + self.l2.out.iter().map(Vec::len).sum::<usize>())
                * edge
            + self.l2_paths.iter().map(|p| p.len() * 4).sum::<usize>();
        tile + borders + tile_edges + cell_edges + compiled
    }

    fn cell_of(&self, key: NavTileKey) -> CellKey {
        let c = self.config.cell_tiles as i32;
        (key.x.div_euclid(c), key.z.div_euclid(c), key.layer.0)
    }

    /// Brings the hierarchy up to the mesh: rebuilds the tiles that were added, removed or
    /// swapped or whose links or gates changed, their edge neighbours, and the cells they are in.
    pub fn sync(&mut self, mesh: &NavMesh) -> HierarchySyncStats {
        if self.is_current(mesh) {
            return HierarchySyncStats::default();
        }
        let layer = self.layer;
        let mut current: BTreeMap<NavTileKey, (u32, u16)> = BTreeMap::new();
        for (slot, generation, tile) in mesh.tiles_in(layer) {
            current.insert(tile.key(), (slot, generation));
        }
        // Each tile's links: id, both end polygons and whether the filter may take it.
        let mut sigs: BTreeMap<NavTileKey, Vec<LinkSig>> = BTreeMap::new();
        for (id, _, both) in mesh.links() {
            if !both {
                continue;
            }
            let Some((sp, _, ep, _)) = mesh.link_ends(id) else {
                continue;
            };
            if sp.layer() != layer {
                continue;
            }
            let passable = mesh.link_passable(id, &self.filter);
            let sig = (id.0, sp.to_bits(), ep.to_bits(), passable);
            for p in [sp, ep] {
                if let Some((tile, _)) = mesh.resolve(p) {
                    let list = sigs.entry(tile.key()).or_default();
                    if !list.contains(&sig) {
                        list.push(sig);
                    }
                }
            }
        }
        for list in sigs.values_mut() {
            list.sort_unstable();
        }
        let mut dirty: BTreeSet<NavTileKey> = BTreeSet::new();
        let mut gone: Vec<NavTileKey> = Vec::new();
        for (key, entry) in &self.tiles {
            match current.get(key) {
                None => gone.push(*key),
                Some(&(slot, generation)) => {
                    let links = sigs.get(key).map_or(&[][..], Vec::as_slice);
                    if slot != entry.slot || generation != entry.generation {
                        dirty.insert(*key);
                        dirty.extend(neighbours4(*key));
                    } else if entry.links.as_slice() != links {
                        dirty.insert(*key);
                    }
                }
            }
        }
        for key in current.keys() {
            if !self.tiles.contains_key(key) {
                dirty.insert(*key);
                dirty.extend(neighbours4(*key));
            }
        }
        for key in &gone {
            dirty.extend(neighbours4(*key));
            self.tiles.remove(key);
            self.tile_edges.remove(key);
        }
        dirty.retain(|k| current.contains_key(k));
        // Borders that touch a gone or dirty tile are recomputed.
        self.borders.retain(|(a, b), _| {
            !gone.contains(a) && !gone.contains(b) && !dirty.contains(a) && !dirty.contains(b)
        });

        // Clusters for the dirty tiles.
        for key in &dirty {
            let (slot, generation) = current[key];
            let clusters = self.clusters(mesh, *key);
            self.tiles.insert(
                *key,
                TileEntry {
                    slot,
                    generation,
                    links: sigs.get(key).cloned().unwrap_or_default(),
                    clusters,
                },
            );
        }
        // Borders of the dirty tiles.
        let mut pairs: BTreeSet<(NavTileKey, NavTileKey)> = BTreeSet::new();
        for key in &dirty {
            for n in neighbours4(*key) {
                if current.contains_key(&n) {
                    pairs.insert(if *key < n { (*key, n) } else { (n, *key) });
                }
            }
        }
        for (a, b) in pairs {
            let nodes = self.border_nodes(mesh, a, b);
            if nodes.is_empty() {
                self.borders.remove(&(a, b));
            } else {
                self.borders.insert((a, b), nodes);
            }
        }
        self.link_nodes_and_edges(mesh);
        // Intra-cluster edges of the dirty tiles.
        let mut search = Search::empty();
        for key in &dirty {
            let edges = self.tile_edges_of(mesh, *key, &mut search);
            self.tile_edges.insert(*key, edges);
        }
        self.compile_l1();
        // Level 2.
        let mut dirty_cells: BTreeSet<CellKey> = dirty.iter().map(|k| self.cell_of(*k)).collect();
        dirty_cells.extend(gone.iter().map(|k| self.cell_of(*k)));
        for cell in &dirty_cells {
            self.cell_edges.remove(cell);
        }
        let mut astar = AStar::default();
        for cell in &dirty_cells {
            let edges = self.cell_edges_of(*cell, &mut astar);
            if !edges.is_empty() {
                self.cell_edges.insert(*cell, edges);
            }
        }
        self.compile_l2();
        self.version = Some(mesh.version());
        HierarchySyncStats {
            tiles_rebuilt: dirty.len(),
            cells_rebuilt: dirty_cells.len(),
        }
    }

    fn passes(&self, mesh: &NavMesh, poly: PolyRef) -> bool {
        mesh.resolve(poly)
            .is_some_and(|(_, p)| self.filter.passes(p.area))
    }

    fn clusters(&self, mesh: &NavMesh, key: NavTileKey) -> Vec<u32> {
        let Some(slot) = mesh.slot_of(key) else {
            return Vec::new();
        };
        let Some(tile) = mesh.tile(key) else {
            return Vec::new();
        };
        let n = tile.polys.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        fn find(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                let up = parent[parent[i as usize] as usize];
                parent[i as usize] = up;
                i = up;
            }
            i
        }
        let ok: Vec<bool> = tile
            .polys
            .iter()
            .map(|p| self.filter.passes(p.area))
            .collect();
        let generation = mesh.slots[slot as usize].generation;
        for p in 0..n {
            if !ok[p] {
                continue;
            }
            let me = PolyRef::new(slot, generation, p as u16, key.layer);
            for c in mesh.conns(me) {
                if c.to.tile_slot() != slot {
                    continue;
                }
                let q = usize::from(c.to.poly());
                if q >= n || !ok[q] {
                    continue;
                }
                if let Some((id, _)) = c.link
                    && !mesh.link_passable(id, &self.filter)
                {
                    continue;
                }
                let (ra, rb) = (find(&mut parent, p as u32), find(&mut parent, q as u32));
                if ra != rb {
                    let (lo, hi) = (ra.min(rb), ra.max(rb));
                    parent[hi as usize] = lo;
                }
            }
        }
        // Number clusters by their lowest polygon.
        let mut ids = vec![u32::MAX; n];
        let mut next = 0u32;
        let mut out = vec![u32::MAX; n];
        for p in 0..n {
            if !ok[p] {
                continue;
            }
            let r = find(&mut parent, p as u32) as usize;
            if ids[r] == u32::MAX {
                ids[r] = next;
                next += 1;
            }
            out[p] = ids[r];
        }
        out
    }

    /// The portal nodes on the border between tiles `a < b`.
    fn border_nodes(
        &self,
        mesh: &NavMesh,
        a: NavTileKey,
        b: NavTileKey,
    ) -> Vec<(HierarchyNodeKey, NodeInfo)> {
        let (Some(sa), Some(sb)) = (mesh.slot_of(a), mesh.slot_of(b)) else {
            return Vec::new();
        };
        let (Some(ta), Some(ea), Some(eb)) = (mesh.tile(a), self.tiles.get(&a), self.tiles.get(&b))
        else {
            return Vec::new();
        };
        let ga = mesh.slots[sa as usize].generation;
        let along_z = a.x != b.x;
        struct Crossing {
            lo: f32,
            hi: f32,
            cluster: (u32, u32),
            key: HierarchyNodeKey,
            info: NodeInfo,
        }
        let mut crossings: Vec<Crossing> = Vec::new();
        for (p, _) in ta.polys.iter().enumerate() {
            let ca = ea.clusters.get(p).copied().unwrap_or(u32::MAX);
            if ca == u32::MAX {
                continue;
            }
            let me = PolyRef::new(sa, ga, p as u16, a.layer);
            for c in mesh.conns(me) {
                if c.link.is_some() || c.to.tile_slot() != sb {
                    continue;
                }
                let q = usize::from(c.to.poly());
                let cb = eb.clusters.get(q).copied().unwrap_or(u32::MAX);
                if cb == u32::MAX {
                    continue;
                }
                // The edge on b's side: its conn back to this polygon over the same segment.
                let back = mesh
                    .conns(c.to)
                    .iter()
                    .find(|r| r.to == me && r.link.is_none())
                    .map_or(u8::MAX, |r| r.edge);
                let wa = ta.origin().offset(c.a);
                let wb = ta.origin().offset(c.b);
                let mid = ta.origin().offset((c.a + c.b) * 0.5);
                let axis = |w: WorldPos| if along_z { w.0.z } else { w.0.x } as f32;
                let (lo, hi) = (axis(wa).min(axis(wb)), axis(wa).max(axis(wb)));
                let key = HierarchyNodeKey::Crossing {
                    a: (a, p as u16, c.edge),
                    b: (b, q as u16, back),
                    mid_mm: (
                        (mid.0.x * 1000.0).round() as i64,
                        (mid.0.z * 1000.0).round() as i64,
                    ),
                };
                crossings.push(Crossing {
                    lo,
                    hi,
                    cluster: (ca, cb),
                    key,
                    info: NodeInfo {
                        pos: mid,
                        sides: vec![(a, me), (b, c.to)],
                        exit: true,
                    },
                });
            }
        }
        crossings.sort_by(|x, y| {
            x.cluster
                .cmp(&y.cluster)
                .then(x.lo.total_cmp(&y.lo))
                .then(x.key.cmp(&y.key))
        });
        let mut out = Vec::new();
        let mut i = 0;
        while i < crossings.len() {
            let mut j = i + 1;
            while j < crossings.len()
                && crossings[j].cluster == crossings[i].cluster
                && crossings[j].lo <= crossings[j - 1].hi + RUN_GAP_M
            {
                j += 1;
            }
            let run = &crossings[i..j];
            let len = run.iter().map(|c| c.hi).fold(f32::MIN, f32::max) - run[0].lo;
            let mut pick = vec![run.len() / 2];
            if len > PORTAL_RUN_SPLIT_M {
                pick = vec![0, run.len() / 2, run.len() - 1];
                pick.dedup();
            }
            for k in pick {
                out.push((run[k].key, run[k].info.clone()));
            }
            i = j;
        }
        out.sort_by_key(|x| x.0);
        out
    }

    fn link_nodes_and_edges(&mut self, mesh: &NavMesh) {
        self.link_nodes.clear();
        self.link_edges.clear();
        for (id, link, both) in mesh.links() {
            if !both || !mesh.link_passable(id, &self.filter) {
                continue;
            }
            let Some((sp, spos, ep, epos)) = mesh.link_ends(id) else {
                continue;
            };
            if sp.layer() != self.layer || !self.passes(mesh, sp) || !self.passes(mesh, ep) {
                continue;
            }
            let (Some((st, _)), Some((et, _))) = (mesh.resolve(sp), mesh.resolve(ep)) else {
                continue;
            };
            if st.key() == et.key() {
                continue;
            }
            let (start, end) = (key_bits(link.start), key_bits(link.end));
            let ks = HierarchyNodeKey::LinkEnd {
                start,
                end,
                at_end: false,
            };
            let ke = HierarchyNodeKey::LinkEnd {
                start,
                end,
                at_end: true,
            };
            self.link_nodes.insert(
                ks,
                NodeInfo {
                    pos: spos,
                    sides: vec![(st.key(), sp)],
                    exit: true,
                },
            );
            self.link_nodes.insert(
                ke,
                NodeInfo {
                    pos: epos,
                    sides: vec![(et.key(), ep)],
                    exit: link.bidirectional,
                },
            );
            let cost = dist(epos, spos) + link.cost + self.filter.link_costs.get(link.kind).extra_m;
            self.link_edges.push((ks, ke, cost));
            if link.bidirectional {
                self.link_edges.push((ke, ks, cost));
            }
        }
        self.link_edges
            .sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)));
    }

    /// Every node with a side in `key`, with that side's polygon.
    fn nodes_in_tile(&self, key: NavTileKey) -> Vec<(HierarchyNodeKey, NodeInfo, PolyRef)> {
        let mut out = Vec::new();
        for n in neighbours4(key) {
            let pair = if key < n { (key, n) } else { (n, key) };
            if let Some(list) = self.borders.get(&pair) {
                for (k, info) in list {
                    if let Some(&(_, p)) = info.sides.iter().find(|(t, _)| *t == key) {
                        out.push((*k, info.clone(), p));
                    }
                }
            }
        }
        for (k, info) in &self.link_nodes {
            if info.sides[0].0 == key {
                out.push((*k, info.clone(), info.sides[0].1));
            }
        }
        out.sort_by_key(|x| x.0);
        out
    }

    fn tile_edges_of(
        &self,
        mesh: &NavMesh,
        key: NavTileKey,
        search: &mut Search,
    ) -> Vec<(HierarchyNodeKey, HierarchyNodeKey, f32)> {
        let Some(slot) = mesh.slot_of(key) else {
            return Vec::new();
        };
        let Some(tile) = mesh.tile(key) else {
            return Vec::new();
        };
        let nodes = self.nodes_in_tile(key);
        let mut edges = Vec::new();
        let mut best: Vec<Option<(f32, WorldPos)>> = vec![None; tile.polys.len()];
        for (from, info, poly) in &nodes {
            search.reset_at(self.layer, *poly, info.pos, &[], &self.filter, &[slot]);
            while !search.is_done() {
                search.step(mesh, usize::MAX);
            }
            best.iter_mut().for_each(|b| *b = None);
            for (p, g, pos) in search.settled() {
                if p.tile_slot() == slot {
                    best[usize::from(p.poly())] = Some((g, pos));
                }
            }
            for (to, tinfo, tpoly) in &nodes {
                if to == from || !tinfo.exit {
                    continue;
                }
                if let Some((g, pos)) = best[usize::from(tpoly.poly())] {
                    let area = tile.polys[usize::from(tpoly.poly())].area;
                    let cost = g + dist(tinfo.pos, pos) * self.filter.cost(area);
                    edges.push((*from, *to, cost));
                }
            }
        }
        edges
    }

    fn compile_l1(&mut self) {
        let mut all: BTreeMap<HierarchyNodeKey, NodeInfo> = BTreeMap::new();
        for list in self.borders.values() {
            for (k, info) in list {
                all.insert(*k, info.clone());
            }
        }
        for (k, info) in &self.link_nodes {
            all.insert(*k, info.clone());
        }
        self.keys = all.keys().copied().collect();
        self.infos = all.into_values().collect();
        let index = |keys: &[HierarchyNodeKey], k: &HierarchyNodeKey| keys.binary_search(k).ok();
        let mut out: Vec<Vec<Edge>> = vec![Vec::new(); self.keys.len()];
        for (tile, list) in &self.tile_edges {
            for (a, b, cost) in list {
                if let (Some(i), Some(j)) = (index(&self.keys, a), index(&self.keys, b)) {
                    out[i].push(Edge {
                        to: j as u32,
                        cost: *cost,
                        via: EdgeVia::Tile(*tile),
                    });
                }
            }
        }
        for (a, b, cost) in &self.link_edges {
            if let (Some(i), Some(j)) = (index(&self.keys, a), index(&self.keys, b)) {
                out[i].push(Edge {
                    to: j as u32,
                    cost: *cost,
                    via: EdgeVia::Link,
                });
            }
        }
        self.l1 = Graph {
            pos: self.infos.iter().map(|i| i.pos).collect(),
            out,
        };
        self.tile_nodes.clear();
        for (i, info) in self.infos.iter().enumerate() {
            for (t, _) in &info.sides {
                self.tile_nodes.entry(*t).or_default().push(i as u32);
            }
        }
    }

    fn node_cells(&self, n: u32) -> impl Iterator<Item = CellKey> + '_ {
        self.infos[n as usize]
            .sides
            .iter()
            .map(|(t, _)| self.cell_of(*t))
    }

    /// Whether a level-1 node joins two cells: a crossing between cells, or a link end whose
    /// link's other end is in another cell.
    fn is_l2(&self, n: u32) -> bool {
        let info = &self.infos[n as usize];
        if info.sides.len() == 2 {
            return self.cell_of(info.sides[0].0) != self.cell_of(info.sides[1].0);
        }
        let cell = self.cell_of(info.sides[0].0);
        self.l1.out[n as usize]
            .iter()
            .chain(self.reverse_links(n).iter())
            .any(|e| e.via == EdgeVia::Link && self.node_cells(e.to).all(|c| c != cell))
    }

    fn reverse_links(&self, n: u32) -> Vec<Edge> {
        let key = self.keys[n as usize];
        self.link_edges
            .iter()
            .filter(|(_, b, _)| *b == key)
            .filter_map(|(a, _, cost)| {
                self.keys.binary_search(a).ok().map(|i| Edge {
                    to: i as u32,
                    cost: *cost,
                    via: EdgeVia::Link,
                })
            })
            .collect()
    }

    /// Whether a level-1 edge out of `from` stays inside `cell`.
    fn edge_in_cell(&self, e: &Edge, cell: CellKey) -> bool {
        match e.via {
            EdgeVia::Tile(t) => self.cell_of(t) == cell,
            EdgeVia::Link => self.node_cells(e.to).any(|c| c == cell),
            EdgeVia::Cell(_) => false,
        }
    }

    fn cell_edges_of(&self, cell: CellKey, astar: &mut AStar) -> Vec<CellEdge> {
        let members: Vec<u32> = (0..self.l1.len() as u32)
            .filter(|&n| self.node_cells(n).any(|c| c == cell) && self.is_l2(n))
            .collect();
        let mut out = Vec::new();
        for &u in &members {
            astar.run(
                &self.l1,
                &[(u, 0.0)],
                &|from, e| {
                    // Leave a link end only along a link inside the cell, and a node only
                    // through the cell's tiles.
                    let _ = from;
                    self.edge_in_cell(e, cell)
                },
                &|_| 0.0,
                &mut |_| None,
                true,
                None,
            );
            for &v in &members {
                if v == u || !astar.reached(v) {
                    continue;
                }
                let path = astar.path_to(v);
                let inner: Vec<HierarchyNodeKey> = path[1..path.len() - 1]
                    .iter()
                    .map(|n| self.keys[*n as usize])
                    .collect();
                out.push((
                    self.keys[u as usize],
                    self.keys[v as usize],
                    astar.g(v),
                    inner,
                ));
            }
        }
        out
    }

    fn compile_l2(&mut self) {
        let n1 = self.l1.len();
        self.l2_of = vec![u32::MAX; n1];
        self.l1_of.clear();
        for n in 0..n1 as u32 {
            if self.is_l2(n) {
                self.l2_of[n as usize] = self.l1_of.len() as u32;
                self.l1_of.push(n);
            }
        }
        let mut out: Vec<Vec<Edge>> = vec![Vec::new(); self.l1_of.len()];
        self.l2_paths.clear();
        let index = |k: &HierarchyNodeKey| self.keys.binary_search(k).ok();
        for list in self.cell_edges.values() {
            for (a, b, cost, inner) in list {
                let (Some(i), Some(j)) = (index(a), index(b)) else {
                    continue;
                };
                let (li, lj) = (self.l2_of[i], self.l2_of[j]);
                if li == u32::MAX || lj == u32::MAX {
                    continue;
                }
                let Some(path) = inner
                    .iter()
                    .map(|k| index(k).map(|x| x as u32))
                    .collect::<Option<Vec<u32>>>()
                else {
                    continue;
                };
                out[li as usize].push(Edge {
                    to: lj,
                    cost: *cost,
                    via: EdgeVia::Cell(self.l2_paths.len() as u32),
                });
                self.l2_paths.push(path);
            }
        }
        // Links between cells are level-2 edges as they are.
        for (i, &n) in self.l1_of.iter().enumerate() {
            for e in &self.l1.out[n as usize] {
                if e.via == EdgeVia::Link && self.l2_of[e.to as usize] != u32::MAX {
                    let from_cells: Vec<CellKey> = self.node_cells(n).collect();
                    if self.node_cells(e.to).any(|c| !from_cells.contains(&c)) {
                        out[i].push(Edge {
                            to: self.l2_of[e.to as usize],
                            cost: e.cost,
                            via: EdgeVia::Link,
                        });
                    }
                }
            }
        }
        self.l2 = Graph {
            pos: self
                .l1_of
                .iter()
                .map(|&n| self.infos[n as usize].pos)
                .collect(),
            out,
        };
        self.cell_nodes.clear();
        for (i, &n) in self.l1_of.iter().enumerate() {
            let cells: BTreeSet<CellKey> = self.node_cells(n).collect();
            for c in cells {
                self.cell_nodes.entry(c).or_default().push(i as u32);
            }
        }
    }

    /// A canonical listing of the hierarchy, independent of tile slots and add order: nodes,
    /// then level-1 edges, then level-2 edges. With `costs`, each edge's cost bits follow it.
    pub fn canonical_dump(&self, costs: bool) -> Vec<String> {
        let side = |s: &(NavTileKey, PolyRef)| {
            format!("({},{},{})/{}", s.0.x, s.0.z, s.0.layer.0, s.1.poly())
        };
        let mut out = Vec::new();
        for (k, info) in self.keys.iter().zip(&self.infos) {
            let sides: Vec<String> = info.sides.iter().map(side).collect();
            out.push(format!("node {k:?} {} exit={}", sides.join(" "), info.exit));
        }
        let c = |v: f32| {
            if costs {
                format!(" {:08x}", v.to_bits())
            } else {
                String::new()
            }
        };
        for (t, list) in &self.tile_edges {
            for (a, b, cost) in list {
                out.push(format!("tile ({},{}) {a:?} -> {b:?}{}", t.x, t.z, c(*cost)));
            }
        }
        for (a, b, cost) in &self.link_edges {
            out.push(format!("link {a:?} -> {b:?}{}", c(*cost)));
        }
        for (cell, list) in &self.cell_edges {
            for (a, b, cost, inner) in list {
                out.push(format!(
                    "cell {cell:?} {a:?} -> {b:?} via {}{}",
                    inner.len(),
                    c(*cost)
                ));
            }
        }
        out
    }
}

// ---------- the abstract search ----------

#[derive(Clone, Copy, Debug, PartialEq)]
struct AOpen {
    f: f32,
    h: f32,
    node: u32,
}

impl Eq for AOpen {}

impl PartialOrd for AOpen {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for AOpen {
    fn cmp(&self, other: &Self) -> Ordering {
        // A min-heap on f, then h, then the lower node.
        other
            .f
            .total_cmp(&self.f)
            .then(other.h.total_cmp(&self.h))
            .then(other.node.cmp(&self.node))
    }
}

const NONE: u32 = u32::MAX;

/// A* over a cluster graph, with sources, an edge filter and a goal reached lazily: the goal
/// callback gives a node's cost to the goal when the node is settled.
#[derive(Clone, Debug, Default)]
struct AStar {
    stamp: Vec<u32>,
    now: u32,
    g: Vec<f32>,
    parent: Vec<u32>,
    closed: Vec<bool>,
    open: BinaryHeap<AOpen>,
    expanded: usize,
    /// The goal's cost and the node it was reached from (`NONE` for a direct candidate).
    goal: Option<(f32, u32)>,
}

impl AStar {
    fn prepare(&mut self, n: usize) {
        if self.stamp.len() < n {
            self.stamp.resize(n, 0);
            self.g.resize(n, f32::INFINITY);
            self.parent.resize(n, NONE);
            self.closed.resize(n, false);
        }
        self.now = self.now.wrapping_add(1);
        if self.now == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.now = 1;
        }
        self.open.clear();
        self.expanded = 0;
        self.goal = None;
    }

    fn touch(&mut self, n: u32) {
        let i = n as usize;
        if self.stamp[i] != self.now {
            self.stamp[i] = self.now;
            self.g[i] = f32::INFINITY;
            self.parent[i] = NONE;
            self.closed[i] = false;
        }
    }

    fn reached(&self, n: u32) -> bool {
        self.stamp[n as usize] == self.now && self.g[n as usize].is_finite()
    }

    fn g(&self, n: u32) -> f32 {
        if self.stamp[n as usize] == self.now {
            self.g[n as usize]
        } else {
            f32::INFINITY
        }
    }

    /// The nodes from a source to `n`.
    fn path_to(&self, n: u32) -> Vec<u32> {
        let mut out = vec![n];
        let mut at = n;
        while self.stamp[at as usize] == self.now && self.parent[at as usize] != NONE {
            at = self.parent[at as usize];
            out.push(at);
        }
        out.reverse();
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        graph: &Graph,
        sources: &[(u32, f32)],
        allow: &dyn Fn(u32, &Edge) -> bool,
        h: &dyn Fn(u32) -> f32,
        goal: &mut dyn FnMut(u32) -> Option<f32>,
        exhaustive: bool,
        direct: Option<f32>,
    ) {
        self.prepare(graph.len());
        self.goal = direct.map(|c| (c, NONE));
        for &(s, g) in sources {
            self.touch(s);
            if g < self.g[s as usize] {
                self.g[s as usize] = g;
                let hh = h(s);
                self.open.push(AOpen {
                    f: g + hh,
                    h: hh,
                    node: s,
                });
            }
        }
        while let Some(AOpen { f, node, .. }) = self.open.pop() {
            let i = node as usize;
            if self.closed[i] {
                continue;
            }
            if !exhaustive && self.goal.is_some_and(|(c, _)| f >= c) {
                break;
            }
            self.closed[i] = true;
            self.expanded += 1;
            let g0 = self.g[i];
            if let Some(c) = goal(node) {
                let total = g0 + c;
                if self.goal.is_none_or(|(best, _)| total < best) {
                    self.goal = Some((total, node));
                }
            }
            for e in &graph.out[i] {
                if !allow(node, e) {
                    continue;
                }
                self.touch(e.to);
                let j = e.to as usize;
                let g = g0 + e.cost;
                if g < self.g[j] {
                    self.g[j] = g;
                    self.parent[j] = node;
                    self.closed[j] = false;
                    let hh = h(e.to);
                    self.open.push(AOpen {
                        f: g + hh,
                        h: hh,
                        node: e.to,
                    });
                }
            }
        }
    }
}

// ---------- queries ----------

/// Counters a [`HierarchicalQuery`] keeps over its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HierarchyQueryStats {
    /// Queries that ran the plain search because the hierarchy was older than the mesh.
    pub stale_fallbacks: usize,
    /// Queries whose restricted refinement failed and that ran the plain search instead.
    pub flat_fallbacks: usize,
}

/// Where a route stops between windows: the polygon and point it continues from.
#[derive(Clone, Debug, PartialEq)]
struct Stop {
    poly: PolyRef,
    pos: WorldPos,
    /// The tiles the stop touches.
    tiles: Vec<NavTileKey>,
}

/// A planned path, refined a window at a time.
#[derive(Clone, Debug)]
pub struct HierarchicalPath {
    layer: NavLayer,
    version: u64,
    start: WorldPos,
    goal: (PolyRef, WorldPos),
    stops: Vec<Stop>,
    next: usize,
    at: (PolyRef, WorldPos),
    polys: Vec<PolyRef>,
    steps: Vec<CorridorStep>,
    cost: f32,
    complete: bool,
    level: u8,
    window: usize,
    abstract_expansions: usize,
    poly_expansions: usize,
}

impl HierarchicalPath {
    /// The corridor refined so far: to the goal when complete, else to the last window's end.
    pub fn corridor(&self, mesh: &NavMesh) -> PathCorridor {
        PathCorridor::from_parts(
            mesh,
            self.layer,
            self.polys.clone(),
            self.steps.clone(),
            self.start,
            self.at.1,
        )
    }

    /// The search cost of what is refined so far.
    pub fn cost(&self) -> f32 {
        self.cost
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// 0 for the plain search, else the cluster level searched.
    pub fn level(&self) -> u8 {
        self.level
    }

    /// Cluster-graph nodes expanded so far.
    pub fn abstract_expansions(&self) -> usize {
        self.abstract_expansions
    }

    /// Polygons expanded so far, by every polygon search the path ran.
    pub fn poly_expansions(&self) -> usize {
        self.poly_expansions
    }

    /// Windows left to refine.
    pub fn windows_left(&self) -> usize {
        if self.complete {
            0
        } else {
            (self.stops.len() - self.next).div_ceil(self.window).max(1)
        }
    }
}

/// The plain polygon search's cost and expansions from `from` to `to`: what the hierarchy is
/// measured against.
pub fn flat_path_cost(
    mesh: &NavMesh,
    layer: NavLayer,
    from: WorldPos,
    to: WorldPos,
    extents: euc_math::Vec3,
    filter: &QueryFilter,
) -> Result<(f32, usize), PathFailure> {
    plain_cost(mesh, layer, from, to, extents, filter, false)
}

/// [`flat_path_cost`] with no heuristic (Dijkstra's search): the oracle the plain search's
/// optimality is checked against.
pub fn dijkstra_path_cost(
    mesh: &NavMesh,
    layer: NavLayer,
    from: WorldPos,
    to: WorldPos,
    extents: euc_math::Vec3,
    filter: &QueryFilter,
) -> Result<(f32, usize), PathFailure> {
    plain_cost(mesh, layer, from, to, extents, filter, true)
}

fn plain_cost(
    mesh: &NavMesh,
    layer: NavLayer,
    from: WorldPos,
    to: WorldPos,
    extents: euc_math::Vec3,
    filter: &QueryFilter,
    dijkstra: bool,
) -> Result<(f32, usize), PathFailure> {
    let mut search = Search::new(
        mesh,
        layer,
        from,
        &PathGoal::Point(to),
        extents,
        filter,
        None,
    )?;
    search.dijkstra = dijkstra;
    while !search.is_done() {
        search.step(mesh, usize::MAX);
    }
    let expanded = search.expanded;
    search
        .goal_route(mesh)
        .map(|r| (r.0, expanded))
        .ok_or(PathFailure::Unreachable)
}

/// Runs hierarchical queries, keeping its buffers between them.
#[derive(Clone, Debug)]
pub struct HierarchicalQuery {
    search: Search,
    astar: AStar,
    inner: AStar,
    stats: HierarchyQueryStats,
}

impl Default for HierarchicalQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl HierarchicalQuery {
    pub fn new() -> Self {
        Self {
            search: Search::empty(),
            astar: AStar::default(),
            inner: AStar::default(),
            stats: HierarchyQueryStats::default(),
        }
    }

    pub fn stats(&self) -> HierarchyQueryStats {
        self.stats
    }

    /// Runs the polygon search from a polygon and point to a goal, inside `region` (sorted tile
    /// slots; empty for the whole mesh). Returns the cost, polygons, steps and end point.
    #[allow(clippy::type_complexity)]
    fn poly_search(
        &mut self,
        mesh: &NavMesh,
        h: &NavHierarchy,
        from: (PolyRef, WorldPos),
        goals: &[(PolyRef, WorldPos)],
        region: &[u32],
        expansions: &mut usize,
    ) -> Option<(f32, Vec<PolyRef>, Vec<CorridorStep>, WorldPos)> {
        self.search
            .reset_at(h.layer, from.0, from.1, goals, &h.filter, region);
        while !self.search.is_done() {
            self.search.step(mesh, usize::MAX);
        }
        *expansions += self.search.expanded;
        self.search.goal_route(mesh)
    }

    /// Plans a path from `from` to `to` (each snapped within `extents`) with the first window
    /// refined.
    pub fn plan(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        from: WorldPos,
        to: WorldPos,
        extents: euc_math::Vec3,
    ) -> Result<HierarchicalPath, PathFailure> {
        let layer = h.layer;
        let (sp, spos) = mesh
            .nearest_poly(layer, from, extents, &h.filter)
            .ok_or(PathFailure::NoStartPoly)?;
        let (gp, gpos) = mesh
            .nearest_poly(layer, to, extents, &h.filter)
            .ok_or(PathFailure::NoGoalPoly)?;
        if !mesh.may_reach(sp, gp) {
            return Err(PathFailure::Unreachable);
        }
        let mut path = HierarchicalPath {
            layer,
            version: mesh.version(),
            start: spos,
            goal: (gp, gpos),
            stops: Vec::new(),
            next: 0,
            at: (sp, spos),
            polys: vec![sp],
            steps: Vec::new(),
            cost: 0.0,
            complete: false,
            level: 0,
            window: h.config.window_tiles as usize,
            abstract_expansions: 0,
            poly_expansions: 0,
        };
        let tile_of = |p: PolyRef| mesh.resolve(p).map(|(t, _)| t.key());
        let (Some(st), Some(gt)) = (tile_of(sp), tile_of(gp)) else {
            return Err(PathFailure::TileUnloaded);
        };
        if !h.is_current(mesh) {
            self.stats.stale_fallbacks += 1;
            self.flat(h, mesh, &mut path)?;
            return Ok(path);
        }
        let near = (st.x - gt.x).abs() <= 1 && (st.z - gt.z).abs() <= 1;
        if near && h.config.flat_when_adjacent {
            self.flat(h, mesh, &mut path)?;
            return Ok(path);
        }
        let level2 = dist(spos, gpos) >= h.config.level2_min_m && !h.l2.pos.is_empty();
        let route = if level2 {
            path.level = 2;
            self.route_l2(h, mesh, (sp, spos), st, (gp, gpos), gt, &mut path)
        } else {
            path.level = 1;
            self.route_l1(h, mesh, (sp, spos), st, (gp, gpos), gt, &mut path)
        };
        match route {
            Some(nodes) => {
                path.stops = self.stops(h, &nodes, gt);
            }
            None => {
                self.stats.flat_fallbacks += 1;
                self.flat(h, mesh, &mut path)?;
                return Ok(path);
            }
        }
        self.refine_next(h, mesh, &mut path)?;
        Ok(path)
    }

    /// Plans and refines every window: the whole corridor and its search cost.
    pub fn find_path(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        from: WorldPos,
        to: WorldPos,
        extents: euc_math::Vec3,
    ) -> Result<(PathCorridor, f32), PathFailure> {
        let mut path = self.plan(h, mesh, from, to, extents)?;
        while !path.complete {
            self.refine_next(h, mesh, &mut path)?;
        }
        Ok((path.corridor(mesh), path.cost))
    }

    /// The plain search from the path's start, filling it in whole.
    fn flat(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        path: &mut HierarchicalPath,
    ) -> Result<(), PathFailure> {
        let start = (path.polys[0], path.start);
        let mut poly_exp = 0;
        let found = self.poly_search(mesh, h, start, &[path.goal], &[], &mut poly_exp);
        path.poly_expansions += poly_exp;
        let (cost, polys, steps, end) = found.ok_or(PathFailure::Unreachable)?;
        path.level = 0;
        path.polys = polys;
        path.steps = steps;
        path.cost = cost;
        path.at = (path.goal.0, end);
        path.stops.clear();
        path.next = 0;
        path.complete = true;
        Ok(())
    }

    /// Refines the next window. Returns whether the path is now complete.
    pub fn refine_next(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        path: &mut HierarchicalPath,
    ) -> Result<bool, PathFailure> {
        if path.complete {
            return Ok(true);
        }
        if path.version != mesh.version() {
            self.stats.stale_fallbacks += 1;
            path.polys.truncate(1);
            path.steps.clear();
            path.cost = 0.0;
            self.flat(h, mesh, path)?;
            return Ok(true);
        }
        let w = h.config.window_tiles as usize;
        let last = path.next + w >= path.stops.len();
        let end = if last {
            path.stops.len()
        } else {
            path.next + w
        };
        let tile_of = |p: PolyRef| mesh.resolve(p).map(|(t, _)| t.key());
        let mut tiles: BTreeSet<NavTileKey> = BTreeSet::new();
        if let Some(t) = tile_of(path.at.0) {
            tiles.extend(neighbours9(t));
        }
        for stop in &path.stops[path.next..end] {
            for t in &stop.tiles {
                tiles.extend(neighbours9(*t));
            }
        }
        let target = if last {
            if let Some(t) = tile_of(path.goal.0) {
                tiles.extend(neighbours9(t));
            }
            path.goal
        } else {
            let s = &path.stops[end - 1];
            (s.poly, s.pos)
        };
        let mut region: Vec<u32> = tiles.iter().filter_map(|t| mesh.slot_of(*t)).collect();
        region.sort_unstable();
        let mut poly_exp = 0;
        let found = self.poly_search(mesh, h, path.at, &[target], &region, &mut poly_exp);
        path.poly_expansions += poly_exp;
        let Some((cost, polys, steps, end_pos)) = found else {
            self.stats.flat_fallbacks += 1;
            path.polys.truncate(1);
            path.steps.clear();
            path.cost = 0.0;
            self.flat(h, mesh, path)?;
            return Ok(true);
        };
        path.cost += cost;
        path.polys.extend_from_slice(&polys[1..]);
        path.steps.extend(steps);
        path.at = (target.0, end_pos);
        path.next = end;
        path.complete = last;
        Ok(last)
    }

    /// Where a level-1 route stops: each node's polygon on the side the route goes on.
    fn stops(
        &self,
        h: &NavHierarchy,
        nodes: &[(u32, Option<NavTileKey>)],
        goal_tile: NavTileKey,
    ) -> Vec<Stop> {
        let mut out = Vec::new();
        for (i, &(n, _)) in nodes.iter().enumerate() {
            let info = &h.infos[n as usize];
            // The tile the route goes on into: the next edge's tile, or the goal's.
            let next_tile = match nodes.get(i + 1) {
                Some((_, Some(t))) => Some(*t),
                Some((_, None)) => None,
                None => Some(goal_tile),
            };
            let side = match next_tile {
                Some(t) => info
                    .sides
                    .iter()
                    .find(|(k, _)| *k == t)
                    .or(info.sides.first()),
                None => info.sides.first(),
            };
            let Some(&(_, poly)) = side else {
                continue;
            };
            out.push(Stop {
                poly,
                pos: info.pos,
                tiles: info.sides.iter().map(|(t, _)| *t).collect(),
            });
        }
        out
    }

    /// The cost from a level-1 node to the goal inside the goal's tile, if it reaches it.
    fn cost_to_goal_in_tile(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        n: u32,
        goal: (PolyRef, WorldPos),
        gt: NavTileKey,
        poly_exp: &mut usize,
    ) -> Option<f32> {
        let info = &h.infos[n as usize];
        let &(_, poly) = info.sides.iter().find(|(t, _)| *t == gt)?;
        let slot = mesh.slot_of(gt)?;
        let pos = info.pos;
        self.poly_search(mesh, h, (poly, pos), &[goal], &[slot], poly_exp)
            .map(|r| r.0)
    }

    /// The start's costs to the nodes of its tile, and its direct cost to the goal when the
    /// goal is in the same tile.
    fn out_of_start_tile(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        start: (PolyRef, WorldPos),
        st: NavTileKey,
        goal: (PolyRef, WorldPos),
        poly_exp: &mut usize,
    ) -> (Vec<(u32, f32)>, Option<f32>) {
        let Some(slot) = mesh.slot_of(st) else {
            return (Vec::new(), None);
        };
        self.search
            .reset_at(h.layer, start.0, start.1, &[], &h.filter, &[slot]);
        while !self.search.is_done() {
            self.search.step(mesh, usize::MAX);
        }
        *poly_exp += self.search.expanded;
        let mut best: BTreeMap<PolyRef, (f32, WorldPos)> = BTreeMap::new();
        for (p, g, pos) in self.search.settled() {
            best.insert(p, (g, pos));
        }
        let cost_at = |poly: PolyRef, at: WorldPos| {
            let (g, pos) = *best.get(&poly)?;
            let area = mesh.resolve(poly)?.1.area;
            Some(g + dist(at, pos) * h.filter.cost(area))
        };
        let mut sources = Vec::new();
        for &n in h.tile_nodes.get(&st).map_or(&[][..], Vec::as_slice) {
            let info = &h.infos[n as usize];
            if !info.exit {
                continue;
            }
            if let Some(&(_, poly)) = info.sides.iter().find(|(t, _)| *t == st)
                && let Some(c) = cost_at(poly, info.pos)
            {
                sources.push((n, c));
            }
        }
        let direct = cost_at(goal.0, goal.1);
        (sources, direct)
    }

    /// A level-1 route: the nodes and, for each but the first, the tile of the edge into it
    /// (`None` for a link).
    #[allow(clippy::too_many_arguments)]
    fn route_l1(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        start: (PolyRef, WorldPos),
        st: NavTileKey,
        goal: (PolyRef, WorldPos),
        gt: NavTileKey,
        path: &mut HierarchicalPath,
    ) -> Option<Vec<(u32, Option<NavTileKey>)>> {
        let mut poly_exp = 0;
        let (sources, direct) = self.out_of_start_tile(h, mesh, start, st, goal, &mut poly_exp);
        let hs = h.filter.heuristic_scale();
        let gpos = goal.1;
        let mut astar = std::mem::take(&mut self.astar);
        let mut cache: BTreeMap<u32, Option<f32>> = BTreeMap::new();
        {
            let mut goal_fn = |n: u32| -> Option<f32> {
                if !h.infos[n as usize].sides.iter().any(|(t, _)| *t == gt) {
                    return None;
                }
                if let Some(c) = cache.get(&n) {
                    return *c;
                }
                let c = self.cost_to_goal_in_tile(h, mesh, n, goal, gt, &mut poly_exp);
                cache.insert(n, c);
                c
            };
            astar.run(
                &h.l1,
                &sources,
                &|_, _| true,
                &|n| dist(h.l1.pos[n as usize], gpos) * hs,
                &mut goal_fn,
                false,
                direct,
            );
        }
        path.abstract_expansions += astar.expanded;
        path.poly_expansions += poly_exp;
        let result = astar.goal.map(|(_, from)| {
            if from == NONE {
                Vec::new()
            } else {
                self.l1_route(h, &astar, from)
            }
        });
        self.astar = astar;
        result
    }

    /// The level-1 route that ends at `n` in a finished search, with each edge's tile.
    fn l1_route(&self, h: &NavHierarchy, astar: &AStar, n: u32) -> Vec<(u32, Option<NavTileKey>)> {
        let nodes = astar.path_to(n);
        let mut out = Vec::with_capacity(nodes.len());
        for (i, &v) in nodes.iter().enumerate() {
            let via = if i == 0 {
                None
            } else {
                h.l1.out[nodes[i - 1] as usize]
                    .iter()
                    .filter(|e| e.to == v)
                    .min_by(|a, b| a.cost.total_cmp(&b.cost))
                    .and_then(|e| match e.via {
                        EdgeVia::Tile(t) => Some(t),
                        _ => None,
                    })
            };
            out.push((v, via));
        }
        out
    }

    /// A level-2 route expanded to level-1 nodes.
    #[allow(clippy::too_many_arguments)]
    fn route_l2(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        start: (PolyRef, WorldPos),
        st: NavTileKey,
        goal: (PolyRef, WorldPos),
        gt: NavTileKey,
        path: &mut HierarchicalPath,
    ) -> Option<Vec<(u32, Option<NavTileKey>)>> {
        let mut poly_exp = 0;
        let (sources, direct_tile) =
            self.out_of_start_tile(h, mesh, start, st, goal, &mut poly_exp);
        let hs = h.filter.heuristic_scale();
        let gpos = goal.1;
        let start_cell = h.cell_of(st);
        let goal_cell = h.cell_of(gt);
        // Level 1 inside the start cell, settling everything: the costs to the cell's level-2
        // nodes, and to the goal when it is in the same cell.
        let mut inner = std::mem::take(&mut self.inner);
        let mut tile_cache: BTreeMap<u32, Option<f32>> = BTreeMap::new();
        {
            let mut goal_fn = |n: u32| -> Option<f32> {
                if start_cell != goal_cell
                    || !h.infos[n as usize].sides.iter().any(|(t, _)| *t == gt)
                {
                    return None;
                }
                if let Some(c) = tile_cache.get(&n) {
                    return *c;
                }
                let c = self.cost_to_goal_in_tile(h, mesh, n, goal, gt, &mut poly_exp);
                tile_cache.insert(n, c);
                c
            };
            inner.run(
                &h.l1,
                &sources,
                &|_, e| h.edge_in_cell(e, start_cell),
                &|_| 0.0,
                &mut goal_fn,
                true,
                direct_tile,
            );
        }
        path.abstract_expansions += inner.expanded;
        let direct = inner.goal;
        let mut l2_sources = Vec::new();
        for &m in h.cell_nodes.get(&start_cell).map_or(&[][..], Vec::as_slice) {
            let n = h.l1_of[m as usize];
            if inner.reached(n) {
                l2_sources.push((m, inner.g(n)));
            }
        }
        let start_routes: BTreeMap<u32, Vec<(u32, Option<NavTileKey>)>> = l2_sources
            .iter()
            .map(|&(m, _)| (m, self.l1_route(h, &inner, h.l1_of[m as usize])))
            .collect();
        let direct_route = direct.map(|(_, from)| {
            if from == NONE {
                Vec::new()
            } else {
                self.l1_route(h, &inner, from)
            }
        });
        self.inner = inner;
        // Level 2, with the goal cell's level-1 search run lazily from each node entering it.
        let mut astar = std::mem::take(&mut self.astar);
        let mut cell_cache: BTreeMap<u32, Option<CellRoute>> = BTreeMap::new();
        {
            let mut goal_fn = |m: u32| -> Option<f32> {
                let n = h.l1_of[m as usize];
                if !h.node_cells(n).any(|c| c == goal_cell) {
                    return None;
                }
                if let Some(c) = cell_cache.get(&m) {
                    return c.as_ref().map(|x| x.0);
                }
                let r = self.goal_cell_route(h, mesh, n, goal, gt, goal_cell, &mut poly_exp, path);
                let c = r.as_ref().map(|x| x.0);
                cell_cache.insert(m, r);
                c
            };
            astar.run(
                &h.l2,
                &l2_sources,
                &|_, _| true,
                &|m| dist(h.l2.pos[m as usize], gpos) * hs,
                &mut goal_fn,
                false,
                direct.map(|d| d.0),
            );
        }
        path.abstract_expansions += astar.expanded;
        path.poly_expansions += poly_exp;
        let result = match astar.goal {
            None => None,
            Some((_, NONE)) => direct_route,
            Some((_, last)) => {
                let l2_nodes = astar.path_to(last);
                let mut route = start_routes.get(&l2_nodes[0]).cloned().unwrap_or_default();
                for pair in l2_nodes.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let e = h.l2.out[a as usize]
                        .iter()
                        .filter(|e| e.to == b)
                        .min_by(|x, y| x.cost.total_cmp(&y.cost))
                        .copied();
                    match e.map(|e| e.via) {
                        Some(EdgeVia::Cell(p)) => {
                            let inner_nodes = &h.l2_paths[p as usize];
                            let mut prev = h.l1_of[a as usize];
                            for &v in inner_nodes
                                .iter()
                                .chain(std::iter::once(&h.l1_of[b as usize]))
                            {
                                let via = h.l1.out[prev as usize]
                                    .iter()
                                    .filter(|e| e.to == v)
                                    .min_by(|x, y| x.cost.total_cmp(&y.cost))
                                    .and_then(|e| match e.via {
                                        EdgeVia::Tile(t) => Some(t),
                                        _ => None,
                                    });
                                route.push((v, via));
                                prev = v;
                            }
                        }
                        _ => route.push((h.l1_of[b as usize], None)),
                    }
                }
                if let Some(Some((_, tail))) = cell_cache.get(&last) {
                    route.extend(tail.iter().skip(1).copied());
                }
                Some(route)
            }
        };
        self.astar = astar;
        result
    }

    /// The level-1 route inside the goal cell from node `n` to the goal, and its cost.
    #[allow(clippy::too_many_arguments)]
    fn goal_cell_route(
        &mut self,
        h: &NavHierarchy,
        mesh: &NavMesh,
        n: u32,
        goal: (PolyRef, WorldPos),
        gt: NavTileKey,
        goal_cell: CellKey,
        poly_exp: &mut usize,
        path: &mut HierarchicalPath,
    ) -> Option<CellRoute> {
        let hs = h.filter.heuristic_scale();
        let mut inner = std::mem::take(&mut self.inner);
        let mut cache: BTreeMap<u32, Option<f32>> = BTreeMap::new();
        {
            let mut goal_fn = |v: u32| -> Option<f32> {
                if !h.infos[v as usize].sides.iter().any(|(t, _)| *t == gt) {
                    return None;
                }
                if let Some(c) = cache.get(&v) {
                    return *c;
                }
                let c = self.cost_to_goal_in_tile(h, mesh, v, goal, gt, poly_exp);
                cache.insert(v, c);
                c
            };
            inner.run(
                &h.l1,
                &[(n, 0.0)],
                &|_, e| h.edge_in_cell(e, goal_cell),
                &|v| dist(h.l1.pos[v as usize], goal.1) * hs,
                &mut goal_fn,
                false,
                None,
            );
        }
        path.abstract_expansions += inner.expanded;
        let out = inner
            .goal
            .map(|(c, from)| (c, self.l1_route(h, &inner, from)));
        self.inner = inner;
        out
    }
}
