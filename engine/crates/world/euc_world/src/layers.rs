//! Data layers (WPART-10): the records, their run-time states and the conditions that switch
//! them.
//!
//! A **data layer** is content that adds to or overrides the base content of cells: the night
//! version of a street, a mission's props, a season. The manifest lists a world's layers (id,
//! kind, priority, replicated) and marks which payloads belong to each; a [`DataLayerTable`]
//! adds what the manifest has no room for (names and conditions) and holds each layer's
//! [`LayerState`].
//!
//! Who decides a layer's state:
//!
//! - A layer with [`LayerCondition::Manual`] is switched only by
//!   [`DataLayerTable::set_state`].
//! - Any other condition is evaluated by [`DataLayerTable::evaluate`] against a
//!   [`LayerContext`] the caller fills (hour, season, flags): true makes the layer `Active`,
//!   false `Inactive`. This module has no clock and no edge to time-weather or gameplay, so
//!   the context is plain data.
//! - [`DataLayerTable::set_state`] on a conditioned layer is an **override**: it holds until
//!   [`DataLayerTable::clear_override`].
//! - A **replicated** layer is decided by the server. On a client its condition is not
//!   evaluated; the state arrives as a [`LayerStateMsg`] and is applied with
//!   [`DataLayerTable::apply_message`]. On a server every change to a replicated layer is
//!   queued as a message ([`DataLayerTable::drain_messages`]) for replication to send.
//!
//! The table decides states; [`crate::CellStreamer::set_layer_state`] makes cells follow
//! them, as a diff on cells that are already active. [`crate::WorldPartition`] holds both and
//! joins them every tick.
//!
//! The override order between layers that touch the same object is by
//! [`DataLayer::priority`], then id: see [`DataLayerTable::override_order`] and
//! `Activation`'s layer handling.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    DataLayerId, DataLayerKind, LayerState, ManifestLayer, PartitionRole, WorldError,
    WorldManifest, MAX_LAYERS,
};

/// Seasons a [`LayerCondition::Seasons`] can name, as indices into its `in_season` array:
/// spring, summer, autumn, winter. The caller maps its calendar onto them.
pub const LAYER_SEASONS: usize = 4;
/// How deep [`LayerCondition::Not`], `All` and `Any` may nest.
pub const MAX_CONDITION_DEPTH: usize = 8;

/// When a data layer is on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum LayerCondition {
    /// Never switched by a condition: only [`DataLayerTable::set_state`] changes it.
    #[default]
    Manual,
    /// Always on.
    Always,
    /// On from `from` up to, not including, `to`, in hours of the day (`[0, 24)`). A range
    /// whose `from` is after its `to` wraps midnight: `HourRange(from: 20, to: 6)` is night.
    HourRange {
        from: f32,
        to: f32,
    },
    /// On in the seasons marked true: spring, summer, autumn, winter.
    Seasons {
        in_season: [bool; LAYER_SEASONS],
    },
    /// On while the context has this flag (a mission, a world state).
    Flag(String),
    Not(Box<LayerCondition>),
    /// On when every part is; an empty list is on.
    All(Vec<LayerCondition>),
    /// On when any part is; an empty list is off.
    Any(Vec<LayerCondition>),
}

impl LayerCondition {
    /// Whether the condition holds in `context`. `Manual` reads as false; a table never asks
    /// it.
    pub fn holds(&self, context: &LayerContext) -> bool {
        match self {
            Self::Manual => false,
            Self::Always => true,
            Self::HourRange { from, to } => {
                let hour = if context.hour.is_finite() {
                    context.hour.rem_euclid(24.0)
                } else {
                    0.0
                };
                if from <= to {
                    *from <= hour && hour < *to
                } else {
                    hour >= *from || hour < *to
                }
            }
            Self::Seasons { in_season } => in_season
                .get(usize::from(context.season))
                .copied()
                .unwrap_or(false),
            Self::Flag(flag) => context.flags.contains(flag),
            Self::Not(inner) => !inner.holds(context),
            Self::All(parts) => parts.iter().all(|part| part.holds(context)),
            Self::Any(parts) => parts.iter().any(|part| part.holds(context)),
        }
    }

