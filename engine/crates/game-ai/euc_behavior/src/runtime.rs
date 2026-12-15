//! The brain runtime: each scheduled brain thinks once a tick through its state machine and tree,
//! in entity order, with its own seeded random stream.

use euc_ecs::{Component, Entity, Resource, SystemDesc, World};
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_physics::WorldTransform;

use crate::{
    ActionOutcome, ActionResult, Blackboard, Brain, BrainActions, BrainAsset, BrainCtx,
    BrainLibrary, BrainScheduler, BrainSlot, BtRunner, BtState, BtStatus, BtTaskRegistry, BtTrace,
    CombatTuning, Perception, PerceptionConfig, PerceptionMemory, PERCEIVE,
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

/// One brain's place in its asset: the active state, each tree's state and each state's last
/// tree result.
#[derive(Clone, Debug)]
pub struct BrainRuntime {
    /// The active leaf state, once the machine has started.
    pub leaf: Option<u16>,
    pub trees: Vec<BtState>,
    /// The last finished result of the tree each state hosts, since the state was entered.
    pub state_status: Vec<Option<BtStatus>>,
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

/// One think: take a state machine transition if one fires, then run the active tree.
pub fn think(asset: &BrainAsset, registry: &BtTaskRegistry, p: ThinkParts<'_>) -> Option<BtStatus> {
    let ThinkParts {
        entity,
        tick,
        bb,
        squad_bb,
        actions,
        perception,
        outcomes,
        runtime,
        tracing,
        pos,
        tier,
    } = p;
    bb.begin_tick(tick);
    let changed = bb.take_changes();
    if runtime.trees.len() != asset.trees.len() {
        runtime.trees = asset.trees.iter().map(|t| t.new_state()).collect();
    }
    let mut trace = Vec::new();
    let mut scratch_rng = runtime.rng.clone();
    let mut ctx = BrainCtx {
        entity,
        tick,
        bb,
        squad_bb,
        actions,
        perception,
        outcomes,
        rng: &mut scratch_rng,
        pos,
        tier,
        scratch: 0,
    };
    let mut runner = BtRunner {
        registry,
        trace: tracing.then_some(&mut trace),
    };
    let tree = match &asset.machine {
        None => Some((None, 0u16)),
        Some(m) => {
            if runtime.state_status.len() != m.states.len() {
                runtime.state_status = vec![None; m.states.len()];
            }
            let leaf = *runtime.leaf.get_or_insert_with(|| m.descend(m.initial));
            let fired = m.fire(
                leaf,
                |k, op, v| op.eval(ctx.bb.get_dyn(k), v),
                |s| runtime.state_status[usize::from(s)],
            );
            let leaf = match fired {
                Some((_from, to)) => {
                    let new_leaf = m.descend(to);
                    let (old, new) = (m.path(leaf), m.path(new_leaf));
                    // States the transition leaves: the old path below the common ancestor, and
                    // the target itself when it was already active (it is re-entered).
                    let mut keep = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
                    if let Some(pos) = new.iter().position(|s| *s == to) {
                        keep = keep.min(pos);
                    }
                    if let Some((_, t)) = m.running_tree(leaf) {
                        let host_left = m
                            .running_tree(leaf)
                            .is_some_and(|(h, _)| !new[..keep].contains(&h));
                        if host_left || m.running_tree(new_leaf).map(|x| x.1) != Some(t) {
                            runner.abort(
                                &asset.trees[usize::from(t)],
                                &mut runtime.trees[usize::from(t)],
                                &mut ctx,
                            );
                        }
                    }
                    for s in &new[keep..] {
                        runtime.state_status[usize::from(*s)] = None;
                        if let Some(t) = m.states[usize::from(*s)].tree {
                            runtime.trees[usize::from(t)] = asset.trees[usize::from(t)].new_state();
                        }
                    }
                    if runtime.transitions.len() >= MAX_KEPT_TRANSITIONS {
                        let over = runtime.transitions.len() + 1 - MAX_KEPT_TRANSITIONS;
                        runtime.transitions.drain(..over);
                    }
                    runtime.transitions.push((tick, leaf, new_leaf));
                    runtime.leaf = Some(new_leaf);
                    new_leaf
                }
                None => leaf,
            };
            m.running_tree(leaf).map(|(host, t)| (Some(host), t))
        }
    };
    let result = tree.map(|(host, t)| {
        let ti = usize::from(t);
        // A key change the transition check consumed still reaches the tree's observers.
        let s = runner.tick(&asset.trees[ti], &mut runtime.trees[ti], &mut ctx, &changed);
        if let (Some(h), true) = (host, s != BtStatus::Running) {
            runtime.state_status[usize::from(h)] = Some(s);
        }
        s
    });
    runtime.rng = scratch_rng;
    if tracing {
        runtime.trace.extend(trace.into_iter().map(|t| (tick, t)));
    }
    result
}

/// Every scheduled brain thinks, in the scheduler's order.
pub fn run_brains(world: &mut World) {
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
    let outcomes = world.read_events::<ActionOutcome>();
    for (entity, _reason) in chosen {
        let mine: Vec<ActionResult> = outcomes
            .iter()
            .filter(|o| o.entity == entity)
            .map(|o| o.result)
            .collect();
        think_entity(world, &library, &registry, entity, tick, clock.seed, &mine);
        crate::debug::record_trace(world, entity, tick);
    }
    clock.tick += 1;
    world.insert_resource(clock);
}

fn think_entity(
    world: &mut World,
    library: &BrainLibrary,
    registry: &BtTaskRegistry,
    entity: Entity,
    tick: u64,
    seed: u64,
    outcomes: &[ActionResult],
) {
    let Some(brain) = world.get::<Brain>(entity).copied() else {
        return;
    };
    let Some(asset) = library.get(brain.asset).cloned() else {
        return;
    };
    let mut bb = match world.get::<Blackboard>(entity) {
        Some(b) if b.layout() == &asset.layout => b.clone(),
        _ => Blackboard::new(asset.layout.clone()),
    };
    let mut actions = world
        .get::<BrainActions>(entity)
        .copied()
        .unwrap_or_default();
    let mut runtime = world
        .get::<BrainRuntime>(entity)
        .cloned()
        .unwrap_or_else(|| BrainRuntime::new(&asset, seed, entity));
    let squad_bb = brain
        .squad
        .and_then(|s| world.get::<Blackboard>(s).cloned());
    let perception = world.get::<PerceptionMemory>(entity).cloned();
    let pos = world.get::<WorldTransform>(entity).map(|t| {
        let eye = world
            .get::<Perception>(entity)
            .map_or(1.6, |p| p.eye_height_m);
        t.position.offset(Vec3::new(0.0, eye, 0.0))
    });
    let tuning = world
        .resource::<CombatTuning>()
        .copied()
        .unwrap_or_default();
    think(
        &asset,
        registry,
        ThinkParts {
            entity,
            tick,
            bb: &mut bb,
            squad_bb: squad_bb.as_ref(),
            actions: &mut actions,
            perception: perception.as_ref(),
            outcomes,
            runtime: &mut runtime,
            tracing: brain.flags.contains(crate::BrainFlags::DEBUG_TRACE),
            pos,
            tier: Some(tuning.tier()),
        },
    );
    let _ = world.insert(entity, bb);
    let _ = world.insert(entity, actions);
    let _ = world.insert(entity, runtime);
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
            run_brains,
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
