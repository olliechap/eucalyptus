//! RPCs (REPL-05): the `Rpc` trait `#[rpc(..)]` implements, validators, rate limits, and what
//! the receiving side hands to gameplay.

use std::collections::BTreeMap;
use std::marker::PhantomData;

use euc_ecs::{Resource, World};
use euc_reflect::TypeInfo;
use euc_replication_attrs::Direction;
use euc_transport::{BitReader, ConnectionId, NetCodec};

use crate::wire::check_padding;
use crate::NetEntity;

/// Which way an RPC goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcDirection {
    ToServer,
    ToClient,
    /// To every client for which the entity it is about is relevant.
    Multicast,
}

/// A typed message, from `#[rpc(..)]` on a struct, enum or function. Its codec is its
/// `NetCodec`. It is sent with [`crate::ReplicationClient::send_rpc`],
/// [`crate::ReplicationServer::send_rpc_to`] or [`crate::ReplicationServer::multicast`] once the
/// registry holds it ([`crate::ReplicationRegistryBuilder::register_rpc`]).
pub trait Rpc: NetCodec + euc_transport::EntityRefs + Send + Sync + 'static {
    /// `module_path!()` and the type's name, such as `my_game::weapons::RequestReload`.
    const NAME: &'static str;
    const DIRECTION: RpcDirection;
    const RELIABLE: bool;
    /// Enforced per connection on receipt, and by the client before it sends. 0: no limit,
    /// which the registry refuses for a `ToServer` RPC.
    ///
    /// The two ends differ on purpose. The client's bucket holds a burst of `MAX_PER_SECOND` and
    /// refills by the server ticks it has heard; the server's holds three times that
    /// ([`SERVER_BURST_SECONDS`]) and refills by its own tick. A reliable stream that loss holds
    /// back delivers what queued behind the loss at once when it clears: the client's burst plus
    /// its rate times the stall. The server's bucket is sized for the longest stall measured on
    /// the conditioner's links (REPL-42: about 1.2 s on `terrible` and on 20% random loss, a
    /// need of at most 2.22 s of the rate over 64 seeds per link), so an honest client that
    /// keeps to its own limit is not refused on them, at 4 or 60 a second. A longer stall can
    /// still refuse some of what it held, and no refill rule tells a delayed honest burst from a
    /// banked one: a client that ignores its limit, or idles and then floods, gets at most two
    /// extra seconds' worth through, once per idle, and its rate after (security ruling
    /// `reviews/p4m-repl42-burst-ruling.md`).
    const MAX_PER_SECOND: u16;
    /// The words the replay privacy check reads besides [`Rpc::NAME`] (REPL-29): each field's
    /// name and its type as written, and each variant's name, in source order. `#[rpc]` fills
    /// it. `None`, the default for a hand-written impl, says the fields are not described, and
    /// a multicast RPC with none is refused from a recording until it is in the description's
    /// `exclude` or `public` list.
    const FIELDS: Option<&'static [&'static str]> = None;
    /// Each field's type for the replay privacy check (REPL-29, PR #626 review S1), in source
    /// order: `#[rpc]` fills it, with the type's [`TypeInfo`] where it is reflected, so the check
    /// reads nested types as it does a component's. `None`, the default, says the types are not
    /// described: a multicast RPC with none is refused from a recording until it is listed.
    fn field_types() -> Option<Vec<RpcFieldType>> {
        None
    }
}

/// One field of an RPC for the replay privacy check: where it is (`field`, `Variant.field`, or
/// `0` for a tuple field), its type as written, and that type's [`TypeInfo`] when the type is
/// reflected. Built by `#[rpc]`.
#[derive(Clone, Copy, Debug)]
pub struct RpcFieldType {
    pub at: &'static str,
    pub type_name: &'static str,
    pub info: Option<&'static TypeInfo>,
}

/// `#[rpc]`'s probe for a field type's [`TypeInfo`]: autoref picks [`ProbeReflected`] for a
/// reflected type and [`ProbeOpaque`] for any other.
#[doc(hidden)]
pub struct TypeProbe<T>(pub std::marker::PhantomData<T>);

#[doc(hidden)]
pub trait ProbeReflected {
    fn probe_info(&self) -> Option<&'static TypeInfo>;
}

