//! Late claims, verdict only (NETC-25 PR 2; plan revision 3 and its ruling, L1 to L16).
//!
//! A frame that reaches the server after its tick ran synthesised is never applied, but the
//! buffer hands its hit claims over ([`euc_netcode::LateClaims`]). Here they are matched to a shot
//! the server already fired, and judged against the values the server stored at that shot's
//! tick: no re-trace, no new aim, and damage, health and every replicated component are never
//! touched. The verdict goes out as [`HitResolved`] with its `late_by_ticks`.
//!
//! - **The window `h`** is the rewind window (`netcode.max_rewind_ms`, 16 ticks at 250 ms and
//!   60 Hz), stored on each queued claim and record when made; the client cannot change it.
//! - **Records** are kept only for shots the server fired with no claim on a synthesised tick,
//!   or on the first real tick after a synthesised run, and for overdrawn shots (FireRate) on
//!   those ticks. Each stores its synthesised run's first tick.
//! - **Matching.** A claim `(T, c)` matches a record `r` only with the same slot and shot byte,
//!   `r.run_start ≤ T ≤ r.tick ≤ T + h` (so `r.tick` is at most the first real tick after `T`),
//!   and `r` unmatched. The oldest candidate wins. Matching is by event: a newly queued claim
//!   against every record, and the tick's new records against the queue, so a tick with nothing
//!   new does no work; each side is at most a few dozen entries, scanned in order.
//! - **Accounting** (the Resolution of 2026-11-19 as amended on 2026-11-20): a claim with no
//!   verdict is classified once, by a ring of the client's recently fired shots. `expired` only
//!   when it names a shot fired with no claim inside its own match window (a shot a record was
//!   made for, `run_start ≤ T ≤ tick ≤ T + h`), once per shot; `duplicate` only for the input
//!   buffer's repeat copies of a frame; every other claim is `unmatched`, which also counts in
//!   ACHT-01's `unmatched`, as on time. Claims dropped by any clear are classified first. See
//!   [`euc_netcode::LateClaimCounts`].
//! - **Bounds.** Per client: `4·h` queued claims, `4·(h + 1)` records and `4·(2h + 1)` fired
//!   shots, all allocated when the client is first seen; a full queue lets its oldest go,
//!   classified and counted `overflow`.
//! - **Lifecycle.** A client's queue, records and ring are cleared when it leaves, when its pawn
//!   changes (respawn or a new owner), when its weapon entity goes, and when the buffer counts a
//!   resync-sized timing report.

use std::collections::BTreeMap;

use euc_ecs::{Entity, Resource, World};
use euc_netcode::{
    HitRejectReason, HitResolved, HitTrace, HitVerdict, LagCompensator, LateClaimFate, ShotClaim,
    ViewCheck, MAX_CLAIMS_PER_FRAME,
};
use euc_replication::NetEntity;
use euc_transport::ConnectionId;

/// The largest window accepted, in ticks: a cap on the per-client allocation whatever the
/// configured rewind window.
const MAX_WINDOW_TICKS: u64 = 64;

/// What the on-time verdict would have read, stored at the shot's tick.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stored {
    pub server: Option<(NetEntity, u8)>,
    pub origin_cm: [i16; 3],
    pub check: ViewCheck,
    pub covered: bool,
    pub rewind_ms: f32,
    pub tolerance_cm: f32,
    /// The trace a `Confirmed` or `Adjusted` verdict carries, as on time.
    pub trace: Option<HitTrace>,
}

// Records are kept in a ring allocated once, and nearly every one is `Traced`.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Kind {
    Traced(Stored),
    /// The shot overdrew its weapon's fire bucket: its claim is `Rejected(FireRate)`.
    Overdrawn,
}

#[derive(Clone, Copy, Debug)]
struct Record {
    tick: u64,
    run_start: u64,
    h: u64,
    weapon: Entity,
    slot: u8,
    shot_seq: u32,
    kind: Kind,
}

#[derive(Clone, Copy, Debug)]
struct Queued {
    tick: u64,
    h: u64,
    claim: ShotClaim,
}

#[derive(Clone, Copy, Debug)]
struct Fired {
    tick: u64,
    slot: u8,
    shot: u8,
    claimed: bool,
    /// The run start of the record made for it: `Some` when the shot was fired with no claim on
    /// an eligible tick, so a late claim could have matched it.
    record_run: Option<u64>,
    /// A late claim with no verdict was counted `expired` against it: it takes no second.
    expired: bool,
}

/// Claims classified by a clear, counted at the next `settle` (where the compensator is).
#[derive(Clone, Copy, Debug, Default)]
struct Dropped {
    expired: u32,
    unmatched: u32,
}

impl Dropped {
    fn count(&mut self, lag: &mut LagCompensator, conn: ConnectionId) {
        for _ in 0..self.expired {
            lag.note_late_claim(conn, LateClaimFate::Expired, false);
        }
        for _ in 0..self.unmatched {
            lag.note_late_claim(conn, LateClaimFate::Unmatched, false);
        }
        *self = Self::default();
    }
}

#[derive(Debug)]
struct ClientBook {
    pawn: Entity,
    /// The first tick of the synthesised run the previous tick was in; `None` after a real one.
    run: Option<u64>,
    /// This tick's run start for new records: `Some` on a synthesised tick or the first real
    /// tick after a run.
    eligible: Option<u64>,
    resync_reports: u64,
    h: u64,
    queue: Vec<Queued>,
    records: Vec<Record>,
    /// Records made this tick start here.
    new_records: usize,
    fired: Vec<Fired>,
    fired_next: usize,
    /// Queued claims a clear classified, not yet counted.
    dropped: Dropped,
}

