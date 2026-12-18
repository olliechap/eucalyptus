//! Scene overrides (NARR-09): named sets of data layer states and population profiles that hold
//! while a mission's nodes, a playing sequence or the game claim them, and pop when the claim
//! ends: a sequence that ends or is skipped past its last checkpoint, a mission that fails,
//! succeeds or retries to a checkpoint.
//!
//! A set is a [`SceneOverrideDef`] in a [`SceneOverrideLibrary`] (loaded from a versioned
//! `.mscene` RON). [`QuestEffect::PushOverride`](crate::quest::QuestEffect::PushOverride) and a
//! sequence's `overrides` name sets by key. [`SceneOverrides`] resolves the claims in owner
//! order (game, then mission, then sequence; later wins), reports the difference as
//! [`SceneChange`] events, and [`SceneOverrides::apply_layers`] makes a world partition's
//! [`DataLayerTable`] follow, putting each layer back as it was when the claim ends.
//!
//! The mission's claims are derived from its journal every time (the `PushOverride` keys of its
//! latched nodes while it is active), so a fail, a success, a retry, a restore and a loaded save
//! all land on the right sets with no saved state of their own.

mod system;

pub use system::{
    add_scene_system, add_sequence_system, play_sequence, skip_sequence, ActiveSequence,
    SequenceLibrary, SequenceSettings, SequenceStarter, SCENE_SYSTEM, SEQUENCE_SYSTEM,
    SETTING_SKIP_ENABLED,
};

use std::collections::BTreeMap;

use euc_world::{DataLayerId, DataLayerTable, LayerCondition, LayerState};
use serde::{Deserialize, Serialize};

use crate::quest::{
    MissionJournal, MissionState, NodeId, NodeState, QuestEffect, QuestGraph, QuestKey,
};
use crate::NarrativeError;

/// The `.mscene` format this build reads.
pub const SCENE_OVERRIDES_VERSION: u16 = 1;
/// The most layers one set may name.
pub const MAX_LAYER_OVERRIDES: usize = 64;
/// The most population profiles one set may name.
pub const MAX_POPULATION_OVERRIDES: usize = 16;

/// One data layer's state while a set holds. The layer is named by `DataLayer::name`, hashed
/// with [`QuestKey::from_name`]; a source may write the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerOverride {
    pub layer: QuestKey,
    pub state: LayerState,
}

/// A named scene override: data layer states and population profile names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideDef {
    pub name: String,
    #[serde(default)]
    pub layers: Vec<LayerOverride>,
    #[serde(default)]
    pub population: Vec<QuestKey>,
}

impl SceneOverrideDef {
    /// The key effects and sequences name this set by.
    pub fn key(&self) -> QuestKey {
        QuestKey::from_name(&self.name)
    }

    fn check(&self) -> Result<(), NarrativeError> {
        let bad = |why: String| Err(NarrativeError::Invalid(why));
        if self.name.is_empty() {
            return bad("a scene override has no name".into());
        }
        if self.layers.len() > MAX_LAYER_OVERRIDES {
            return bad(format!(
                "scene override {:?} names {} layers, more than {MAX_LAYER_OVERRIDES}",
                self.name,
                self.layers.len()
            ));
        }
        if self.population.len() > MAX_POPULATION_OVERRIDES {
            return bad(format!(
                "scene override {:?} names {} population profiles, more than \
                 {MAX_POPULATION_OVERRIDES}",
                self.name,
                self.population.len()
            ));
        }
        for (i, a) in self.layers.iter().enumerate() {
            if self.layers[..i].iter().any(|b| b.layer == a.layer) {
                return bad(format!(
                    "scene override {:?} names layer {} twice",
                    self.name, a.layer.0
                ));
            }
        }
        Ok(())
    }
}

/// The `.mscene` source: a version and the sets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideSource {
    pub version: u16,
    pub overrides: Vec<SceneOverrideDef>,
}

/// The game's scene override sets, by key. A resource the scene system reads when claims
/// change.
#[derive(Clone, Debug, Default)]
pub struct SceneOverrideLibrary {
    sets: BTreeMap<QuestKey, SceneOverrideDef>,
}

impl euc_ecs::Resource for SceneOverrideLibrary {}

impl SceneOverrideLibrary {
    /// Loads a `.mscene` source, refusing a newer version and any bad set, naming it.
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError> {
        let source: SceneOverrideSource =
            euc_reflect::from_ron(text).map_err(|e| NarrativeError::Parse(e.to_string()))?;
        if source.version > SCENE_OVERRIDES_VERSION {
            return Err(NarrativeError::BadVersion(source.version));
        }
        let mut library = Self::default();
        for def in source.overrides {
            library.insert(def)?;
        }
        Ok(library)
    }