impl<T: euc_reflect::Reflect> ProbeReflected for TypeProbe<T> {
    fn probe_info(&self) -> Option<&'static TypeInfo> {
        Some(T::type_info())
    }
}

#[doc(hidden)]
pub trait ProbeOpaque {
    fn probe_info(&self) -> Option<&'static TypeInfo>;
}

impl<T> ProbeOpaque for &TypeProbe<T> {
    fn probe_info(&self) -> Option<&'static TypeInfo> {
        None
    }
}

/// Why an RPC was refused. Replication's own checks give the first five; a validator gives any
/// reason, usually [`RpcRejectReason::Invalid`].
///
/// On the server, `UnknownRpc`, `WrongDirection`, `Oversize` and `Malformed` are protocol errors:
/// an honest client, whose schema hash matched at connect, never sends them, so the client is
/// disconnected after the rejection is reported. `RateLimited` and every validator refusal leave
/// the connection up; anti-cheat decides what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RpcRejectReason {
    /// The id names no registered RPC. A message too short to hold an id is `Malformed`.
    UnknownRpc,
    /// The RPC goes the other way: a `ToClient` or `Multicast` RPC from a client, or a
    /// `ToServer` one from the server.
    WrongDirection,
    /// The payload is over [`MAX_RPC_BYTES`].
    Oversize,
    /// The payload does not decode: bad bits, a value outside its declared range, trailing
    /// bytes, or the wrong channel for the RPC's reliability.
    Malformed,
    /// Over the RPC's `MAX_PER_SECOND` for this connection.
    RateLimited,
    /// The validator refused it, for the reason given.
    Invalid(&'static str),
}

impl RpcRejectReason {
    /// The reason's name in [`RpcStats`] and logs.
    pub fn name(&self) -> &'static str {
        match self {
            Self::UnknownRpc => "unknown_rpc",
            Self::WrongDirection => "wrong_direction",
            Self::Oversize => "oversize",
            Self::Malformed => "malformed",
            Self::RateLimited => "rate_limited",
            Self::Invalid(_) => "invalid",
        }
    }
}

/// The most bytes an RPC's payload takes on the wire, its `NetCodec` bits padded to a byte.
/// Sending a larger one is refused, and receiving one is [`RpcRejectReason::Oversize`].
pub const MAX_RPC_BYTES: usize = 1024;

/// RPCs queued for one connection (or for multicast) before the next send; past it sending is
/// refused with [`crate::ReplicationError::RpcQueueFull`].
pub const MAX_QUEUED_RPCS: usize = 64;

/// Checks a client-to-server RPC on the server, after replication's own checks (id, direction,
/// size, rate limit, decode). Every `ToServer` RPC has one: it is given at registration
/// ([`crate::ReplicationRegistryBuilder::register_rpc_validated`]). A closure
/// `Fn(ConnectionId, &R, &World) -> Result<(), RpcRejectReason>` is one.
///
/// It runs in the server's replication receive (`NetReceive`), before that tick's gameplay, with
/// the world as the previous tick left it. It must not panic: under the plugin a panic poisons
/// the world's lock. Refuse with a reason instead.
pub trait RpcValidator<R: Rpc>: Send + Sync + 'static {
    fn validate(&self, from: ConnectionId, rpc: &R, world: &World) -> Result<(), RpcRejectReason>;
}

impl<R, F> RpcValidator<R> for F
where
    R: Rpc,
    F: Fn(ConnectionId, &R, &World) -> Result<(), RpcRejectReason> + Send + Sync + 'static,
{
    fn validate(&self, from: ConnectionId, rpc: &R, world: &World) -> Result<(), RpcRejectReason> {
        self(from, rpc, world)
    }
}

/// An RPC that arrived and passed every check.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcReceived<R: Rpc> {
    /// The sending client on the server; the server's connection on a client.
    pub from: ConnectionId,
    pub rpc: R,
    /// The receiving server's tick on the server; the sending server's tick on a client.
    pub tick: u64,
    /// The entity a `Multicast` RPC is about; `None` for the other directions.
    pub about: Option<NetEntity>,
}

