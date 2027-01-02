//! The client's prediction and reconciliation (NETC-03), and the server's half.
//!
//! Each predicted tick the client runs the shared [`Prediction`] systems on its predicted
//! entities, steps their bodies with [`PhysicsWorld::step_subset`] (the call re-simulation uses,
//! so a re-simulation with no server change reproduces the tick bit for bit), and captures the
//! predicted components and bodies into a history ring. Server state for owned entities reaches
//! the reconciler through a [`ReplicationSink`]. Each `reconcile` compares the newest server
//! state of each entity with the history at its tick; on a mismatch it restores that tick,
//! writes the server values, moves the bodies to their `body_pose`, and re-simulates to the
//! newest predicted tick. A server state older than the ring, or newer than the newest predicted
//! tick, snaps the entity to it and drops the ring. A state inside the ring's window but from
//! before the current history began (the history starts again at a snap, a resync and the first
//! predicted tick) has nothing to compare with: it is skipped and counted `before_history`, and
//! its values are kept for the first state inside the history (NETC-28).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{ChildOf, Children, ColumnSnapshot, Component, Entity, RollbackSet, With, World};
use euc_input::InputFrame;
use euc_kernel::{JobMode, JobSystem};
use euc_physics::{
    BodyHandle, BodyKind, Collider, PhysicsSnapshot, PhysicsSnapshotFilter, PhysicsWorld,
    RigidBody, SimJobs, VisualOffset, WorldTransform,
};
use euc_replication::{
    ComponentNetId, NetEntity, Owner, RegisteredComponent, Replicated, ReplicationClient,
    ReplicationError, ReplicationServer, ReplicationSink, SinkRemoval, SinkValue,
};
use euc_transport::ConnectionId;

use crate::interp::{HandBack, InterpolationClock, SampleFrame};
use crate::predict::{
    BodyPose, CopyCompare, Erased, HostOwned, Inputs, OnlyEntry, Predicted, PredictedComponent,
    Prediction, PredictionContext, ServerStateOutcome, ServerStateTick,
};
use crate::press::PressViews;
use crate::smooth::{smooth, NetVisualOffset, NoVisualSmoothing, SmoothingConfig};
use crate::spawn::{self, BodyAt, PredictedDespawn, PredictedSpawn, SpawnKey, Unspawned};
use crate::{
    InputHistory, NetTeleport, NetcodeError, PredictedStep, ServerInputs, ServerTimingReport,
    VisualError,
};

/// The predicted components' newest server values, shared with the sink.
type Shared = Arc<Mutex<Vec<Box<dyn Erased>>>>;

/// The newest [`NetTeleport`] each server state carried for an entity the reconciler holds, with
/// that state's tick, keyed by entity bits (NETC-41, ruling A4): the stamp the reconciler judges
/// comes from the same state as the values it compares, never from the world.
type Stamps = Arc<Mutex<BTreeMap<u64, (Entity, u64, NetTeleport)>>>;

/// The entities holding `T`, in entity order.
fn holding<T: Component>(world: &mut World) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query_filtered::<Entity, With<T>>()
        .iter(world)
        .collect();
    out.sort_unstable_by_key(|e| e.to_bits());
    out
}

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Vec<Box<dyn Erased>>> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_stamps(
    stamps: &Stamps,
) -> std::sync::MutexGuard<'_, BTreeMap<u64, (Entity, u64, NetTeleport)>> {
    stamps.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The longest a predicted spawn waits for its server entity, in milliseconds, when the history
/// ring is shorter (NETC-48): the transport's 1 s RTO cap and a second of round trip.
pub const SPAWN_WAIT_MAX_MS: u64 = 2_000;

/// How the client predicts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictionConfig {
    /// `netcode.tick_hz`.
    pub tick_hz: u32,
    /// `netcode.max_rewind_ms`: how old a server state may be and still be re-simulated from, at
    /// 60 Hz or more. A slower server adds ticks to it ([`Self::ring_ticks`]).
    pub max_rewind_ms: u32,
    /// How corrections are drawn (NETC-04).
    pub smoothing: SmoothingConfig,
}

impl Default for PredictionConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            max_rewind_ms: 250,
            smoothing: SmoothingConfig::default(),
        }
    }
}

impl PredictionConfig {
    /// History slots: the rewind window in ticks, plus the newest tick. Below 60 Hz the window is
    /// longer, so that it covers the same round trips at every rate: at 250 ms it is 16 slots at
    /// 60 Hz and 11 at 30 (NETC-64).
    pub fn ring_ticks(&self) -> usize {
        crate::window_ticks(self.max_rewind_ms, self.tick_hz) as usize + 1
    }
}

/// What one `reconcile` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReconcileReport {
    /// Server states compared with the history.
    pub compared: u32,
    pub rollbacks: u32,
    pub ticks_resimulated: u32,
    /// The largest visual error a correction caused, in metres.
    pub max_position_error_m: f32,
    /// The largest jump a correction made in a drawn pose, in metres: the correction less what
    /// the entity's [`NetVisualOffset`](crate::NetVisualOffset) took up. Zero while smoothing
    /// absorbs every correction; the whole correction (and any offset it cleared) past
    /// `snap_distance_m`, with smoothing off, or on an entity that is never smoothed (VER-05).
    pub max_drawn_snap_m: f32,
    pub components_mismatched: Vec<&'static str>,
    /// Server states older than the history ring: the entity snapped to them.
    pub too_old: u32,
    /// Server states older than the history ring that were skipped, not snapped to: taken
    /// after a compare inside the history, inside a skip window of `ring_ticks` predicted ticks
    /// from the first skip, for the states in flight across a stall (NETC-45). A skip writes
    /// nothing; the first state back inside the ring is compared as usual.
    pub too_old_skipped: u32,
    /// Server states inside the ring's window but from before the current history began (a
    /// snap, a resync or the first predicted tick started it): skipped, neither compared nor
    /// snapped, their values kept for the first state inside the history (NETC-28).
    pub before_history: u32,
    /// Server states newer than the newest predicted tick (the client fell behind): snapped.
    pub ahead: u32,
    /// Server states whose [`NetTeleport`](crate::NetTeleport) stamp changed: the server moved
    /// the entity outside its step (NETC-41). Written and re-simulated (or snapped to, outside
    /// the history) like a correction, but counted here and not as a correction, a rollback or
    /// a snap, and drawn as a cut. A teleport that is re-simulated still counts its ticks in
    /// `ticks_resimulated`, because they cost the same CPU.
    pub teleports: u32,
    /// Of `teleports`, the ones that landed as a too-old or ahead state and were snapped to: not
    /// counted in `too_old`, `ahead` or the snaps, but here, so a stall that coincides with a
    /// teleport still shows (ruling A6).
    pub teleport_snaps: u32,
    /// Ownership changes whose `at_tick` the predicted timeline had already passed when they
    /// arrived; prediction started or stopped at once.
    pub late_ownership: u32,
    /// Local predicted spawns a server entity took over this reconcile (NETC-14). The local
    /// entity is gone; presentation moves what it attached (effects, UI) to the server's.
    pub spawns_matched: Vec<SpawnMatch>,
}

/// A local predicted spawn the server's entity under the same key replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnMatch {
    pub key: u32,
    /// The local entity, despawned.
    pub local: Entity,
    /// The server's entity, predicted from now on.
    pub server: Entity,
}

/// Totals since the client was made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PredictionStats {
    pub predicted_ticks: u64,
    pub compared: u64,
    pub rollbacks: u64,
    pub ticks_resimulated: u64,
    pub too_old: u64,
    pub ahead: u64,
    /// See [`ReconcileReport::before_history`].
    pub before_history: u64,
    /// Server states the client snapped to: `too_old` plus `ahead` (NETC-28).
    pub snaps: u64,
    /// See [`ReconcileReport::teleports`] (NETC-41).
    pub teleports: u64,
    /// See [`ReconcileReport::teleport_snaps`] (NETC-41).
    pub teleport_snaps: u64,
    /// See [`ReconcileReport::too_old_skipped`] (NETC-45).
    pub too_old_skipped: u64,
    /// Skip windows opened: the first too-old state skipped after a compare inside the history.
    pub skip_windows: u64,
    /// Of those, the ones a compare inside the history closed; the rest ended in a snap.
    pub skip_windows_recovered: u64,
    /// The longest skip window a compare closed, in predicted ticks from its first skip.
    pub longest_skip_window_ticks: u64,
    pub late_ownership: u64,
    pub resyncs: u64,
    /// Predicted spawns a server entity matched by key (NETC-14).
    pub spawns_confirmed: u64,
    /// Of those, the ones adopted in place without a rollback: the server's state matched the
    /// copy's history at its tick (NETC-16).
    pub spawns_adopted: u64,
    /// Predicted spawns no server entity matched before their tick left the window.
    pub spawns_expired: u64,
    /// Predicted despawns a server state at or after the despawn tick overruled.
    pub despawns_overruled: u64,
    /// Predicted bodies a rollback could not restore because they were gone by then (a server
    /// despawn inside the window); the other bodies were restored (NETC-24).
    pub bodies_gone: u64,
}

/// One predicted tick's history.
#[derive(Default)]
struct Slot {
    tick: Option<u64>,
    columns: ColumnSnapshot,
    bodies: PhysicsSnapshot,
    has_bodies: bool,
}

/// The sink for predicted components, on both routes: values for an entity the client predicts
/// go to the reconciler, and the rest to the world as replication would write them. Taking the
/// unowned route too keeps replication from overwriting an entity predicted ahead of the server
/// stream (an ownership change applies on the predicted timeline first).
struct PredictionSink {
    names: Vec<&'static str>,
    shared: Shared,
    stamps: Stamps,
}

impl ReplicationSink for PredictionSink {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        self.names.contains(&component.name) || component.name == NetTeleport::NAME
    }

    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>) {
        let name = value.component().name;
        if name == NetTeleport::NAME {
            let Some(stamp) = value.downcast_ref::<NetTeleport>().copied() else {
                return;
            };
            // Kept with its state's tick for the reconciler (ruling A4), as the predicted
            // values of the same state are.
            if world.get::<Predicted>(entity).is_some()
                || world.get::<PredictedDespawn>(entity).is_some()
                || world.get::<Unspawned>(entity).is_some()
            {
                let mut stamps = lock_stamps(&self.stamps);
                let slot = stamps
                    .entry(entity.to_bits())
                    .or_insert((entity, tick, stamp));
                if tick >= slot.1 {
                    *slot = (entity, tick, stamp);
                }
            }
            // The world holds the newest, as replication would write it: interpolation reads it
            // for a remote entity (NETC-26), and nothing rolls it back.
            if world.get::<NetTeleport>(entity) != Some(&stamp) {
                let _ = world.insert(entity, stamp);
            }
            return;
        }
        if let Some(k) = self.names.iter().position(|n| *n == name) {
            let mut shared = lock(&self.shared);
            // An entity waiting on its predicted despawn stays with the reconciler, which sees
            // whether the server overrules it.
            if world.get::<Predicted>(entity).is_some()
                || world.get::<PredictedDespawn>(entity).is_some()
            {
                shared[k].on_server(entity, tick, &value);
            } else {
                // A server entity waiting to replace its predicted copy is written as before,
                // and its value is kept with its tick too, for `reconcile` to compare with the
                // copy's history (NETC-16).
                if world.get::<Unspawned>(entity).is_some() {
                    shared[k].on_server(entity, tick, &value);
                }
                shared[k].insert(world, entity, tick, &value);
            }
        }
    }

    fn remove(
        &mut self,
        world: &mut World,
        entity: Entity,
        tick: u64,
        component: ComponentNetId,
        why: SinkRemoval,
    ) {
        if why == SinkRemoval::Despawned {
            crate::linger::on_despawned(world, entity, tick);
        }
        // Which component is not needed: whatever the reason, the entity's pending values go.
        let _ = component;
        for c in lock(&self.shared).iter_mut() {
            c.forget(entity);
        }
        lock_stamps(&self.stamps).remove(&entity.to_bits());
    }
}

