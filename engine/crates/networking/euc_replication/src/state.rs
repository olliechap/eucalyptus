//! The oracle's comparable state, the client's id map, reports and ECS events.

use std::collections::BTreeMap;
use std::marker::PhantomData;

use euc_ecs::{Entity, Event, World};

use crate::wire::Enc;
use crate::{ComponentNetId, NetEntity, ReplicationRegistry};

/// A replicated view as encoded bytes per NetEntity and ComponentNetId. Equal states mean equal
/// quantised values, because every registered codec re-encodes a decoded value to the same
/// bytes. The oracle comparison: REPL-03's tests, REPL-04, the desync detector.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplicatedState {
    entities: BTreeMap<NetEntity, Vec<(ComponentNetId, Vec<u8>)>>,
}

impl ReplicatedState {
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The entities, in NetEntity order, each with its components in ComponentNetId order.
    pub fn iter(&self) -> impl Iterator<Item = (NetEntity, &[(ComponentNetId, Vec<u8>)])> + '_ {
        self.entities.iter().map(|(n, c)| (*n, c.as_slice()))
    }

    /// The first entity, and component if any, where the two differ, for test messages. The
    /// component is `None` when only one side holds the entity.
    pub fn first_difference(&self, other: &Self) -> Option<(NetEntity, Option<ComponentNetId>)> {
        let mut a = self.entities.iter().peekable();
        let mut b = other.entities.iter().peekable();
        loop {
            match (a.peek(), b.peek()) {
                (None, None) => return None,
                (Some((n, _)), None) | (None, Some((n, _))) => return Some((**n, None)),
                (Some((na, ca)), Some((nb, cb))) => {
                    if na != nb {
                        return Some(((**na).min(**nb), None));
                    }
                    if ca != cb {
                        let at = ca.iter().zip(cb.iter()).find(|(x, y)| x != y);
                        let id = match at {
                            Some((x, y)) => x.0.min(y.0),
                            None if ca.len() > cb.len() => ca[cb.len()].0,
                            None => cb[ca.len()].0,
                        };
                        return Some((**na, Some(id)));
                    }
                    a.next();
                    b.next();
                }
            }
        }
    }

    /// Sets `net`'s `id` to `bytes`, keeping id order.
    pub(crate) fn put(&mut self, net: NetEntity, id: ComponentNetId, bytes: Vec<u8>) {
        let components = self.entities.entry(net).or_default();
        match components.binary_search_by_key(&id, |(c, _)| *c) {
            Ok(i) => components[i].1 = bytes,
            Err(i) => components.insert(i, (id, bytes)),
        }
    }

    /// Adds `entity`'s registered components that pass `keep`, under `net`.
    pub(crate) fn add(
        &mut self,
        registry: &ReplicationRegistry,
        world: &World,
        net: NetEntity,
        entity: Entity,
        mut keep: impl FnMut(ComponentNetId) -> bool,
    ) {
        let mut components = Vec::new();
        for c in registry.components() {
            if !keep(c.net_id) {
                continue;
            }
            if let Ok(Some(enc)) = Enc::new(c.max_bits, |w| (c.encode[0])(world, entity, w)) {
                components.push((c.net_id, enc.bytes));
            }
        }
        self.entities.insert(net, components);
    }
}

/// Client side: NetEntity to Entity and back, with each entity's state tick. Read-only outside
/// the crate.
#[derive(Clone, Debug, Default)]
pub struct NetEntityMap {
    by_net: BTreeMap<NetEntity, (Entity, u64)>,
    by_entity: BTreeMap<u64, NetEntity>,
}

impl NetEntityMap {
    pub fn entity(&self, net: NetEntity) -> Option<Entity> {
        self.by_net.get(&net).map(|(e, _)| *e)
    }

    pub fn net(&self, entity: Entity) -> Option<NetEntity> {
        self.by_entity.get(&entity.to_bits()).copied()
    }

    pub fn len(&self) -> usize {
        self.by_net.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_net.is_empty()
    }

