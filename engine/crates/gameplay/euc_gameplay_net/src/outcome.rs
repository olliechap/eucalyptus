//! Hit confirms for projectiles and melee (NETC-49): the server's word on a client's projectile
//! or melee fire event, sent as the same [`euc_netcode::FireOutcome`] hitscan fire sends
//! (NETC-32), once the event is judged.
//!
//! Hitscan fire is judged in its tick. A projectile fire event is judged when the last of its
//! projectiles lands or expires, a melee swing when it ends, so the server keeps each such event
//! open in [`PendingOutcomes`] until then:
//! - **Projectiles.** At launch the event opens with its shot numbers and the projectiles that
//!   left the muzzle. Each projectile's fate closes one: an impact the cover rule let damage
//!   counts its target (a replicated entity, with its zone), as a hitscan trace does; a refused
//!   impact, an impact on anything not replicated, and an expiry count none. The last one sends
//!   the outcome.
//! - **Melee.** A swing opens the event when it starts; each target its sweep damages counts,
//!   once, read from the swing's `ShotImpact`s, which the world's events show the tick after
//!   they are sent; so the outcome is sent the tick after the swing ends.
//!
//! The outcome's `tick` is the tick it was judged: the confirm's age bound runs from it, as it
//! does from a hitscan shot's. The relevancy rule and the ring are NETC-32's, unchanged.
//!
//! Events are bounded per client (#709 review S1): at [`MAX_PENDING_PER_CLIENT`] open for one
//! client, that client's oldest is dropped, so one client's fire never evicts another's. An
//! event that is never judged (its pawn lost its client mid-swing, its weapon or projectile
//! despawned another way) is aged out [`MAX_CONFIRM_AGE_TICKS`] after its own length (the
//! projectile's lifetime, the swing's length) has run. Both drop it with no confirm and count it.

use euc_ecs::{Entity, Resource, World};
use euc_gameplay_weapons::ShotImpact;
use euc_netcode::{FireHit, FireHits, FireOutcome, MAX_CONFIRM_AGE_TICKS};
use euc_replication::NetEntity;
use euc_transport::ConnectionId;

/// Open fire events at most for one client; past it that client's oldest is dropped (NETC-49,
/// #709 review S1). The server's fire bucket bounds how fast a client opens them: 64 covers a
/// 600 rpm weapon whose projectiles live 6 s.
pub const MAX_PENDING_PER_CLIENT: usize = 64;

/// A client's projectile or melee fire event the server has not finished judging.
#[derive(Clone, Copy, Debug)]
struct Pending {
    weapon: Entity,
    shooter: ConnectionId,
    slot: u8,
    /// The event's shot numbers, `first..=last`.
    first: u32,
    last: u32,
    /// Projectiles not yet landed or expired; `None` for a swing.
    left: Option<u32>,
    /// Each melee target is counted once, up to `MAX_CONFIRM_HITS`.
    hits: FireHits,
    /// The last tick the event may still be judged; past it, it is aged out unjudged.
    deadline: u64,
    /// Melee: the swing has ended; its last impacts are read, and the outcome sent, next tick.
    ended: bool,
}

/// The server's open projectile and melee fire events (NETC-49).
#[derive(Debug, Default)]
pub struct PendingOutcomes {
    open: Vec<Pending>,
    evicted: u64,
    aged_out: u64,
    /// The targets one swing's impacts hit this tick, kept between ticks so reading them
    /// allocates nothing once it has grown (ECS-34).
    swing_targets: Vec<(NetEntity, u8)>,
}

impl Resource for PendingOutcomes {}

impl PendingOutcomes {
    /// Fire events open.
    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Fire events open for `shooter`'s client.
    pub fn open_for(&self, shooter: ConnectionId) -> usize {
        self.open.iter().filter(|p| p.shooter == shooter).count()
    }

    /// Events dropped unjudged because their client had [`MAX_PENDING_PER_CLIENT`] open.
    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Events dropped unjudged past their deadline.
    pub fn aged_out(&self) -> u64 {
        self.aged_out
    }

    /// Every event dropped with no confirm: [`Self::evicted`] and [`Self::aged_out`].
    pub fn dropped(&self) -> u64 {
        self.evicted + self.aged_out
    }