/// The sink for interpolated components that nothing predicts (NETC-17), added after the
/// prediction sink. Its names are never predicted ones, so no component reaches both sinks.
struct InterpolationSink {
    entries: Vec<OnlyEntry>,
    /// Each accepted component's net id and its entry, from `accepts`.
    ids: Mutex<Vec<(ComponentNetId, usize)>>,
    values: Arc<std::sync::atomic::AtomicU64>,
}

impl InterpolationSink {
    fn entry(&self, id: ComponentNetId) -> Option<OnlyEntry> {
        let ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        ids.iter()
            .find(|(n, _)| *n == id)
            .map(|&(_, k)| self.entries[k])
    }
}

impl ReplicationSink for InterpolationSink {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        let Some(k) = self.entries.iter().position(|e| e.name == component.name) else {
            return false;
        };
        let mut ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        if !ids.iter().any(|(n, _)| *n == component.net_id) {
            ids.push((component.net_id, k));
        }
        true
    }

    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>) {
        if let Some(e) = self.entry(value.component().net_id) {
            (e.insert)(world, entity, tick, &value);
            self.values
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn remove(
        &mut self,
        world: &mut World,
        entity: Entity,
        tick: u64,
        component: ComponentNetId,
        why: SinkRemoval,
    ) {
        // A reroute keeps the world value; the buffer stays for the sampler, which drops it if
        // the client now predicts the entity.
        if why == SinkRemoval::Rerouted {
            return;
        }
        if why == SinkRemoval::Despawned {
            crate::linger::on_despawned(world, entity, tick);
        }
        if let Some(e) = self.entry(component) {
            (e.remove)(world, entity);
        }
    }
}

/// The client's predictor and reconciler.
pub struct PredictionClient {
    prediction: Prediction,
    shared: Shared,
    /// The teleport stamps the sink kept with their states (ruling A4).
    stamps: Stamps,
    config: PredictionConfig,
    /// The pool a world without [`SimJobs`] steps on; a world with one steps on it (NETC-56).
    fallback: Arc<JobSystem>,
    /// The modes of the pools the last held tick's and the last predicted tick's physics steps
    /// ran on (NETC-56).
    held_pool: Option<JobMode>,
    predicted_pool: Option<JobMode>,
    set: Option<RollbackSet>,
    ring: Vec<Slot>,
    /// The newest predicted tick captured.
    newest: Option<u64>,
    /// The first tick of the current unbroken history: the newest tick at the last snap, or the
    /// first tick predicted after a resync or at the start (NETC-28).
    history_from: Option<u64>,
    /// Entities whose server state was skipped as before the history, with that state's tick:
    /// their pending values are kept, and compared whole with the first state inside the
    /// history. Sorted by entity.
    carried: Vec<(Entity, u64)>,
    /// Whether a compare inside the history happened since the last snap or resync: only then is
    /// a state older than the ring skipped instead of snapped to (NETC-45).
    armed: bool,
    /// The open skip window: the newest predicted tick at its first skip, and the newest tick
    /// before which a too-old state may still be skipped (`ring_ticks` later).
    skip_window: Option<(u64, u64)>,
    /// Entities whose states were skipped as older than the ring and that have not been compared
    /// inside the history since, each with the newest tick before which its own states may still
    /// be skipped: `ring_ticks` after its first skip. The bound is per entity, so another
    /// entity's compares, which close the client's window, cannot keep one entity skipping for
    /// ever (NETC-45 review, C1). Sorted by entity.
    skipping: Vec<(Entity, u64)>,
    /// Each predicted entity's [`NetTeleport`] as last accepted: the stamp of the last state
    /// applied (compared or snapped to), never of one skipped. The first one seen is a baseline
    /// (NETC-41, rulings A4 and A5). Sorted by entity.
    teleport_seen: Vec<(Entity, NetTeleport)>,
    /// Whether the last reconcile snapped, and the newest tick of the last snap warning: one
    /// warning a streak of snapping reconciles, at most one a `tick_hz` predicted ticks.
    snapping: bool,
    snap_warned: Option<u64>,
    /// Pending ownership changes seen, by NetEntity bits: their `at_tick`.
    seen: BTreeMap<u32, u64>,
    /// The NetEntities mapped at the last update, sorted.
    mapped: Vec<u32>,
    late: u32,
    stats: PredictionStats,
    /// The bodies of a history slot that still exist, for a restore (NETC-24); kept so a
    /// rollback allocates nothing once it has grown.
    present: PhysicsSnapshot,
    last: ReconcileReport,
    /// Before a rollback, for the visual error.
    before: ColumnSnapshot,
    bodies: Vec<BodyHandle>,
    /// The bodies held out of this tick's step, sorted.
    fresh: Vec<BodyHandle>,
    /// The predicted entities holding a `RigidBody` before and after this tick's systems.
    bodied_before: Vec<Entity>,
    bodied_now: Vec<Entity>,
    /// The entities holding a `BodyAt`, reused tick to tick.
    body_at: Vec<(Entity, BodyAt)>,
    entities: Vec<Entity>,
    /// Whether the debug check of two pose-carrying components on one entity has warned.
    warned_two_poses: std::sync::atomic::AtomicBool,
    /// Values the interpolation sink has taken (NETC-17).
    only_values: Arc<std::sync::atomic::AtomicU64>,
    /// The press poses' offsets as sampled, reused (NETC-18).
    press_scratch: Vec<(Entity, VisualOffset)>,
    /// While a tick is predicted at a press view: each posed entity and the `VisualOffset` it
    /// had, put back by [`Self::end_press_view`]. Reused.
    press_saved: Vec<(Entity, VisualOffset)>,
    /// The server states the last reconcile compared, as a capture's list section (NETC-08),
    /// allocated once, and how much of it is in use: until a capture takes it.
    server_states: Vec<u8>,
    server_states_len: usize,
    /// How long a predicted spawn waits for its server entity, in ticks heard past its key:
    /// the history ring, or one resend past the round trip when that is longer (NETC-48). Set
    /// from the connection's link stats by [`Self::note_link`].
    spawn_wait: u64,
    /// Test seam (NETC-44, H10): entities whose next compared state goes down the too-old
    /// branch, as a state older than the history would. Only with `test-net`.
    #[cfg(feature = "test-net")]
    forced_too_old: Vec<Entity>,
    /// Test seam (NETC-45 review, C1): entities whose server states reconcile reads as this
    /// many ticks older than they are. Only with `test-net`.
    #[cfg(feature = "test-net")]
    lagged: Vec<(Entity, u64)>,
}

impl std::fmt::Debug for PredictionClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PredictionClient")
            .field("prediction", &self.prediction)
            .field("config", &self.config)
            .field("newest", &self.newest)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl PredictionClient {
    /// Takes the registered components out of `prediction` for the sink.
    pub fn new(mut prediction: Prediction, config: PredictionConfig) -> Self {
        let shared: Shared = Arc::new(Mutex::new(std::mem::take(&mut prediction.components)));
        let ring = (0..config.ring_ticks()).map(|_| Slot::default()).collect();
        Self {
            prediction,
            shared,
            stamps: Stamps::default(),
            config,
            fallback: Arc::new(JobSystem::new(0)),
            held_pool: None,
            predicted_pool: None,
            set: None,
            ring,
            newest: None,
            history_from: None,
            carried: Vec::new(),
            armed: false,
            skip_window: None,
            skipping: Vec::new(),
            teleport_seen: Vec::new(),
            snapping: false,
            snap_warned: None,
            seen: BTreeMap::new(),
            mapped: Vec::new(),
            late: 0,
            stats: PredictionStats::default(),
            present: PhysicsSnapshot::default(),
            last: ReconcileReport::default(),
            before: ColumnSnapshot::new(),
            bodies: Vec::new(),
            fresh: Vec::new(),
            bodied_before: Vec::new(),
            bodied_now: Vec::new(),
            body_at: Vec::new(),
            entities: Vec::new(),
            warned_two_poses: std::sync::atomic::AtomicBool::new(false),
            only_values: Arc::default(),
            press_scratch: Vec::new(),
            press_saved: Vec::new(),
            server_states: vec![0; crate::capture::CAPTURE_TICK_BYTES],
            server_states_len: 0,
            spawn_wait: 0,
            #[cfg(feature = "test-net")]
            forced_too_old: Vec::new(),
            #[cfg(feature = "test-net")]
            lagged: Vec::new(),
        }
    }

    /// Test seam (NETC-44, H10; `test-net` only): the next server state of `entity` that a
    /// reconcile compares is used as one older than the history is: the server's value written
    /// in (`write_server`), counted `too_old`, and no re-simulation. A deterministic stand-in for
    /// a client whose history ran ahead of its newest state.
    #[cfg(feature = "test-net")]
    pub fn force_too_old(&mut self, entity: Entity) {
        if !self.forced_too_old.contains(&entity) {
            self.forced_too_old.push(entity);
        }
    }

    /// Whether `entity`'s state this reconcile is forced down the too-old branch, once.
    #[cfg(feature = "test-net")]
    fn take_forced_too_old(&mut self, entity: Entity) -> bool {
        let before = self.forced_too_old.len();
        self.forced_too_old.retain(|e| *e != entity);
        self.forced_too_old.len() != before
    }

    #[cfg(not(feature = "test-net"))]
    fn take_forced_too_old(&mut self, _entity: Entity) -> bool {
        false
    }

    /// Whether `entity`'s next compared state is forced down the too-old branch, without taking
    /// it.
    #[cfg(feature = "test-net")]
    fn is_forced_too_old(&self, entity: Entity) -> bool {
        self.forced_too_old.contains(&entity)
    }

    #[cfg(not(feature = "test-net"))]
    fn is_forced_too_old(&self, _entity: Entity) -> bool {
        false
    }

    /// Test seam (NETC-45 review, C1; `test-net` only): until called again with 0, reconcile
    /// reads each server state of `entity` as `ticks` older than it is, as if that entity's
    /// states alone arrived late. A deterministic stand-in for one predicted entity whose
    /// states stay older than the ring while another's arrive in time.
    #[cfg(feature = "test-net")]
    pub fn lag_states(&mut self, entity: Entity, ticks: u64) {
        self.lagged.retain(|(e, _)| *e != entity);
        if ticks > 0 {
            self.lagged.push((entity, ticks));
        }
    }

    /// How many ticks older than it is `entity`'s state is read (`lag_states`).
    #[cfg(feature = "test-net")]
    fn state_lag(&self, entity: Entity) -> u64 {
        self.lagged
            .iter()
            .find(|(e, _)| *e == entity)
            .map_or(0, |(_, t)| *t)
    }

    #[cfg(not(feature = "test-net"))]
    fn state_lag(&self, _entity: Entity) -> u64 {
        0
    }

    /// `entity`'s place in `skipping`.
    fn skipping_at(&self, entity: Entity) -> Result<usize, usize> {
        self.skipping
            .binary_search_by_key(&entity.to_bits(), |s| s.0.to_bits())
    }

    /// `entity` was compared inside the history or snapped: its skip bound ends.
    fn stop_skipping(&mut self, entity: Entity) {
        if let Ok(k) = self.skipping_at(entity) {
            self.skipping.remove(k);
        }
    }

    /// Adds the sink that takes predicted components' server values, then, when any are
    /// registered, the one that takes interpolated components nothing predicts (NETC-17); before
    /// the client's first `receive`, and before any other sink that accepts them.
    pub fn install(&self, client: &mut ReplicationClient) -> Result<(), ReplicationError> {
        // `Prediction` keeps the two lists apart; a name in both would reach only the first sink.
        debug_assert!(
            self.prediction
                .only
                .iter()
                .all(|o| !self.prediction.names.contains(&o.name)),
            "a component is registered both predicted and interpolated-only"
        );
        client.add_sink(Box::new(PredictionSink {
            names: self.prediction.names.clone(),
            shared: Arc::clone(&self.shared),
            stamps: Arc::clone(&self.stamps),
        }))?;
        // On the final lists, whatever order the game registered in: a predicted name never goes
        // to the interpolation sink.
        let entries: Vec<OnlyEntry> = self
            .prediction
            .only
            .iter()
            .filter(|o| !self.prediction.names.contains(&o.name))
            .copied()
            .collect();
        if !entries.is_empty() {
            client.add_sink(Box::new(InterpolationSink {
                entries,
                ids: Mutex::new(Vec::new()),
                values: Arc::clone(&self.only_values),
            }))?;
        }
        Ok(())
    }

    /// Values of interpolated components nothing predicts that the interpolation sink has taken
    /// (NETC-17).
    pub fn interpolated_only_values(&self) -> u64 {
        self.only_values.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The job mode of the pool the last predicted tick's physics step ran on, first time or
    /// re-simulated: the world's [`SimJobs`] pool when it has one (NETC-56). `None` before the
    /// first.
    pub fn predicted_pool_mode(&self) -> Option<JobMode> {
        self.predicted_pool
    }

    /// The job mode of the pool the last held tick's physics step ran on, as
    /// [`Self::predicted_pool_mode`] (NETC-56).
    pub fn held_pool_mode(&self) -> Option<JobMode> {
        self.held_pool
    }

    /// The held tick's physics step (the client plugin's `PredictedStep::Hold`), on the same pool
    /// as a re-simulated tick's (NETC-56).
    pub(crate) fn step_held(
        &mut self,
        world: &mut World,
        dt: f64,
    ) -> Option<Result<(), euc_physics::PhysicsError>> {
        let pool = step_pool(world, &self.fallback);
        let physics = world.resource_mut::<PhysicsWorld>()?;
        self.held_pool = Some(pool.mode());
        Some(physics.step_subset(&pool, dt, &[]))
    }

    pub fn stats(&self) -> &PredictionStats {
        &self.stats
    }

    /// What leading remote proxies has done (NETC-42).
    pub fn proxy_lead_stats(&self) -> crate::ProxyLeadStats {
        self.prediction.proxy_lead_stats()
    }

    /// The poses the last predicted physics step led remote proxies to (NETC-42).
    pub fn last_leads(&self) -> &[(Entity, u64, (euc_math::WorldPos, euc_math::Quat))] {
        self.prediction.last_leads()
    }

    /// What the newest `reconcile` did.
    pub fn last_report(&self) -> &ReconcileReport {
        &self.last
    }

    pub fn config(&self) -> &PredictionConfig {
        &self.config
    }

    /// The history's value of `T` for `entity` at predicted tick `tick`, while the ring holds it.
    pub fn predicted_at<T: PredictedComponent>(&self, entity: Entity, tick: u64) -> Option<T> {
        self.slot(tick)?.columns.get::<T>(entity).copied()
    }

    /// The newest predicted tick.
    pub fn newest_tick(&self) -> Option<u64> {
        self.newest
    }

    /// The first tick of the current unbroken history (NETC-28): server states inside the
    /// window from before it are skipped.
    pub fn history_from(&self) -> Option<u64> {
        self.history_from
    }

    /// The open skip window (NETC-45): the newest predicted tick at its first skip, and the
    /// newest tick before which a state older than the ring may still be skipped.
    pub fn skip_window(&self) -> Option<(u64, u64)> {
        self.skip_window
    }

    /// Entities whose skipped server values are kept for the first state inside the history
    /// (NETC-28).
    pub fn kept_entities(&self) -> usize {
        self.carried.len()
    }

    /// One frame of interpolation (NETC-05): the world's [`InterpolationClock`] steps its delay
    /// by the frame's real time `frame_dt_s` and works out render time, then each interpolated
    /// component samples its remote entities' buffers there into their `VisualOffset`. An
    /// entity the client predicts now loses its buffer, and the offset it was drawn with becomes
    /// its smoothing offset. Nothing without a clock, or before the first server tick.
    pub fn interpolate(&mut self, world: &mut World, frame_dt_s: f64) {
        let Some(clock) = world.resource_mut::<InterpolationClock>() else {
            return;
        };
        clock.advance(frame_dt_s);
        let (Some(render_tick), caps, delay_ticks) = (
            clock.render_tick(),
            clock.extrapolate_caps(),
            clock.delay_ticks(),
        ) else {
            return;
        };
        // What a press handled before the next `Extract` sees (NETC-18).
        if let Some(presses) = world.resource_mut::<PressViews>() {
            presses.set_drawn(render_tick);
        }
        let mut frame = SampleFrame::default();
        for (_, sampler) in &mut self.prediction.samplers {
            sampler.run(
                world,
                render_tick,
                delay_ticks,
                caps,
                &self.config.smoothing,
                &mut frame,
            );
        }
        crate::linger::end_due(world, render_tick);
        if let Some(clock) = world.resource_mut::<InterpolationClock>() {
            frame.starved = frame.primed && clock.starved();
            clock.record(&frame);
        }
    }

    /// Poses every drawn remote entity at `render_tick` for the tick about to be predicted (a
    /// press's view, NETC-18): each one's `VisualOffset` becomes the offset the sampler would draw
    /// it with then, so the drawn trace and aim read the poses on screen at the press. Undone by
    /// [`Self::end_press_view`], which the client plugin calls straight after the tick's
    /// prediction; a re-simulation runs later, from `reconcile`, after the next `Extract` has
    /// drawn every entity afresh, and never makes the drawn trace (that is a first prediction's).
    /// Allocates nothing once warm.
    pub fn begin_press_view(&mut self, world: &mut World, render_tick: f64) {
        self.end_press_view(world);
        let Some((caps, delay_ticks)) = world
            .resource::<InterpolationClock>()
            .map(|c| (c.extrapolate_caps(), c.delay_ticks()))
        else {
            return;
        };
        self.press_scratch.clear();
        for (_, sampler) in &mut self.prediction.samplers {
            sampler.offsets_at(
                world,
                render_tick,
                delay_ticks,
                caps,
                &mut self.press_scratch,
            );
        }
        for &(e, offset) in &self.press_scratch {
            if let Some(v) = world.get_mut::<VisualOffset>(e) {
                self.press_saved.push((e, *v));
                *v = offset;
            }
        }
    }

    /// Puts back the offsets [`Self::begin_press_view`] replaced.
    pub fn end_press_view(&mut self, world: &mut World) {
        for (e, saved) in self.press_saved.drain(..) {
            if let Some(v) = world.get_mut::<VisualOffset>(e) {
                *v = saved;
            }
        }
    }

    /// The highest interpolation delay ceiling that keeps every type's `delay × multiplier`
    /// within the history and its buffer at a state a tick (NETC-46): a live
    /// `netcode.interp_delay_max_ms` is held to it.
    pub(crate) fn delay_ceiling_ms(&self) -> f32 {
        let history = self.config.max_rewind_ms as f32 / self.prediction.max_delay_multiplier();
        self.prediction
            .buffer_ceiling_ms(self.config.tick_hz)
            .map_or(history, |b| b.min(history))
    }

    /// Entities posed at a press view now (0 outside a tick's prediction).
    pub fn press_posed(&self) -> usize {
        self.press_saved.len()
    }

    /// One kernel tick of clock sync's [`PredictedStep`]: predict the tick, drop the history and
    /// ask for full owned state first on a resync, or nothing on a hold.
    pub fn advance(
        &mut self,
        world: &mut World,
        client: &mut ReplicationClient,
        step: PredictedStep,
        input: Option<&InputFrame>,
    ) {
        match step {
            PredictedStep::Step { tick } => self.predict(world, client, tick, input),
            PredictedStep::Resync { tick } => {
                self.resync(world, client);
                self.predict(world, client, tick, input);
            }
            PredictedStep::Hold => {}
        }
    }

    /// Drops the history and the pending server values, and asks the server for the full state
    /// of every owned entity.
    pub fn resync(&mut self, world: &mut World, client: &mut ReplicationClient) {
        for slot in &mut self.ring {
            slot.tick = None;
        }
        self.newest = None;
        // The history starts again at the next predicted tick.
        self.history_from = None;
        self.carried.clear();
        // Nothing compared inside the new history yet: a state older than the ring snaps.
        self.armed = false;
        self.skip_window = None;
        self.skipping.clear();
        for c in lock(&self.shared).iter_mut() {
            c.clear();
        }
        // A resync's first stamps are baselines (ruling A5).
        lock_stamps(&self.stamps).clear();
        self.teleport_seen.clear();
        let owned: Vec<NetEntity> = holding::<Predicted>(world)
            .into_iter()
            .filter_map(|e| client.map().net(e))
            .collect();
        client.request_full_state(&owned);
        crate::clear_afterimages(world);
        self.stats.resyncs += 1;
    }

    /// Predicts `tick` (newer than the last): updates which entities are predicted on the
    /// predicted timeline, runs the systems, steps the predicted bodies and records the tick.
    pub fn predict(
        &mut self,
        world: &mut World,
        client: &ReplicationClient,
        tick: u64,
        input: Option<&InputFrame>,
    ) {
        self.update_predicted(world, client, tick);
        self.expire_spawns(world, client, tick);
        self.run_tick(world, tick, input, true);
        self.capture(world, tick);
        if self.newest.is_none() {
            // The first tick predicted, or the first after a resync: the history starts here.
            self.history_from = Some(tick);
        }
        self.newest = Some(tick);
        self.stats.predicted_ticks += 1;
    }

    /// `Predicted` follows ownership on the predicted timeline: a change applies when the
    /// predicted tick reaches its `at_tick`, ahead of the proxy's `Owner`, which switches when
    /// the server stream gets there. A change that arrives with its `at_tick` already passed
    /// applies at once and is counted late.
    fn update_predicted(&mut self, world: &mut World, client: &ReplicationClient, tick: u64) {
        let mut live: Vec<u32> = Vec::new();
        let mut mapped: Vec<u32> = Vec::new();
        // Keys of local predicted spawns: an owned server entity under one waits, out of
        // prediction, for `reconcile` to put it in the copy's place, so the two are never
        // predicted (and drawn, and playing effects) together.
        let mut local_keys: Vec<u32> = spawn::with::<PredictedSpawn>(world)
            .into_iter()
            .map(|(_, s)| s.key)
            .collect();
        local_keys.sort_unstable();
        for (net, entity) in client.map().iter() {
            let Some(state) = client.ownership(net) else {
                continue;
            };
            mapped.push(net.to_bits());
            // An entity waiting on its predicted despawn is still the client's: it left only the
            // prediction queries.
            if world.get::<PredictedDespawn>(entity).is_some() {
                continue;
            }
            let held = world.get::<Unspawned>(entity).is_some();
            let has = world.get::<Predicted>(entity).is_some() || held;
            let waits = world
                .get::<SpawnKey>(entity)
                .is_some_and(|k| local_keys.binary_search(&k.key).is_ok());
            let ready = self.prediction.is_ready(world, entity);
            let owned = match state.pending {
                Some((owned, at)) => {
                    live.push(net.to_bits());
                    if self.seen.insert(net.to_bits(), at) != Some(at) && at < tick {
                        self.late += 1;
                    }
                    if at <= tick {
                        owned
                    } else {
                        state.owned
                    }
                }
                None => {
                    // A change with no notice ahead of it (a raw `Owner` write, or a notice that
                    // came with the state that applied it) on an entity already known.
                    if state.owned != has
                        && ready
                        && self.mapped.binary_search(&net.to_bits()).is_ok()
                    {
                        self.late += 1;
                    }
                    state.owned
                }
            };
            let owned = owned && ready;
            if owned && !has && waits {
                let _ = world.insert(entity, Unspawned);
            } else if owned && held && !waits {
                // Its local copy went before a match: predict it from the server's state.
                let _ = world.remove::<Unspawned>(entity);
                let _ = world.insert(entity, Predicted);
            } else if owned && !has {
                let _ = world.insert(entity, Predicted);
                // Only an entity whose own pose is smoothed gets an offset; the rest are drawn
                // with their smoothed ancestor (NETC-15).
                if lock(&self.shared)
                    .iter()
                    .any(|c| c.carries_pose(world, entity))
                {
                    crate::smooth::attach_offsets(world, entity, &self.config.smoothing);
                }
            } else if !owned && has {
                let _ = world.remove::<Predicted>(entity);
                let _ = world.remove::<Unspawned>(entity);
                // A remote entity is drawn in the past by interpolation (NETC-05), never
                // between ticks as well (REND-17).
                euc_physics::PreviousTransform::exclude(world, entity);
                // An interpolated entity is drawn from where it was last drawn, and eases to its
                // interpolated pose from its first sample (NETC-05). Until then it keeps the
                // drawn offset it had, without the decay.
                if !self.prediction.samplers.is_empty()
                    && self.config.smoothing.half_life_ms > 0
                    && world.get::<NoVisualSmoothing>(entity).is_none()
                    && let Some(wt) = world.get::<WorldTransform>(entity)
                {
                    let drawn = wt.drawn(world.get::<VisualOffset>(entity));
                    let _ = world.insert(entity, HandBack { drawn });
                    let _ = world.remove::<NetVisualOffset>(entity);
                } else {
                    crate::smooth::detach_offsets(world, entity);
                }
                let mut seeded = 0;
                for c in lock(&self.shared).iter_mut() {
                    // Its buffer starts from the server's last states (NETC-46).
                    seeded += c.seed(world, entity) as u64;
                    c.release(entity);
                }
                if let Some(clock) = world.resource_mut::<InterpolationClock>() {
                    clock.note_seeded(seeded);
                }
            }
        }
        live.sort_unstable();
        self.seen.retain(|net, _| live.binary_search(net).is_ok());
        mapped.sort_unstable();
        self.mapped = mapped;
    }

    /// Sizes a predicted spawn's wait from the server connection's link (NETC-48): one
    /// resend past the round trip, `rto + srtt`, in ticks. The history ring is the minimum:
    /// the wait is never shorter. It stays bounded, so a spawn that never comes still goes:
    /// `rto + srtt` is capped at `SPAWN_WAIT_MAX_MS`, so the wait is at most the larger of
    /// the ring and that cap in ticks. Before the first round-trip sample (`rto_ms == 0`), the
    /// ring alone. The `Spawn` is resent by the server, but the client's own RTO and round trip
    /// toward the server stand in for the server's: the two ends share one path, and each end
    /// sees the same round trip.
    pub fn note_link(&mut self, stats: &euc_transport::TransportStats) {
        let ms = if stats.rto_ms > 0.0 {
            f64::from(stats.rto_ms + stats.srtt_ms).min(SPAWN_WAIT_MAX_MS as f64)
        } else {
            0.0
        };
        self.spawn_wait = (ms * f64::from(self.config.tick_hz.max(1)) / 1000.0).ceil() as u64;
    }

    /// The ticks a predicted spawn waits for its server entity, heard past its key (NETC-48).
    pub fn spawn_wait_ticks(&self) -> u64 {
        self.spawn_wait.max(self.ring.len() as u64)
    }

    /// Predicted spawns, local predicted despawns and matched keys whose tick has left the
    /// window at `tick` go.
    fn expire_spawns(&mut self, world: &mut World, client: &ReplicationClient, tick: u64) {
        let window = self.ring.len() as u64;
        let gone = |t: u64| t + window <= tick;
        // A predicted spawn waits for the server's entity until the server has been heard a
        // wait past its tick (NETC-07): at any round trip it outlives the time its entity takes
        // to arrive, which is at least the round trip. The wait covers one reliable resend
        // (NETC-48), so a lost first send does not make the player see it pop. Before anything
        // is heard, the window.
        let heard = client.server_tick();
        let wait = self.spawn_wait_ticks();
        let spawn_gone = |t: u64| match heard {
            Some(h) => t + wait <= h,
            None => gone(t),
        };
        for (e, s) in spawn::with::<PredictedSpawn>(world) {
            if spawn_gone(s.tick) {
                let _ = world.despawn(e);
                self.stats.spawns_expired += 1;
            }
        }
        for (e, d) in spawn::with::<PredictedDespawn>(world) {
            // A replicated entity waits for the server's despawn or a state that overrules it.
            if gone(d.tick) && client.map().net(e).is_none() {
                let _ = world.despawn(e);
            }
        }
        if let Some(ledger) = world.resource_mut::<spawn::SpawnLedger>() {
            ledger.confirmed.retain(|_, t| !gone(*t));
        }
    }

    /// Before restoring `from`: predicted spawns after it, local or matched server entities,
    /// leave prediction (`Unspawned`) until re-simulation spawns them again under their keys,
    /// and despawns after it are undone.
    fn rewind_spawns(world: &mut World, from: u64) {
        for (e, s) in spawn::with::<PredictedSpawn>(world) {
            if s.tick > from && world.get::<Predicted>(e).is_some() {
                let _ = world.remove::<Predicted>(e);
                let _ = world.insert(e, Unspawned);
            }
        }
        for (e, d) in spawn::with::<PredictedDespawn>(world) {
            if d.tick > from {
                let _ = world.remove::<PredictedDespawn>(e);
                let _ = world.insert(e, Predicted);
            }
        }
        let later: Vec<u32> = world
            .resource::<spawn::SpawnLedger>()
            .map(|l| {
                l.confirmed
                    .iter()
                    .filter(|(_, t)| **t > from)
                    .map(|(k, _)| *k)
                    .collect()
            })
            .unwrap_or_default();
        for key in later {
            if let Some(e) = spawn::server_entity(world, key)
                && world.get::<Predicted>(e).is_some()
            {
                let _ = world.remove::<Predicted>(e);
                let _ = world.insert(e, Unspawned);
            }
        }
    }

    /// After re-simulation: a local spawn it did not spawn again goes; a matched server entity
    /// it did not spawn again is predicted on from the server's state.
    fn finish_spawns(world: &mut World) {
        for (e, _) in spawn::with::<Unspawned>(world) {
            if world.get::<PredictedSpawn>(e).is_some() {
                let _ = world.despawn(e);
            } else {
                let _ = world.remove::<Unspawned>(e);
                let _ = world.insert(e, Predicted);
            }
        }
    }

    /// Local predicted spawns whose server entity has arrived owned, with the tick each was
    /// spawned at; their keys go in the ledger. A server entity with no state since it arrived
    /// waits for one, so it can be compared with the copy's history (NETC-16), while the copy
    /// stays in the window past `newest`'s next tick.
    fn matched_spawns(
        &mut self,
        world: &mut World,
        newest: u64,
        report: &mut ReconcileReport,
    ) -> Vec<(Entity, Entity, u64)> {
        let copies = spawn::with::<PredictedSpawn>(world);
        if copies.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (proxy, key) in spawn::with::<SpawnKey>(world) {
            if (world.get::<Predicted>(proxy).is_none() && world.get::<Unspawned>(proxy).is_none())
                || world.get::<PredictedSpawn>(proxy).is_some()
            {
                continue;
            }
            if let Some((copy, s)) = copies.iter().find(|(_, s)| s.key == key.key) {
                let stays = s.tick + self.ring.len() as u64 > newest + 1;
                if stays
                    && !lock(&self.shared)
                        .iter()
                        .any(|c| c.pending_tick(proxy).is_some())
                {
                    continue;
                }
                spawn::ledger(world).confirmed.insert(key.key, s.tick);
                self.stats.spawns_confirmed += 1;
                report.spawns_matched.push(SpawnMatch {
                    key: key.key,
                    local: *copy,
                    server: proxy,
                });
                out.push((*copy, proxy, s.tick));
            }
        }
        out
    }

    /// Puts a matched server entity in its local copy's place without re-simulating: it takes
    /// the copy's predicted components, the local components `Prediction::carry` names and the
    /// copy's history in the ring, and the copy goes. No handle to the copy survives.
    fn adopt(&mut self, world: &mut World, copy: Entity, proxy: Entity) {
        for c in lock(&self.shared).iter() {
            c.copy(world, copy, proxy);
        }
        Self::hand_over(world, copy, proxy);
        for (_, carry) in &self.prediction.carried {
            carry(world, copy, proxy);
        }
        for slot in &mut self.ring {
            if slot.tick.is_some() {
                slot.columns.rebind(copy, proxy);
            }
        }
        let _ = world.despawn(copy);
        let _ = world.remove::<Unspawned>(proxy);
        let _ = world.insert(proxy, Predicted);
    }

    /// What presentation attached to a predicted spawn's copy goes to the server's entity that
    /// replaces it, before the copy is despawned (which would take its children with it): its
    /// children, re-parented, its visual offsets, which netcode owns, and its previous pose for
    /// tick interpolation, so the drawn pose does not jump.
    fn hand_over(world: &mut World, copy: Entity, proxy: Entity) {
        Self::move_body(world, copy, proxy);
        if let Some(children) = world.get::<Children>(copy).map(|c| c.0.clone()) {
            for child in children {
                let _ = world.insert(child, ChildOf(proxy));
            }
        }
        if let Some(offset) = world.get::<NetVisualOffset>(copy).copied() {
            let _ = world.insert(proxy, offset);
        }
        if let Some(offset) = world.get::<VisualOffset>(copy).copied() {
            let _ = world.insert(proxy, offset);
        }
        // The pose it is drawn from between ticks goes with it as well (REND-17).
        euc_physics::PreviousTransform::hand_over(world, copy, proxy);
    }

    /// Whether a matched server entity's newest state equals its copy's history at that state's
    /// tick (NETC-16): `Some((tick, true))` to adopt it in place, `Some((tick, false))` for a
    /// mismatch to correct, `None` when nothing can be compared (no state with a tick yet, a tick
    /// outside the history, or a server entity with a body of its own).
    fn compare_spawn(
        &self,
        world: &World,
        copy: Entity,
        proxy: Entity,
        oldest: u64,
        newest: u64,
    ) -> Option<(u64, bool)> {
        // The copy's body goes to the server's entity with the copy's history (`move_body`). A
        // server entity that already has a body of its own cannot take it.
        if let Some(physics) = world.resource::<PhysicsWorld>()
            && physics.body_of(proxy).is_some()
        {
            return None;
        }
        let shared = lock(&self.shared);
        let t = shared.iter().filter_map(|c| c.pending_tick(proxy)).max()?;
        if t < oldest || t > newest {
            return None;
        }
        let slot = self.slot(t)?;
        // Every predicted component the copy holds is compared, or none is trusted: one the
        // server did not send at `t` could differ and, never sent again, stay wrong.
        let (mut matched, mut unsent) = (false, false);
        for c in shared.iter() {
            match c.compare_copy(proxy, copy, t, &slot.columns) {
                CopyCompare::Differs => return Some((t, false)),
                CopyCompare::Unsent => unsent = true,
                CopyCompare::Matches => matched = true,
                CopyCompare::Absent => {}
            }
        }
        (matched && !unsent).then_some((t, true))
    }

    /// The predicted entities holding a `RigidBody`, sorted, into `out`.
    fn bodied(world: &mut World, out: &mut Vec<Entity>) {
        out.clear();
        out.extend(
            world
                .query_filtered::<(Entity, &RigidBody), With<Predicted>>()
                .iter(world)
                .map(|(e, _)| e),
        );
        out.sort_unstable_by_key(|e| e.to_bits());
    }

    /// The first-step rule (NETC-22), with the server's reach: a dynamic body the prediction
    /// systems added this tick, by spawning an entity under a key or by giving a predicted
    /// entity a `RigidBody`, is made now, where the server's `physics.sync_in` makes it, and
    /// held out of this tick's step (`PhysicsWorld::hold_body`: nothing collides with it), so
    /// the systems after the step see it at its spawn pose, at rest. The entity keeps the tick
    /// in `BodyAt`. When a re-simulation reaches that tick again the body is still here: it is
    /// put back at the entity's `WorldTransform`, at rest and awake, as a new one is made, and
    /// held. Before that tick, and while a rollback has the entity `Unspawned`, the body is
    /// held too. `self.fresh` is left holding the bodies held this tick, sorted.
    fn spawn_bodies(&mut self, world: &mut World, tick: u64) {
        self.fresh.clear();
        // Which entities got their body this tick.
        let mut now = std::mem::take(&mut self.bodied_now);
        Self::bodied(world, &mut now);
        for &e in &now {
            if self
                .bodied_before
                .binary_search_by_key(&e.to_bits(), |b| b.to_bits())
                .is_err()
            {
                let _ = world.insert(e, BodyAt { tick });
            }
        }
        self.bodied_now = now;
        let mut spawned = world
            .resource_mut::<spawn::SpawnLedger>()
            .map(|l| std::mem::take(&mut l.spawned_now))
            .unwrap_or_default();
        for &e in &spawned {
            if world.get::<RigidBody>(e).is_some() {
                let _ = world.insert(e, BodyAt { tick });
            }
        }
        spawned.clear();
        if let Some(ledger) = world.resource_mut::<spawn::SpawnLedger>() {
            ledger.spawned_now = spawned;
        }
        let mut marked = std::mem::take(&mut self.body_at);
        marked.clear();
        marked.extend(
            world
                .query::<(Entity, &BodyAt)>()
                .iter(world)
                .map(|(e, at)| (e, *at)),
        );
        marked.sort_unstable_by_key(|(e, _)| e.to_bits());
        let window = self.ring.len() as u64;
        for &(e, at) in &marked {
            // Past the history window no re-simulation can reach the tick again.
            if at.tick + window < tick {
                let _ = world.remove::<BodyAt>(e);
                continue;
            }
            let had = world.resource::<PhysicsWorld>().and_then(|p| p.body_of(e));
            let waiting = at.tick > tick || world.get::<Unspawned>(e).is_some();
            let body = if waiting {
                had
            } else if at.tick == tick {
                euc_physics::sync_in_entity(world, e)
            } else {
                None
            };
            let Some(body) = body else { continue };
            let to = world.get::<WorldTransform>(e).copied();
            let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
                continue;
            };
            if physics.body_kind(body) != Some(BodyKind::Dynamic) {
                continue;
            }
            if !waiting
                && had.is_some()
                && let Some(to) = to
            {
                let moved = physics
                    .teleport_body(body, to.position, to.rotation)
                    .and_then(|()| {
                        physics.set_velocity(body, euc_math::Vec3::ZERO, euc_math::Vec3::ZERO)
                    })
                    .and_then(|()| physics.wake_up(body));
                if let Err(e) = moved {
                    tracing::warn!("netcode: could not reset a spawned body: {e}");
                }
            }
            physics.hold_body(body);
            self.fresh.push(body);
        }
        self.body_at = marked;
        self.fresh.sort_unstable();
    }

    /// The copy's body, with its history, goes to the server's entity that takes its place
    /// (NETC-22), with the components physics' sync reads, so the sync keeps the body as it is.
    fn move_body(world: &mut World, copy: Entity, proxy: Entity) {
        let free = world
            .resource::<PhysicsWorld>()
            .is_some_and(|p| p.body_of(copy).is_some() && p.body_of(proxy).is_none());
        if !free {
            return;
        }
        if let Some(c) = world.get::<RigidBody>(copy).copied() {
            let _ = world.insert(proxy, c);
        }
        if let Some(c) = world.get::<Collider>(copy).cloned() {
            let _ = world.insert(proxy, c);
        }
        if let Some(c) = world.get::<WorldTransform>(copy).copied() {
            let _ = world.insert(proxy, c);
        }
        if let Some(c) = world.get::<BodyAt>(copy).copied() {
            let _ = world.insert(proxy, c);
        }
        let rigid = world.get::<RigidBody>(proxy).copied();
        let shape = world.get::<Collider>(proxy).cloned();
        if let Some(physics) = world.resource_mut::<PhysicsWorld>()
            && let Err(e) = physics.rebind_entity(copy, proxy, rigid.as_ref(), shape.as_ref())
        {
            tracing::warn!("netcode: could not move a predicted spawn's body: {e}");
        }
    }

    fn predicted_bodies(&mut self, world: &mut World) {
        self.bodies.clear();
        let predicted = holding::<Predicted>(world);
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return;
        };
        for e in predicted {
            if let Some(b) = physics.body_of(e)
                && physics.body_kind(b) == Some(BodyKind::Dynamic)
            {
                self.bodies.push(b);
            }
        }
        self.bodies.sort_unstable();
    }

    fn run_tick(&mut self, world: &mut World, tick: u64, input: Option<&InputFrame>, first: bool) {
        let cx = PredictionContext {
            tick,
            first_time_predicted: first,
            inputs: Inputs::Client(input),
        };
        if let Some(ledger) = world.resource_mut::<spawn::SpawnLedger>() {
            ledger.spawned_now.clear();
        }
        let mut before = std::mem::take(&mut self.bodied_before);
        Self::bodied(world, &mut before);
        self.bodied_before = before;
        self.prediction.run_before(world, &cx);
        self.spawn_bodies(world, tick);
        self.predicted_bodies(world);
        let fresh = &self.fresh;
        self.bodies.retain(|b| fresh.binary_search(b).is_err());
        let dt = 1.0 / f64::from(self.config.tick_hz.max(1));
        let pool = step_pool(world, &self.fallback);
        self.prediction.lead_forward(world, tick);
        if let Some(mut physics) = world.remove_resource::<PhysicsWorld>() {
            self.predicted_pool = Some(pool.mode());
            if let Err(e) = physics.step_subset(&pool, dt, &self.bodies) {
                tracing::warn!("netcode: a predicted physics step failed: {e}");
            }
            world.insert_resource(physics);
        }
        self.prediction.lead_back(world);
        self.prediction.run_after(world, &cx);
    }

    fn bind(&mut self, world: &mut World) -> Option<&RollbackSet> {
        if self.set.is_none() {
            world.register_component::<Predicted>("euc_netcode::Predicted", false);
            let mut builder = RollbackSet::builder().scope::<Predicted>();
            for c in lock(&self.shared).iter() {
                builder = c.add_to(builder);
            }
            match builder.bind(world) {
                Ok(set) => self.set = Some(set),
                Err(e) => {
                    tracing::warn!("netcode: prediction history unavailable: {e}");
                    return None;
                }
            }
        }
        self.set.as_ref()
    }

    fn slot_index(&self, tick: u64) -> usize {
        (tick % self.ring.len() as u64) as usize
    }

    fn capture(&mut self, world: &mut World, tick: u64) {
        if self.bind(world).is_none() {
            return;
        }
        self.predicted_bodies(world);
        let k = self.slot_index(tick);
        let set = self.set.as_ref().expect("bound above");
        let slot = &mut self.ring[k];
        slot.tick = world
            .capture_columns_into(set, &mut slot.columns)
            .ok()
            .map(|()| tick);
        slot.has_bodies = match world.resource::<PhysicsWorld>() {
            Some(physics) => physics
                .snapshot_filtered_into(
                    &PhysicsSnapshotFilter::only(self.bodies.iter().copied()),
                    &mut slot.bodies,
                )
                .is_ok(),
            None => false,
        };
    }

    fn slot(&self, tick: u64) -> Option<&Slot> {
        let slot = &self.ring[self.slot_index(tick)];
        (slot.tick == Some(tick)).then_some(slot)
    }

    /// Writes the capture sections of `tick` (NETC-08): the last reconcile's counts, the
    /// predicted components at `tick` from the history, and the server states the last
    /// reconcile compared (with the first tick recorded after it; later ticks carry none).
    /// Never allocates.
    pub fn capture_tick(
        &mut self,
        world: &World,
        tick: u64,
        w: &mut crate::capture::RecordWriter<'_>,
    ) {
        let r = &self.last;
        for v in [
            r.compared,
            r.rollbacks,
            r.ticks_resimulated,
            r.too_old,
            r.ahead,
            r.late_ownership,
        ] {
            w.u32(v);
        }
        w.f32(r.max_position_error_m);
        let Ok(components) = self.shared.lock() else {
            return;
        };
        let slot = self.slot(tick);
        w.list(|l| {
            if let Some(slot) = slot {
                for c in components.iter() {
                    c.capture_predicted(world, &slot.columns, l);
                }
            }
        });
        drop(components);
        // The server states the last reconcile compared go with the first tick recorded after
        // it; later ticks carry none.
        let n = std::mem::take(&mut self.server_states_len);
        if n == 0 {
            w.u16(0);
        } else {
            w.raw(&self.server_states[..n]);
        }
    }

    /// Keeps the server states this reconcile compared for the next capture (NETC-08), in the
    /// buffer allocated once: never allocates.
    fn keep_server_states(&mut self, world: &World) {
        let components = lock(&self.shared);
        let mut w = crate::capture::RecordWriter::new(&mut self.server_states);
        w.list(|l| {
            for c in components.iter() {
                c.capture_pending(world, l);
            }
        });
        self.server_states_len = w.written();
    }

    /// The predicted components' names, in registration order.
    pub(crate) fn component_names(&self) -> Vec<&'static str> {
        self.shared
            .lock()
            .map(|c| c.iter().map(|e| e.name()).collect())
            .unwrap_or_default()
    }

    /// Puts the world's predicted components and bodies back to the history at `tick`. A body
    /// gone since that tick is left out and counted in `bodies_gone`; the others are restored
    /// (NETC-24).
    fn restore(&mut self, world: &mut World, tick: u64) -> bool {
        let index = self.slot_index(tick);
        let slot = &self.ring[index];
        if slot.tick != Some(tick) {
            return false;
        }
        if let Err(e) = world.restore_columns(&slot.columns) {
            tracing::warn!("netcode: prediction history restore failed: {e}");
            return false;
        }
        if slot.has_bodies
            && let Some(physics) = world.resource_mut::<PhysicsWorld>()
        {
            match physics.restore_present(&slot.bodies, &mut self.present) {
                Ok(gone) => self.stats.bodies_gone += u64::from(gone),
                Err(e) => tracing::warn!("netcode: predicted bodies restore failed: {e}"),
            }
        }
        true
    }

    /// Re-simulates from the history at `from` to the newest predicted tick with `inputs` and no
    /// server value: what a rollback costs, and with nothing changed, a bit-identical replay.
    /// Returns the ticks re-simulated, or `None` when the history no longer holds `from`.
    pub fn resimulate(
        &mut self,
        world: &mut World,
        inputs: &InputHistory,
        from: u64,
    ) -> Option<u32> {
        let newest = self.newest.filter(|n| *n >= from)?;
        self.slot(from)?;
        Self::rewind_spawns(world, from);
        if !self.restore(world, from) {
            return None;
        }
        for t in from + 1..=newest {
            self.run_tick(world, t, inputs.get(t), false);
            self.capture(world, t);
        }
        Self::finish_spawns(world);
        Some((newest - from) as u32)
    }

    /// Sets the entity's body to `pose`.
    fn set_body(world: &mut World, entity: Entity, pose: BodyPose) {
        if let Some(physics) = world.resource_mut::<PhysicsWorld>()
            && let Some(body) = physics.body_of(entity)
        {
            let moved = physics
                .teleport_body(body, pose.position, pose.rotation)
                .and_then(|()| physics.set_velocity(body, pose.linear, pose.angular));
            if let Err(e) = moved {
                tracing::warn!("netcode: could not move a predicted body: {e}");
            }
        }
    }

    /// The skip rule after one reconcile (NETC-45): a snap disarms it and drops the window; a
    /// compare inside the history arms it and closes the window as recovered; a first skip
    /// opens a window of `ring_ticks` predicted ticks.
    fn update_skip_window(
        &mut self,
        report: &ReconcileReport,
        snap: bool,
        in_history: bool,
        newest: u64,
    ) {
        if snap {
            self.armed = false;
            self.skip_window = None;
            return;
        }
        if report.too_old_skipped > 0 && self.skip_window.is_none() {
            self.skip_window = Some((newest, newest + self.ring.len() as u64));
            self.stats.skip_windows += 1;
        }
        if in_history {
            self.armed = true;
            if let Some((from, _)) = self.skip_window.take() {
                let ticks = newest - from;
                self.stats.skip_windows_recovered += 1;
                self.stats.longest_skip_window_ticks =
                    self.stats.longest_skip_window_ticks.max(ticks);
                tracing::debug!(
                    "netcode: skipped server states older than the history for {ticks} ticks after a stall, then compared inside it at tick {newest}"
                );
            }
        }
    }

    /// One warning a streak of snapping reconciles, at most one a second of predicted ticks
    /// (never wall clock: this runs on the fixed tick).
    /// Returns whether it warned.
    fn warn_snap(&mut self, first: Option<(u64, &'static str)>, newest: u64) -> bool {
        let Some((t, why)) = first else {
            self.snapping = false;
            return false;
        };
        let hz = u64::from(self.config.tick_hz.max(1));
        let due = self
            .snap_warned
            .is_none_or(|w| newest < w || newest - w >= hz);
        let warn = !self.snapping && due;
        if warn {
            tracing::warn!(
                "netcode: snapped to the server state of tick {t} at predicted tick {newest} ({why})"
            );
            self.snap_warned = Some(newest);
        }
        self.snapping = true;
        warn
    }

    /// Writes every pending server value of `entity` and moves its body.
    fn write_server(&self, world: &mut World, entity: Entity) {
        let poses: Vec<BodyPose> = lock(&self.shared)
            .iter()
            .filter_map(|c| c.write(world, entity))
            .collect();
        self.check_one_pose(entity, poses.len());
        for pose in poses {
            Self::set_body(world, entity, pose);
        }
    }

    /// Compares each predicted entity's newest server state with the history at its tick, and on
    /// a mismatch rolls back to the oldest mismatched tick and re-simulates to the newest
    /// predicted tick with `inputs`. Consumes the pending server values.
    pub fn reconcile(&mut self, world: &mut World, inputs: &InputHistory) -> ReconcileReport {
        let mut report = ReconcileReport {
            late_ownership: std::mem::take(&mut self.late),
            ..ReconcileReport::default()
        };
        let Some(newest) = self.newest else {
            // Nothing predicted yet: the server's values are the state to predict from.
            let mut pending = Vec::new();
            for c in lock(&self.shared).iter() {
                c.entities(&mut pending);
            }
            for e in pending {
                if world.get::<Predicted>(e).is_some() {
                    self.write_server(world, e);
                }
            }
            self.stats.late_ownership += u64::from(report.late_ownership);
            self.keep_server_states(world);
            for c in lock(&self.shared).iter_mut() {
                c.clear();
            }
            lock_stamps(&self.stamps).clear();
            self.last = report.clone();
            return report;
        };
        let mut entities = std::mem::take(&mut self.entities);
        entities.clear();
        for c in lock(&self.shared).iter() {
            c.entities(&mut entities);
        }
        entities.sort_unstable_by_key(|e| e.to_bits());
        entities.dedup();
        let oldest = newest + 1 - (self.ring.len() as u64).min(newest + 1);
        // The skip rule's state at the start of this reconcile (NETC-45).
        let armed = self.armed;
        let skip_open = self.skip_window.is_none_or(|(_, until)| newest < until);
        // What the world held before any correction, for the visual error.
        if !entities.is_empty()
            && let Some(set) = self.set.as_ref()
        {
            let _ = world.capture_columns_into(set, &mut self.before);
        }
        // (entity, its state's tick) that need a correction.
        let mut wrong: Vec<(Entity, u64)> = Vec::new();
        let mut snapped: Vec<Entity> = Vec::new();
        // Entities whose state carried a new teleport stamp (NETC-41).
        let mut teleported: Vec<Entity> = Vec::new();
        let mut snap = false;
        // The first state snapped to, and why, for the warning.
        let mut first_snap: Option<(u64, &'static str)> = None;
        // Whether a state was compared inside the history.
        let mut in_history = false;
        for &e in &entities {
            let Some(t) = lock(&self.shared)
                .iter()
                .filter_map(|c| c.pending_tick(e))
                .max()
            else {
                continue;
            };
            // The state's own tick, for its teleport stamp (ruling A4).
            let state_tick = t;
            let t = t.saturating_sub(self.state_lag(e));
            let carried = match self
                .carried
                .binary_search_by_key(&e.to_bits(), |c| c.0.to_bits())
            {
                // No newer state since the skip: its kept values wait for one.
                Ok(k) if t <= self.carried[k].1 => continue,
                Ok(_) => true,
                Err(_) => false,
            };
            // A state inside the window from before the current history began has nothing to
            // compare with (NETC-28). It is skipped before anything reads or labels it, and its
            // values are kept for the first state inside the history. Every predicted component
            // is on the snapshot stream (NETC-31, refused at registration otherwise), so that
            // state carries each value again and supersedes the kept one; the case keeping was
            // built for, a value the server sends only on a change, cannot be registered.
            if t >= oldest
                && self.history_from.is_some_and(|from| t < from)
                && (world.get::<Predicted>(e).is_some()
                    || world.get::<PredictedDespawn>(e).is_some())
            {
                report.before_history += 1;
                match self
                    .carried
                    .binary_search_by_key(&e.to_bits(), |c| c.0.to_bits())
                {
                    Ok(k) => self.carried[k].1 = t,
                    Err(k) => self.carried.insert(k, (e, t)),
                }
                continue;
            }
            // A state older than the ring, after a compare inside the history: the states in
            // flight across a stall (NETC-45). Skipped and counted inside a window of a ring's
            // ticks from the first skip; it writes nothing, and the first state back inside the
            // ring supersedes it on the snapshot stream (every predicted component is on it,
            // NETC-31). Unarmed (since a snap or resync), past the window, past this entity's
            // own bound of a ring's ticks from its first skip, or forced, it snaps below as
            // before.
            let skipping = self.skipping_at(e);
            let entity_open = skipping.map_or(true, |k| newest < self.skipping[k].1);
            if t < oldest
                && armed
                && skip_open
                && entity_open
                && !self.is_forced_too_old(e)
                && (world.get::<Predicted>(e).is_some()
                    || world.get::<PredictedDespawn>(e).is_some())
            {
                if let Err(k) = skipping {
                    self.skipping
                        .insert(k, (e, newest + self.ring.len() as u64));
                }
                report.too_old_skipped += 1;
                continue;
            }
            // A server state at or after a predicted despawn overrules it: the entity is
            // predicted again from that state.
            let mut overruled = false;
            if let Some(d) = world.get::<PredictedDespawn>(e).copied() {
                if t < d.tick {
                    continue;
                }
                let _ = world.remove::<PredictedDespawn>(e);
                let _ = world.insert(e, Predicted);
                self.stats.despawns_overruled += 1;
                overruled = true;
            }
            if world.get::<Predicted>(e).is_none() {
                continue;
            }
            report.compared += 1;
            // The server moved it outside its step (NETC-41): not a misprediction.
            let teleport = self.note_teleport(e, state_tick);
            if teleport {
                report.teleports += 1;
                teleported.push(e);
            }
            let state = |outcome| ServerStateTick { tick: t, outcome };
            let _ = world.insert(e, state(ServerStateOutcome::Matched));
            if t > newest {
                self.stop_skipping(e);
                if teleport {
                    report.teleport_snaps += 1;
                } else {
                    report.ahead += 1;
                    first_snap.get_or_insert((t, "ahead"));
                }
                let _ = world.insert(e, state(ServerStateOutcome::Snapped));
                self.write_server(world, e);
                snapped.push(e);
                snap = true;
                continue;
            }
            let forced = self.take_forced_too_old(e);
            // Compared inside the history or snapped below: either way its skip bound ends.
            self.stop_skipping(e);
            let Some(slot) = self.slot(t).filter(|_| t >= oldest && !forced) else {
                if teleport {
                    report.teleport_snaps += 1;
                } else {
                    report.too_old += 1;
                    first_snap.get_or_insert((t, "too_old"));
                }
                let _ = world.insert(e, state(ServerStateOutcome::Snapped));
                self.write_server(world, e);
                snapped.push(e);
                snap = true;
                continue;
            };
            in_history = true;
            if overruled || teleport {
                let _ = world.insert(e, state(ServerStateOutcome::Corrected));
                wrong.push((e, t));
                continue;
            }
            let shared = lock(&self.shared);
            // A value kept from a skipped state is the server's at `t` too: it has not changed
            // since, or a newer one would have replaced it.
            let mismatched: Vec<&'static str> = shared
                .iter()
                .filter(|c| {
                    let at = c.pending_tick(e);
                    (at == Some(t) || (carried && at.is_some())) && !c.matches(e, &slot.columns)
                })
                .map(|c| c.name())
                .collect();
            drop(shared);
            if !mismatched.is_empty() {
                for name in mismatched {
                    if !report.components_mismatched.contains(&name) {
                        report.components_mismatched.push(name);
                    }
                }
                let _ = world.insert(e, state(ServerStateOutcome::Corrected));
                wrong.push((e, t));
            }
        }
        if snap {
            // The history no longer holds what the world does: predict on from here.
            for slot in &mut self.ring {
                slot.tick = None;
            }
            self.capture(world, newest);
            self.history_from = Some(newest);
        }
        self.update_skip_window(&report, snap, in_history, newest);
        let _ = self.warn_snap(first_snap, newest);
        if report.before_history > 0 {
            tracing::debug!(
                "netcode: skipped {} server states from before the history, which starts at tick {:?}",
                report.before_history,
                self.history_from
            );
        }
        // Local predicted spawns whose server entity is here (NETC-16): one whose server state
        // equals the copy's history at its tick is put in the copy's place now, history and all;
        // one that differs re-simulates from the tick before the spawn with the server's entity
        // in its place and its state written at its tick; one with nothing to compare
        // re-simulates the same way, or, without that history, is put in the copy's place now.
        let mut spawn_from: Option<u64> = None;
        for (copy, proxy, at) in self.matched_spawns(world, newest, &mut report) {
            let from = at.saturating_sub(1);
            let compared = if snap {
                None
            } else {
                self.compare_spawn(world, copy, proxy, oldest, newest)
            };
            let state = |tick, outcome| ServerStateTick { tick, outcome };
            if let Some((t, true)) = compared {
                let _ = world.insert(proxy, state(t, ServerStateOutcome::Matched));
                self.adopt(world, copy, proxy);
                self.stats.spawns_adopted += 1;
            } else if !snap && from >= oldest && self.slot(from).is_some() {
                // The re-simulation spawns the server's entity in the copy's place, and the copy
                // goes after it.
                Self::hand_over(world, copy, proxy);
                spawn_from = Some(spawn_from.map_or(from, |f| f.min(from)));
                if let Some((t, false)) = compared {
                    let _ = world.insert(proxy, state(t, ServerStateOutcome::Corrected));
                    wrong.push((proxy, t));
                }
            } else {
                self.adopt(world, copy, proxy);
            }
        }
        let wrong_from = wrong.iter().map(|(_, t)| *t).min();
        let from = match (wrong_from, spawn_from) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(from) = from {
            if snap || self.slot(from).is_none() {
                // The snap dropped the history: correct in place.
                for &(e, t) in &wrong {
                    self.write_server(world, e);
                    let _ = world.insert(
                        e,
                        ServerStateTick {
                            tick: t,
                            outcome: ServerStateOutcome::Snapped,
                        },
                    );
                }
                self.capture(world, newest);
            } else {
                // A rollback for teleports alone is not a correction (NETC-41).
                let counted =
                    spawn_from.is_some() || wrong.iter().any(|(e, _)| !teleported.contains(e));
                let rollbacks = report.rollbacks;
                self.rollback(world, inputs, from, newest, &wrong, &mut report);
                if !counted {
                    report.rollbacks = rollbacks;
                }
            }
        }
        snapped.extend(wrong.iter().map(|(e, _)| *e));
        for e in snapped {
            if teleported.contains(&e) {
                // A teleport is drawn as a cut: no smoothing offset carries the old pose over,
                // and tick interpolation draws the new pose with no blend (NETC-41, ruling O2).
                cut(world, e);
                continue;
            }
            let error = self.visual_error(world, e);
            report.max_position_error_m =
                report.max_position_error_m.max(error.translation.length());
            // The correction moved the simulated pose outside a tick, so the pose the entity is
            // drawn from this tick moves with it (REND-17): the drawn pose then changes by the
            // correction and the offset, as it does without tick interpolation. Only a
            // correction past the snap distance is a discontinuity.
            euc_physics::PreviousTransform::shift(
                world,
                e,
                error.translation,
                error.rotation,
                error.translation.length() > self.config.smoothing.snap_distance_m,
            );
            let offset = |world: &World| {
                world
                    .get::<crate::NetVisualOffset>(e)
                    .map_or(euc_math::Vec3::ZERO, |o| o.translation)
            };
            let before = offset(world);
            smooth(world, e, &error, &self.config.smoothing);
            let drawn = error.translation + (offset(world) - before);
            report.max_drawn_snap_m = report.max_drawn_snap_m.max(drawn.length());
        }
        self.keep_server_states(world);
        // What a skipped state carried stays for the first state inside the history; the rest
        // is consumed. An entity that left prediction or lost its values since is let go.
        let keep: Vec<u64> = {
            let shared = lock(&self.shared);
            // Still carried: no newer state came (or it was skipped too), and the entity is
            // still predicted or waiting on its predicted despawn.
            self.carried.retain(|&(e, at)| {
                (world.get::<Predicted>(e).is_some() || world.get::<PredictedDespawn>(e).is_some())
                    && shared.iter().filter_map(|c| c.pending_tick(e)).max() == Some(at)
            });
            self.carried.iter().map(|(e, _)| e.to_bits()).collect()
        };
        // An entity that left prediction no longer holds a skip bound, or a teleport baseline.
        self.skipping.retain(|&(e, _)| {
            world.get::<Predicted>(e).is_some() || world.get::<PredictedDespawn>(e).is_some()
        });
        self.teleport_seen.retain(|&(e, _)| {
            world.get::<Predicted>(e).is_some() || world.get::<PredictedDespawn>(e).is_some()
        });
        for c in lock(&self.shared).iter_mut() {
            c.keep_only(&keep);
        }
        // A skipped state's stamp stays with its kept values; the rest is consumed.
        lock_stamps(&self.stamps).retain(|bits, _| keep.binary_search(bits).is_ok());
        self.entities = entities;
        let s = &mut self.stats;
        s.compared += u64::from(report.compared);
        s.rollbacks += u64::from(report.rollbacks);
        s.ticks_resimulated += u64::from(report.ticks_resimulated);
        s.too_old += u64::from(report.too_old);
        s.ahead += u64::from(report.ahead);
        s.before_history += u64::from(report.before_history);
        s.snaps += u64::from(report.too_old) + u64::from(report.ahead);
        s.too_old_skipped += u64::from(report.too_old_skipped);
        s.teleports += u64::from(report.teleports);
        s.teleport_snaps += u64::from(report.teleport_snaps);
        s.late_ownership += u64::from(report.late_ownership);
        self.last = report.clone();
        report
    }

    fn rollback(
        &mut self,
        world: &mut World,
        inputs: &InputHistory,
        from: u64,
        newest: u64,
        wrong: &[(Entity, u64)],
        report: &mut ReconcileReport,
    ) {
        Self::rewind_spawns(world, from);
        if !self.restore(world, from) {
            return;
        }
        let fix = |me: &Self, world: &mut World, t: u64| {
            for &(e, at) in wrong {
                if at == t {
                    me.write_server(world, e);
                }
            }
        };
        fix(self, world, from);
        self.capture(world, from);
        for t in from + 1..=newest {
            self.run_tick(world, t, inputs.get(t), false);
            fix(self, world, t);
            self.capture(world, t);
        }
        Self::finish_spawns(world);
        report.rollbacks += 1;
        report.ticks_resimulated += (newest - from) as u32;
    }

    /// Whether the teleport stamp that came with `entity`'s server state of `tick` differs from
    /// the last one accepted, and accepts it: call it only for a state that is applied (compared
    /// or snapped to), never for one skipped (ruling A4). The stamp is the one the sink kept with
    /// that state, not the world's, which may be newer. A teleport is a change of the whole stamp,
    /// `seq` and `tick` (ruling A3). The first stamp seen is a baseline (ruling A5). A state
    /// that carried no stamp judges nothing.
    fn note_teleport(&mut self, entity: Entity, tick: u64) -> bool {
        let Some(stamp) = lock_stamps(&self.stamps)
            .get(&entity.to_bits())
            .filter(|s| s.1 == tick)
            .map(|s| s.2)
        else {
            return false;
        };
        match self
            .teleport_seen
            .binary_search_by_key(&entity.to_bits(), |(e, _)| e.to_bits())
        {
            Ok(k) => {
                let changed = self.teleport_seen[k].1 != stamp;
                self.teleport_seen[k].1 = stamp;
                changed
            }
            Err(k) => {
                self.teleport_seen.insert(k, (entity, stamp));
                false
            }
        }
    }

    /// What the corrections moved `entity`'s drawn pose: each predicted component's error since
    /// the capture before them, summed.
    fn visual_error(&self, world: &World, entity: Entity) -> VisualError {
        let mut total = VisualError::default();
        let mut carriers = 0;
        for c in lock(&self.shared).iter() {
            if let Some(err) = c.visual_error(world, entity, &self.before) {
                carriers += 1;
                total.translation += err.translation;
                total.rotation = crate::smooth::compose(err.rotation, total.rotation);
            }
        }
        self.check_one_pose(entity, carriers);
        total
    }

    /// The debug check of NETC-12's rule that exactly one predicted component of an entity
    /// carries its pose: warns once when two give a `visual_error` or a `body_pose`.
    fn check_one_pose(&self, entity: Entity, carriers: usize) {
        if cfg!(debug_assertions)
            && carriers > 1
            && !self
                .warned_two_poses
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            tracing::warn!(
                "netcode: {carriers} predicted components of {entity:?} carry its pose; exactly \
                 one may (#[predicted(pose)])"
            );
        }
    }
}