    /// Every mapped entity, in NetEntity order.
    pub fn iter(&self) -> impl Iterator<Item = (NetEntity, Entity)> + '_ {
        self.by_net.iter().map(|(n, (e, _))| (*n, *e))
    }

    pub(crate) fn insert(&mut self, net: NetEntity, entity: Entity, tick: u64) {
        self.by_net.insert(net, (entity, tick));
        self.by_entity.insert(entity.to_bits(), net);
    }

    pub(crate) fn remove(&mut self, net: NetEntity) -> Option<Entity> {
        let (entity, _) = self.by_net.remove(&net)?;
        self.by_entity.remove(&entity.to_bits());
        Some(entity)
    }

    pub(crate) fn contains(&self, net: NetEntity) -> bool {
        self.by_net.contains_key(&net)
    }

    /// The server tick the entity's snapshot-stream state is from: its `Spawn`'s, then the newest
    /// state applied.
    pub fn state_tick(&self, net: NetEntity) -> Option<u64> {
        self.by_net.get(&net).map(|(_, t)| *t)
    }

    pub(crate) fn set_state_tick(&mut self, net: NetEntity, tick: u64) {
        if let Some((_, t)) = self.by_net.get_mut(&net) {
            *t = tick;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.by_net.clear();
        self.by_entity.clear();
    }
}

/// What one [`crate::ReplicationClient::receive`] did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ApplyReport {
    /// Proxies spawned by `Spawn`.
    pub spawned: u32,
    /// Proxies despawned: by `Despawn`, by a disconnect, or found despawned by the client's own
    /// code.
    pub despawned: u32,
    /// Components inserted because their value changed.
    pub updated: u32,
    pub removed: u32,
    /// Snapshot entries and snapshot `EventState`s older than the entity's state tick.
    pub dropped_stale: u32,
    /// Snapshot entries for an entity the client does not hold and could not buffer.
    pub dropped_unknown: u32,
    /// `SnapshotMsg`s refused whole.
    pub malformed: u32,
    /// Delta entries decoded.
    pub deltas: u32,
    /// Full-state entries decoded.
    pub full_states: u32,
    /// Entries for an entity not spawned yet, kept until its `Spawn`.
    pub buffered: u32,
    /// Buffered entries dropped: too old, or past the buffer's entity limit.
    pub buffer_dropped: u32,
    /// `Spawn`s older than a buffered state the prune dropped, each asking for full state in
    /// the next `SnapshotNack` (REPL-23, from REPL-33's N5).
    pub pruned_heals: u32,
    /// Deltas skipped because the client no longer holds their baseline.
    pub missing_baseline: u32,
    /// Entities named in the `SnapshotNack`s sent.
    pub nacks_sent: u32,
    /// `Ownership` messages applied (REPL-08).
    pub ownership: u32,
    /// Of those, ones whose `at_tick` was at or before the newest server tick heard: too late
    /// for prediction to start on time.
    pub ownership_late: u32,
    /// `Owner` values on proxies that client code changed, put back.
    pub owner_restored: u32,
    /// Owner slots newer than any handed over, received.
    pub owner_slots: u32,
    /// Values handed to sinks (REPL-22).
    pub routed: u32,
    /// `ReplicationSink::remove` calls.
    pub routed_removed: u32,
    /// Replay keyframe records handed to a keyframe sink on a seek (REPL-41).
    pub keyframe_records: u32,
    /// Replay keyframe records skipped for want of a sink, per source id, in the order first
    /// met (REPL-41 R2): a viewer without the crate that wrote them still plays the entities.
    pub keyframe_unhandled: Vec<(u64, u32)>,
}

