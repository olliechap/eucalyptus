//! Crowd characters that move between a clip phase and a graph (ANIM-11).
//!
//! A crowd character carries a [`CrowdAnim`]: the graph it gets when it comes close, the node of
//! that graph whose phase is the crowd phase, the clip and rate it plays without a graph, and the
//! parameter values the graph starts with. Far away it is a [`PhaseOnly`]: one clip's phase,
//! advanced each tick, with no graph instance (module rule 7). `anim.evaluate` moves it between
//! the two forms first thing each tick, on the calling thread, in entity order:
//!
//! - **Pins first.** `AnimLodPin(PhaseOnly)` keeps it a phase at any distance (and returns a
//!   promoted one once its graph is settled); any other pin gives it a graph whatever its
//!   distance and keeps it.
//! - **No viewer** (a server): nothing moves by distance.
//! - **Distance, with a band.** It gets a graph within `anim.lod_distances_m.quarter` (80 m) and
//!   goes back to a phase only past that plus `anim.crowd_demote_margin_m` (16 m).
//! - **A cap, nearest first.** At most `anim.crowd_promotions_per_tick` (8) get a graph a tick;
//!   the rest wait, counted.
//! - **Settled graphs only.** A graph goes back to a phase only when every machine is in its
//!   default state with no crossfade, no montage plays, and nothing drives or predicts it.
//!
//! A promotion builds the instance ([`CrowdAnim::instance_at`]) seeked to the phase from before
//! this tick's advance; the graph step then evaluates it on the same tick on the ordinary path,
//! so its pose is the clip at the phase a [`PhaseOnly`] twin reaches this tick. A demotion takes
//! the node's phase plus the time a reduced-rate character still owes, and this tick's time, so
//! it continues where a full-rate twin would be. Once a character has a graph its rate follows
//! the LOD policy (Full, Half or Quarter by distance or pin).
//!
//! Both phase loops advance a [`PhaseOnly`]'s clip fade with its phase and count it in
//! `AnimStats::crowd_fading` (ANIM-27). A demotion starts no fade, and a promotion drops one,
//! counted in `AnimStats::crowd_fades_dropped`.

use std::sync::Arc;

use euc_ecs::{Component, Entity, QueryState, With, Without, World};
use euc_math::WorldPos;
use euc_physics::WorldTransform;

use crate::clip::RootMotionDelta;
use crate::debug::IkGoals;
use crate::ecs::{AnimHotReloaded, AnimNotifies, AnimStats};
use crate::graph::{BNode, BoundGraph, ParamKind};
use crate::pose::SkinningPalette;
use crate::tick_pose::PreviousPose;
use crate::{
    AnimClip, AnimConfig, AnimError, AnimExternalStep, AnimGraphInstance, AnimLod, AnimLodPin,
    AnimLodState, ParamValue, PhaseOnly, Pose,
};

/// A crowd character's archetype: what it plays without a graph and the graph it gets when it
/// comes close. Holds the shared graph only, never an instance.
#[derive(Clone, Debug)]
pub struct CrowdAnim {
    graph: Arc<BoundGraph>,
    node: String,
    clip: Arc<AnimClip>,
    rate: f32,
    params: Vec<(String, ParamValue)>,
}

impl Component for CrowdAnim {}

impl CrowdAnim {
    /// `node` is a clip or blend-space node the graph evaluates in its default states; the clip
    /// is on the graph's skeleton. For the pose not to jump at promotion, the node should play
    /// the clip at `rate` with the parameters [`Self::with_param`] sets.
    pub fn new(
        graph: Arc<BoundGraph>,
        node: &str,
        clip: Arc<AnimClip>,
        rate: f32,
    ) -> Result<Self, AnimError> {
        let index = graph
            .node_names
            .iter()
            .position(|n| n == node)
            .ok_or_else(|| AnimError::Graph(format!("no node named {node}")))?;
        if !matches!(
            graph.nodes[index],
            BNode::Clip { .. } | BNode::Blend1D { .. } | BNode::Blend2D { .. }
        ) {
            return Err(AnimError::Graph(format!(
                "{node} is not a clip or blend space"
            )));
        }
        if !default_subtree_holds(&graph, graph.root, index as u16, 0) {
            return Err(AnimError::Graph(format!(
                "{node} is not evaluated in the graph's default states"
            )));
        }
        if clip.skeleton != graph.skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: clip.skeleton,
                pose: graph.skeleton.hash,
            });
        }
        if !rate.is_finite() {
            return Err(AnimError::Graph(format!("crowd rate cannot be {rate}")));
        }
        Ok(Self {
            graph,
            node: node.to_string(),
            clip,
            rate,
            params: Vec::new(),
        })
    }

    /// A parameter value the graph starts with on promotion; an eased float starts eased to it.
    pub fn with_param(mut self, name: &str, value: ParamValue) -> Result<Self, AnimError> {
        let i = self
            .graph
            .param_index(name)
            .ok_or_else(|| AnimError::UnknownParam(name.to_string()))?;
        let expected = match self.graph.params[i as usize].1 {
            ParamKind::Float(_) => "float",
            ParamKind::Bool(_) => "bool",
            ParamKind::Int(_) => "int",
            ParamKind::Event => "event",
        };
        if value.kind() != expected {
            return Err(AnimError::ParamKind {
                name: name.to_string(),
                expected,
                found: value.kind(),
            });
        }
        if let ParamValue::Float(v) = value
            && !v.is_finite()
        {
            return Err(AnimError::Graph(format!("{name} cannot be {v}")));
        }
        match self.params.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => self.params.push((name.to_string(), value)),
        }
        Ok(self)
    }

    pub fn graph(&self) -> &Arc<BoundGraph> {
        &self.graph
    }

    pub fn node(&self) -> &str {
        &self.node
    }

    pub fn clip(&self) -> &Arc<AnimClip> {
        &self.clip
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// The crowd form at `phase`.
    pub fn phase_only(&self, phase: f32) -> PhaseOnly {
        PhaseOnly::new(Arc::clone(&self.clip), phase, self.rate)
    }

    /// The instance a promotion builds: parameters set (eased ones at once), `node` seeked to
    /// `phase`.
    pub fn instance_at(&self, phase: f32) -> AnimGraphInstance {
        let mut instance = AnimGraphInstance::new(Arc::clone(&self.graph));
        for (name, value) in &self.params {
            // Checked by `with_param`.
            let _ = instance.set_at_once(name, *value);
        }
        // Checked by `new`.
        let _ = instance.seek_node(&self.node, phase);
        instance
    }
}