impl ClientBook {
    fn new(pawn: Entity, h: u64, resync_reports: u64) -> Self {
        let per = MAX_CLAIMS_PER_FRAME;
        let h = h.clamp(1, MAX_WINDOW_TICKS) as usize;
        Self {
            pawn,
            run: None,
            eligible: None,
            resync_reports,
            h: h as u64,
            queue: Vec::with_capacity(per * h),
            records: Vec::with_capacity(per * (h + 1)),
            new_records: 0,
            fired: Vec::with_capacity(per * (2 * h + 1)),
            fired_next: 0,
            dropped: Dropped::default(),
        }
    }

    /// Classifies every queued claim before a clear lets it go (the amendment: claims dropped by
    /// any clear are classified first).
    fn classify_queue(&mut self) {
        let queue = std::mem::take(&mut self.queue);
        for q in &queue {
            match self.classify(&q.claim, q.tick, q.h) {
                LateClaimFate::Expired => self.dropped.expired += 1,
                _ => self.dropped.unmatched += 1,
            }
        }
        self.queue = queue;
        self.queue.clear();
    }

    fn clear(&mut self) {
        self.classify_queue();
        self.run = None;
        self.eligible = None;
        self.queue.clear();
        self.records.clear();
        self.new_records = 0;
        self.fired.clear();
        self.fired_next = 0;
    }

    fn note_fired(
        &mut self,
        tick: u64,
        slot: u8,
        shot_seq: u32,
        claimed: bool,
        record_run: Option<u64>,
    ) {
        let entry = Fired {
            tick,
            slot,
            shot: shot_seq as u8,
            claimed,
            record_run,
            expired: false,
        };
        if self.fired.len() < self.fired.capacity() {
            self.fired.push(entry);
        } else if !self.fired.is_empty() {
            self.fired[self.fired_next] = entry;
            self.fired_next = (self.fired_next + 1) % self.fired.len();
        }
    }

    fn mark_claimed(&mut self, tick: u64, slot: u8, shot_seq: u32) {
        let shot = shot_seq as u8;
        if let Some(f) = self
            .fired
            .iter_mut()
            .find(|f| f.tick == tick && f.slot == slot && f.shot == shot)
        {
            f.claimed = true;
        }
    }

    /// A claim that got no verdict (the amendment's (d)): `Expired` when it names a shot fired
    /// with no claim in its own match window that no claim was counted `expired` against yet,
    /// which it then takes; otherwise `Unmatched`, as on time. Never `Duplicate`: that is only the
    /// buffer's repeat copies, counted where they arrive.
    fn classify(&mut self, claim: &ShotClaim, tick: u64, h: u64) -> LateClaimFate {
        let found = self
            .fired
            .iter_mut()
            .filter(|f| {
                f.slot == claim.slot
                    && f.shot == claim.shot
                    && !f.claimed
                    && !f.expired
                    && f.record_run.is_some_and(|run| run <= tick)
                    && tick <= f.tick
                    && f.tick <= tick.saturating_add(h)
            })
            .min_by_key(|f| f.tick);
        match found {
            Some(f) => {
                f.expired = true;
                LateClaimFate::Expired
            }
            None => LateClaimFate::Unmatched,
        }
    }

    /// The oldest unmatched record from `from` on that `(T, claim)` may match.
    fn candidate(&self, claim: &ShotClaim, tick: u64, h: u64, from: usize) -> Option<usize> {
        self.records
            .iter()
            .enumerate()
            .skip(from)
            .filter(|(_, r)| {
                r.slot == claim.slot
                    && r.shot_seq as u8 == claim.shot
                    && r.run_start <= tick
                    && tick <= r.tick
                    && r.tick <= tick.saturating_add(h.min(r.h))
            })
            .min_by_key(|(i, r)| (r.tick, *i))
            .map(|(i, _)| i)
    }
}

/// Every client's late-claim state, on the server only.
#[derive(Debug, Default)]
pub(crate) struct LateClaimBook {
    clients: BTreeMap<ConnectionId, ClientBook>,
    /// This tick's verdicts, their events, and its client-owned pawns, reused tick to tick.
    judged: Vec<Judged>,
    sent: Vec<HitResolved>,
    owned: Vec<(ConnectionId, Entity)>,
    /// How many verdicts the last `settle` sent.
    sent_last: usize,
    /// Classified claims of books dropped since the last settle, to count there.
    dropped: Vec<(ConnectionId, Dropped)>,
}

/// Where the server keeps the book between ticks: taking it out and putting it back moves the
/// box, so a steady tick allocates nothing for it.
#[derive(Debug, Default)]
pub(crate) struct LateClaimSlot(pub(crate) Option<Box<LateClaimBook>>);

impl Resource for LateClaimSlot {}

impl LateClaimSlot {
    /// The book, out of the world for the weapons step.
    pub(crate) fn take(world: &mut World) -> Box<LateClaimBook> {
        world
            .resource_mut::<LateClaimSlot>()
            .and_then(|s| s.0.take())
            .unwrap_or_default()
    }

    /// The book, back into the world.
    pub(crate) fn put(world: &mut World, book: Box<LateClaimBook>) {
        match world.resource_mut::<LateClaimSlot>() {
            Some(slot) => slot.0 = Some(book),
            None => world.insert_resource(LateClaimSlot(Some(book))),
        }
    }
}

/// One verdict to send, after the books are done.
#[derive(Debug)]
struct Judged {
    conn: ConnectionId,
    record: Record,
    claim: ShotClaim,
    delay: u64,
}