/// What one [`crate::ReplicationServer::send`] did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SendReport {
    /// Clients whose `Hello` passed.
    pub clients: u32,
    /// Entities holding a NetEntity.
    pub entities: u32,
    pub bytes: u64,
    pub messages: u32,
    /// Clients whose reliable writes stopped on `WouldBlock` this tick.
    pub blocked: u32,
    /// `Spawn`s and components larger than the `events` limit.
    pub too_big: u32,
    /// Components that failed to encode, and entities whose `NetReplicate` names a class the
    /// registry does not hold (each counted every tick, logged once).
    pub encode_errors: u32,
    /// Replicated entities waiting for a free dynamic index.
    pub waiting: u32,
    /// Components encoded into the state history (delta mode).
    pub encoded: u32,
    /// Entities considered for snapshot state, over every client.
    pub candidates: u32,
    /// Snapshot entries sent as deltas.
    pub deltas: u32,
    /// Snapshot entries sent as full state.
    pub full_states: u32,
    /// Entity bodies reused from another client's encode this tick. Clients sent to by different
    /// jobs do not share encodes, so this falls as the pool of
    /// [`crate::ReplicationServer::set_jobs`] grows.
    pub cache_hits: u32,
    /// Sends that rescanned the world (the first, and after a lost change record).
    pub resyncs: u32,
    /// `SnapshotNack` entities honoured since the last send.
    pub nacks: u32,
    /// `SnapshotNack` entities ignored (over the per-tick limit, unknown, or malformed).
    pub nacks_dropped: u32,
    /// Encodings the state history refused for size.
    pub history_refused: u32,
    /// `Ownership` messages sent.
    pub ownership: u32,
    /// Owned entities held past the cap of 8 per client per tick: unchanged owned entities that
    /// wait their turn (REPL-24, REPL-07), and owned writes past the resend-until-acked list's
    /// cap, which resend only on loss. Both are counted here.
    pub owned_resends_deferred: u32,
    /// Entities judged to need a send only because they were unsettled: a state newer than the
    /// acked one may have reached the client (sent to it as the owner, or reported lost, which
    /// is a guess), and nothing else about them had changed (REPL-32).
    pub unsettled_candidates: u32,
    /// Snapshot records written only because their entity was unsettled: an empty delta against
    /// the acked state, which would otherwise count as covered with no send, or the record of
    /// an entity counted in `unsettled_candidates`. About one for each loss guess and each move
    /// away from an owner whose state then equals the acked one; none once settled (REPL-32).
    pub unsettled_records: u32,
    /// Clients disconnected because an `events` message went undelivered for
    /// `RELIABLE_STALL_TIMEOUT_S` (REPL-33).
    pub reliable_stalls: u32,
    /// Entities whose `Spawn` the client was given this send (REPL-33): each owes one record,
    /// written once it is a candidate, if no state was sent after delivery anyway.
    pub spawns_delivered: u32,
    /// Entities the reliable path (`Despawn`, `Spawn`, `EventState`) looked at, over every
    /// client: with nothing changed, none (REPL-20).
    pub reliable_visits: u32,
    /// Changed entities the reliable path skipped, over every client: a snapshot-only change
    /// whose oversize verdict could not change (REPL-07).
    pub reliable_skipped: u32,
    /// RPC messages written, a multicast once per client (REPL-05).
    pub rpcs: u32,
    /// RPC messages transport refused and that were dropped: unreliable ones, and multicast
    /// copies. A refused reliable `ToClient` RPC stays queued and is not counted.
    pub rpcs_dropped: u32,
    /// Entities that became relevant to a client, over every client (REPL-06).
    pub relevancy_enters: u32,
    /// Entities that stopped being relevant to a client, over every client.
    pub relevancy_leaves: u32,
    /// Relevant entities, in grace included, summed over clients.
    pub relevant: u32,
    /// Grid members the spatial pass looked at, over every client.
    pub relevancy_visits: u32,
    /// Candidates a [`crate::RelevancyPolicy`] dropped, over every client.
    pub relevancy_dropped: u32,
    /// Clients with no view point while placed entities exist: they see none of them.
    pub no_view: u32,
    /// Entities with no `NetOrigin` whose class is not global, which in
    /// [`crate::RelevancyMode::Spatial`] reach only their owner and forced clients.
    pub withheld_unplaced: u32,
    /// Entities unchanged for their class's dormancy delay.
    pub dormant: u32,
    /// Snapshot candidates the byte budget held back (REPL-07); they wait in the queue.
    pub budget_deferred: u32,
    /// Of those, due ones: waited `1/min_hz` already (REPL-07 review, R2).
    pub deadline_misses: u32,
    /// The oldest candidate's age, in ticks since its state was covered.
    pub max_age_ticks: u32,
    /// Owned entities written to their owner with the budget spent (REPL-24 outranks it).
    pub owned_in_debt: u32,
    /// Bytes charged to the clients' budgets this send: snapshots, reliable messages and RPCs.
    pub budget_bytes: u64,
    /// `SpawnBatch`es sent to joining clients this send, the entities in them and their bytes
    /// (REPL-10).
    pub join_batches: u32,
    pub join_entries: u32,
    pub join_bytes: u64,
    /// Batches of one entity larger than the join's share of the budget, sent alone: the only
    /// debt a join causes.
    pub join_overdrafts: u32,
    /// Clients disconnected this send because a catch-up batch was never acked.
    pub join_timeouts: u32,
    /// Enters past the mass-enter share (REPL-31): put on the catch-up path, and ones held to
    /// the next send because the last catch-up round still had batches unacked.
    pub mass_enter_paced: u32,
    pub mass_enter_held: u32,
    /// Entities whose `Spawn` fits no message, over every client: waiting for a change.
    pub parked: u32,
}

