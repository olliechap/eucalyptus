//! Brain traces, inspection and debug draw (BEH-09).
//!
//! A brain with [`BrainFlags::DEBUG_TRACE`] gets a [`BrainTrace`]: one record per think with the
//! state it is in, the transitions it took, the tree nodes that ran and how they ended, the
//! actions it asked for, what it perceives and its squad token. Brains without the flag record
//! nothing and pay nothing. [`inspect_brain`] reads one brain's whole state, and [`debug_draw`]
//! draws traced brains as lines.

use serde::Serialize;

use euc_diagnostics::DebugDraw;
use euc_ecs::{Component, Entity, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::WorldTransform;

use crate::{
    Awareness, BbDyn, BbType, Blackboard, Brain, BrainActions, BrainAsset, BrainFlags,
    BrainLibrary, BrainRuntime, BtStatus, BtTrace, Perception, PerceptionMemory, SquadMember,
};

/// The most records a [`BrainTrace`] keeps; older ones are dropped first.
pub const TRACE_RECORDS: usize = 3600;

/// What one brain perceives about one target.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TracedTarget {
    pub target: u64,
    pub awareness: String,
    pub visible: bool,
    pub meter: f32,
    pub last_pos: [f64; 3],
}

/// What a brain asked its pawn to do.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TracedActions {
    pub move_to: Option<[f64; 3]>,
    pub look_at: Option<[f64; 3]>,
    pub fire: bool,
    pub aim: bool,
    pub reload: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub jump: bool,
}

/// One think of a traced brain.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BrainTraceRecord {
    pub tick: u64,
    /// The active state's path from the root, joined with `/`.
    pub state: Option<String>,
    /// State changes this think, as (from, to) paths.
    pub transitions: Vec<(String, String)>,
    /// Tree events in order: `start`, `tick`, `abort` or a result, with the node and its label.
    pub nodes: Vec<String>,
    pub actions: TracedActions,
    pub perception: Vec<TracedTarget>,
    pub role: Option<String>,
    pub token: Option<bool>,
}

/// A traced brain's records, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BrainTrace {
    pub records: Vec<BrainTraceRecord>,
}

impl Component for BrainTrace {}

fn p3(p: WorldPos) -> [f64; 3] {
    [p.0.x, p.0.y, p.0.z]
}

fn state_path(asset: &BrainAsset, leaf: u16) -> String {
    asset.machine.as_ref().map_or_else(String::new, |m| {
        m.path(leaf)
            .iter()
            .map(|s| m.states[usize::from(*s)].name.as_str())
            .collect::<Vec<_>>()
            .join("/")
    })
}

/// The tree the brain's state runs (a utility state's current option's tree), or its only tree.
fn running_tree(asset: &BrainAsset, runtime: &BrainRuntime) -> Option<u16> {
    match (&asset.machine, runtime.leaf) {
        (None, _) => (!asset.trees.is_empty()).then_some(0),
        (Some(m), Some(leaf)) => match m.running_host(leaf)? {
            (_, crate::StateHost::Tree(t)) => Some(t),
            (_, crate::StateHost::Utility(u)) => {
                let set = asset.utility.get(usize::from(u))?;
                let c = usize::from(runtime.utility.get(usize::from(u))?.current?);
                (c < set.len()).then(|| set.option_tree(c))
            }
        },
        (Some(_), None) => None,
    }
}

