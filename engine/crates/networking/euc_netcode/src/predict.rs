//! Declaring predicted state and the shared prediction systems (NETC-03).
//!
//! A [`PredictedComponent`] is a replicated component the owning client predicts. The game
//! registers its predicted components and its prediction systems once, in a [`Prediction`], and
//! the same list runs on the client (each predicted tick and in re-simulation) and on the server
//! (each tick, for owned pawns), so the server moves a pawn by the code the client predicts with.
//! Systems act on entities carrying [`Predicted`]: on the client the entities it predicts, on the
//! server those with an `Owner` or [`HostOwned`].

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{ColumnSnapshot, Component, Entity, RollbackSetBuilder, World};
use euc_input::InputFrame;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, WorldTransform};
use euc_replication::{Owner, RegisteredComponent, Replicated, SinkValue, StreamKind};
use euc_transport::ConnectionId;

use crate::capture::{name_hash, ListWriter, NO_NET_ID};
use crate::claim::{FrameClaims, ShotClaim};
use crate::interp::{
    Drawn, InterpOptions, Interpolated, InterpolationBuffer, InterpolationClock, Sampler,
    TypedSampler, MAX_DELAY_MULTIPLIER,
};
use crate::lagcomp::ShotView;
use crate::NetcodeError;

/// Where a predicted component puts its entity's physics body after a correction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyPose {
    pub position: WorldPos,
    pub rotation: Quat,
    pub linear: Vec3,
    pub angular: Vec3,
}

/// How far a correction moved what the player sees: the new pose minus the old
/// ([`crate::NetVisualOffset`] eases it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisualError {
    pub translation: Vec3,
    /// `new · old⁻¹`; identity when the component carries no rotation.
    pub rotation: Quat,
}

/// A replicated component the owning client predicts. `Copy`, because prediction history is ECS
/// column snapshots. Derive it with `#[derive(PredictedComponent)]` (see the crate docs), or
/// write it by hand.
///
/// It is on the snapshot stream (NETC-31): reconciliation compares an entity's predicted
/// components whole at one tick, and only a snapshot state carries all of them at its tick. The
/// derive refuses `#[replicated(stream = event)]`, and [`Prediction::register`] refuses a
/// hand-written impl on the event stream at compile time.
///
/// `matches` is the reconcile test. A `#[replicated(owner_exact)]` type reaches its owner
/// bit-exact (REPL-25), so its tolerances may be below the codec's step; a type that is not, or
/// an entity predicted by a client that does not own it, arrives quantised, and its tolerance for
/// each field must be at least that field's codec step.
///
/// The derive sees only a field's own `#[net]` keys. A field whose type quantises inside its own
/// `NetCodec` (a nested struct of ranged `f32`s) compares by `==`, so it needs `owner_exact` on
/// the component, or ranged `f32` fields, or a hand-written `matches`, to avoid a rollback every
/// tick.
pub trait PredictedComponent: Replicated + Copy {
    /// Whether this component carries its entity's pose (`#[predicted(pose)]`). Only an entity
    /// with a pose carrier gets a smoothing offset when it becomes predicted; any other entity
    /// (an owned weapon, a socket) has none and is drawn with its nearest smoothed `ChildOf`
    /// ancestor (`euc_physics::drawn_transform`, NETC-15).
    const CARRIES_POSE: bool = false;

    /// Whether `predicted` is close enough to `server` that no rollback is needed.
    fn matches(predicted: &Self, server: &Self) -> bool;

    /// What a correction from `old` to `new` moved on screen, if this component carries a pose.
    /// Exactly one predicted component of an entity carries its pose: the reconciler sums the
    /// components' errors.
    fn visual_error(old: &Self, new: &Self) -> Option<VisualError> {
        let _ = (old, new);
        None
    }

    /// The entity's body pose this value sets on a correction, if it carries one.
    fn body_pose(&self) -> Option<BodyPose> {
        None
    }
}

/// The pose half of a [`PredictedComponent`] derived with `#[predicted(pose)]`: the derive's
/// `visual_error` is `Some(pose_error)` and its `body_pose` is `pose_body`. Exactly one predicted
/// component of an entity carries its pose.
pub trait PredictedPose {
    /// What a correction from `old` to `new` moved on screen.
    fn pose_error(old: &Self, new: &Self) -> VisualError;

    /// The entity's body pose this value sets on a correction, if the entity has a body.
    fn pose_body(&self) -> Option<BodyPose> {
        None
    }
}

/// Marks the entities prediction systems act on: on a client, the ones it predicts; on the
/// server, owned pawns. Netcode adds and removes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Predicted;

impl Component for Predicted {}

/// How `reconcile` used a server state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServerStateOutcome {
    /// It equalled the prediction at its tick: the server agreed with everything predicted up to
    /// it.
    #[default]
    Matched,
    /// It differed, and a rollback wrote it at its tick and re-simulated to the newest tick: the
    /// entity's state after `reconcile` is the server's up to `tick` and predicted after it.
    Corrected,
    /// It was written in place with nothing re-simulated (it was older than the history or newer
    /// than the newest prediction, or the history was dropped): the entity's state after
    /// `reconcile` is the server's at `tick`.
    Snapped,
}

/// On a client's predicted entity: the tick of the newest server state `reconcile` used for it,
/// and how. Gameplay decides what it predicted up to that tick from it (GAME-38's prediction
/// keys). Netcode adds and updates it; it is not predicted state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerStateTick {
    pub tick: u64,
    pub outcome: ServerStateOutcome,
}

impl Component for ServerStateTick {}