impl SendReport {
    /// Adds another part of the same send: counts add up, and the oldest age wins.
    pub(crate) fn add(&mut self, part: &SendReport) {
        // Every field by name, so that a new one has to be given its rule.
        let SendReport {
            clients,
            entities,
            bytes,
            messages,
            blocked,
            too_big,
            encode_errors,
            waiting,
            encoded,
            candidates,
            deltas,
            full_states,
            cache_hits,
            resyncs,
            nacks,
            nacks_dropped,
            history_refused,
            ownership,
            owned_resends_deferred,
            unsettled_candidates,
            unsettled_records,
            reliable_stalls,
            spawns_delivered,
            reliable_visits,
            reliable_skipped,
            rpcs,
            rpcs_dropped,
            relevancy_enters,
            relevancy_leaves,
            relevant,
            relevancy_visits,
            relevancy_dropped,
            no_view,
            withheld_unplaced,
            dormant,
            budget_deferred,
            deadline_misses,
            max_age_ticks,
            owned_in_debt,
            budget_bytes,
            join_batches,
            join_entries,
            join_bytes,
            join_overdrafts,
            join_timeouts,
            mass_enter_paced,
            mass_enter_held,
            parked,
        } = *part;
        self.clients += clients;
        self.entities += entities;
        self.bytes += bytes;
        self.messages += messages;
        self.blocked += blocked;
        self.too_big += too_big;
        self.encode_errors += encode_errors;
        self.waiting += waiting;
        self.encoded += encoded;
        self.candidates += candidates;
        self.deltas += deltas;
        self.full_states += full_states;
        self.cache_hits += cache_hits;
        self.resyncs += resyncs;
        self.nacks += nacks;
        self.nacks_dropped += nacks_dropped;
        self.history_refused += history_refused;
        self.ownership += ownership;
        self.owned_resends_deferred += owned_resends_deferred;
        self.unsettled_candidates += unsettled_candidates;
        self.unsettled_records += unsettled_records;
        self.reliable_stalls += reliable_stalls;
        self.spawns_delivered += spawns_delivered;
        self.reliable_visits += reliable_visits;
        self.reliable_skipped += reliable_skipped;
        self.rpcs += rpcs;
        self.rpcs_dropped += rpcs_dropped;
        self.relevancy_enters += relevancy_enters;
        self.relevancy_leaves += relevancy_leaves;
        self.relevant += relevant;
        self.relevancy_visits += relevancy_visits;
        self.relevancy_dropped += relevancy_dropped;
        self.no_view += no_view;
        self.withheld_unplaced += withheld_unplaced;
        self.dormant += dormant;
        self.budget_deferred += budget_deferred;
        self.deadline_misses += deadline_misses;
        self.max_age_ticks = self.max_age_ticks.max(max_age_ticks);
        self.owned_in_debt += owned_in_debt;
        self.budget_bytes += budget_bytes;
        self.join_batches += join_batches;
        self.join_entries += join_entries;
        self.join_bytes += join_bytes;
        self.join_overdrafts += join_overdrafts;
        self.join_timeouts += join_timeouts;
        self.mass_enter_paced += mass_enter_paced;
        self.mass_enter_held += mass_enter_held;
        self.parked += parked;
    }
}

