//! The validator scheduler (ACHT-04, first user; ACHT-02, ACHT-05 and ACHT-10 build on it).
//!
//! A [`ServerValidator`] is a named check with a cadence in ticks. [`AntiCheatServer::tick`]
//! runs the validators due that tick, in registration order, each staggered by its index so
//! cadences do not all land on one tick, passes every event through one rate limit, and files
//! what is left in its [`CaseBook`]. The scheduler reads no clock (the crate's lints forbid it):
//! a host that wants the call's time measures around the call.
//!
//! A validator reads the world and keeps its own per-connection state between ticks (a strike
//! window, a ring of recent ticks, counter baselines); it never writes the world, so nothing here
//! changes the match. The host passes the connected set each tick, and every validator drops the
//! state of the connections in [`InspectCtx::left`]. A `ConnectionId` is not reused between two
//! ticks: transport gives each new connection in a slot the slot's next generation (1 to 1023),
//! so a client that leaves and one that joins in the same tick have different ids, and the new
//! one never inherits the old one's state.
//!
//! **Order.** Validators run in registration order and each reports its connections in id order,
//! so the same inputs give the same events in the same order, and a case book rebuilds from a
//! replay.
//!
//! **Rate limit.** At most one event per (subject, kind, reason code) per
//! `anticheat.event_interval_s`, except that a more severe one (a `Review` after an `Info`)
//! always passes; the next one that passes carries how many were held back in
//! [`crate::ViolationDetail::suppressed`], so a reviewer still sees the size of a flood.

use std::collections::BTreeMap;

use euc_ecs::World;
use euc_transport::ConnectionId;

use crate::{CaseBook, CaseId, MatchId, Severity, SubjectId, ViolationEvent, ViolationKind};

/// What a validator sees on a tick it runs. Built with [`InspectCtx::new`]; later WPs add
/// fields (ACHT-05's sample budget), so it is `#[non_exhaustive]`.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct InspectCtx<'a> {
    pub world: &'a World,
    pub tick: u64,
    /// The server's tick rate, for checks counted per second.
    pub tick_rate: u32,
    /// The connections connected this tick, sorted.
    pub connected: &'a [ConnectionId],
    /// The connections that left since the last tick, sorted: drop their state.
    pub left: &'a [ConnectionId],
    /// Connections whose view gameplay moved this tick (a respawn, a possession, an authored
    /// warp, a server-set facing), sorted: their view checks start over.
    pub view_resets: &'a [ConnectionId],
}

impl<'a> InspectCtx<'a> {
    pub fn new(
        world: &'a World,
        tick: u64,
        tick_rate: u32,
        connected: &'a [ConnectionId],
        left: &'a [ConnectionId],
        view_resets: &'a [ConnectionId],
    ) -> Self {
        Self {
            world,
            tick,
            tick_rate: tick_rate.max(1),
            connected,
            left,
            view_resets,
        }
    }

    /// Ticks in `seconds`, at least 1.
    pub fn ticks(&self, seconds: f32) -> u64 {
        ((f64::from(seconds) * f64::from(self.tick_rate)).ceil() as u64).max(1)
    }
}

impl std::fmt::Debug for InspectCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InspectCtx")
            .field("tick", &self.tick)
            .field("tick_rate", &self.tick_rate)
            .field("connected", &self.connected)
            .field("left", &self.left)
            .field("view_resets", &self.view_resets)
            .finish_non_exhaustive()
    }
}

/// A server-side check. It reads the world and reports what it finds; it must not change the
/// match and should not allocate on a tick with nothing new.
///
/// `inspect` takes `&mut self` where the spec's sketch has `&self`: "pure" there means pure over
/// the world, not stateless, and every check keeps per-connection state.
pub trait ServerValidator: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    /// Runs every `cadence_ticks` ticks (0 counts as 1).
    fn cadence_ticks(&self) -> u32;
    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>);
}

/// What one [`AntiCheatServer::tick`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Validators that ran.
    pub ran: u32,
    /// Events they reported.
    pub reported: u32,
    /// Events the rate limit held back.
    pub suppressed: u32,
    /// Events filed.
    pub events: u32,
    /// Of those, the ones that opened or updated a case.
    pub cases: u32,
}

/// The server's anti-cheat: validators, the event rate limit and the case book. Not a plugin
/// yet: until ACHT-10 moves it into the server loop, the game calls [`Self::tick`] from a `Tick`
/// system after netcode has put the tick's frames in `ServerInputs`.
pub struct AntiCheatServer {
    match_id: MatchId,
    tick_rate: u32,
    /// `anticheat.event_interval_s` in ticks.
    interval: u64,
    validators: Vec<Box<dyn ServerValidator>>,
    cases: CaseBook,
    connected: Vec<ConnectionId>,
    /// The last tick's connected set, kept to reuse its buffer.
    before: Vec<ConnectionId>,
    left: Vec<ConnectionId>,
    resets: Vec<ConnectionId>,
    /// Per (subject, kind, code): the tick the last event passed, its severity, and how many
    /// were held back since.
    limit: BTreeMap<(SubjectId, ViolationKind, u16), Limit>,
    /// This tick's reports, reused.
    scratch: Vec<ViolationEvent>,
    /// Events filed since the last `take_events`.
    events: Vec<ViolationEvent>,
}

#[derive(Clone, Copy, Debug)]
struct Limit {
    last: u64,
    severity: Severity,
    held: u32,
}

