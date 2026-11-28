//! The damage pipeline (GAME-06): one path from a [`DamageRequest`] to health for players, bots
//! and the environment.
//!
//! Requests queue in [`DamageQueue`] (through [`send_damage`]) and `gameplay.damage` applies them
//! once per tick, sorted by `(target, instigator, shot)` so the order never depends on who sent
//! first. Each request goes: resistance by damage type (a type's parents count, so a
//! resistance to `Damage` covers `Damage.Fire`) → armour (`amount * 100 / (100 + armour)` from
//! the target's armour attribute) → hit zone multiplier → the health attribute's base. Then
//! [`Damaged`] is sent, followed by [`Downed`] or [`Killed`] when health reaches zero. Every
//! application is written to the [`DamageLog`].
//!
//! Hit zones come from colliders: a collider entity with a [`HitZoneCollider`] (a capsule on a
//! bone, say) names the pawn it belongs to and its zone; [`resolve_hit`] turns a query hit into
//! the target and zone.

use euc_ecs::{Component, Entity, Event, Resource, World};
use euc_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::{AttributeSet, GameplayClock, TagId, TagRegistry};

/// Where a hit landed on a body.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum HitZone {
    /// No particular zone: environment damage, splash, or a body with one collider.
    #[default]
    Body,
    Head,
    Torso,
    Arm,
    Leg,
}

/// What dealt the damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DamageSource {
    /// A weapon shot, by the shooter's shot sequence number.
    Weapon {
        shot_seq: u32,
    },
    Effect,
    Environment,
    Fall,
    Vehicle,
}

impl DamageSource {
    fn order_key(&self) -> u32 {
        match self {
            DamageSource::Weapon { shot_seq } => *shot_seq,
            _ => 0,
        }
    }
}

/// A request to hurt `target`. `amount` is before the target's resistances, armour and zone;
/// distance falloff is the weapon's to apply before it sends the request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageRequest {
    pub instigator: Option<Entity>,
    pub target: Entity,
    pub amount: f32,
    pub damage_type: TagId,
    pub hit_zone: HitZone,
    pub impulse: Vec3,
    pub source: DamageSource,
}

/// Life state of something that takes damage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifeState {
    #[default]
    Alive,
    /// Out of health but not dead; more damage kills.
    Downed,
    Dead,
}

/// Makes an entity with an [`AttributeSet`] take damage, and says how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DamageTaker {
    /// The attribute damage comes off.
    pub health: String,
    /// The attribute that mitigates damage, if the set has one.
    #[serde(default)]
    pub armour: Option<String>,
    /// Multipliers per zone; a zone not listed takes ×1.
    #[serde(default)]
    pub zone_multipliers: Vec<(HitZone, f32)>,
    /// Multipliers per damage type by tag name; the most specific matching type wins.
    #[serde(default)]
    pub resistances: Vec<(String, f32)>,
    /// When set, the first time health reaches zero the target is downed with this much health
    /// instead of killed.
    #[serde(default)]
    pub downed_health: Option<f32>,
    #[serde(default)]
    pub state: LifeState,
}

impl Default for DamageTaker {
    fn default() -> Self {
        Self {
            health: "health".into(),
            armour: None,
            zone_multipliers: vec![(HitZone::Head, 2.0)],
            resistances: Vec::new(),
            downed_health: None,
            state: LifeState::Alive,
        }
    }
}

impl Component for DamageTaker {}

impl DamageTaker {
    pub fn zone_multiplier(&self, zone: HitZone) -> f32 {
        self.zone_multipliers
            .iter()
            .find(|(z, _)| *z == zone)
            .map_or(1.0, |(_, m)| *m)
    }

    /// The multiplier for `damage_type`: the listed type closest to it (itself, then its parent,
    /// and so on), or ×1.
    pub fn resistance(&self, damage_type: TagId, tags: &TagRegistry) -> f32 {
        let mut at = Some(damage_type);
        while let Some(tag) = at {
            let name = tags.name(tag);
            if let Some((_, m)) = self
                .resistances
                .iter()
                .find(|(n, _)| Some(n.as_str()) == name)
            {
                return *m;
            }
            at = tags.parent(tag);
        }
        1.0
    }
}

