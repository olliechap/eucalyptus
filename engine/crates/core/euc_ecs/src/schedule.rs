//! The schedule graph (ECS-12a): system sets, ordering through anchors and sets, the order a
//! schedule plans, and the report of what the graph leaves unsaid (ambiguities, anchors that
//! name nothing, order cycles).
//!
//! A schedule's graph has one node per system and two virtual nodes per set: its start and its
//! end. A member sits between its set's two ends, a nested set between its parent's, `X before
//! set S` is an edge into S's start and `set S before X` an edge out of S's end, so the edges
//! grow with the memberships and anchors, never with the product of two sets' sizes. The order
//! is Kahn's algorithm with a binary heap keyed by insertion index, so a schedule with no sets
//! plans exactly the order it planned before sets existed.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use crate::{EcsError, ScheduleLabel, World};

/// A named group of systems. Named by text, as systems and anchors are, so a plugin library's
/// sets survive its unload: the world keeps its own copy of the name (SCRIPT-15, SCRIPT-23).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SystemSet(&'static str);

impl SystemSet {
    pub const fn new(name: &'static str) -> SystemSet {
        SystemSet(name)
    }

    pub fn name(self) -> &'static str {
        self.0
    }
}

/// One end of an ordering edge: a system by name, or a set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrderTarget {
    System(&'static str),
    Set(SystemSet),
}

/// Where a system is ordered: before or after a system or a set.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Anchor {
    Before(OrderTarget),
    After(OrderTarget),
}

/// A pair of systems whose access conflicts and that no ordering edge, direct or through sets,
/// puts in an order: insertion order, and so plugin order, decides which runs first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ambiguity {
    pub schedule: ScheduleLabel,
    /// The one the plan runs first (by insertion order).
    pub first: &'static str,
    pub second: &'static str,
    /// The component, resource or declared names they share, sorted.
    pub on: Vec<&'static str>,
}

/// What a schedule's graph leaves unsaid, from [`World::schedule_report`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleReport {
    /// Conflicting pairs with no order between them, in plan order of their first system.
    pub ambiguities: Vec<Ambiguity>,
    /// An anchor that names nothing, as (the system or set it belongs to, what it names). A
    /// set named by an anchor names nothing while it has no members and no configuration.
    /// [`World::add_to_set`] naming no system is reported here too, as (the system's name,
    /// the set).
    pub unresolved: Vec<(&'static str, OrderTarget)>,
    /// Each order cycle, by the names of its systems and sets in insertion order. Its systems
    /// still run: after the rest, in insertion order.
    pub cycles: Vec<Vec<&'static str>>,
}

/// A set's configuration in one schedule. Every set a system or a configuration names has one,
/// so its virtual nodes exist; `configured` says whether [`World::configure_set`] made it.
pub(crate) struct SetEntry {
    pub(crate) label: ScheduleLabel,
    pub(crate) set: SystemSet,
    /// The system count when the set first appeared: its virtual nodes' heap key.
    key: usize,
    configured: bool,
    anchors: Vec<Anchor>,
    parents: Vec<SystemSet>,
}

/// Configures a set in one schedule, from [`World::configure_set`]. Every call bumps the
/// schedule version, so a cached plan never outlives it.
pub struct SetConfig<'w> {
    world: &'w mut World,
    label: ScheduleLabel,
    set: SystemSet,
}

