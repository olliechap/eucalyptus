//! Effects tied to entities (VFX-05).
//!
//! An effect follows an entity's drawn pose ([`euc_physics::drawn_transform`]: its
//! [`WorldTransform`] with netcode's smoothing offset, NETC-15) and nothing else; an occluding
//! effect follows the simulated `WorldTransform`, as its gameplay volume does. A bone or socket is a
//! socket-follower entity, a `ChildOf` the character whose `WorldTransform` animation writes, so
//! this crate never depends on animation.
//!
//! Two ways in:
//! - [`SpawnVfx`] is an ECS event for fire-and-forget effects: impacts, muzzle flashes, notifies.
//!   [`VfxPlugin`] drains it into the [`Vfx`] handle in every schedule run, so each event is read
//!   once and an event sent in `Tick` starts in the same frame's first step.
//! - [`Emitter`] is a component for long-lived effects: the effect lives as long as the component
//!   and its entity do. To put several on one owner, use child entities with
//!   `Emitter { target: Some(owner), .. }` and `ChildOf(owner)`, whose despawn cascades.
//!
//! Each frame [`VfxWorld::sync_ecs`] (called by the feature's `extract`) spawns effects for new
//! `Emitter`s, moves every attached effect to its target's pose, and stops effects whose owner or
//! target is no longer alive, whose `Emitter` was removed, or whose target lost its
//! `WorldTransform`. Despawns are found by polling [`World::is_alive`], which checks the entity's
//! generation, so a reused index never keeps an effect alive. Particles already spawned stay in
//! world space. Neither the drain nor the sync touches the GPU.

use euc_ecs::{Component, Entity, Event, QueryState, ScheduleLabel, SystemDesc, World};
use euc_math::{Quat, Transform, WorldPos};
use euc_physics::WorldTransform;

use crate::feature::Vfx;
use crate::occluder::Occluder;
use crate::params::VfxParams;
use crate::world::{StopMode, VfxImportance, VfxInstanceId, VfxSeed, VfxSystemId, VfxWorld};
use crate::VfxError;
use euc_vfx_graph::{ParamId, VfxParamValue};

/// Where an effect is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VfxAttach {
    World {
        position: WorldPos,
        rotation: Quat,
    },
    /// Follows `entity`'s `WorldTransform` composed with `offset` (scale is ignored). For a bone,
    /// `entity` is a socket follower.
    Entity {
        entity: Entity,
        offset: Transform,
    },
}

/// A request to spawn an effect, and the ECS event [`VfxPlugin`] drains.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnVfx {
    pub system: VfxSystemId,
    pub at: VfxAttach,
    pub seed: VfxSeed,
    pub importance: VfxImportance,
    /// When this entity is no longer alive the effect stops spawning.
    pub owner: Option<Entity>,
    /// The gameplay tick of the event, kept for seeding and logs.
    pub tick: u64,
    /// Values for the effect's user parameters (VFX-18); the rest keep their defaults.
    pub params: VfxParams,
    /// The gameplay volume an `Occluding` effect draws (VFX-11); `None` for every other
    /// importance.
    pub occluder: Option<Occluder>,
}

impl Event for SpawnVfx {}

impl SpawnVfx {
    /// An effect at a fixed place.
    pub fn new(system: VfxSystemId, position: WorldPos, seed: VfxSeed) -> Self {
        Self::with(
            system,
            VfxAttach::World {
                position,
                rotation: Quat::IDENTITY,
            },
            seed,
        )
    }

    /// An effect that follows `entity` and stops when it is no longer alive.
    pub fn attached(system: VfxSystemId, entity: Entity, seed: VfxSeed) -> Self {
        let mut spawn = Self::with(
            system,
            VfxAttach::Entity {
                entity,
                offset: Transform::IDENTITY,
            },
            seed,
        );
        spawn.owner = Some(entity);
        spawn
    }

    fn with(system: VfxSystemId, at: VfxAttach, seed: VfxSeed) -> Self {
        Self {
            system,
            at,
            seed,
            importance: VfxImportance::Normal,
            owner: None,
            tick: 0,
            params: VfxParams::default(),
            occluder: None,
        }
    }

