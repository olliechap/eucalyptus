//! The client's prediction and reconciliation (NETC-03), and the server's half.
//!
//! Each predicted tick the client runs the shared [`Prediction`] systems on its predicted
//! entities, steps their bodies with [`PhysicsWorld::step_subset`] (the call re-simulation uses,
//! so a re-simulation with no server change reproduces the tick bit for bit), and captures the
//! predicted components and bodies into a history ring. Server state for owned entities reaches
//! the reconciler through a [`ReplicationSink`]. Each `reconcile` compares the newest server
//! state of each entity with the history at its tick; on a mismatch it restores that tick,
//! writes the server values, moves the bodies to their `body_pose`, and re-simulates to the
//! newest predicted tick. A server state older than the ring snaps the entity to it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{ColumnSnapshot, Component, Entity, RollbackSet, With, World};
use euc_input::InputFrame;
use euc_kernel::JobSystem;
use euc_physics::{BodyHandle, BodyKind, PhysicsSnapshot, PhysicsSnapshotFilter, PhysicsWorld};
use euc_replication::{
    ComponentNetId, NetEntity, Owner, RegisteredComponent, ReplicationClient, ReplicationError,
    ReplicationServer, ReplicationSink, SinkRemoval, SinkValue,
};
use euc_transport::ConnectionId;

use crate::predict::{
    BodyPose, Erased, HostOwned, Inputs, Predicted, PredictedComponent, Prediction,
    PredictionContext,
};
use crate::smooth::{smooth, SmoothingConfig};
use crate::{InputHistory, NetcodeError, PredictedStep, ServerTimingReport, VisualError};

/// The predicted components' newest server values, shared with the sink.
type Shared = Arc<Mutex<Vec<Box<dyn Erased>>>>;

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

/// How the client predicts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictionConfig {
    /// `netcode.tick_hz`.
    pub tick_hz: u32,
    /// `netcode.max_rewind_ms`: how old a server state may be and still be re-simulated from.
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
    /// History slots: the rewind window in ticks, plus the newest tick.
    pub fn ring_ticks(&self) -> usize {
        (u64::from(self.max_rewind_ms) * u64::from(self.tick_hz) / 1000) as usize + 1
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
    pub components_mismatched: Vec<&'static str>,
    /// Server states older than the history ring: the entity snapped to them.
    pub too_old: u32,
    /// Server states newer than the newest predicted tick (the client fell behind): snapped.
    pub ahead: u32,
    /// Ownership changes whose `at_tick` the predicted timeline had already passed when they
    /// arrived; prediction started or stopped at once.
    pub late_ownership: u32,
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
    pub late_ownership: u64,
    pub resyncs: u64,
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
}

impl ReplicationSink for PredictionSink {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        self.names.contains(&component.name)
    }

    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>) {
        let name = value.component().name;
        if let Some(k) = self.names.iter().position(|n| *n == name) {
            let mut shared = lock(&self.shared);
            if world.get::<Predicted>(entity).is_some() {
                shared[k].on_server(entity, tick, &value);
            } else {
                shared[k].insert(world, entity, &value);
            }
        }
    }

    fn remove(
        &mut self,
        _world: &mut World,
        entity: Entity,
        _tick: u64,
        component: ComponentNetId,
        _why: SinkRemoval,
    ) {
        // Which component is not needed: whatever the reason, the entity's pending values go.
        let _ = component;
        for c in lock(&self.shared).iter_mut() {
            c.forget(entity);
        }
    }
}

/// The client's predictor and reconciler.
pub struct PredictionClient {
    prediction: Prediction,
    shared: Shared,
    config: PredictionConfig,
    jobs: JobSystem,
    set: Option<RollbackSet>,
    ring: Vec<Slot>,
    /// The newest predicted tick captured.
    newest: Option<u64>,
    /// Pending ownership changes seen, by NetEntity bits: their `at_tick`.
    seen: BTreeMap<u32, u64>,
    /// The NetEntities mapped at the last update, sorted.
    mapped: Vec<u32>,
    late: u32,
    stats: PredictionStats,
    last: ReconcileReport,
    /// Before a rollback, for the visual error.
    before: ColumnSnapshot,
    bodies: Vec<BodyHandle>,
    entities: Vec<Entity>,
    /// Whether the debug check of two pose-carrying components on one entity has warned.
    warned_two_poses: std::sync::atomic::AtomicBool,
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
            config,
            jobs: JobSystem::new(0),
            set: None,
            ring,
            newest: None,
            seen: BTreeMap::new(),
            mapped: Vec::new(),
            late: 0,
            stats: PredictionStats::default(),
            last: ReconcileReport::default(),
            before: ColumnSnapshot::new(),
            bodies: Vec::new(),
            entities: Vec::new(),
            warned_two_poses: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Adds the sink that takes predicted components' server values; before the client's first
    /// `receive`, and before any other sink that accepts them.
    pub fn install(&self, client: &mut ReplicationClient) -> Result<(), ReplicationError> {
        client
            .add_sink(Box::new(PredictionSink {
                names: self.prediction.names.clone(),
                shared: Arc::clone(&self.shared),
            }))
            .map(|_| ())
    }

