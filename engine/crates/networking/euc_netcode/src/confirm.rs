//! Hit confirms (NETC-32): the server's word on each of a shooter's fire events reaches the
//! shooter in the timing report, beside it in replication's owner slot.
//!
//! Gameplay sends a [`FireOutcome`] for each fire event it judges: one weapon's shots in one
//! tick, every pellet the server's own trace dealt damage with, and the entity each hit. The
//! server's netcode keeps a [`ConfirmRing`] per connection. At each send it drops the confirms
//! the client has acked a snapshot carrying, turns the tick's outcomes into [`HitConfirm`]s
//! (counting a pellet only when its target was in the shooter's replicated view), and writes
//! every confirm still held into the report, so each repeats until it is acked. The client
//! records each confirm once and sends [`HitConfirmed`].

use std::collections::VecDeque;

use euc_replication::NetEntity;
use euc_transport::ConnectionId;

use crate::{HitConfirm, HitConfirms, MAX_CONFIRM_HITS, MAX_CONFIRM_SLOT, MAX_HIT_CONFIRMS};

/// Ticks after its fire event was judged (its `FireOutcome::tick`) that a confirm may still be
/// sent (the NETC-32 ruling's age bound). One older is dropped and counted in [`ConfirmRing::overflowed`].
pub const MAX_CONFIRM_AGE_TICKS: u64 = 127;

/// Server-local: one fire event of a client's weapon, as the server judged it (NETC-32). Never
/// sent as it is; netcode turns it into a [`HitConfirm`] for its shooter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireOutcome {
    pub shooter: ConnectionId,
    /// The weapon slot, 0 to 7.
    pub slot: u8,
    /// The fire event's first shot number (the weapon's `shot_seq`).
    pub first_seq: u32,
    /// The server tick it was judged at: the tick it fired for hitscan, the tick its last
    /// projectile landed or expired, or the tick after its swing ended (NETC-49). The confirm's
    /// age bound runs from it.
    pub tick: u64,
    /// The pellets whose damage the server applied: the entity each hit, the zone, and the
    /// zone's rank for the confirm's best zone (gameplay's; higher is better).
    pub hits: FireHits,
}

impl euc_ecs::Event for FireOutcome {}

/// A fire event's damaging pellets, at most [`MAX_CONFIRM_HITS`], held inline.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireHits {
    len: u8,
    items: [Option<FireHit>; MAX_CONFIRM_HITS as usize],
}

/// One damaging pellet of a fire event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FireHit {
    pub target: NetEntity,
    /// 0 to 7 (gameplay's `HitZone` order).
    pub zone: u8,
    /// How good a hit the zone is, for the confirm's best zone: higher is better.
    pub rank: u8,
}

impl FireHits {
    /// Adds a pellet's hit; false, and nothing changes, once it holds [`MAX_CONFIRM_HITS`].
    pub fn push(&mut self, hit: FireHit) -> bool {
        let Some(slot) = self.items.get_mut(usize::from(self.len)) else {
            return false;
        };
        *slot = Some(hit);
        self.len += 1;
        true
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = FireHit> + '_ {
        self.items[..usize::from(self.len)]
            .iter()
            .flatten()
            .copied()
    }
}

impl FireOutcome {
    /// The shooter's confirm: the pellets whose target `visible` says its client had in view,
    /// and the best zone among them (the highest rank; the lower zone on a tie). A hit on a
    /// target it may not see reads as no hit.
    pub fn confirm(&self, mut visible: impl FnMut(NetEntity) -> bool) -> HitConfirm {
        let mut hits = 0u8;
        let mut best: Option<(u8, std::cmp::Reverse<u8>)> = None;
        for h in self.hits.iter() {
            if visible(h.target) {
                hits += 1;
                let key = (h.rank, std::cmp::Reverse(h.zone));
                best = Some(best.map_or(key, |b| b.max(key)));
            }
        }
        HitConfirm {
            slot: self.slot.min(MAX_CONFIRM_SLOT),
            shot: self.first_seq as u8,
            hits,
            zone: best.map_or(0, |(_, std::cmp::Reverse(z))| {
                z.min(crate::MAX_CONFIRM_ZONE)
            }),
        }
    }
}