    /// True for a condition that contains `Manual` anywhere but at the top, hours outside the
    /// day, an empty flag, or nesting past [`MAX_CONDITION_DEPTH`].
    fn problem(&self, depth: usize, top: bool) -> Option<String> {
        if depth > MAX_CONDITION_DEPTH {
            return Some(format!("nests deeper than {MAX_CONDITION_DEPTH}"));
        }
        match self {
            Self::Manual if !top => Some("has Manual inside another condition".to_string()),
            Self::Manual | Self::Always | Self::Seasons { .. } => None,
            Self::HourRange { from, to } => {
                let in_day = |hour: &f32| hour.is_finite() && (0.0..=24.0).contains(hour);
                if in_day(from) && in_day(to) {
                    None
                } else {
                    Some(format!("has hours {from} to {to}, outside 0 to 24"))
                }
            }
            Self::Flag(flag) if flag.is_empty() => Some("has an empty flag".to_string()),
            Self::Flag(_) => None,
            Self::Not(inner) => inner.problem(depth + 1, false),
            Self::All(parts) | Self::Any(parts) => {
                parts.iter().find_map(|part| part.problem(depth + 1, false))
            }
        }
    }
}

/// What conditions are evaluated against. The caller fills it each tick from whatever owns
/// the clock and the game's state.
///
/// It is also a world resource (WTHR-15): time and weather writes the hour, the season and its
/// `env.` flags into the world's context each tick, gameplay may add flags of its own, and
/// [`crate::WorldPartitionPlugin`] evaluates the layers against it before streaming.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerContext {
    /// Hour of the world's day, `[0, 24)`; other values wrap, a non-finite one reads as 0.
    pub hour: f32,
    /// Season index: 0 spring, 1 summer, 2 autumn, 3 winter.
    pub season: u8,
    /// Mission and world-state flags that are set.
    pub flags: BTreeSet<String>,
}

impl euc_ecs::Resource for LayerContext {}

/// One data layer of a world.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataLayer {
    pub id: DataLayerId,
    /// For people and tools; unique in a table when not empty.
    #[serde(default)]
    pub name: String,
    pub kind: DataLayerKind,
    /// Higher overrides lower on the same object.
    #[serde(default)]
    pub priority: i16,
    /// The server decides the state and clients follow.
    #[serde(default)]
    pub replicated: bool,
    #[serde(default)]
    pub condition: LayerCondition,
}

impl DataLayer {
    /// The record the manifest has of a layer: no name, switched by hand.
    pub fn from_manifest(layer: ManifestLayer) -> Self {
        Self {
            id: layer.id,
            name: String::new(),
            kind: layer.kind,
            priority: layer.priority,
            replicated: layer.replicated,
            condition: LayerCondition::Manual,
        }
    }

    /// What the manifest stores of this layer.
    pub fn manifest_layer(&self) -> ManifestLayer {
        ManifestLayer {
            id: self.id,
            kind: self.kind,
            priority: self.priority,
            replicated: self.replicated,
        }
    }
}

/// A replicated layer changed state: what a server sends and a client applies. Streaming
/// itself is never networked (WORLD-D8).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct LayerStateMsg {
    pub layer: DataLayerId,
    pub state: LayerState,
    /// The server tick of the change. A client ignores a message older than the last it
    /// applied for the layer.
    pub tick: u64,
}

#[derive(Clone, Debug)]
struct Slot {
    layer: DataLayer,
    state: LayerState,
    /// Set by `set_state` on a conditioned layer: the condition is ignored until cleared.
    overridden: bool,
    /// Tick of the last message applied (clients).
    message_tick: Option<u64>,
}

/// The data layers of one world with their run-time states.
#[derive(Clone, Debug)]
pub struct DataLayerTable {
    role: PartitionRole,
    /// Ascending by id.
    slots: Vec<Slot>,
    messages: Vec<LayerStateMsg>,
    /// Bumped on every state change.
    revision: u64,
}

fn bad(text: String) -> WorldError {
    WorldError::BadLayers(text)
}

impl DataLayerTable {
    /// A table of `layers` for a process of `role`. Every layer starts `Inactive`. Refused:
    /// more than [`MAX_LAYERS`], an id or a non-empty name twice, a condition that cannot be
    /// evaluated.
    pub fn new(role: PartitionRole, layers: Vec<DataLayer>) -> Result<Self, WorldError> {
        if layers.len() > MAX_LAYERS {
            return Err(bad(format!(
                "{} layers; a world has at most {MAX_LAYERS}",
                layers.len()
            )));
        }
        let mut slots: Vec<Slot> = layers
            .into_iter()
            .map(|layer| Slot {
                layer,
                state: LayerState::Inactive,
                overridden: false,
                message_tick: None,
            })
            .collect();
        slots.sort_by_key(|slot| slot.layer.id);
        let mut names = BTreeSet::new();
        for pair in slots.windows(2) {
            if pair[0].layer.id == pair[1].layer.id {
                return Err(bad(format!("layer {} is listed twice", pair[0].layer.id.0)));
            }
        }
        for slot in &slots {
            let layer = &slot.layer;
            if !layer.name.is_empty() && !names.insert(layer.name.as_str()) {
                return Err(bad(format!("two layers are named `{}`", layer.name)));
            }
            if let Some(problem) = layer.condition.problem(0, true) {
                return Err(bad(format!(
                    "the condition of layer {} {problem}",
                    layer.id.0
                )));
            }
        }
        Ok(Self {
            role,
            slots,
            messages: Vec::new(),
            revision: 0,
        })
    }