    /// The library as a `.mscene` source, sets in key order.
    pub fn to_ron(&self) -> Result<String, NarrativeError> {
        let source = SceneOverrideSource {
            version: SCENE_OVERRIDES_VERSION,
            overrides: self.sets.values().cloned().collect(),
        };
        euc_reflect::to_ron(&source).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    /// Adds a set, refusing a bad one or a name the library has.
    pub fn insert(&mut self, def: SceneOverrideDef) -> Result<(), NarrativeError> {
        def.check()?;
        let key = def.key();
        if self.sets.contains_key(&key) {
            return Err(NarrativeError::Invalid(format!(
                "scene override {:?} is defined twice",
                def.name
            )));
        }
        self.sets.insert(key, def);
        Ok(())
    }

    pub fn get(&self, key: QuestKey) -> Option<&SceneOverrideDef> {
        self.sets.get(&key)
    }

    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }
}

/// Who claims a set. Later owners win: a sequence beats the mission, which beats the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverrideOwner {
    /// A beat the game runs itself, by its slot.
    Game(u32),
    Mission,
    Sequence,
}

/// What a change of claims did, sent by the scene system.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneChange {
    /// A layer's resolved state: `None` when no claimed set names it any more.
    Layer {
        layer: QuestKey,
        state: Option<LayerState>,
    },
    /// A population profile was claimed (`on`) or released.
    Population { name: QuestKey, on: bool },
}

impl euc_ecs::Event for SceneChange {}

/// What one [`SceneOverrides::apply_layers`] call did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerApply {
    /// Layers set to a claimed state.
    pub set: u32,
    /// Layers put back when their claim ended.
    pub restored: u32,
    /// Claimed layer names the table does not have.
    pub unknown: Vec<QuestKey>,
    /// Claimed layers the table refused to set, with its reason (a replicated layer on a
    /// client).
    pub refused: Vec<(QuestKey, String)>,
}

/// How a layer stood before its first claim, to put it back.
#[derive(Clone, Copy, Debug)]
struct Baseline {
    layer: QuestKey,
    id: DataLayerId,
    state: LayerState,
    /// Already held by an override, or `Manual`: put back by state, not by clearing.
    by_state: bool,
}

/// The mission's override nodes, cached per graph.
#[derive(Clone, Debug, Default)]
struct MissionCache {
    graph: [u8; 32],
    /// Nodes with `PushOverride` effects, ascending id, with their keys in authored order.
    nodes: Vec<(NodeId, Vec<QuestKey>)>,
}

impl MissionCache {
    fn build(graph: &QuestGraph) -> Self {
        let mut nodes: Vec<(NodeId, Vec<QuestKey>)> = graph
            .nodes()
            .filter_map(|(id, _)| {
                let keys: Vec<QuestKey> = graph
                    .effects(id)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|e| match e {
                        QuestEffect::PushOverride(k) => Some(*k),
                        _ => None,
                    })
                    .collect();
                (!keys.is_empty()).then_some((id, keys))
            })
            .collect();
        nodes.sort_unstable_by_key(|n| n.0);
        Self {
            graph: graph.content_hash(),
            nodes,
        }
    }

    /// The mission's claims as the journal stands, without allocating.
    fn claims<'a>(
        &'a self,
        graph: &'a QuestGraph,
        journal: &'a MissionJournal,
    ) -> impl Iterator<Item = QuestKey> + 'a {
        let active = journal.state == MissionState::Active && journal.graph_hash() == self.graph;
        self.nodes
            .iter()
            .filter(move |(id, _)| active && journal.node(graph, *id) == Some(NodeState::Latched))
            .flat_map(|(_, keys)| keys.iter().copied())
    }
}

/// The mission's claims: the `PushOverride` keys of its latched nodes, in ascending node id and
/// each node's effects in authored order, while the journal is `Active` on this graph.
pub fn mission_overrides(graph: &QuestGraph, journal: &MissionJournal, out: &mut Vec<QuestKey>) {
    out.extend(MissionCache::build(graph).claims(graph, journal));
}

/// The claims on scene override sets, their resolution, and what [`Self::apply_layers`] last
/// did to a layer table. A resource: the game inserts it with the scene system.
#[derive(Debug, Default)]
pub struct SceneOverrides {
    /// The game's claims, by slot ascending.
    game: Vec<(u32, Vec<QuestKey>)>,
    /// The claims as last resolved, in owner order.
    claims: Vec<(OverrideOwner, QuestKey)>,
    /// Resolved layer states, by key.
    layers: Vec<(QuestKey, LayerState)>,
    /// Resolved population names, in first-claim order.
    population: Vec<QuestKey>,
    unknown: Vec<QuestKey>,
    /// The resolved layers `apply_layers` last worked to.
    applied: Vec<(QuestKey, LayerState)>,
    /// Layers `apply_layers` set, by key, with how to put them back.
    baselines: Vec<Baseline>,
    mission: Option<MissionCache>,
    /// Reused by the scene system.
    scratch: Vec<(OverrideOwner, QuestKey)>,
    changes: Vec<SceneChange>,
}

