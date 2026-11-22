//! Networked animation (ANIM-08 part 2): the [`NetAnim`] mirror of an instance's
//! [`AnimNetState`], its graph's identity in [`NetAnimGraph`], and the systems that publish them
//! on the server, drive remote characters from them and correct the owner's prediction.
//!
//! Install [`NetAnimPlugin`] on a world after `AnimationPlugin` and gameplay, register its
//! components with [`NetAnimPlugin::register_replication`] and its tick probe with
//! [`NetAnimPlugin::register`]. It works on any networked entity with an `AnimGraphInstance`
//! whose graph was bound with `AnimGraph::bind_net`, NPCs as well as pawns.
//!
//! - **Server** ([`PUBLISH_ANIM`], after `anim.evaluate`): each such entity gets a
//!   [`NetAnimGraph`] (its graph's `net_hash` and a generation that moves when the graph does)
//!   and its [`NetAnim`] from `net_state()`.
//! - **Client, remote entities** ([`FOLLOW_ANIM`], before `anim.evaluate`): the state drawn
//!   for the entity (`Drawn<NetAnim>`, interpolated forward between snapshots) drives its
//!   instance through `follow`, so a state change crossfades locally. A state for another
//!   graph or generation is not applied, and is counted.
//! - **Client, the owner's pawn** (the same system): it keeps a ring of its own net state and
//!   parameters per tick. The [`NetAnim`] it holds is the server's at the entity's
//!   `ServerStateTick`: replication sends an entity whole, so its components share a state
//!   tick (R7; `tests/anim.rs` checks it under loss and a tight budget). When the server's state
//!   for that tick differs from what it predicted for it, it restores the server's and replays
//!   the ticks since with the parameters it used, firing no notifies, and the pose fades over
//!   `anim.net_restore_fade_s`. It is never driven from `Drawn<NetAnim>` and evaluates at Full.
//! - **Root motion** is off on networked pawns, whether or not they use this plugin:
//!   `GameplayNetPlugin` turns it off (R2, R8).

use std::collections::VecDeque;
use std::sync::Arc;

use euc_animation::{
    AnimConfig, AnimGraphInstance, AnimLod, AnimLodPin, AnimNetState, BoundGraph, NetMachine,
    NetMontage, ParamBlock, Pose, NET_MACHINES, NET_PARAMS,
};
use euc_ecs::{Component, Entity, Resource, SystemDesc, With, World};
use euc_gameplay::MovementParams;
use euc_netcode::{Drawn, Interpolated, Predicted, Prediction, PredictionContext, ServerStateTick};
use euc_physics::PhysicsWorld;
use euc_reflect::Reflect;
use euc_replication::{NetReplicate, RegistryError, Replicated, ReplicationRegistryBuilder};
use euc_transport::NetCodec;

use crate::mirror::{load_movement, NetPawn, NetPawnMotion};

/// Writes networked pawns' graph parameters from their mirrors, after gameplay's and before
/// `anim.evaluate`, on both sides.
pub const ANIM_FROM_MIRRORS: &str = "gameplay_net.anim_from_mirrors";
/// Drives remote instances and checks the owner's, before `anim.evaluate`.
pub const FOLLOW_ANIM: &str = "gameplay_net.follow_anim";
/// Records the owner's net state for each tick, after `anim.evaluate`.
pub const RECORD_ANIM: &str = "gameplay_net.record_anim";
/// Publishes [`NetAnim`] and [`NetAnimGraph`] on the server, after `anim.evaluate`.
pub const PUBLISH_ANIM: &str = "gameplay_net.publish_anim";
/// The prediction system that tells the world schedule which tick it is on.
pub const ANIM_TICK: &str = "gameplay_net.anim_tick";

/// Ticks of its own net state the owner keeps: past any rewind window.
pub const ANIM_RING_TICKS: usize = 64;
/// [`NetAnim`]'s priority, below `NetPawn`'s 1: a tight budget drops animation before poses.
pub const NET_ANIM_PRIORITY: f32 = 0.5;

