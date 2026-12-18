//! The brain runtime: each scheduled brain thinks once a tick through its state machine and tree,
//! in entity order, with its own seeded random stream.

use euc_ecs::{Component, Entity, Resource, SystemDesc, World};
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_physics::WorldTransform;

use std::sync::Arc;

use crate::{
    ActionOutcome, ActionResult, BbChangeMask, Blackboard, Brain, BrainActions, BrainAsset,
    BrainAssetId, BrainCtx, BrainLibrary, BrainScheduler, BrainSlot, BtRunner, BtState, BtStatus,
    BtTaskRegistry, BtTrace, CallPolice, CombatTuning, Perception, PerceptionConfig,
    PerceptionMemory, StateHost, UtilityBatch, UtilityPick, UtilityState, UtilityView, PERCEIVE,
};

/// The decide system.
pub const DECIDE: &str = "ai.decide";
/// The access name behaviour's systems write.
pub const AI_ACCESS: &str = "euc_behavior::Brains";

/// The behaviour tick count and the seed brains' random streams split from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrainClock {
    pub tick: u64,
    pub seed: u64,
}

impl Resource for BrainClock {}

/// One brain's place in its asset: the active state, each tree's state, each state's last tree
/// result and its place in each utility set.
#[derive(Clone, Debug)]
pub struct BrainRuntime {
    /// The active leaf state, once the machine has started.
    pub leaf: Option<u16>,
    pub trees: Vec<BtState>,
    /// The last finished result of the tree each state hosts, since the state was entered. For a
    /// state hosting a utility set, the last finished result of its chosen option's tree.
    pub state_status: Vec<Option<BtStatus>>,
    /// One per utility set in the asset (BEH-11).
    pub utility: Vec<UtilityState>,
    pub rng: Rng,
    /// Recorded when the brain has `BrainFlags::DEBUG_TRACE`.
    pub trace: Vec<(u64, BtTrace)>,
    /// The latest state changes, oldest first, as (tick, from leaf, to leaf): at most
    /// [`MAX_KEPT_TRANSITIONS`], so a brain that changes state for a whole server session holds
    /// a fixed amount (BEH-22). A think makes at most one, so the trace, which reads this tick's,
    /// always finds it.
    pub transitions: Vec<(u64, u16, u16)>,
}

/// The most state changes a [`BrainRuntime`] keeps.
pub const MAX_KEPT_TRANSITIONS: usize = 16;

impl Component for BrainRuntime {}

impl BrainRuntime {
    pub fn new(asset: &BrainAsset, seed: u64, entity: Entity) -> Self {
        Self {
            leaf: None,
            trees: asset.trees.iter().map(|t| t.new_state()).collect(),
            state_status: vec![None; asset.machine.as_ref().map_or(0, |m| m.states.len())],
            utility: vec![UtilityState::default(); asset.utility.len()],
            rng: Rng::stream(seed, StreamId(entity.to_bits())),
            trace: Vec::new(),
            transitions: Vec::new(),
        }
    }
}

/// The parts of one brain a think reads and writes.
pub struct ThinkParts<'a> {
    pub entity: Entity,
    pub tick: u64,
    pub bb: &'a mut Blackboard,
    pub squad_bb: Option<&'a Blackboard>,
    pub actions: &'a mut BrainActions,
    pub perception: Option<&'a PerceptionMemory>,
    pub outcomes: &'a [ActionResult],
    pub runtime: &'a mut BrainRuntime,
    pub tracing: bool,
    /// Where the brain's eyes are, when it has a body.
    pub pos: Option<WorldPos>,
    pub tier: Option<&'a crate::DifficultyTier>,
}

/// A think between its steps: what the first step found, carried to the next.
struct Step {
    changed: BbChangeMask,
    trace: Vec<BtTrace>,
    /// The brain's stream while it thinks; written back at the end.
    rng: Rng,
    /// The running host: its state (none without a machine) and what it hosts.
    host: Option<(Option<u16>, StateHost)>,
    /// A utility host's choice, and the option that was running before it.
    pick: Option<UtilityPick>,
    was_running: Option<u8>,
}

fn ctx<'b>(p: &'b mut ThinkParts<'_>, rng: &'b mut Rng) -> BrainCtx<'b> {
    BrainCtx {
        entity: p.entity,
        tick: p.tick,
        bb: p.bb,
        squad_bb: p.squad_bb,
        actions: p.actions,
        perception: p.perception,
        outcomes: p.outcomes,
        rng,
        pos: p.pos,
        tier: p.tier,
        scratch: 0,
    }
}