impl LateClaimBook {
    /// Before the weapons step on server tick `tick`: each client's book for its pawn this
    /// tick, cleared on the lifecycle events, and this tick's eligibility for new records.
    pub(crate) fn begin(
        &mut self,
        world: &World,
        inputs: Option<&euc_netcode::ServerInputs>,
        pawns: &[Entity],
        tick: u64,
    ) {
        // No plugin take, or a window of 0: late claims are off, and nothing is kept.
        let Some(inputs) = inputs.filter(|i| i.late_claim_ticks > 0) else {
            for (&conn, book) in &mut self.clients {
                book.classify_queue();
                if book.dropped.expired + book.dropped.unmatched > 0 {
                    self.dropped.push((conn, book.dropped));
                }
            }
            self.clients.clear();
            return;
        };
        let h = inputs.late_claim_ticks;
        let mut owned = std::mem::take(&mut self.owned);
        owned.clear();
        owned.extend(
            pawns
                .iter()
                .filter_map(|&p| crate::weapon::client_owner(world, p).map(|c| (c, p))),
        );
        let dropped = &mut self.dropped;
        self.clients.retain(|c, book| {
            let keep = owned.iter().any(|(o, _)| o == c) && inputs.timing.contains_key(c);
            if !keep {
                // A client that leaves or no longer owns a pawn: its queue is classified now,
                // and counted at the next settle.
                book.classify_queue();
                let d = book.dropped;
                if d.expired + d.unmatched > 0 {
                    dropped.push((*c, d));
                }
            }
            keep
        });
        for &(conn, pawn) in &owned {
            let resyncs = inputs.stats.get(&conn).map_or(0, |s| s.resync_reports);
            let book = self
                .clients
                .entry(conn)
                .or_insert_with(|| ClientBook::new(pawn, h, resyncs));
            if book.pawn != pawn || book.resync_reports != resyncs {
                book.clear();
                book.pawn = pawn;
                book.resync_reports = resyncs;
            }
            let real = inputs
                .timing
                .get(&conn)
                .is_some_and(|t| t.real && t.tick == tick);
            book.eligible = if real {
                book.run
            } else {
                Some(book.run.unwrap_or(tick))
            };
            book.new_records = book.records.len();
        }
        self.owned = owned;
    }

    /// A shot of `conn`'s the server fired this tick: `claim` says whether an on-time claim
    /// matched it. An unclaimed one on an eligible tick gets a record.
    pub(crate) fn fired(
        &mut self,
        conn: ConnectionId,
        tick: u64,
        (weapon, slot, shot_seq): (Entity, u8, u32),
        claimed: bool,
        kind: Option<Kind>,
    ) {
        let Some(book) = self.clients.get_mut(&conn) else {
            return;
        };
        let record_run = book.eligible.filter(|_| !claimed && kind.is_some());
        book.note_fired(tick, slot, shot_seq, claimed, record_run);
        let (Some(run_start), Some(kind)) = (record_run, kind) else {
            return;
        };
        if book.records.len() >= book.records.capacity() {
            // Records outlive the window only until the next settle; the oldest goes.
            book.records.remove(0);
            book.new_records = book.new_records.saturating_sub(1);
        }
        let h = book.h;
        book.records.push(Record {
            tick,
            run_start,
            h,
            weapon,
            slot,
            shot_seq,
            kind,
        });
    }

    /// After the weapons step on server tick `tick`: new records against the queue, this
    /// tick's late claims against the records, then expiry. Sends each verdict and counts every
    /// claim once.
    pub(crate) fn settle(
        &mut self,
        world: &mut World,
        inputs: Option<&euc_netcode::ServerInputs>,
        tick: u64,
    ) {
        let Some(inputs) = inputs else {
            return;
        };
        // A record whose weapon is gone clears the client (L8).
        for book in self.clients.values_mut() {
            if book.records.iter().any(|r| !world.is_alive(r.weapon)) {
                book.clear();
            }
        }
        // The compensator is borrowed in place: taking it out and back would box it each tick.
        let Some(lag) = world.resource_mut::<LagCompensator>() else {
            return;
        };
        for (conn, mut d) in self.dropped.drain(..) {
            d.count(lag, conn);
        }
        let mut judged = std::mem::take(&mut self.judged);
        judged.clear();
        for (&conn, book) in &mut self.clients {
            book.dropped.count(lag, conn);
            // The tick's new records against the queued claims, oldest claim first: older
            // records were tried when each claim was queued.
            let from = book.new_records;
            let mut i = 0;
            while i < book.queue.len() {
                let q = book.queue[i];
                match book.candidate(&q.claim, q.tick, q.h, from) {
                    Some(r) => {
                        let record = book.records.remove(r);
                        book.queue.remove(i);
                        book.mark_claimed(record.tick, record.slot, record.shot_seq);
                        judged.push(Judged {
                            conn,
                            record,
                            claim: q.claim,
                            delay: tick - q.tick,
                        });
                    }
                    None => i += 1,
                }
            }
            // This tick's late claims.
            for late in inputs.late_claims.get(&conn).map_or(&[][..], Vec::as_slice) {
                for claim in late.claims.as_slice() {
                    let h = book.h;
                    if late.repeat {
                        lag.note_late_claim(conn, LateClaimFate::Duplicate, false);
                        continue;
                    }
                    if tick > late.tick.saturating_add(h) {
                        let fate = book.classify(claim, late.tick, h);
                        lag.note_late_claim(conn, fate, false);
                        continue;
                    }
                    if let Some(r) = book.candidate(claim, late.tick, h, 0) {
                        let record = book.records.remove(r);
                        if r < book.new_records {
                            book.new_records -= 1;
                        }
                        book.mark_claimed(record.tick, record.slot, record.shot_seq);
                        judged.push(Judged {
                            conn,
                            record,
                            claim: *claim,
                            delay: tick - late.tick,
                        });
                        continue;
                    }
                    if book.queue.len() >= book.queue.capacity() && !book.queue.is_empty() {
                        let old = book.queue.remove(0);
                        let fate = book.classify(&old.claim, old.tick, old.h);
                        lag.note_late_claim(conn, fate, true);
                    }
                    book.queue.push(Queued {
                        tick: late.tick,
                        h,
                        claim: *claim,
                    });
                }
            }
            // Expiry: a claim lives h ticks after its tick, a record h ticks after its shot.
            let mut i = 0;
            while i < book.queue.len() {
                let q = book.queue[i];
                if tick >= q.tick.saturating_add(q.h) {
                    book.queue.remove(i);
                    let fate = book.classify(&q.claim, q.tick, q.h);
                    lag.note_late_claim(conn, fate, false);
                } else {
                    i += 1;
                }
            }
            book.records.retain(|r| tick < r.tick.saturating_add(r.h));
            book.new_records = book.records.len();
            book.run = book.eligible.filter(|_| {
                !inputs
                    .timing
                    .get(&conn)
                    .is_some_and(|t| t.real && t.tick == tick)
            });
        }
        let mut sent = std::mem::take(&mut self.sent);
        sent.clear();
        for j in &judged {
            let (verdict, check, rewind_ms, trace) = match j.record.kind {
                Kind::Overdrawn => (
                    HitVerdict::Rejected(HitRejectReason::FireRate),
                    ViewCheck::Accepted,
                    0.0,
                    None,
                ),
                Kind::Traced(s) => {
                    let verdict = if s.covered {
                        HitVerdict::Rejected(HitRejectReason::TargetInCover)
                    } else {
                        HitVerdict::judge(&j.claim, s.server, s.origin_cm, s.check, s.tolerance_cm)
                    };
                    let confirmed = matches!(
                        verdict,
                        HitVerdict::Confirmed { .. } | HitVerdict::Adjusted { .. }
                    );
                    (verdict, s.check, s.rewind_ms, s.trace.filter(|_| confirmed))
                }
            };
            lag.note_late_verdict(j.conn, &verdict, check, j.delay);
            sent.push(HitResolved {
                shooter: j.conn,
                weapon: j.record.weapon,
                shot_seq: j.record.shot_seq,
                claim: j.claim,
                verdict,
                rewind_ms,
                late_by_ticks: u32::try_from(j.delay).unwrap_or(u32::MAX),
                trace,
            });
        }
        // Each verdict is one event, as on time.
        self.sent_last = sent.len();
        for row in sent.drain(..) {
            world.send_event(row);
        }
        self.judged = judged;
        self.sent = sent;
    }
}