/// The replicated mirror of an [`AnimNetState`], lossless both ways
/// ([`NetAnim::capture`], [`NetAnim::state`]). Its graph's identity is not here but in
/// [`NetAnimGraph`], sent once; `generation` says which graph it belongs to, so a state that
/// crosses a graph swap is not applied to the other graph. It carries no tick: it shares its
/// entity's state tick. Unchanged fields cost one bit each in a delta, so an absent machine,
/// parameter or montage costs one bit.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All, priority = 0.5)]
pub struct NetAnim {
    #[net(bits = 4)]
    pub generation: u8,
    /// Machines present (a prefix of the two).
    #[net(range = 0..=2)]
    pub machines: u8,
    pub state0: u16,
    pub phase0: u16,
    pub state1: u16,
    pub phase1: u16,
    /// Networked parameters present (a prefix of the four).
    #[net(range = 0..=4)]
    pub params: u8,
    #[net(range = -32768..=32767)]
    pub p0: i32,
    #[net(range = -32768..=32767)]
    pub p1: i32,
    #[net(range = -32768..=32767)]
    pub p2: i32,
    #[net(range = -32768..=32767)]
    pub p3: i32,
    pub montage: bool,
    pub montage_id: u16,
    #[net(bits = 4)]
    pub section: u16,
    pub time: u16,
}

impl Component for NetAnim {}

// R3 and R7: the encoded state is at most 23 bytes, checked when the crate builds.
const _: () = assert!(NetAnim::MAX_BITS <= 23 * 8);

impl NetAnim {
    /// `state` as sent: `None` when it does not fit the mirror (machines or parameters that
    /// are not a prefix, which no bound graph gives, or a section past 15).
    pub fn capture(state: &AnimNetState, generation: u8) -> Option<Self> {
        fn prefix(present: &[bool]) -> Option<u8> {
            let n = present.iter().take_while(|p| **p).count();
            present[n..].iter().all(|p| !*p).then_some(n as u8)
        }
        let machines = prefix(&state.machines.map(|m| m.is_some()))?;
        let params = prefix(&state.params.map(|p| p.is_some()))?;
        let m = |i: usize| state.machines[i].unwrap_or_default();
        let p = |i: usize| i32::from(state.params[i].unwrap_or(0));
        let montage = state.montage.unwrap_or_default();
        if montage.section > 15 {
            return None;
        }
        Some(Self {
            generation: generation & 15,
            machines,
            state0: m(0).state,
            phase0: m(0).phase,
            state1: m(1).state,
            phase1: m(1).phase,
            params,
            p0: p(0),
            p1: p(1),
            p2: p(2),
            p3: p(3),
            montage: state.montage.is_some(),
            montage_id: montage.montage,
            section: montage.section,
            time: montage.time,
        })
    }

    /// The net state it carries.
    pub fn state(&self) -> AnimNetState {
        let machines = [(self.state0, self.phase0), (self.state1, self.phase1)];
        let params = [self.p0, self.p1, self.p2, self.p3].map(|p| p.clamp(-32768, 32767) as i16);
        let mut out = AnimNetState::default();
        for (i, (state, phase)) in machines.into_iter().enumerate().take(NET_MACHINES) {
            if i < self.machines as usize {
                out.machines[i] = Some(NetMachine { state, phase });
            }
        }
        for (i, p) in params.into_iter().enumerate().take(NET_PARAMS) {
            if i < self.params as usize {
                out.params[i] = Some(p);
            }
        }
        out.montage = self.montage.then_some(NetMontage {
            montage: self.montage_id,
            section: self.section,
            time: self.time,
        });
        out
    }
}

/// Remote characters are drawn between snapshots with their phases moving forward, in play
/// direction, so a state seen late never runs its cycle backwards; parameters blend; the
/// rest is held at the earlier state until the later one's tick. Past the newest state it is
/// held.
impl Interpolated for NetAnim {
    fn interpolate(a: &Self, b: &Self, t: f32, _dt_s: f32) -> Self {
        if a.generation != b.generation {
            return *a;
        }
        let forward =
            |x: u16, y: u16| x.wrapping_add((y.wrapping_sub(x) as f32 * t).round() as u16);
        let mut out = *a;
        if a.machines >= 1 && b.machines >= 1 && a.state0 == b.state0 {
            out.phase0 = forward(a.phase0, b.phase0);
        }
        if a.machines >= 2 && b.machines >= 2 && a.state1 == b.state1 {
            out.phase1 = forward(a.phase1, b.phase1);
        }
        if a.params == b.params {
            let lerp = |x: i32, y: i32| (x as f32 + (y as f32 - x as f32) * t).round() as i32;
            out.p0 = lerp(a.p0, b.p0);
            out.p1 = lerp(a.p1, b.p1);
            out.p2 = lerp(a.p2, b.p2);
            out.p3 = lerp(a.p3, b.p3);
        }
        if a.montage
            && b.montage
            && a.montage_id == b.montage_id
            && a.section == b.section
            && b.time >= a.time
        {
            out.time = a.time + ((b.time - a.time) as f32 * t).round() as u16;
        }
        out
    }