    /// The layers a manifest lists, unnamed and switched by hand.
    pub fn from_manifest<B: AsRef<[u8]>>(role: PartitionRole, manifest: &WorldManifest<B>) -> Self {
        Self {
            role,
            slots: manifest
                .layers()
                .map(|layer| Slot {
                    layer: DataLayer::from_manifest(layer),
                    state: LayerState::Inactive,
                    overridden: false,
                    message_tick: None,
                })
                .collect(),
            messages: Vec::new(),
            revision: 0,
        }
    }

    /// Reads a table from RON: a list of [`DataLayer`] records.
    pub fn from_ron(role: PartitionRole, text: &str) -> Result<Self, WorldError> {
        let layers: Vec<DataLayer> =
            euc_reflect::from_ron(text).map_err(|err| bad(err.to_string()))?;
        Self::new(role, layers)
    }

    /// Writes the records (not the states) as RON, ascending by id.
    pub fn to_ron(&self) -> Result<String, WorldError> {
        let layers: Vec<&DataLayer> = self.slots.iter().map(|slot| &slot.layer).collect();
        euc_reflect::to_ron(&layers).map_err(|err| bad(err.to_string()))
    }

    /// Checks the table against the manifest it will run with: the same ids, each with the
    /// kind, priority and replicated flag the cook wrote. A table that disagrees would switch
    /// layers the world does not have, or order overrides differently from the cook.
    pub fn check_against<B: AsRef<[u8]>>(
        &self,
        manifest: &WorldManifest<B>,
    ) -> Result<(), WorldError> {
        let cooked: Vec<ManifestLayer> = manifest.layers().collect();
        for layer in &cooked {
            let Some(ours) = self.get(layer.id) else {
                return Err(bad(format!(
                    "the manifest has layer {}, which the table does not",
                    layer.id.0
                )));
            };
            if ours.manifest_layer() != *layer {
                return Err(bad(format!(
                    "layer {} is {:?} in the table and {:?} in the manifest",
                    layer.id.0,
                    ours.manifest_layer(),
                    layer
                )));
            }
        }
        if let Some(extra) = self
            .slots
            .iter()
            .find(|slot| !cooked.iter().any(|layer| layer.id == slot.layer.id))
        {
            return Err(bad(format!(
                "the table has layer {}, which the manifest does not",
                extra.layer.id.0
            )));
        }
        Ok(())
    }

    pub fn role(&self) -> PartitionRole {
        self.role
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    fn index(&self, id: DataLayerId) -> Option<usize> {
        self.slots
            .binary_search_by_key(&id, |slot| slot.layer.id)
            .ok()
    }

    pub fn get(&self, id: DataLayerId) -> Option<&DataLayer> {
        self.index(id).map(|at| &self.slots[at].layer)
    }

    /// The layer with this name. Unnamed layers are found by id only.
    pub fn by_name(&self, name: &str) -> Option<&DataLayer> {
        if name.is_empty() {
            return None;
        }
        self.slots
            .iter()
            .map(|slot| &slot.layer)
            .find(|layer| layer.name == name)
    }

    /// Every layer with its state, ascending by id.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&DataLayer, LayerState)> + '_ {
        self.slots.iter().map(|slot| (&slot.layer, slot.state))
    }

    /// The state of a layer; `Inactive` for one the table does not have.
    pub fn state(&self, id: DataLayerId) -> LayerState {
        self.index(id)
            .map_or(LayerState::Inactive, |at| self.slots[at].state)
    }

    /// Whether a conditioned layer's state is held by [`Self::set_state`].
    pub fn is_overridden(&self, id: DataLayerId) -> bool {
        self.index(id).is_some_and(|at| self.slots[at].overridden)
    }

    /// A number that changes whenever any layer's state does.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The layers in override order, lowest first: by priority, then id. Where two layers
    /// override the same component of an object, the later one here wins; base content is
    /// below all of them.
    pub fn override_order(&self) -> Vec<DataLayerId> {
        let mut order: Vec<(i16, DataLayerId)> = self
            .slots
            .iter()
            .map(|slot| (slot.layer.priority, slot.layer.id))
            .collect();
        order.sort_unstable();
        order.into_iter().map(|(_, id)| id).collect()
    }