/// Draws `entity` at its new pose at once: its smoothing offset is cleared and its tick
/// interpolation snaps (a teleport, NETC-41).
fn cut(world: &mut World, entity: Entity) {
    if let Some(offset) = world.get_mut::<crate::NetVisualOffset>(entity) {
        offset.translation = euc_math::Vec3::ZERO;
        offset.rotation = euc_math::Quat::IDENTITY;
    }
    if let Some(drawn) = world.get_mut::<euc_physics::VisualOffset>(entity) {
        drawn.translation = euc_math::Vec3::ZERO;
        drawn.rotation = euc_math::Quat::IDENTITY;
    }
    euc_physics::PreviousTransform::snap(world, entity);
}

/// The server's half: the shared systems run each tick on owned pawns, with each owner's input.
pub struct PredictionServer {
    prediction: Prediction,
}

impl std::fmt::Debug for PredictionServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PredictionServer")
            .field("prediction", &self.prediction)
            .finish()
    }
}

impl PredictionServer {
    pub fn new(prediction: Prediction) -> Self {
        Self { prediction }
    }

    /// `Predicted` on every entity with an `Owner` or [`HostOwned`], and on no other.
    pub fn update_predicted(&self, world: &mut World) {
        for e in holding::<Predicted>(world) {
            if world.get::<Owner>(e).is_none() && world.get::<HostOwned>(e).is_none() {
                let _ = world.remove::<Predicted>(e);
            }
        }
        let mut owned = holding::<Owner>(world);
        owned.extend(holding::<HostOwned>(world));
        for e in owned {
            if world.get::<Predicted>(e).is_none() {
                let _ = world.insert(e, Predicted);
            }
        }
    }

