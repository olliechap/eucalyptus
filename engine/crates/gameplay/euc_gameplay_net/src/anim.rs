//! Networked animation (ANIM-08 part 2, ANIM-20b): the [`NetAnim`] mirror of an instance's
//! [`AnimNetState`], its graph's identity in [`NetAnimGraph`], the owner-only
//! [`NetAnimMotion`] that completes a predicted pawn's animation state, and the systems that
//! publish them on the server, drive remote characters from them and predict the owner's.
//!
//! Install [`NetAnimPlugin`] on a world after `AnimationPlugin` and gameplay, register its
//! components with [`NetAnimPlugin::register_replication`] and its prediction system with
//! [`NetAnimPlugin::register`]. It works on any networked entity with an `AnimGraphInstance`
//! whose graph was bound with `AnimGraph::bind_net`, NPCs as well as pawns.
//!
//! - **Server** ([`PUBLISH_ANIM`], after `anim.evaluate`): each such entity gets a
//!   [`NetAnimGraph`] (its graph's `net_hash` and a generation that moves when the graph does)
//!   and, unless prediction steps it, its [`NetAnim`] from `net_state()`.
//! - **Predicted pawns, both sides** ([`ANIM_PREDICT`], in the prediction list after the
//!   physics step; `reviews/p4m-b5-pr695-review-b.md` R12 to R14): a pawn prediction steps (an
//!   owned pawn on the server, the client's own pawn) has its graph's logic stepped there, on
//!   first-time and re-simulated ticks alike. Each tick loads [`NetAnim`] and [`NetAnimMotion`]
//!   into the instance (`load_predicted`), writes its parameters from the pawn's mirrors of
//!   that tick, advances the logic and stores the two mirrors back, with the root delta the
//!   tick made. Netcode's history rolls the mirrors back; the instance is never snapshotted.
//!   The pawn carries `AnimExternalStep` while it is predicted, so `anim.evaluate` only poses
//!   it. Notifies go out on first-time ticks only. The pawn step of the next tick applies the
//!   stored root delta ([`root_motion_of`]). A correction fades the drawn pose only when the
//!   animation at the present differs after re-simulation.
//! - **Client, remote entities** ([`FOLLOW_ANIM`], before `anim.evaluate`): the state drawn
//!   for the entity (`Drawn<NetAnim>`, interpolated forward between snapshots) drives its
//!   instance through `follow`, so a state change crossfades locally. A state for another
//!   graph or generation is not applied, and is counted.
//! - **Root motion** is off on every other networked pawn: `GameplayNetPlugin` drops it
//!   (R2, R8).
//! - **Warps on predicted pawns** (ANIM-26): a predicted pawn's warp is its [`NetMotionWarp`],
//!   a predicted mirror (owner only), not the local `MotionWarp` that `anim.evaluate` reads.
//!   [`ANIM_PREDICT`] puts its target in the frame of the pawn's `NetPawn` at the tick and bends
//!   the tick's root motion after `advance_logic` and before it goes on the root delta's grid
//!   (`AnimGraphInstance::advance_logic_warped`), and makes the mirror inactive once the
//!   window is over. Netcode's history rolls it back with the pawn, so a correction re-simulates the same
//!   warp. Insert it in the prediction list with its montage, from the tick's input and
//!   predicted state, as the montage itself is started.
//! - **Seats** (ANIM-26): a rider's `RiderSeat` travels as `NetRiderSeat` (`riders.rs`).

use std::sync::Arc;

use euc_animation::{
    AnimConfig, AnimExternalStep, AnimGraphInstance, AnimNetMotion, AnimNetState, AnimNotifies,
    AnimNotify, AnimNotifyEvent, BoundGraph, MotionWarp, NetMachine, NetMachineMotion, NetMontage,
    NetMontageMotion, NetRootDelta, Placement, RootMotionDelta, WarpStep, WarpTarget, NET_MACHINES,
    NET_PARAMS,
};
use euc_ecs::{Component, Entity, QueryState, Resource, SystemDesc, With, World};
use euc_gameplay::MovementParams;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    Drawn, Interpolated, Predicted, PredictedComponent, Prediction, PredictionContext,
};
use euc_physics::PhysicsWorld;
use euc_reflect::Reflect;
use euc_replication::{NetReplicate, RegistryError, Replicated, ReplicationRegistryBuilder};
use euc_transport::NetCodec;

use crate::mirror::{load_movement, NetPawn, NetPawnMotion};

/// Writes networked pawns' graph parameters from their mirrors, after gameplay's and before
/// `anim.evaluate`, on both sides.
pub const ANIM_FROM_MIRRORS: &str = "gameplay_net.anim_from_mirrors";
/// Drives remote instances and binds every networked one to its graph, before
/// `anim.evaluate`.
pub const FOLLOW_ANIM: &str = "gameplay_net.follow_anim";
/// Publishes [`NetAnim`] and [`NetAnimGraph`] on the server, after `anim.evaluate`.
pub const PUBLISH_ANIM: &str = "gameplay_net.publish_anim";
/// The prediction system that steps predicted pawns' graph logic (ANIM-20b).
pub const ANIM_PREDICT: &str = "gameplay_net.anim_predict";
/// Both sides, before `anim.evaluate`: a pawn no longer predicted loses `AnimExternalStep`, so
/// `anim.evaluate` steps its graph again from where prediction left it.
pub const ANIM_RELEASE: &str = "gameplay_net.anim_release";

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