/// The book alone on a world with `n` client pawns, for the steady-state allocation count and
/// the 150-client cost (L7). Each client fires one shot a tick; a frame the caller marks
/// synthesised leaves its shot unclaimed, and that frame's claim is handed over late on the tick
/// the caller names.
#[cfg(feature = "tools")]
pub struct LateClaimProbe {
    world: World,
    book: Box<LateClaimBook>,
    inputs: euc_netcode::ServerInputs,
    clients: Vec<(ConnectionId, Entity, Entity)>,
    pawns: Vec<Entity>,
    tick: u64,
    sent: usize,
    /// Shots each client fires a tick, and forged late claims each hands over a tick.
    shots: u32,
    forged: usize,
}

#[cfg(feature = "tools")]
impl LateClaimProbe {
    /// `n` clients, the window `h` ticks.
    pub fn new(n: usize, h: u64) -> Self {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        world.insert_resource(LagCompensator::new(
            euc_netcode::LagCompensationConfig::default(),
        ));
        let mut inputs = euc_netcode::ServerInputs {
            late_claim_ticks: h,
            ..euc_netcode::ServerInputs::default()
        };
        let clients: Vec<_> = (0..n)
            .map(|i| {
                let conn = ConnectionId(i as u32 + 1);
                let pawn = world.spawn();
                world.insert(pawn, euc_replication::Owner(conn)).unwrap();
                let weapon = world.spawn();
                inputs
                    .stats
                    .insert(conn, euc_netcode::InputBufferStats::default());
                inputs
                    .timing
                    .insert(conn, euc_netcode::TakenTiming::default());
                inputs.late_claims.insert(conn, Vec::with_capacity(16));
                (conn, pawn, weapon)
            })
            .collect();
        let pawns = clients.iter().map(|c| c.1).collect();
        Self {
            world,
            book: Box::default(),
            inputs,
            clients,
            pawns,
            tick: 1,
            sent: 0,
            shots: 1,
            forged: 0,
        }
    }

    /// The worst case (L7, the review's Q3): each client fires `shots` shots a tick, and hands
    /// over late frames for the previous two ticks with `forged` claims each that never match
    /// (slot 1, on which nothing fires), so its queue sits full and lets its oldest go every
    /// tick.
    pub fn worst_case(&mut self, shots: u32, forged: usize) {
        self.shots = shots.max(1);
        self.forged = forged.min(MAX_CLAIMS_PER_FRAME);
    }

    /// Sets up the next tick, outside any count: client `i`'s frame is synthesised when
    /// `synth(i)`, and its late claims handed over are the frames of the ticks in `late(i)`.
    pub fn prepare(&mut self, synth: impl Fn(usize) -> bool, late: impl Fn(usize) -> Option<u64>) {
        let t = self.tick;
        self.inputs.tick = t;
        for (i, &(conn, _, _)) in self.clients.iter().enumerate() {
            if let Some(timing) = self.inputs.timing.get_mut(&conn) {
                timing.tick = t;
                timing.real = !synth(i);
            }
            let out = self.inputs.late_claims.get_mut(&conn).unwrap();
            out.clear();
            if let Some(at) = late(i) {
                let mut claims = euc_netcode::FrameClaims::default();
                claims.push(probe_claim((at * u64::from(self.shots)) as u8));
                out.push(euc_netcode::LateClaims {
                    tick: at,
                    claims,
                    repeat: false,
                });
            }
            // Two forged late frames a tick (the previous two ticks'), so more arrive than
            // expire and the queue reaches its cap.
            for back in 1..=2 {
                if self.forged == 0 || t <= back {
                    break;
                }
                let mut claims = euc_netcode::FrameClaims::default();
                for k in 0..self.forged {
                    claims.push(ShotClaim {
                        slot: 1,
                        ..probe_claim(k as u8)
                    });
                }
                out.push(euc_netcode::LateClaims {
                    tick: t - back,
                    claims,
                    repeat: false,
                });
            }
        }
    }