    /// The spawn as an occluding effect drawing `occluder` (VFX-11).
    pub fn occluding(mut self, occluder: Occluder) -> Self {
        self.importance = VfxImportance::Occluding;
        self.occluder = Some(occluder);
        self
    }

    /// The spawn with a value for one of the effect's user parameters.
    pub fn with_param(mut self, id: ParamId, value: VfxParamValue) -> Self {
        self.params = self.params.with(id, value);
        self
    }
}

/// A long-lived effect on the entity that carries it, which is its owner. The effect is spawned
/// by the next [`VfxWorld::sync_ecs`] and ends, with `on_end`, when the component or the entity
/// goes. Changing the component restarts the effect, except a change to `params` or `occluder`
/// alone: new values apply on the running effect from the next fixed step, and a new occluder
/// from the next frame. An occluder that no longer matches `importance` ends the effect. An
/// occluding effect ends in the frame its component or entity goes, whatever `on_end` says.
/// [`VfxWorld::emitter_instance`] gives its id.
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    pub system: VfxSystemId,
    pub seed: VfxSeed,
    pub importance: VfxImportance,
    /// The entity whose pose the effect follows. `None` follows the carrying entity.
    pub target: Option<Entity>,
    pub offset: Transform,
    pub on_end: StopMode,
    /// Values for the effect's user parameters (VFX-18).
    pub params: VfxParams,
    /// The gameplay volume an `Occluding` effect draws (VFX-11).
    pub occluder: Option<Occluder>,
}

impl Component for Emitter {}

impl Emitter {
    pub fn new(system: VfxSystemId, seed: VfxSeed) -> Self {
        Self {
            system,
            seed,
            importance: VfxImportance::Normal,
            target: None,
            offset: Transform::IDENTITY,
            // Live particles finish on their own.
            on_end: StopMode::StopSpawning,
            params: VfxParams::default(),
            occluder: None,
        }
    }
}

/// What one [`VfxWorld::sync_ecs`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachReport {
    /// Effects started for new or changed `Emitter`s.
    pub spawned: u32,
    /// Attached effects moved to their target's pose.
    pub moved: u32,
    /// Effects stopped because their owner, target or `Emitter` went away.
    pub stopped: u32,
    /// Effects stopped, or `Emitter`s not started, because the target has no `WorldTransform`.
    pub missing_transform: u32,
}

/// Registers `vfx.drain`, which drains [`SpawnVfx`] events into a [`Vfx`] handle.
pub struct VfxPlugin {
    pub vfx: Vfx,
}

/// The schedule runs `vfx.drain` is in. Events are kept for one run only, so draining in every
/// run that game code may send from reads each event exactly once.
const DRAIN_LABELS: [ScheduleLabel; 5] = [
    ScheduleLabel::PreTick,
    ScheduleLabel::Tick,
    ScheduleLabel::PostTick,
    ScheduleLabel::Extract,
    ScheduleLabel::Frame,
];

impl VfxPlugin {
    pub fn install(&self, world: &mut World) {
        for label in DRAIN_LABELS {
            let vfx = self.vfx.clone();
            world.add_scheduled_system(
                label,
                SystemDesc {
                    name: "vfx.drain",
                    reads: &[],
                    writes: &[],
                },
                move |world| {
                    // An event that cannot spawn is dropped, logged and counted; the rest of
                    // the run's events still spawn.
                    vfx.drain(world);
                },
            );
        }
    }
}

/// What [`VfxWorld::sync_ecs`] keeps between calls: its query, and the lists it fills each
/// call. They are cleared, never dropped, so they stop allocating once they have grown to the
/// world's `Emitter` count.
#[derive(Default)]
pub(crate) struct SyncScratch {
    /// The query's matched archetypes. It re-matches by itself when the world is another one.
    query: Option<QueryState<(Entity, &'static Emitter)>>,
    /// Every `Emitter` in the world this call, sorted by entity.
    found: Vec<(Entity, Emitter)>,
    /// The linked entities whose `Emitter` is gone.
    gone: Vec<u64>,
}

/// What ties a running effect to the ECS.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attachment {
    follow: Option<(Entity, Transform)>,
    owner: Option<Entity>,
    on_end: StopMode,
}