/// Both sides hold a predicted pawn's `NetAnim` on the same grid (R13, R14), so a prediction
/// matches the server's only when it is the same state.
impl PredictedComponent for NetAnim {
    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted == server
    }
}

/// The rest of a predicted pawn's animation state (ANIM-20b, R13): [`AnimNetMotion`] as sent,
/// lossless both ways ([`NetAnimMotion::capture`], [`NetAnimMotion::motion`]). Only the owner
/// gets it. Netcode predicts it with the pawn and rolls it back; it matches only when equal.
/// A machine's fade is `fade` 0 (none), 1 (out of the previous state) or 2 (out of a frozen
/// pose); state and transition indices take 8 bits, which `bind_net` guarantees.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = OwnerOnly, priority = 0.5)]
pub struct NetAnimMotion {
    #[net(bits = 2)]
    pub fade0: u8,
    #[net(bits = 8)]
    pub previous0: u16,
    pub previous_phase0: u16,
    #[net(bits = 8)]
    pub transition0: u16,
    pub fade_ticks0: u16,
    pub state_ticks0: u16,
    #[net(bits = 2)]
    pub fade1: u8,
    #[net(bits = 8)]
    pub previous1: u16,
    pub previous_phase1: u16,
    #[net(bits = 8)]
    pub transition1: u16,
    pub fade_ticks1: u16,
    pub state_ticks1: u16,
    pub blend_in_ticks: u16,
    pub out_len_ticks: u16,
    pub out_ticks: u16,
    pub stopped: bool,
    pub montage_frozen: bool,
    /// The root delta the tick made, on its grid (`NetRootDelta`).
    #[net(range = -32768..=32767)]
    pub root_x: i32,
    #[net(range = -32768..=32767)]
    pub root_y: i32,
    #[net(range = -32768..=32767)]
    pub root_z: i32,
    #[net(range = -32768..=32767)]
    pub root_yaw: i32,
}

impl Component for NetAnimMotion {}

impl PredictedComponent for NetAnimMotion {
    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted == server
    }
}

// R13: the encoded owner-only state is at most 32 bytes, checked when the crate builds.
const _: () = assert!(NetAnimMotion::MAX_BITS <= 32 * 8);

type MachineWire = (u8, u16, u16, u16, u16, u16);

impl NetAnimMotion {
    /// `motion` as sent: `None` when it does not fit (an index past 255, which `bind_net`
    /// refuses, or a fade from both a state and a frozen pose, which no instance stores).
    pub fn capture(motion: &AnimNetMotion) -> Option<Self> {
        fn machine(m: &NetMachineMotion) -> Option<MachineWire> {
            let fade = match (m.transition, m.previous, m.from_frozen) {
                (None, None, false) => 0,
                (Some(_), Some(_), false) => 1,
                (Some(_), None, true) => 2,
                _ => return None,
            };
            let previous = m.previous.unwrap_or(0);
            let transition = m.transition.unwrap_or(0);
            if previous > 255 || transition > 255 {
                return None;
            }
            Some((
                fade,
                previous,
                m.previous_phase,
                transition,
                m.fade_ticks,
                m.state_ticks,
            ))
        }
        let a = machine(&motion.machines[0])?;
        let b = machine(&motion.machines[1])?;
        let mt = motion.montage;
        let r = motion.root;
        Some(Self {
            fade0: a.0,
            previous0: a.1,
            previous_phase0: a.2,
            transition0: a.3,
            fade_ticks0: a.4,
            state_ticks0: a.5,
            fade1: b.0,
            previous1: b.1,
            previous_phase1: b.2,
            transition1: b.3,
            fade_ticks1: b.4,
            state_ticks1: b.5,
            blend_in_ticks: mt.blend_in_ticks,
            out_len_ticks: mt.out_len_ticks,
            out_ticks: mt.out_ticks,
            stopped: mt.stopped,
            montage_frozen: mt.from_frozen,
            root_x: i32::from(r.translation[0]),
            root_y: i32::from(r.translation[1]),
            root_z: i32::from(r.translation[2]),
            root_yaw: i32::from(r.yaw),
        })
    }

    /// The motion it carries.
    pub fn motion(&self) -> AnimNetMotion {
        fn machine(w: MachineWire) -> NetMachineMotion {
            let (fade, previous, previous_phase, transition, fade_ticks, state_ticks) = w;
            NetMachineMotion {
                previous: (fade == 1).then_some(previous),
                previous_phase,
                transition: (fade != 0).then_some(transition),
                from_frozen: fade == 2,
                fade_ticks,
                state_ticks,
            }
        }
        let q = |v: i32| v.clamp(-32768, 32767) as i16;
        AnimNetMotion {
            machines: [
                machine((
                    self.fade0,
                    self.previous0,
                    self.previous_phase0,
                    self.transition0,
                    self.fade_ticks0,
                    self.state_ticks0,
                )),
                machine((
                    self.fade1,
                    self.previous1,
                    self.previous_phase1,
                    self.transition1,
                    self.fade_ticks1,
                    self.state_ticks1,
                )),
            ],
            montage: NetMontageMotion {
                blend_in_ticks: self.blend_in_ticks,
                out_len_ticks: self.out_len_ticks,
                out_ticks: self.out_ticks,
                stopped: self.stopped,
                from_frozen: self.montage_frozen,
            },
            root: NetRootDelta {
                translation: [q(self.root_x), q(self.root_y), q(self.root_z)],
                yaw: q(self.root_yaw),
            },
        }
    }