    /// The book's work for the tick: `begin`, every client's shot, `settle`. This is what the
    /// allocation count and the cost measure; each verdict's event is the ECS's one box, as on
    /// time.
    pub fn run(&mut self) {
        let t = self.tick;
        self.book
            .begin(&self.world, Some(&self.inputs), &self.pawns, t);
        for &(conn, _, weapon) in &self.clients {
            let real = self.inputs.timing.get(&conn).is_some_and(|t| t.real);
            let kind = (!real).then_some(Kind::Traced(probe_stored()));
            for k in 0..self.shots {
                let seq = (t * u64::from(self.shots)) as u32 + k;
                self.book.fired(conn, t, (weapon, 0, seq), real, kind);
            }
        }
        self.book.settle(&mut self.world, Some(&self.inputs), t);
        self.sent = self.book.sent_last;
    }

    /// Ends the tick, outside any count, and returns how many verdicts it sent.
    pub fn finish(&mut self) -> usize {
        self.world.run_schedule();
        self.tick += 1;
        self.sent
    }

    /// The counts the compensator holds.
    pub fn counts(&self) -> euc_netcode::LateClaimCounts {
        self.world
            .resource::<LagCompensator>()
            .map(|l| l.stats().late_claims)
            .unwrap_or_default()
    }
}

#[cfg(feature = "tools")]
fn probe_target() -> NetEntity {
    NetEntity::new(7, 1).unwrap()
}

#[cfg(feature = "tools")]
fn probe_claim(shot: u8) -> ShotClaim {
    ShotClaim {
        slot: 0,
        shot,
        target: Some(probe_target()),
        zone: 1,
        origin_cm: [0, 0, 150],
    }
}