impl SetConfig<'_> {
    /// Every member of the set runs before `target`.
    pub fn before(self, target: OrderTarget) -> Self {
        self.anchor(Anchor::Before(target))
    }

    /// Every member of the set runs after `target`.
    pub fn after(self, target: OrderTarget) -> Self {
        self.anchor(Anchor::After(target))
    }

    /// Nests the set in `parent`: its members are `parent`'s members too.
    pub fn in_set(self, parent: SystemSet) -> Self {
        let parent = self.world.intern_set(parent);
        self.world.note_set(self.label, parent);
        let at = self.world.note_set(self.label, self.set);
        self.world.set_entries[at].parents.push(parent);
        self.world.schedule_version += 1;
        self
    }

    fn anchor(self, anchor: Anchor) -> Self {
        let anchor = self.world.intern_anchor(anchor);
        if let Anchor::Before(OrderTarget::Set(set)) | Anchor::After(OrderTarget::Set(set)) = anchor
        {
            self.world.note_set(self.label, set);
        }
        let at = self.world.note_set(self.label, self.set);
        self.world.set_entries[at].anchors.push(anchor);
        self.world.schedule_version += 1;
        self
    }
}

/// Readers and writers of each accessed name, by space (0 components, 1 resources).
type Accessors = BTreeMap<(u8, &'static str), (Vec<usize>, Vec<usize>)>;

/// One schedule's graph, built at plan time.
pub(crate) struct Graph {
    /// The schedule's systems by global index, in insertion order: node `i` is `systems[i]`.
    pub(crate) systems: Vec<usize>,
    /// Node `systems.len() + 2k` is set `k`'s start, `+ 1` its end.
    sets: Vec<SystemSet>,
    succ: Vec<Vec<usize>>,
    pred: Vec<Vec<usize>>,
    /// Every node Kahn's algorithm reached, in order.
    reached: Vec<usize>,
    /// Nodes it never reached (a cycle, or after one), in node order.
    stuck: Vec<usize>,
    unresolved: Vec<(&'static str, OrderTarget)>,
}

impl Graph {
    fn system_count(&self) -> usize {
        self.systems.len()
    }

    fn is_system(&self, node: usize) -> bool {
        node < self.system_count()
    }

    /// The systems in plan order: those reached, then the stuck ones in insertion order.
    pub(crate) fn order(&self) -> Vec<usize> {
        let reached = self.reached.iter().copied().filter(|n| self.is_system(*n));
        let stuck = self.stuck.iter().copied().filter(|n| self.is_system(*n));
        reached.chain(stuck).map(|n| self.systems[n]).collect()
    }

    /// The order the plan places nodes in (ECS-32): the reached nodes, then the stuck systems.
    pub(crate) fn placement(&self) -> impl Iterator<Item = usize> + '_ {
        let stuck = self.stuck.iter().copied().filter(|n| self.is_system(*n));
        self.reached.iter().copied().chain(stuck)
    }

    pub(crate) fn preds(&self, node: usize) -> &[usize] {
        &self.pred[node]
    }

    pub(crate) fn node_count(&self) -> usize {
        self.succ.len()
    }

    /// The global index of a node that is a system.
    pub(crate) fn system_of(&self, node: usize) -> Option<usize> {
        self.systems.get(node).copied()
    }

    fn node_name(&self, world: &World, node: usize) -> &'static str {
        match self.system_of(node) {
            Some(index) => world.systems[index].desc.name,
            None => self.sets[(node - self.system_count()) / 2].name(),
        }
    }
}

impl World {
    /// The world's own copy of a set's name.
    pub(crate) fn intern_set(&self, set: SystemSet) -> SystemSet {
        SystemSet((self.interners.name)(set.0))
    }

    pub(crate) fn intern_target(&self, target: OrderTarget) -> OrderTarget {
        match target {
            OrderTarget::System(name) => OrderTarget::System((self.interners.name)(name)),
            OrderTarget::Set(set) => OrderTarget::Set(self.intern_set(set)),
        }
    }

    pub(crate) fn intern_anchor(&self, anchor: Anchor) -> Anchor {
        match anchor {
            Anchor::Before(target) => Anchor::Before(self.intern_target(target)),
            Anchor::After(target) => Anchor::After(self.intern_target(target)),
        }
    }