    /// The root delta the tick made.
    pub fn root(&self) -> RootMotionDelta {
        self.motion().root.delta()
    }
}

/// A predicted pawn's warp target on the wire (ANIM-26): the `MotionWarp` of the montage it is
/// playing, with the montage by its index in the graph and every number exact (raw `f32` bits),
/// so both sides bend the root motion by the same bits. Owner only, as [`NetAnimMotion`]: only
/// the owner predicts the pawn's graph, and every other client follows its `NetAnim`.
///
/// Predicted: netcode's history rolls it back with the pawn's other mirrors, so a re-simulated
/// tick warps toward the target that tick had, and a correction restores the server's.
/// [`ANIM_PREDICT`] gives every pawn it steps an inactive one, so both sides always hold it, and
/// makes it inactive once its window is over (or its montage stopped). A game replaces it in the
/// prediction list on the tick it starts the montage ([`Self::capture`]).
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly, priority = 0.5)]
pub struct NetMotionWarp {
    /// Whether the warp applies: a finished one is kept inactive rather than removed, since a
    /// snapshot without the component would remove the owner's newer, predicted one.
    pub active: bool,
    /// The montage's index in the graph.
    pub montage: u16,
    pub window0: f32,
    pub window1: f32,
    /// The target's feet, world metres.
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Whether the target sets the facing, to `yaw` (the entity's yaw, radians).
    pub turn: bool,
    pub yaw: f32,
    pub max_scale: f32,
}

impl Component for NetMotionWarp {}

/// Both sides compute a predicted pawn's warp from the same bits, so it matches only when equal.
impl PredictedComponent for NetMotionWarp {
    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted == server
    }
}

impl NetMotionWarp {
    /// `warp` as sent, for an instance of `graph`: `None` for a montage the graph does not
    /// declare. The target's position goes to `f32`, as a pawn's does in `NetPawn`.
    pub fn capture(warp: &MotionWarp, graph: &BoundGraph) -> Option<Self> {
        let montage = graph.montage_index(&warp.montage)?;
        let p = warp.target.position.0;
        Some(Self {
            active: true,
            montage,
            window0: warp.window_s[0],
            window1: warp.window_s[1],
            x: p.x as f32,
            y: p.y as f32,
            z: p.z as f32,
            turn: warp.target.yaw.is_some(),
            yaw: warp.target.yaw.unwrap_or(0.0),
            max_scale: warp.max_scale,
        })
    }

    /// The target it carries.
    pub fn target(&self) -> WarpTarget {
        WarpTarget {
            position: WorldPos(DVec3::new(
                f64::from(self.x),
                f64::from(self.y),
                f64::from(self.z),
            )),
            yaw: self.turn.then_some(self.yaw),
        }
    }

    /// This tick's warp for a pawn at `pawn` whose model faces `facing` (its `ModelFacing`):
    /// the target in the frame the pawn step applies the tick's root delta in
    /// ([`root_motion_of`]).
    pub fn step(&self, pawn: &NetPawn, facing: f32) -> WarpStep {
        let placement = Placement::new(
            pawn.feet(),
            pawn.rotation() * Quat::from_axis_angle(Vec3::UP, facing),
        );
        let (target, target_yaw) = self.target().in_frame(placement, pawn.yaw);
        WarpStep {
            montage: self.montage,
            window_s: [self.window0, self.window1],
            target,
            target_yaw,
            max_scale: self.max_scale,
        }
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
    /// States `follow` or `load_predicted` refused.
    pub refused: u64,
    /// First-time predicted ticks [`ANIM_PREDICT`] stepped, over every predicted pawn.
    pub predicted_ticks: u64,
    /// Re-simulated ticks it stepped.
    pub resimulated_ticks: u64,
    /// Re-simulations it saw begin: each keeps a copy of the instance at the old present.
    pub corrections: u64,
    /// Of those, the ones whose animation at the present differed afterwards, which faded the
    /// drawn pose over `anim.net_restore_fade_s`. A correction of movement only fades nothing.
    pub correction_fades: u64,
    /// `anim.root_motion_clamped`: first-time predicted ticks whose root motion was past the
    /// root delta's grid (±2 m, ±0.5 rad a tick) and was clamped.
    pub root_motion_clamped: u64,
}

impl Resource for NetAnimStats {}

/// An entity whose graph mismatch was counted, by hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NetAnimMismatch(u64);

impl Component for NetAnimMismatch {}

/// A predicted pawn's local record for [`ANIM_PREDICT`]: the last tick it stepped, and while a
/// re-simulation runs, the instance as it was at the old present. Never replicated or
/// predicted.
#[derive(Clone, Debug, Default)]
pub struct NetAnimPredict {
    last: Option<u64>,
    /// The mirrors as it stored them last.
    stored: Option<(NetAnim, NetAnimMotion)>,
    before: Option<Box<AnimGraphInstance>>,
}

impl Component for NetAnimPredict {}

impl NetAnimPredict {
    /// The last tick [`ANIM_PREDICT`] stepped the pawn on.
    pub fn last_tick(&self) -> Option<u64> {
        self.last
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
    /// Registers [`NetAnim`], [`NetAnimMotion`], [`NetAnimGraph`], [`NetMotionWarp`] and
    /// [`crate::NetRiderSeat`] (ANIM-26) with replication.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        builder.register::<NetAnim>()?;
        builder.register::<NetAnimMotion>()?;
        builder.register::<NetAnimGraph>()?;
        builder.register::<NetMotionWarp>()?;
        builder.register::<crate::NetRiderSeat>()?;
        Ok(())
    }

