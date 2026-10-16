//! Typed dependency edges between assets.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::id::AssetId;

/// How one asset needs another.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum EdgeKind {
    /// The referrer cannot work without it; streaming loads both together.
    Hard,
    /// Loaded on demand.
    Soft,
    /// Only the cook reads it, such as a buffer a glTF file names.
    Build,
}

impl EdgeKind {
    fn bit(self) -> u8 {
        match self {
            EdgeKind::Hard => 1,
            EdgeKind::Soft => 2,
            EdgeKind::Build => 4,
        }
    }
}

/// A set of [`EdgeKind`]s to follow.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct EdgeMask(u8);

impl EdgeMask {
    pub const HARD: Self = Self(1);
    pub const SOFT: Self = Self(2);
    pub const BUILD: Self = Self(4);
    /// Hard and build edges: what a cook must order.
    pub const COOK: Self = Self(1 | 4);
    pub const ALL: Self = Self(7);

    pub fn contains(self, kind: EdgeKind) -> bool {
        self.0 & kind.bit() != 0
    }

    pub fn with(self, kind: EdgeKind) -> Self {
        Self(self.0 | kind.bit())
    }
}

/// A cycle of hard or build edges, which a cook cannot order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CycleError(pub Vec<AssetId>);

/// Forward and reverse adjacency with edge kinds. Iteration order is sorted by id.
#[derive(Clone, Debug, Default)]
pub struct DependencyGraph {
    forward: BTreeMap<AssetId, BTreeSet<(AssetId, EdgeKind)>>,
    reverse: BTreeMap<AssetId, BTreeSet<(AssetId, EdgeKind)>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces every outgoing edge of `id`.
    pub fn set_edges(&mut self, id: AssetId, edges: &[(AssetId, EdgeKind)]) {
        if let Some(old) = self.forward.remove(&id) {
            for (to, kind) in old {
                if let Some(set) = self.reverse.get_mut(&to) {
                    set.remove(&(id, kind));
                    if set.is_empty() {
                        self.reverse.remove(&to);
                    }
                }
            }
        }
        let set: BTreeSet<(AssetId, EdgeKind)> = edges.iter().copied().collect();
        for (to, kind) in &set {
            self.reverse.entry(*to).or_default().insert((id, *kind));
        }
        if !set.is_empty() {
            self.forward.insert(id, set);
        }
    }

    /// Drops `id`'s outgoing edges. Edges into it stay, so referrers can report it missing.
    pub fn remove(&mut self, id: AssetId) {
        self.set_edges(id, &[]);
    }

    /// Outgoing edges of `id` with their kinds.
    pub fn edges(&self, id: AssetId) -> Vec<(AssetId, EdgeKind)> {
        self.forward
            .get(&id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn dependencies(&self, id: AssetId, kinds: EdgeMask) -> Vec<AssetId> {
        Self::follow(self.forward.get(&id), kinds)
    }

    pub fn dependents(&self, id: AssetId, kinds: EdgeMask) -> Vec<AssetId> {
        Self::follow(self.reverse.get(&id), kinds)
    }

    fn follow(set: Option<&BTreeSet<(AssetId, EdgeKind)>>, kinds: EdgeMask) -> Vec<AssetId> {
        let mut out: Vec<AssetId> = set
            .into_iter()
            .flatten()
            .filter(|(_, kind)| kinds.contains(*kind))
            .map(|(id, _)| *id)
            .collect();
        out.dedup();
        out
    }

    /// Every asset reachable from `roots` over `kinds`, roots included, within `max_depth`
    /// steps. Sorted by id.
    pub fn closure(&self, roots: &[AssetId], kinds: EdgeMask, max_depth: u32) -> Vec<AssetId> {
        Self::walk(roots, max_depth, |id| self.dependencies(id, kinds))
    }

    /// Every asset that reaches one of `roots` over `kinds`, roots included.
    pub fn reverse_closure(&self, roots: &[AssetId], kinds: EdgeMask) -> Vec<AssetId> {
        Self::walk(roots, u32::MAX, |id| self.dependents(id, kinds))
    }

    fn walk(
        roots: &[AssetId],
        max_depth: u32,
        next: impl Fn(AssetId) -> Vec<AssetId>,
    ) -> Vec<AssetId> {
        let mut seen: BTreeSet<AssetId> = roots.iter().copied().collect();
        let mut queue: VecDeque<(AssetId, u32)> = roots.iter().map(|id| (*id, 0)).collect();
        while let Some((id, depth)) = queue.pop_front() {
            if depth >= max_depth {
                continue;
            }
            for dep in next(id) {
                if seen.insert(dep) {
                    queue.push_back((dep, depth + 1));
                }
            }
        }
        seen.into_iter().collect()
    }

    /// Dependencies before dependents, for every asset reachable from `roots` over `kinds`.
    /// Ties are broken by id, so the order is the same on every machine.
    pub fn topo_order(
        &self,
        roots: &[AssetId],
        kinds: EdgeMask,
    ) -> Result<Vec<AssetId>, CycleError> {
        let nodes = self.closure(roots, kinds, u32::MAX);
        let set: BTreeSet<AssetId> = nodes.iter().copied().collect();
        let mut pending: BTreeMap<AssetId, usize> = nodes
            .iter()
            .map(|id| {
                let count = self
                    .dependencies(*id, kinds)
                    .into_iter()
                    .filter(|dep| set.contains(dep) && dep != id)
                    .count();
                (*id, count)
            })
            .collect();
        let mut ready: BTreeSet<AssetId> = pending
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut order = Vec::with_capacity(nodes.len());
        while let Some(id) = ready.pop_first() {
            order.push(id);
            pending.remove(&id);
            for dependent in self.dependents(id, kinds) {
                if let Some(count) = pending.get_mut(&dependent) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        ready.insert(dependent);
                    }
                }
            }
        }
        if order.len() == nodes.len() && !nodes.iter().any(|id| self.self_loop(*id, kinds)) {
            Ok(order)
        } else {
            let cycle = self
                .cycles(kinds)
                .into_iter()
                .find(|cycle| cycle.iter().any(|id| set.contains(id)))
                .unwrap_or_else(|| pending.keys().copied().collect());
            Err(CycleError(cycle))
        }
    }