    fn extrapolate(last: &Self, _dt_s: f32) -> Self {
        *last
    }
}

/// The graph an entity's [`NetAnim`] belongs to: its `BoundGraph::net_hash`, and a generation
/// that moves (mod 16) when the server swaps or reloads the graph. Reliable and ordered: sent
/// at spawn and on each swap.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = event, condition = All)]
pub struct NetAnimGraph {
    /// The graph's `net_hash`, its bits as an `i64` (reflection carries no `u64`).
    pub hash: i64,
    #[net(bits = 4)]
    pub generation: u8,
}

impl Component for NetAnimGraph {}

impl NetAnimGraph {
    /// The graph's `BoundGraph::net_hash`.
    pub fn net_hash(&self) -> u64 {
        self.hash as u64
    }
}

/// The client's net-bound graphs, found by `net_hash`: a networked entity whose
/// [`NetAnimGraph`] names one gets an instance of it.
#[derive(Clone, Default)]
pub struct NetAnimLibrary(pub Vec<Arc<BoundGraph>>);

impl Resource for NetAnimLibrary {}

impl NetAnimLibrary {
    pub fn find(&self, hash: u64) -> Option<&Arc<BoundGraph>> {
        self.0.iter().find(|g| g.net_hash() == Some(hash))
    }
}

/// What the networked animation systems did, counted since the world started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetAnimStats {
    /// `anim.net_graph_mismatch`: entities whose server graph this client does not have (a
    /// development build out of step with the server), once per entity and hash, each logged
    /// once. Their animation runs locally and nothing from the wire is applied to them.
    pub graph_mismatch: u64,
    /// States not applied because they belong to another generation of the graph.
    pub generation_skipped: u64,
    /// States `follow` or `restore` refused.
    pub refused: u64,
    /// Server states the owner compared with its own for the same tick.
    pub owner_checked: u64,
    /// Of those, the ones that differed, which it restored.
    pub owner_restores: u64,
}

impl Resource for NetAnimStats {}

/// The tick the world schedule is on, from the prediction step ([`ANIM_TICK`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetAnimTick(pub u64);

impl Resource for NetAnimTick {}

/// An entity whose graph mismatch was counted, by hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NetAnimMismatch(u64);

impl Component for NetAnimMismatch {}

/// The owner's record: per tick, the net state it predicted and the parameters it evaluated
/// that tick with.
#[derive(Clone, Debug, Default)]
pub struct NetAnimRing {
    entries: VecDeque<(u64, AnimNetState, ParamBlock)>,
    /// The pawn's mirrors per predicted tick, rewritten when netcode re-simulates one, so a
    /// replay after a movement rollback reads the corrected movement.
    mirrors: VecDeque<(u64, NetPawn, Option<NetPawnMotion>)>,
    /// The parameters gameplay wrote this tick, before evaluation.
    pending: ParamBlock,
    /// The server state tick already checked.
    seen: Option<u64>,
}

impl Component for NetAnimRing {}

impl NetAnimRing {
    /// The net state recorded for `tick`.
    pub fn at(&self, tick: u64) -> Option<&AnimNetState> {
        self.entries
            .iter()
            .find(|(t, _, _)| *t == tick)
            .map(|(_, s, _)| s)
    }
}

/// Which side a [`NetAnimPlugin`] runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetAnimSide {
    Server,
    Client,
}

/// Networked animation for a world. See the module docs.
#[derive(Clone, Copy, Debug)]
pub struct NetAnimPlugin {
    pub side: NetAnimSide,
}