    fn open(&mut self, pending: Pending) {
        if self.open_for(pending.shooter) >= MAX_PENDING_PER_CLIENT
            && let Some(i) = self.open.iter().position(|p| p.shooter == pending.shooter)
        {
            self.open.remove(i);
            self.evicted += 1;
        }
        self.open.push(pending);
    }

    fn find(&mut self, weapon: Entity, seq: u32) -> Option<usize> {
        self.open
            .iter()
            .position(|p| p.weapon == weapon && (p.first..=p.last).contains(&seq))
    }
}

fn pending(world: &mut World) -> &mut PendingOutcomes {
    if world.resource::<PendingOutcomes>().is_none() {
        world.insert_resource(PendingOutcomes::default());
    }
    world.resource_mut::<PendingOutcomes>().unwrap()
}

/// The last tick an event opened at `tick`, `length` ticks long, may be judged.
fn deadline(tick: u64, length: u64) -> u64 {
    tick.saturating_add(length)
        .saturating_add(MAX_CONFIRM_AGE_TICKS)
}

/// Drops, uncounted for any confirm, every event whose deadline is before `tick` (#709 review
/// S1). The server runs it each tick before its weapons step.
pub(crate) fn expire(world: &mut World, tick: u64) {
    let Some(book) = world.resource_mut::<PendingOutcomes>() else {
        return;
    };
    let before = book.open.len();
    book.open.retain(|p| p.deadline >= tick);
    book.aged_out += (before - book.open.len()) as u64;
}

fn send(world: &mut World, p: &Pending, tick: u64) {
    world.send_event(FireOutcome {
        shooter: p.shooter,
        slot: p.slot,
        first_seq: p.first,
        tick,
        hits: p.hits,
    });
}

/// A hit on `target` in `zone`, as a confirm counts it.
fn fire_hit((target, zone): (NetEntity, u8)) -> FireHit {
    FireHit {
        target,
        zone,
        rank: crate::weapon::zone_rank(zone),
    }
}

/// Opens a projectile fire event: shots `first..=last` of `weapon`, `slot`, fired by
/// `shooter`'s client, with `projectiles` launched, each living at most `lifetime` ticks. None
/// launched sends the outcome at once.
pub(crate) fn open_projectiles(
    world: &mut World,
    (weapon, shooter, slot): (Entity, ConnectionId, u8),
    (first, last): (u32, u32),
    (projectiles, lifetime): (u32, u64),
    tick: u64,
) {
    let p = Pending {
        weapon,
        shooter,
        slot,
        first,
        last,
        left: Some(projectiles),
        hits: FireHits::default(),
        deadline: deadline(tick, lifetime),
        ended: false,
    };
    if projectiles == 0 {
        send(world, &p, tick);
    } else {
        pending(world).open(p);
    }
}

/// One projectile of `weapon`'s shot `seq` landed or expired at `tick`: `hit` is the replicated
/// target and zone an impact damaged, if any. The event's last projectile sends its outcome.
pub(crate) fn projectile_done(
    world: &mut World,
    (weapon, seq): (Entity, u32),
    hit: Option<(NetEntity, u8)>,
    tick: u64,
) {
    let book = pending(world);
    let Some(i) = book.find(weapon, seq) else {
        return;
    };
    let p = &mut book.open[i];
    if let Some(hit) = hit {
        let _ = p.hits.push(fire_hit(hit));
    }
    let left = p.left.map_or(0, |n| n.saturating_sub(1));
    p.left = Some(left);
    if left == 0 {
        let p = book.open.remove(i);
        send(world, &p, tick);
    }
}

/// `weapon`'s open swing, if any: its shot number.
pub(crate) fn open_swing_of(world: &World, weapon: Entity) -> Option<u32> {
    world
        .resource::<PendingOutcomes>()?
        .open
        .iter()
        .find(|p| p.weapon == weapon && p.left.is_none())
        .map(|p| p.first)
}

/// A swing of `weapon` started as shot `seq`, by `shooter`'s client, `length` ticks long: an
/// open swing of the same weapon is sent first.
pub(crate) fn open_swing(
    world: &mut World,
    (weapon, shooter, slot): (Entity, ConnectionId, u8),
    (seq, length): (u32, u64),
    tick: u64,
) {
    send_swing(world, weapon, tick, false);
    pending(world).open(Pending {
        weapon,
        shooter,
        slot,
        first: seq,
        last: seq,
        left: None,
        hits: FireHits::default(),
        deadline: deadline(tick, length),
        ended: false,
    });
}