/// The listen-server host's pawn: the host's own input drives it, at zero lead. The host does
/// not predict; it has no `ConnectionId`, so no `Owner`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostOwned;

impl Component for HostOwned {}

/// What a prediction system sees of the tick it runs.
///
/// A system before physics sees live queries as the last physics step left the world: a client
/// predicts before its world schedule, and the server steps before `physics.sync_in` (NETC-20).
/// On the server that is tick N-1, where rewind slot N-1 holds every other pawn; on a client,
/// the pawns it does not predict are where it last drew them. An after-physics system sees the
/// step's tick N.
pub struct PredictionContext<'a> {
    /// The tick being simulated.
    pub tick: u64,
    /// False while re-simulating: one-shot effects (footsteps, sounds, muzzle flashes, predicted
    /// VFX) play only when it is true.
    pub first_time_predicted: bool,
    pub(crate) inputs: Inputs<'a>,
}

pub(crate) enum Inputs<'a> {
    /// The client's own input for this tick; it drives every predicted entity.
    Client(Option<&'a InputFrame>),
    /// The server's input per connection this tick, and the host's.
    Server {
        by_connection: &'a BTreeMap<ConnectionId, InputFrame>,
        /// Each connection's checked view time, when the plugin runs the systems.
        views: Option<&'a BTreeMap<ConnectionId, ShotView>>,
        /// Each connection's hit claims with this tick's frame.
        claims: Option<&'a BTreeMap<ConnectionId, FrameClaims>>,
        host: Option<&'a InputFrame>,
        /// The plugin's whole take, when it runs the systems: late claims and timing
        /// (NETC-25 PR 2).
        server: Option<&'a crate::ServerInputs>,
    },
}

impl<'a> PredictionContext<'a> {
    /// The input driving `entity` this tick: on a client its own; on the server the owner's, or
    /// the host's for a [`HostOwned`] pawn.
    pub fn input(&self, world: &World, entity: Entity) -> Option<&'a InputFrame> {
        match self.inputs {
            Inputs::Client(frame) => frame,
            Inputs::Server {
                by_connection,
                host,
                ..
            } => {
                if world.get::<HostOwned>(entity).is_some() {
                    host
                } else {
                    by_connection.get(&world.get::<Owner>(entity)?.0)
                }
            }
        }
    }

    /// On the server, the checked view time of the client owning `entity` this tick: where its
    /// shots rewind to (NETC-06). `None` on a client, for a pawn no client owns (the host's, a
    /// bot's), and when the systems were not run by the netcode server plugin.
    /// On the server, the hit claims the client owning `entity` sent with this tick's frame
    /// (NETC-06), each once. Empty on a client, for a pawn no client owns, and when the systems
    /// were not run by the netcode server plugin.
    pub fn hit_claims(&self, world: &World, entity: Entity) -> &'a [ShotClaim] {
        match self.inputs {
            Inputs::Server {
                claims: Some(claims),
                ..
            } => world
                .get::<Owner>(entity)
                .and_then(|o| claims.get(&o.0))
                .map_or(&[], FrameClaims::as_slice),
            _ => &[],
        }
    }

    /// On the server, the plugin's take this tick (NETC-25 PR 2): each client's late claims,
    /// the late-claim window and input timing. `None` on a client, and where the plugin does not
    /// run the systems.
    pub fn server_inputs(&self) -> Option<&'a crate::ServerInputs> {
        match self.inputs {
            Inputs::Server { server, .. } => server,
            Inputs::Client(_) => None,
        }
    }

    pub fn shot_view(&self, world: &World, entity: Entity) -> Option<ShotView> {
        match self.inputs {
            Inputs::Server {
                views: Some(views), ..
            } => views.get(&world.get::<Owner>(entity)?.0).copied(),
            _ => None,
        }
    }
}