impl NetAnimPlugin {
    /// Registers [`NetAnim`] and [`NetAnimGraph`] with replication.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        builder.register::<NetAnim>()?;
        builder.register::<NetAnimGraph>()?;
        Ok(())
    }

    /// Registers [`NetAnim`] as interpolated (remote entities get a `Drawn<NetAnim>`; nothing
    /// predicts it) and [`ANIM_TICK`], which tells the world schedule the tick.
    pub fn register(prediction: &mut Prediction) {
        prediction.interpolate_only::<NetAnim>();
        prediction.add_after_physics(ANIM_TICK, |world, cx: &PredictionContext<'_>| {
            if cx.first_time_predicted {
                world.insert_resource(NetAnimTick(cx.tick));
            }
            record_mirrors(world, cx.tick);
        });
    }

    /// Installs the systems around `anim.evaluate`. Install it after `AnimationPlugin` and
    /// `GameplayPlugin`.
    pub fn install(&self, world: &mut World) {
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: &[euc_animation::ANIM_ACCESS],
        };
        world.insert_resource(NetAnimStats::default());
        // On the server the graph evaluates after netcode's pawn step, so tick T's animation
        // reads tick T's movement, as the client's does (its prediction steps the pawn before
        // the world schedule runs). Nothing else orders `anim.evaluate` after the step.
        let after = match self.side {
            NetAnimSide::Server => euc_netcode::SERVER_AFTER,
            NetAnimSide::Client => euc_gameplay::anim::ANIM_PARAMS,
        };
        world.add_system_between(
            after,
            euc_animation::EVALUATE,
            desc(ANIM_FROM_MIRRORS),
            from_mirrors,
        );
        match self.side {
            NetAnimSide::Server => {
                world.add_system_after(euc_animation::EVALUATE, desc(PUBLISH_ANIM), publish);
            }
            NetAnimSide::Client => {
                world.add_system_between(
                    ANIM_FROM_MIRRORS,
                    euc_animation::EVALUATE,
                    desc(FOLLOW_ANIM),
                    follow,
                );
                world.add_system_after(euc_animation::EVALUATE, desc(RECORD_ANIM), record);
            }
        }
    }
}

fn sorted(mut ids: Vec<Entity>) -> Vec<Entity> {
    ids.sort_by_key(|e| e.to_bits());
    ids
}

fn tick_dt(world: &World) -> f32 {
    world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt())
}

/// Server: each networked entity's graph identity and net state, after evaluation.
fn publish(world: &mut World) {
    let entities = sorted(
        world
            .query_filtered::<Entity, (With<AnimGraphInstance>, With<NetReplicate>)>()
            .iter(world)
            .collect(),
    );
    for e in entities {
        let Some(instance) = world.get::<AnimGraphInstance>(e) else {
            continue;
        };
        let (Some(hash), Some(state)) = (instance.graph().net_hash(), instance.net_state()) else {
            continue;
        };
        let graph = match world.get::<NetAnimGraph>(e).copied() {
            Some(g) if g.net_hash() == hash => g,
            old => {
                let g = NetAnimGraph {
                    hash: hash as i64,
                    generation: old.map_or(0, |o| o.generation.wrapping_add(1) & 15),
                };
                let _ = world.insert(e, g);
                g
            }
        };
        if let Some(net) = NetAnim::capture(&state, graph.generation)
            && world.get::<NetAnim>(e) != Some(&net)
        {
            let _ = world.insert(e, net);
        }
    }
}

/// Both sides: a networked pawn's graph reads its movement as its mirrors hold it, on the
/// grid both sides share, not the world's movement state: the server's is the step's
/// unsnapped result, and a client's has moved on since the tick it predicted. So the owner
/// and the server evaluate a tick from the same inputs.
fn from_mirrors(world: &mut World) {
    let pawns = sorted(
        world
            .query_filtered::<Entity, (With<NetPawn>, With<AnimGraphInstance>)>()
            .iter(world)
            .collect(),
    );
    let fallback = world
        .resource::<crate::NetPawnParams>()
        .map(|p| p.0.clone());
    for e in pawns {
        let Some(pawn) = world.get::<NetPawn>(e).copied() else {
            continue;
        };
        let motion = world.get::<NetPawnMotion>(e).copied();
        let Some(params) = world
            .get::<MovementParams>(e)
            .cloned()
            .or_else(|| fallback.clone())
        else {
            continue;
        };
        let m = load_movement(&pawn, motion.as_ref(), &params);
        if let Some(instance) = world.get_mut::<AnimGraphInstance>(e) {
            euc_gameplay::anim::write_anim_params(&m, instance);
        }
    }
}