/// The tree a utility state's current option runs, when one is chosen.
fn option_tree(asset: &BrainAsset, runtime: &BrainRuntime, set: u16) -> Option<u16> {
    let s = asset.utility.get(usize::from(set))?;
    let c = runtime.utility.get(usize::from(set))?.current?;
    (usize::from(c) < s.len()).then(|| s.option_tree(usize::from(c)))
}

/// Step 1: the threat keys, the tick's changes and a state machine transition.
fn begin(asset: &BrainAsset, registry: &BtTaskRegistry, p: &mut ThinkParts<'_>) -> Step {
    p.bb.begin_tick(p.tick);
    crate::civilian::write_threat_keys(p.bb, p.perception);
    let changed = p.bb.take_changes();
    if p.runtime.trees.len() != asset.trees.len() {
        p.runtime.trees = asset.trees.iter().map(|t| t.new_state()).collect();
    }
    if p.runtime.utility.len() != asset.utility.len() {
        p.runtime.utility = vec![UtilityState::default(); asset.utility.len()];
    }
    let mut step = Step {
        changed,
        trace: Vec::new(),
        rng: p.runtime.rng.clone(),
        host: None,
        pick: None,
        was_running: None,
    };
    let Some(m) = &asset.machine else {
        step.host = Some((None, StateHost::Tree(0)));
        return step;
    };
    let tracing = p.tracing;
    if p.runtime.state_status.len() != m.states.len() {
        p.runtime.state_status = vec![None; m.states.len()];
    }
    let leaf = *p.runtime.leaf.get_or_insert_with(|| m.descend(m.initial));
    let fired = {
        let bb = &*p.bb;
        let status = &p.runtime.state_status;
        m.fire(
            leaf,
            |k, op, v| op.eval(bb.get_dyn(k), v),
            |s| status[usize::from(s)],
        )
    };
    let leaf = match fired {
        Some((_from, to)) => {
            let new_leaf = m.descend(to);
            let (old, new) = (m.path(leaf), m.path(new_leaf));
            // States the transition leaves: the old path below the common ancestor, and the
            // target itself when it was already active (it is re-entered).
            let mut keep = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            if let Some(pos) = new.iter().position(|s| *s == to) {
                keep = keep.min(pos);
            }
            let mut rng = step.rng.clone();
            let mut runner = BtRunner {
                registry,
                trace: tracing.then_some(&mut step.trace),
            };
            if let Some((h, host)) = m.running_host(leaf) {
                let host_left = !new[..keep].contains(&h);
                match host {
                    StateHost::Tree(t) => {
                        if host_left || m.running_tree(new_leaf).map(|x| x.1) != Some(t) {
                            let ti = usize::from(t);
                            let mut trees = std::mem::take(&mut p.runtime.trees);
                            let mut c = ctx(p, &mut rng);
                            runner.abort(&asset.trees[ti], &mut trees[ti], &mut c);
                            p.runtime.trees = trees;
                        }
                    }
                    StateHost::Utility(u) => {
                        if host_left || m.running_host(new_leaf) != Some((h, host)) {
                            if let Some(t) = option_tree(asset, p.runtime, u) {
                                let ti = usize::from(t);
                                let mut trees = std::mem::take(&mut p.runtime.trees);
                                let mut c = ctx(p, &mut rng);
                                runner.abort(&asset.trees[ti], &mut trees[ti], &mut c);
                                p.runtime.trees = trees;
                            }
                            p.runtime.utility[usize::from(u)].current = None;
                        }
                    }
                }
            }
            step.rng = rng;
            for s in &new[keep..] {
                let st = &m.states[usize::from(*s)];
                p.runtime.state_status[usize::from(*s)] = None;
                if let Some(t) = st.tree {
                    p.runtime.trees[usize::from(t)] = asset.trees[usize::from(t)].new_state();
                }
                if let Some(u) = st.utility {
                    p.runtime.utility[usize::from(u)].current = None;
                }
            }
            if p.runtime.transitions.len() >= MAX_KEPT_TRANSITIONS {
                let over = p.runtime.transitions.len() + 1 - MAX_KEPT_TRANSITIONS;
                p.runtime.transitions.drain(..over);
            }
            p.runtime.transitions.push((p.tick, leaf, new_leaf));
            p.runtime.leaf = Some(new_leaf);
            new_leaf
        }
        None => leaf,
    };
    step.host = m.running_host(leaf).map(|(h, host)| (Some(h), host));
    step
}

/// The utility set the brain's running host scores, if any.
fn utility_host(step: &Step) -> Option<u16> {
    match step.host {
        Some((_, StateHost::Utility(u))) => Some(u),
        _ => None,
    }
}