fn perception_of(world: &World, entity: Entity) -> Vec<TracedTarget> {
    world
        .get::<PerceptionMemory>(entity)
        .map(|m| {
            m.known_targets()
                .map(|r| TracedTarget {
                    target: r.target.to_bits(),
                    awareness: format!("{:?}", r.awareness),
                    visible: r.visible,
                    meter: r.meter,
                    last_pos: p3(r.last_pos),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Moves this tick's tree events and transitions out of a traced brain's runtime into its
/// [`BrainTrace`]. Called by `ai.decide` after the brain thinks; it does nothing without the
/// trace flag.
pub(crate) fn record_trace(world: &mut World, entity: Entity, tick: u64) {
    let Some(brain) = world.get::<Brain>(entity).copied() else {
        return;
    };
    if !brain.flags.contains(BrainFlags::DEBUG_TRACE) {
        return;
    }
    let Some(asset) = world
        .resource::<BrainLibrary>()
        .and_then(|l| l.get(brain.asset).cloned())
    else {
        return;
    };
    let Some(mut runtime) = world.get::<BrainRuntime>(entity).cloned() else {
        return;
    };
    let tree = running_tree(&asset, &runtime).map(|t| &asset.trees[usize::from(t)]);
    let label = |i: u16| tree.map_or_else(|| format!("#{i}"), |t| t.node_label(i));
    let nodes = runtime
        .trace
        .drain(..)
        .filter(|(t, _)| *t == tick)
        .map(|(_, e)| match e {
            BtTrace::Start(i) => format!("start {i} {}", label(i)),
            BtTrace::Tick(i) => format!("tick {i} {}", label(i)),
            BtTrace::Abort(i) => format!("abort {i} {}", label(i)),
            BtTrace::Result(i, s) => format!("{} {i} {}", status_name(s), label(i)),
        })
        .collect();
    let transitions = runtime
        .transitions
        .iter()
        .filter(|(t, ..)| *t == tick)
        .map(|(_, from, to)| (state_path(&asset, *from), state_path(&asset, *to)))
        .collect();
    let a = world
        .get::<BrainActions>(entity)
        .copied()
        .unwrap_or_default();
    let member = world.get::<SquadMember>(entity).copied();
    let record = BrainTraceRecord {
        tick,
        state: runtime.leaf.map(|l| state_path(&asset, l)),
        transitions,
        nodes,
        actions: TracedActions {
            move_to: a.move_to.map(p3),
            look_at: a.look_at.map(p3),
            fire: a.fire,
            aim: a.aim,
            reload: a.reload,
            crouch: a.crouch,
            sprint: a.sprint,
            jump: a.jump,
        },
        perception: perception_of(world, entity),
        role: member.map(|m| format!("{:?}", m.role)),
        token: member.map(|m| m.token),
    };
    let mut trace = world.get::<BrainTrace>(entity).cloned().unwrap_or_default();
    if trace.records.len() >= TRACE_RECORDS {
        trace.records.remove(0);
    }
    trace.records.push(record);
    let _ = world.insert(entity, trace);
    let _ = world.insert(entity, runtime);
}

fn status_name(s: BtStatus) -> &'static str {
    match s {
        BtStatus::Success => "success",
        BtStatus::Failure => "failure",
        BtStatus::Running => "running",
    }
}

/// One blackboard key and its value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InspectedKey {
    pub key: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub value: KeyValue,
}

/// A blackboard value as it serialises: a bool, a number, three numbers, or an entity id.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum KeyValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Vec([f64; 3]),
    Entity(Option<u64>),
}

/// One brain's whole state, as `ai_inspect` returns it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BrainInspection {
    pub entity: u64,
    pub asset: String,
    pub lod: String,
    pub faction: u16,
    pub squad: Option<u64>,
    pub traced: bool,
    pub state: Option<String>,
    /// The running tree's name and the nodes running in it, with their labels.
    pub tree: Option<String>,
    pub running: Vec<String>,
    pub blackboard: Vec<InspectedKey>,
    pub perception: Vec<TracedTarget>,
    pub actions: TracedActions,
    pub role: Option<String>,
    pub token: Option<bool>,
}

/// A brain's state, or `None` when `entity` has no brain or its asset is unknown.
pub fn inspect_brain(world: &World, entity: Entity) -> Option<BrainInspection> {
    let brain = world.get::<Brain>(entity)?;
    let asset = world.resource::<BrainLibrary>()?.get(brain.asset)?.clone();
    let runtime = world.get::<BrainRuntime>(entity);
    let tree = runtime.and_then(|r| running_tree(&asset, r));
    let running = match (tree, runtime) {
        (Some(t), Some(r)) => r.trees[usize::from(t)]
            .running_nodes()
            .map(|i| format!("{i} {}", asset.trees[usize::from(t)].node_label(i)))
            .collect(),
        _ => Vec::new(),
    };
    let bb = world.get::<Blackboard>(entity);
    let blackboard = (0..asset.layout.len() as u16)
        .filter_map(|i| {
            let name = asset.layout.name(i)?.to_string();
            let ty = asset.layout.ty(i)?;
            let v = bb
                .filter(|b| b.layout() == &asset.layout)
                .and_then(|b| b.get_dyn(i));
            use KeyValue as Value;
            let value = match v {
                Some(BbDyn::Bool(b)) => Value::Bool(b),
                Some(BbDyn::I32(n)) => Value::Int(i64::from(n)),
                Some(BbDyn::U32(n)) => Value::Int(i64::from(n)),
                Some(BbDyn::F32(f)) => Value::Float(f64::from(f)),
                Some(BbDyn::Vec3(v)) => {
                    Value::Vec([f64::from(v.x), f64::from(v.y), f64::from(v.z)])
                }
                Some(BbDyn::Pos(p)) => Value::Vec(p3(p)),
                Some(BbDyn::Entity(e)) => Value::Entity(e.map(|e| e.to_bits())),
                None => match ty {
                    BbType::Bool => Value::Bool(false),
                    BbType::Entity => Value::Entity(None),
                    BbType::Vec3 | BbType::Pos => Value::Vec([0.0; 3]),
                    BbType::F32 => Value::Float(0.0),
                    _ => Value::Int(0),
                },
            };
            Some(InspectedKey {
                key: name,
                ty: format!("{ty:?}"),
                value,
            })
        })
        .collect();
    let a = world
        .get::<BrainActions>(entity)
        .copied()
        .unwrap_or_default();
    let member = world.get::<SquadMember>(entity).copied();
    Some(BrainInspection {
        entity: entity.to_bits(),
        asset: asset.name.clone(),
        lod: format!("{:?}", brain.lod),
        faction: brain.faction.0,
        squad: brain.squad.map(|s| s.to_bits()),
        traced: brain.flags.contains(BrainFlags::DEBUG_TRACE),
        state: runtime.and_then(|r| r.leaf).map(|l| state_path(&asset, l)),
        tree: tree.map(|t| asset.trees[usize::from(t)].name.clone()),
        running,
        blackboard,
        perception: perception_of(world, entity),
        actions: TracedActions {
            move_to: a.move_to.map(p3),
            look_at: a.look_at.map(p3),
            fire: a.fire,
            aim: a.aim,
            reload: a.reload,
            crouch: a.crouch,
            sprint: a.sprint,
            jump: a.jump,
        },
        role: member.map(|m| format!("{:?}", m.role)),
        token: member.map(|m| m.token),
    })
}

/// Draws every traced brain into `draw`, relative to `origin`: its view direction, a line to each
/// target it is aware of (to the last known point), its move goal, and an aim line when it fires.
pub fn debug_draw(world: &mut World, origin: WorldPos, draw: &mut DebugDraw) {
    let mut brains: Vec<Entity> = world
        .query::<Entity>()
        .iter(world)
        .filter(|e| {
            world
                .get::<Brain>(*e)
                .is_some_and(|b| b.flags.contains(BrainFlags::DEBUG_TRACE))
        })
        .collect();
    brains.sort_by_key(|e| e.to_bits());
    let world: &World = world;
    for e in brains {
        let Some(pos) = world.get::<WorldTransform>(e).map(|t| t.position) else {
            continue;
        };
        let p = world.get::<Perception>(e).copied().unwrap_or_default();
        let eye = pos.offset(Vec3::new(0.0, p.eye_height_m, 0.0));
        let at = |w: WorldPos| w.relative_to(origin);
        draw.line(
            at(eye),
            at(eye.offset(p.look_dir.normalize_or_zero() * 2.0)),
        );
        if let Some(m) = world.get::<PerceptionMemory>(e) {
            for r in m
                .known_targets()
                .filter(|r| r.awareness > Awareness::Unaware)
            {
                draw.line(at(eye), at(r.last_pos));
            }
        }
        let a = world.get::<BrainActions>(e).copied().unwrap_or_default();
        if let Some(goal) = a.move_to {
            draw.line(at(pos), at(goal));
        }
        if let (true, Some(look)) = (a.fire, a.look_at) {
            draw.line(at(eye), at(look));
        }
    }
}
