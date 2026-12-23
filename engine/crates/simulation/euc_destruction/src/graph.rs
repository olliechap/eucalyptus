//! The support graph: chunks (or instances) joined by bonds, some anchored to the ground
//! (destruction spec, Asset model; What to build item 3).

use crate::error::DestructionError;
use crate::types::{BondId, NodeId};

/// The most nodes a support graph holds. The cooked bond table stores each end in 16 bits
/// (Data formats and schemas), and an assembly's graph is a few thousand nodes at most.
pub const MAX_SUPPORT_NODES: usize = 1 << 16;

/// A node of the graph: a chunk of an asset or an instance of an assembly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupportNode {
    /// Mass in kilograms; the stress pass (DEST-06) loads bonds with it.
    pub mass_kg: f32,
    /// Touches the ground or a parent structure, so it holds up what is joined to it.
    pub anchored: bool,
}

/// A bond between two nodes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bond {
    /// One end.
    pub a: NodeId,
    /// The other end.
    pub b: NodeId,
    /// Shared face area in square metres.
    pub area_m2: f32,
    /// Damage the bond takes before it breaks (area × material strength at cook time).
    pub strength: f32,
}

/// A support graph: nodes, bonds and, built once, each node's bonds.
///
/// Immutable once built; a destructible's runtime state is a [`BrokenBonds`] set beside it.
/// Two bonds may join the same pair of nodes (an assembly can bond two instances at two faces).
#[derive(Clone, Debug, PartialEq)]
pub struct SupportGraph {
    nodes: Vec<SupportNode>,
    bonds: Vec<Bond>,
    /// `incident[offsets[n]..offsets[n + 1]]` are node `n`'s bonds, in bond order.
    offsets: Vec<u32>,
    incident: Vec<BondId>,
}

impl SupportGraph {
    /// A graph over `nodes` joined by `bonds`, or [`DestructionError::InvalidGraph`] naming the
    /// first node or bond that cannot be used: more than [`MAX_SUPPORT_NODES`] nodes, an end past
    /// the node table, a bond from a node to itself, or a mass, area or strength that is negative
    /// or not finite.
    pub fn new(nodes: Vec<SupportNode>, bonds: Vec<Bond>) -> Result<Self, DestructionError> {
        if nodes.len() > MAX_SUPPORT_NODES {
            return Err(DestructionError::InvalidGraph(format!(
                "{} nodes, at most {MAX_SUPPORT_NODES}",
                nodes.len()
            )));
        }
        if bonds.len() > u32::MAX as usize {
            return Err(DestructionError::InvalidGraph(format!(
                "{} bonds, at most {}",
                bonds.len(),
                u32::MAX
            )));
        }
        for (i, node) in nodes.iter().enumerate() {
            if !(node.mass_kg.is_finite() && node.mass_kg >= 0.0) {
                return Err(DestructionError::InvalidGraph(format!(
                    "node {i}: mass_kg {} is not finite and non-negative",
                    node.mass_kg
                )));
            }
        }
        let count = nodes.len() as u32;
        let mut degree = vec![0u32; nodes.len() + 1];
        for (i, bond) in bonds.iter().enumerate() {
            for end in [bond.a, bond.b] {
                if end.0 >= count {
                    return Err(DestructionError::InvalidGraph(format!(
                        "bond {i}: node {} past the {count} nodes",
                        end.0
                    )));
                }
            }
            if bond.a == bond.b {
                return Err(DestructionError::InvalidGraph(format!(
                    "bond {i}: joins node {} to itself",
                    bond.a.0
                )));
            }
            for (name, value) in [("area_m2", bond.area_m2), ("strength", bond.strength)] {
                if !(value.is_finite() && value >= 0.0) {
                    return Err(DestructionError::InvalidGraph(format!(
                        "bond {i}: {name} {value} is not finite and non-negative"
                    )));
                }
            }
            degree[bond.a.0 as usize + 1] += 1;
            degree[bond.b.0 as usize + 1] += 1;
        }
        // Prefix sums give each node's first slot.
        for i in 1..degree.len() {
            degree[i] += degree[i - 1];
        }
        let offsets = degree;
        let mut cursor: Vec<u32> = offsets[..nodes.len()].to_vec();
        let mut incident = vec![BondId(0); bonds.len() * 2];
        for (i, bond) in bonds.iter().enumerate() {
            for end in [bond.a, bond.b] {
                let slot = &mut cursor[end.0 as usize];
                incident[*slot as usize] = BondId(i as u32);
                *slot += 1;
            }
        }
        Ok(Self {
            nodes,
            bonds,
            offsets,
            incident,
        })
    }