    /// Registers [`NetAnim`] as predicted and interpolated (predicted for a pawn prediction
    /// steps, drawn as `Drawn<NetAnim>` for every other entity), [`NetAnimMotion`] as
    /// predicted, [`NetMotionWarp`] as predicted (ANIM-26), `AnimExternalStep` as carried, and
    /// [`ANIM_PREDICT`] after the physics step
    /// (R12, R13, R15). Register it after `GameplayNetPlugin::register`, so it runs after the
    /// pawn step.
    pub fn register(&self, prediction: &mut Prediction) {
        prediction.interpolate::<NetAnim>();
        prediction.register::<NetAnimMotion>();
        prediction.register::<NetMotionWarp>();
        prediction.carry::<AnimExternalStep>();
        let server = self.side == NetAnimSide::Server;
        let mut state = AnimPredict::default();
        prediction.add_after_physics(ANIM_PREDICT, move |world, cx: &PredictionContext<'_>| {
            state.run(world, cx, server);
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
        // Every world evaluates after `physics.sync_out` (ANIM-21): on the server that is after
        // netcode's pawn step, and on a client its prediction steps the pawn before the world
        // schedule runs, so tick T's animation reads tick T's movement on both sides.
        world.add_system_between(
            euc_gameplay::anim::ANIM_PARAMS,
            euc_animation::EVALUATE,
            desc(ANIM_FROM_MIRRORS),
            from_mirrors,
        );
        match self.side {
            NetAnimSide::Server => {
                world.add_system_between(
                    ANIM_FROM_MIRRORS,
                    euc_animation::EVALUATE,
                    desc(ANIM_RELEASE),
                    |w: &mut World| release(w, true),
                );
                world.add_system_after(euc_animation::EVALUATE, desc(PUBLISH_ANIM), publish);
                world.add_system_after(euc_animation::MOUNTS, desc(crate::PUBLISH_SEATS), {
                    let mut seats = crate::riders::PublishSeats::default();
                    move |w: &mut World| seats.run(w)
                });
            }
            NetAnimSide::Client => {
                world.add_system_between(
                    ANIM_FROM_MIRRORS,
                    euc_animation::EVALUATE,
                    desc(ANIM_RELEASE),
                    |w: &mut World| release(w, false),
                );
                world.add_system_between(
                    ANIM_RELEASE,
                    euc_animation::EVALUATE,
                    desc(FOLLOW_ANIM),
                    follow,
                );
                world.add_system_between(
                    FOLLOW_ANIM,
                    euc_animation::EVALUATE,
                    desc(crate::FOLLOW_SEATS),
                    {
                        let mut seats = crate::riders::FollowSeats::default();
                        move |w: &mut World| seats.run(w)
                    },
                );
            }
        }
        // After the LOD pins, before the evaluation; publishing after it (ECS-12e).
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_gameplay::ANIM_LOD_PIN,
                crate::anim_lod::ANIM_LOD_PIN,
                ANIM_FROM_MIRRORS,
            ],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_animation::EVALUATE,
                euc_animation::MOUNTS,
                euc_animation::SOCKETS,
                PUBLISH_ANIM,
                crate::PUBLISH_SEATS,
            ],
        );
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

/// Server: `e`'s graph identity for the graph `hash`, written when it is new or the graph
/// changed (its generation moves).
fn identity(world: &mut World, e: Entity, hash: u64) -> NetAnimGraph {
    match world.get::<NetAnimGraph>(e).copied() {
        Some(g) if g.net_hash() == hash => g,
        old => {
            let g = NetAnimGraph {
                hash: hash as i64,
                generation: old.map_or(0, |o| o.generation.wrapping_add(1) & 15),
            };
            let _ = world.insert(e, g);
            g
        }
    }
}

/// Server: each networked entity's graph identity, and the net state of each one prediction
/// does not step (a predicted pawn's `NetAnim` is the one [`ANIM_PREDICT`] stored).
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
        let graph = identity(world, e, hash);
        if world.get::<AnimExternalStep>(e).is_some() {
            continue;
        }
        if let Some(net) = NetAnim::capture(&state, graph.generation)
            && world.get::<NetAnim>(e) != Some(&net)
        {
            let _ = world.insert(e, net);
        }
    }
}