/// The client's record of a fire event's confirm (NETC-32), delivered once per confirm however
/// often it repeats: into the client's [`HitConfirmInbox`], which a hit marker drains once a
/// frame, and as an event, which only the tick systems of the frame it arrives in see (each tick
/// flips the event buffers, so a frame of two ticks clears it before the frame ends). It names
/// no target. Gameplay matches it to its own shot by slot and the low 8 bits of the shot number.
/// Hitscan, projectile and melee fire are all confirmed (NETC-32, NETC-49).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HitConfirmed {
    /// The weapon slot, 0 to 7.
    pub slot: u8,
    /// The low 8 bits of the fire event's first shot number.
    pub shot: u8,
    /// The pellets that hit; 0 is no hit.
    pub hits: u8,
    /// The best zone they hit, when any did.
    pub zone: Option<u8>,
    /// The server tick of the report that first carried it here.
    pub server_tick: u64,
}

impl euc_ecs::Event for HitConfirmed {}

/// At most this many confirms wait in a [`HitConfirmInbox`]; past it the oldest is dropped.
pub const HIT_CONFIRM_INBOX_CAP: usize = 64;

/// The client's undrained hit confirms (NETC-32 review M8): a world resource the client plugin
/// keeps. Netcode pushes each [`HitConfirmed`] as it arrives, whatever ticks the frame runs; a
/// hit marker, presentation or a soak drains it, once a frame or whenever it likes. Bounded: at
/// [`HIT_CONFIRM_INBOX_CAP`] the oldest is dropped and counted. Allocates nothing once made.
#[derive(Clone, Debug)]
pub struct HitConfirmInbox {
    queue: VecDeque<HitConfirmed>,
    dropped: u64,
}

impl euc_ecs::Resource for HitConfirmInbox {}

impl Default for HitConfirmInbox {
    fn default() -> Self {
        Self {
            queue: VecDeque::with_capacity(HIT_CONFIRM_INBOX_CAP),
            dropped: 0,
        }
    }
}

impl HitConfirmInbox {
    /// Adds a confirm; a full inbox drops its oldest first.
    pub fn push(&mut self, confirm: HitConfirmed) {
        if self.queue.len() == HIT_CONFIRM_INBOX_CAP {
            self.queue.pop_front();
            self.dropped += 1;
        }
        self.queue.push_back(confirm);
    }

    /// Takes every confirm waiting, oldest first.
    pub fn drain(&mut self) -> impl Iterator<Item = HitConfirmed> + '_ {
        self.queue.drain(..)
    }

    /// Confirms waiting.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Confirms dropped undrained because the inbox was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    confirm: HitConfirm,
    /// The tick its fire event was judged.
    tick: u64,
    /// The send tick of the first report that carried it.
    first_sent: Option<u64>,
}

/// One connection's confirms not yet acked, oldest first: at most [`MAX_HIT_CONFIRMS`].
#[derive(Debug)]
pub struct ConfirmRing {
    pending: VecDeque<Pending>,
    overflowed: u64,
}

impl Default for ConfirmRing {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfirmRing {
    pub fn new() -> Self {
        Self {
            pending: VecDeque::with_capacity(MAX_HIT_CONFIRMS),
            overflowed: 0,
        }
    }

    /// Drops the confirms a snapshot the client acked carried: those first sent at or before
    /// `acked` (the newest acked snapshot that carried the owner slot, whose report held every
    /// confirm sent since and not yet dropped). Then drops, and counts, those older than
    /// [`MAX_CONFIRM_AGE_TICKS`] at `now`.
    pub fn settle(&mut self, acked: Option<u64>, now: u64) {
        if let Some(acked) = acked {
            self.pending
                .retain(|p| p.first_sent.is_none_or(|sent| sent > acked));
        }
        let before = self.pending.len();
        self.pending
            .retain(|p| now.saturating_sub(p.tick) <= MAX_CONFIRM_AGE_TICKS);
        self.overflowed += (before - self.pending.len()) as u64;
    }

    /// Holds `confirm` for the fire event judged at `tick`. A full ring drops its oldest, counted.
    pub fn push(&mut self, confirm: HitConfirm, tick: u64) {
        if self.pending.len() == MAX_HIT_CONFIRMS {
            self.pending.pop_front();
            self.overflowed += 1;
        }
        self.pending.push_back(Pending {
            confirm,
            tick,
            first_sent: None,
        });
    }