#[cfg(feature = "tools")]
fn probe_stored() -> Stored {
    Stored {
        server: Some((probe_target(), 1)),
        origin_cm: [0, 0, 150],
        check: ViewCheck::Accepted,
        covered: false,
        rewind_ms: 50.0,
        tolerance_cm: 30.0,
        trace: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_netcode::{
        FrameClaims, LagCompensationConfig, LateClaimCounts, LateClaims, ServerInputs, TakenTiming,
        VerdictCounts,
    };
    use euc_replication::Owner;

    const C: ConnectionId = ConnectionId(1);
    const H: u64 = 16;

    fn target() -> NetEntity {
        NetEntity::new(7, 1).unwrap()
    }

    /// The server's stored trace of a shot that hit `target()` in zone 1.
    fn hit() -> Kind {
        Kind::Traced(Stored {
            server: Some((target(), 1)),
            origin_cm: [0, 0, 150],
            check: ViewCheck::Accepted,
            covered: false,
            rewind_ms: 50.0,
            tolerance_cm: 30.0,
            trace: None,
        })
    }

    fn claim(shot: u8) -> ShotClaim {
        ShotClaim {
            slot: 0,
            shot,
            target: Some(target()),
            zone: 1,
            origin_cm: [0, 0, 150],
        }
    }

    /// One shot fired this tick: its sequence number, whether an on-time claim matched it, and
    /// what was stored.
    type Shot = (u32, bool, Option<Kind>);

    struct Fx {
        world: World,
        book: LateClaimBook,
        inputs: ServerInputs,
        pawn: Entity,
        weapon: Entity,
        tick: u64,
    }

    impl Fx {
        fn new() -> Self {
            let mut world = World::new(euc_ecs::WorldDesc::default());
            world.insert_resource(LagCompensator::new(LagCompensationConfig::default()));
            let pawn = world.spawn();
            world.insert(pawn, Owner(C)).unwrap();
            let weapon = world.spawn();
            let inputs = ServerInputs {
                late_claim_ticks: H,
                ..ServerInputs::default()
            };
            Self {
                world,
                book: LateClaimBook::default(),
                inputs,
                pawn,
                weapon,
                tick: 100,
            }
        }

        /// Runs the next tick: its frame real or synthesised, the shots the server fired, and
        /// the late claims handed over (tick, claims, repeat). Returns the verdicts it sent.
        fn tick(
            &mut self,
            real: bool,
            shots: &[Shot],
            late: &[(u64, &[ShotClaim], bool)],
        ) -> Vec<HitResolved> {
            let t = self.tick;
            self.inputs.tick = t;
            self.inputs.timing.insert(
                C,
                TakenTiming {
                    tick: t,
                    real,
                    ..TakenTiming::default()
                },
            );
            self.inputs.stats.entry(C).or_default();
            let out = self.inputs.late_claims.entry(C).or_default();
            out.clear();
            for &(tick, claims, repeat) in late {
                let mut c = FrameClaims::default();
                for &claim in claims {
                    c.push(claim);
                }
                out.push(LateClaims {
                    tick,
                    claims: c,
                    repeat,
                });
            }
            let pawns = [self.pawn];
            self.book.begin(&self.world, Some(&self.inputs), &pawns, t);
            for &(seq, claimed, kind) in shots {
                if !claimed {
                    self.world
                        .resource_mut::<LagCompensator>()
                        .unwrap()
                        .note_unclaimed(C);
                }
                self.book.fired(C, t, (self.weapon, 0, seq), claimed, kind);
            }
            self.book.settle(&mut self.world, Some(&self.inputs), t);
            self.tick += 1;
            // An empty schedule run makes this tick's events readable.
            self.world.run_schedule();
            self.world.read_events::<HitResolved>()
        }

        fn idle(&mut self, n: u64) {
            for _ in 0..n {
                self.tick(true, &[], &[]);
            }
        }

        fn counts(&self) -> (VerdictCounts, LateClaimCounts) {
            let s = self.world.resource::<LagCompensator>().unwrap().stats();
            (s.verdicts, s.late_claims)
        }
    }

    #[test]
    fn a_late_claim_on_a_synthesised_tick_gets_its_verdict_and_leaves_unclaimed() {
        let mut f = Fx::new();
        f.idle(3);
        // Tick 103 synthesised: the server fires shot 5 with no claim.
        assert!(f.tick(false, &[(5, false, Some(hit()))], &[]).is_empty());
        // Its claim arrives two ticks later.
        f.tick(true, &[], &[]);
        let v = f.tick(true, &[], &[(103, &[claim(5)], false)]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].shot_seq, 5);
        assert_eq!(v[0].late_by_ticks, 2);
        assert!(matches!(v[0].verdict, HitVerdict::Confirmed { .. }));
        let (verdicts, late) = f.counts();
        // An agreeing late verdict leaves `unclaimed` and never enters agreement.
        assert_eq!((verdicts.unclaimed, verdicts.confirmed), (0, 0));
        assert_eq!((late.matched, late.agreed, late.delay_ticks[2]), (1, 1, 1));
    }

    #[test]
    fn a_disagreeing_late_verdict_counts_against_the_player_as_on_time() {
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        let wrong = ShotClaim {
            target: NetEntity::new(9, 1),
            ..claim(5)
        };
        let v = f.tick(true, &[], &[(100, &[wrong], false)]);
        assert_eq!(v[0].verdict, HitVerdict::Rejected(HitRejectReason::NoHit));
        let (verdicts, late) = f.counts();
        assert_eq!((verdicts.no_hit, verdicts.unclaimed), (1, 0));
        assert_eq!((late.matched, late.agreed), (1, 0));
    }

    #[test]
    fn run_start_a_claim_at_t_matches_the_shot_fired_on_the_first_real_tick_after() {
        let mut f = Fx::new();
        // 100 and 101 synthesised without the fire; the server fires at 102, the first real
        // tick after the run, with no claim (the client fired at 100).
        f.tick(false, &[], &[]);
        f.tick(false, &[], &[]);
        f.tick(true, &[(1, false, Some(hit()))], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(1)], false)]);
        assert_eq!(v.len(), 1);
        // Late by the ticks from the claim's frame (100) to the verdict (103).
        assert_eq!(v[0].late_by_ticks, 3);
    }

    #[test]
    fn a_claim_queued_before_its_shot_fires_matches_when_it_does() {
        let mut f = Fx::new();
        f.tick(false, &[], &[]);
        // The claim for tick 100 arrives at 101, still synthesised, before the shot fires.
        assert!(f.tick(false, &[], &[(100, &[claim(1)], false)]).is_empty());
        let v = f.tick(true, &[(1, false, Some(hit()))], &[]);
        // Judged on the shot's own tick, two ticks after the claim's frame.
        assert_eq!((v.len(), v[0].late_by_ticks), (1, 2));
    }

    #[test]
    fn the_wrong_shot_never_matches_past_the_first_real_tick() {
        // The server lags one shot: it fired n = 4 at 100 (synthesised) for the client's 3, and
        // fires 5 twelve ticks later on real frames. The late claim (100, shot 5) names the
        // client's next shot, which the server fires at 112: past the first real tick (101).
        let mut f = Fx::new();
        f.tick(false, &[(4, false, Some(hit()))], &[]);
        f.idle(11);
        f.tick(true, &[(5, true, None)], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        assert!(v.is_empty(), "{v:?}");
        // Shot 5 was claimed on time: the late claim naming it is unmatched, as on time.
        f.idle(H);
        let (verdicts, late) = f.counts();
        assert_eq!((late.matched, late.duplicate, late.unmatched), (0, 0, 1));
        assert_eq!((verdicts.unclaimed, verdicts.unmatched), (1, 1));
    }

    #[test]
    fn a_shot_after_the_first_real_tick_gets_no_record() {
        // 100 synthesised, 101 the first real tick after it; the shot at 102 is on time's to
        // judge, so the late claim for 100 naming it gets no verdict (R is 101).
        let mut f = Fx::new();
        f.tick(false, &[], &[]);
        f.tick(true, &[], &[]);
        f.tick(true, &[(7, false, Some(hit()))], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(7)], false)]);
        assert!(v.is_empty(), "{v:?}");
        f.idle(H);
        // Not `expired`: the shot is outside the claim's own match window (the amendment's (d)).
        let (verdicts, late) = f.counts();
        assert_eq!((late.matched, late.expired, late.unmatched), (0, 0, 1));
        assert_eq!(verdicts.unmatched, 1);
    }

    #[test]
    fn a_shot_claimed_on_time_gets_no_record() {
        // Whatever the caller stored, a shot an on-time claim matched is not judged again.
        let mut f = Fx::new();
        f.tick(false, &[(5, true, Some(hit()))], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        assert!(v.is_empty(), "{v:?}");
        f.idle(H);
        let (verdicts, late) = f.counts();
        assert_eq!((late.matched, late.duplicate, late.unmatched), (0, 0, 1));
        assert_eq!(verdicts.unmatched, 1);
    }

    #[test]
    fn a_record_on_a_real_tick_inside_a_run_is_not_made() {
        // A shot on a real tick that does not follow a synthesised one gets no record, so a
        // late claim naming it is not matched: it was claimed or unclaimed on time.
        let mut f = Fx::new();
        f.tick(true, &[(1, false, Some(hit()))], &[]);
        f.tick(false, &[], &[]);
        let v = f.tick(true, &[], &[(101, &[claim(1)], false)]);
        assert!(v.is_empty());
        f.idle(H);
        // Shot 1 at 100 is before the claim's tick: it is not "fired in the window", so the
        // claim is unmatched, and counted in ACHT-01's `unmatched`.
        let (verdicts, late) = f.counts();
        assert_eq!((late.unmatched, verdicts.unmatched), (1, 1));
    }

    #[test]
    fn beyond_h_a_claim_is_dropped_and_counted() {
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        f.idle(H);
        // Arrives h + 1 ticks after its tick.
        let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        assert!(v.is_empty());
        let (verdicts, late) = f.counts();
        assert_eq!((late.expired, late.matched), (1, 0));
        assert_eq!(verdicts.unclaimed, 1);
    }

    #[test]
    fn at_h_a_claim_still_matches() {
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        f.idle(H - 1);
        let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        assert_eq!((v.len(), v[0].late_by_ticks), (1, H as u32));
    }

    #[test]
    fn a_shot_gets_one_verdict_whatever_copies_arrive() {
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        let first = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        // A differing second copy for the same tick, and the same claim again for a later
        // synthesised tick (a replay): no second verdict.
        let other = ShotClaim {
            zone: 2,
            ..claim(5)
        };
        let second = f.tick(true, &[], &[(100, &[other], true)]);
        f.tick(false, &[], &[]);
        let third = f.tick(true, &[], &[(102, &[claim(5)], false)]);
        assert_eq!((first.len(), second.len(), third.len()), (1, 0, 0));
        f.idle(H);
        // The buffer's repeat copy is the one `duplicate`; the replay names a shot already
        // claimed, so it is unmatched, as on time.
        let (verdicts, late) = f.counts();
        assert_eq!((late.matched, late.duplicate, late.unmatched), (1, 1, 1));
        assert_eq!(verdicts.unmatched, 1);
    }

    #[test]
    fn a_forged_claim_for_a_shot_never_fired_is_unmatched() {
        let mut f = Fx::new();
        f.tick(false, &[], &[]);
        assert!(f.tick(true, &[], &[(100, &[claim(9)], false)]).is_empty());
        f.idle(H);
        let (verdicts, late) = f.counts();
        assert_eq!((late.unmatched, verdicts.unmatched), (1, 1));
    }

    #[test]
    fn a_claim_for_a_tick_that_ran_real_is_unmatched() {
        // The buffer hands over only synthesised ticks' claims; one that names a tick taken
        // real (forged) finds no record: unmatched.
        let mut f = Fx::new();
        f.tick(true, &[(3, true, None)], &[]);
        f.tick(true, &[], &[(100, &[claim(8)], false)]);
        f.idle(H);
        assert_eq!(f.counts().1.unmatched, 1);
    }

    #[test]
    fn a_late_claim_on_an_overdrawn_shot_is_rejected_for_fire_rate() {
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(Kind::Overdrawn))], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
        assert_eq!(
            v[0].verdict,
            HitVerdict::Rejected(HitRejectReason::FireRate)
        );
        let (verdicts, late) = f.counts();
        assert_eq!((verdicts.fire_rate, late.fire_rate, late.agreed), (1, 1, 0));
    }

    #[test]
    fn the_shot_byte_wraps_without_a_wrong_match() {
        // A weapon firing every tick through a synthesised run of 20: shots 250..=269, whose
        // bytes wrap past 255. Each late claim matches its own shot.
        let mut f = Fx::new();
        for k in 0..20u32 {
            f.tick(false, &[(250 + k, false, Some(hit()))], &[]);
        }
        let mut got = Vec::new();
        for k in 0..10u32 {
            let tick = 110 + u64::from(k);
            got.extend(f.tick(true, &[], &[(tick, &[claim((260 + k) as u8)], false)]));
        }
        let seqs: Vec<u32> = got.iter().map(|v| v.shot_seq).collect();
        assert_eq!(seqs, (260..270).collect::<Vec<_>>());
    }

    #[test]
    fn a_full_queue_lets_its_oldest_go_counted() {
        let mut f = Fx::new();
        f.tick(false, &[], &[]);
        let many: Vec<ShotClaim> = (0..4).map(claim).collect();
        // Eight claims a tick fill the 4·h queue in h/2 ticks, before any expires.
        for _ in 0..H {
            let t = f.tick;
            f.tick(false, &[], &[(t - 1, &many, false), (t - 2, &many, false)]);
        }
        let (_, late) = f.counts();
        assert!(late.overflow >= 4, "{late:?}");
        assert!(f.book.clients[&C].queue.len() <= (4 * H) as usize);
    }

    #[test]
    fn the_book_is_cleared_on_respawn_resync_leave_and_weapon_despawn() {
        let cases: [fn(&mut Fx); 4] = [
            // Respawn: a new pawn for the connection.
            |f| {
                let pawn = f.world.spawn();
                f.world.insert(pawn, Owner(C)).unwrap();
                f.pawn = pawn;
            },
            // Resync: the buffer counts a resync-sized timing report.
            |f| f.inputs.stats.get_mut(&C).unwrap().resync_reports += 1,
            // Leave: the connection has no timing this tick.
            |f| {
                f.inputs.timing.clear();
                let pawns: [Entity; 0] = [];
                f.book.begin(&f.world, Some(&f.inputs), &pawns, f.tick);
            },
            // The weapon entity goes.
            |f| f.world.despawn(f.weapon).unwrap(),
        ];
        for (i, case) in cases.iter().enumerate() {
            let mut f = Fx::new();
            f.tick(false, &[(5, false, Some(hit()))], &[]);
            case(&mut f);
            let v = f.tick(true, &[], &[(100, &[claim(5)], false)]);
            assert!(v.is_empty(), "case {i}: {v:?}");
        }
    }

    #[test]
    fn an_unclaimed_shot_is_expired_against_one_claim_only() {
        // Shot 5 fired with no claim at 100 (synthesised); three claims naming it arrive past h.
        // One is `expired`, the shot is then used up, and the others are unmatched (Q1).
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        f.idle(H);
        f.tick(true, &[], &[(100, &[claim(5), claim(5)], false)]);
        f.tick(true, &[], &[(100, &[claim(5)], false)]);
        let (verdicts, late) = f.counts();
        assert_eq!((late.expired, late.unmatched), (1, 2));
        assert_eq!(verdicts.unmatched, 2);
    }

    #[test]
    fn a_queued_claim_expires_against_its_shot_once() {
        // Shot 5 at 100 is matched by the first claim; a second claim naming it, queued in the
        // window, finds no record and expires unmatched: the shot was claimed.
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        let v = f.tick(true, &[], &[(100, &[claim(5), claim(5)], false)]);
        assert_eq!(v.len(), 1);
        f.idle(H);
        let (_, late) = f.counts();
        assert_eq!((late.matched, late.expired, late.unmatched), (1, 0, 1));
    }

    #[test]
    fn a_clear_counts_the_queued_claims_first() {
        // Forged claims queued, then each clear: every one is counted, unmatched, as on time.
        let cases: [fn(&mut Fx); 3] = [
            |f| f.inputs.stats.get_mut(&C).unwrap().resync_reports += 1,
            |f| {
                let pawn = f.world.spawn();
                f.world.insert(pawn, Owner(C)).unwrap();
                f.pawn = pawn;
            },
            |f| f.world.despawn(f.weapon).unwrap(),
        ];
        for (i, case) in cases.iter().enumerate() {
            let mut f = Fx::new();
            // A live record keeps the weapon checked.
            f.tick(false, &[(1, false, Some(hit()))], &[]);
            f.tick(false, &[], &[(100, &[claim(9), claim(8)], false)]);
            assert_eq!(f.book.clients[&C].queue.len(), 2, "case {i}");
            case(&mut f);
            f.tick(true, &[], &[]);
            let (verdicts, late) = f.counts();
            assert_eq!(
                (late.unmatched, verdicts.unmatched),
                (2, 2),
                "case {i}: {late:?}"
            );
            // Nothing is counted twice afterwards.
            f.idle(H + 1);
            assert_eq!(f.counts().1.unmatched, 2, "case {i}");
        }
    }

    /// Ticks the book with the pawn owned by `to`, with timing for `C` when `c_here`.
    fn hand_over(f: &mut Fx, to: ConnectionId, c_here: bool) {
        f.world.insert(f.pawn, Owner(to)).unwrap();
        f.inputs.timing.insert(
            to,
            TakenTiming {
                tick: f.tick,
                real: true,
                ..TakenTiming::default()
            },
        );
        f.inputs.stats.entry(to).or_default();
        if !c_here {
            f.inputs.timing.remove(&C);
        }
        let pawns = [f.pawn];
        let t = f.tick;
        f.book.begin(&f.world, Some(&f.inputs), &pawns, t);
        f.book.settle(&mut f.world, Some(&f.inputs), t);
        f.tick += 1;
    }

    #[test]
    fn a_pawn_given_to_another_connection_takes_no_book_with_it() {
        // L8: an ownership change of a live pawn. The old owner's queued claims are counted,
        // and the new owner's late claim for the old owner's shot is not matched.
        const D: ConnectionId = ConnectionId(2);
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        f.tick(false, &[], &[(100, &[claim(9)], false)]);
        hand_over(&mut f, D, true);
        assert!(!f.book.clients.contains_key(&C));
        let lag = f.world.resource::<LagCompensator>().unwrap();
        assert_eq!(lag.stats().late_claims.unmatched, 1);
        let out = f.inputs.late_claims.entry(D).or_default();
        out.clear();
        let mut c = FrameClaims::default();
        c.push(claim(5));
        out.push(LateClaims {
            tick: 100,
            claims: c,
            repeat: false,
        });
        let pawns = [f.pawn];
        let t = f.tick;
        f.book.begin(&f.world, Some(&f.inputs), &pawns, t);
        f.book.settle(&mut f.world, Some(&f.inputs), t);
        f.world.run_schedule();
        assert!(f.world.read_events::<HitResolved>().is_empty());
    }

    #[test]
    fn a_reconnect_starts_a_new_book() {
        // L8: the client reconnects as a new connection that takes over its pawn; the old
        // connection is gone. Its queued claim is counted; nothing carries over.
        const D: ConnectionId = ConnectionId(3);
        let mut f = Fx::new();
        f.tick(false, &[(5, false, Some(hit()))], &[]);
        f.tick(false, &[], &[(100, &[claim(9)], false)]);
        hand_over(&mut f, D, false);
        assert!(!f.book.clients.contains_key(&C));
        assert!(f.book.clients[&D].records.is_empty());
        assert!(f.book.clients[&D].queue.is_empty());
        let s = f.world.resource::<LagCompensator>().unwrap().stats();
        assert_eq!((s.late_claims.unmatched, s.verdicts.unmatched), (1, 1));
    }

    #[test]
    fn a_tick_with_nothing_late_changes_nothing() {
        let mut f = Fx::new();
        for k in 0..50u32 {
            assert!(f.tick(true, &[(k, true, None)], &[]).is_empty());
        }
        let (verdicts, late) = f.counts();
        assert_eq!(late, LateClaimCounts::default());
        assert_eq!(verdicts, VerdictCounts::default());
    }
}