    pub fn stats(&self) -> &PredictionStats {
        &self.stats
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
        for c in lock(&self.shared).iter_mut() {
            c.clear();
        }
        let owned: Vec<NetEntity> = holding::<Predicted>(world)
            .into_iter()
            .filter_map(|e| client.map().net(e))
            .collect();
        client.request_full_state(&owned);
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
        self.run_tick(world, tick, input, true);
        self.capture(world, tick);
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
        for (net, entity) in client.map().iter() {
            let Some(state) = client.ownership(net) else {
                continue;
            };
            mapped.push(net.to_bits());
            let has = world.get::<Predicted>(entity).is_some();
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
                    if state.owned != has && self.mapped.binary_search(&net.to_bits()).is_ok() {
                        self.late += 1;
                    }
                    state.owned
                }
            };
            if owned && !has {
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
                crate::smooth::detach_offsets(world, entity);
                for c in lock(&self.shared).iter_mut() {
                    c.release(entity);
                }
            }
        }
        live.sort_unstable();
        self.seen.retain(|net, _| live.binary_search(net).is_ok());
        mapped.sort_unstable();
        self.mapped = mapped;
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
        self.prediction.run_before(world, &cx);
        self.predicted_bodies(world);
        let dt = 1.0 / f64::from(self.config.tick_hz.max(1));
        if let Some(mut physics) = world.remove_resource::<PhysicsWorld>() {
            if let Err(e) = physics.step_subset(&self.jobs, dt, &self.bodies) {
                tracing::warn!("netcode: a predicted physics step failed: {e}");
            }
            world.insert_resource(physics);
        }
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

    /// Puts the world's predicted components and bodies back to the history at `tick`.
    fn restore(&self, world: &mut World, tick: u64) -> bool {
        let Some(slot) = self.slot(tick) else {
            return false;
        };
        if let Err(e) = world.restore_columns(&slot.columns) {
            tracing::warn!("netcode: prediction history restore failed: {e}");
            return false;
        }
        if slot.has_bodies
            && let Some(physics) = world.resource_mut::<PhysicsWorld>()
            && let Err(e) = physics.restore(&slot.bodies)
        {
            tracing::warn!("netcode: predicted bodies restore failed: {e}");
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
        if !self.restore(world, from) {
            return None;
        }
        for t in from + 1..=newest {
            self.run_tick(world, t, inputs.get(t), false);
            self.capture(world, t);
        }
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
            for c in lock(&self.shared).iter_mut() {
                c.clear();
            }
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
        // What the world held before any correction, for the visual error.
        if !entities.is_empty()
            && let Some(set) = self.set.as_ref()
        {
            let _ = world.capture_columns_into(set, &mut self.before);
        }
        // (entity, its state's tick) that need a correction.
        let mut wrong: Vec<(Entity, u64)> = Vec::new();
        let mut snapped: Vec<Entity> = Vec::new();
        let mut snap = false;
        for &e in &entities {
            if world.get::<Predicted>(e).is_none() {
                continue;
            }
            let Some(t) = lock(&self.shared)
                .iter()
                .filter_map(|c| c.pending_tick(e))
                .max()
            else {
                continue;
            };
            report.compared += 1;
            if t > newest {
                report.ahead += 1;
                self.write_server(world, e);
                snapped.push(e);
                snap = true;
                continue;
            }
            let Some(slot) = self.slot(t).filter(|_| t >= oldest) else {
                report.too_old += 1;
                self.write_server(world, e);
                snapped.push(e);
                snap = true;
                continue;
            };
            let shared = lock(&self.shared);
            let mismatched: Vec<&'static str> = shared
                .iter()
                .filter(|c| c.pending_tick(e) == Some(t) && !c.matches(e, &slot.columns))
                .map(|c| c.name())
                .collect();
            drop(shared);
            if !mismatched.is_empty() {
                for name in mismatched {
                    if !report.components_mismatched.contains(&name) {
                        report.components_mismatched.push(name);
                    }
                }
                wrong.push((e, t));
            }
        }
        if snap {
            // The history no longer holds what the world does: predict on from here.
            for slot in &mut self.ring {
                slot.tick = None;
            }
            self.capture(world, newest);
        }
        if let Some(&(_, from)) = wrong.iter().min_by_key(|(_, t)| *t) {
            if snap || self.slot(from).is_none() {
                // The snap dropped the history: correct in place.
                for &(e, _) in &wrong {
                    self.write_server(world, e);
                }
                self.capture(world, newest);
            } else {
                self.rollback(world, inputs, from, newest, &wrong, &mut report);
            }
        }
        snapped.extend(wrong.iter().map(|(e, _)| *e));
        for e in snapped {
            let error = self.visual_error(world, e);
            report.max_position_error_m =
                report.max_position_error_m.max(error.translation.length());
            smooth(world, e, &error, &self.config.smoothing);
        }
        for c in lock(&self.shared).iter_mut() {
            c.clear();
        }
        self.entities = entities;
        let s = &mut self.stats;
        s.compared += u64::from(report.compared);
        s.rollbacks += u64::from(report.rollbacks);
        s.ticks_resimulated += u64::from(report.ticks_resimulated);
        s.too_old += u64::from(report.too_old);
        s.ahead += u64::from(report.ahead);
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
        report.rollbacks += 1;
        report.ticks_resimulated += (newest - from) as u32;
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
                host,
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
                host,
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