/// Client: gives each networked entity an instance of its server graph, drives the remote
/// ones from the state drawn for them, and checks the owner's prediction.
fn follow(world: &mut World) {
    let fade = world
        .resource::<AnimConfig>()
        .map_or(0.25, |c| c.net_restore_fade_s);
    let dt = tick_dt(world);
    let mut stats = world
        .resource::<NetAnimStats>()
        .copied()
        .unwrap_or_default();
    let entities = sorted(
        world
            .query_filtered::<Entity, With<NetAnimGraph>>()
            .iter(world)
            .collect(),
    );
    for e in entities {
        let Some(graph) = world.get::<NetAnimGraph>(e).copied() else {
            continue;
        };
        if !bind(world, e, graph.net_hash(), &mut stats) {
            continue;
        }
        if world.get::<Predicted>(e).is_some() {
            owner(world, e, graph, dt, fade, &mut stats);
            continue;
        }
        let drawn = world
            .get::<Drawn<NetAnim>>(e)
            .map(|d| d.0)
            .or_else(|| world.get::<NetAnim>(e).copied());
        let Some(drawn) = drawn else {
            continue;
        };
        if drawn.generation != graph.generation {
            stats.generation_skipped += 1;
            continue;
        }
        if let Some(instance) = world.get_mut::<AnimGraphInstance>(e)
            && instance.follow(&drawn.state(), graph.net_hash()).is_err()
        {
            stats.refused += 1;
        }
    }
    world.insert_resource(stats);
}

/// Makes sure `e` plays the graph `hash` names. False when this client does not have it: then
/// nothing from the wire is applied, and the mismatch is counted and logged once.
fn bind(world: &mut World, e: Entity, hash: u64, stats: &mut NetAnimStats) -> bool {
    let current = world
        .get::<AnimGraphInstance>(e)
        .and_then(|i| i.graph().net_hash());
    if current == Some(hash) {
        return true;
    }
    let found = world
        .resource::<NetAnimLibrary>()
        .and_then(|l| l.find(hash).cloned());
    let Some(graph) = found else {
        if world.get::<NetAnimMismatch>(e) != Some(&NetAnimMismatch(hash)) {
            stats.graph_mismatch += 1;
            tracing::warn!(
                entity = e.to_bits(),
                hash = format!("{hash:#018x}"),
                "anim.net_graph_mismatch: this client does not have the server's graph; \
                 animating locally"
            );
            let _ = world.insert(e, NetAnimMismatch(hash));
        }
        return false;
    };
    let _ = world.remove::<NetAnimMismatch>(e);
    match world.get_mut::<AnimGraphInstance>(e) {
        Some(instance) => {
            instance.hot_reload(graph);
        }
        None => {
            let _ = world.insert(e, AnimGraphInstance::new(graph));
        }
    }
    true
}