    /// The nodes, by [`NodeId`].
    pub fn nodes(&self) -> &[SupportNode] {
        &self.nodes
    }

    /// The bonds, by [`BondId`].
    pub fn bonds(&self) -> &[Bond] {
        &self.bonds
    }

    /// The number of nodes.
    pub fn node_count(&self) -> u32 {
        self.nodes.len() as u32
    }

    /// The number of bonds.
    pub fn bond_count(&self) -> u32 {
        self.bonds.len() as u32
    }

    /// One node, or [`DestructionError::BadNode`].
    pub fn node(&self, id: NodeId) -> Result<&SupportNode, DestructionError> {
        self.nodes
            .get(id.0 as usize)
            .ok_or(DestructionError::BadNode(id))
    }

    /// One bond, or [`DestructionError::BadBond`].
    pub fn bond(&self, id: BondId) -> Result<&Bond, DestructionError> {
        self.bonds
            .get(id.0 as usize)
            .ok_or(DestructionError::BadBond(id))
    }

    /// A node's bonds in bond order, broken or not, or [`DestructionError::BadNode`].
    pub fn bonds_of(&self, id: NodeId) -> Result<&[BondId], DestructionError> {
        if id.0 >= self.node_count() {
            return Err(DestructionError::BadNode(id));
        }
        let i = id.0 as usize;
        Ok(&self.incident[self.offsets[i] as usize..self.offsets[i + 1] as usize])
    }

    /// The node at the other end of `bond` from `from`. `from` must be one of its ends.
    pub fn other_end(&self, bond: BondId, from: NodeId) -> Result<NodeId, DestructionError> {
        let b = self.bond(bond)?;
        if b.a == from {
            Ok(b.b)
        } else if b.b == from {
            Ok(b.a)
        } else {
            Err(DestructionError::BadNode(from))
        }
    }
}

/// The bonds of one graph that have broken: a bitset sized to the graph's bond table.
///
/// The runtime state of an active destructible (one bit per bond, Memory) and what the log
/// records. Bonds never mend: there is no unbreak, only [`BrokenBonds::clear`] for reuse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenBonds {
    words: Vec<u64>,
    len: u32,
    broken: u32,
}

impl BrokenBonds {
    /// An empty set for a graph with `bond_count` bonds.
    pub fn new(bond_count: u32) -> Self {
        Self {
            words: vec![0; (bond_count as usize).div_ceil(64)],
            len: bond_count,
            broken: 0,
        }
    }

    /// An empty set sized for `graph`.
    pub fn for_graph(graph: &SupportGraph) -> Self {
        Self::new(graph.bond_count())
    }

    /// The number of bonds the set covers.
    pub fn len(&self) -> u32 {
        self.len
    }

    /// True when the set covers no bonds.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The number of broken bonds.
    pub fn broken_count(&self) -> u32 {
        self.broken
    }

    /// Breaks `bond`. Returns true if it was whole, false if it was already broken, or
    /// [`DestructionError::BadBond`] past the end of the set.
    pub fn break_bond(&mut self, bond: BondId) -> Result<bool, DestructionError> {
        if bond.0 >= self.len {
            return Err(DestructionError::BadBond(bond));
        }
        let (word, bit) = (bond.0 as usize / 64, bond.0 % 64);
        let mask = 1u64 << bit;
        let was_whole = self.words[word] & mask == 0;
        self.words[word] |= mask;
        if was_whole {
            self.broken += 1;
        }
        Ok(was_whole)
    }

    /// True when `bond` is broken. A bond past the end of the set reads as not broken.
    pub fn is_broken(&self, bond: BondId) -> bool {
        if bond.0 >= self.len {
            return false;
        }
        self.words[bond.0 as usize / 64] & (1u64 << (bond.0 % 64)) != 0
    }