    fn self_loop(&self, id: AssetId, kinds: EdgeMask) -> bool {
        self.dependencies(id, kinds).contains(&id)
    }

    /// Every cycle over `kinds` (Tarjan's strongly connected components of more than one
    /// asset, or an asset that needs itself). Each cycle is sorted, and so is the list.
    pub fn cycles(&self, kinds: EdgeMask) -> Vec<Vec<AssetId>> {
        let nodes: Vec<AssetId> = self.forward.keys().copied().collect();
        let mut tarjan = Tarjan {
            graph: self,
            kinds,
            index: BTreeMap::new(),
            low: BTreeMap::new(),
            stack: Vec::new(),
            on_stack: BTreeSet::new(),
            next: 0,
            out: Vec::new(),
        };
        for node in nodes {
            if !tarjan.index.contains_key(&node) {
                tarjan.strong_connect(node);
            }
        }
        let mut out = tarjan.out;
        for cycle in &mut out {
            cycle.sort();
        }
        out.sort();
        out
    }

    /// Every edge whose target is not in `known`, as `(from, to, kind)`.
    pub fn dangling(&self, known: impl Fn(AssetId) -> bool) -> Vec<(AssetId, AssetId, EdgeKind)> {
        self.forward
            .iter()
            .flat_map(|(from, set)| set.iter().map(move |(to, kind)| (*from, *to, *kind)))
            .filter(|(_, to, _)| !known(*to))
            .collect()
    }
}

/// Iterative Tarjan, so a long dependency chain cannot overflow the stack.
struct Tarjan<'a> {
    graph: &'a DependencyGraph,
    kinds: EdgeMask,
    index: BTreeMap<AssetId, usize>,
    low: BTreeMap<AssetId, usize>,
    stack: Vec<AssetId>,
    on_stack: BTreeSet<AssetId>,
    next: usize,
    out: Vec<Vec<AssetId>>,
}