/// The movement a networked pawn's graph reads: its mirrors, on the grid both sides share.
fn mirrored_movement(
    world: &World,
    e: Entity,
    fallback: Option<&MovementParams>,
) -> Option<euc_gameplay::CharacterMovement> {
    let pawn = world.get::<NetPawn>(e)?;
    let motion = world.get::<NetPawnMotion>(e);
    let params = world.get::<MovementParams>(e).or(fallback)?;
    let mut m = load_movement(pawn, motion, params);
    // What the pawn's last step, or `follow_pawns` for one this side does not step, worked out.
    if let Some(at) = world.get::<euc_gameplay::CharacterMovement>(e) {
        m.carried = at.carried;
        m.water_depth = at.water_depth;
    }
    Some(m)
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
        let Some(m) = mirrored_movement(world, e, fallback.as_ref()) else {
            continue;
        };
        if let Some(instance) = world.get_mut::<AnimGraphInstance>(e) {
            euc_gameplay::anim::write_anim_params(&m, instance);
        }
    }
}

/// The logic state an instance's animation is in, for telling whether a correction changed
/// it: its predicted state without the tick's root delta.
fn logic_state(instance: &AnimGraphInstance) -> Option<(AnimNetState, AnimNetMotion)> {
    instance.predicted_state().map(|(s, mut m)| {
        m.root = NetRootDelta::default();
        (s, m)
    })
}

/// The predicted pawns with an instance, [`ANIM_PREDICT`]'s query.
type PredictedPawns = QueryState<Entity, (With<Predicted>, With<AnimGraphInstance>)>;

/// [`ANIM_PREDICT`]'s state, kept across ticks so a steady tick allocates nothing (ANIM-23):
/// its query, the sorted list of the tick's pawns and the notifies a pawn's step makes, cleared
/// and refilled each time.
#[derive(Default)]
struct AnimPredict {
    pawns: Option<PredictedPawns>,
    found: Vec<Entity>,
    notifies: Vec<AnimNotify>,
}

impl AnimPredict {
    fn run(&mut self, world: &mut World, cx: &PredictionContext<'_>, server: bool) {
        let pawns = self.pawns.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(pawns.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());
        anim_predict(world, cx, server, &self.found, &mut self.notifies);
    }
}