/// The owner: keeps its pawn at Full, and when the server's state for a tick differs from
/// the one it predicted for that tick, restores it and replays the ticks since.
fn owner(
    world: &mut World,
    e: Entity,
    graph: NetAnimGraph,
    dt: f32,
    fade: f32,
    stats: &mut NetAnimStats,
) {
    if world.get::<AnimLodPin>(e).map(|p| p.0) != Some(AnimLod::Full) {
        let _ = world.insert(e, AnimLodPin(AnimLod::Full));
    }
    // The server's state and the tick it is for: the entity's state tick (R7).
    let server = world
        .get::<NetAnim>(e)
        .copied()
        .zip(world.get::<ServerStateTick>(e).map(|s| s.tick));
    // The history is taken out of the entity and put back, never cloned (R11 S1).
    let mut ring = world
        .get_mut::<NetAnimRing>(e)
        .map(std::mem::take)
        .unwrap_or_default();
    let mut restore = None;
    if let Some((server, at)) = server.filter(|(_, at)| ring.seen != Some(*at)) {
        ring.seen = Some(at);
        let state = server.state();
        match ring.at(at) {
            Some(predicted) if server.generation == graph.generation => {
                stats.owner_checked += 1;
                if *predicted != state {
                    restore = Some((at, state));
                }
            }
            Some(_) => stats.generation_skipped += 1,
            None => {}
        }
    }
    let movement = restore.and_then(|_| {
        world.get::<MovementParams>(e).cloned().or_else(|| {
            world
                .resource::<crate::NetPawnParams>()
                .map(|p| p.0.clone())
        })
    });
    if let Some(instance) = world.get_mut::<AnimGraphInstance>(e) {
        ring.pending.values.clone_from(&instance.params.values);
        if let Some((at, state)) = restore {
            if instance.restore(&state, graph.net_hash(), fade).is_ok() {
                stats.owner_restores += 1;
                let mut pose = Pose::default();
                let mirrors = &ring.mirrors;
                for (t, s, params) in ring.entries.iter_mut().filter(|(t, ..)| *t > at) {
                    instance.params.values.clone_from(&params.values);
                    // The movement as netcode now has it for that tick, which a rollback may
                    // have corrected since it was first evaluated.
                    if let (Some((_, pawn, motion)), Some(mp)) =
                        (mirrors.iter().find(|m| m.0 == *t), movement.as_ref())
                    {
                        let m = load_movement(pawn, motion.as_ref(), mp);
                        euc_gameplay::anim::write_anim_params(&m, instance);
                    }
                    let _ = instance.evaluate_replay(dt, &mut pose);
                    if let Some(n) = instance.net_state() {
                        *s = n;
                    }
                }
                instance.params.values.clone_from(&ring.pending.values);
                if let Some(r) = ring.entries.iter_mut().find(|(t, ..)| *t == at) {
                    r.1 = state;
                }
            } else {
                stats.refused += 1;
            }
        }
    }
    match world.get_mut::<NetAnimRing>(e) {
        Some(slot) => *slot = ring,
        None => {
            let _ = world.insert(e, ring);
        }
    }
}

/// The owner's mirrors for `tick`, on each prediction of it, first or re-simulated.
fn record_mirrors(world: &mut World, tick: u64) {
    let owned = sorted(
        world
            .query_filtered::<Entity, (With<NetAnimRing>, With<Predicted>)>()
            .iter(world)
            .collect(),
    );
    for e in owned {
        let Some(pawn) = world.get::<NetPawn>(e).copied() else {
            continue;
        };
        let motion = world.get::<NetPawnMotion>(e).copied();
        if let Some(ring) = world.get_mut::<NetAnimRing>(e) {
            ring.mirrors.retain(|(t, ..)| *t != tick);
            ring.mirrors.push_back((tick, pawn, motion));
            while ring.mirrors.len() > ANIM_RING_TICKS {
                ring.mirrors.pop_front();
            }
        }
    }
}

/// Client: the owner's net state after this tick's evaluation, with the parameters it used.
fn record(world: &mut World) {
    let now = world.resource::<NetAnimTick>().map_or(0, |t| t.0);
    let entities = sorted(
        world
            .query_filtered::<Entity, (With<NetAnimRing>, With<Predicted>)>()
            .iter(world)
            .collect(),
    );
    for e in entities {
        let Some(state) = world
            .get::<AnimGraphInstance>(e)
            .and_then(AnimGraphInstance::net_state)
        else {
            continue;
        };
        if let Some(ring) = world.get_mut::<NetAnimRing>(e) {
            ring.entries.retain(|(t, ..)| *t != now);
            // A full ring reuses its oldest entry's parameter storage.
            let mut params = if ring.entries.len() >= ANIM_RING_TICKS {
                ring.entries
                    .pop_front()
                    .map(|(.., p)| p)
                    .unwrap_or_default()
            } else {
                ParamBlock::default()
            };
            params.values.clone_from(&ring.pending.values);
            ring.entries.push_back((now, state, params));
        }
    }
}

