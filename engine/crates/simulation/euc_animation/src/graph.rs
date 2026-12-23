//! `AnimGraph` assets (`.magraph`, RON, versioned) and binding them to a skeleton and clips.
//!
//! A graph is a set of named nodes (clips, 1D and 2D blend spaces, lerp, additive and layered
//! blends, state machines, slots for montages), named parameters, montages, and the node
//! evaluated each tick. Binding checks
//! every name, kind and reference once, so evaluation only follows indices.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::clip::{AnimNotify, AnimTag, ClipNotify};
use crate::math::{name_id, Fnv};
use crate::{AnimClip, AnimError, Pose, Skeleton};

/// The `.magraph` format version this build reads and writes.
pub const GRAPH_VERSION: u32 = 1;
/// Most points in one blend space.
pub const MAX_BLEND_POINTS: usize = 16;
/// Most sections a montage may have.
pub const MAX_SECTIONS: usize = 16;
/// Fastest playback rate a speed-synced clip may reach.
pub const MAX_SYNC_RATE: f32 = 4.0;

/// A graph asset, as authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimGraph {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub parameters: Vec<ParamDecl>,
    pub nodes: Vec<NodeDecl>,
    #[serde(default)]
    pub machines: Vec<StateMachine>,
    /// The node evaluated each tick.
    pub root: String,
    /// One-shot clips gameplay plays on the graph's slot nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub montages: Vec<MontageDecl>,
}

/// A one-shot clip (an attack, a reload, a hit reaction) that plays on a slot node over the
/// graph, blending in and out, started by gameplay with
/// [`crate::AnimGraphInstance::play_montage`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MontageDecl {
    pub name: String,
    pub clip: String,
    /// The slot node it plays on.
    pub slot: String,
    #[serde(default = "one")]
    pub rate: f32,
    /// Seconds to blend in from the slot's input, and out back to it before the end.
    #[serde(default = "montage_blend")]
    pub blend_in: f32,
    #[serde(default = "montage_blend")]
    pub blend_out: f32,
    /// The clip moves the character: its root motion replaces the graph's by its weight.
    #[serde(default)]
    pub root_motion: bool,
    /// Named spans of the clip, in time order; none is one section over the whole clip.
    #[serde(default)]
    pub sections: Vec<SectionDecl>,
    #[serde(default)]
    pub notifies: Vec<NotifyDecl>,
}

fn montage_blend() -> f32 {
    0.2
}

/// A montage section: from `start` to the next section's start (or the clip's end).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionDecl {
    pub name: String,
    pub start: f32,
    #[serde(default)]
    pub next: SectionNext,
}

/// Where a montage goes at the end of a section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SectionNext {
    /// Into the section after it; the montage ends after the last.
    #[default]
    Following,
    /// Jumps to the named section (itself to loop).
    Section(String),
    /// The montage ends.
    End,
}

/// A parameter and its starting value. Parameters are the only input from gameplay and AI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamDecl {
    pub name: String,
    pub kind: ParamKind,
    /// Eases a float parameter: the graph reads a value that follows the one set, closing
    /// most of the gap (1 - 1/e) in this many seconds, so a speed that drops to 0 in one tick
    /// slows a blend space's stride instead of snapping it. Everything in the graph reads the
    /// eased value: blend spaces, weights, speed sync and conditions. 0, the default, reads
    /// the value as set.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ease_s: f32,
    /// Sends a float parameter over the network ([`crate::AnimNetState`]) as an `i16` over
    /// `[min, max]`: the value the graph reads (the eased value), clamped to the range. At
    /// most [`crate::NET_PARAMS`] parameters may have one. None, the default, keeps it local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<[f32; 2]>,
}

impl ParamDecl {
    /// A parameter read as set.
    pub fn new(name: impl Into<String>, kind: ParamKind) -> Self {
        Self {
            name: name.into(),
            kind,
            ease_s: 0.0,
            net: None,
        }
    }

    /// The parameter eased over `ease_s` seconds (see [`ParamDecl::ease_s`]).
    pub fn eased(mut self, ease_s: f32) -> Self {
        self.ease_s = ease_s;
        self
    }

