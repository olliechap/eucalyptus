//! Connectivity: the islands a support graph falls into once bonds break, and which of them
//! still reach an anchor (destruction spec, Damage and fracture flow; What to build item 7).
//!
//! A pure function of the graph and the broken set, so every machine that applies the same
//! logged breaks finds the same islands (invariant 3). Island ids follow the lowest node of each
//! island, and masses are summed in node order, so the result never depends on the order the
//! bonds broke in.

use crate::error::DestructionError;
use crate::graph::{BrokenBonds, SupportGraph};
use crate::types::NodeId;

/// An island of nodes still joined by whole bonds. Ids run from 0 in order of each island's
/// lowest node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct IslandId(pub u32);

/// What [`Connectivity`] knows about one island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandInfo {
    /// The island's lowest node.
    pub first: NodeId,
    /// Nodes in the island.
    pub node_count: u32,
    /// The island's mass: its nodes' masses summed in node order.
    pub mass_kg: f32,
    /// At least one node is anchored, so the island is held up.
    pub anchored: bool,
}

/// The islands of one graph under one broken set.
///
/// [`Connectivity::compute`] reuses its buffers, so once it has seen a graph of a size it
/// allocates nothing more for graphs up to that size.
#[derive(Clone, Debug, Default)]
pub struct Connectivity {
    /// Union-find parents, then each node's island.
    parent: Vec<u32>,
    /// Union-find sizes, by root.
    size: Vec<u32>,
    island_of: Vec<u32>,
    islands: Vec<IslandInfo>,
}

impl Connectivity {
    /// An empty result; call [`Connectivity::compute`].
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty result with room for graphs of up to `nodes` nodes.
    pub fn with_capacity(nodes: usize) -> Self {
        Self {
            parent: Vec::with_capacity(nodes),
            size: Vec::with_capacity(nodes),
            island_of: Vec::with_capacity(nodes),
            islands: Vec::with_capacity(nodes),
        }
    }

    /// Finds the islands of `graph` with the bonds in `broken` removed: union-find over the whole
    /// bonds, then one pass in node order that numbers the islands and sums them. Fails with
    /// [`DestructionError::BondSetMismatch`] when `broken` was sized for another graph.
    pub fn compute(
        &mut self,
        graph: &SupportGraph,
        broken: &BrokenBonds,
    ) -> Result<(), DestructionError> {
        broken.check_for(graph)?;
        let n = graph.node_count() as usize;
        self.parent.clear();
        self.parent.extend(0..n as u32);
        self.size.clear();
        self.size.resize(n, 1);
        for (i, bond) in graph.bonds().iter().enumerate() {
            if broken.is_broken(crate::types::BondId(i as u32)) {
                continue;
            }
            self.union(bond.a.0, bond.b.0);
        }
        const NONE: u32 = u32::MAX;
        self.island_of.clear();
        self.island_of.resize(n, NONE);
        self.islands.clear();
        // `size` is free once the unions are done: it maps each root to its island.
        self.size.fill(NONE);
        for (i, node) in graph.nodes().iter().enumerate() {
            let root = self.find(i as u32) as usize;
            let island = if self.size[root] == NONE {
                let id = self.islands.len() as u32;
                self.size[root] = id;
                self.islands.push(IslandInfo {
                    first: NodeId(i as u32),
                    node_count: 0,
                    mass_kg: 0.0,
                    anchored: false,
                });
                id
            } else {
                self.size[root]
            };
            self.island_of[i] = island;
            let info = &mut self.islands[island as usize];
            info.node_count += 1;
            info.mass_kg += node.mass_kg;
            info.anchored |= node.anchored;
        }
        Ok(())
    }

    fn find(&mut self, mut x: u32) -> u32 {
        // Path halving.
        while self.parent[x as usize] != x {
            let grand = self.parent[self.parent[x as usize] as usize];
            self.parent[x as usize] = grand;
            x = grand;
        }
        x
    }