/// Counts every replicated target `weapon`'s swing `seq` damaged in the impacts the world's
/// events show this tick. The impacts are read in place (`World::events`), not copied, and the
/// targets gathered into the book's own buffer, so a steady tick with open swings allocates
/// nothing (ECS-34, the #709 review's N4).
pub(crate) fn swing_hits_from_impacts(world: &mut World, (weapon, seq): (Entity, u32)) {
    let mut targets = std::mem::take(&mut pending(world).swing_targets);
    targets.clear();
    targets.extend(
        world
            .events::<ShotImpact>()
            .filter(|i| i.weapon == weapon && i.shot_seq == seq && i.target.is_some())
            .filter_map(|i| crate::weapon::claim_target(world, i.hit.entity)),
    );
    for &hit in &targets {
        swing_hit(world, (weapon, seq), hit);
    }
    pending(world).swing_targets = targets;
}

/// `weapon`'s swing `seq` damaged `hit` (a replicated target, with its zone): counted once a
/// target, up to `MAX_CONFIRM_HITS` targets.
pub(crate) fn swing_hit(world: &mut World, (weapon, seq): (Entity, u32), hit: (NetEntity, u8)) {
    let book = pending(world);
    let Some(i) = book.find(weapon, seq) else {
        return;
    };
    let p = &mut book.open[i];
    if p.left.is_some() || p.hits.iter().any(|h| h.target == hit.0) {
        return;
    }
    let _ = p.hits.push(fire_hit(hit));
}

/// `weapon`'s open swing ended this tick: its outcome goes next tick, with its last impacts.
pub(crate) fn swing_ended(world: &mut World, weapon: Entity) {
    if let Some(book) = world.resource_mut::<PendingOutcomes>()
        && let Some(p) = book
            .open
            .iter_mut()
            .find(|p| p.weapon == weapon && p.left.is_none())
    {
        p.ended = true;
    }
}

/// Sends `weapon`'s open swing at `tick`: any open one, or only one that has ended
/// (`only_ended`).
pub(crate) fn send_swing(world: &mut World, weapon: Entity, tick: u64, only_ended: bool) {
    let Some(book) = world.resource_mut::<PendingOutcomes>() else {
        return;
    };
    let Some(i) = book
        .open
        .iter()
        .position(|p| p.weapon == weapon && p.left.is_none() && (p.ended || !only_ended))
    else {
        return;
    };
    let p = book.open.remove(i);
    send(world, &p, tick);
}

/// Open melee swings on a world of their own, each damaging the same targets every tick, for
/// the steady-state allocation count of reading a swing's impacts (ECS-34).
#[cfg(feature = "tools")]
pub struct SwingImpactProbe {
    world: World,
    weapons: Vec<Entity>,
    targets: Vec<Entity>,
}

#[cfg(feature = "tools")]
impl SwingImpactProbe {
    /// The swing's shot number on every weapon.
    const SEQ: u32 = 1;

    /// `swings` clients each mid-swing, every swing's sweep hitting the same `targets`
    /// replicated targets a tick.
    pub fn new(swings: usize, targets: usize) -> Self {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let targets = (0..targets as u32)
            .map(|i| {
                let target = world.spawn();
                let id = NetEntity::new(i + 1, 1).expect("a valid id");
                world.insert(target, euc_replication::NetId(id)).unwrap();
                target
            })
            .collect();
        let weapons = (0..swings as u32)
            .map(|i| {
                let weapon = world.spawn();
                // Long enough never to be aged out while the probe runs.
                open_swing(
                    &mut world,
                    (weapon, ConnectionId(i + 1), 0),
                    (Self::SEQ, u64::MAX / 4),
                    0,
                );
                weapon
            })
            .collect();
        Self {
            world,
            weapons,
            targets,
        }
    }