/// Step 2 for one brain: selection from its scores (R4).
fn choose(
    asset: &BrainAsset,
    scores: &[f32],
    runtime: &mut BrainRuntime,
    tick: u64,
    step: &mut Step,
) {
    let Some(u) = utility_host(step) else {
        return;
    };
    let ui = usize::from(u);
    let running = option_tree(asset, runtime, u)
        .is_some_and(|t| runtime.trees[usize::from(t)].status == Some(BtStatus::Running));
    step.was_running = if running {
        runtime.utility[ui].current
    } else {
        None
    };
    step.pick = asset.utility[ui].select(
        scores,
        &mut runtime.utility[ui],
        running,
        tick,
        &mut step.rng,
    );
}

/// Step 3: start or keep the chosen option, then run the host's tree.
fn finish(
    asset: &BrainAsset,
    registry: &BtTaskRegistry,
    p: &mut ThinkParts<'_>,
    mut step: Step,
) -> Option<BtStatus> {
    let mut rng = step.rng.clone();
    let result = {
        let mut runner = BtRunner {
            registry,
            trace: p.tracing.then_some(&mut step.trace),
        };
        let tree = match step.host {
            None => None,
            Some((host, StateHost::Tree(t))) => Some((host, t)),
            Some((host, StateHost::Utility(u))) => {
                let set = &asset.utility[usize::from(u)];
                // A switch away from a running option aborts it.
                if let Some(prev) = step.was_running
                    && step.pick.is_none_or(|pk| pk.option != prev)
                {
                    let ti = usize::from(set.option_tree(usize::from(prev)));
                    let mut trees = std::mem::take(&mut p.runtime.trees);
                    let mut c = ctx(p, &mut rng);
                    runner.abort(&asset.trees[ti], &mut trees[ti], &mut c);
                    p.runtime.trees = trees;
                }
                step.pick.map(|pk| {
                    let t = set.option_tree(usize::from(pk.option));
                    if pk.start {
                        p.runtime.trees[usize::from(t)] = asset.trees[usize::from(t)].new_state();
                    }
                    (host, t)
                })
            }
        };
        tree.map(|(host, t)| {
            let ti = usize::from(t);
            let mut trees = std::mem::take(&mut p.runtime.trees);
            let mut c = ctx(p, &mut rng);
            // A key change the transition check consumed still reaches the tree's observers.
            let s = runner.tick(&asset.trees[ti], &mut trees[ti], &mut c, &step.changed);
            p.runtime.trees = trees;
            if let (Some(h), true) = (host, s != BtStatus::Running) {
                p.runtime.state_status[usize::from(h)] = Some(s);
            }
            s
        })
    };
    p.runtime.rng = rng;
    if p.tracing {
        let tick = p.tick;
        p.runtime
            .trace
            .extend(step.trace.into_iter().map(|t| (tick, t)));
    }
    result
}

/// The view of one brain a utility set scores.
fn view<'v>(
    entity: Entity,
    tick: u64,
    bb: &'v Blackboard,
    perception: Option<&'v PerceptionMemory>,
    pos: Option<WorldPos>,
    state: &'v UtilityState,
) -> UtilityView<'v> {
    UtilityView {
        entity,
        tick,
        bb,
        perception,
        pos,
        state,
    }
}

/// One think: write the threat keys, take a state machine transition if one fires, choose a
/// utility state's option (a batch of one), then run the active tree.
pub fn think(asset: &BrainAsset, registry: &BtTaskRegistry, p: ThinkParts<'_>) -> Option<BtStatus> {
    let mut p = p;
    let mut step = begin(asset, registry, &mut p);
    if let Some(u) = utility_host(&step) {
        let mut batch = UtilityBatch::default();
        let set = &asset.utility[usize::from(u)];
        let scores = {
            let st = &p.runtime.utility[usize::from(u)];
            batch.score(set, registry, 1, |_| {
                view(p.entity, p.tick, p.bb, p.perception, p.pos, st)
            })
        };
        choose(asset, scores, p.runtime, p.tick, &mut step);
    }
    finish(asset, registry, &mut p, step)
}

/// One chosen brain's parts, loaded from the world for the three passes.
struct Loaded {
    entity: Entity,
    asset_id: BrainAssetId,
    asset: Arc<BrainAsset>,
    bb: Blackboard,
    actions: BrainActions,
    runtime: BrainRuntime,
    squad_bb: Option<Blackboard>,
    perception: Option<PerceptionMemory>,
    /// The eyes, and the body's position.
    pos: Option<WorldPos>,
    body: Option<WorldPos>,
    outcomes: Vec<ActionResult>,
    tracing: bool,
    /// Whether `call_police` was on before the think.
    calling: bool,
}