impl std::fmt::Debug for AntiCheatServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntiCheatServer")
            .field("match_id", &self.match_id)
            .field("tick_rate", &self.tick_rate)
            .field(
                "validators",
                &self.validators.iter().map(|v| v.name()).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl euc_ecs::Resource for AntiCheatServer {}

impl AntiCheatServer {
    /// `event_interval_s` is `anticheat.event_interval_s`
    /// ([`crate::AntiCheatSettings::event_interval_s`]).
    pub fn new(match_id: MatchId, tick_rate: u32, event_interval_s: f32, cases: CaseBook) -> Self {
        let tick_rate = tick_rate.max(1);
        Self {
            match_id,
            tick_rate,
            interval: ((f64::from(event_interval_s.max(0.0)) * f64::from(tick_rate)).ceil() as u64)
                .max(1),
            validators: Vec::new(),
            cases,
            connected: Vec::new(),
            before: Vec::new(),
            left: Vec::new(),
            resets: Vec::new(),
            limit: BTreeMap::new(),
            scratch: Vec::new(),
            events: Vec::new(),
        }
    }

    /// Adds a validator; it runs after those registered before it.
    pub fn register_validator(&mut self, v: Box<dyn ServerValidator>) {
        self.validators.push(v);
    }

    pub fn validators(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.validators.iter().map(|v| v.name())
    }

    /// Gameplay moved `connection`'s view this tick (a respawn, a possession, an authored warp
    /// or a server-set facing): its view checks start over on the next [`Self::tick`].
    pub fn view_reset(&mut self, connection: ConnectionId) {
        if let Err(at) = self.resets.binary_search(&connection) {
            self.resets.insert(at, connection);
        }
    }

    /// Runs the validators due at `tick` against `world`, with `connected` the connections
    /// connected now (any order), and files their events. A validator is due when
    /// `(tick + index) % cadence == 0`, its index being its registration order.
    pub fn tick(&mut self, world: &World, tick: u64, connected: &[ConnectionId]) -> TickReport {
        // The connections that left since the last tick.
        self.left.clear();
        std::mem::swap(&mut self.connected, &mut self.before);
        self.connected.clear();
        self.connected.extend_from_slice(connected);
        self.connected.sort_unstable();
        self.connected.dedup();
        self.left.extend(
            self.before
                .iter()
                .filter(|c| self.connected.binary_search(c).is_err()),
        );
        if !self.left.is_empty() {
            let left = &self.left;
            self.limit.retain(|(s, _, _), _| match s {
                SubjectId::Connection(id) => left.binary_search(&ConnectionId(*id)).is_err(),
                SubjectId::Account(_) => true,
            });
        }
        let ctx = InspectCtx::new(
            world,
            tick,
            self.tick_rate,
            &self.connected,
            &self.left,
            &self.resets,
        );
        let mut report = TickReport::default();
        self.scratch.clear();
        for (index, v) in self.validators.iter_mut().enumerate() {
            let cadence = u64::from(v.cadence_ticks().max(1));
            if !(tick + index as u64).is_multiple_of(cadence) {
                continue;
            }
            report.ran += 1;
            v.inspect(&ctx, &mut self.scratch);
        }
        self.resets.clear();
        for mut event in self.scratch.drain(..) {
            report.reported += 1;
            let key = (event.subject, event.kind, event.detail.code);
            match self.limit.get_mut(&key) {
                // Held back, unless it escalates: a `Review` after an `Info` of the same code
                // always passes.
                Some(l)
                    if tick < l.last.saturating_add(self.interval)
                        && event.severity <= l.severity =>
                {
                    l.held = l.held.saturating_add(1);
                    report.suppressed += 1;
                    continue;
                }
                Some(l) => {
                    l.last = tick;
                    l.severity = event.severity;
                    event.detail.suppressed = std::mem::take(&mut l.held);
                }
                None => {
                    self.limit.insert(
                        key,
                        Limit {
                            last: tick,
                            severity: event.severity,
                            held: 0,
                        },
                    );
                }
            }
            report.events += 1;
            if self.cases.record(self.match_id, event.clone()).is_some() {
                report.cases += 1;
            }
            self.events.push(event);
        }
        // Rate-limit entries long idle are dropped, so the map stays as small as the flood.
        if self.limit.len() > 256 {
            let horizon = tick.saturating_sub(self.interval.saturating_mul(4));
            self.limit.retain(|_, l| l.last >= horizon || l.held > 0);
        }
        report
    }

    /// The events filed since the last call, in order. The host takes them every tick: they
    /// are kept until it does (at most about one per rate-limit key and severity a second, so a
    /// host that never takes them grows the list all match).
    pub fn take_events(&mut self) -> Vec<ViolationEvent> {
        std::mem::take(&mut self.events)
    }

    /// The events filed since the last `take_events`, without taking them.
    pub fn events(&self) -> &[ViolationEvent] {
        &self.events
    }

    pub fn cases(&self) -> &CaseBook {
        &self.cases
    }

    pub fn cases_mut(&mut self) -> &mut CaseBook {
        &mut self.cases
    }

    /// The live case of `subject` in this match, if any.
    pub fn live_case_of(&self, subject: SubjectId) -> Option<CaseId> {
        self.cases.live_case_of(self.match_id, subject)
    }

    /// Rate-limit entries held, for tests of the `left` cleanup.
    pub fn rate_limit_entries(&self) -> usize {
        self.limit.len()
    }
}