/// A prediction system: deterministic, no wall clock, no unseeded randomness, and no result that
/// depends on `Changed`, `Added` or iteration order across entities.
pub type PredictionSystem = Box<dyn FnMut(&mut World, &PredictionContext<'_>) + Send + Sync>;

/// One registered predicted component, type-erased.
pub(crate) trait Erased: Send + Sync {
    fn name(&self) -> &'static str;
    fn add_to(&self, set: RollbackSetBuilder) -> RollbackSetBuilder;
    /// Keeps `value` as the entity's newest server value, at `tick`.
    fn on_server(&mut self, entity: Entity, tick: u64, value: &SinkValue<'_>);
    fn forget(&mut self, entity: Entity);
    /// The entity left prediction: its pending values go, and its next value is written to the
    /// world whether or not it changed.
    fn release(&mut self, entity: Entity);
    /// The entity left prediction: an interpolated type's buffer starts from the last server
    /// states it kept for the entity, at most [`crate::INTERPOLATION_STATES`] (NETC-46).
    /// Returns how many. Called before [`Self::release`].
    fn seed(&mut self, world: &mut World, entity: Entity) -> usize;
    /// Writes `value` into the world for an entity not predicted, as replication would: only a
    /// changed value, or the first one since the entity left prediction. An interpolated
    /// component's every value, changed or not, also goes into the entity's
    /// `InterpolationBuffer` at `tick` (NETC-05).
    fn insert(&mut self, world: &mut World, entity: Entity, tick: u64, value: &SinkValue<'_>);
    /// The newest server value's tick for `entity`.
    fn pending_tick(&self, entity: Entity) -> Option<u64>;
    /// Whether the history value at the pending tick matches the server's.
    fn matches(&self, entity: Entity, history: &ColumnSnapshot) -> bool;
    /// How `server`'s pending value at `tick` compares with `copy`'s value in `history`, the
    /// history at `tick` (NETC-16).
    fn compare_copy(
        &self,
        server: Entity,
        copy: Entity,
        tick: u64,
        history: &ColumnSnapshot,
    ) -> CopyCompare;
    /// Writes the pending server value into the world; returns its body pose.
    fn write(&self, world: &mut World, entity: Entity) -> Option<BodyPose>;
    /// The visual error between `before` (a snapshot) and the world's value now.
    fn visual_error(
        &self,
        world: &World,
        entity: Entity,
        before: &ColumnSnapshot,
    ) -> Option<VisualError>;
    fn clear(&mut self);
    /// Drops every pending value but those of the entities in `keep` (sorted entity bits).
    fn keep_only(&mut self, keep: &[u64]);
    fn entities(&self, out: &mut Vec<Entity>);
    /// Whether `entity` has this component and it carries the entity's pose.
    fn carries_pose(&self, world: &World, entity: Entity) -> bool;
    /// Copies the component from `from` to `to`, when `from` has it.
    fn copy(&self, world: &mut World, from: Entity, to: Entity);
    /// Adds an entry per entity holding the component in `history` (a predicted tick's): its
    /// net id, the name hash and the value as replication's codec writes it (NETC-08).
    fn capture_predicted(
        &self,
        world: &World,
        history: &ColumnSnapshot,
        list: &mut ListWriter<'_, '_>,
    );
    /// Adds an entry per newest server value held: as [`Self::capture_predicted`], with its
    /// server tick.
    fn capture_pending(&self, world: &World, list: &mut ListWriter<'_, '_>);
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

/// An entity's net id for a capture, or [`NO_NET_ID`].
fn capture_net_id(world: &World, entity: Entity) -> u32 {
    world
        .get::<euc_replication::NetId>(entity)
        .map_or(NO_NET_ID, |n| n.0.to_bits())
}

/// Pushes a remote entity's state into its interpolation buffer.
type PushFn<T> = fn(&mut World, Entity, u64, &T);

struct Typed<T: PredictedComponent> {
    /// Per entity: the newest server value and its tick.
    pending: BTreeMap<u64, (Entity, u64, T)>,
    /// Entities that left prediction and have had no value written since.
    released: BTreeSet<u64>,
    /// Set when the component is interpolated (NETC-05).
    push: Option<PushFn<T>>,
    /// Per predicted entity of an interpolated type: its last server states, to seed its
    /// interpolation buffer when it leaves prediction (NETC-46). Server states only, never
    /// predicted ones.
    recent: BTreeMap<u64, RecentStates<T>>,
}

/// An entity's last [`crate::INTERPOLATION_STATES`] server states, inline (NETC-46).
struct RecentStates<T> {
    states: [Option<(u64, T)>; crate::INTERPOLATION_STATES],
    next: usize,
}

impl<T: Copy> RecentStates<T> {
    fn new() -> Self {
        Self {
            states: [None; crate::INTERPOLATION_STATES],
            next: 0,
        }
    }

    /// Keeps `value` at `tick`; a tick it holds is replaced.
    fn push(&mut self, tick: u64, value: T) {
        if let Some(s) = self.states.iter_mut().flatten().find(|s| s.0 == tick) {
            s.1 = value;
            return;
        }
        self.states[self.next] = Some((tick, value));
        self.next = (self.next + 1) % self.states.len();
    }
}

impl<T: PredictedComponent> Erased for Typed<T> {
    fn name(&self) -> &'static str {
        T::NAME
    }

    fn add_to(&self, set: RollbackSetBuilder) -> RollbackSetBuilder {
        set.with::<T>()
    }

    fn on_server(&mut self, entity: Entity, tick: u64, value: &SinkValue<'_>) {
        if let Some(v) = value.downcast_ref::<T>() {
            if self.push.is_some() {
                self.recent
                    .entry(entity.to_bits())
                    .or_insert_with(RecentStates::new)
                    .push(tick, *v);
            }
            let slot = self
                .pending
                .entry(entity.to_bits())
                .or_insert((entity, tick, *v));
            if tick >= slot.1 {
                *slot = (entity, tick, *v);
            }
        }
    }

    fn forget(&mut self, entity: Entity) {
        self.pending.remove(&entity.to_bits());
        self.released.remove(&entity.to_bits());
        self.recent.remove(&entity.to_bits());
    }

    fn seed(&mut self, world: &mut World, entity: Entity) -> usize {
        let (Some(push), Some(recent)) = (self.push, self.recent.remove(&entity.to_bits())) else {
            return 0;
        };
        let mut states: Vec<(u64, T)> = recent.states.into_iter().flatten().collect();
        states.sort_unstable_by_key(|s| s.0);
        for (tick, value) in &states {
            push(world, entity, *tick, value);
        }
        states.len()
    }

    fn release(&mut self, entity: Entity) {
        self.pending.remove(&entity.to_bits());
        self.released.insert(entity.to_bits());
    }

    fn insert(&mut self, world: &mut World, entity: Entity, tick: u64, value: &SinkValue<'_>) {
        let released = self.released.remove(&entity.to_bits());
        let Some(v) = value.downcast_ref::<T>() else {
            return;
        };
        if value.changed() || released {
            let _ = world.insert(entity, *v);
        }
        if let Some(push) = self.push {
            push(world, entity, tick, v);
        }
    }

    fn pending_tick(&self, entity: Entity) -> Option<u64> {
        self.pending.get(&entity.to_bits()).map(|p| p.1)
    }

    fn matches(&self, entity: Entity, history: &ColumnSnapshot) -> bool {
        match (
            self.pending.get(&entity.to_bits()),
            history.get::<T>(entity),
        ) {
            (Some((_, _, server)), Some(predicted)) => T::matches(predicted, server),
            // No server value, or a tick from before the entity was predicted: nothing to
            // compare.
            (None, _) | (Some(_), None) => true,
        }
    }

    fn compare_copy(
        &self,
        server: Entity,
        copy: Entity,
        tick: u64,
        history: &ColumnSnapshot,
    ) -> CopyCompare {
        let Some(predicted) = history.get::<T>(copy) else {
            return CopyCompare::Absent;
        };
        match self.pending.get(&server.to_bits()) {
            Some((_, t, value)) if *t == tick => {
                if T::matches(predicted, value) {
                    CopyCompare::Matches
                } else {
                    CopyCompare::Differs
                }
            }
            _ => CopyCompare::Unsent,
        }
    }

    fn write(&self, world: &mut World, entity: Entity) -> Option<BodyPose> {
        let (_, _, v) = self.pending.get(&entity.to_bits())?;
        if world.insert(entity, *v).is_err() {
            return None;
        }
        v.body_pose()
    }

    fn visual_error(
        &self,
        world: &World,
        entity: Entity,
        before: &ColumnSnapshot,
    ) -> Option<VisualError> {
        T::visual_error(before.get::<T>(entity)?, world.get::<T>(entity)?)
    }

    fn clear(&mut self) {
        self.pending.clear();
    }

    fn keep_only(&mut self, keep: &[u64]) {
        if keep.is_empty() {
            self.pending.clear();
        } else {
            self.pending
                .retain(|bits, _| keep.binary_search(bits).is_ok());
        }
    }

    fn carries_pose(&self, world: &World, entity: Entity) -> bool {
        T::CARRIES_POSE && world.get::<T>(entity).is_some()
    }

    fn entities(&self, out: &mut Vec<Entity>) {
        out.extend(self.pending.values().map(|p| p.0));
    }

    fn copy(&self, world: &mut World, from: Entity, to: Entity) {
        if let Some(v) = world.get::<T>(from).copied() {
            let _ = world.insert(to, v);
        }
    }

    fn capture_predicted(
        &self,
        world: &World,
        history: &ColumnSnapshot,
        list: &mut ListWriter<'_, '_>,
    ) {
        let hash = name_hash(T::NAME);
        for &entity in history.entities() {
            if let Some(v) = history.get::<T>(entity) {
                list.entry(|w| {
                    w.u32(capture_net_id(world, entity));
                    w.u32(hash);
                    w.encoded(|b| v.encode(b));
                });
            }
        }
    }

    fn capture_pending(&self, world: &World, list: &mut ListWriter<'_, '_>) {
        let hash = name_hash(T::NAME);
        for (entity, tick, v) in self.pending.values() {
            list.entry(|w| {
                w.u32(capture_net_id(world, *entity));
                w.u32(hash);
                w.u64(*tick);
                w.encoded(|b| v.encode(b));
            });
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Pushes `value` into `entity`'s buffer, at the render clock's time; nothing without an
/// [`InterpolationClock`] (no client plugin).
fn push_state<T: Interpolated>(world: &mut World, entity: Entity, tick: u64, value: &T) {
    let Some(clock) = world.resource::<InterpolationClock>() else {
        return;
    };
    let (at, hz, states) = (
        clock.now_s(),
        clock.config().tick_hz,
        clock.buffer_states_of(T::NAME),
    );
    if let Some(buffer) = world.get_mut::<InterpolationBuffer<T>>(entity) {
        buffer.push(tick, at, value.clone());
        return;
    }
    // Allocated once, at the entity's first state: a multiplied type's is larger (NETC-46).
    let mut buffer = InterpolationBuffer::with_states(hz, states);
    buffer.push(tick, at, value.clone());
    let _ = world.insert(entity, buffer);
}

/// Writes an interpolated-only component's value into the world as replication would (a changed
/// value, or the first), and pushes it into the entity's buffer unless the client predicts the
/// entity (NETC-17).
pub(crate) type OnlyInsertFn = fn(&mut World, Entity, u64, &SinkValue<'_>);
/// Drops an interpolated-only component's buffer and drawn value from an entity.
pub(crate) type OnlyRemoveFn = fn(&mut World, Entity);

fn insert_only<T: Interpolated, const APPLY: bool>(
    world: &mut World,
    entity: Entity,
    tick: u64,
    value: &SinkValue<'_>,
) {
    let Some(v) = value.downcast_ref::<T>() else {
        return;
    };
    if value.changed() || world.get::<T>(entity).is_none() {
        let _ = world.insert(entity, v.clone());
    }
    if world.get::<Predicted>(entity).is_some() {
        return;
    }
    // Every state, changed or not, as the prediction sink pushes (NETC-05).
    push_state(world, entity, tick, v);
    // The simulation keeps the newest server pose, which the drawn pose is an offset from: the
    // buffer's newest, so a state that arrives late does not move it back.
    if APPLY {
        let newest = match world.get::<InterpolationBuffer<T>>(entity) {
            Some(b) => b.newest().and_then(Interpolated::pose),
            None => v.pose(),
        };
        if let Some(pose) = newest {
            apply_pose(world, entity, pose);
        }
    }
}

/// Puts `entity`'s `WorldTransform`, and its body if it has one, at `pose`.
fn apply_pose(world: &mut World, entity: Entity, pose: (WorldPos, Quat)) {
    let to = WorldTransform {
        position: pose.0,
        rotation: pose.1,
    };
    match world.get_mut::<WorldTransform>(entity) {
        Some(wt) => {
            if *wt != to {
                *wt = to;
            }
        }
        None => {
            let _ = world.insert(entity, to);
        }
    }
    if let Some(physics) = world.resource_mut::<PhysicsWorld>()
        && let Some(body) = physics.body_of(entity)
        && let Err(e) = physics.teleport_body(body, pose.0, pose.1)
    {
        tracing::warn!("netcode: could not move an interpolated body: {e}");
    }
}

fn remove_only<T: Interpolated>(world: &mut World, entity: Entity) {
    let _ = world.remove::<InterpolationBuffer<T>>(entity);
    let _ = world.remove::<Drawn<T>>(entity);
}

/// Who puts an interpolated-only component's newest pose on its entity (NETC-17). The drawn
/// pose is always an offset from it (`VisualOffset`), so something must.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PoseApply {
    /// The interpolation sink sets the `WorldTransform`, and moves the body, from each state
    /// it receives for an entity the client does not predict.
    #[default]
    Netcode,
    /// A game system does, from the component the sink writes.
    Game,
}

/// An interpolated component that nothing predicts (NETC-17).
#[derive(Clone, Copy)]
pub(crate) struct OnlyEntry {
    pub name: &'static str,
    pub insert: OnlyInsertFn,
    pub remove: OnlyRemoveFn,
}

/// The game's predicted components and prediction systems, registered once and shared by the
/// client and the server. When ECS system sets land, the list becomes a set-restricted run
/// behind the same calls.
#[derive(Default)]
pub struct Prediction {
    pub(crate) before_physics: Vec<(&'static str, PredictionSystem)>,
    pub(crate) after_physics: Vec<(&'static str, PredictionSystem)>,
    pub(crate) components: Vec<Box<dyn Erased>>,
    pub(crate) names: Vec<&'static str>,
    /// Local components a matched spawn's server entity takes from its copy on adoption.
    pub(crate) carried: Vec<(&'static str, CarryFn)>,
    /// The interpolated components' samplers (NETC-05), predicted or not.
    pub(crate) samplers: Vec<(&'static str, Box<dyn Sampler>)>,
    /// Interpolated components nothing predicts, which the interpolation sink takes (NETC-17).
    /// Never a name in `names`.
    pub(crate) only: Vec<OnlyEntry>,
    /// Interpolated types declared hit-relevant (NETC-46): refused a delay multiplier above 1.
    pub(crate) hit_relevant: Vec<&'static str>,
    /// Interpolated types whose remote proxies leave an afterimage when they despawn, and the
    /// draw components afterimages carry (NETC-46).
    pub(crate) lingering: Vec<(&'static str, crate::linger::LingerFn)>,
    pub(crate) linger_carried: Vec<(&'static str, crate::linger::CarryFn)>,
    /// Prediction systems that run with remote proxies led to the tick (NETC-42).
    pub(crate) led: Vec<&'static str>,
    pub(crate) lead: crate::lead::ProxyLead,
    pub(crate) lead_stops: Option<crate::LeadStops>,
    pub(crate) lead_contacts: Option<crate::LeadContacts>,
    /// Of `led`, those led to the end of the tick before (VEH-17).
    pub(crate) led_last: Vec<&'static str>,
    /// What an owned entity must meet for a client to predict it (VEH-17).
    pub(crate) ready: Vec<fn(&World, Entity) -> bool>,
}

/// How one predicted component of a matched spawn compares (NETC-16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyCompare {
    /// The copy does not hold it at that tick.
    Absent,
    /// The copy holds it, and the server sent no value of it at that tick: not compared.
    Unsent,
    Matches,
    Differs,
}

/// Moves one local component from a predicted spawn's copy (first) to the server's entity.
pub(crate) type CarryFn = Box<dyn Fn(&mut World, Entity, Entity) + Send + Sync>;

impl std::fmt::Debug for Prediction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prediction")
            .field("components", &self.names)
            .field(
                "interpolated",
                &self.samplers.iter().map(|c| c.0).collect::<Vec<_>>(),
            )
            .field(
                "interpolated_only",
                &self.only.iter().map(|c| c.name).collect::<Vec<_>>(),
            )
            .field(
                "carried",
                &self.carried.iter().map(|c| c.0).collect::<Vec<_>>(),
            )
            .field(
                "before_physics",
                &self.before_physics.iter().map(|s| s.0).collect::<Vec<_>>(),
            )
            .field(
                "after_physics",
                &self.after_physics.iter().map(|s| s.0).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Prediction {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a system that runs, in the order added, before the tick's physics step.
    pub fn add_system(
        &mut self,
        name: &'static str,
        system: impl FnMut(&mut World, &PredictionContext<'_>) + Send + Sync + 'static,
    ) -> &mut Self {
        self.before_physics.push((name, Box::new(system)));
        self
    }

    /// Adds a system that runs, in the order added, after the tick's physics step (reading body
    /// poses back into predicted components).
    pub fn add_after_physics(
        &mut self,
        name: &'static str,
        system: impl FnMut(&mut World, &PredictionContext<'_>) + Send + Sync + 'static,
    ) -> &mut Self {
        self.after_physics.push((name, Box::new(system)));
        self
    }

    /// Registers a predicted component. Registering one twice does nothing.
    /// A type registered with [`Self::interpolate_only`] before moves to the predicted ones,
    /// which the prediction sink takes, and is no longer interpolated unless
    /// [`Self::interpolate`] registers it.
    ///
    /// The component must be on the snapshot stream (NETC-31): a state carries every predicted
    /// component of its entity at its tick, and reconciliation compares the entity whole at that
    /// tick. One on the event stream fails to compile here, and through [`Self::interpolate`]:
    ///
    /// ```compile_fail,E0080
    /// # use euc_netcode::{Prediction, PredictedComponent};
    /// # use euc_reflect::Reflect;
    /// # use euc_replication::Replicated;
    /// # use euc_transport::NetCodec;
    /// #[derive(Reflect, NetCodec, Replicated, Clone, Copy, PartialEq)]
    /// #[replicated(stream = event)]
    /// struct Badge {
    ///     n: u8,
    /// }
    /// # impl euc_ecs::Component for Badge {}
    /// impl PredictedComponent for Badge {
    ///     fn matches(predicted: &Self, server: &Self) -> bool {
    ///         predicted == server
    ///     }
    /// }
    /// Prediction::new().register::<Badge>();
    /// ```
    pub fn register<T: PredictedComponent>(&mut self) -> &mut Self {
        const {
            assert!(
                matches!(T::DESC.stream, StreamKind::Snapshot),
                "a predicted component must be on the snapshot stream (NETC-31): write \
                 `#[replicated(stream = snapshot)]`, or leave `stream` out"
            );
        }
        if self.only.iter().any(|o| o.name == T::NAME) {
            self.only.retain(|o| o.name != T::NAME);
            self.samplers.retain(|s| s.0 != T::NAME);
        }
        if !self.names.contains(&T::NAME) {
            self.names.push(T::NAME);
            self.components.push(Box::new(Typed::<T> {
                pending: BTreeMap::new(),
                released: BTreeSet::new(),
                push: None,
                recent: BTreeMap::new(),
            }));
        }
        self
    }

    /// Registers a predicted component that remote entities (those the client does not
    /// predict) are drawn with between received states (NETC-05): each state goes into the
    /// entity's [`InterpolationBuffer`], and the client plugin samples it every frame at the
    /// [`InterpolationClock`]'s render time into the entity's `VisualOffset`. Registers it as
    /// predicted too, if it is not yet. Registering one twice does nothing.
    ///
    /// As [`Self::register`], the component must be on the snapshot stream (NETC-31):
    ///
    /// ```compile_fail,E0080
    /// # use euc_netcode::{Interpolated, Prediction, PredictedComponent};
    /// # use euc_reflect::Reflect;
    /// # use euc_replication::Replicated;
    /// # use euc_transport::NetCodec;
    /// #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
    /// #[replicated(stream = event)]
    /// struct Badge {
    ///     n: u8,
    /// }
    /// # impl euc_ecs::Component for Badge {}
    /// impl PredictedComponent for Badge {
    ///     fn matches(predicted: &Self, server: &Self) -> bool {
    ///         predicted == server
    ///     }
    /// }
    /// Prediction::new().interpolate::<Badge>();
    /// ```
    pub fn interpolate<T: PredictedComponent + Interpolated>(&mut self) -> &mut Self {
        self.register::<T>();
        let at = self.names.iter().position(|n| *n == T::NAME);
        if let Some(typed) =
            at.and_then(|k| self.components[k].as_any_mut().downcast_mut::<Typed<T>>())
        {
            typed.push = Some(push_state::<T>);
            self.add_sampler::<T>();
        }
        self
    }

    /// Registers a replicated component that remote entities are drawn with between received
    /// states but that nothing predicts (NETC-17): a door's hinge, an NPC's pose, animation
    /// state. Netcode's interpolation sink takes its values from replication, writes them into
    /// the world as replication would, and pushes each into the entity's
    /// [`InterpolationBuffer`]; the same sampler draws it as [`Self::interpolate`]'s types are
    /// drawn, through `VisualOffset` when it carries the pose and as [`Drawn<T>`] when not. A
    /// type that is predicted stays with the prediction sink: this does nothing for it, and
    /// registering it as predicted later moves it there. Registering one twice does nothing.
    pub fn interpolate_only<T: Interpolated>(&mut self) -> &mut Self {
        self.interpolate_only_with::<T>(PoseApply::Netcode)
    }

    /// [`Self::interpolate_only`], saying who puts a type with a pose's newest server state on
    /// the entity's `WorldTransform` and body: netcode's sink, on each state it receives
    /// ([`PoseApply::Netcode`], the default), or the game's own system ([`PoseApply::Game`]).
    pub fn interpolate_only_with<T: Interpolated>(&mut self, apply: PoseApply) -> &mut Self {
        if self.names.contains(&T::NAME) || self.only.iter().any(|o| o.name == T::NAME) {
            return self;
        }
        self.only.push(OnlyEntry {
            name: T::NAME,
            insert: match apply {
                PoseApply::Netcode => insert_only::<T, true>,
                PoseApply::Game => insert_only::<T, false>,
            },
            remove: remove_only::<T>,
        });
        self.add_sampler::<T>();
        self
    }

    fn add_sampler<T: Interpolated>(&mut self) {
        if !self.samplers.iter().any(|s| s.0 == T::NAME) {
            self.samplers
                .push((T::NAME, Box::new(TypedSampler::<T>::new())));
        }
    }

    /// Sets an interpolated type's options (NETC-46): its extrapolation class, which
    /// `netcode.extrapolate_cap_ms` cap it runs on past its newest state, and its delay
    /// multiplier, 1 to [`MAX_DELAY_MULTIPLIER`]: the type is drawn `delay × multiplier` behind
    /// the server, so distant entities sent at lower rates do not starve. A design constant, set
    /// in code, never a setting: lag compensation rewinds every hit-relevant entity to the
    /// shooter's one interpolation time, so a multiplier above 1 is refused for a type declared
    /// [`Self::hit_relevant`], and the sampler draws any entity whose own `Collider` is
    /// hit-relevant at 1 whatever its type's multiplier (the collider flag is the authority).
    /// Refuses a type not interpolated.
    pub fn interpolation_options<T: Interpolated>(
        &mut self,
        options: InterpOptions,
    ) -> Result<&mut Self, NetcodeError> {
        let m = options.delay_multiplier;
        if !(1.0..=MAX_DELAY_MULTIPLIER).contains(&m) {
            return Err(NetcodeError::Plugin(format!(
                "{}: a delay multiplier of {m} is outside 1 to {MAX_DELAY_MULTIPLIER}",
                T::NAME
            )));
        }
        if m > 1.0 && self.hit_relevant.contains(&T::NAME) {
            return Err(NetcodeError::Plugin(format!(
                "{}: a hit-relevant type is drawn at the shooter's one interpolation time, so it takes no delay multiplier",
                T::NAME
            )));
        }
        let Some((_, sampler)) = self.samplers.iter_mut().find(|s| s.0 == T::NAME) else {
            return Err(NetcodeError::Plugin(format!(
                "{}: interpolation options for a type that is not interpolated",
                T::NAME
            )));
        };
        sampler.set_options(options);
        Ok(self)
    }

    /// Declares that entities drawn with `T` carry hit-relevant colliders (NETC-46): a
    /// convenience that refuses a delay multiplier early, in either order. The authority is each
    /// collider's own `hit_relevant` flag, which the sampler checks on every draw.
    pub fn hit_relevant<T: Interpolated>(&mut self) -> Result<&mut Self, NetcodeError> {
        let multiplied = self
            .samplers
            .iter()
            .find(|s| s.0 == T::NAME)
            .is_some_and(|s| s.1.options().delay_multiplier > 1.0);
        if multiplied {
            return Err(NetcodeError::Plugin(format!(
                "{}: declared hit-relevant with a delay multiplier above 1",
                T::NAME
            )));
        }
        if !self.hit_relevant.contains(&T::NAME) {
            self.hit_relevant.push(T::NAME);
        }
        Ok(self)
    }

    /// Opts an interpolated type in to afterimages (NETC-46): a remote proxy drawn with `T`
    /// that despawns is drawn on, as a local [`crate::Lingering`] entity with no gameplay or
    /// replicated component, until render time reaches its despawn tick, and its one
    /// [`crate::RenderDespawn`] cue comes then. For a projectile, which the server despawns at
    /// impact a delay ahead of where the client draws it. Refuses a type not interpolated.
    pub fn linger<T: Interpolated>(&mut self) -> Result<&mut Self, NetcodeError> {
        if !self.interpolates::<T>() {
            return Err(NetcodeError::Plugin(format!(
                "{}: afterimages for a type that is not interpolated",
                T::NAME
            )));
        }
        if !self.lingering.iter().any(|l| l.0 == T::NAME) {
            self.lingering.push((T::NAME, crate::linger::linger::<T>));
        }
        Ok(self)
    }

    /// A draw component (a mesh, a trail) that afterimages take from their proxy (NETC-46). Only
    /// draw components: an afterimage must not carry anything gameplay or replication reads.
    /// Registering one twice does nothing.
    pub fn linger_carry<C: Component + Clone>(&mut self) -> &mut Self {
        let name = std::any::type_name::<C>();
        if !self.linger_carried.iter().any(|c| c.0 == name) {
            self.linger_carried.push((name, crate::linger::carry::<C>));
        }
        self
    }

    /// The afterimage resource for these registrations, which the client plugin inserts.
    pub fn afterimages(&self) -> crate::linger::Afterimages {
        crate::linger::Afterimages::new(
            self.lingering.iter().map(|l| l.1).collect(),
            self.linger_carried.iter().map(|c| c.1).collect(),
            self.max_delay_multiplier(),
        )
    }

    /// Each multiplied type's buffer size, [`crate::buffer_states`] of its multiplier.
    pub(crate) fn buffer_states(&self) -> Vec<(&'static str, usize)> {
        self.samplers
            .iter()
            .map(|s| {
                (
                    s.0,
                    crate::interp::buffer_states(s.1.options().delay_multiplier),
                )
            })
            .filter(|s| s.1 > crate::INTERPOLATION_STATES)
            .collect()
    }

    /// The highest interpolation delay, in ms, every multiplied type's buffer fits at the worst
    /// case of a state every tick (NETC-46): `(states − 1)` ticks over its multiplier. `None`
    /// with no multiplied type.
    pub(crate) fn buffer_ceiling_ms(&self, tick_hz: u32) -> Option<f32> {
        let hz = f64::from(tick_hz.max(1));
        self.samplers
            .iter()
            .map(|s| s.1.options().delay_multiplier)
            .filter(|&m| m > 1.0)
            .map(|m| {
                let ticks = (crate::interp::buffer_states(m) - 1) as f64;
                (ticks * 1000.0 / (hz * f64::from(m))) as f32
            })
            .reduce(f32::min)
    }

    /// The largest delay multiplier any interpolated type has.
    pub(crate) fn max_delay_multiplier(&self) -> f32 {
        self.samplers
            .iter()
            .map(|s| s.1.options().delay_multiplier)
            .fold(1.0, f32::max)
    }

    /// Whether `T` is interpolated, predicted or not.
    pub fn interpolates<T: Interpolated>(&self) -> bool {
        self.samplers.iter().any(|s| s.0 == T::NAME)
    }

    /// Whether `T` is interpolated and not predicted: the interpolation sink takes it.
    pub fn interpolates_only<T: Interpolated>(&self) -> bool {
        self.only.iter().any(|o| o.name == T::NAME)
    }

    /// Registers a local component of predicted spawns that is neither predicted nor replicated
    /// (a projectile's flight parameters, a step marker): when a client adopts the server's
    /// entity in its predicted copy's place without re-simulating (NETC-16), the server's entity
    /// takes it from the copy. A re-simulation sets it through the spawning system instead.
    /// Registering one twice does nothing.
    pub fn carry<T: Component + Clone>(&mut self) -> &mut Self {
        let name = std::any::type_name::<T>();
        if !self.carried.iter().any(|c| c.0 == name) {
            self.carried.push((
                name,
                Box::new(|world: &mut World, from: Entity, to: Entity| {
                    if let Some(v) = world.get::<T>(from).cloned() {
                        let _ = world.insert(to, v);
                    }
                }),
            ));
        }
        self
    }

    /// Whether `component` is a registered predicted component.
    pub fn predicts(&self, component: &RegisteredComponent) -> bool {
        self.names.contains(&component.name)
    }

    pub(crate) fn run_before(&mut self, world: &mut World, cx: &PredictionContext<'_>) {
        for (name, system) in &mut self.before_physics {
            let led = self.led.contains(name);
            if led {
                // A system that reads the ground as the last step left it has it a tick back.
                let tick = cx
                    .tick
                    .saturating_sub(u64::from(self.led_last.contains(name)));
                let lead = crate::lead::Lead {
                    stops: self.lead_stops,
                    contacts: self.lead_contacts,
                    tick,
                    stepped: false,
                };
                self.lead.forward(world, &mut self.samplers, lead);
            }
            system(world, cx);
            if led {
                self.lead.back(world, false);
            }
        }
    }

    /// Poses the remote proxies at `tick` for the predicted physics step (NETC-42).
    pub(crate) fn lead_forward(&mut self, world: &mut World, tick: u64) {
        let lead = crate::lead::Lead {
            stops: self.lead_stops,
            contacts: self.lead_contacts,
            tick,
            stepped: true,
        };
        self.lead.forward(world, &mut self.samplers, lead);
    }

    /// Puts the led proxies back.
    pub(crate) fn lead_back(&mut self, world: &mut World) {
        self.lead.back(world, true);
        self.lead.prune(world);
    }

    /// Opts a prediction system (by the name it was added with) in to led proxies (NETC-42): while
    /// it runs, the client's remote proxies' bodies are posed at the tick being predicted, as
    /// they are for the predicted physics step. For the system that moves the client's own
    /// characters against other ones; never for one that registers hits. Naming a system twice
    /// does nothing.
    pub fn lead_proxies_for(&mut self, name: &'static str) -> &mut Self {
        if !self.led.contains(&name) {
            self.led.push(name);
        }
        self
    }

    /// Names the client's own characters that a led proxy stops at (NETC-42): a remote proxy
    /// run on past its newest state stops where it meets one, as the server's characters stop
    /// at each other, rather than run on into it. For characters moved by queries, which have no
    /// collider in the physics world. Setting it again replaces it.
    pub fn lead_stops_at(&mut self, stops: crate::LeadStops) -> &mut Self {
        self.lead_stops = Some(stops);
        self
    }

    /// [`Self::lead_proxies_for`] with the proxies at the end of the tick before the one being
    /// predicted (VEH-17), where a server's own systems find the bodies as they work out what the
    /// coming physics step is to do: a vehicle's wheels on a lift. The step itself is led to its
    /// own tick all the same.
    pub fn lead_proxies_before(&mut self, name: &'static str) -> &mut Self {
        self.lead_proxies_for(name);
        if !self.led_last.contains(&name) {
            self.led_last.push(name);
        }
        self
    }

    /// Leaves it to the physics step what happens between one of the client's own bodies that
    /// [`Self::lead_stops_at`] names and a led proxy (VEH-17), while `contacts(world, own, proxy)`:
    /// between two cars, or a car and the raft it stands on. The proxy is not stopped there, and
    /// moves through the step as it goes on its way. Setting it again replaces it.
    pub fn lead_contacts(&mut self, contacts: crate::LeadContacts) -> &mut Self {
        self.lead_contacts = Some(contacts);
        self
    }

    /// Has a client predict an entity it owns only while `ready(world, entity)` (VEH-17). Until
    /// then the entity is as one of another player: the world holds its newest server state. For
    /// what a client cannot simulate yet, or at all: a vehicle whose model is not loaded, or is
    /// not the server's. Each call adds a condition; all must hold.
    pub fn predict_while(&mut self, ready: fn(&World, Entity) -> bool) -> &mut Self {
        self.ready.push(ready);
        self
    }

    /// Whether every [`Self::predict_while`] condition holds.
    pub(crate) fn is_ready(&self, world: &World, entity: Entity) -> bool {
        self.ready.iter().all(|ready| ready(world, entity))
    }

    /// What leading remote proxies has done (NETC-42).
    pub fn proxy_lead_stats(&self) -> crate::ProxyLeadStats {
        self.lead.stats
    }

    /// The poses the last predicted physics step led remote proxies to: (entity, tick, pose)
    /// (NETC-42).
    pub fn last_leads(&self) -> &[(Entity, u64, (euc_math::WorldPos, euc_math::Quat))] {
        &self.lead.last
    }

    pub(crate) fn run_after(&mut self, world: &mut World, cx: &PredictionContext<'_>) {
        for (_, system) in &mut self.after_physics {
            system(world, cx);
        }
    }
}