/// On a collider entity: the damageable entity it belongs to and the zone it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitZoneCollider {
    pub owner: Entity,
    pub zone: HitZone,
}

impl Component for HitZoneCollider {}

/// The collider for a hit zone: hit-relevant, so physics records its pose for lag compensation
/// and a server rewinds it with its owner (NETC-06).
pub fn hit_zone_collider(shape: euc_physics::ShapeRef) -> euc_physics::Collider {
    euc_physics::Collider {
        hit_relevant: true,
        ..euc_physics::Collider::new(shape)
    }
}

/// `gameplay.hit_zones`, between `physics.pose_colliders` and `physics.sync_in`: a hit zone's
/// collider built without [`hit_zone_collider`] is made hit-relevant, so no hit zone is left out
/// of the rewind.
pub(crate) fn mark_hit_zones(world: &mut World) {
    let zones: Vec<Entity> = world
        .query_filtered::<Entity, euc_ecs::With<HitZoneCollider>>()
        .iter(world)
        .filter(|&e| {
            world
                .get::<euc_physics::Collider>(e)
                .is_some_and(|c| !c.hit_relevant)
        })
        .collect();
    for e in zones {
        if let Some(c) = world.get_mut::<euc_physics::Collider>(e) {
            c.hit_relevant = true;
        }
    }
}

/// The damageable entity and zone a query hit on `hit` means: the owner of a hit-zone collider,
/// or the entity itself when it takes damage. `None` for anything else.
pub fn resolve_hit(world: &World, hit: Entity) -> Option<(Entity, HitZone)> {
    if let Some(z) = world.get::<HitZoneCollider>(hit) {
        return world
            .get::<DamageTaker>(z.owner)
            .is_some()
            .then_some((z.owner, z.zone));
    }
    world
        .get::<DamageTaker>(hit)
        .is_some()
        .then_some((hit, HitZone::Body))
}

/// Requests waiting for this tick's damage pass.
#[derive(Clone, Debug, Default)]
pub struct DamageQueue {
    pending: Vec<DamageRequest>,
}

impl Resource for DamageQueue {}