    /// The systems that run before the tick's physics step, with each connection's input for
    /// `tick` and the host's.
    pub fn run_before_physics(
        &mut self,
        world: &mut World,
        tick: u64,
        by_connection: &BTreeMap<ConnectionId, InputFrame>,
        host: Option<&InputFrame>,
    ) {
        self.update_predicted(world);
        let cx = PredictionContext {
            tick,
            first_time_predicted: true,
            inputs: Inputs::Server {
                by_connection,
                views: None,
                claims: None,
                server: None,
                host,
            },
        };
        self.prediction.run_before(world, &cx);
    }

    /// [`Self::run_before_physics`] with the plugin's [`ServerInputs`], whose view times
    /// [`PredictionContext::shot_view`] gives (NETC-06).
    pub fn run_before_physics_with(&mut self, world: &mut World, inputs: &ServerInputs) {
        self.update_predicted(world);
        let cx = PredictionContext {
            tick: inputs.tick,
            first_time_predicted: true,
            inputs: Inputs::Server {
                by_connection: &inputs.by_connection,
                views: Some(&inputs.views),
                claims: Some(&inputs.claims),
                server: Some(inputs),
                host: inputs.host.as_ref(),
            },
        };
        self.prediction.run_before(world, &cx);
    }

    /// The systems that run after the tick's physics step.
    pub fn run_after_physics(
        &mut self,
        world: &mut World,
        tick: u64,
        by_connection: &BTreeMap<ConnectionId, InputFrame>,
        host: Option<&InputFrame>,
    ) {
        let cx = PredictionContext {
            tick,
            first_time_predicted: true,
            inputs: Inputs::Server {
                by_connection,
                views: None,
                claims: None,
                server: None,
                host,
            },
        };
        self.prediction.run_after(world, &cx);
    }