/// A client's join in progress, or how it went ([`crate::ReplicationServer::join_status`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct JoinStatus {
    /// Entities still queued for a batch.
    pub queued: u32,
    /// Entities in batches the client has not acked, and those batches' bytes.
    pub in_flight: u32,
    pub in_flight_bytes: u32,
    /// Entities whose `Spawn` fits no message: left out of the join.
    pub parked: u32,
    /// Batches sent, the entities in them and their bytes.
    pub batches: u32,
    pub entries: u32,
    pub bytes: u64,
    /// Batches that took the budget into debt: one entity larger than the share, alone.
    pub overdrafts: u32,
    /// The least the client's byte budget held after a send's batches, in bits, over the sends
    /// whose batches were not an overdraft; `None` before such a send or in full-state mode.
    /// Never below 0: the join spends only what this send's other writes left (C6).
    pub least_budget_bits: Option<i64>,
    /// The tick of the client's first send, and of the last batch's ack.
    pub began_tick: Option<u64>,
    pub done_tick: Option<u64>,
    /// Catch-up rounds a mass enter opened after the join (REPL-31). The counts above include
    /// their batches, and `done_tick` is the newest round's last ack.
    pub rounds: u32,
}

/// Sent on the client when a `Spawn` creates a proxy. An ECS event, sent in `NetReceive`
/// outside any schedule: the world's next schedule run flips it to readable at its end, so
/// systems read it in the run after that, one tick after the proxy appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetSpawned {
    pub entity: Entity,
    pub net: NetEntity,
}

/// Sent on the client, for a component type a client asked for with
/// [`crate::ReplicationClient::notify`], when replication gives a proxy a new value of it: a
/// `Spawn` that carries it, or a state or event whose value differs from the one held (one
/// handed to a sink counts when the sink's value changes). Sent after the whole message that
/// carried it applies, in `NetReceive`, readable as [`NetSpawned`] is. Named for the spec's
/// `Replicated<T>`, which the derive trait's name takes (REPL-23).
pub struct NetReplicated<T> {
    pub entity: Entity,
    pub net: NetEntity,
    /// The server tick of the value.
    pub tick: u64,
    marker: PhantomData<fn() -> T>,
}

impl<T> NetReplicated<T> {
    pub fn new(entity: Entity, net: NetEntity, tick: u64) -> Self {
        Self {
            entity,
            net,
            tick,
            marker: PhantomData,
        }
    }
}

impl<T> Clone for NetReplicated<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for NetReplicated<T> {}

impl<T> PartialEq for NetReplicated<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.entity, self.net, self.tick) == (other.entity, other.net, other.tick)
    }
}

impl<T> Eq for NetReplicated<T> {}

impl<T> std::fmt::Debug for NetReplicated<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetReplicated")
            .field("type", &std::any::type_name::<T>())
            .field("entity", &self.entity)
            .field("net", &self.net)
            .field("tick", &self.tick)
            .finish()
    }
}

impl<T: 'static> Event for NetReplicated<T> {}

/// Sent on the client, for a component type asked for with
/// [`crate::ReplicationClient::notify`], when the server removes it from a proxy that stays.
/// A despawn sends [`NetDespawned`] instead. Sent as [`NetReplicated`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetRemoved {
    pub entity: Entity,
    pub net: NetEntity,
    pub component: ComponentNetId,
    pub tick: u64,
}

impl Event for NetRemoved {}
impl Event for NetSpawned {}
impl Event for NetDespawned {}
impl Event for NetOwnership {}

/// Sent on the client when it learns that it owns a proxy from `at_tick` (`owned`), or stops
/// owning it: on receipt of the server's `Ownership`, often ahead of `at_tick`, and on a `Spawn`
/// of an entity it owns (`at_tick` the spawn's tick). The proxy's `Owner` switches at the first
/// server tick heard at or after `at_tick`; [`crate::ReplicationClient::ownership`] gives the
/// state to a system that missed the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetOwnership {
    pub entity: Entity,
    pub net: NetEntity,
    pub owned: bool,
    pub at_tick: u64,
}

/// Sent on the client when a proxy goes away: it left this client's view. That is not a
/// destruction signal: the entity may have moved out of relevancy (REPL-06), been dropped by a
/// policy, or been destroyed, and the wire does not say which. Gameplay that needs "destroyed"
/// sends it as an event or RPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetDespawned {
    pub net: NetEntity,
}