impl Loaded {
    fn parts<'a>(&'a mut self, tick: u64, tier: &'a crate::DifficultyTier) -> ThinkParts<'a> {
        ThinkParts {
            entity: self.entity,
            tick,
            bb: &mut self.bb,
            squad_bb: self.squad_bb.as_ref(),
            actions: &mut self.actions,
            perception: self.perception.as_ref(),
            outcomes: &self.outcomes,
            runtime: &mut self.runtime,
            tracing: self.tracing,
            pos: self.pos,
            tier: Some(tier),
        }
    }
}

/// `ai.decide`: every scheduled brain thinks, in three passes (BEH-11 R5). Pass 1, in the
/// scheduler's order, loads each brain, writes its threat keys and takes a transition. Pass 2
/// scores the brains whose running host is a utility set, one batch per (asset, set), and
/// selects. Pass 3, in the scheduler's order, runs each brain's tree, sends [`CallPolice`] when a
/// think turns `call_police` on, and writes the brain back. Brains are independent within a tick,
/// so a brain decides exactly as a lone [`think`] would.
#[derive(Default)]
pub struct Decider {
    batch: UtilityBatch,
    /// (asset, set, index into the loaded brains), sorted to make the groups.
    groups: Vec<(BrainAssetId, u16, usize)>,
}

impl Decider {
    pub fn run(&mut self, world: &mut World) {
        let Some(library) = world.resource::<BrainLibrary>().cloned() else {
            return;
        };
        let registry = world
            .resource::<BtTaskRegistry>()
            .cloned()
            .unwrap_or_default();
        let mut clock = world.resource::<BrainClock>().copied().unwrap_or_default();
        let tick = clock.tick;
        let mut slots: Vec<BrainSlot> = world
            .query::<Entity>()
            .iter(world)
            .filter_map(|e| {
                world.get::<Brain>(e).map(|b| BrainSlot {
                    entity: e,
                    brain: *b,
                })
            })
            .collect();
        let chosen = match world.resource_mut::<BrainScheduler>() {
            Some(s) => s.select(tick, &mut slots),
            None => return,
        };
        for slot in &slots {
            let _ = world.insert(slot.entity, slot.brain);
        }
        let tuning = world
            .resource::<CombatTuning>()
            .copied()
            .unwrap_or_default();
        let tier = *tuning.tier();
        let outcomes = world.read_events::<ActionOutcome>();
        // Pass 1.
        let mut loaded = Vec::with_capacity(chosen.len());
        let mut steps = Vec::with_capacity(chosen.len());
        for (entity, _reason) in chosen {
            let Some(mut l) = load(world, &library, entity, clock.seed, &outcomes) else {
                continue;
            };
            let asset = l.asset.clone();
            steps.push(begin(&asset, &registry, &mut l.parts(tick, &tier)));
            loaded.push(l);
        }
        // Pass 2.
        self.groups.clear();
        for (i, s) in steps.iter().enumerate() {
            if let Some(u) = utility_host(s) {
                self.groups.push((loaded[i].asset_id, u, i));
            }
        }
        self.groups.sort_unstable();
        let mut g = 0;
        while g < self.groups.len() {
            let (id, u, _) = self.groups[g];
            let end = g + self.groups[g..]
                .iter()
                .take_while(|x| x.0 == id && x.1 == u)
                .count();
            let members = &self.groups[g..end];
            let asset = loaded[members[0].2].asset.clone();
            let set = &asset.utility[usize::from(u)];
            let n = set.len();
            let scores = self.batch.score(set, &registry, members.len(), |k| {
                let l = &loaded[members[k].2];
                view(
                    l.entity,
                    tick,
                    &l.bb,
                    l.perception.as_ref(),
                    l.pos,
                    &l.runtime.utility[usize::from(u)],
                )
            });
            for (k, m) in members.iter().enumerate() {
                let l = &mut loaded[m.2];
                choose(
                    &asset,
                    &scores[k * n..(k + 1) * n],
                    &mut l.runtime,
                    tick,
                    &mut steps[m.2],
                );
            }
            g = end;
        }
        // Pass 3.
        for (mut l, step) in loaded.into_iter().zip(steps) {
            let asset = l.asset.clone();
            finish(&asset, &registry, &mut l.parts(tick, &tier), step);
            if l.actions.call_police
                && !l.calling
                && let Some(at) = l.body
            {
                let rec = crate::civilian::threat(l.perception.as_ref());
                world.send_event(CallPolice {
                    caller: l.entity,
                    at,
                    suspect: rec.map(|r| r.target),
                    seen_at: rec.map(|r| r.last_pos),
                    tick,
                });
            }
            let entity = l.entity;
            let _ = world.insert(entity, l.bb);
            let _ = world.insert(entity, l.actions);
            let _ = world.insert(entity, l.runtime);
            crate::debug::record_trace(world, entity, tick);
        }
        clock.tick += 1;
        world.insert_resource(clock);
    }
}