    /// [`Self::run_after_physics`] with the plugin's [`ServerInputs`].
    pub fn run_after_physics_with(&mut self, world: &mut World, inputs: &ServerInputs) {
        let cx = PredictionContext {
            tick: inputs.tick,
            first_time_predicted: true,
            inputs: Inputs::Server {
                by_connection: &inputs.by_connection,
                views: Some(&inputs.views),
                claims: Some(&inputs.claims),
                server: Some(inputs),
                host: inputs.host.as_ref(),
            },
        };
        self.prediction.run_after(world, &cx);
    }
}

/// Puts the server's timing report for `connection` in its owner slot, before `NetSend`.
pub fn send_timing_report(
    server: &mut ReplicationServer,
    connection: ConnectionId,
    report: &ServerTimingReport,
) -> Result<(), ReplicationError> {
    let mut bytes = Vec::new();
    report.to_bytes(&mut bytes);
    server.set_owner_slot(connection, &bytes)
}

/// The newest server timing report the client received, once.
pub fn take_timing_report(
    client: &mut ReplicationClient,
) -> Option<Result<ServerTimingReport, NetcodeError>> {
    let (_, bytes) = client.take_owner_slot()?;
    Some(ServerTimingReport::from_bytes(bytes))
}

/// The pool a client's predicted physics steps on: the world's [`SimJobs`] pool, the one the app's
/// job mode was checked against (PHYS-47), or `fallback` for a world without one (NETC-56).
fn step_pool(world: &World, fallback: &Arc<JobSystem>) -> Arc<JobSystem> {
    world
        .resource::<SimJobs>()
        .map_or_else(|| Arc::clone(fallback), |jobs| Arc::clone(&jobs.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NETC-28: the snap warning comes once a streak of snapping reconciles, and at most once a
    /// `tick_hz` predicted ticks, counted in ticks.
    #[test]
    fn the_snap_warning_is_once_a_streak_and_at_most_once_a_second_of_ticks() {
        let mut p = PredictionClient::new(Prediction::new(), PredictionConfig::default());
        let snap = Some((90, "too_old"));
        // A streak: the first snap warns, the rest of the streak does not.
        assert!(p.warn_snap(snap, 100));
        assert!(!p.warn_snap(snap, 101));
        assert!(!p.warn_snap(snap, 102));
        // A reconcile with no snap ends the streak, but a new one inside 60 ticks stays quiet.
        assert!(!p.warn_snap(None, 103));
        assert!(!p.warn_snap(snap, 159));
        assert!(!p.warn_snap(None, 160));
        // 60 ticks after the last warning, a new streak warns again.
        assert!(p.warn_snap(snap, 161));
        assert!(!p.warn_snap(None, 162));
        assert!(!p.warn_snap(snap, 163));
    }

    /// NETC-48 review S1: the spawn wait's two bounds. The ring is the minimum, and
    /// `SPAWN_WAIT_MAX_MS` in ticks (rounded up) the maximum when it exceeds the ring.
    #[test]
    fn the_spawn_wait_is_at_least_the_ring_and_at_most_the_cap() {
        let link = |rto_ms: f32, srtt_ms: f32| euc_transport::TransportStats {
            rto_ms,
            srtt_ms,
            ..Default::default()
        };
        for tick_hz in [30, 60, 128] {
            let config = PredictionConfig {
                tick_hz,
                ..PredictionConfig::default()
            };
            let mut p = PredictionClient::new(Prediction::new(), config);
            let ring = p.ring.len() as u64;
            assert!(ring > 0);
            // No sample yet: the ring.
            assert_eq!(p.spawn_wait_ticks(), ring, "{tick_hz} Hz, before any link");
            p.note_link(&link(0.0, 0.0));
            assert_eq!(p.spawn_wait_ticks(), ring, "{tick_hz} Hz, no sample");
            // A small round trip: still the ring.
            p.note_link(&link(1.0, 1.0));
            assert_eq!(
                p.spawn_wait_ticks(),
                ring,
                "{tick_hz} Hz, a small round trip"
            );
            // In between: rto + srtt in ticks, rounded up.
            let cap = (SPAWN_WAIT_MAX_MS * u64::from(tick_hz)).div_ceil(1000);
            let ms = (cap * 1000 / u64::from(tick_hz)).saturating_sub(3) as f32;
            p.note_link(&link(ms - 1.5, 1.5));
            let ticks = (f64::from(ms) * f64::from(tick_hz) / 1000.0).ceil() as u64;
            assert_eq!(
                p.spawn_wait_ticks(),
                ticks.max(ring),
                "{tick_hz} Hz, {ms} ms"
            );
            // Far over the cap: the larger of the ring and the cap, and no more.
            p.note_link(&link(1.0e6, 1.0e9));
            assert_eq!(
                p.spawn_wait_ticks(),
                ring.max(cap),
                "{tick_hz} Hz, far over the cap"
            );
        }
    }
}

#[cfg(test)]
mod teleport_tests {
    use super::*;
    use euc_ecs::WorldDesc;

    /// NETC-41 review C1 (ruling A4): the stamp is judged only when it came with the compared
    /// state's tick. A kept stamp of another tick judges nothing and moves no baseline.
    #[test]
    fn a_kept_stamp_of_another_tick_judges_nothing() {
        let mut world = World::new(WorldDesc::default());
        let e = world.spawn();
        let mut p = PredictionClient::new(Prediction::new(), PredictionConfig::default());
        let keep = |p: &PredictionClient, tick: u64, seq: u8| {
            lock_stamps(&p.stamps).insert(e.to_bits(), (e, tick, NetTeleport { seq, tick: 1 }));
        };
        keep(&p, 10, 0);
        assert!(!p.note_teleport(e, 10), "the first stamp is a baseline");
        // A changed stamp kept at tick 12 does not belong to the state of tick 11.
        keep(&p, 12, 1);
        assert!(!p.note_teleport(e, 11));
        assert_eq!(p.teleport_seen, vec![(e, NetTeleport { seq: 0, tick: 1 })]);
        // With its own state it is the teleport.
        assert!(p.note_teleport(e, 12));
        assert!(!p.note_teleport(e, 12), "accepted once");
    }
}