    /// The broken bonds in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = BondId> + '_ {
        self.words.iter().enumerate().flat_map(|(w, &word)| {
            let mut bits = word;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                Some(BondId(w as u32 * 64 + bit))
            })
        })
    }

    /// Mends every bond, keeping the size, so a pooled state can be reused.
    pub fn clear(&mut self) {
        self.words.fill(0);
        self.broken = 0;
    }

    /// Checks that the set was sized for `graph`.
    pub fn check_for(&self, graph: &SupportGraph) -> Result<(), DestructionError> {
        if self.len != graph.bond_count() {
            return Err(DestructionError::BondSetMismatch {
                expected: graph.bond_count(),
                found: self.len,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(anchored: bool) -> SupportNode {
        SupportNode {
            mass_kg: 10.0,
            anchored,
        }
    }

    fn bond(a: u32, b: u32) -> Bond {
        Bond {
            a: NodeId(a),
            b: NodeId(b),
            area_m2: 1.0,
            strength: 100.0,
        }
    }

    #[test]
    fn a_graph_lists_each_nodes_bonds_in_bond_order() {
        let graph = SupportGraph::new(
            vec![node(true), node(false), node(false)],
            vec![bond(0, 1), bond(1, 2), bond(2, 0), bond(0, 1)],
        )
        .unwrap();
        assert_eq!(
            graph.bonds_of(NodeId(0)).unwrap(),
            &[BondId(0), BondId(2), BondId(3)]
        );
        assert_eq!(
            graph.bonds_of(NodeId(1)).unwrap(),
            &[BondId(0), BondId(1), BondId(3)]
        );
        assert_eq!(graph.bonds_of(NodeId(2)).unwrap(), &[BondId(1), BondId(2)]);
        assert_eq!(graph.other_end(BondId(1), NodeId(2)), Ok(NodeId(1)));
        assert_eq!(
            graph.other_end(BondId(1), NodeId(0)),
            Err(DestructionError::BadNode(NodeId(0)))
        );
        assert_eq!(
            graph.bonds_of(NodeId(3)),
            Err(DestructionError::BadNode(NodeId(3)))
        );
        assert_eq!(
            graph.bond(BondId(4)),
            Err(DestructionError::BadBond(BondId(4)))
        );
    }

    #[test]
    fn a_graph_that_cannot_be_used_is_refused_with_its_fault() {
        let cases: Vec<(Vec<SupportNode>, Vec<Bond>, &str)> = vec![
            (
                vec![node(true)],
                vec![bond(0, 1)],
                "bond 0: node 1 past the 1 nodes",
            ),
            (
                vec![node(true), node(false)],
                vec![bond(1, 1)],
                "joins node 1 to itself",
            ),
            (
                vec![node(true), node(false)],
                vec![Bond {
                    strength: f32::NAN,
                    ..bond(0, 1)
                }],
                "bond 0: strength NaN",
            ),
            (
                vec![node(true), node(false)],
                vec![Bond {
                    area_m2: -1.0,
                    ..bond(0, 1)
                }],
                "bond 0: area_m2 -1",
            ),
            (
                vec![
                    node(true),
                    SupportNode {
                        mass_kg: f32::INFINITY,
                        anchored: false,
                    },
                ],
                vec![],
                "node 1: mass_kg inf",
            ),
            (
                vec![node(false); MAX_SUPPORT_NODES + 1],
                vec![],
                "65537 nodes, at most 65536",
            ),
        ];
        for (nodes, bonds, want) in cases {
            match SupportGraph::new(nodes, bonds) {
                Err(DestructionError::InvalidGraph(text)) => {
                    assert!(text.contains(want), "{text:?} should contain {want:?}")
                }
                other => panic!("expected InvalidGraph({want:?}), got {other:?}"),
            }
        }
        // The largest graph is fine.
        assert!(SupportGraph::new(vec![node(false); MAX_SUPPORT_NODES], vec![]).is_ok());
    }

    #[test]
    fn broken_bonds_count_each_bond_once_and_iterate_in_order() {
        let mut set = BrokenBonds::new(130);
        assert_eq!(set.len(), 130);
        assert_eq!(set.break_bond(BondId(129)), Ok(true));
        assert_eq!(set.break_bond(BondId(3)), Ok(true));
        assert_eq!(set.break_bond(BondId(64)), Ok(true));
        assert_eq!(set.break_bond(BondId(3)), Ok(false));
        assert_eq!(set.broken_count(), 3);
        assert_eq!(
            set.break_bond(BondId(130)),
            Err(DestructionError::BadBond(BondId(130)))
        );
        assert!(set.is_broken(BondId(64)));
        assert!(!set.is_broken(BondId(65)));
        assert!(!set.is_broken(BondId(9_999)));
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            vec![BondId(3), BondId(64), BondId(129)]
        );
        set.clear();
        assert_eq!(set.broken_count(), 0);
        assert_eq!(set.iter().count(), 0);
        assert_eq!(set.len(), 130);
    }

    #[test]
    fn a_set_sized_for_another_graph_is_refused() {
        let graph = SupportGraph::new(vec![node(true), node(false)], vec![bond(0, 1)]).unwrap();
        assert_eq!(BrokenBonds::for_graph(&graph).check_for(&graph), Ok(()));
        assert_eq!(
            BrokenBonds::new(2).check_for(&graph),
            Err(DestructionError::BondSetMismatch {
                expected: 1,
                found: 2
            })
        );
    }
}