    /// The entry of `set` in `label`, made when the set first appears; its position.
    pub(crate) fn note_set(&mut self, label: ScheduleLabel, set: SystemSet) -> usize {
        if let Some(at) = self
            .set_entries
            .iter()
            .position(|entry| entry.label == label && entry.set == set)
        {
            return at;
        }
        self.set_entries.push(SetEntry {
            label,
            set,
            key: self.systems.len(),
            configured: false,
            anchors: Vec::new(),
            parents: Vec::new(),
        });
        self.set_entries.len() - 1
    }

    /// Configures `set` in `label`: its order against systems and sets, and its parents.
    pub fn configure_set(&mut self, label: ScheduleLabel, set: SystemSet) -> SetConfig<'_> {
        let set = self.intern_set(set);
        let at = self.note_set(label, set);
        self.set_entries[at].configured = true;
        self.schedule_version += 1;
        SetConfig {
            world: self,
            label,
            set,
        }
    }

    /// Puts a system already added (of either kind) in a set, by name. The name is resolved
    /// when the schedule is planned, to the first system of `label` with it; one that names no
    /// system is reported in [`ScheduleReport::unresolved`].
    pub fn add_to_set(&mut self, label: ScheduleLabel, system: &'static str, set: SystemSet) {
        let system = (self.interners.name)(system);
        let set = self.intern_set(set);
        self.note_set(label, set);
        self.memberships.push((label, system, set));
        self.schedule_version += 1;
    }

    /// Orders systems already added (of either kind) by name: in `label`, each of `names` that
    /// names a system when the schedule is planned runs after the one before it that does
    /// (the first system of `label` with the name, as an anchor resolves). A name that names no
    /// system is skipped, so a plugin can name an optional neighbour in its place in the order:
    /// `["a", "b", "c"]` without `b` orders `a` before `c`. For pinning one order across
    /// plugins, so a Deterministic world runs them (ECS-12e).
    pub fn chain(&mut self, label: ScheduleLabel, names: &[&'static str]) {
        let names: Vec<&'static str> = names
            .iter()
            .map(|name| (self.interners.name)(name))
            .collect();
        if !self.chains.contains(&(label, names.clone())) {
            self.chains.push((label, names));
        }
        self.schedule_version += 1;
    }

    /// Declares that the order between the systems named `a` and `b` does not matter, in every
    /// schedule: their pair is not reported as an ambiguity.
    pub fn allow_ambiguity(&mut self, a: &'static str, b: &'static str) {
        let (a, b) = ((self.interners.name)(a), (self.interners.name)(b));
        let pair = if a <= b { (a, b) } else { (b, a) };
        if !self.allowed_ambiguities.contains(&pair) {
            self.allowed_ambiguities.push(pair);
        }
        self.schedule_version += 1;
    }

    /// The order a run of `label` plans, by system name, without running it.
    pub fn planned_order(&self, label: ScheduleLabel) -> Vec<&'static str> {
        self.schedule_graph(label)
            .order()
            .into_iter()
            .map(|index| self.systems[index].desc.name)
            .collect()
    }

    /// Every system of `label` in insertion order, with the targets it is ordered before and
    /// after. For tests that compare the plan with an independent copy of the old planner.
    #[doc(hidden)]
    pub fn system_anchors(
        &self,
        label: ScheduleLabel,
    ) -> Vec<(&'static str, Vec<OrderTarget>, Vec<OrderTarget>)> {
        self.systems
            .iter()
            .filter(|system| system.label == label)
            .map(|system| {
                let (mut before, mut after) = (Vec::new(), Vec::new());
                for anchor in &system.anchors {
                    match *anchor {
                        Anchor::Before(target) => before.push(target),
                        Anchor::After(target) => after.push(target),
                    }
                }
                (system.desc.name, before, after)
            })
            .collect()
    }

    /// Every pair of conflicting systems with no order between them, every anchor that names
    /// nothing and every order cycle in `label`. Planned on demand: a run never computes it.
    ///
    /// Function systems conflict where their parameters do. A system that takes the whole
    /// world (`add_system*`, or an exclusive function system) is judged here by the names it
    /// declares in its `reads` and `writes`, not as conflicting with everything: that is what
    /// its author declared, and anything else would report every pair it is in.
    pub fn schedule_report(&self, label: ScheduleLabel) -> ScheduleReport {
        self.schedule_report_examined(label).0
    }

    /// Whether a Deterministic world would run `label`: [`EcsError::OrderCycle`] naming every
    /// order cycle, else [`EcsError::Ambiguous`] naming every pair that conflicts with no order
    /// between them and no [`Self::allow_ambiguity`]. A Deterministic run of a schedule that fails
    /// panics with the error's text; a Parallel run only reports it (ECS-12e).
    pub fn check_schedule(&self, label: ScheduleLabel) -> Result<(), EcsError> {
        self.check_graph(label, &self.schedule_graph(label))
    }

    /// [`Self::check_schedule`] over a graph already built.
    pub(crate) fn check_graph(&self, label: ScheduleLabel, graph: &Graph) -> Result<(), EcsError> {
        let cycles = self.cycles(graph);
        if !cycles.is_empty() {
            return Err(EcsError::OrderCycle {
                schedule: label,
                cycles,
            });
        }
        let (pairs, _) = self.ambiguities(label, graph);
        if !pairs.is_empty() {
            return Err(EcsError::Ambiguous {
                schedule: label,
                pairs,
            });
        }
        Ok(())
    }

    /// [`Self::schedule_report`] and the number of conflicting pairs it examined, for the
    /// planning bench.
    #[doc(hidden)]
    pub fn schedule_report_examined(&self, label: ScheduleLabel) -> (ScheduleReport, usize) {
        let graph = self.schedule_graph(label);
        let (ambiguities, examined) = self.ambiguities(label, &graph);
        let report = ScheduleReport {
            ambiguities,
            unresolved: graph.unresolved.clone(),
            cycles: self.cycles(&graph),
        };
        (report, examined)
    }

    /// The direct sets each system of `label` was put in (by [`crate::System::in_set`] and
    /// [`World::add_to_set`]), in insertion order, for the system graph.
    pub(crate) fn sets_of(&self, index: usize) -> Vec<SystemSet> {
        let system = &self.systems[index];
        let mut sets = system.sets.clone();
        let first = self
            .systems
            .iter()
            .position(|other| other.label == system.label && other.desc.name == system.desc.name);
        if first == Some(index) {
            for (label, name, set) in &self.memberships {
                if *label == system.label && *name == system.desc.name && !sets.contains(set) {
                    sets.push(*set);
                }
            }
        }
        sets
    }

    /// Which systems, by global index, are members of `set` in `label`: put in it or in a set
    /// nested in it at any depth (ECS-12b). A nesting cycle ends the walk, never loops.
    pub(crate) fn set_members(&self, label: ScheduleLabel, set: SystemSet) -> Vec<bool> {
        let entries: Vec<&SetEntry> = self
            .set_entries
            .iter()
            .filter(|entry| entry.label == label)
            .collect();
        let mut inside = vec![set];
        loop {
            let before = inside.len();
            for entry in &entries {
                if !inside.contains(&entry.set)
                    && entry.parents.iter().any(|parent| inside.contains(parent))
                {
                    inside.push(entry.set);
                }
            }
            if inside.len() == before {
                break;
            }
        }
        (0..self.systems.len())
            .map(|index| {
                self.systems[index].label == label
                    && self
                        .sets_of(index)
                        .iter()
                        .any(|direct| inside.contains(direct))
            })
            .collect()
    }

    /// `label`'s graph: nodes, edges, the order Kahn's algorithm reaches and what it leaves.
    pub(crate) fn schedule_graph(&self, label: ScheduleLabel) -> Graph {
        let systems: Vec<usize> = self
            .systems
            .iter()
            .enumerate()
            .filter(|(_, system)| system.label == label)
            .map(|(index, _)| index)
            .collect();
        let entries: Vec<&SetEntry> = self
            .set_entries
            .iter()
            .filter(|entry| entry.label == label)
            .collect();
        let count = systems.len();
        let nodes = count + 2 * entries.len();
        let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
        for (node, index) in systems.iter().enumerate().rev() {
            by_name.insert(self.systems[*index].desc.name, node);
        }
        let set_index: BTreeMap<SystemSet, usize> = entries
            .iter()
            .enumerate()
            .map(|(k, entry)| (entry.set, k))
            .collect();
        let set_at = |set: SystemSet| set_index.get(&set).copied();
        let start = |k: usize| count + 2 * k;
        let end = |k: usize| count + 2 * k + 1;

        // Members of each set, for "names something": direct members and nested sets.
        let mut live = vec![false; entries.len()];
        let mut edges: Vec<(usize, usize)> = Vec::new();
        let mut unresolved = Vec::new();
        for (k, entry) in entries.iter().enumerate() {
            edges.push((start(k), end(k)));
            live[k] |= entry.configured;
        }
        let mut member = |node: usize, set: SystemSet, edges: &mut Vec<(usize, usize)>| {
            let k = set_at(set).expect("every set a system names is noted");
            live[k] = true;
            edges.push((start(k), node));
            edges.push((node, end(k)));
        };
        for (node, index) in systems.iter().enumerate() {
            for set in &self.systems[*index].sets {
                member(node, *set, &mut edges);
            }
        }
        for (at, name, set) in &self.memberships {
            if *at != label {
                continue;
            }
            match by_name.get(name) {
                Some(node) => member(*node, *set, &mut edges),
                None => unresolved.push((*name, OrderTarget::Set(*set))),
            }
        }
        for (k, entry) in entries.iter().enumerate() {
            for parent in &entry.parents {
                let p = set_at(*parent).expect("a parent is noted");
                live[p] = true;
                edges.push((start(p), start(k)));
                edges.push((end(k), end(p)));
            }
        }
        for (at, names) in &self.chains {
            if *at != label {
                continue;
            }
            let mut last: Option<usize> = None;
            for node in names.iter().filter_map(|name| by_name.get(name)) {
                if let Some(first) = last {
                    edges.push((first, *node));
                }
                last = Some(*node);
            }
        }
        // A target's node as an edge's head (`.0`, what runs after) or tail (`.1`).
        let target = |target: OrderTarget| -> Option<(usize, usize)> {
            match target {
                OrderTarget::System(name) => by_name.get(name).map(|node| (*node, *node)),
                OrderTarget::Set(set) => {
                    set_at(set).filter(|k| live[*k]).map(|k| (start(k), end(k)))
                }
            }
        };
        for (node, index) in systems.iter().enumerate() {
            let system = &self.systems[*index];
            for anchor in &system.anchors {
                match *anchor {
                    Anchor::Before(to) => match target(to) {
                        Some((head, _)) => edges.push((node, head)),
                        None => unresolved.push((system.desc.name, to)),
                    },
                    Anchor::After(to) => match target(to) {
                        Some((_, tail)) => edges.push((tail, node)),
                        None => unresolved.push((system.desc.name, to)),
                    },
                }
            }
        }
        for (k, entry) in entries.iter().enumerate() {
            for anchor in &entry.anchors {
                match *anchor {
                    Anchor::Before(to) => match target(to) {
                        Some((head, _)) => edges.push((end(k), head)),
                        None => unresolved.push((entry.set.name(), to)),
                    },
                    Anchor::After(to) => match target(to) {
                        Some((_, tail)) => edges.push((tail, start(k))),
                        None => unresolved.push((entry.set.name(), to)),
                    },
                }
            }
        }

        let mut succ = vec![Vec::new(); nodes];
        let mut pred = vec![Vec::new(); nodes];
        let mut indegree = vec![0usize; nodes];
        for (first, then) in edges {
            succ[first].push(then);
            pred[then].push(first);
            indegree[then] += 1;
        }
        // Kahn's algorithm, the smallest key first: a system by its insertion index, a set's
        // nodes by the system count when the set first appeared, after a system of that index.
        let key = |node: usize| -> (usize, u8, usize) {
            if node < count {
                (systems[node], 0, node)
            } else {
                (entries[(node - count) / 2].key, 1, node)
            }
        };
        let mut ready: BinaryHeap<Reverse<(usize, u8, usize)>> = (0..nodes)
            .filter(|node| indegree[*node] == 0)
            .map(|node| Reverse(key(node)))
            .collect();
        let mut reached = Vec::with_capacity(nodes);
        while let Some(Reverse((_, _, node))) = ready.pop() {
            reached.push(node);
            for next in &succ[node] {
                indegree[*next] -= 1;
                if indegree[*next] == 0 {
                    ready.push(Reverse(key(*next)));
                }
            }
        }
        let mut seen = vec![false; nodes];
        for node in &reached {
            seen[*node] = true;
        }
        let stuck = (0..nodes).filter(|node| !seen[*node]).collect();
        Graph {
            systems,
            sets: entries.iter().map(|entry| entry.set).collect(),
            succ,
            pred,
            reached,
            stuck,
            unresolved,
        }
    }

    /// The conflicting pairs with no path between them, and how many conflicting pairs were
    /// examined. Conflicts are indexed by what is accessed, so only conflicting pairs are
    /// examined; reachability is one bitset row per node, filled in reverse topological order.
    fn ambiguities(&self, label: ScheduleLabel, graph: &Graph) -> (Vec<Ambiguity>, usize) {
        let count = graph.system_count();
        // Readers and writers of each accessed name, by space (0 components, 1 resources).
        let mut index: Accessors = BTreeMap::new();
        for (node, global) in graph.systems.iter().enumerate() {
            let system = &self.systems[*global];
            let mut add = |space: u8, name: &'static str, write: bool| {
                let (readers, writers) = index.entry((space, name)).or_default();
                let list = if write { writers } else { readers };
                if list.last() != Some(&node) {
                    list.push(node);
                }
            };
            match (&system.access, system.boxed) {
                (Some(access), true) => {
                    for name in access.reads().chain(access.filter_read_names()) {
                        add(0, name, false);
                    }
                    for name in access.writes() {
                        add(0, name, true);
                    }
                    for name in access.resource_reads() {
                        add(1, name, false);
                    }
                    for name in access.resource_writes() {
                        add(1, name, true);
                    }
                }
                // Whole-world systems by their declared names, in both spaces.
                _ => {
                    for space in [0, 1] {
                        for name in system.desc.reads {
                            add(space, name, false);
                        }
                        for name in system.desc.writes {
                            add(space, name, true);
                        }
                    }
                }
            }
        }
        let mut pairs: BTreeMap<(usize, usize), Vec<&'static str>> = BTreeMap::new();
        for ((_, name), (readers, writers)) in &index {
            for writer in writers {
                for other in writers.iter().chain(readers) {
                    if other == writer {
                        continue;
                    }
                    let pair = ((*writer).min(*other), (*writer).max(*other));
                    let on = pairs.entry(pair).or_default();
                    if !on.contains(name) {
                        on.push(name);
                    }
                }
            }
        }
        let examined = pairs.len();
        if pairs.is_empty() {
            return (Vec::new(), 0);
        }
        let words = count.div_ceil(64);
        let mut reach = vec![0u64; graph.node_count() * words];
        for node in graph.reached.iter().rev() {
            for next in &graph.succ[*node] {
                if *next < count {
                    reach[node * words + next / 64] |= 1 << (next % 64);
                }
                for word in 0..words {
                    let bits = reach[next * words + word];
                    reach[node * words + word] |= bits;
                }
            }
        }
        let reaches =
            |from: usize, to: usize| reach[from * words + to / 64] & (1 << (to % 64)) != 0;
        let mut stuck = vec![false; graph.node_count()];
        for node in &graph.stuck {
            stuck[*node] = true;
        }
        let mut position = vec![usize::MAX; count];
        for (at, node) in graph.placement().filter(|n| *n < count).enumerate() {
            position[node] = at;
        }
        let mut out = Vec::new();
        for ((a, b), mut on) in pairs {
            if stuck[a] || stuck[b] || reaches(a, b) || reaches(b, a) {
                continue;
            }
            let (first, second) = if position[a] <= position[b] {
                (a, b)
            } else {
                (b, a)
            };
            let first = graph.node_name(self, first);
            let second = graph.node_name(self, second);
            let pair = if first <= second {
                (first, second)
            } else {
                (second, first)
            };
            if self.allowed_ambiguities.contains(&pair) {
                continue;
            }
            on.sort_unstable();
            out.push((
                position[a].min(position[b]),
                position[a].max(position[b]),
                Ambiguity {
                    schedule: label,
                    first,
                    second,
                    on,
                },
            ));
        }
        out.sort_by_key(|(first, second, _)| (*first, *second));
        (out.into_iter().map(|(_, _, a)| a).collect(), examined)
    }

    /// The order cycles among the nodes Kahn's algorithm left: strongly connected components
    /// of more than one node, or of a node with an edge to itself, by name in node order.
    fn cycles(&self, graph: &Graph) -> Vec<Vec<&'static str>> {
        if graph.stuck.is_empty() {
            return Vec::new();
        }
        let nodes = graph.node_count();
        let mut in_stuck = vec![false; nodes];
        for node in &graph.stuck {
            in_stuck[*node] = true;
        }
        // Tarjan's algorithm without recursion.
        let mut index_of = vec![usize::MAX; nodes];
        let mut low = vec![0usize; nodes];
        let mut on_stack = vec![false; nodes];
        let mut stack = Vec::new();
        let mut next_index = 0;
        let mut out = Vec::new();
        for &root in &graph.stuck {
            if index_of[root] != usize::MAX {
                continue;
            }
            let mut calls: Vec<(usize, usize)> = vec![(root, 0)];
            index_of[root] = next_index;
            low[root] = next_index;
            next_index += 1;
            stack.push(root);
            on_stack[root] = true;
            while let Some((node, edge)) = calls.last().copied() {
                let succs = &graph.succ[node];
                if edge < succs.len() {
                    calls.last_mut().expect("a call").1 += 1;
                    let next = succs[edge];
                    if !in_stuck[next] {
                        continue;
                    }
                    if index_of[next] == usize::MAX {
                        index_of[next] = next_index;
                        low[next] = next_index;
                        next_index += 1;
                        stack.push(next);
                        on_stack[next] = true;
                        calls.push((next, 0));
                    } else if on_stack[next] {
                        low[node] = low[node].min(index_of[next]);
                    }
                    continue;
                }
                calls.pop();
                if let Some((parent, _)) = calls.last() {
                    low[*parent] = low[*parent].min(low[node]);
                }
                if low[node] == index_of[node] {
                    let mut component = Vec::new();
                    loop {
                        let member = stack.pop().expect("on the stack");
                        on_stack[member] = false;
                        component.push(member);
                        if member == node {
                            break;
                        }
                    }
                    let looped = component.len() > 1 || graph.succ[node].contains(&node);
                    if looped {
                        component.sort_unstable();
                        out.push(component);
                    }
                }
            }
        }
        out.sort();
        out.into_iter()
            .map(|component| {
                let mut names: Vec<&'static str> = component
                    .into_iter()
                    .map(|node| graph.node_name(self, node))
                    .collect();
                // A set's start and end are adjacent nodes with one name.
                names.dedup();
                names
            })
            .collect()
    }
}