/// [`ANIM_PREDICT`]: each predicted pawn with a net-bound graph loads its mirrors into its
/// instance, writes the parameters from the pawn's mirrors of this tick, advances the logic and
/// stores the mirrors back (R12, R13). Runs on the server for owned pawns and on a client for
/// its own, on first-time and re-simulated ticks alike. `entities` are the predicted pawns with
/// an instance in id order; `notifies` is scratch.
///
/// In a steady tick it allocates nothing of its own: the mirrors, its record and the stats are
/// written in place, and `AnimNotifies` is cleared and refilled. Each `AnimNotifyEvent` it
/// sends is one box in the ECS's event queue, and a correction clones the instance once (R9).
fn anim_predict(
    world: &mut World,
    cx: &PredictionContext<'_>,
    server: bool,
    entities: &[Entity],
    notifies: &mut Vec<AnimNotify>,
) {
    let dt = tick_dt(world);
    let config = world.resource::<AnimConfig>().copied().unwrap_or_default();
    // Read each tick, so a game that replaces the resource is followed; `MovementParams` is
    // plain numbers, so the copy allocates nothing.
    let fallback = world
        .resource::<crate::NetPawnParams>()
        .map(|p| p.0.clone());
    let mut stats = world
        .resource::<NetAnimStats>()
        .copied()
        .unwrap_or_default();
    for &e in entities {
        let Some(hash) = world
            .get::<AnimGraphInstance>(e)
            .and_then(|i| i.graph().net_hash())
        else {
            continue;
        };
        let graph = if server {
            identity(world, e, hash)
        } else {
            // A client steps the pawn once its instance plays the server's graph.
            match world.get::<NetAnimGraph>(e).copied() {
                Some(g) if g.net_hash() == hash => g,
                _ => continue,
            }
        };
        if world.get::<AnimExternalStep>(e).is_none() {
            let _ = world.insert(e, AnimExternalStep);
        }
        let mut track = world
            .get_mut::<NetAnimPredict>(e)
            .map(std::mem::take)
            .unwrap_or_default();
        let mirrors = world
            .get::<NetAnim>(e)
            .copied()
            .zip(world.get::<NetAnimMotion>(e).copied());
        // On a first-time tick the mirrors are what this system stored on the tick before,
        // unless netcode put others there: then there is nothing to load, and a montage a world
        // system started since (one side only: a misprediction the next correction fixes, R13)
        // stays. A re-simulated tick always loads.
        let fresh = cx.first_time_predicted && mirrors.is_some() && mirrors == track.stored;
        let stored = match mirrors.as_ref() {
            Some((a, m)) if a.generation == graph.generation => Some((a.state(), m.motion())),
            Some(_) => {
                stats.generation_skipped += 1;
                None
            }
            None => None,
        };
        let movement = mirrored_movement(world, e, fallback.as_ref());
        // ANIM-26: the tick's warp, its target in the frame the next pawn step applies the
        // tick's root delta in.
        let net_warp = world.get::<NetMotionWarp>(e).copied();
        if net_warp.is_none() {
            let _ = world.insert(e, NetMotionWarp::default());
        }
        let warp = net_warp
            .filter(|w| w.active)
            .as_ref()
            .zip(world.get::<NetPawn>(e))
            .map(|(w, pawn)| {
                let facing = world
                    .get::<euc_animation::ModelFacing>(e)
                    .map_or(0.0, |f| f.0);
                w.step(pawn, facing)
            });
        let Some(instance) = world.get_mut::<AnimGraphInstance>(e) else {
            continue;
        };
        if cx.first_time_predicted {
            // Back at the present after a re-simulation: fade only if the animation changed.
            if let Some(before) = track.before.take()
                && logic_state(&before) != logic_state(instance)
            {
                instance.fade_from(*before, config.net_restore_fade_s);
                stats.correction_fades += 1;
            }
        } else if track.last.is_some_and(|l| cx.tick <= l) && track.before.is_none() {
            // The first re-simulated tick of a correction: the instance is still at the old
            // present.
            track.before = Some(Box::new(instance.clone()));
            stats.corrections += 1;
        }
        // (An instance a graph swap put back out of predicted mode loads them anyway.)
        let loaded = match stored.filter(|_| !fresh || !instance.is_predicted()) {
            Some((state, motion)) => {
                let ok = instance.load_predicted(&state, &motion, dt).is_ok();
                stats.refused += u64::from(!ok);
                ok
            }
            None => false,
        };
        if !loaded && !instance.is_predicted() {
            instance.begin_predicting(dt);
        }
        if let Some(m) = &movement {
            euc_gameplay::anim::write_anim_params(m, instance);
        }
        instance.root_motion_enabled = config.root_motion;
        notifies.clear();
        instance.advance_logic_warped(dt, notifies, warp.as_ref());
        let warp_done = warp.is_some_and(|w| w.is_done(instance));
        let clamped = instance.root_motion_clamped();
        let out = instance.predicted_state();
        track.last = Some(cx.tick);
        if let Some((state, motion)) = out
            && let (Some(anim), Some(motion)) = (
                NetAnim::capture(&state, graph.generation),
                NetAnimMotion::capture(&motion),
            )
        {
            if world.get::<NetAnim>(e) != Some(&anim) {
                let _ = world.insert(e, anim);
            }
            if world.get::<NetAnimMotion>(e) != Some(&motion) {
                let _ = world.insert(e, motion);
            }
            track.stored = Some((anim, motion));
        }
        if warp_done && let Some(w) = world.get_mut::<NetMotionWarp>(e) {
            w.active = false;
        }
        match world.get_mut::<NetAnimPredict>(e) {
            Some(t) => *t = track,
            None => {
                let _ = world.insert(e, track);
            }
        }
        if cx.first_time_predicted {
            stats.predicted_ticks += 1;
            stats.root_motion_clamped += u64::from(clamped);
            for notify in notifies.iter() {
                world.send_event(AnimNotifyEvent {
                    entity: e,
                    notify: *notify,
                });
            }
            // In place: the list keeps its capacity from tick to tick. A re-simulated tick
            // leaves it as it is.
            match world.get_mut::<AnimNotifies>(e) {
                Some(n) => {
                    n.0.clear();
                    n.0.extend_from_slice(notifies);
                }
                None => {
                    let _ = world.insert(e, AnimNotifies(notifies.clone()));
                }
            }
        } else {
            stats.resimulated_ticks += 1;
        }
    }
    // In place: `insert_resource` boxes the value, so it is inserted only when missing.
    match world.resource_mut::<NetAnimStats>() {
        Some(s) => *s = stats,
        None => world.insert_resource(stats),
    }
}

/// The root motion the pawn step applies to predicted pawn `e` on this tick (R12): the root
/// delta [`ANIM_PREDICT`] stored on the tick before, as a world displacement from the pawn's
/// facing (and its `ModelFacing`) in `pawn`, and a yaw. Zero for a pawn without
/// `AnimExternalStep` or a stored delta: every other networked pawn has no root motion (R2).
pub fn root_motion_of(world: &World, e: Entity, pawn: &NetPawn) -> (Vec3, f32) {
    if world.get::<AnimExternalStep>(e).is_none() {
        return (Vec3::ZERO, 0.0);
    }
    let Some(delta) = world.get::<NetAnimMotion>(e).map(NetAnimMotion::root) else {
        return (Vec3::ZERO, 0.0);
    };
    if delta == RootMotionDelta::default() {
        return (Vec3::ZERO, 0.0);
    }
    let facing = world
        .get::<euc_animation::ModelFacing>(e)
        .map_or(0.0, |f| f.0);
    let turn = Quat::from_axis_angle(Vec3::UP, facing);
    (
        pawn.rotation().rotate(turn.rotate(delta.translation())),
        delta.yaw_rad,
    )
}