/// A pawn graph for networked animation's tests (ANIM-08) on the fixture biped: a `main`
/// machine of locomotion (an eased, networked `speed` blend space), crouch and air, under a
/// `body` slot with a `wave` montage and a root-motion `lunge`. Gameplay writes its
/// parameters from movement.
#[cfg(any(test, feature = "tools"))]
pub const NET_PAWN_GRAPH: &str = r#"(
    version: 1,
    name: "net_pawn",
    parameters: [
        (name: "speed", kind: Float(0.0), ease_s: 0.1, net: Some((0.0, 12.0))),
        (name: "crouched", kind: Bool(false)),
        (name: "grounded", kind: Bool(true)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [(time: 0.1, kind: Footstep("foot_l"))]))),
        (name: "run", node: Clip((clip: "run"))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk"), (5.0, "run")], speed_sync: true)),
        (name: "crouch", node: Clip((clip: "crouch"))),
        (name: "air", node: Clip((clip: "air"))),
        (name: "main", node: Machine("main")),
        (name: "body", node: Slot(name: "body", input: "main")),
    ],
    machines: [(
        name: "main",
        default: "moves",
        states: [(name: "moves", node: "moves"), (name: "crouch", node: "crouch"), (name: "air", node: "air")],
        transitions: [
            (from: "*", to: "air", duration: 0.15, when: [IsFalse("grounded")]),
            (from: "air", to: "moves", duration: 0.15, when: [IsTrue("grounded")]),
            (from: "moves", to: "crouch", duration: 0.2, when: [IsTrue("crouched")]),
            (from: "crouch", to: "moves", duration: 0.2, when: [IsFalse("crouched")]),
        ],
    )],
    root: "body",
    montages: [
        (name: "wave", clip: "wave", slot: "body", blend_in: 0.1, blend_out: 0.2),
        (name: "lunge", clip: "lunge", slot: "body", blend_in: 0.0, blend_out: 0.1, root_motion: true),
    ],
)"#;