impl Attachment {
    pub(crate) fn of(spawn: &SpawnVfx, on_end: Option<StopMode>) -> Self {
        Self {
            follow: match spawn.at {
                VfxAttach::Entity { entity, offset } => Some((entity, offset)),
                VfxAttach::World { .. } => None,
            },
            owner: spawn.owner,
            on_end: on_end.unwrap_or(StopMode::StopSpawning),
        }
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.follow.is_some() || self.owner.is_some()
    }
}

/// The effect of one `Emitter` entity.
#[derive(Clone, Debug)]
pub(crate) struct EmitterLink {
    instance: VfxInstanceId,
    /// The change tick it was spawned or last updated at: the effect restarts when the
    /// component changes after, unless only its `params` did.
    tick: u64,
    /// The component as it was then.
    emitter: Emitter,
}

/// `transform` composed with `offset`.
fn compose(transform: &WorldTransform, offset: &Transform) -> (WorldPos, Quat) {
    let position = transform
        .position
        .offset(transform.rotation.rotate(offset.translation));
    (position, quat_mul(transform.rotation, offset.rotation))
}

/// The rotation `b` then `a`.
/// The pose an effect on `target` follows: the drawn one ([`euc_physics::drawn_transform`], with
/// netcode's smoothing), except an occluding effect's, which keeps the simulated pose its
/// gameplay volume has (VFX-11). `None` when the target has no `WorldTransform`.
fn target_pose(world: &World, target: Entity, occluding: bool) -> Option<WorldTransform> {
    if occluding {
        world.get::<WorldTransform>(target).copied()
    } else {
        euc_physics::drawn_transform(world, target)
    }
}

fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

impl VfxWorld {
    /// Spawns the [`SpawnVfx`] events of the previous schedule run. An entity effect starts at
    /// the entity's pose; one whose owner or entity is gone, or whose entity has no
    /// `WorldTransform`, is not started. An occluding event at a world position with no owner
    /// is refused, logged and counted in `occluder_errors`: nothing could stop it. An event
    /// whose effect is not loaded is dropped, logged and counted in `spawn_errors`; an event
    /// has no caller to tell, and the events after it still spawn. Returns how many spawned.
    pub fn drain(&mut self, world: &World) -> u32 {
        let mut spawned = 0;
        for spawn in world.read_events::<SpawnVfx>() {
            if spawn.owner.is_some_and(|owner| !world.is_alive(owner)) {
                continue;
            }
            let (position, rotation) = match spawn.at {
                VfxAttach::World { position, rotation } => (position, rotation),
                VfxAttach::Entity { entity, offset } => {
                    let Some(transform) = world
                        .is_alive(entity)
                        .then(|| target_pose(world, entity, spawn.occluder.is_some()))
                        .flatten()
                    else {
                        continue;
                    };
                    compose(&transform, &offset)
                }
            };
            let mut spawn = spawn.clone();
            if let Err(e) = self.check_params(spawn.system, &spawn.params) {
                // An event has no caller to tell: log it once per effect and parameter, count
                // it, and spawn at the defaults.
                self.param_event_error(spawn.system, &e);
                spawn.params = VfxParams::default();
            }
            if (spawn.importance == VfxImportance::Occluding) != spawn.occluder.is_some() {
                // Refused and drawn nowhere (VFX-11 rule 1); an event has no caller to tell.
                tracing::warn!(
                    "vfx: effect {} refused: {}",
                    spawn.system.0,
                    VfxError::OccluderMismatch
                );
                self.occluder_errors += 1;
                continue;
            }
            if spawn.occluder.is_some()
                && spawn.owner.is_none()
                && matches!(spawn.at, VfxAttach::World { .. })
            {
                // An event returns no id, so with no owner or entity to end it nothing could
                // ever stop this volume (VFX-11 rule 1): refused.
                tracing::warn!(
                    "vfx: occluding effect {} refused: an event at a world position needs an owner",
                    spawn.system.0
                );
                self.occluder_errors += 1;
                continue;
            }
            let system = spawn.system;
            match self.spawn_posed(spawn, position, rotation, None) {
                Ok(_) => spawned += 1,
                Err(e) => {
                    // The sender's mistake, and only this event's: one bad event must not
                    // take the rest of the run's with it.
                    tracing::warn!("vfx: effect {} not spawned: {e}", system.0);
                    if matches!(
                        e,
                        VfxError::InvalidOccluder | VfxError::TooManyOccluders { .. }
                    ) {
                        self.occluder_errors += 1;
                    } else {
                        self.spawn_errors += 1;
                    }
                }
            }
        }
        spawned
    }