/// The [`RpcReceived`] of type `R` since the last tick, a world resource.
///
/// Replication's receive (`NetReceive`) fills it with arrivals in the order they arrived, so
/// gameplay systems read the RPCs received before tick N during tick N. ECS events would reach
/// readers one schedule run later, which is why RPCs use a resource. It exists from the first
/// arrival on.
///
/// Under [`crate::ReplicationPlugin`] it is emptied in the first `NetReceive` after a `Tick` has
/// run, not every frame: arrivals in a frame with no tick stay for the next frame's tick, and
/// in a frame with several ticks every tick sees them. A reader that runs every tick and must
/// see each RPC once uses [`Self::drain`]. A core driven directly empties it in each `receive`.
#[derive(Debug)]
pub struct RpcInbox<R: Rpc> {
    received: Vec<RpcReceived<R>>,
}

impl<R: Rpc> Default for RpcInbox<R> {
    fn default() -> Self {
        Self {
            received: Vec::new(),
        }
    }
}

impl<R: Rpc> Resource for RpcInbox<R> {}

impl<R: Rpc> RpcInbox<R> {
    /// This tick's arrivals, in order.
    pub fn received(&self) -> &[RpcReceived<R>] {
        &self.received
    }

    /// Adds an arrival, as replication's receive does: for a host or a test that feeds a
    /// reader without a live connection (ACHT-21's audit tests), as
    /// [`RpcRejections::record`] does for rejections. A pushed arrival skips the RPC's
    /// validator and rate limit: a reader must hold its own rules against whatever arrives.
    pub fn push(&mut self, received: RpcReceived<R>) {
        self.received.push(received);
    }

    /// Takes this tick's arrivals, leaving the inbox empty.
    pub fn drain(&mut self) -> std::vec::Drain<'_, RpcReceived<R>> {
        self.received.drain(..)
    }

    pub fn is_empty(&self) -> bool {
        self.received.is_empty()
    }
}

/// An RPC the server refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RpcRejected {
    pub from: ConnectionId,
    /// The RPC's `NAME`, or `"unknown"` when the id names none.
    pub rpc: &'static str,
    pub reason: RpcRejectReason,
    /// Whether the client was disconnected for it: a protocol error.
    pub disconnected: bool,
}

/// The [`RpcRejected`] since the last tick, a world resource on the server, emptied and filled
/// like [`RpcInbox`] so anti-cheat reads them during the next tick. At most
/// [`MAX_RECORDED_REJECTIONS`] per connection are recorded between two emptyings; the rest are
/// counted in [`crate::ReplicationServer::rpc_stats`] only. It exists from the first rejection
/// on.
#[derive(Clone, Debug, Default)]
pub struct RpcRejections {
    rejected: Vec<RpcRejected>,
    /// Every rejection ever recorded here, emptied or not.
    recorded: u64,
    /// Every rejection of each connected client, counted or not in `rejected`.
    totals: BTreeMap<ConnectionId, RpcRejectionTotals>,
}

/// One client's RPC rejections since it connected, every one counted (the list in
/// [`RpcRejections::rejected`] stops at [`MAX_RECORDED_REJECTIONS`] per emptying). Anti-cheat
/// diffs these for rates (ACHT-04).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpcRejectionTotals {
    /// Protocol errors, each of which disconnected the client.
    pub protocol: u64,
    /// Over an RPC's rate limit.
    pub rate_limited: u64,
    /// Refused by a validator.
    pub invalid: u64,
}

impl Resource for RpcRejections {}

impl RpcRejections {
    pub fn rejected(&self) -> &[RpcRejected] {
        &self.rejected
    }

    pub fn is_empty(&self) -> bool {
        self.rejected.is_empty()
    }

    /// How many rejections have been recorded here since the resource was made, including those
    /// emptied since. A reader that runs on every tick of a frame keeps the last value it saw and
    /// reads only the newest `recorded() - last` of [`Self::rejected`], so a frame with several
    /// ticks does not show it the same rejections twice.
    pub fn recorded(&self) -> u64 {
        self.recorded
    }

    /// Each connected client's rejections since it connected, in id order. An entry goes once
    /// the client has left and the tick's RPCs have been delivered.
    pub fn totals(&self) -> &BTreeMap<ConnectionId, RpcRejectionTotals> {
        &self.totals
    }