    fn union(&mut self, a: u32, b: u32) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return;
        }
        // Union by size; ties keep the lower root, so the forest is the same on every machine.
        let (big, small) = match self.size[ra as usize].cmp(&self.size[rb as usize]) {
            std::cmp::Ordering::Less => (rb, ra),
            std::cmp::Ordering::Greater => (ra, rb),
            std::cmp::Ordering::Equal => (ra.min(rb), ra.max(rb)),
        };
        self.parent[small as usize] = big;
        self.size[big as usize] += self.size[small as usize];
    }

    /// The islands, by [`IslandId`].
    pub fn islands(&self) -> &[IslandInfo] {
        &self.islands
    }

    /// The number of islands.
    pub fn island_count(&self) -> u32 {
        self.islands.len() as u32
    }

    /// The island a node is in, or [`DestructionError::BadNode`].
    pub fn island_of(&self, node: NodeId) -> Result<IslandId, DestructionError> {
        self.island_of
            .get(node.0 as usize)
            .map(|&i| IslandId(i))
            .ok_or(DestructionError::BadNode(node))
    }

    /// One island, or `None` past the end.
    pub fn island(&self, id: IslandId) -> Option<&IslandInfo> {
        self.islands.get(id.0 as usize)
    }

    /// True when the node's island reaches an anchor, or [`DestructionError::BadNode`].
    pub fn is_supported(&self, node: NodeId) -> Result<bool, DestructionError> {
        let island = self.island_of(node)?;
        Ok(self.islands[island.0 as usize].anchored)
    }

    /// The nodes of one island, in node order.
    pub fn nodes_in(&self, id: IslandId) -> impl Iterator<Item = NodeId> + '_ {
        self.island_of
            .iter()
            .enumerate()
            .filter(move |&(_, &i)| i == id.0)
            .map(|(n, _)| NodeId(n as u32))
    }

    /// The islands with no anchor, in id order: what falls, or what the stress pass (DEST-06)
    /// loads.
    pub fn unsupported_islands(&self) -> impl Iterator<Item = IslandId> + '_ {
        self.islands
            .iter()
            .enumerate()
            .filter(|(_, info)| !info.anchored)
            .map(|(i, _)| IslandId(i as u32))
    }

    /// The nodes whose island has no anchor, in node order.
    pub fn unsupported_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.island_of
            .iter()
            .enumerate()
            .filter(|&(_, &i)| !self.islands[i as usize].anchored)
            .map(|(n, _)| NodeId(n as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Bond, SupportNode};
    use crate::types::BondId;

    /// The spec's picture: A, B, C over D, E, F, with D and F anchored.
    ///
    /// ```text
    ///    [A]==[B]==[C]
    ///     ||   ||   ||
    ///    [D]==[E]==[F]
    ///     #         #
    /// ```
    fn spec_example() -> SupportGraph {
        let node = |anchored| SupportNode {
            mass_kg: 100.0,
            anchored,
        };
        let bond = |a, b| Bond {
            a: NodeId(a),
            b: NodeId(b),
            area_m2: 1.0,
            strength: 1.0,
        };
        // 0 A, 1 B, 2 C, 3 D, 4 E, 5 F.
        SupportGraph::new(
            vec![
                node(false),
                node(false),
                node(false),
                node(true),
                node(false),
                node(true),
            ],
            vec![
                bond(0, 1), // 0 A-B
                bond(1, 2), // 1 B-C
                bond(0, 3), // 2 A-D
                bond(1, 4), // 3 B-E
                bond(2, 5), // 4 C-F
                bond(3, 4), // 5 D-E
                bond(4, 5), // 6 E-F
            ],
        )
        .unwrap()
    }

    #[test]
    fn removing_e_leaves_b_held_up_through_a_and_c() {
        let graph = spec_example();
        let mut broken = BrokenBonds::for_graph(&graph);
        // E's bonds: B-E, D-E, E-F.
        for b in [3, 5, 6] {
            broken.break_bond(BondId(b)).unwrap();
        }
        let mut conn = Connectivity::new();
        conn.compute(&graph, &broken).unwrap();
        assert_eq!(conn.island_count(), 2);
        assert!(conn.is_supported(NodeId(1)).unwrap());
        assert!(!conn.is_supported(NodeId(4)).unwrap());
        assert_eq!(
            conn.unsupported_nodes().collect::<Vec<_>>(),
            vec![NodeId(4)]
        );
        let e = conn.island_of(NodeId(4)).unwrap();
        assert_eq!(
            conn.island(e),
            Some(&IslandInfo {
                first: NodeId(4),
                node_count: 1,
                mass_kg: 100.0,
                anchored: false
            })
        );
    }

    #[test]
    fn cutting_a_and_c_from_their_anchors_drops_the_top_row_with_e() {
        let graph = spec_example();
        let mut broken = BrokenBonds::for_graph(&graph);
        // A-D, C-F, D-E and E-F: the top row and E hang from nothing.
        for b in [2, 4, 5, 6] {
            broken.break_bond(BondId(b)).unwrap();
        }
        let mut conn = Connectivity::new();
        conn.compute(&graph, &broken).unwrap();
        let falling: Vec<_> = conn.unsupported_islands().collect();
        assert_eq!(falling, vec![IslandId(0)]);
        assert_eq!(
            conn.nodes_in(IslandId(0)).collect::<Vec<_>>(),
            vec![NodeId(0), NodeId(1), NodeId(2), NodeId(4)]
        );
        assert_eq!(conn.islands()[0].mass_kg, 400.0);
        // D and F stand alone, each anchored.
        assert_eq!(conn.island_count(), 3);
        assert!(conn.is_supported(NodeId(3)).unwrap());
        assert!(conn.is_supported(NodeId(5)).unwrap());
    }

    #[test]
    fn a_set_for_another_graph_and_an_unknown_node_are_refused() {
        let graph = spec_example();
        let mut conn = Connectivity::new();
        assert_eq!(
            conn.compute(&graph, &BrokenBonds::new(3)),
            Err(DestructionError::BondSetMismatch {
                expected: 7,
                found: 3
            })
        );
        conn.compute(&graph, &BrokenBonds::for_graph(&graph))
            .unwrap();
        assert_eq!(
            conn.island_of(NodeId(6)),
            Err(DestructionError::BadNode(NodeId(6)))
        );
        assert_eq!(conn.island(IslandId(1)), None);
    }

    #[test]
    fn compute_reuses_its_buffers() {
        let graph = spec_example();
        let mut conn = Connectivity::with_capacity(graph.node_count() as usize);
        let caps = |c: &Connectivity| {
            (
                c.parent.capacity(),
                c.size.capacity(),
                c.island_of.capacity(),
                c.islands.capacity(),
            )
        };
        let before = caps(&conn);
        let mut broken = BrokenBonds::for_graph(&graph);
        for b in 0..graph.bond_count() {
            broken.break_bond(BondId(b)).unwrap();
            conn.compute(&graph, &broken).unwrap();
            assert_eq!(caps(&conn), before);
        }
        assert_eq!(conn.island_count(), 6);
    }
}
