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
//! Events are bounded: at [`MAX_PENDING_OUTCOMES`] open the oldest is dropped, with no confirm.

use euc_ecs::{Entity, Resource, World};
use euc_netcode::{FireHit, FireHits, FireOutcome};
use euc_replication::NetEntity;
use euc_transport::ConnectionId;

/// Open fire events at most, over every client; past it the oldest is dropped (NETC-49).
pub const MAX_PENDING_OUTCOMES: usize = 256;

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
    hits: FireHits,
    /// Melee: each target is hit once.
    targets: [Option<NetEntity>; 4],
    /// Melee: the swing has ended; its last impacts are read, and the outcome sent, next tick.
    ended: bool,
}

/// The server's open projectile and melee fire events (NETC-49).
#[derive(Debug, Default)]
pub struct PendingOutcomes {
    open: Vec<Pending>,
    dropped: u64,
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

    /// Events dropped unjudged because [`MAX_PENDING_OUTCOMES`] were open.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    fn open(&mut self, pending: Pending) {
        if self.open.len() == MAX_PENDING_OUTCOMES {
            self.open.remove(0);
            self.dropped += 1;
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
/// `shooter`'s client, with `projectiles` launched. None launched sends the outcome at once.
pub(crate) fn open_projectiles(
    world: &mut World,
    (weapon, shooter, slot): (Entity, ConnectionId, u8),
    (first, last): (u32, u32),
    projectiles: u32,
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
        targets: [None; 4],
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

/// A swing of `weapon` started as shot `seq`, by `shooter`'s client: an open swing of the same
/// weapon is sent first.
pub(crate) fn open_swing(
    world: &mut World,
    (weapon, shooter, slot): (Entity, ConnectionId, u8),
    seq: u32,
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
        targets: [None; 4],
        ended: false,
    });
}

/// `weapon`'s swing `seq` damaged `hit` (a replicated target, with its zone): counted once a
/// target.
pub(crate) fn swing_hit(world: &mut World, (weapon, seq): (Entity, u32), hit: (NetEntity, u8)) {
    let book = pending(world);
    let Some(i) = book.find(weapon, seq) else {
        return;
    };
    let p = &mut book.open[i];
    if p.left.is_some() || p.targets.contains(&Some(hit.0)) {
        return;
    }
    if let Some(slot) = p.targets.iter_mut().find(|t| t.is_none()) {
        *slot = Some(hit.0);
        let _ = p.hits.push(fire_hit(hit));
    }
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