/// Whether `target` is under `node` when every machine is in its default state: through
/// blends, additive and layered inputs, slots and nested machines' default states.
fn default_subtree_holds(graph: &BoundGraph, node: u16, target: u16, depth: u32) -> bool {
    if node == target {
        return true;
    }
    // A bound graph has no cycles; the bound is a guard only.
    if depth > 256 {
        return false;
    }
    let next = |n: u16| default_subtree_holds(graph, n, target, depth + 1);
    match &graph.nodes[node as usize] {
        BNode::Clip { .. } | BNode::Blend1D { .. } | BNode::Blend2D { .. } => false,
        BNode::Lerp { a, b, .. } => next(*a) || next(*b),
        BNode::Additive { base, add, .. } => next(*base) || next(*add),
        BNode::Layered { base, layer, .. } => next(*base) || next(*layer),
        BNode::Slot { input, .. } => next(*input),
        BNode::Machine(m) => {
            let machine = &graph.machines[*m as usize];
            next(machine.states[machine.default as usize].node)
        }
    }
}

/// A crowd character due a graph this tick, with its phase before this tick's advance.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    distance: f64,
    bits: u64,
    entity: Entity,
    phase: f32,
    /// Its PhaseOnly crossfades after this tick's advance (ANIM-27).
    fading: bool,
}

/// Crowd characters in their phase form, read and advanced in one pass.
type Phases = QueryState<
    (
        Entity,
        &'static mut PhaseOnly,
        Option<&'static WorldTransform>,
        Option<&'static AnimLodPin>,
    ),
    (With<CrowdAnim>, Without<AnimGraphInstance>),
>;

/// Crowd characters with a graph.
type Graphs = QueryState<
    (
        Entity,
        Option<&'static WorldTransform>,
        Option<&'static AnimLodPin>,
    ),
    (With<CrowdAnim>, With<AnimGraphInstance>),
>;

/// Crowd characters with neither form yet.
type Fresh = QueryState<
    Entity,
    (
        With<CrowdAnim>,
        Without<PhaseOnly>,
        Without<AnimGraphInstance>,
    ),
>;

/// The crowd step of `anim.evaluate`: kept between ticks so a steady tick allocates nothing
/// per character.
#[derive(Default)]
pub(crate) struct CrowdStep {
    phases: Option<Phases>,
    graphs: Option<Graphs>,
    fresh: Option<Fresh>,
    plain: Option<QueryState<&'static mut PhaseOnly, Without<CrowdAnim>>>,
    list: Vec<Entity>,
    candidates: Vec<Candidate>,
}

/// What a crowd character should be this tick, from its pin and distance.
fn wants_graph(
    promoted: bool,
    pin: Option<AnimLod>,
    distance: Option<f64>,
    promote_within: f64,
    demote_past: f64,
) -> bool {
    match pin {
        Some(AnimLod::PhaseOnly) => false,
        Some(_) => true,
        None => match distance {
            Some(d) if promoted => d <= demote_past,
            Some(d) => d <= promote_within,
            // No viewer or no transform: it keeps its form.
            None => promoted,
        },
    }
}