impl Tarjan<'_> {
    fn strong_connect(&mut self, root: AssetId) {
        // Each frame: the node and the dependencies still to visit.
        let mut frames: Vec<(AssetId, Vec<AssetId>)> = Vec::new();
        self.visit(root, &mut frames);
        while let Some((node, pending)) = frames.last_mut() {
            let node = *node;
            if let Some(next) = pending.pop() {
                if !self.index.contains_key(&next) {
                    self.visit(next, &mut frames);
                } else if self.on_stack.contains(&next) {
                    let low = self.low[&node].min(self.index[&next]);
                    self.low.insert(node, low);
                }
                continue;
            }
            frames.pop();
            if let Some((parent, _)) = frames.last() {
                let low = self.low[parent].min(self.low[&node]);
                self.low.insert(*parent, low);
            }
            if self.low[&node] == self.index[&node] {
                let mut component = Vec::new();
                while let Some(top) = self.stack.pop() {
                    self.on_stack.remove(&top);
                    component.push(top);
                    if top == node {
                        break;
                    }
                }
                if component.len() > 1 || self.graph.self_loop(node, self.kinds) {
                    self.out.push(component);
                }
            }
        }
    }

    fn visit(&mut self, node: AssetId, frames: &mut Vec<(AssetId, Vec<AssetId>)>) {
        self.index.insert(node, self.next);
        self.low.insert(node, self.next);
        self.next += 1;
        self.stack.push(node);
        self.on_stack.insert(node);
        let mut deps = self.graph.dependencies(node, self.kinds);
        deps.reverse();
        frames.push((node, deps));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> AssetId {
        AssetId(n)
    }

    #[test]
    fn edges_closures_and_order() {
        let mut graph = DependencyGraph::new();
        // 1 (material) -> 2 (texture) hard; 3 (scene) -> 1 hard, 3 -> 4 (buffer) build;
        // 5 (mission) -> 3 soft.
        graph.set_edges(id(1), &[(id(2), EdgeKind::Hard)]);
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard), (id(4), EdgeKind::Build)]);
        graph.set_edges(id(5), &[(id(3), EdgeKind::Soft)]);
        assert_eq!(graph.dependencies(id(3), EdgeMask::ALL), [id(1), id(4)]);
        assert_eq!(graph.dependencies(id(3), EdgeMask::HARD), [id(1)]);
        assert_eq!(graph.dependents(id(2), EdgeMask::ALL), [id(1)]);
        assert_eq!(
            graph.closure(&[id(5)], EdgeMask::HARD, u32::MAX),
            [id(5)],
            "soft edges stop a hard closure"
        );
        assert_eq!(
            graph.closure(&[id(3)], EdgeMask::COOK, u32::MAX),
            [id(1), id(2), id(3), id(4)]
        );
        assert_eq!(
            graph.closure(&[id(3)], EdgeMask::COOK, 1),
            [id(1), id(3), id(4)]
        );
        assert_eq!(
            graph.reverse_closure(&[id(2)], EdgeMask::ALL),
            [id(1), id(2), id(3), id(5)]
        );
        let order = graph.topo_order(&[id(3)], EdgeMask::COOK).unwrap();
        let at = |n| order.iter().position(|x| *x == id(n)).unwrap();
        assert!(at(2) < at(1) && at(1) < at(3) && at(4) < at(3));
        graph.set_edges(id(1), &[]);
        assert!(graph.dependents(id(2), EdgeMask::ALL).is_empty());
        assert_eq!(
            graph.dangling(|x| x != id(4)),
            [(id(3), id(4), EdgeKind::Build)]
        );
    }

    #[test]
    fn hard_cycles_are_found_and_block_ordering() {
        let mut graph = DependencyGraph::new();
        graph.set_edges(id(1), &[(id(2), EdgeKind::Hard)]);
        graph.set_edges(id(2), &[(id(3), EdgeKind::Hard)]);
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard), (id(4), EdgeKind::Hard)]);
        graph.set_edges(id(5), &[(id(5), EdgeKind::Hard)]);
        graph.set_edges(id(6), &[(id(7), EdgeKind::Soft)]);
        graph.set_edges(id(7), &[(id(6), EdgeKind::Soft)]);
        assert_eq!(
            graph.cycles(EdgeMask::HARD),
            vec![vec![id(1), id(2), id(3)], vec![id(5)]]
        );
        assert_eq!(graph.cycles(EdgeMask::ALL).len(), 3, "soft cycle too");
        assert_eq!(
            graph.topo_order(&[id(1)], EdgeMask::HARD).unwrap_err(),
            CycleError(vec![id(1), id(2), id(3)])
        );
        assert!(graph.topo_order(&[id(5)], EdgeMask::HARD).is_err());
        assert!(graph.topo_order(&[id(6)], EdgeMask::HARD).is_ok());
    }

    #[test]
    fn a_long_chain_does_not_overflow() {
        let mut graph = DependencyGraph::new();
        for n in 1..20_000u128 {
            graph.set_edges(id(n), &[(id(n + 1), EdgeKind::Hard)]);
        }
        assert!(graph.cycles(EdgeMask::HARD).is_empty());
        assert_eq!(
            graph.topo_order(&[id(1)], EdgeMask::HARD).unwrap().len(),
            20_000
        );
    }
}