impl euc_ecs::Resource for SceneOverrides {}

impl SceneOverrides {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims `overrides` for the game's `slot`, replacing that slot's claim. Resolved on the
    /// next scene run.
    pub fn claim(&mut self, slot: u32, overrides: &[QuestKey]) {
        match self.game.binary_search_by_key(&slot, |g| g.0) {
            Ok(i) => {
                self.game[i].1.clear();
                self.game[i].1.extend_from_slice(overrides);
            }
            Err(i) => self.game.insert(i, (slot, overrides.to_vec())),
        }
    }

    /// Releases the game's `slot`.
    pub fn release(&mut self, slot: u32) {
        if let Ok(i) = self.game.binary_search_by_key(&slot, |g| g.0) {
            self.game.remove(i);
        }
    }

    /// The claims as last resolved, in owner order.
    pub fn claims(&self) -> &[(OverrideOwner, QuestKey)] {
        &self.claims
    }

    /// A layer's resolved state, `None` when no claimed set names it.
    pub fn layer(&self, layer: QuestKey) -> Option<LayerState> {
        self.layers
            .binary_search_by_key(&layer, |l| l.0)
            .ok()
            .map(|i| self.layers[i].1)
    }

    /// The resolved layer states, in key order.
    pub fn layers(&self) -> impl Iterator<Item = (QuestKey, LayerState)> + '_ {
        self.layers.iter().copied()
    }

    /// The resolved population names, in first-claim order.
    pub fn population(&self) -> &[QuestKey] {
        &self.population
    }

    /// Claimed set names the library lacks, sorted.
    pub fn unknown(&self) -> &[QuestKey] {
        &self.unknown
    }

    /// The game's claims, then the mission's, then the sequence's, as they stand now.
    fn current<'a>(
        &'a self,
        mission: Option<(&'a QuestGraph, &'a MissionJournal)>,
        sequence: &'a [QuestKey],
    ) -> impl Iterator<Item = (OverrideOwner, QuestKey)> + 'a {
        let game = self
            .game
            .iter()
            .flat_map(|(slot, keys)| keys.iter().map(move |k| (OverrideOwner::Game(*slot), *k)));
        let mission = mission
            .and_then(|(graph, journal)| {
                self.mission
                    .as_ref()
                    .map(|cache| cache.claims(graph, journal))
            })
            .into_iter()
            .flatten()
            .map(|k| (OverrideOwner::Mission, k));
        let sequence = sequence.iter().map(|k| (OverrideOwner::Sequence, *k));
        game.chain(mission).chain(sequence)
    }

    /// Whether the mission cache matches `graph` (or there is no mission and no cache).
    fn cache_fresh(&self, graph: Option<&QuestGraph>) -> bool {
        match (graph, &self.mission) {
            (Some(g), Some(c)) => c.graph == g.content_hash(),
            (None, _) => true,
            (Some(_), None) => false,
        }
    }

    /// Whether the claims as they stand now differ from those last resolved.
    fn changed(
        &self,
        mission: Option<(&QuestGraph, &MissionJournal)>,
        sequence: &[QuestKey],
    ) -> bool {
        !self.cache_fresh(mission.map(|m| m.0))
            || !self
                .current(mission, sequence)
                .eq(self.claims.iter().copied())
    }

    /// Resolves the claims standing now against `library` and appends the difference from the
    /// last resolution to `changes`, in this order: layers by key (`Some` for a new or changed
    /// state, `None` for a released one), then population names released, then claimed, each
    /// in key order. The scene system calls this when claims change; a game that does not run
    /// the systems may call it itself.
    pub fn resolve(
        &mut self,
        library: Option<&SceneOverrideLibrary>,
        mission: Option<(&QuestGraph, &MissionJournal)>,
        sequence: &[QuestKey],
        changes: &mut Vec<SceneChange>,
    ) {
        match mission {
            Some((graph, _)) if !self.cache_fresh(Some(graph)) => {
                self.mission = Some(MissionCache::build(graph));
            }
            None => self.mission = None,
            _ => {}
        }
        let mut claims = std::mem::take(&mut self.scratch);
        claims.clear();
        claims.extend(self.current(mission, sequence));
        let old_layers = std::mem::take(&mut self.layers);
        let old_population = std::mem::take(&mut self.population);
        let mut layers: BTreeMap<QuestKey, LayerState> = BTreeMap::new();
        let mut population: Vec<QuestKey> = Vec::new();
        let mut unknown: Vec<QuestKey> = Vec::new();
        for &(_, key) in &claims {
            let Some(def) = library.and_then(|l| l.get(key)) else {
                unknown.push(key);
                continue;
            };
            for o in &def.layers {
                layers.insert(o.layer, o.state);
            }
            for p in &def.population {
                if !population.contains(p) {
                    population.push(*p);
                }
            }
        }
        unknown.sort_unstable();
        unknown.dedup();
        self.layers = layers.into_iter().collect();
        self.population = population;
        self.unknown = unknown;
        self.scratch = std::mem::replace(&mut self.claims, claims);

        // Layers, by key.
        let (mut i, mut j) = (0, 0);
        while i < old_layers.len() || j < self.layers.len() {
            let old = old_layers.get(i);
            let new = self.layers.get(j);
            match (old, new) {
                (Some(o), Some(n)) if o.0 == n.0 => {
                    if o.1 != n.1 {
                        changes.push(SceneChange::Layer {
                            layer: n.0,
                            state: Some(n.1),
                        });
                    }
                    i += 1;
                    j += 1;
                }
                (Some(o), n) if n.is_none_or(|n| o.0 < n.0) => {
                    changes.push(SceneChange::Layer {
                        layer: o.0,
                        state: None,
                    });
                    i += 1;
                }
                (_, Some(n)) => {
                    changes.push(SceneChange::Layer {
                        layer: n.0,
                        state: Some(n.1),
                    });
                    j += 1;
                }
                (_, None) => break,
            }
        }
        // Population: released, then claimed, each in key order.
        let mut off: Vec<QuestKey> = old_population
            .iter()
            .copied()
            .filter(|p| !self.population.contains(p))
            .collect();
        off.sort_unstable();
        changes.extend(
            off.into_iter()
                .map(|name| SceneChange::Population { name, on: false }),
        );
        let mut on: Vec<QuestKey> = self
            .population
            .iter()
            .copied()
            .filter(|p| !old_population.contains(p))
            .collect();
        on.sort_unstable();
        changes.extend(
            on.into_iter()
                .map(|name| SceneChange::Population { name, on: true }),
        );
    }

    /// Makes `table` follow the resolved layers, changing only what differs from what this
    /// last applied: a second call with no change in between does nothing. A layer first
    /// claimed has its state recorded and is set; a layer released is put back: one that was
    /// already overridden, or is `Manual`, gets its recorded state, any other conditioned
    /// layer has its override cleared so its condition decides at the next `evaluate`. Names
    /// the table lacks go to `unknown`, layers it refuses to `refused`, and the rest still
    /// apply. A layer someone else changes while claimed is left alone until this layer's
    /// resolved state changes. Call it where the game owns the partition, after the scene
    /// system: `scene.apply_layers(partition.layers_mut(), tick)`.
    pub fn apply_layers(&mut self, table: &mut DataLayerTable, tick: u64) -> LayerApply {
        let mut out = LayerApply::default();
        if self.applied == self.layers {
            return out;
        }
        let ids: BTreeMap<QuestKey, (DataLayerId, bool)> = table
            .iter()
            .filter(|(layer, _)| !layer.name.is_empty())
            .map(|(layer, _)| {
                (
                    QuestKey::from_name(&layer.name),
                    (layer.id, layer.condition == LayerCondition::Manual),
                )
            })
            .collect();
        // Released: put back.
        let layers = &self.layers;
        let mut kept = Vec::with_capacity(self.baselines.len());
        for b in self.baselines.drain(..) {
            if layers.binary_search_by_key(&b.layer, |l| l.0).is_ok() {
                kept.push(b);
                continue;
            }
            if b.by_state {
                if let Err(e) = table.set_state(b.id, b.state, tick) {
                    out.refused.push((b.layer, e.to_string()));
                    continue;
                }
            } else {
                table.clear_override(b.id);
            }
            out.restored += 1;
        }
        self.baselines = kept;
        // New or changed: set.
        for &(key, state) in &self.layers {
            let before = self
                .applied
                .binary_search_by_key(&key, |l| l.0)
                .ok()
                .map(|i| self.applied[i].1);
            if before == Some(state) {
                continue;
            }
            let Some(&(id, manual)) = ids.get(&key) else {
                out.unknown.push(key);
                continue;
            };
            let known = self.baselines.iter().any(|b| b.layer == key);
            let baseline = Baseline {
                layer: key,
                id,
                state: table.state(id),
                by_state: manual || table.is_overridden(id),
            };
            match table.set_state(id, state, tick) {
                Ok(()) => {
                    if !known {
                        self.baselines.push(baseline);
                    }
                    out.set += 1;
                }
                Err(e) => out.refused.push((key, e.to_string())),
            }
        }
        self.baselines.sort_unstable_by_key(|b| b.layer);
        self.applied.clone_from(&self.layers);
        out
    }
}