impl CrowdStep {
    /// Moves crowd characters between their forms and advances every phase that stays, adding
    /// to `stats`.
    pub(crate) fn run(
        &mut self,
        world: &mut World,
        config: &AnimConfig,
        dt: f32,
        viewer: Option<WorldPos>,
        stats: &mut AnimStats,
    ) {
        // Phases advanced this tick, less those promoted after their advance.
        let mut lods = 0u32;
        // ANIM-07's form: a phase with no archetype only advances.
        let plain = self.plain.get_or_insert_with(|| QueryState::new(world));
        for p in plain.iter_mut(world) {
            p.advance(dt);
            lods += 1;
            stats.crowd_fading += u32::from(p.fading());
        }

        // A crowd character with neither form starts as a phase at 0.
        let fresh = self.fresh.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(fresh.iter(world));
        for i in 0..self.list.len() {
            let entity = self.list[i];
            if let Some(first) = world.get::<CrowdAnim>(entity).map(|c| c.phase_only(0.0)) {
                let _ = world.insert(entity, first);
            }
        }

        let promote_within = f64::from(config.lod.quarter);
        let demote_past = promote_within + f64::from(config.crowd_demote_margin_m);
        let distance_of = |t: Option<&WorldTransform>| {
            viewer.and_then(|v| t.map(|t| t.position.relative_to(v).length() as f64))
        };

        // Graphs due a phase, in entity order.
        let graphs = self.graphs.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        for (entity, t, pin) in graphs.iter(world) {
            if !wants_graph(
                true,
                pin.map(|p| p.0),
                distance_of(t),
                promote_within,
                demote_past,
            ) {
                self.list.push(entity);
            }
        }
        self.list.sort_unstable_by_key(|e| e.to_bits());
        for i in 0..self.list.len() {
            if demote(world, self.list[i]) {
                stats.crowd_demoted += 1;
            } else {
                stats.crowd_demotions_waiting += 1;
            }
        }

        // Every phase advances; those due a graph are noted with the phase they had before.
        self.candidates.clear();
        let phases = self.phases.get_or_insert_with(|| QueryState::new(world));
        for (entity, p, t, pin) in phases.iter_mut(world) {
            let distance = distance_of(t);
            if wants_graph(
                false,
                pin.map(|p| p.0),
                distance,
                promote_within,
                demote_past,
            ) {
                self.candidates.push(Candidate {
                    distance: distance.unwrap_or(0.0),
                    bits: entity.to_bits(),
                    entity,
                    phase: p.phase,
                    fading: false,
                });
            }
            p.advance(dt);
            lods += 1;
            // Fades after this tick's advance (ANIM-27); a promotion below drops one.
            if p.fading() {
                stats.crowd_fading += 1;
                if let Some(c) = self.candidates.last_mut().filter(|c| c.entity == entity) {
                    c.fading = true;
                }
            }
        }

        // Promotions: nearest first, up to the cap, from the phase before this tick's advance.
        self.candidates
            .sort_unstable_by(|a, b| a.distance.total_cmp(&b.distance).then(a.bits.cmp(&b.bits)));
        let cap = config.crowd_promotions_per_tick as usize;
        for (k, c) in self.candidates.iter().enumerate() {
            if k >= cap {
                stats.crowd_promotions_deferred += 1;
            } else if promote(world, c.entity, c.phase) {
                stats.crowd_promoted += 1;
                lods -= 1;
                // The fade goes with the PhaseOnly (ANIM-27).
                if c.fading {
                    stats.crowd_fades_dropped += 1;
                    stats.crowd_fading -= 1;
                }
            }
        }
        stats.lods[AnimLod::PhaseOnly.index()] += lods;
    }
}

/// Gives a crowd character its graph, seeked to its phase. The graph step evaluates it this
/// tick.
fn promote(world: &mut World, entity: Entity, phase: f32) -> bool {
    let Some(instance) = world.get::<CrowdAnim>(entity).map(|c| c.instance_at(phase)) else {
        return false;
    };
    let _ = world.remove::<PhaseOnly>(entity);
    let _ = world.insert(entity, instance);
    let _ = world.insert(entity, Pose::default());
    true
}

/// Returns a settled crowd character to a phase; false (nothing changes) while its graph is
/// not settled.
fn demote(world: &mut World, entity: Entity) -> bool {
    if world.get::<AnimExternalStep>(entity).is_some() {
        return false;
    }
    let Some(crowd) = world.get::<CrowdAnim>(entity) else {
        return false;
    };
    let Some(instance) = world.get::<AnimGraphInstance>(entity) else {
        return false;
    };
    if !instance.is_settled() {
        return false;
    }
    let node_phase = instance.node_phase(&crowd.node).unwrap_or(0.0);
    let owed = world
        .get::<AnimLodState>(entity)
        .map_or(0.0, |s| s.pending_dt);
    let duration = crowd.clip.duration_s.max(1e-6);
    // The time owed comes now; this tick's time comes with the advance every phase gets.
    let phase = (node_phase + owed * crowd.rate / duration).rem_euclid(1.0);
    let form = crowd.phase_only(phase);
    let _ = world.remove::<AnimGraphInstance>(entity);
    let _ = world.remove::<Pose>(entity);
    let _ = world.remove::<AnimLodState>(entity);
    let _ = world.remove::<PreviousPose>(entity);
    let _ = world.remove::<SkinningPalette>(entity);
    let _ = world.remove::<AnimNotifies>(entity);
    let _ = world.remove::<RootMotionDelta>(entity);
    let _ = world.remove::<IkGoals>(entity);
    let _ = world.remove::<AnimHotReloaded>(entity);
    let _ = world.insert(entity, form);
    true
}