    /// Reconciles `Emitter` entities, moves attached effects and stops orphans. CPU only.
    pub fn sync_ecs(&mut self, world: &World) -> AttachReport {
        let mut report = AttachReport::default();
        let tick = world.change_tick();
        // The scratch lists are taken out for the call and put back at its end, so the loops
        // below may borrow `self` freely.
        let mut scratch = std::mem::take(&mut self.sync_scratch);
        let query = scratch.query.get_or_insert_with(|| QueryState::new(world));
        let mut found = std::mem::take(&mut scratch.found);
        found.clear();
        found.extend(
            query
                .iter(world)
                .map(|(entity, emitter)| (entity, emitter.clone())),
        );
        found.sort_unstable_by_key(|(entity, _)| entity.to_bits());

        // Emitters removed or despawned.
        let mut gone = std::mem::take(&mut scratch.gone);
        gone.clear();
        gone.extend(self.emitters.keys().copied().filter(|key| {
            found
                .binary_search_by_key(key, |(entity, _)| entity.to_bits())
                .is_err()
        }));
        self.refused_emitters.retain(|key, _| {
            found
                .binary_search_by_key(key, |(entity, _)| entity.to_bits())
                .is_ok()
        });
        for &key in &gone {
            if let Some(link) = self.emitters.remove(&key)
                && self.detach(link.instance)
            {
                self.orphaned_stopped += 1;
                report.stopped += 1;
            }
        }

        // New and changed emitters.
        for (entity, emitter) in found.drain(..) {
            let key = entity.to_bits();
            if let Some(link) = self.emitters.get(&key) {
                if !world.changed::<Emitter>(entity, link.tick) {
                    continue;
                }
                let (instance, old) = (link.instance, link.emitter.clone());
                // Only the values changed: set them on the running effect.
                let mut same = emitter.clone();
                same.params = old.params;
                same.occluder = old.occluder;
                if same == old && self.live_index(instance).is_some() {
                    if emitter.params != old.params
                        && let Err(e) = self.replace_params(instance, emitter.params)
                    {
                        self.param_event_error(emitter.system, &e);
                    }
                    // A volume that no longer matches the importance ends the effect, as a new
                    // `Emitter` of that shape is refused (VFX-11 rule 1).
                    // An invalid volume ends it too (VFX-22).
                    let refused = if emitter.occluder != old.occluder {
                        match emitter.occluder {
                            None => Some(VfxError::OccluderMismatch),
                            Some(occluder) => self.set_occluder(instance, occluder).err(),
                        }
                    } else {
                        None
                    };
                    if let Some(e) = refused {
                        tracing::warn!("vfx: emitter effect {} ended: {e}", emitter.system.0);
                        self.occluder_errors += 1;
                        if let Some(index) = self.live_index(instance) {
                            self.release(index, crate::world::VfxState::Finished);
                        }
                    }
                    self.emitters.insert(
                        key,
                        EmitterLink {
                            instance,
                            tick,
                            emitter,
                        },
                    );
                    continue;
                }
                self.detach(instance);
                self.emitters.remove(&key);
            }
            let target = emitter.target.unwrap_or(entity);
            if !world.is_alive(target) {
                continue;
            }
            let Some(transform) = target_pose(world, target, emitter.occluder.is_some()) else {
                report.missing_transform += 1;
                continue;
            };
            let (position, rotation) = compose(&transform, &emitter.offset);
            let mut params = emitter.params;
            if let Err(e) = self.check_params(emitter.system, &params) {
                self.param_event_error(emitter.system, &e);
                params = VfxParams::default();
            }
            let spawn = SpawnVfx {
                system: emitter.system,
                at: VfxAttach::Entity {
                    entity: target,
                    offset: emitter.offset,
                },
                seed: emitter.seed,
                importance: emitter.importance,
                owner: Some(entity),
                tick,
                params,
                occluder: emitter.occluder,
            };
            let spawned = self.spawn_posed(spawn, position, rotation, Some(emitter.on_end));
            if let Err(
                e @ (VfxError::OccluderMismatch
                | VfxError::InvalidOccluder
                | VfxError::TooManyOccluders { .. }),
            ) = &spawned
            {
                // Tried again next frame (a slot may free), but told once.
                let told = self
                    .refused_emitters
                    .get(&key)
                    .is_some_and(|&at| !world.changed::<Emitter>(entity, at));
                if !told {
                    tracing::warn!("vfx: emitter effect {} refused: {e}", emitter.system.0);
                    self.occluder_errors += 1;
                    self.refused_emitters.insert(key, tick);
                }
            }
            if let Ok(instance) = spawned {
                self.refused_emitters.remove(&key);
                self.emitters.insert(
                    key,
                    EmitterLink {
                        instance,
                        tick,
                        emitter,
                    },
                );
                report.spawned += 1;
            }
        }

        // Follow targets; stop orphans.
        let mut at = None;
        while let Some(index) = self.next_live(at) {
            at = Some(index);
            let Some((attachment, occluding)) = self.slots[index]
                .live
                .as_ref()
                .map(|instance| (instance.attachment, instance.occluder().is_some()))
                .filter(|(attachment, _)| attachment.is_attached())
            else {
                continue;
            };
            let owner_gone = attachment.owner.is_some_and(|o| !world.is_alive(o));
            let target_gone = attachment
                .follow
                .is_some_and(|(target, _)| !world.is_alive(target));
            if owner_gone || target_gone {
                self.detach_index(index);
                self.orphaned_stopped += 1;
                report.stopped += 1;
                continue;
            }
            let Some((target, offset)) = attachment.follow else {
                continue;
            };
            match target_pose(world, target, occluding) {
                Some(transform) => {
                    let (position, rotation) = compose(&transform, &offset);
                    if let Some(instance) = self.slots[index].live.as_mut() {
                        instance.position = position;
                        instance.rotation = rotation;
                    }
                    report.moved += 1;
                }
                None => {
                    // The effect keeps its last pose.
                    self.detach_index(index);
                    self.missing_transform += 1;
                    report.missing_transform += 1;
                }
            }
        }
        scratch.found = found;
        scratch.gone = gone;
        self.sync_scratch = scratch;
        report
    }

    /// The effect of an entity's `Emitter`, once [`VfxWorld::sync_ecs`] has started it.
    pub fn emitter_instance(&self, entity: Entity) -> Option<VfxInstanceId> {
        self.emitters
            .get(&entity.to_bits())
            .map(|link| link.instance)
    }

    /// Ends a running effect's attachment with its `on_end`. Whether it was running.
    fn detach(&mut self, id: VfxInstanceId) -> bool {
        match self.live_index(id) {
            Some(index) => {
                self.detach_index(index);
                true
            }
            None => false,
        }
    }

    fn detach_index(&mut self, index: usize) {
        let Some(instance) = self.slots[index].live.as_mut() else {
            return;
        };
        let mode = instance.attachment.on_end;
        instance.attachment.follow = None;
        instance.attachment.owner = None;
        self.stop_index(index, mode);
    }
}