    /// Sends this tick's impacts and makes them the world's last run's events: the work of the
    /// tick before, outside what [`SwingImpactProbe::run`] counts.
    pub fn prepare(&mut self) {
        for &weapon in &self.weapons {
            for &target in &self.targets {
                self.world.send_event(ShotImpact {
                    weapon,
                    owner: weapon,
                    shot_seq: Self::SEQ,
                    hit: euc_gameplay_weapons::ShotHit {
                        position: euc_math::WorldPos::default(),
                        normal: euc_math::Vec3::ZERO,
                        distance: 1.0,
                        entity: Some(target),
                        material: euc_physics::PhysicsMaterialId::default(),
                    },
                    target: Some(target),
                });
            }
        }
        self.world.run_schedule();
    }

    /// Reads every open swing's impacts, as the server's weapon step does each tick.
    pub fn run(&mut self) {
        for i in 0..self.weapons.len() {
            swing_hits_from_impacts(&mut self.world, (self.weapons[i], Self::SEQ));
        }
    }

    /// The targets counted on each open swing, in the order the swings opened.
    pub fn counted(&self) -> Vec<usize> {
        let book = self.world.resource::<PendingOutcomes>();
        self.weapons
            .iter()
            .map(|w| {
                book.and_then(|b| b.open.iter().find(|p| p.weapon == *w))
                    .map_or(0, |p| p.hits.len())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(i: u32) -> NetEntity {
        NetEntity::new(i, 1).unwrap()
    }

    /// The outcomes sent since the last call, as `(shooter, first_seq, tick, hits)`.
    fn sent(world: &mut World) -> Vec<(ConnectionId, u32, u64, usize)> {
        world.run_schedule();
        world
            .read_events::<FireOutcome>()
            .iter()
            .map(|o| (o.shooter, o.first_seq, o.tick, o.hits.len()))
            .collect()
    }

    /// ECS-34 review C1: a swing counts only its own impacts' targets. The buffer the book keeps
    /// between swings and ticks never carries one swing's targets into another's: two swings
    /// with disjoint targets, then a tick where one hits nothing.
    #[test]
    fn a_swing_counts_only_its_own_impacts() {
        use euc_gameplay_weapons::ShotHit;
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let targets: Vec<Entity> = (1..=4)
            .map(|i| {
                let e = world.spawn();
                world.insert(e, euc_replication::NetId(target(i))).unwrap();
                e
            })
            .collect();
        let (a, b) = (world.spawn(), world.spawn());
        open_swing(&mut world, (a, ConnectionId(1), 0), (1, 600), 0);
        open_swing(&mut world, (b, ConnectionId(2), 0), (1, 600), 0);
        let impact = |weapon: Entity, hit: Entity| ShotImpact {
            weapon,
            owner: weapon,
            shot_seq: 1,
            hit: ShotHit {
                position: euc_math::WorldPos::default(),
                normal: euc_math::Vec3::ZERO,
                distance: 1.0,
                entity: Some(hit),
                material: euc_physics::PhysicsMaterialId::default(),
            },
            target: Some(hit),
        };
        let hits = |world: &World, weapon: Entity| -> Vec<NetEntity> {
            let book = world.resource::<PendingOutcomes>().unwrap();
            let p = book.open.iter().find(|p| p.weapon == weapon).unwrap();
            p.hits.iter().map(|h| h.target).collect()
        };
        // Tick 1: `a` hits targets 1 and 2, `b` targets 3 and 4.
        for (weapon, hit) in [(a, 0), (a, 1), (b, 2), (b, 3)] {
            world.send_event(impact(weapon, targets[hit]));
        }
        world.run_schedule();
        swing_hits_from_impacts(&mut world, (a, 1));
        swing_hits_from_impacts(&mut world, (b, 1));
        assert_eq!(hits(&world, a), [target(1), target(2)]);
        assert_eq!(hits(&world, b), [target(3), target(4)]);
        // Tick 2: `b` hits target 4 again and `a` nothing: neither gains the other's.
        world.send_event(impact(b, targets[3]));
        world.run_schedule();
        swing_hits_from_impacts(&mut world, (b, 1));
        swing_hits_from_impacts(&mut world, (a, 1));
        assert_eq!(hits(&world, a), [target(1), target(2)]);
        assert_eq!(hits(&world, b), [target(3), target(4)]);
    }

    #[test]
    fn a_projectile_event_is_confirmed_at_the_tick_it_is_judged() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let weapon = world.spawn();
        let a = ConnectionId(1);
        // A 4 s projectile, past the confirm's 127-tick age: the outcome carries its landing
        // tick, not its launch tick, so the confirm's age runs from the landing.
        open_projectiles(&mut world, (weapon, a, 0), (5, 5), (1, 240), 10);
        projectile_done(&mut world, (weapon, 5), Some((target(3), 0)), 230);
        assert_eq!(sent(&mut world), [(a, 5, 230, 1)]);
        // A swing: the tick its outcome is sent.
        open_swing(&mut world, (weapon, a, 1), (9, 30), 300);
        swing_hit(&mut world, (weapon, 9), (target(3), 0));
        swing_hit(&mut world, (weapon, 9), (target(3), 0));
        swing_ended(&mut world, weapon);
        send_swing(&mut world, weapon, 331, true);
        assert_eq!(sent(&mut world), [(a, 9, 331, 1)]);
    }

    #[test]
    fn one_client_s_fire_does_not_evict_another_s() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let weapon = world.spawn();
        let other = world.spawn();
        let (quiet, noisy) = (ConnectionId(1), ConnectionId(2));
        open_projectiles(&mut world, (other, quiet, 0), (1, 1), (1, 600), 0);
        let extra = 10;
        for seq in 0..(MAX_PENDING_PER_CLIENT + extra) as u32 {
            open_projectiles(&mut world, (weapon, noisy, 0), (seq, seq), (1, 600), 1);
        }
        let book = world.resource::<PendingOutcomes>().unwrap();
        assert_eq!(book.open_for(noisy), MAX_PENDING_PER_CLIENT);
        assert_eq!(book.open_for(quiet), 1);
        assert_eq!(book.evicted(), extra as u64);
        // The noisy client's oldest went: its first shots land with no confirm, its newest do.
        projectile_done(&mut world, (weapon, 0), None, 50);
        let newest = (MAX_PENDING_PER_CLIENT + extra - 1) as u32;
        projectile_done(&mut world, (weapon, newest), None, 50);
        projectile_done(&mut world, (other, 1), Some((target(7), 2)), 50);
        assert_eq!(
            sent(&mut world),
            [(noisy, newest, 50, 0), (quiet, 1, 50, 1)]
        );
    }

    #[test]
    fn an_event_never_judged_is_aged_out() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let (sword, rocket) = (world.spawn(), world.spawn());
        let a = ConnectionId(1);
        // A swing whose pawn lost its client mid-swing never ends; a projectile despawned
        // another way never lands.
        open_swing(&mut world, (sword, a, 1), (3, 30), 100);
        open_projectiles(&mut world, (rocket, a, 0), (4, 4), (1, 180), 100);
        let swing_last = 100 + 30 + MAX_CONFIRM_AGE_TICKS;
        expire(&mut world, swing_last);
        assert_eq!(world.resource::<PendingOutcomes>().unwrap().len(), 2);
        expire(&mut world, swing_last + 1);
        let book = world.resource::<PendingOutcomes>().unwrap();
        assert_eq!((book.len(), book.aged_out()), (1, 1));
        assert_eq!(open_swing_of(&world, sword), None);
        expire(&mut world, 100 + 180 + MAX_CONFIRM_AGE_TICKS + 1);
        let book = world.resource::<PendingOutcomes>().unwrap();
        assert_eq!((book.len(), book.aged_out(), book.dropped()), (0, 2, 2));
        // Neither is confirmed, and a late fate finds nothing.
        projectile_done(&mut world, (rocket, 4), None, 500);
        assert!(sent(&mut world).is_empty());
    }

    #[test]
    fn a_swing_counts_every_target_up_to_the_confirm_s_limit() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let sword = world.spawn();
        let a = ConnectionId(1);
        open_swing(&mut world, (sword, a, 1), (1, 30), 0);
        for i in 0..40 {
            swing_hit(&mut world, (sword, 1), (target(i % 36), 0));
        }
        send_swing(&mut world, sword, 31, false);
        let max = usize::from(euc_netcode::MAX_CONFIRM_HITS);
        assert_eq!(sent(&mut world), [(a, 1, 31, max)]);
    }
}