    /// Writes every confirm held into `out`, oldest first, noting `now` as the send of each
    /// new one.
    pub fn fill(&mut self, out: &mut HitConfirms, now: u64) {
        out.clear();
        for p in &mut self.pending {
            p.first_sent.get_or_insert(now);
            out.push(p.confirm);
        }
    }

    /// Confirms held, not yet acked.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Confirms dropped unacked: pushed out by newer ones, or past the age bound. 0 at the
    /// gate's link (the soak's bar).
    pub fn overflowed(&self) -> u64 {
        self.overflowed
    }
}

/// The client's record of the confirms it has sent on (NETC-32): a repeat of one is not sent
/// again. A confirm repeats only while its fire event's judging tick is within
/// [`MAX_CONFIRM_AGE_TICKS`] of the report's server tick, so each is remembered until the server tick is past that.
#[derive(Debug)]
pub struct ConfirmSeen {
    /// `(slot, shot, server tick first seen)`, oldest first.
    seen: VecDeque<(u8, u8, u64)>,
}

/// The confirms the client remembers at once; past it the oldest is forgotten (a repeat of it
/// would be sent twice). 256 is 2 a tick over the age bound.
pub const CONFIRM_SEEN_CAP: usize = 256;

impl Default for ConfirmSeen {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfirmSeen {
    pub fn new() -> Self {
        Self {
            seen: VecDeque::with_capacity(CONFIRM_SEEN_CAP),
        }
    }