    /// Of two layers, the one that wins where both override the same thing; `None` when the
    /// table lacks either.
    pub fn winner(&self, a: DataLayerId, b: DataLayerId) -> Option<DataLayerId> {
        let (la, lb) = (self.get(a)?, self.get(b)?);
        Some(if (la.priority, la.id) >= (lb.priority, lb.id) {
            a
        } else {
            b
        })
    }

    fn change(&mut self, at: usize, state: LayerState, tick: u64) -> bool {
        let slot = &mut self.slots[at];
        if slot.state == state {
            return false;
        }
        slot.state = state;
        self.revision += 1;
        if slot.layer.replicated && self.role == PartitionRole::Server {
            self.messages.push(LayerStateMsg {
                layer: slot.layer.id,
                state,
                tick,
            });
        }
        true
    }

    /// Sets a layer's state by hand, at `tick`. On a layer with a condition this is an
    /// override that holds until [`Self::clear_override`]. Refused for a layer the table does
    /// not have, and on a client for a replicated layer, whose state is the server's.
    pub fn set_state(
        &mut self,
        id: DataLayerId,
        state: LayerState,
        tick: u64,
    ) -> Result<(), WorldError> {
        let Some(at) = self.index(id) else {
            return Err(bad(format!("the world has no layer {}", id.0)));
        };
        let layer = &self.slots[at].layer;
        if layer.replicated && self.role == PartitionRole::Client {
            return Err(bad(format!(
                "layer {} is replicated: the server decides its state",
                id.0
            )));
        }
        if layer.condition != LayerCondition::Manual {
            self.slots[at].overridden = true;
        }
        self.change(at, state, tick);
        Ok(())
    }

    /// Gives a conditioned layer back to its condition; the next [`Self::evaluate`] sets it.
    pub fn clear_override(&mut self, id: DataLayerId) {
        if let Some(at) = self.index(id) {
            self.slots[at].overridden = false;
        }
    }

    /// Evaluates every condition against `context` at `tick`: a condition that holds makes
    /// its layer `Active`, one that does not makes it `Inactive`. Layers that are `Manual`,
    /// held by an override, or replicated on a client are left as they are. Returns how many
    /// layers changed.
    pub fn evaluate(&mut self, tick: u64, context: &LayerContext) -> usize {
        let client = self.role == PartitionRole::Client;
        let mut changed = 0;
        for at in 0..self.slots.len() {
            let slot = &self.slots[at];
            if slot.overridden
                || slot.layer.condition == LayerCondition::Manual
                || (client && slot.layer.replicated)
            {
                continue;
            }
            let state = if slot.layer.condition.holds(context) {
                LayerState::Active
            } else {
                LayerState::Inactive
            };
            changed += usize::from(self.change(at, state, tick));
        }
        changed
    }

    /// Server: takes the queued changes of replicated layers, oldest first, for replication
    /// to send. Always empty on a client or in an editor.
    pub fn drain_messages(&mut self) -> std::vec::Drain<'_, LayerStateMsg> {
        self.messages.drain(..)
    }

    /// Server: the current state of every replicated layer that is not `Inactive`, for a
    /// client that has just joined.
    pub fn replicated_states(&self, tick: u64) -> Vec<LayerStateMsg> {
        self.slots
            .iter()
            .filter(|slot| slot.layer.replicated && slot.state != LayerState::Inactive)
            .map(|slot| LayerStateMsg {
                layer: slot.layer.id,
                state: slot.state,
                tick,
            })
            .collect()
    }

    /// Client: applies a server's message. Returns false, and changes nothing, for a layer
    /// that is unknown or not replicated, or a message older than the last one applied for
    /// the layer (messages may arrive out of order).
    pub fn apply_message(&mut self, message: LayerStateMsg) -> bool {
        let Some(at) = self.index(message.layer) else {
            return false;
        };
        let slot = &mut self.slots[at];
        if !slot.layer.replicated || slot.message_tick.is_some_and(|last| message.tick < last) {
            return false;
        }
        slot.message_tick = Some(message.tick);
        self.change(at, message.state, message.tick);
        true
    }

    /// Every layer's priority, for [`crate::Activation::set_layer_priority`].
    pub fn priorities(&self) -> BTreeMap<DataLayerId, i16> {
        self.slots
            .iter()
            .map(|slot| (slot.layer.id, slot.layer.priority))
            .collect()
    }
}