/// Every scheduled brain thinks, through a fresh [`Decider`].
pub fn run_brains(world: &mut World) {
    Decider::default().run(world);
}

fn load(
    world: &World,
    library: &BrainLibrary,
    entity: Entity,
    seed: u64,
    outcomes: &[ActionOutcome],
) -> Option<Loaded> {
    let brain = world.get::<Brain>(entity).copied()?;
    let asset = library.get(brain.asset).cloned()?;
    let bb = match world.get::<Blackboard>(entity) {
        Some(b) if b.layout() == &asset.layout => b.clone(),
        _ => Blackboard::new(asset.layout.clone()),
    };
    let actions = world
        .get::<BrainActions>(entity)
        .copied()
        .unwrap_or_default();
    let runtime = world
        .get::<BrainRuntime>(entity)
        .cloned()
        .unwrap_or_else(|| BrainRuntime::new(&asset, seed, entity));
    let squad_bb = brain
        .squad
        .and_then(|s| world.get::<Blackboard>(s).cloned());
    let perception = world.get::<PerceptionMemory>(entity).cloned();
    let body = world.get::<WorldTransform>(entity).map(|t| t.position);
    let pos = body.map(|b| {
        let eye = world
            .get::<Perception>(entity)
            .map_or(1.6, |p| p.eye_height_m);
        b.offset(Vec3::new(0.0, eye, 0.0))
    });
    Some(Loaded {
        entity,
        asset_id: brain.asset,
        asset,
        bb,
        calling: actions.call_police,
        actions,
        runtime,
        squad_bb,
        perception,
        pos,
        body,
        outcomes: outcomes
            .iter()
            .filter(|o| o.entity == entity)
            .map(|o| o.result)
            .collect(),
        tracing: brain.flags.contains(crate::BrainFlags::DEBUG_TRACE),
    })
}

/// Installs the brain library, task registry, scheduler, perception config and combat tuning,
/// and the `ai.perceive`, `ai.squads` and `ai.decide` systems, in that order.
#[derive(Clone, Copy, Debug, Default)]
pub struct BehaviorPlugin;

impl BehaviorPlugin {
    pub fn install(&self, world: &mut World) {
        if world.resource::<BrainLibrary>().is_none() {
            world.insert_resource(BrainLibrary::default());
        }
        if world.resource::<BtTaskRegistry>().is_none() {
            world.insert_resource(BtTaskRegistry::default());
        }
        if world.resource::<BrainScheduler>().is_none() {
            world.insert_resource(BrainScheduler::default());
        }
        if world.resource::<BrainClock>().is_none() {
            world.insert_resource(BrainClock::default());
        }
        if world.resource::<PerceptionConfig>().is_none() {
            world.insert_resource(PerceptionConfig::default());
        }
        if world.resource::<CombatTuning>().is_none() {
            world.insert_resource(CombatTuning::default());
        }
        world.add_system_with(
            SystemDesc {
                name: PERCEIVE,
                reads: &[euc_physics::PHYSICS_ACCESS],
                writes: &[AI_ACCESS],
            },
            {
                // Its buffers are kept from tick to tick, so a warm tick allocates nothing.
                let mut perceiver = crate::Perceiver::default();
                move |world: &mut World| perceiver.run(world)
            },
        );
        world.add_system_with(
            SystemDesc {
                name: crate::SQUADS,
                reads: &[],
                writes: &[AI_ACCESS],
            },
            crate::coordinate_squads,
        );
        world.add_system_with(
            SystemDesc {
                name: DECIDE,
                reads: &[],
                writes: &[AI_ACCESS],
            },
            {
                // Its batch's columns are kept from tick to tick.
                let mut decider = Decider::default();
                move |world: &mut World| decider.run(world)
            },
        );
        // Perception on the bodies after the step (when the world has one), then squads, then
        // brains on this tick's percepts (ECS-12e). A world's bots act on the decisions at the
        // start of the next tick.
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_physics::SYNC_OUT, PERCEIVE, crate::SQUADS, DECIDE],
        );
    }
}
