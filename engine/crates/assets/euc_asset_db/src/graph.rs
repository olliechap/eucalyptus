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

/// A batch that changes more than this many assets, or more than an eighth of the graph's
/// assets with edges when that is larger, ends with a full pass rather than incremental cycle
/// upkeep. It changes the cost, never the result.
pub const FULL_PASS_MIN: usize = 4_096;

/// What [`DependencyGraph::end_batch`] (or a change outside a batch) did to keep the cook
/// cycles up to date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CycleUpkeep {
    /// Assets whose hard or build edges changed.
    pub changed: usize,
    /// Assets the upkeep ran Tarjan over (every asset with edges on a full pass).
    pub examined: usize,
    /// Whether it ran a full pass.
    pub full_pass: bool,
}

/// The cycles over hard and build edges, kept up to date as edges change.
#[derive(Clone, Debug, Default)]
struct CookCycles {
    /// Each asset on a cycle, mapped to its cycle's smallest id.
    member: BTreeMap<AssetId, AssetId>,
    /// Each cycle by its smallest id, members sorted.
    cycles: BTreeMap<AssetId, Vec<AssetId>>,
}

/// Changes collected inside a batch.
#[derive(Clone, Debug, Default)]
struct Pending {
    /// Assets whose hard or build targets changed.
    changed: BTreeSet<AssetId>,
    /// Hard or build edges `(from, to)` added, as targets: an edge added and removed again in
    /// the batch stays listed, which only costs a walk.
    added: BTreeSet<(AssetId, AssetId)>,
}

/// Forward and reverse adjacency with edge kinds. Iteration order is sorted by id.
///
/// The graph keeps its cook cycles (over [`EdgeMask::COOK`]) up to date as edges change, so
/// [`DependencyGraph::cook_cycles`] never makes a pass over the whole graph. One step of upkeep
/// takes the assets whose hard or build edges changed and the edges added, and:
///
/// 1. R is the members of every stored cycle that holds a changed asset.
/// 2. For each added edge u→v, the dependents of u and the dependencies of v are walked in
///    lockstep, one asset per step; when one walk ends, the other runs inside the finished set,
///    which gives fwd(v) ∩ bwd(u), the assets on a cycle through u→v. That joins R. An edge
///    whose u has no cook dependents or whose v has no cook dependencies is skipped, unless
///    u = v.
/// 3. Tarjan runs on the subgraph R induces, in id order.
/// 4. Every stored cycle with a member in R is dropped, and each component found with more
///    than one member, or a self-loop, is stored.
///
/// Why that is the full answer: a cycle of the new graph that uses an added edge u→v lies in
/// fwd(v) ∩ bwd(u), so all of it is in R. Any other cycle of the new graph uses only edges the
/// old graph had, so it lies inside an old cycle; if that old cycle holds a changed asset all
/// of it is in R, and if not its edges are unchanged. An old cycle that is kept but meets R
/// through step 2 is inside a new cycle through an added edge, so all of it is in R too. So
/// every stored cycle that is dropped is recomputed whole, from edges that all lie inside R,
/// and every stored cycle that is kept is still a strongly connected component. A cycle is
/// keyed by its smallest id and its members are sorted, so the result does not depend on the
/// order of the edits or on how they were batched; it always equals
/// [`DependencyGraph::cycles`]`(EdgeMask::COOK)`.
#[derive(Clone, Debug, Default)]
pub struct DependencyGraph {
    forward: BTreeMap<AssetId, BTreeSet<(AssetId, EdgeKind)>>,
    reverse: BTreeMap<AssetId, BTreeSet<(AssetId, EdgeKind)>>,
    cook: CookCycles,
    /// How deep [`DependencyGraph::begin_batch`] is nested.
    batch_depth: u32,
    pending: Pending,
    /// Overrides [`FULL_PASS_MIN`] in tests.
    full_pass_min: Option<usize>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces every outgoing edge of `id`. Outside a batch the cook cycles are brought up to
    /// date at once; inside one the change waits for the outermost [`Self::end_batch`].
    pub fn set_edges(&mut self, id: AssetId, edges: &[(AssetId, EdgeKind)]) {
        let old_cook = self.cook_targets(id);
        self.replace_edges(id, edges);
        let new_cook = self.cook_targets(id);
        if old_cook == new_cook {
            return;
        }
        self.pending.changed.insert(id);
        for to in new_cook.difference(&old_cook) {
            self.pending.added.insert((id, *to));
        }
        if self.batch_depth == 0 {
            self.apply_pending(false);
        }
    }