    /// Records a rejection: lists it and counts it in its client's totals. The server's RPC
    /// receive records its own refusals; a host that refuses an RPC some other way, or a test,
    /// records one here.
    pub fn record(&mut self, rejected: RpcRejected) {
        self.count(rejected.from, rejected.reason, rejected.disconnected);
        self.rejected.push(rejected);
        self.recorded += 1;
    }

    fn count(&mut self, from: ConnectionId, reason: RpcRejectReason, disconnected: bool) {
        let t = self.totals.entry(from).or_default();
        if disconnected {
            t.protocol += 1;
        } else if reason == RpcRejectReason::RateLimited {
            t.rate_limited += 1;
        } else {
            t.invalid += 1;
        }
    }
}

/// One RPC's counts in [`RpcStats::by_rpc`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpcCount {
    pub name: &'static str,
    pub accepted: u64,
    pub rejected: u64,
}

/// What the server's RPC receive has done since it started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RpcStats {
    pub accepted: u64,
    pub unknown_rpc: u64,
    pub wrong_direction: u64,
    pub oversize: u64,
    pub malformed: u64,
    pub rate_limited: u64,
    /// Validator refusals.
    pub invalid: u64,
    /// Clients disconnected for an RPC protocol error.
    pub disconnects: u64,
    /// Per registered RPC, in id order (`NAME` order). Rejections of an unknown id count in
    /// `unknown_rpc` only.
    pub by_rpc: Vec<RpcCount>,
}