/// Both sides: a pawn prediction no longer steps loses `AnimExternalStep` and leaves predicted
/// mode, so `anim.evaluate` steps its graph from where prediction left it (a player who left,
/// handing the pawn to a bot). The server also drops its `NetAnimMotion`, so a later owner
/// starts from the instance, not from a stale state.
fn release(world: &mut World, server: bool) {
    let entities = sorted(
        world
            .query_filtered::<Entity, With<AnimExternalStep>>()
            .iter(world)
            .collect(),
    );
    for e in entities {
        if world.get::<Predicted>(e).is_some() {
            continue;
        }
        let _ = world.remove::<AnimExternalStep>(e);
        let _ = world.remove::<NetAnimPredict>(e);
        let _ = world.remove::<NetMotionWarp>(e);
        if server {
            let _ = world.remove::<NetAnimMotion>(e);
        }
        if let Some(instance) = world.get_mut::<AnimGraphInstance>(e) {
            instance.stop_predicting();
        }
    }
}

/// Client: gives each networked entity an instance of its server graph and drives the remote
/// ones from the state drawn for them. The client's own pawn is stepped by [`ANIM_PREDICT`]
/// and never driven here.
fn follow(world: &mut World) {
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
        // The client's own pawn: `ANIM_PREDICT` steps it and `anim.evaluate` poses it at Full
        // (`AnimExternalStep`), whatever pin a game gave it.
        if world.get::<Predicted>(e).is_some() {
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

/// [`NET_PAWN_GRAPH`] with root-motion locomotion (ANIM-20b): `walk` and `run` move the root
/// (1.4 m and 3.5 m a cycle, so speed sync keeps them near the capsule's speed), and the
/// `lunge` blends in over 0.1 s and turns the root by [`LUNGE_TURN_RAD`] as it goes.
/// How far the root-motion graph's `lunge` turns the root about up, in radians.
#[cfg(any(test, feature = "tools"))]
pub const LUNGE_TURN_RAD: f32 = 0.5;

/// The `lunge` of [`net_pawn_root_graph`]: the biped's lunge cycle with the root turning
/// steadily by [`LUNGE_TURN_RAD`] over the clip.
#[cfg(any(test, feature = "tools"))]
fn lunge_with_a_turn(skeleton: &euc_animation::Skeleton) -> Arc<euc_animation::AnimClip> {
    let mut ir = euc_animation::fixture::biped_cycle("lunge", 1.0, 0.3, 2.0);
    // A rotation channel of the cycle, moved to the root (joint 0) and keyed as a turn.
    let mut turn = ir.channels[0].clone();
    turn.node = 0;
    turn.values = turn
        .times
        .iter()
        .flat_map(|t| {
            let h = 0.5 * LUNGE_TURN_RAD * t / ir.duration;
            [0.0, h.sin(), 0.0, h.cos()]
        })
        .collect();
    ir.channels.push(turn);
    Arc::new(euc_animation::AnimClip::from_ir(&ir, skeleton).expect("the lunge fits the biped"))
}

#[cfg(any(test, feature = "tools"))]
pub fn net_pawn_root_graph() -> Arc<euc_animation::BoundGraph> {
    use euc_animation::fixture::{biped, biped_cycle, biped_pose};
    use euc_animation::{AnimClip, AnimGraph, Skeleton};
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).expect("the biped is valid"));
    let clips: Vec<Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 1.4),
        biped_cycle("run", 0.7, 0.8, 3.5),
        biped_pose("crouch", 1.0, 0.7, 1.2),
        biped_pose("air", 0.5, 0.3, 0.5),
        biped_pose("wave", 1.0, -0.5, 0.3),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skeleton).expect("the clips fit the biped")))
    .chain([lunge_with_a_turn(&skeleton)])
    .collect();
    let text = NET_PAWN_GRAPH
        .replace(
            r#"(clip: "walk", notifies"#,
            r#"(clip: "walk", root_motion: true, notifies"#,
        )
        .replace(r#"(clip: "run")"#, r#"(clip: "run", root_motion: true)"#)
        .replace(
            r#"blend_in: 0.0, blend_out: 0.1, root_motion: true"#,
            r#"blend_in: 0.1, blend_out: 0.1, root_motion: true"#,
        );
    AnimGraph::from_ron(&text)
        .and_then(|g| g.bind_net(skeleton, |n| clips.iter().find(|c| c.name == n).cloned()))
        .expect("the root-motion pawn graph binds for the network")
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_animation::{AnimLodPin, Pose};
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
        // Nor is it pinned here: `anim.evaluate` poses a pawn prediction steps at Full, and a
        // game's own pin stands.
        assert!(world.get::<AnimLodPin>(e).is_none());
    }

    /// Stored states that exercise every `NetAnimMotion` field: a predicted instance of the
    /// root-motion graph through crossfades (interrupted ones too), both montages with a stop,
    /// and root motion.
    fn motion_states() -> Vec<AnimNetMotion> {
        let g = net_pawn_root_graph();
        let mut inst = AnimGraphInstance::new(Arc::clone(&g));
        inst.begin_predicting(1.0 / 60.0);
        let mut out = Vec::new();
        for t in 0..400u32 {
            let speed = if t < 200 {
                2.0 + (t as f32 * 0.07).sin()
            } else {
                5.5
            };
            inst.set_float("speed", speed).unwrap();
            inst.set_bool("crouched", (40..44).contains(&t) || (120..150).contains(&t))
                .unwrap();
            inst.set_bool("grounded", !((140..160).contains(&t) || t == 300))
                .unwrap();
            match t {
                60 => inst.play_montage("wave").unwrap(),
                63 => inst.play_montage("lunge").unwrap(),
                250 => inst.play_montage("wave").unwrap(),
                262 => inst.stop_montage("body", 0.3).unwrap(),
                _ => {}
            }
            inst.advance_logic(1.0 / 60.0, &mut Vec::new());
            out.push(inst.predicted_state().unwrap().1);
        }
        out
    }

    /// R13, R17: the mirror is lossless both ways for every state an instance stores, every
    /// field takes a value other than its default somewhere in the run (so a mirror that drops
    /// one fails here), and it encodes within 32 bytes.
    #[test]
    fn the_motion_mirror_is_lossless_and_fits_32_bytes() {
        let states = motion_states();
        let mut changed = [false; 13];
        for m in &states {
            let net = NetAnimMotion::capture(m).unwrap();
            assert_eq!(net.motion(), *m);
            let fields = [
                net.fade0 == 1,
                net.fade0 == 2,
                net.previous0 != 0,
                net.previous_phase0 != 0,
                net.transition0 != 0,
                net.fade_ticks0 != 0,
                net.state_ticks0 != 0,
                net.blend_in_ticks != 0,
                net.out_len_ticks != 0,
                net.out_ticks != 0,
                net.stopped,
                net.montage_frozen,
                net.root_z != 0,
            ];
            for (c, f) in changed.iter_mut().zip(fields) {
                *c |= f;
            }
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            net.encode(&mut w).unwrap();
            let bits = w.bits_written();
            assert!(bits <= u64::from(NetAnimMotion::MAX_BITS), "{bits} bits");
            let used = w.finish();
            let mut r = BitReader::new(&buf[..used]);
            assert_eq!(NetAnimMotion::decode(&mut r).unwrap(), net);
        }
        assert!(
            changed.iter().all(|c| *c),
            "fields never exercised: {changed:?}"
        );
        // The second machine's fields and the rest of the root delta, by hand (the pawn graph
        // has one machine and moves its root straight ahead).
        let mut m = AnimNetMotion::default();
        m.machines[1] = NetMachineMotion {
            previous: Some(3),
            previous_phase: 9,
            transition: Some(4),
            from_frozen: false,
            fade_ticks: 5,
            state_ticks: 6,
        };
        m.root.translation[0] = -7;
        m.root.translation[1] = 8;
        m.root.yaw = -9;
        assert_eq!(NetAnimMotion::capture(&m).unwrap().motion(), m);
        m.machines[1].previous = None;
        m.machines[1].previous_phase = 0;
        m.machines[1].from_frozen = true;
        assert_eq!(NetAnimMotion::capture(&m).unwrap().motion(), m);
        const { assert!(NetAnimMotion::MAX_BITS <= 32 * 8) };
        const { assert!(NetAnim::MAX_BITS <= 23 * 8) };
        // What no instance stores is refused rather than sent wrong.
        m.machines[1].previous = Some(1);
        assert!(NetAnimMotion::capture(&m).is_none());
        m.machines[1].previous = Some(300);
        m.machines[1].from_frozen = false;
        assert!(NetAnimMotion::capture(&m).is_none());
    }

    /// ANIM-26: a warp travels exactly, and costs what the module spec reports.
    #[test]
    fn a_warp_round_trips_exactly_and_costs_what_the_spec_reports() {
        let g = net_pawn_root_graph();
        let warp = euc_animation::MotionWarp::new(
            "lunge",
            [0.1, 0.8],
            WarpTarget {
                position: WorldPos(DVec3::new(-2.6, 0.02, 1.0 / 3.0)),
                yaw: Some(0.1 + 0.2),
            },
        );
        let net = NetMotionWarp::capture(&warp, &g).unwrap();
        assert!(net.active);
        assert_eq!(usize::from(net.montage), 1);
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        net.encode(&mut w).unwrap();
        w.finish();
        assert_eq!(
            NetMotionWarp::decode(&mut BitReader::new(&buf)).unwrap(),
            net
        );
        assert_eq!(net.target().yaw, Some(0.1 + 0.2));
        assert!(NetMotionWarp::capture(
            &euc_animation::MotionWarp::new("nope", [0.0, 1.0], warp.target),
            &g
        )
        .is_none());
        // Two flags, the 16-bit montage and seven raw floats; a delta is a changed bit per field
        // and each changed field in full.
        assert_eq!(NetMotionWarp::MAX_BITS, 2 + 16 + 7 * 32);
        let bits = |t: &NetMotionWarp, b: &NetMotionWarp| {
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            t.encode_delta(b, &mut w).unwrap();
            w.bits_written()
        };
        assert_eq!(bits(&net, &net), 10);
        let done = NetMotionWarp {
            active: false,
            ..net
        };
        assert_eq!(bits(&done, &net), 10 + 1);
        assert!(bits(&net, &NetMotionWarp::default()) <= 10 + 242);
    }
}