impl DamageQueue {
    pub fn push(&mut self, request: DamageRequest) {
        self.pending.push(request);
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

/// Queues `request` for this tick's damage pass. Every damage, from a weapon, an effect, a fall
/// or the world, goes this way.
pub fn send_damage(world: &mut World, request: DamageRequest) {
    if world.resource::<DamageQueue>().is_none() {
        world.insert_resource(DamageQueue::default());
    }
    if let Some(q) = world.resource_mut::<DamageQueue>() {
        q.push(request);
    }
}

/// Sent for every request that reached a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Damaged {
    pub target: Entity,
    pub instigator: Option<Entity>,
    /// After resistances, armour and zone.
    pub amount: f32,
    pub damage_type: TagId,
    pub hit_zone: HitZone,
    pub impulse: Vec3,
    pub source: DamageSource,
    pub health_after: f32,
}

impl Event for Damaged {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Downed {
    pub victim: Entity,
    pub by: Option<Entity>,
    pub source: DamageSource,
}

impl Event for Downed {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Killed {
    pub victim: Entity,
    pub killer: Option<Entity>,
    pub source: DamageSource,
}

impl Event for Killed {}

/// One applied request, for kill feeds, replays and anti-cheat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageLogEntry {
    pub tick: u64,
    pub target: Entity,
    pub instigator: Option<Entity>,
    pub requested: f32,
    pub applied: f32,
    pub damage_type: TagId,
    pub hit_zone: HitZone,
    pub source: DamageSource,
    pub state_after: LifeState,
}

/// The match's damage log: the last `capacity` applications.
#[derive(Clone, Debug)]
pub struct DamageLog {
    pub capacity: usize,
    entries: std::collections::VecDeque<DamageLogEntry>,
}

impl Default for DamageLog {
    fn default() -> Self {
        Self {
            capacity: 4096,
            entries: std::collections::VecDeque::new(),
        }
    }
}

impl Resource for DamageLog {}

impl DamageLog {
    pub fn entries(&self) -> impl Iterator<Item = &DamageLogEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn push(&mut self, entry: DamageLogEntry) {
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }
}

/// What a request comes to on `taker` with attributes `set`, before it is applied.
pub fn mitigate(
    request: &DamageRequest,
    taker: &DamageTaker,
    set: &AttributeSet,
    tags: &TagRegistry,
) -> f32 {
    let mut amount = request.amount.max(0.0) * taker.resistance(request.damage_type, tags).max(0.0);
    if let Some(armour) = taker.armour.as_deref().and_then(|a| set.current(a)) {
        amount *= 100.0 / (100.0 + armour.max(0.0));
    }
    amount * taker.zone_multiplier(request.hit_zone).max(0.0)
}

/// Applies every queued request, in `(target, instigator, shot)` order.
pub fn apply_damage(world: &mut World) {
    let mut pending = match world.resource_mut::<DamageQueue>() {
        Some(q) => std::mem::take(&mut q.pending),
        None => return,
    };
    if pending.is_empty() {
        return;
    }
    pending.sort_by(|a, b| {
        (
            a.target.to_bits(),
            a.instigator.map(Entity::to_bits),
            a.source.order_key(),
        )
            .cmp(&(
                b.target.to_bits(),
                b.instigator.map(Entity::to_bits),
                b.source.order_key(),
            ))
    });
    let tags = world.resource::<TagRegistry>().cloned().unwrap_or_default();
    let tick = world.resource::<GameplayClock>().map_or(0, |c| c.tick);
    if world.resource::<DamageLog>().is_none() {
        world.insert_resource(DamageLog::default());
    }
    for request in pending {
        let target = request.target;
        let (Some(mut taker), Some(mut set)) = (
            world.get::<DamageTaker>(target).cloned(),
            world.get::<AttributeSet>(target).cloned(),
        ) else {
            continue;
        };
        if taker.state == LifeState::Dead {
            continue;
        }
        let Some(health_id) = set.id(&taker.health) else {
            continue;
        };
        let applied = mitigate(&request, &taker, &set, &tags);
        let before = set.get(health_id).map_or(0.0, |a| a.base);
        let mut after = (before - applied).max(0.0);
        let mut downed = false;
        let mut killed = false;
        if after <= 0.0 {
            match (taker.state, taker.downed_health) {
                (LifeState::Alive, Some(h)) => {
                    taker.state = LifeState::Downed;
                    after = h;
                    downed = true;
                }
                _ => {
                    taker.state = LifeState::Dead;
                    killed = true;
                }
            }
        }
        let _ = set.set_base(health_id, after);
        let health_after = set.current(&taker.health).unwrap_or(after);
        let state_after = taker.state;
        let _ = world.insert(target, set);
        let _ = world.insert(target, taker);
        world.send_event(Damaged {
            target,
            instigator: request.instigator,
            amount: applied,
            damage_type: request.damage_type,
            hit_zone: request.hit_zone,
            impulse: request.impulse,
            source: request.source,
            health_after,
        });
        if downed {
            world.send_event(Downed {
                victim: target,
                by: request.instigator,
                source: request.source,
            });
        }
        if killed {
            world.send_event(Killed {
                victim: target,
                killer: request.instigator,
                source: request.source,
            });
        }
        if let Some(log) = world.resource_mut::<DamageLog>() {
            log.push(DamageLogEntry {
                tick,
                target,
                instigator: request.instigator,
                requested: request.amount,
                applied,
                damage_type: request.damage_type,
                hit_zone: request.hit_zone,
                source: request.source,
                state_after,
            });
        }
    }
}

/// Brings a downed or dead target back with `health`. False when it takes no damage, has no
/// attribute set, or `health` is not a finite number.
#[euc_reflect::script_api(
    call,
    path = "euc_gameplay::damage::revive",
    attr(capability = "ecs-write")
)]
pub fn revive(#[script_api(context)] world: &mut World, target: Entity, health: f32) -> bool {
    let Some(mut taker) = world.get::<DamageTaker>(target).cloned() else {
        return false;
    };
    let Some(mut set) = world.get::<AttributeSet>(target).cloned() else {
        return false;
    };
    let Some(id) = set.id(&taker.health) else {
        return false;
    };
    if set.set_base(id, health).is_err() {
        return false;
    }
    taker.state = LifeState::Alive;
    let _ = world.insert(target, set);
    let _ = world.insert(target, taker);
    true
}