impl RpcStats {
    pub(crate) fn new(names: impl Iterator<Item = &'static str>) -> Self {
        Self {
            by_rpc: names
                .map(|name| RpcCount {
                    name,
                    ..RpcCount::default()
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn count(&mut self, id: Option<u16>, outcome: Result<(), RpcRejectReason>) {
        let slot = id.and_then(|id| self.by_rpc.get_mut(usize::from(id)));
        match outcome {
            Ok(()) => {
                self.accepted += 1;
                if let Some(c) = slot {
                    c.accepted += 1;
                }
            }
            Err(reason) => {
                *match reason {
                    RpcRejectReason::UnknownRpc => &mut self.unknown_rpc,
                    RpcRejectReason::WrongDirection => &mut self.wrong_direction,
                    RpcRejectReason::Oversize => &mut self.oversize,
                    RpcRejectReason::Malformed => &mut self.malformed,
                    RpcRejectReason::RateLimited => &mut self.rate_limited,
                    RpcRejectReason::Invalid(_) => &mut self.invalid,
                } += 1;
                if let Some(c) = slot {
                    c.rejected += 1;
                }
            }
        }
    }

    /// Every rejection, of any reason.
    pub fn rejected(&self) -> u64 {
        self.unknown_rpc
            + self.wrong_direction
            + self.oversize
            + self.malformed
            + self.rate_limited
            + self.invalid
    }
}

/// The seconds' worth of `MAX_PER_SECOND` the server's bucket holds; the client's holds one.
pub const SERVER_BURST_SECONDS: u16 = 3;

/// The rejections recorded per connection in [`RpcRejections`] between two emptyings.
pub const MAX_RECORDED_REJECTIONS: usize = 16;

/// A token bucket of `MAX_PER_SECOND` per second with a burst of `burst` seconds' worth, refilled
/// by ticks, in whole units of `1 / tick_rate` of a token so it is exact and deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bucket {
    units: u64,
    last: u64,
}

impl Bucket {
    /// A full bucket at `now`.
    pub fn full(now: u64, per_second: u16, hz: u16, burst: u16) -> Self {
        Self {
            units: u64::from(per_second) * u64::from(hz.max(1)) * u64::from(burst.max(1)),
            last: now,
        }
    }

    /// Refills to `now`, then takes one token if there is one.
    pub fn take(&mut self, now: u64, per_second: u16, hz: u16, burst: u16) -> bool {
        let hz = u64::from(hz.max(1));
        let cap = u64::from(per_second) * hz * u64::from(burst.max(1));
        let elapsed = now.saturating_sub(self.last);
        self.units = cap.min(
            self.units
                .saturating_add(elapsed.saturating_mul(u64::from(per_second))),
        );
        self.last = self.last.max(now);
        if self.units >= hz {
            self.units -= hz;
            true
        } else {
            false
        }
    }
}

/// Per connection, the buckets of the `ToServer` RPCs it has sent, by RPC id, sorted. A
/// connection that sends nothing holds none, and the most it can hold is the number of
/// `ToServer` RPCs it has used.
#[derive(Clone, Debug, Default)]
pub(crate) struct Buckets(Vec<(u16, Bucket)>);

impl Buckets {
    pub fn take(&mut self, id: u16, now: u64, per_second: u16, hz: u16, burst: u16) -> bool {
        let at = match self.0.binary_search_by_key(&id, |(i, _)| *i) {
            Ok(at) => at,
            Err(at) => {
                self.0
                    .insert(at, (id, Bucket::full(now, per_second, hz, burst)));
                at
            }
        };
        self.0[at].1.take(now, per_second, hz, burst)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// Decodes, validates and delivers one RPC type's messages; the registry holds one per RPC.
pub(crate) trait Deliver: Send + Sync {
    /// Decodes the payload in `r` (to its end, padding checked), runs the validator when there
    /// is one, and appends an [`RpcReceived`] to the world's [`RpcInbox`].
    /// `Err(None)` for a payload that does not decode, a protocol error; `Err(Some(reason))`
    /// for the validator's refusal, whatever the reason it gives.
    fn deliver(
        &self,
        world: &mut World,
        r: &mut BitReader<'_>,
        from: ConnectionId,
        tick: u64,
        about: Option<NetEntity>,
    ) -> Result<(), Option<RpcRejectReason>>;

    /// Empties the world's inbox for this RPC.
    fn clear(&self, world: &mut World);
}

pub(crate) struct Typed<R: Rpc, V: RpcValidator<R>> {
    pub validator: Option<V>,
    pub _rpc: PhantomData<fn() -> R>,
}

/// A validator that accepts everything, for RPCs that run on the client, where nothing
/// validates.
pub(crate) struct NoValidator;

impl<R: Rpc> RpcValidator<R> for NoValidator {
    fn validate(&self, _: ConnectionId, _: &R, _: &World) -> Result<(), RpcRejectReason> {
        Ok(())
    }
}

impl<R: Rpc, V: RpcValidator<R>> Deliver for Typed<R, V> {
    fn deliver(
        &self,
        world: &mut World,
        r: &mut BitReader<'_>,
        from: ConnectionId,
        tick: u64,
        about: Option<NetEntity>,
    ) -> Result<(), Option<RpcRejectReason>> {
        let rpc = R::decode(r).map_err(|_| None)?;
        check_padding(r).map_err(|_| None)?;
        if let Some(v) = &self.validator {
            v.validate(from, &rpc, world).map_err(Some)?;
        }
        let received = RpcReceived {
            from,
            rpc,
            tick,
            about,
        };
        match world.resource_mut::<RpcInbox<R>>() {
            Some(inbox) => inbox.received.push(received),
            None => world.insert_resource(RpcInbox {
                received: vec![received],
            }),
        }
        Ok(())
    }

    fn clear(&self, world: &mut World) {
        if let Some(inbox) = world.resource_mut::<RpcInbox<R>>() {
            inbox.received.clear();
        }
    }
}

fn rejections(world: &mut World) -> &mut RpcRejections {
    if world.resource::<RpcRejections>().is_none() {
        world.insert_resource(RpcRejections::default());
    }
    world
        .resource_mut::<RpcRejections>()
        .expect("inserted above")
}

/// Counts a rejection in `from`'s totals in the world's [`RpcRejections`]; every rejection
/// goes through here, listed or not.
pub(crate) fn count_rejected(
    world: &mut World,
    from: ConnectionId,
    reason: RpcRejectReason,
    disconnected: bool,
) {
    rejections(world).count(from, reason, disconnected);
}

/// Appends `rejected` to the world's [`RpcRejections`].
pub(crate) fn push_rejected(world: &mut World, rejected: RpcRejected) {
    let r = rejections(world);
    r.rejected.push(rejected);
    r.recorded += 1;
}

/// Drops the totals of clients no longer connected.
pub(crate) fn prune_rejection_totals(world: &mut World, connected: impl Fn(ConnectionId) -> bool) {
    if let Some(r) = world.resource_mut::<RpcRejections>()
        && r.totals.keys().any(|&id| !connected(id))
    {
        r.totals.retain(|&id, _| connected(id));
    }
}

pub(crate) fn clear_rejected(world: &mut World) {
    if let Some(r) = world.resource_mut::<RpcRejections>() {
        r.rejected.clear();
    }
}

impl From<Direction> for RpcDirection {
    fn from(v: Direction) -> Self {
        match v {
            Direction::ToServer => Self::ToServer,
            Direction::ToClient => Self::ToClient,
            Direction::Multicast => Self::Multicast,
        }
    }
}

impl From<RpcDirection> for Direction {
    fn from(v: RpcDirection) -> Self {
        match v {
            RpcDirection::ToServer => Self::ToServer,
            RpcDirection::ToClient => Self::ToClient,
            RpcDirection::Multicast => Self::Multicast,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_allows_its_burst_then_its_rate() {
        // 4 per second at 60 Hz: a burst of 4, then one every 15 ticks.
        let mut b = Bucket::full(0, 4, 60, 1);
        assert!((0..4).all(|_| b.take(0, 4, 60, 1)));
        assert!(!b.take(0, 4, 60, 1));
        assert!(!b.take(14, 4, 60, 1));
        assert!(b.take(15, 4, 60, 1));
        assert!(!b.take(15, 4, 60, 1));
        // A long gap refills to the burst, never past it.
        assert!((0..4).all(|_| b.take(10_000, 4, 60, 1)));
        assert!(!b.take(10_000, 4, 60, 1));
        // Over a second, at most burst + rate.
        let mut b = Bucket::full(0, 10, 60, 1);
        let mut taken = 0;
        for t in 0..60u64 {
            for _ in 0..5 {
                taken += usize::from(b.take(t, 10, 60, 1));
            }
        }
        assert_eq!(
            taken,
            10 + 9,
            "the burst, then one every 6 ticks from tick 6 to 54"
        );
    }

    /// Security's ruling on REPL-42 (`reviews/p4m-repl42-burst-ruling.md`, condition 1): the
    /// server's burst is three seconds of each RPC's rate, a constant. Changing it changes this
    /// test, and goes back to security.
    #[test]
    fn the_server_burst_is_three_seconds() {
        assert_eq!(SERVER_BURST_SECONDS, 3);
    }

    /// REPL-42 ruling, condition 2: the server's bucket admits exactly its burst, then exactly
    /// its rate a second, and banks no more than its burst however long it idles. At 4 and 60 a
    /// second, at 60 Hz.
    #[test]
    fn the_server_bucket_admits_exactly_its_burst_then_its_rate() {
        let w = u64::from(SERVER_BURST_SECONDS);
        for r in [4u16, 60] {
            let rate = u64::from(r);
            let take_all = |b: &mut Bucket, now: u64| {
                let mut n = 0u64;
                while b.take(now, r, 60, SERVER_BURST_SECONDS) {
                    n += 1;
                    assert!(n <= 10 * w * rate, "the bucket never empties");
                }
                n
            };
            let mut b = Bucket::full(0, r, 60, SERVER_BURST_SECONDS);
            assert_eq!(take_all(&mut b, 0), w * rate, "{r}/s: the full bucket");
            assert!(!b.take(0, r, 60, SERVER_BURST_SECONDS), "{r}/s: then none");
            assert_eq!(
                take_all(&mut b, 60),
                rate,
                "{r}/s: a second later, the rate"
            );
            // Ten seconds idle bank only the burst.
            assert_eq!(
                take_all(&mut b, 60 + 600),
                w * rate,
                "{r}/s: after 10 s idle"
            );
        }
    }

    #[test]
    fn buckets_are_kept_only_for_rpcs_sent() {
        let mut b = Buckets::default();
        assert_eq!(b.len(), 0);
        assert!(b.take(7, 0, 1, 60, 1));
        assert!(!b.take(7, 0, 1, 60, 1));
        assert!(b.take(3, 0, 1, 60, 1));
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn every_direction_maps_to_the_variant_of_the_same_name() {
        for (attr, ours) in [
            (Direction::ToServer, RpcDirection::ToServer),
            (Direction::ToClient, RpcDirection::ToClient),
            (Direction::Multicast, RpcDirection::Multicast),
        ] {
            assert_eq!(RpcDirection::from(attr), ours);
            assert_eq!(Direction::from(ours), attr);
            assert_eq!(format!("{attr:?}"), format!("{ours:?}"));
        }
    }
}