/// [`NET_PAWN_GRAPH`] bound for the network to the fixture biped and its clips.
#[cfg(any(test, feature = "tools"))]
pub fn net_pawn_graph() -> Arc<euc_animation::BoundGraph> {
    use euc_animation::fixture::{biped, biped_cycle, biped_pose};
    use euc_animation::{AnimClip, AnimGraph, Skeleton};
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).expect("the biped is valid"));
    let clips: Vec<Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
        biped_cycle("run", 0.7, 0.8, 0.0),
        biped_pose("crouch", 1.0, 0.7, 1.2),
        biped_pose("air", 0.5, 0.3, 0.5),
        biped_pose("wave", 1.0, -0.5, 0.3),
        biped_cycle("lunge", 1.0, 0.3, 2.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skeleton).expect("the clips fit the biped")))
    .collect();
    AnimGraph::from_ron(NET_PAWN_GRAPH)
        .and_then(|g| g.bind_net(skeleton, |n| clips.iter().find(|c| c.name == n).cloned()))
        .expect("the net pawn graph binds for the network")
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_transport::{BitReader, BitWriter};

    fn graph() -> Arc<BoundGraph> {
        net_pawn_graph()
    }

    fn sample_states() -> Vec<AnimNetState> {
        let mut out = vec![AnimNetState::default()];
        for i in 0..200u32 {
            let mut s = AnimNetState::default();
            let m = (i % 3) as usize;
            for k in 0..m {
                s.machines[k] = Some(NetMachine {
                    state: (i * 7 + k as u32) as u16,
                    phase: (i * 331 + 17) as u16,
                });
            }
            for k in 0..(i % 5) as usize {
                s.params[k] = Some((i as i32 * 977 - 32768 + k as i32) as i16);
            }
            if i % 2 == 0 {
                s.montage = Some(NetMontage {
                    montage: (i / 2) as u16,
                    section: (i % 16) as u16,
                    time: (i * 4099) as u16,
                });
            }
            out.push(s);
        }
        out
    }

    #[test]
    fn the_mirror_is_lossless_and_fits_the_budget() {
        for s in sample_states() {
            let net = NetAnim::capture(&s, 21).unwrap();
            assert_eq!(net.state(), s);
            assert_eq!(net.generation, 5);
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            net.encode(&mut w).unwrap();
            let bits = w.bits_written();
            assert!(bits <= u64::from(NetAnim::MAX_BITS), "{bits} bits");
            let used = w.finish();
            let mut r = BitReader::new(&buf[..used]);
            assert_eq!(NetAnim::decode(&mut r).unwrap(), net);
        }
        // Not a prefix, or a section past the field: refused rather than sent wrong.
        let mut s = AnimNetState::default();
        s.machines[1] = Some(NetMachine::default());
        assert!(NetAnim::capture(&s, 0).is_none());
    }

    #[test]
    fn remote_phases_interpolate_forward() {
        let a = NetAnim {
            machines: 1,
            phase0: 60_000,
            ..NetAnim::default()
        };
        // The cycle wrapped between the two states: forward through 65535, never back.
        let b = NetAnim { phase0: 1_000, ..a };
        let mid = NetAnim::interpolate(&a, &b, 0.5, 0.05);
        assert_eq!(mid.phase0, 60_000u16.wrapping_add(3_268));
        // A state change holds the earlier state's phase until the later tick.
        let c = NetAnim { state0: 1, ..b };
        assert_eq!(NetAnim::interpolate(&a, &c, 0.9, 0.05).phase0, 60_000);
        // So does another generation of the graph.
        let d = NetAnim { generation: 1, ..b };
        assert_eq!(NetAnim::interpolate(&a, &d, 0.9, 0.05), a);
    }

    fn client_world(library: Vec<Arc<BoundGraph>>) -> World {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        world.insert_resource(NetAnimLibrary(library));
        world.insert_resource(NetAnimStats::default());
        world.insert_resource(AnimConfig::default());
        world
    }

    fn state_of(world: &World, e: Entity) -> AnimNetState {
        world
            .get::<AnimGraphInstance>(e)
            .and_then(AnimGraphInstance::net_state)
            .unwrap()
    }

    #[test]
    fn a_graph_mismatch_or_a_generation_race_is_counted_never_applied() {
        let g = graph();
        let hash = g.net_hash().unwrap();
        // A client without the server's graph: no instance, counted once, no panic.
        let mut world = client_world(Vec::new());
        let e = world.spawn();
        let _ = world.insert(
            e,
            NetAnimGraph {
                hash: hash as i64,
                generation: 0,
            },
        );
        let _ = world.insert(e, NetAnim::default());
        for _ in 0..3 {
            follow(&mut world);
        }
        assert!(world.get::<AnimGraphInstance>(e).is_none());
        assert_eq!(world.resource::<NetAnimStats>().unwrap().graph_mismatch, 1);

        // The graph's generation moved (a swap) but this state is from the old one.
        let mut world = client_world(vec![Arc::clone(&g)]);
        let e = world.spawn();
        let _ = world.insert(
            e,
            NetAnimGraph {
                hash: hash as i64,
                generation: 3,
            },
        );
        let mut far = AnimNetState::default();
        far.machines[0] = Some(NetMachine {
            state: 2,
            phase: 40_000,
        });
        far.params[0] = Some(1000);
        let _ = world.insert(e, NetAnim::capture(&far, 2).unwrap());
        follow(&mut world);
        let before = state_of(&world, e);
        let _ = world.get_mut::<AnimGraphInstance>(e).unwrap().evaluate(
            1.0 / 60.0,
            &mut Pose::default(),
            &mut Vec::new(),
        );
        assert_ne!(before, far);
        let stats = *world.resource::<NetAnimStats>().unwrap();
        assert_eq!((stats.generation_skipped, stats.graph_mismatch), (1, 0));
        // The same state on the right generation is followed.
        let _ = world.insert(e, NetAnim::capture(&far, 3).unwrap());
        follow(&mut world);
        let _ = world.get_mut::<AnimGraphInstance>(e).unwrap().evaluate(
            1.0 / 60.0,
            &mut Pose::default(),
            &mut Vec::new(),
        );
        assert_eq!(state_of(&world, e).machines, far.machines);
    }

    #[test]
    fn the_owner_is_never_driven_from_its_drawn_state() {
        let g = graph();
        let hash = g.net_hash().unwrap();
        let mut world = client_world(vec![Arc::clone(&g)]);
        world.insert_resource(NetAnimTick(10));
        let e = world.spawn();
        let _ = world.insert(e, Predicted);
        let _ = world.insert(
            e,
            NetAnimGraph {
                hash: hash as i64,
                generation: 0,
            },
        );
        let mut far = AnimNetState::default();
        far.machines[0] = Some(NetMachine {
            state: 2,
            phase: 40_000,
        });
        far.params[0] = Some(1000);
        let _ = world.insert(e, Drawn(NetAnim::capture(&far, 0).unwrap()));
        follow(&mut world);
        let before = state_of(&world, e);
        assert_ne!(before, far, "a drawn state moved the owner");
        assert_eq!(
            world.get::<AnimLodPin>(e).map(|p| p.0),
            Some(AnimLod::Full),
            "the owner evaluates at Full"
        );
    }
}