    /// The distinct targets of `id`'s hard and build edges.
    fn cook_targets(&self, id: AssetId) -> BTreeSet<AssetId> {
        self.cook_out(id).collect()
    }

    /// Targets of `id`'s hard and build edges, in id order (one twice when both kinds name it).
    fn cook_out(&self, id: AssetId) -> impl Iterator<Item = AssetId> + '_ {
        Self::cook_of(self.forward.get(&id))
    }

    /// Assets with a hard or build edge to `id`, in id order (one twice when both kinds do).
    fn cook_in(&self, id: AssetId) -> impl Iterator<Item = AssetId> + '_ {
        Self::cook_of(self.reverse.get(&id))
    }

    fn cook_of(set: Option<&BTreeSet<(AssetId, EdgeKind)>>) -> impl Iterator<Item = AssetId> + '_ {
        set.into_iter()
            .flatten()
            .filter(|(_, kind)| EdgeMask::COOK.contains(*kind))
            .map(|(id, _)| *id)
    }

    fn replace_edges(&mut self, id: AssetId, edges: &[(AssetId, EdgeKind)]) {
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

    /// Starts a batch: edge changes until the matching [`Self::end_batch`] are applied to the
    /// cook cycles together. Batches nest; until the outermost ends, [`Self::cook_cycles`] and
    /// [`Self::on_cook_cycle`] answer for the graph as it was before the batch.
    pub fn begin_batch(&mut self) {
        self.batch_depth += 1;
    }

    /// Ends a batch. The outermost end brings the cook cycles up to date, by a full pass when
    /// the batch changed more than `max(`[`FULL_PASS_MIN`]`, assets with edges / 8)` assets;
    /// either way the result is the same. An inner end does nothing and reports nothing.
    pub fn end_batch(&mut self) -> CycleUpkeep {
        self.end_batch_with(false)
    }

    /// [`Self::end_batch`], with a full pass at the outermost end whatever the batch's size.
    /// An open that has just read every edge uses it.
    pub(crate) fn end_batch_full(&mut self) -> CycleUpkeep {
        self.end_batch_with(true)
    }

    fn end_batch_with(&mut self, full: bool) -> CycleUpkeep {
        assert!(self.batch_depth > 0, "end_batch without begin_batch");
        self.batch_depth -= 1;
        if self.batch_depth > 0 {
            return CycleUpkeep::default();
        }
        self.apply_pending(full)
    }

    /// Every cycle over hard and build edges, as [`Self::cycles`]`(EdgeMask::COOK)` gives
    /// them (each sorted, the list sorted), from the index kept up to date with no pass.
    pub fn cook_cycles(&self) -> Vec<Vec<AssetId>> {
        self.cook.cycles.values().cloned().collect()
    }

    /// Whether `id` is on a cycle of hard or build edges.
    pub fn on_cook_cycle(&self, id: AssetId) -> bool {
        self.cook.member.contains_key(&id)
    }

    /// One step of cycle upkeep over the pending changes (see the type's doc comment).
    fn apply_pending(&mut self, force_full: bool) -> CycleUpkeep {
        let pending = std::mem::take(&mut self.pending);
        let changed = pending.changed.len();
        if changed == 0 && !force_full {
            return CycleUpkeep::default();
        }
        let threshold = self
            .full_pass_min
            .unwrap_or(FULL_PASS_MIN)
            .max(self.forward.len() / 8);
        if force_full || changed > threshold {
            let cycles = self.cycles(EdgeMask::COOK);
            self.cook = CookCycles::default();
            for cycle in cycles {
                self.store_cycle(cycle);
            }
            return CycleUpkeep {
                changed,
                examined: self.forward.len(),
                full_pass: true,
            };
        }
        // 1. Every member of a stored cycle that holds a changed asset.
        let mut region: BTreeSet<AssetId> = BTreeSet::new();
        for id in &pending.changed {
            if let Some(key) = self.cook.member.get(id) {
                region.extend(self.cook.cycles[key].iter().copied());
            }
        }
        // 2. The assets on a cycle through each added edge.
        for (u, v) in &pending.added {
            if u == v {
                region.insert(*u);
                continue;
            }
            if self.cook_in(*u).next().is_none() || self.cook_out(*v).next().is_none() {
                continue;
            }
            region.extend(self.through(*u, *v));
        }
        // 3. Tarjan on the subgraph the region induces.
        let found = self.components(&region);
        // 4. Drop every stored cycle that meets the region, then store what was found.
        let dropped: BTreeSet<AssetId> = region
            .iter()
            .filter_map(|id| self.cook.member.get(id).copied())
            .collect();
        for key in dropped {
            if let Some(members) = self.cook.cycles.remove(&key) {
                for member in members {
                    self.cook.member.remove(&member);
                }
            }
        }
        for cycle in found {
            self.store_cycle(cycle);
        }
        CycleUpkeep {
            changed,
            examined: region.len(),
            full_pass: false,
        }
    }

    fn store_cycle(&mut self, cycle: Vec<AssetId>) {
        let key = cycle[0];
        for member in &cycle {
            self.cook.member.insert(*member, key);
        }
        self.cook.cycles.insert(key, cycle);
    }

    /// fwd(v) ∩ bwd(u) over hard and build edges: every asset on a cycle through u→v. The two
    /// walks go in lockstep, one asset each per step, so the cost follows the smaller side;
    /// when one ends, the other runs again inside the finished set.
    fn through(&self, u: AssetId, v: AssetId) -> BTreeSet<AssetId> {
        let mut back = Walk::new(u);
        let mut ahead = Walk::new(v);
        loop {
            if !back.step(|id| self.cook_in(id)) {
                let within = back.seen;
                return Walk::inside(v, &within, |id| self.cook_out(id));
            }
            if !ahead.step(|id| self.cook_out(id)) {
                let within = ahead.seen;
                return Walk::inside(u, &within, |id| self.cook_in(id));
            }
        }
    }

    /// Cycles among `region` over hard and build edges between its members, each sorted, in
    /// id order.
    fn components(&self, region: &BTreeSet<AssetId>) -> Vec<Vec<AssetId>> {
        let mut tarjan = Tarjan::new(self, EdgeMask::COOK, Some(region));
        for node in region {
            if !tarjan.index.contains_key(node) {
                tarjan.strong_connect(*node);
            }
        }
        let mut out = tarjan.out;
        for cycle in &mut out {
            cycle.sort();
        }
        out.sort();
        out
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
        let mut tarjan = Tarjan::new(self, kinds, None);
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

/// A breadth-first walk that takes one asset per step.
struct Walk {
    seen: BTreeSet<AssetId>,
    queue: VecDeque<AssetId>,
}

impl Walk {
    fn new(start: AssetId) -> Self {
        Self {
            seen: BTreeSet::from([start]),
            queue: VecDeque::from([start]),
        }
    }

    /// Visits the next asset; false once the walk has ended.
    fn step<I: Iterator<Item = AssetId>>(&mut self, next: impl Fn(AssetId) -> I) -> bool {
        let Some(id) = self.queue.pop_front() else {
            return false;
        };
        for to in next(id) {
            if self.seen.insert(to) {
                self.queue.push_back(to);
            }
        }
        true
    }

    /// Every asset `start` reaches over `next` without leaving `within`, `start` included when
    /// it is in `within`.
    fn inside<I: Iterator<Item = AssetId>>(
        start: AssetId,
        within: &BTreeSet<AssetId>,
        next: impl Fn(AssetId) -> I,
    ) -> BTreeSet<AssetId> {
        if !within.contains(&start) {
            return BTreeSet::new();
        }
        let mut walk = Walk::new(start);
        while let Some(id) = walk.queue.pop_front() {
            for to in next(id) {
                if within.contains(&to) && walk.seen.insert(to) {
                    walk.queue.push_back(to);
                }
            }
        }
        walk.seen
    }
}

/// Iterative Tarjan, so a long dependency chain cannot overflow the stack.
struct Tarjan<'a> {
    graph: &'a DependencyGraph,
    kinds: EdgeMask,
    /// When set, only these assets and the edges between them.
    within: Option<&'a BTreeSet<AssetId>>,
    index: BTreeMap<AssetId, usize>,
    low: BTreeMap<AssetId, usize>,
    stack: Vec<AssetId>,
    on_stack: BTreeSet<AssetId>,
    next: usize,
    out: Vec<Vec<AssetId>>,
}

impl<'a> Tarjan<'a> {
    fn new(
        graph: &'a DependencyGraph,
        kinds: EdgeMask,
        within: Option<&'a BTreeSet<AssetId>>,
    ) -> Self {
        Self {
            graph,
            kinds,
            within,
            index: BTreeMap::new(),
            low: BTreeMap::new(),
            stack: Vec::new(),
            on_stack: BTreeSet::new(),
            next: 0,
            out: Vec::new(),
        }
    }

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
        if let Some(within) = self.within {
            deps.retain(|dep| within.contains(dep));
        }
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

    /// A small xorshift, so the edits are the same on every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn assert_matches_full_pass(graph: &DependencyGraph, what: &str) {
        let full = graph.cycles(EdgeMask::COOK);
        assert_eq!(graph.cook_cycles(), full, "{what}");
        let members: BTreeSet<AssetId> = full.iter().flatten().copied().collect();
        for n in 0..=64u128 {
            assert_eq!(
                graph.on_cook_cycle(id(n)),
                members.contains(&id(n)),
                "{what}: {n}"
            );
        }
    }

    /// Random edges for one of 64 assets (ids 1 to 64): 0 to 4 of them, hard, soft or build,
    /// sometimes to itself.
    fn random_edges(rng: &mut Rng) -> Vec<(AssetId, EdgeKind)> {
        (0..rng.below(5))
            .map(|_| {
                let kind = match rng.below(20) {
                    0..=8 => EdgeKind::Hard,
                    9..=13 => EdgeKind::Build,
                    _ => EdgeKind::Soft,
                };
                (id(1 + rng.below(64) as u128), kind)
            })
            .collect()
    }

    #[test]
    fn incremental_cycles_match_a_full_pass() {
        for full_pass_min in [1, usize::MAX] {
            for batched in [false, true] {
                let what = format!("full pass over {full_pass_min}, batched {batched}");
                let mut graph = DependencyGraph::new();
                graph.full_pass_min = Some(full_pass_min);
                let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ full_pass_min as u64);
                let mut edits = 0;
                let mut full_passes = 0;
                while edits < 10_000 {
                    if !batched {
                        let node = id(1 + rng.below(64) as u128);
                        graph.set_edges(node, &random_edges(&mut rng));
                        edits += 1;
                        assert_matches_full_pass(&graph, &format!("{what}, edit {edits}"));
                        continue;
                    }
                    let before = graph.cook_cycles();
                    let size = 1 + rng.below(32) as usize;
                    graph.begin_batch();
                    for k in 0..size {
                        // A nested batch now and then: only the outermost end applies.
                        let nested = k == size / 2 && rng.below(4) == 0;
                        if nested {
                            graph.begin_batch();
                        }
                        let node = id(1 + rng.below(64) as u128);
                        graph.set_edges(node, &random_edges(&mut rng));
                        if nested {
                            assert_eq!(graph.end_batch(), CycleUpkeep::default());
                        }
                        assert_eq!(graph.cook_cycles(), before, "{what}: inside a batch");
                    }
                    edits += size;
                    let upkeep = graph.end_batch();
                    assert!(upkeep.changed <= size);
                    full_passes += upkeep.full_pass as usize;
                    assert_matches_full_pass(&graph, &format!("{what}, after edit {edits}"));
                }
                if batched {
                    // The low threshold sends big batches to a full pass; the high one never.
                    assert_eq!(full_passes > 0, full_pass_min == 1, "{what}");
                }
                assert!(!graph.cook_cycles().is_empty(), "{what}: dense with cycles");
            }
        }
    }

    #[test]
    fn a_closing_edge_is_found_and_its_removal_clears_it() {
        let mut graph = DependencyGraph::new();
        graph.set_edges(id(1), &[(id(2), EdgeKind::Hard)]);
        graph.set_edges(id(2), &[(id(3), EdgeKind::Build)]);
        assert!(graph.cook_cycles().is_empty());
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard), (id(4), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles(), [vec![id(1), id(2), id(3)]]);
        assert!(graph.on_cook_cycle(id(2)));
        assert!(!graph.on_cook_cycle(id(4)));
        graph.set_edges(id(3), &[(id(4), EdgeKind::Hard)]);
        assert!(graph.cook_cycles().is_empty());
        assert!(!graph.on_cook_cycle(id(1)));
        // Removing an asset's edges opens a cycle the same way.
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles().len(), 1);
        graph.remove(id(1));
        assert!(graph.cook_cycles().is_empty());
    }

    #[test]
    fn cycles_merge_and_split() {
        let mut graph = DependencyGraph::new();
        graph.set_edges(id(1), &[(id(2), EdgeKind::Hard)]);
        graph.set_edges(id(2), &[(id(1), EdgeKind::Hard)]);
        graph.set_edges(id(3), &[(id(4), EdgeKind::Hard)]);
        graph.set_edges(id(4), &[(id(3), EdgeKind::Hard)]);
        let two = vec![vec![id(1), id(2)], vec![id(3), id(4)]];
        assert_eq!(graph.cook_cycles(), two);
        // 2 → 3 and 4 → 1 join them, in one batch.
        graph.begin_batch();
        graph.set_edges(id(2), &[(id(1), EdgeKind::Hard), (id(3), EdgeKind::Build)]);
        graph.set_edges(id(4), &[(id(3), EdgeKind::Hard), (id(1), EdgeKind::Hard)]);
        assert_eq!(
            graph.cook_cycles(),
            two,
            "answers for the graph before the batch"
        );
        let upkeep = graph.end_batch();
        assert_eq!(upkeep.changed, 2);
        assert!(!upkeep.full_pass);
        assert_eq!(graph.cook_cycles(), [vec![id(1), id(2), id(3), id(4)]]);
        // Dropping 4 → 1 splits them again, one edit at a time.
        graph.set_edges(id(4), &[(id(3), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles(), two);
        // Dropping 2 → 1 leaves one.
        graph.set_edges(id(2), &[(id(3), EdgeKind::Build)]);
        assert_eq!(graph.cook_cycles(), [vec![id(3), id(4)]]);
        assert_eq!(graph.cook_cycles(), graph.cycles(EdgeMask::COOK));
    }

    #[test]
    fn soft_edges_never_make_a_cook_cycle() {
        let mut graph = DependencyGraph::new();
        graph.set_edges(id(1), &[(id(2), EdgeKind::Soft)]);
        graph.set_edges(id(2), &[(id(1), EdgeKind::Soft)]);
        assert!(graph.cook_cycles().is_empty());
        // One soft edge in a loop of hard ones is still no cook cycle.
        graph.set_edges(id(2), &[(id(3), EdgeKind::Hard)]);
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard)]);
        assert!(graph.cook_cycles().is_empty());
        assert_eq!(graph.cycles(EdgeMask::ALL).len(), 1);
        // Made a build edge, it is one.
        graph.set_edges(id(1), &[(id(2), EdgeKind::Build)]);
        assert_eq!(graph.cook_cycles(), [vec![id(1), id(2), id(3)]]);
        // Back to soft, gone; a soft edge added beside a hard one changes nothing.
        graph.set_edges(id(1), &[(id(2), EdgeKind::Soft)]);
        assert!(graph.cook_cycles().is_empty());
        graph.set_edges(id(3), &[(id(1), EdgeKind::Hard), (id(1), EdgeKind::Soft)]);
        assert!(graph.cook_cycles().is_empty());
    }

    #[test]
    fn self_loops_count() {
        let mut graph = DependencyGraph::new();
        graph.set_edges(id(5), &[(id(5), EdgeKind::Soft)]);
        assert!(graph.cook_cycles().is_empty());
        graph.set_edges(id(5), &[(id(5), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles(), [vec![id(5)]]);
        assert!(graph.on_cook_cycle(id(5)));
        graph.set_edges(id(5), &[(id(5), EdgeKind::Build), (id(6), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles(), [vec![id(5)]]);
        // A self-loop on an asset with no other edges at all, inside a cycle, then alone.
        graph.set_edges(id(6), &[(id(5), EdgeKind::Hard), (id(6), EdgeKind::Hard)]);
        assert_eq!(graph.cook_cycles(), [vec![id(5), id(6)]]);
        graph.set_edges(id(5), &[]);
        assert_eq!(graph.cook_cycles(), [vec![id(6)]]);
        graph.set_edges(id(6), &[]);
        assert!(graph.cook_cycles().is_empty());
        assert!(!graph.on_cook_cycle(id(6)));
    }
}