    /// The parameter sent over the network over `[min, max]` (see [`ParamDecl::net`]).
    pub fn networked(mut self, min: f32, max: f32) -> Self {
        self.net = Some([min, max]);
        self
    }
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParamKind {
    Float(f32),
    Bool(bool),
    Int(u32),
    /// True for one evaluation after it is fired.
    Event,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeDecl {
    pub name: String,
    pub node: GraphNode,
}

/// One node of a graph. Children are named nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GraphNode {
    Clip(ClipNode),
    /// Clip nodes along one parameter, such as speed. Members share one normalised phase so
    /// their cycles stay in step.
    BlendSpace1D {
        param: String,
        /// `(parameter value, clip node)`.
        points: Vec<(f32, String)>,
        /// Past the first or last point, scales the playback rate by `param / point`, so a
        /// locomotion cycle keeps pace with the capsule.
        #[serde(default)]
        speed_sync: bool,
    },
    /// Clip nodes on a plane of two parameters, such as forward and sideways speed, blended
    /// with gradient-band weights.
    BlendSpace2D {
        x: String,
        y: String,
        points: Vec<((f32, f32), String)>,
    },
    /// `a` toward `b` by `weight` (0 is all `a`).
    Blend {
        a: String,
        b: String,
        weight: Weight,
    },
    /// `additive`'s difference from the skeleton's rest pose, added on `base`.
    Additive {
        base: String,
        additive: String,
        weight: Weight,
    },
    /// `layer` over `base` on the joints under the `mask` joints (each with its subtree).
    Layered {
        base: String,
        layer: String,
        weight: Weight,
        mask: Vec<String>,
    },
    /// A state machine, by name.
    Machine(String),
    /// Plays `input`, with the montage playing on slot `name` over it on the `mask` joints
    /// (each with its subtree; none is the whole body).
    Slot {
        name: String,
        input: String,
        #[serde(default)]
        mask: Vec<String>,
    },
}

/// A clip with its playback settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipNode {
    /// Clip name in the clip set the graph is bound with.
    pub clip: String,
    #[serde(default = "one")]
    pub rate: f32,
    #[serde(default = "yes")]
    pub looping: bool,
    /// The clip moves the character: its root motion goes to gameplay and the root joint is
    /// held in place. Off for in-place clips, which follow the capsule.
    #[serde(default)]
    pub root_motion: bool,
    /// Scales the rate by `param / authored_speed` so an in-place cycle matches the capsule.
    #[serde(default)]
    pub speed_sync: Option<SpeedSync>,
    #[serde(default)]
    pub notifies: Vec<NotifyDecl>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeedSync {
    pub param: String,
    /// The speed the clip was authored at, in metres per second.
    pub authored_speed: f32,
}

/// A notify marker on a clip node, at `time` seconds into the clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NotifyDecl {
    pub time: f32,
    pub kind: NotifyKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NotifyKind {
    /// A foot comes down; the foot joint's name.
    Footstep(String),
    /// An action finished; the tag's name.
    ActionFinished(String),
    /// A named cue.
    Cue(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Weight {
    Const(f32),
    /// A float parameter, clamped to 0..=1.
    Param(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateMachine {
    pub name: String,
    /// The state the machine starts in.
    pub default: String,
    pub states: Vec<StateDecl>,
    /// Checked in order each tick; the first whose conditions all hold fires.
    #[serde(default)]
    pub transitions: Vec<TransitionDecl>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateDecl {
    pub name: String,
    pub node: String,
    /// Entering this state also puts every state machine under its node back in its default
    /// state with its clips at the start. Off, a nested machine carries on from where it was.
    #[serde(default)]
    pub reset_on_enter: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionDecl {
    /// A state name, or `"*"` for any state other than `to`.
    pub from: String,
    pub to: String,
    /// Crossfade length in seconds; 0 cuts.
    #[serde(default)]
    pub duration: f32,
    #[serde(default)]
    pub when: Vec<Condition>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Condition {
    IsTrue(String),
    IsFalse(String),
    /// A float or int parameter above the value.
    Greater(String, f32),
    /// A float or int parameter below the value.
    Less(String, f32),
    Equals(String, u32),
    NotEquals(String, u32),
    /// An event parameter fired this tick.
    Event(String),
    /// The state's node is a non-looping clip or blend that reached its end.
    Finished,
    /// The state's normalised time is at least this (0..=1).
    ExitTime(f32),
    /// Seconds in the state are at least this.
    StateTime(f32),
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

impl GraphNode {
    /// One node of each kind with neutral starting values, for editors' palettes. Children
    /// are left unnamed.
    pub fn templates() -> Vec<GraphNode> {
        let weight = || Weight::Const(0.5);
        vec![
            GraphNode::Clip(ClipNode {
                clip: String::new(),
                rate: 1.0,
                looping: true,
                root_motion: false,
                speed_sync: None,
                notifies: Vec::new(),
            }),
            GraphNode::BlendSpace1D {
                param: String::new(),
                points: Vec::new(),
                speed_sync: false,
            },
            GraphNode::BlendSpace2D {
                x: String::new(),
                y: String::new(),
                points: Vec::new(),
            },
            GraphNode::Blend {
                a: String::new(),
                b: String::new(),
                weight: weight(),
            },
            GraphNode::Additive {
                base: String::new(),
                additive: String::new(),
                weight: weight(),
            },
            GraphNode::Layered {
                base: String::new(),
                layer: String::new(),
                weight: weight(),
                mask: Vec::new(),
            },
            GraphNode::Machine(String::new()),
            GraphNode::Slot {
                name: String::new(),
                input: String::new(),
                mask: Vec::new(),
            },
        ]
    }

    /// The kind's stable name, such as `blend_space_1d`.
    pub fn kind(&self) -> &'static str {
        match self {
            GraphNode::Clip(_) => "clip",
            GraphNode::BlendSpace1D { .. } => "blend_space_1d",
            GraphNode::BlendSpace2D { .. } => "blend_space_2d",
            GraphNode::Blend { .. } => "blend",
            GraphNode::Additive { .. } => "additive",
            GraphNode::Layered { .. } => "layered",
            GraphNode::Machine(_) => "machine",
            GraphNode::Slot { .. } => "slot",
        }
    }

    /// One sentence on what the kind does, for editors.
    pub fn summary(&self) -> &'static str {
        match self {
            GraphNode::Clip(_) => "Plays one clip at a rate, looping or once.",
            GraphNode::BlendSpace1D { .. } => {
                "Blends clip nodes placed along one parameter, such as speed, keeping their cycles in step."
            }
            GraphNode::BlendSpace2D { .. } => {
                "Blends clip nodes placed on a plane of two parameters."
            }
            GraphNode::Blend { .. } => "Blends from a toward b by a weight; 0 is all a.",
            GraphNode::Additive { .. } => {
                "Adds the additive pose's difference from the rest pose on top of the base."
            }
            GraphNode::Layered { .. } => {
                "Puts the layer over the base on the masked joints and everything under them."
            }
            GraphNode::Machine(_) => "Plays a state machine's current state.",
            GraphNode::Slot { .. } => {
                "Plays its input, with a montage started by gameplay over it on the masked joints."
            }
        }
    }
}

impl AnimGraph {
    /// Reads a `.magraph` document and checks its version.
    pub fn from_ron(text: &str) -> Result<Self, AnimError> {
        let graph: AnimGraph =
            euc_reflect::from_ron(text).map_err(|e| AnimError::Graph(e.to_string()))?;
        if graph.version != GRAPH_VERSION {
            return Err(AnimError::GraphVersion {
                found: graph.version,
                supported: GRAPH_VERSION,
            });
        }
        Ok(graph)
    }

    pub fn to_ron(&self) -> Result<String, AnimError> {
        euc_reflect::to_ron(self).map_err(|e| AnimError::Graph(e.to_string()))
    }

    /// A stable hash of the graph's content: 64-bit FNV-1a over its canonical RON
    /// ([`AnimGraph::to_ron`]), so the same content gives the same hash on every build and
    /// toolchain. (It was over the `Debug` output, which is not a stable format.)
    pub fn content_hash(&self) -> u64 {
        let mut h = Fnv::new();
        match self.to_ron() {
            Ok(text) => h.bytes(text.as_bytes()),
            // A graph that does not serialise cannot be cooked or sent; hash its debug form.
            Err(_) => h.bytes(format!("{self:?}").as_bytes()),
        }
        h.0
    }

    /// The graph processor: reads a `.magraph`, checks it without a skeleton or clips, and
    /// writes it back in canonical form. Every node, machine, state, parameter and slot a graph
    /// names must exist, with the right parameter kinds; every transition's `from` (or `"*"`)
    /// and `to` must be states of its machine, and its `default` one of them; no node may
    /// reach itself. Joint names (masks, footsteps) and clips are checked when the graph is
    /// bound. The same graph always gives the same text and hash.
    pub fn cook(text: &str) -> Result<CookedGraph, AnimError> {
        let graph = Self::from_ron(text)?;
        let report = graph.check()?;
        Ok(CookedGraph {
            ron: graph.to_ron()?,
            hash: graph.content_hash(),
            clips: report.clips,
            unreachable: report.unreachable,
            graph,
        })
    }

    /// Checks the graph without a skeleton or clips (see [`AnimGraph::cook`]).
    pub fn check(&self) -> Result<GraphCheck, AnimError> {
        let empty = Arc::new(Skeleton {
            name: String::new(),
            names: Vec::new(),
            parents: Vec::new(),
            bind_local: Vec::new(),
            inverse_bind: Vec::new(),
            origin: euc_math::Transform::IDENTITY,
            nodes: Vec::new(),
            root_motion_joint: 0,
            hash: 0,
            sockets: Vec::new(),
            humanoid: Default::default(),
        });
        let none = |_: &str| None;
        let mut b = Binder::new(self, empty, &none)?;
        let mut clips = std::collections::BTreeSet::new();
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for decl in &self.nodes {
            let user = format!("node {}", decl.name);
            let user = user.as_str();
            nodes.push(match &decl.node {
                GraphNode::Clip(c) => {
                    if !(c.rate.is_finite() && c.rate >= 0.0) {
                        return err(format!("{user} has rate {}", c.rate));
                    }
                    let sync = match &c.speed_sync {
                        None => None,
                        Some(s) => {
                            if !(s.authored_speed.is_finite() && s.authored_speed > 0.0) {
                                return err(format!(
                                    "{user} has authored speed {}",
                                    s.authored_speed
                                ));
                            }
                            Some((b.param(&s.param, user, &["float"])?, s.authored_speed))
                        }
                    };
                    if let Some(n) = c.notifies.iter().find(|n| !n.time.is_finite()) {
                        return err(format!("{user} has a notify at {}", n.time));
                    }
                    clips.insert(c.clip.clone());
                    BNode::Clip {
                        clip: 0,
                        rate: c.rate,
                        looping: c.looping,
                        root_motion: c.root_motion,
                        sync,
                        notifies: Vec::new(),
                    }
                }
                GraphNode::Layered {
                    base,
                    layer,
                    weight,
                    ..
                } => BNode::Layered {
                    base: b.node(base, user)?,
                    layer: b.node(layer, user)?,
                    weight: b.weight(weight, user)?,
                    mask: Vec::new(),
                },
                GraphNode::Slot { input, .. } => BNode::Slot {
                    slot: 0,
                    input: b.node(input, user)?,
                    mask: Vec::new(),
                },
                _ => b.bind_node(decl)?,
            });
        }
        let mut machines = Vec::with_capacity(self.machines.len());
        for m in &self.machines {
            machines.push(b.bind_machine(m)?);
        }
        for (i, m) in self.montages.iter().enumerate() {
            let user = format!("montage {}", m.name);
            if self.montages[..i].iter().any(|o| o.name == m.name) {
                return err(format!("montage {} is declared twice", m.name));
            }
            if !b.slots.contains(&m.slot) {
                return err(format!(
                    "{user} plays on slot {}, which no node has",
                    m.slot
                ));
            }
            if !(m.rate.is_finite() && m.rate > 0.0) {
                return err(format!("{user} has rate {}", m.rate));
            }
            for (what, v) in [("blend_in", m.blend_in), ("blend_out", m.blend_out)] {
                if !(v.is_finite() && v >= 0.0) {
                    return err(format!("{user} has {what} {v}"));
                }
            }
            for (j, d) in m.sections.iter().enumerate() {
                if m.sections[..j].iter().any(|o| o.name == d.name) {
                    return err(format!("{user}: two sections are named {}", d.name));
                }
                if let SectionNext::Section(next) = &d.next
                    && !m.sections.iter().any(|o| o.name == *next)
                {
                    return err(format!(
                        "{user}: section {} goes to {next}, which does not exist",
                        d.name
                    ));
                }
            }
            clips.insert(m.clip.clone());
        }
        b.node(&self.root, "the graph root")?;
        let mut mark = vec![0u8; nodes.len()];
        for i in 0..nodes.len() {
            check_cycle(&nodes, &machines, i as u16, &mut mark, &self.nodes)?;
        }
        // States no chain of transitions reaches from the default.
        let mut unreachable = Vec::new();
        for m in &machines {
            let mut seen = vec![false; m.states.len()];
            seen[m.default as usize] = true;
            let mut grew = true;
            while grew {
                grew = false;
                for t in &m.transitions {
                    let from_seen = match t.from {
                        Some(f) => seen[f as usize],
                        None => true,
                    };
                    if from_seen && !seen[t.to as usize] {
                        seen[t.to as usize] = true;
                        grew = true;
                    }
                }
            }
            for (s, state) in m.states.iter().enumerate() {
                if !seen[s] {
                    unreachable.push(format!("{}/{}", m.name, state.name));
                }
            }
        }
        Ok(GraphCheck {
            clips: clips.into_iter().collect(),
            unreachable,
        })
    }

    /// Checks the graph against `skeleton` and the clips `clips` finds by name, and resolves
    /// every reference to an index.
    pub fn bind(
        &self,
        skeleton: Arc<Skeleton>,
        clips: impl Fn(&str) -> Option<Arc<AnimClip>>,
    ) -> Result<Arc<BoundGraph>, AnimError> {
        Binder::new(self, skeleton, &clips)?.finish()
    }

    /// [`AnimGraph::bind`] for a graph whose instances are networked ([`crate::AnimNetState`]).
    /// Besides the usual checks it refuses what the net state cannot carry: more than
    /// [`crate::NET_MACHINES`] machines, more than one slot, more than [`crate::NET_PARAMS`]
    /// networked parameters (or one that is not a float, or with an empty range), a state
    /// whose node is not a clip, a blend space or a machine (its clips would not be locked to
    /// the state's phase), a clip or blend space that plays outside a machine state (its phase
    /// is not on the wire) and a `StateTime` condition (time in state is not on the wire).
    /// Instances of the bound graph keep their networked values on the wire's grid each tick,
    /// so a state restored from the wire carries on exactly as the sender's.
    pub fn bind_net(
        &self,
        skeleton: Arc<Skeleton>,
        clips: impl Fn(&str) -> Option<Arc<AnimClip>>,
    ) -> Result<Arc<BoundGraph>, AnimError> {
        let bound = self.bind(skeleton, clips)?;
        let net = crate::net::NetLayout::check(&bound)?;
        let mut bound = Arc::unwrap_or_clone(bound);
        bound.net = Some(net);
        Ok(Arc::new(bound))
    }
}

/// What [`AnimGraph::check`] found in a graph that passed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphCheck {
    /// The clips the graph plays, sorted: the cook's dependencies.
    pub clips: Vec<String>,
    /// States no chain of transitions reaches from their machine's default, as
    /// `machine/state`. A warning for the editor, not an error.
    pub unreachable: Vec<String>,
}

/// A graph cooked by [`AnimGraph::cook`].
#[derive(Clone, Debug, PartialEq)]
pub struct CookedGraph {
    pub graph: AnimGraph,
    /// The graph in canonical RON.
    pub ron: String,
    /// [`AnimGraph::content_hash`].
    pub hash: u64,
    /// The clips the graph plays, sorted.
    pub clips: Vec<String>,
    /// See [`GraphCheck::unreachable`].
    pub unreachable: Vec<String>,
}

// ---------- Bound form ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BWeight {
    Const(f32),
    Param(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BNode {
    Clip {
        clip: u16,
        rate: f32,
        looping: bool,
        root_motion: bool,
        sync: Option<(u16, f32)>,
        notifies: Vec<ClipNotify>,
    },
    Blend1D {
        param: u16,
        points: Vec<(f32, u16)>,
        speed_sync: bool,
    },
    Blend2D {
        x: u16,
        y: u16,
        points: Vec<([f32; 2], u16)>,
    },
    Lerp {
        a: u16,
        b: u16,
        weight: BWeight,
    },
    Additive {
        base: u16,
        add: u16,
        weight: BWeight,
    },
    Layered {
        base: u16,
        layer: u16,
        weight: BWeight,
        mask: Vec<f32>,
    },
    Machine(u16),
    Slot {
        slot: u16,
        input: u16,
        mask: Vec<f32>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BSection {
    pub name: String,
    pub start: f32,
    pub end: f32,
    /// The section after this one; `None` ends the montage.
    pub next: Option<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BMontage {
    pub name: String,
    pub clip: u16,
    pub slot: u16,
    pub rate: f32,
    pub blend_in: f32,
    pub blend_out: f32,
    pub root_motion: bool,
    pub sections: Vec<BSection>,
    pub notifies: Vec<ClipNotify>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BCond {
    IsTrue(u16),
    IsFalse(u16),
    Greater(u16, f32),
    Less(u16, f32),
    Equals(u16, u32),
    NotEquals(u16, u32),
    Event(u16),
    Finished,
    ExitTime(f32),
    StateTime(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BTransition {
    pub from: Option<u16>,
    pub to: u16,
    pub duration: f32,
    pub when: Vec<BCond>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BState {
    pub name: String,
    pub node: u16,
    /// Every node under this state's node, reset when the state is entered.
    pub subtree: Vec<u16>,
    /// The machines whose node is in `subtree`, reset on entry when `reset_on_enter` is set.
    pub nested: Vec<u16>,
    pub reset_on_enter: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BMachine {
    pub name: String,
    pub default: u16,
    pub states: Vec<BState>,
    pub transitions: Vec<BTransition>,
}

/// A graph bound to a skeleton and its clips, shared by every instance that plays it.
#[derive(Clone, Debug)]
pub struct BoundGraph {
    pub source: AnimGraph,
    pub skeleton: Arc<Skeleton>,
    /// [`AnimGraph::content_hash`].
    pub hash: u64,
    pub(crate) clips: Vec<Arc<AnimClip>>,
    pub(crate) params: Vec<(String, ParamKind)>,
    /// Each parameter's [`ParamDecl::ease_s`]; 0 for one read as set.
    pub(crate) ease: Vec<f32>,
    pub(crate) node_names: Vec<String>,
    pub(crate) nodes: Vec<BNode>,
    pub(crate) machines: Vec<BMachine>,
    /// Slot names, in the order slot nodes are declared.
    pub(crate) slots: Vec<String>,
    pub(crate) montages: Vec<BMontage>,
    pub(crate) root: u16,
    /// Scratch poses evaluation needs at the deepest point of the graph.
    pub(crate) scratch: usize,
    /// The rest pose, the reference for additive nodes.
    pub(crate) reference: Pose,
    /// What the net state carries, for a graph bound with [`AnimGraph::bind_net`].
    pub(crate) net: Option<crate::net::NetLayout>,
}

impl BoundGraph {
    /// Every clip the graph's nodes and montages play, by the index [`crate::PlayingClip`] gives.
    pub fn clips(&self) -> &[std::sync::Arc<AnimClip>] {
        &self.clips
    }

    /// Whether anything in the graph plays clip `clip` with its root held, its motion going to
    /// gameplay, and whether anything plays it with its root moving.
    pub fn clip_roots(&self, clip: u16) -> (bool, bool) {
        let nodes = self.nodes.iter().filter_map(|n| match n {
            BNode::Clip {
                clip, root_motion, ..
            } => Some((*clip, *root_motion)),
            _ => None,
        });
        let montages = self.montages.iter().map(|m| (m.clip, m.root_motion));
        nodes
            .chain(montages)
            .filter(|(c, _)| *c == clip)
            .fold((false, false), |(held, moving), (_, root_motion)| {
                (held || root_motion, moving || !root_motion)
            })
    }

    pub fn param_index(&self, name: &str) -> Option<u16> {
        self.params
            .iter()
            .position(|(n, _)| n == name)
            .map(|i| i as u16)
    }

    pub fn param_names(&self) -> impl Iterator<Item = &str> {
        self.params.iter().map(|(n, _)| n.as_str())
    }

    /// The crossfade from state `from` to state `to` of machine `machine`: the first
    /// transition between them (one from any state included), else the first into `to`, else
    /// 0.2 s.
    pub fn transition_duration(&self, machine: u16, from: u16, to: u16) -> f32 {
        let Some(m) = self.machines.get(machine as usize) else {
            return 0.2;
        };
        m.transitions
            .iter()
            .find(|t| t.to == to && t.from.is_none_or(|f| f == from))
            .or_else(|| m.transitions.iter().find(|t| t.to == to))
            .map_or(0.2, |t| t.duration)
    }

    pub fn machine_index(&self, name: &str) -> Option<u16> {
        self.machines
            .iter()
            .position(|m| m.name == name)
            .map(|i| i as u16)
    }

    /// The name of state `state` of machine `machine`.
    pub fn state_name(&self, machine: u16, state: u16) -> Option<&str> {
        self.machines
            .get(machine as usize)
            .and_then(|m| m.states.get(state as usize))
            .map(|s| s.name.as_str())
    }

    pub fn state_index(&self, machine: u16, name: &str) -> Option<u16> {
        self.machines
            .get(machine as usize)?
            .states
            .iter()
            .position(|s| s.name == name)
            .map(|i| i as u16)
    }

    pub fn clip_names(&self) -> impl Iterator<Item = &str> {
        self.clips.iter().map(|c| c.name.as_str())
    }

    pub fn slot_index(&self, name: &str) -> Option<u16> {
        self.slots.iter().position(|s| s == name).map(|i| i as u16)
    }

    pub fn slot_names(&self) -> impl Iterator<Item = &str> {
        self.slots.iter().map(String::as_str)
    }

    pub fn montage_index(&self, name: &str) -> Option<u16> {
        self.montages
            .iter()
            .position(|m| m.name == name)
            .map(|i| i as u16)
    }

    /// The named montage's authored root motion from `t0_s` to `t1_s` of its clip, as
    /// [`crate::AnimClip::root_delta`] gives it; `None` for a montage the graph does not declare
    /// or one without root motion. Gameplay measures a warp window with it (ANIM-24).
    pub fn montage_root_delta(
        &self,
        montage: &str,
        t0_s: f32,
        t1_s: f32,
    ) -> Option<crate::RootMotionDelta> {
        let m = &self.montages[self.montage_index(montage)? as usize];
        if !m.root_motion {
            return None;
        }
        let clip = self.clips.get(m.clip as usize)?;
        Some(clip.root_delta(&self.skeleton, t0_s, t1_s))
    }

    /// The duration of the named montage's clip, in clip seconds.
    pub fn montage_duration(&self, montage: &str) -> Option<f32> {
        let m = &self.montages[self.montage_index(montage)? as usize];
        self.clips.get(m.clip as usize).map(|c| c.duration_s)
    }

    /// The slot the named montage plays on.
    pub fn montage_slot(&self, montage: &str) -> Option<&str> {
        let m = &self.montages[self.montage_index(montage)? as usize];
        self.slots.get(m.slot as usize).map(String::as_str)
    }

    pub fn montage_name(&self, montage: u16) -> Option<&str> {
        self.montages.get(montage as usize).map(|m| m.name.as_str())
    }

    /// The name of section `section` of montage `montage`.
    pub fn section_name(&self, montage: u16, section: u16) -> Option<&str> {
        self.montages
            .get(montage as usize)?
            .sections
            .get(section as usize)
            .map(|s| s.name.as_str())
    }
}

struct Binder<'a> {
    graph: &'a AnimGraph,
    skeleton: Arc<Skeleton>,
    clips_lookup: &'a dyn Fn(&str) -> Option<Arc<AnimClip>>,
    params: Vec<(String, ParamKind)>,
    ease: Vec<f32>,
    node_index: BTreeMap<&'a str, u16>,
    machine_index: BTreeMap<&'a str, u16>,
    slots: Vec<String>,
    clips: Vec<Arc<AnimClip>>,
    clip_index: BTreeMap<String, u16>,
}

/// Notify markers resolved against `skeleton` (a footstep names its foot joint), clamped into a
/// clip of `duration` and sorted by time.
pub(crate) fn resolve_notifies(
    skeleton: &Skeleton,
    decls: &[NotifyDecl],
    duration: f32,
    user: &str,
) -> Result<Vec<ClipNotify>, AnimError> {
    let mut notifies = Vec::new();
    for n in decls {
        if !n.time.is_finite() {
            return err(format!("{user} has a notify at {}", n.time));
        }
        let notify = match &n.kind {
            NotifyKind::Footstep(bone) => AnimNotify::Footstep {
                bone: skeleton
                    .find(bone)
                    .ok_or_else(|| AnimError::Graph(format!("{user}: no joint named {bone}")))?,
            },
            NotifyKind::ActionFinished(tag) => AnimNotify::ActionFinished {
                tag: AnimTag::from_name(tag),
            },
            NotifyKind::Cue(name) => AnimNotify::Generic { id: name_id(name) },
        };
        notifies.push(ClipNotify {
            time_s: n.time.clamp(0.0, duration),
            notify,
        });
    }
    notifies.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    Ok(notifies)
}

fn err<T>(msg: String) -> Result<T, AnimError> {
    Err(AnimError::Graph(msg))
}

impl<'a> Binder<'a> {
    fn new(
        graph: &'a AnimGraph,
        skeleton: Arc<Skeleton>,
        clips_lookup: &'a dyn Fn(&str) -> Option<Arc<AnimClip>>,
    ) -> Result<Self, AnimError> {
        if graph.version != GRAPH_VERSION {
            return Err(AnimError::GraphVersion {
                found: graph.version,
                supported: GRAPH_VERSION,
            });
        }
        let mut params = Vec::new();
        let mut ease = Vec::new();
        for p in &graph.parameters {
            if params
                .iter()
                .any(|(n, _): &(String, ParamKind)| *n == p.name)
            {
                return err(format!("parameter {} is declared twice", p.name));
            }
            if let ParamKind::Float(v) = p.kind
                && !v.is_finite()
            {
                return err(format!("parameter {} starts at {v}", p.name));
            }
            if !(p.ease_s.is_finite() && p.ease_s >= 0.0) {
                return err(format!("parameter {} eases over {} s", p.name, p.ease_s));
            }
            if p.ease_s > 0.0 && !matches!(p.kind, ParamKind::Float(_)) {
                return err(format!(
                    "parameter {} eases, but only a float parameter can",
                    p.name
                ));
            }
            params.push((p.name.clone(), p.kind));
            ease.push(p.ease_s);
        }
        if params.len() > u16::MAX as usize {
            return err("too many parameters".into());
        }
        let mut node_index = BTreeMap::new();
        for (i, n) in graph.nodes.iter().enumerate() {
            if node_index.insert(n.name.as_str(), i as u16).is_some() {
                return err(format!("node {} is declared twice", n.name));
            }
        }
        let mut machine_index = BTreeMap::new();
        for (i, m) in graph.machines.iter().enumerate() {
            if machine_index.insert(m.name.as_str(), i as u16).is_some() {
                return err(format!("machine {} is declared twice", m.name));
            }
        }
        if graph.nodes.len() > u16::MAX as usize || graph.machines.len() > u16::MAX as usize {
            return err("too many nodes or machines".into());
        }
        let mut slots: Vec<String> = Vec::new();
        for n in &graph.nodes {
            if let GraphNode::Slot { name, .. } = &n.node {
                if slots.contains(name) {
                    return err(format!("slot {name} is on two nodes"));
                }
                slots.push(name.clone());
            }
        }
        Ok(Self {
            graph,
            skeleton,
            clips_lookup,
            params,
            ease,
            node_index,
            machine_index,
            slots,
            clips: Vec::new(),
            clip_index: BTreeMap::new(),
        })
    }

    fn node(&self, name: &str, user: &str) -> Result<u16, AnimError> {
        match self.node_index.get(name) {
            Some(i) => Ok(*i),
            None => err(format!("{user} names node {name}, which does not exist")),
        }
    }

    fn param(&self, name: &str, user: &str, want: &[&'static str]) -> Result<u16, AnimError> {
        let Some(i) = self.params.iter().position(|(n, _)| n == name) else {
            return err(format!(
                "{user} names parameter {name}, which does not exist"
            ));
        };
        let kind = kind_name(&self.params[i].1);
        if !want.contains(&kind) {
            return Err(AnimError::ParamKind {
                name: name.to_string(),
                expected: want[0],
                found: kind,
            });
        }
        Ok(i as u16)
    }

    fn weight(&self, w: &Weight, user: &str) -> Result<BWeight, AnimError> {
        match w {
            Weight::Const(v) if v.is_finite() => Ok(BWeight::Const(v.clamp(0.0, 1.0))),
            Weight::Const(v) => err(format!("{user} has weight {v}")),
            Weight::Param(p) => Ok(BWeight::Param(self.param(p, user, &["float"])?)),
        }
    }

    fn clip(&mut self, name: &str, user: &str) -> Result<u16, AnimError> {
        if let Some(i) = self.clip_index.get(name) {
            return Ok(*i);
        }
        let Some(clip) = (self.clips_lookup)(name) else {
            return err(format!("{user} plays clip {name}, which was not supplied"));
        };
        if clip.skeleton != self.skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: clip.skeleton,
                pose: self.skeleton.hash,
            });
        }
        let i = self.clips.len() as u16;
        self.clips.push(clip);
        self.clip_index.insert(name.to_string(), i);
        Ok(i)
    }

    fn notifies(
        &self,
        decls: &[NotifyDecl],
        duration: f32,
        user: &str,
    ) -> Result<Vec<ClipNotify>, AnimError> {
        resolve_notifies(&self.skeleton, decls, duration, user)
    }

    /// Per-joint weights for a mask of joints with their subtrees.
    fn mask(&self, mask: &[String], user: &str) -> Result<Vec<f32>, AnimError> {
        let mut per_joint = vec![0.0; self.skeleton.len()];
        for joint in mask {
            let j = self
                .skeleton
                .find(joint)
                .ok_or_else(|| AnimError::Graph(format!("{user}: no joint named {joint}")))?;
            for k in self.skeleton.subtree(j) {
                per_joint[k as usize] = 1.0;
            }
        }
        Ok(per_joint)
    }

    fn bind_montage(&mut self, m: &MontageDecl) -> Result<BMontage, AnimError> {
        let user = format!("montage {}", m.name);
        let user = user.as_str();
        let Some(slot) = self.slots.iter().position(|s| *s == m.slot) else {
            return err(format!(
                "{user} plays on slot {}, which no node has",
                m.slot
            ));
        };
        if !(m.rate.is_finite() && m.rate > 0.0) {
            return err(format!("{user} has rate {}", m.rate));
        }
        for (what, v) in [("blend_in", m.blend_in), ("blend_out", m.blend_out)] {
            if !(v.is_finite() && v >= 0.0) {
                return err(format!("{user} has {what} {v}"));
            }
        }
        let clip = self.clip(&m.clip, user)?;
        let duration = self.clips[clip as usize].duration_s;
        let decls = if m.sections.is_empty() {
            vec![SectionDecl {
                name: "default".into(),
                start: 0.0,
                next: SectionNext::Following,
            }]
        } else {
            m.sections.clone()
        };
        if decls.len() > MAX_SECTIONS {
            return err(format!("{user} has more than {MAX_SECTIONS} sections"));
        }
        if decls[0].start != 0.0 {
            return err(format!("{user}: the first section must start at 0"));
        }
        for (i, d) in decls.iter().enumerate() {
            if !(d.start.is_finite() && d.start < duration.max(f32::MIN_POSITIVE)) {
                return err(format!("{user}: section {} starts at {}", d.name, d.start));
            }
            if i > 0 && d.start <= decls[i - 1].start {
                return err(format!("{user}: section {} starts out of order", d.name));
            }
            if decls[..i].iter().any(|o| o.name == d.name) {
                return err(format!("{user}: two sections are named {}", d.name));
            }
        }
        let mut sections = Vec::with_capacity(decls.len());
        for (i, d) in decls.iter().enumerate() {
            let next = match &d.next {
                SectionNext::Following => (i + 1 < decls.len()).then_some(i as u16 + 1),
                SectionNext::End => None,
                SectionNext::Section(name) => match decls.iter().position(|o| o.name == *name) {
                    Some(j) => Some(j as u16),
                    None => {
                        return err(format!(
                            "{user}: section {} goes to {name}, which does not exist",
                            d.name
                        ))
                    }
                },
            };
            sections.push(BSection {
                name: d.name.clone(),
                start: d.start,
                end: decls.get(i + 1).map_or(duration, |n| n.start),
                next,
            });
        }
        Ok(BMontage {
            name: m.name.clone(),
            clip,
            slot: slot as u16,
            rate: m.rate,
            blend_in: m.blend_in,
            blend_out: m.blend_out,
            root_motion: m.root_motion,
            sections,
            notifies: self.notifies(&m.notifies, duration, user)?,
        })
    }

    fn bind_node(&mut self, decl: &NodeDecl) -> Result<BNode, AnimError> {
        let user = format!("node {}", decl.name);
        let user = user.as_str();
        Ok(match &decl.node {
            GraphNode::Clip(c) => {
                if !(c.rate.is_finite() && c.rate >= 0.0) {
                    return err(format!("{user} has rate {}", c.rate));
                }
                let clip = self.clip(&c.clip, user)?;
                let duration = self.clips[clip as usize].duration_s;
                let sync = match &c.speed_sync {
                    None => None,
                    Some(s) => {
                        if !(s.authored_speed.is_finite() && s.authored_speed > 0.0) {
                            return err(format!("{user} has authored speed {}", s.authored_speed));
                        }
                        Some((self.param(&s.param, user, &["float"])?, s.authored_speed))
                    }
                };
                let notifies = self.notifies(&c.notifies, duration, user)?;
                BNode::Clip {
                    clip,
                    rate: c.rate,
                    looping: c.looping,
                    root_motion: c.root_motion,
                    sync,
                    notifies,
                }
            }
            GraphNode::BlendSpace1D {
                param,
                points,
                speed_sync,
            } => {
                let param = self.param(param, user, &["float"])?;
                let mut out = Vec::with_capacity(points.len());
                for (v, name) in points {
                    if !v.is_finite() {
                        return err(format!("{user} has a point at {v}"));
                    }
                    out.push((*v, self.clip_child(name, user)?));
                }
                self.check_points(out.len(), user)?;
                out.sort_by(|a, b| a.0.total_cmp(&b.0));
                if out.windows(2).any(|w| w[0].0 == w[1].0) {
                    return err(format!("{user} has two points at the same value"));
                }
                BNode::Blend1D {
                    param,
                    points: out,
                    speed_sync: *speed_sync,
                }
            }
            GraphNode::BlendSpace2D { x, y, points } => {
                let x = self.param(x, user, &["float"])?;
                let y = self.param(y, user, &["float"])?;
                let mut out: Vec<([f32; 2], u16)> = Vec::with_capacity(points.len());
                for ((px, py), name) in points {
                    if !(px.is_finite() && py.is_finite()) {
                        return err(format!("{user} has a point at ({px}, {py})"));
                    }
                    if out.iter().any(|(p, _)| p[0] == *px && p[1] == *py) {
                        return err(format!("{user} has two points at ({px}, {py})"));
                    }
                    out.push(([*px, *py], self.clip_child(name, user)?));
                }
                self.check_points(out.len(), user)?;
                BNode::Blend2D { x, y, points: out }
            }
            GraphNode::Blend { a, b, weight } => BNode::Lerp {
                a: self.node(a, user)?,
                b: self.node(b, user)?,
                weight: self.weight(weight, user)?,
            },
            GraphNode::Additive {
                base,
                additive,
                weight,
            } => BNode::Additive {
                base: self.node(base, user)?,
                add: self.node(additive, user)?,
                weight: self.weight(weight, user)?,
            },
            GraphNode::Layered {
                base,
                layer,
                weight,
                mask,
            } => BNode::Layered {
                base: self.node(base, user)?,
                layer: self.node(layer, user)?,
                weight: self.weight(weight, user)?,
                mask: self.mask(mask, user)?,
            },
            GraphNode::Slot { name, input, mask } => BNode::Slot {
                slot: self.slots.iter().position(|s| s == name).unwrap_or(0) as u16,
                input: self.node(input, user)?,
                mask: if mask.is_empty() {
                    vec![1.0; self.skeleton.len()]
                } else {
                    self.mask(mask, user)?
                },
            },
            GraphNode::Machine(name) => match self.machine_index.get(name.as_str()) {
                Some(i) => BNode::Machine(*i),
                None => return err(format!("{user} names machine {name}, which does not exist")),
            },
        })
    }

    fn check_points(&self, n: usize, user: &str) -> Result<(), AnimError> {
        if n == 0 || n > MAX_BLEND_POINTS {
            return err(format!(
                "{user} has {n} points; a blend space has 1 to {MAX_BLEND_POINTS}"
            ));
        }
        Ok(())
    }

    /// A blend-space member: it must be a clip node so its phase can follow the space's.
    fn clip_child(&self, name: &str, user: &str) -> Result<u16, AnimError> {
        let i = self.node(name, user)?;
        match &self.graph.nodes[i as usize].node {
            GraphNode::Clip(_) => Ok(i),
            _ => err(format!(
                "{user}: blend-space member {name} must be a clip node"
            )),
        }
    }

    fn bind_machine(&self, m: &StateMachine) -> Result<BMachine, AnimError> {
        let user = format!("machine {}", m.name);
        let user = user.as_str();
        let mut states: Vec<BState> = Vec::with_capacity(m.states.len());
        for s in &m.states {
            if states.iter().any(|b| b.name == s.name) {
                return err(format!("{user} declares state {} twice", s.name));
            }
            states.push(BState {
                name: s.name.clone(),
                node: self.node(&s.node, user)?,
                subtree: Vec::new(),
                nested: Vec::new(),
                reset_on_enter: s.reset_on_enter,
            });
        }
        if states.is_empty() || states.len() > u16::MAX as usize {
            return err(format!("{user} has {} states", states.len()));
        }
        let state = |name: &str| -> Result<u16, AnimError> {
            states
                .iter()
                .position(|s| s.name == name)
                .map(|i| i as u16)
                .ok_or_else(|| AnimError::Graph(format!("{user} has no state {name}")))
        };
        let default = state(&m.default)?;
        let mut transitions = Vec::with_capacity(m.transitions.len());
        for t in &m.transitions {
            let from = if t.from == "*" {
                None
            } else {
                Some(state(&t.from)?)
            };
            let to = state(&t.to)?;
            if !(t.duration.is_finite() && t.duration >= 0.0) {
                return err(format!(
                    "{user}: {} -> {} lasts {}",
                    t.from, t.to, t.duration
                ));
            }
            let mut when = Vec::with_capacity(t.when.len());
            for c in &t.when {
                when.push(match c {
                    Condition::IsTrue(p) => BCond::IsTrue(self.param(p, user, &["bool"])?),
                    Condition::IsFalse(p) => BCond::IsFalse(self.param(p, user, &["bool"])?),
                    Condition::Greater(p, v) => {
                        BCond::Greater(self.param(p, user, &["float", "int"])?, *v)
                    }
                    Condition::Less(p, v) => {
                        BCond::Less(self.param(p, user, &["float", "int"])?, *v)
                    }
                    Condition::Equals(p, v) => BCond::Equals(self.param(p, user, &["int"])?, *v),
                    Condition::NotEquals(p, v) => {
                        BCond::NotEquals(self.param(p, user, &["int"])?, *v)
                    }
                    Condition::Event(p) => BCond::Event(self.param(p, user, &["event"])?),
                    Condition::Finished => BCond::Finished,
                    Condition::ExitTime(v) => BCond::ExitTime(*v),
                    Condition::StateTime(v) => BCond::StateTime(*v),
                });
            }
            transitions.push(BTransition {
                from,
                to,
                duration: t.duration,
                when,
            });
        }
        Ok(BMachine {
            name: m.name.clone(),
            default,
            states,
            transitions,
        })
    }

    fn finish(mut self) -> Result<Arc<BoundGraph>, AnimError> {
        let mut nodes = Vec::with_capacity(self.graph.nodes.len());
        for decl in &self.graph.nodes {
            nodes.push(self.bind_node(decl)?);
        }
        let mut machines = Vec::with_capacity(self.graph.machines.len());
        for m in &self.graph.machines {
            machines.push(self.bind_machine(m)?);
        }
        let mut montages = Vec::with_capacity(self.graph.montages.len());
        for m in &self.graph.montages {
            if montages.iter().any(|o: &BMontage| o.name == m.name) {
                return err(format!("montage {} is declared twice", m.name));
            }
            montages.push(self.bind_montage(m)?);
        }
        let root = self.node(&self.graph.root, "the graph root")?;
        // No cycles, through blends or through machines' states.
        let mut mark = vec![0u8; nodes.len()];
        for i in 0..nodes.len() {
            check_cycle(&nodes, &machines, i as u16, &mut mark, &self.graph.nodes)?;
        }
        for m in &mut machines {
            for s in &mut m.states {
                let mut seen = vec![false; nodes.len()];
                collect(&nodes, s.node, &mut seen);
                s.subtree = (0..nodes.len() as u16)
                    .filter(|i| seen[*i as usize])
                    .collect();
                s.nested = s
                    .subtree
                    .iter()
                    .filter_map(|n| match nodes[*n as usize] {
                        BNode::Machine(m) => Some(m),
                        _ => None,
                    })
                    .collect();
            }
        }
        let mut memo = vec![None; nodes.len()];
        let scratch = scratch_need(&nodes, &machines, root, &mut memo) + 1;
        let reference = Pose::rest(&self.skeleton);
        Ok(Arc::new(BoundGraph {
            hash: self.graph.content_hash(),
            source: self.graph.clone(),
            skeleton: self.skeleton,
            clips: self.clips,
            params: self.params,
            ease: self.ease,
            node_names: self.graph.nodes.iter().map(|n| n.name.clone()).collect(),
            nodes,
            machines,
            slots: self.slots,
            montages,
            root,
            scratch,
            reference,
            net: None,
        }))
    }
}

fn kind_name(kind: &ParamKind) -> &'static str {
    match kind {
        ParamKind::Float(_) => "float",
        ParamKind::Bool(_) => "bool",
        ParamKind::Int(_) => "int",
        ParamKind::Event => "event",
    }
}

/// Children of a node, machines' states included.
pub(crate) fn children(node: &BNode, machines: &[BMachine], out: &mut Vec<u16>) {
    match node {
        BNode::Clip { .. } => {}
        BNode::Blend1D { points, .. } => out.extend(points.iter().map(|p| p.1)),
        BNode::Blend2D { points, .. } => out.extend(points.iter().map(|p| p.1)),
        BNode::Lerp { a, b, .. } => out.extend([*a, *b]),
        BNode::Additive { base, add, .. } => out.extend([*base, *add]),
        BNode::Layered { base, layer, .. } => out.extend([*base, *layer]),
        BNode::Slot { input, .. } => out.push(*input),
        BNode::Machine(m) => {
            if let Some(m) = machines.get(*m as usize) {
                out.extend(m.states.iter().map(|s| s.node));
            }
        }
    }
}

fn check_cycle(
    nodes: &[BNode],
    machines: &[BMachine],
    at: u16,
    mark: &mut [u8],
    decls: &[NodeDecl],
) -> Result<(), AnimError> {
    match mark[at as usize] {
        2 => return Ok(()),
        1 => {
            return err(format!(
                "node {} is part of a cycle",
                decls[at as usize].name
            ))
        }
        _ => {}
    }
    mark[at as usize] = 1;
    let mut kids = Vec::new();
    children(&nodes[at as usize], machines, &mut kids);
    for k in kids {
        check_cycle(nodes, machines, k, mark, decls)?;
    }
    mark[at as usize] = 2;
    Ok(())
}

fn collect(nodes: &[BNode], at: u16, seen: &mut [bool]) {
    if seen[at as usize] {
        return;
    }
    seen[at as usize] = true;
    // Machines' states keep their own phases; a state's subtree stops at a machine node.
    if matches!(nodes[at as usize], BNode::Machine(_)) {
        return;
    }
    let mut kids = Vec::new();
    children(&nodes[at as usize], &[], &mut kids);
    for k in kids {
        collect(nodes, k, seen);
    }
}

/// Scratch poses a node needs below its own output.
fn scratch_need(
    nodes: &[BNode],
    machines: &[BMachine],
    at: u16,
    memo: &mut Vec<Option<usize>>,
) -> usize {
    if let Some(n) = memo[at as usize] {
        return n;
    }
    let need = |n: u16, memo: &mut Vec<Option<usize>>| scratch_need(nodes, machines, n, memo);
    let n = match &nodes[at as usize] {
        BNode::Clip { .. } => 0,
        BNode::Blend1D { .. } | BNode::Blend2D { .. } => 1,
        BNode::Lerp { a, b, .. } => need(*a, memo).max(1 + need(*b, memo)),
        BNode::Additive { base, add, .. } => need(*base, memo).max(1 + need(*add, memo)),
        BNode::Layered { base, layer, .. } => need(*base, memo).max(1 + need(*layer, memo)),
        BNode::Slot { input, .. } => need(*input, memo).max(1),
        BNode::Machine(m) => {
            let states: Vec<u16> = machines
                .get(*m as usize)
                .map(|m| m.states.iter().map(|s| s.node).collect())
                .unwrap_or_default();
            1 + states.iter().map(|s| need(*s, memo)).max().unwrap_or(0)
        }
    };
    memo[at as usize] = Some(n);
    n
}