    /// The report at `server_tick` carried `confirms`: each one not seen before is passed to
    /// `send`, once.
    pub fn take(
        &mut self,
        server_tick: u64,
        confirms: &HitConfirms,
        mut send: impl FnMut(HitConfirmed),
    ) {
        // A repeat comes at most MAX_CONFIRM_AGE_TICKS after its fire event was judged, which
        // is no later than its first arrival.
        while self
            .seen
            .front()
            .is_some_and(|(.., at)| server_tick.saturating_sub(*at) > MAX_CONFIRM_AGE_TICKS)
        {
            self.seen.pop_front();
        }
        for c in confirms.as_slice() {
            if self
                .seen
                .iter()
                .any(|(slot, shot, _)| *slot == c.slot && *shot == c.shot)
            {
                continue;
            }
            if self.seen.len() == CONFIRM_SEEN_CAP {
                self.seen.pop_front();
            }
            self.seen.push_back((c.slot, c.shot, server_tick));
            send(HitConfirmed {
                slot: c.slot,
                shot: c.shot,
                hits: c.hits,
                zone: c.hit().then_some(c.zone),
                server_tick,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirm(shot: u8) -> HitConfirm {
        HitConfirm {
            slot: 1,
            shot,
            hits: 0,
            zone: 0,
        }
    }

    fn sent(ring: &mut ConfirmRing, now: u64) -> Vec<u8> {
        let mut out = HitConfirms::NONE;
        ring.fill(&mut out, now);
        out.as_slice().iter().map(|c| c.shot).collect()
    }

    /// A confirm repeats in every report until a snapshot that carried it is acked; one first
    /// sent after the acked snapshot stays.
    #[test]
    fn a_confirm_repeats_until_acked() {
        let mut ring = ConfirmRing::new();
        ring.push(confirm(1), 10);
        assert_eq!(sent(&mut ring, 10), [1]);
        ring.settle(None, 11);
        assert_eq!(sent(&mut ring, 11), [1]);
        ring.push(confirm(2), 12);
        assert_eq!(sent(&mut ring, 12), [1, 2]);
        // The client acked the snapshot of tick 11: it carried 1, not 2.
        ring.settle(Some(11), 13);
        assert_eq!(sent(&mut ring, 13), [2]);
        ring.settle(Some(13), 14);
        assert!(sent(&mut ring, 14).is_empty());
        assert_eq!(ring.overflowed(), 0);
    }

    /// A lost snapshot's confirm is in the next one: nothing acked, it is still held.
    #[test]
    fn a_lost_snapshots_confirm_arrives_in_the_next() {
        let mut ring = ConfirmRing::new();
        ring.push(confirm(5), 20);
        assert_eq!(sent(&mut ring, 20), [5]);
        // Tick 20's snapshot is lost; the newest acked is older.
        ring.settle(Some(19), 21);
        assert_eq!(sent(&mut ring, 21), [5]);
        ring.settle(Some(21), 22);
        assert!(ring.is_empty());
    }

    /// Nine unacked confirms: the oldest is pushed out and counted once. One past the age
    /// bound is dropped and counted too.
    #[test]
    fn nine_unacked_confirms_count_one_overflow() {
        let mut ring = ConfirmRing::new();
        let mut out = HitConfirms::NONE;
        for shot in 0..9 {
            ring.push(confirm(shot), 30 + u64::from(shot));
            ring.fill(&mut out, 30 + u64::from(shot));
        }
        assert_eq!(ring.len(), MAX_HIT_CONFIRMS);
        assert_eq!(ring.overflowed(), 1);
        assert_eq!(sent(&mut ring, 40), [1, 2, 3, 4, 5, 6, 7, 8]);
        // At tick 31 + 127 + 1 the confirm of tick 31 is too old.
        ring.settle(None, 31 + MAX_CONFIRM_AGE_TICKS + 1);
        assert_eq!(ring.overflowed(), 2);
        assert_eq!(sent(&mut ring, 160), [2, 3, 4, 5, 6, 7, 8]);
    }

    /// The client sends each confirm once however often it repeats, and forgets it once it can
    /// no longer repeat.
    #[test]
    fn the_client_deduplicates_repeats() {
        let mut seen = ConfirmSeen::new();
        let mut got = Vec::new();
        let mut report = HitConfirms::NONE;
        report.push(confirm(7));
        for tick in 100..110 {
            seen.take(tick, &report, |c| got.push(c));
        }
        report.push(HitConfirm {
            slot: 1,
            shot: 8,
            hits: 3,
            zone: 2,
        });
        seen.take(111, &report, |c| got.push(c));
        assert_eq!(
            got,
            [
                HitConfirmed {
                    slot: 1,
                    shot: 7,
                    hits: 0,
                    zone: None,
                    server_tick: 100
                },
                HitConfirmed {
                    slot: 1,
                    shot: 8,
                    hits: 3,
                    zone: Some(2),
                    server_tick: 111
                }
            ]
        );
        // Long after, the same slot and shot is a new fire event (its number wrapped).
        let mut again = HitConfirms::NONE;
        again.push(confirm(7));
        seen.take(100 + MAX_CONFIRM_AGE_TICKS + 1, &again, |c| got.push(c));
        assert_eq!(got.len(), 3);
    }

    /// The leak bound (NETC-32 ruling L2.3): a hit on a target the shooter's client does not
    /// have in view reads as no hit; the zone is the best of the visible hits only.
    #[test]
    fn a_hit_on_a_withheld_target_reads_as_no_hit() {
        let seen = NetEntity::new(1, 0).unwrap();
        let withheld = NetEntity::new(2, 0).unwrap();
        let hit = |target, zone, rank| FireHit { target, zone, rank };
        let mut hits = FireHits::default();
        // The withheld target's hit is the best zone, and must not show.
        hits.push(hit(withheld, 1, 9));
        hits.push(hit(seen, 3, 1));
        hits.push(hit(seen, 2, 4));
        let outcome = FireOutcome {
            shooter: ConnectionId(1),
            slot: 2,
            first_seq: 0x1_05,
            tick: 50,
            hits,
        };
        let c = outcome.confirm(|n| n == seen);
        assert_eq!(
            c,
            HitConfirm {
                slot: 2,
                shot: 5,
                hits: 2,
                zone: 2
            },
            "the best visible zone, by rank"
        );
        let blind = outcome.confirm(|n| n != seen && n != withheld);
        assert_eq!(
            blind,
            HitConfirm {
                slot: 2,
                shot: 5,
                hits: 0,
                zone: 0
            }
        );
        // Only the withheld target was hit: exactly a miss.
        let mut only = FireHits::default();
        only.push(hit(withheld, 1, 9));
        let o = FireOutcome {
            hits: only,
            ..outcome
        };
        assert_eq!(o.confirm(|n| n == seen), outcome.confirm(|_| false));
    }

    /// The client's record names no target, claim, reason or claimed zone.
    #[test]
    fn hit_confirmed_carries_no_target() {
        let HitConfirmed {
            slot,
            shot,
            hits,
            zone,
            server_tick,
        } = HitConfirmed {
            slot: 0,
            shot: 0,
            hits: 0,
            zone: None,
            server_tick: 0,
        };
        assert_eq!((slot, shot, hits, zone, server_tick), (0, 0, 0, None, 0));
    }
}
