//! Live population members (module spec, API sketch "Identity and tiers"; POP-04): the
//! component on every spawned member, the pose population reads back on demotion, the hooks a
//! game gives a member its body and brain through, and the live set.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_math::WorldPos;

use crate::{ActivityRef, AgentId, AgentKind, ArchetypeId, ParkedCar, PopTier, TripEnd};

/// On every spawned population entity. Its `id` and `appearance_seed` stay the agent's for
/// life, across every tier (POP-D1); character rendering reads the tier and the seed. Not
/// `Reflect` yet: `AgentId` is a `u64`, which reflection does not carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopulationMember {
    pub id: AgentId,
    pub kind: AgentKind,
    pub tier: PopTier,
    pub archetype: ArchetypeId,
    pub notable: bool,
    /// The record's seed: appearance and schedule (never the entity id; known trap).
    pub appearance_seed: u64,
    /// What it is doing; written back to the record on demotion, so a brain that changes it
    /// changes what the virtual agent carries on with.
    pub activity: ActivityRef,
    /// The last tick some source saw it.
    pub last_seen_tick: u64,
}

impl Component for PopulationMember {}

/// Where a live member is. Population sets it at promotion; whatever moves the entity (the
/// game's character or vehicle, a minimal-tier mover) keeps it current, and population writes it
/// back to the record on demotion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberPose {
    pub pos: WorldPos,
}

impl Component for MemberPose {}

/// What a live member is, for a game: called while population applies the tick's changes.
/// Every method has a default that does nothing, so an entity with only [`PopulationMember`]
/// and [`MemberPose`] is a valid member.
pub trait MemberHooks: Send + Sync {
    /// Adds the game's components to a member's new entity: a body, a brain, a vehicle.
    fn spawned(&self, world: &mut World, entity: Entity, member: &PopulationMember, pos: WorldPos) {
        let _ = (world, entity, member, pos);
    }

    /// After the member moved between live tiers (brain LOD, crowd impostor).
    fn tier_changed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        let _ = (world, entity, member);
    }

    /// A car of the traffic was struck, or is too damaged to drive on. It has a dynamic body, brakes,
    /// and is traffic no more. Population takes it away a minute after the crash, once nobody looks.
    /// Remove its [`PopulationMember`] to keep it.
    fn crashed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        let _ = (world, entity, member);
    }

    /// A car of the traffic came to the end of its trip: the one its record was on, or the one it
    /// was sent on. Send it on from here with [`crate::send_member`], or take it. Not called for a
    /// member that has no car.
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) {
        let _ = (world, entity, member, end);
    }

    /// Before the member's entity is despawned on demotion.
    fn despawning(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        let _ = (world, entity, member);
    }

    /// A parked car has its entity, at rest: paint it, make it networked, make it one to get into.
    /// Leave its fidelity until somebody gets in: with another it counts as taken at once.
    fn parked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        let _ = (world, entity, car);
    }

    /// Before population despawns a parked car's entity, and, unless [`MemberHooks::drives_off`] says
    /// otherwise, when the car drives off: then the entity stays.
    fn unparked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        let _ = (world, entity, car);
    }

    /// A parked car drives off: the vehicle on `entity` is a car of the traffic from now on, `member`.
    /// It is the same entity if the parked car had one. Else it is new, and `was_parked` is false. If
    /// you do not say otherwise this is `unparked`, for one that had an entity, and then `spawned`.
    fn drives_off(
        &self,
        world: &mut World,
        entity: Entity,
        car: &ParkedCar,
        member: &PopulationMember,
        was_parked: bool,
    ) {
        if was_parked {
            self.unparked(world, entity, car);
        }
        if let Some(at) = world.get::<MemberPose>(entity).copied() {
            self.spawned(world, entity, member, at.pos);
        }
    }
}

/// Hooks that add nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHooks;

impl MemberHooks for NoHooks {}

/// The members in a live tier and their entities, by id. A resource.
#[derive(Clone, Debug, Default)]
pub struct LiveMembers {
    entities: BTreeMap<AgentId, Entity>,
}

impl Resource for LiveMembers {}

impl LiveMembers {
    pub fn entity(&self, id: AgentId) -> Option<Entity> {
        self.entities.get(&id).copied()
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Ascending id.
    pub fn iter(&self) -> impl Iterator<Item = (AgentId, Entity)> + '_ {
        self.entities.iter().map(|(&id, &e)| (id, e))
    }

    pub(crate) fn insert(&mut self, id: AgentId, entity: Entity) {
        self.entities.insert(id, entity);
    }

    pub(crate) fn remove(&mut self, id: AgentId) -> Option<Entity> {
        self.entities.remove(&id)
    }
}
