//! The change-driven gather (REPL-04): what changed since the last send, from ECS-11 change
//! stamps and ECS-19 removal records, encoded once into the state history.
//!
//! At bind (the first gather) the gatherer tracks removals for every bound component and for
//! `NetReplicate`, `NetId`, `Owner`, `NetOrigin` and `NetTeam`, and resyncs. Every input that
//! decides what a client may see (`Owner`, and since REPL-06 `NetOrigin` and `NetTeam`) is read
//! through both change stamps and removal records; the last two go to `placed`. Each later
//! gather:
//!
//! 1. `now = world.advance_change_tick()`;
//! 2. `removals_since(last)` once;
//! 3. `changed_since(id, last)` for each bound component and for `NetReplicate`, `NetId` and
//!    `Owner`;
//! 4. `last = now`.
//!
//! A `NetReplicate` or `NetId` record or change goes to `touched` (the server's `assign` and
//! `NetId` restore run from it); an `Owner` one to `owners` (the entity's facts). Component
//! records and changes are resolved to NetEntities, sorted, deduplicated and encoded once:
//! [`StateHistory::set`] records only an encoding that differs, so a same-value write, or a stamp
//! ECS-11's window reports twice, is not a change. A removal record clears the component unless
//! `has_component` says it is back. A record for an entity outside the table is ignored.
//!
//! On `RemovalsLost`, and on the first gather, `resync` is set: [`Gatherer::encode`] then walks
//! the whole table, re-encodes and records only the differences from the latest state. It never
//! touches older history. `last = now` either way. On a resync `touched` and `owners` are
//! incomplete, since the `NetReplicate`, `NetId` and `Owner` removal records were lost too: the
//! server's `assign`, `NetId` restore and facts must fall back to their full scans then.
//!
//! Entities `assign` gives a new NetEntity this tick (a new `NetReplicate`, one that waited for an
//! index, a class change) are encoded whole, since their components may predate the NetEntity.

use euc_ecs::{ComponentId, EcsError, Entity, World};
use euc_transport::BitWriter;

use crate::history::StateHistory;
use crate::{
    ComponentNetId, NetEntity, NetId, NetOrigin, NetRelevancyParent, NetReplicate, NetTeam, Owner,
    ReplicationRegistry,
};

/// What one gather found. Reused between gathers.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// Every tracked record was lost, or this is the first gather: walk the whole table.
    pub resync: bool,
    /// Entities whose `NetReplicate` or `NetId` changed or was removed, in record order, with
    /// repeats.
    pub touched: Vec<Entity>,
    /// Entities whose `Owner` changed or was removed, with repeats.
    pub owners: Vec<Entity>,
    /// Entities whose `NetOrigin` or `NetTeam` changed or was removed, with repeats (REPL-06).
    pub placed: Vec<Entity>,
    /// Component changes and removals by entity, with repeats.
    components: Vec<(Entity, ComponentNetId)>,
}

/// What [`Gatherer::encode`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Encoded {
    /// Components encoded.
    pub encoded: u32,
    /// Of those, changes recorded in the history.
    pub changed: u32,
    /// Components that failed to encode.
    pub errors: u32,
}

/// See the module doc.
#[derive(Debug)]
pub(crate) struct Gatherer {
    /// `None` until the first gather.
    last: Option<u64>,
    net_replicate: Option<ComponentId>,
    net_id: Option<ComponentId>,
    owner: Option<ComponentId>,
    origin: Option<ComponentId>,
    /// `NetRelevancyParent` (REPL-26), read with the placement inputs.
    parent: Option<ComponentId>,
    team: Option<ComponentId>,
    /// Net ids by world `ComponentId`.
    by_component: Vec<Option<ComponentNetId>>,
    /// Scratch for one encoding, sized for the largest `max_bits`.
    scratch: Vec<u8>,
    /// This gather's changes resolved, sorted and deduplicated by `(NetEntity, id)`.
    pending: Vec<(NetEntity, ComponentNetId, Entity)>,
    pub changes: Changes,
    /// The NetEntities whose snapshot-stream state [`Self::encode`] changed, sorted and
    /// deduplicated.
    pub changed: Vec<NetEntity>,
    /// The same for event-stream state.
    pub event_changed: Vec<NetEntity>,
}

impl Gatherer {
    pub fn new(registry: &ReplicationRegistry) -> Self {
        let max = registry
            .components()
            .map(|c| c.max_bits.max(c.exact.map_or(0, |x| x.max_bits)))
            .max()
            .unwrap_or(0);
        Gatherer {
            last: None,
            net_replicate: None,
            net_id: None,
            owner: None,
            origin: None,
            parent: None,
            team: None,
            by_component: Vec::new(),
            scratch: vec![0; (max as usize).div_ceil(8) + 1],
            pending: Vec::new(),
            changes: Changes::default(),
            changed: Vec::new(),
            event_changed: Vec::new(),
        }
    }

    /// Reads what changed since the last gather into [`Self::changes`].
    pub fn gather(&mut self, world: &mut World, registry: &ReplicationRegistry) {
        let changes = &mut self.changes;
        changes.resync = false;
        changes.touched.clear();
        changes.owners.clear();
        changes.placed.clear();
        changes.components.clear();
        let Some(last) = self.last else {
            self.bind(world, registry);
            self.changes.resync = true;
            self.last = Some(world.advance_change_tick());
            return;
        };
        let now = world.advance_change_tick();
        match world.removals_since(last) {
            Ok(records) => {
                for r in records {
                    if Some(r.component) == self.net_replicate || Some(r.component) == self.net_id {
                        changes.touched.push(r.entity);
                    } else if Some(r.component) == self.owner {
                        changes.owners.push(r.entity);
                    } else if Some(r.component) == self.origin
                        || Some(r.component) == self.team
                        || Some(r.component) == self.parent
                    {
                        changes.placed.push(r.entity);
                    } else if let Some(id) = self
                        .by_component
                        .get(usize::from(r.component.0))
                        .copied()
                        .flatten()
                    {
                        changes.components.push((r.entity, id));
                    }
                }
            }
            Err(EcsError::RemovalsLost { .. }) => changes.resync = true,
            Err(error) => {
                tracing::warn!("replication could not read removals: {error}; resyncing");
                changes.resync = true;
            }
        }
        for c in registry.components() {
            changes.components.extend(
                world
                    .changed_since(c.component, last)
                    .map(|e| (e, c.net_id)),
            );
        }
        for id in [self.net_replicate, self.net_id].into_iter().flatten() {
            changes.touched.extend(world.changed_since(id, last));
        }
        if let Some(id) = self.owner {
            changes.owners.extend(world.changed_since(id, last));
        }
        for id in [self.origin, self.team, self.parent].into_iter().flatten() {
            changes.placed.extend(world.changed_since(id, last));
        }
        self.last = Some(now);
    }

    /// Encodes this gather's changes into `history` at its current tick: the whole table on a
    /// resync; else every component of each entity in `new` (the NetEntities `assign` created
    /// this tick, in NetEntity order), then the changed components of the other entities
    /// `resolve` maps. The history must hold every NetEntity `resolve`, `new` and `table` give.
    /// With `exact`, each `owner_exact` component it encodes on an entity with an `Owner` is
    /// also encoded exactly into `exact`, and removed there from an entity without one (REPL-25).
    #[allow(clippy::too_many_arguments)]
    pub fn encode<'t>(
        &mut self,
        world: &World,
        registry: &ReplicationRegistry,
        resolve: impl Fn(Entity) -> Option<NetEntity>,
        new: &[(NetEntity, Entity)],
        table: impl Iterator<Item = (NetEntity, Entity)> + 't,
        history: &mut StateHistory,
        mut exact: Option<&mut StateHistory>,
        mut on_error: impl FnMut(Entity, &'static str, &crate::ReplicationError),
    ) -> Encoded {
        let mut out = Encoded::default();
        self.changed.clear();
        self.event_changed.clear();
        debug_assert!(new.windows(2).all(|w| w[0].0 < w[1].0));
        if !self.changes.resync {
            for &(net, entity) in new {
                for c in registry.components() {
                    self.encode_one(
                        world,
                        registry,
                        net,
                        entity,
                        c.net_id,
                        history,
                        exact.as_deref_mut(),
                        &mut out,
                        &mut on_error,
                    );
                }
            }
        }
        if self.changes.resync {
            for (net, entity) in table {
                for c in registry.components() {
                    self.encode_one(
                        world,
                        registry,
                        net,
                        entity,
                        c.net_id,
                        history,
                        exact.as_deref_mut(),
                        &mut out,
                        &mut on_error,
                    );
                }
            }
            self.finish_changed();
            return out;
        }
        self.pending.clear();
        for &(entity, id) in &self.changes.components {
            if let Some(net) = resolve(entity)
                && new.binary_search_by_key(&net, |(n, _)| *n).is_err()
            {
                self.pending.push((net, id, entity));
            }
        }
        self.pending.sort_unstable_by_key(|&(net, id, _)| (net, id));
        self.pending.dedup_by_key(|&mut (net, id, _)| (net, id));
        let pending = std::mem::take(&mut self.pending);
        for &(net, id, entity) in &pending {
            self.encode_one(
                world,
                registry,
                net,
                entity,
                id,
                history,
                exact.as_deref_mut(),
                &mut out,
                &mut on_error,
            );
        }
        self.pending = pending;
        self.finish_changed();
        out
    }

    fn finish_changed(&mut self) {
        self.changed.sort_unstable();
        self.changed.dedup();
        self.event_changed.sort_unstable();
        self.event_changed.dedup();
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_one(
        &mut self,
        world: &World,
        registry: &ReplicationRegistry,
        net: NetEntity,
        entity: Entity,
        id: ComponentNetId,
        history: &mut StateHistory,
        exact: Option<&mut StateHistory>,
        out: &mut Encoded,
        on_error: &mut impl FnMut(Entity, &'static str, &crate::ReplicationError),
    ) {
        let Some(c) = registry.component(id) else {
            return;
        };
        let held = world.is_alive(entity) && world.has_component(entity, c.component);
        let value = if held {
            self.scratch.fill(0);
            let mut w = BitWriter::new(&mut self.scratch);
            match (c.encode[0])(world, entity, &mut w) {
                Ok(true) => {
                    let bits = u32::try_from(w.bits_written()).unwrap_or(u32::MAX);
                    w.finish();
                    out.encoded += 1;
                    Some(bits)
                }
                Ok(false) => None,
                Err(e) => {
                    out.errors += 1;
                    on_error(entity, c.name, &e);
                    return;
                }
            }
        } else {
            None
        };
        let value = value.map(|bits| (bits, &self.scratch[..(bits as usize).div_ceil(8)]));
        if history.set(net, id, value) {
            out.changed += 1;
            if c.desc.stream == crate::StreamKind::Snapshot {
                self.changed.push(net);
            } else {
                self.event_changed.push(net);
            }
        }
        if let Some(exact) = exact {
            self.encode_exact_one(world, c, net, entity, held, exact);
        }
    }

    /// Encodes `entity`'s `owner_exact` components into `exact` when it has an `Owner`, and
    /// removes them there when it has none (REPL-25): for an entity whose owner changed with no
    /// component change.
    pub fn encode_exact(
        &mut self,
        world: &World,
        registry: &ReplicationRegistry,
        net: NetEntity,
        entity: Entity,
        exact: &mut StateHistory,
    ) {
        for c in registry.components() {
            if c.exact.is_none() {
                continue;
            }
            let held = world.is_alive(entity) && world.has_component(entity, c.component);
            self.encode_exact_one(world, c, net, entity, held, exact);
        }
    }

    fn encode_exact_one(
        &mut self,
        world: &World,
        c: &crate::RegisteredComponent,
        net: NetEntity,
        entity: Entity,
        held: bool,
        exact: &mut StateHistory,
    ) {
        if c.exact.is_none() {
            return;
        }
        let owned = held && world.get::<crate::Owner>(entity).is_some();
        if !owned {
            // Nothing to record for an entity that never had one.
            if exact.latest(net, c.net_id).is_some() {
                exact.set(net, c.net_id, None);
            }
            return;
        }
        self.scratch.fill(0);
        let mut w = BitWriter::new(&mut self.scratch);
        // The quantised encode of the same value succeeded, so this one cannot fail on range;
        // a failure leaves the owner's history without the component, and the owner gets the
        // quantised state ([`crate::server`]'s `exact_at`).
        let bits = match (c.encode[1])(world, entity, &mut w) {
            Ok(true) => u32::try_from(w.bits_written()).unwrap_or(u32::MAX),
            _ => {
                exact.set(net, c.net_id, None);
                return;
            }
        };
        w.finish();
        exact.set(
            net,
            c.net_id,
            Some((bits, &self.scratch[..(bits as usize).div_ceil(8)])),
        );
    }

    fn bind(&mut self, world: &mut World, registry: &ReplicationRegistry) {
        let count = registry
            .components()
            .map(|c| usize::from(c.component.0) + 1)
            .max()
            .unwrap_or(0);
        self.by_component = vec![None; count];
        for c in registry.components() {
            self.by_component[usize::from(c.component.0)] = Some(c.net_id);
            world.track_removals(c.component);
        }
        self.net_replicate = Some(bind::<NetReplicate>(world));
        self.net_id = Some(bind::<NetId>(world));
        self.owner = Some(bind::<Owner>(world));
        self.origin = Some(bind_named::<NetOrigin>(world, "euc_replication::NetOrigin"));
        self.parent = Some(bind_named::<NetRelevancyParent>(
            world,
            "euc_replication::NetRelevancyParent",
        ));
        self.team = Some(bind::<NetTeam>(world));
        for id in [
            self.net_replicate,
            self.net_id,
            self.owner,
            self.origin,
            self.team,
            self.parent,
        ]
        .into_iter()
        .flatten()
        {
            world.track_removals(id);
        }
    }
}

/// The world's id for `T`, registering it under its reflected path, as `World::register_reflect`
/// would, when the world has none yet.
fn bind<T: euc_ecs::Component + euc_reflect::Reflect>(world: &mut World) -> ComponentId {
    world
        .component_id_of::<T>()
        .unwrap_or_else(|| world.register_component::<T>(T::type_info().path, false))
}

/// The world's id for `T`, registering it under `name` when the world has none yet.
pub(crate) fn bind_named<T: euc_ecs::Component>(
    world: &mut World,
    name: &'static str,
) -> ComponentId {
    world
        .component_id_of::<T>()
        .unwrap_or_else(|| world.register_component::<T>(name, false))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use euc_ecs::{Component, WorldDesc};
    use euc_reflect::Reflect;
    use euc_transport::NetCodec;

    use super::*;
    use crate::history::StateBuf;
    use crate::{Replicated, ReplicationRegistry};

    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = snapshot)]
    pub struct Health(#[net(range = 0..=100)] pub u8);
    impl Component for Health {}

    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = snapshot, condition = OwnerOnly)]
    pub struct Spot {
        #[net(range = -8.0..=8.0, precision = 0.5)]
        pub x: f32,
        pub tag: u16,
    }
    impl Component for Spot {}

    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = snapshot)]
    pub enum Mode {
        Idle,
        Busy(#[net(range = 0..=3)] u8),
    }
    impl Component for Mode {}

    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = event)]
    pub struct Name(pub u32);
    impl Component for Name {}

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    type State = Vec<(ComponentNetId, u32, Vec<u8>)>;

    /// REPL-03's full gather of one entity: every snapshot-stream component encoded.
    fn full(world: &World, registry: &ReplicationRegistry, entity: Entity) -> State {
        let mut out = Vec::new();
        for c in registry.components() {
            if c.desc.stream != crate::StreamKind::Snapshot {
                continue;
            }
            let mut buf = vec![0u8; (c.max_bits as usize).div_ceil(8) + 1];
            let mut w = BitWriter::new(&mut buf);
            if (c.encode[0])(world, entity, &mut w).unwrap() {
                let bits = w.bits_written() as u32;
                w.finish();
                buf.truncate((bits as usize).div_ceil(8));
                out.push((c.net_id, bits, buf));
            }
        }
        out
    }

    fn mutate(world: &mut World, e: Entity, rng: &mut Rng) {
        match rng.below(9) {
            0 => world.insert(e, Health(rng.below(101) as u8)).unwrap(),
            // A same-value write: stamped, never a change.
            1 => {
                if let Some(h) = world.get::<Health>(e).cloned() {
                    world.insert(e, h).unwrap();
                }
            }
            2 => {
                let _ = world.remove::<Health>(e);
            }
            3 => world
                .insert(
                    e,
                    Spot {
                        x: rng.below(33) as f32 * 0.5 - 8.0,
                        tag: rng.below(3) as u16,
                    },
                )
                .unwrap(),
            4 => {
                let _ = world.remove::<Spot>(e);
            }
            5 => world
                .insert(
                    e,
                    if rng.below(2) == 0 {
                        Mode::Idle
                    } else {
                        Mode::Busy(rng.below(4) as u8)
                    },
                )
                .unwrap(),
            6 => {
                let _ = world.remove::<Mode>(e);
            }
            7 => world.insert(e, Name(rng.below(5) as u32)).unwrap(),
            // Removed and re-added within one tick.
            _ => {
                let _ = world.remove::<Health>(e);
                world.insert(e, Health(rng.below(101) as u8)).unwrap();
            }
        }
    }

    /// Random mutations over 3 × ring ticks, with spawns, despawns and, with a removal log of 64,
    /// bursts that lose records: for every live entity and every `b` in the ring, the history's
    /// state equals the full gather recorded at `b`, including a component whose last change left
    /// the ring.
    fn history_matches_full_encodes_with(capacity: u32, burst: bool) -> u32 {
        const RING: u16 = 32;
        let mut world = World::new(WorldDesc {
            removal_log_capacity: capacity,
            ..WorldDesc::default()
        });
        let mut builder = ReplicationRegistry::builder();
        builder.register::<Health>().unwrap();
        builder.register::<Spot>().unwrap();
        builder.register::<Mode>().unwrap();
        builder.register::<Name>().unwrap();
        let registry = builder.finish(&mut world).unwrap();
        let mut gatherer = Gatherer::new(&registry);
        let mut history = StateHistory::new(
            registry
                .components()
                .map(|c| (c.max_bits, c.desc.stream == crate::StreamKind::Snapshot)),
            RING,
        );
        let mut rng = Rng(11);
        let mut table: BTreeMap<NetEntity, Entity> = BTreeMap::new();
        let mut next = 0u32;
        let mut recorded: BTreeMap<(NetEntity, u64), State> = BTreeMap::new();
        let mut resyncs = 0;
        let mut buf = StateBuf::default();
        let mut quiet = None;
        // Entities whose components exist before they join the table (a late `NetReplicate`, a
        // wait for a free index), with the tick they join.
        let mut waiting: Vec<(Entity, u64, u64)> = Vec::new();
        let mut late_joins = 0;
        let mut class_changes = 0;
        for tick in 1..=(3 * u64::from(RING)) {
            let mut new: Vec<(NetEntity, Entity)> = Vec::new();
            // Spawns, joins, class changes and despawns.
            if table.len() + waiting.len() < 24 && rng.below(2) == 0 {
                let e = world.spawn();
                mutate(&mut world, e, &mut rng);
                waiting.push((e, tick, tick + rng.below(4)));
            }
            for (e, spawned, join) in std::mem::take(&mut waiting) {
                if join > tick {
                    if rng.below(2) == 0 {
                        mutate(&mut world, e, &mut rng);
                    }
                    waiting.push((e, spawned, join));
                    continue;
                }
                let net = NetEntity::new(next, 0).unwrap();
                next += 1;
                table.insert(net, e);
                new.push((net, e));
                if join > spawned {
                    late_joins += 1;
                }
            }
            if rng.below(8) == 0
                && let Some((&old, &e)) = table.iter().nth(rng.below(table.len() as u64) as usize)
                && Some(old) != quiet
                && !new.iter().any(|(n, _)| *n == old)
            {
                // A class change: the same entity under a new NetEntity, no component change.
                table.remove(&old);
                history.despawn(old);
                let net = NetEntity::new(next, 0).unwrap();
                next += 1;
                table.insert(net, e);
                new.push((net, e));
                class_changes += 1;
            }
            if rng.below(6) == 0
                && let Some((&net, &e)) = table.iter().nth(rng.below(table.len() as u64) as usize)
                && Some(net) != quiet
                && !new.iter().any(|(n, _)| *n == net)
            {
                world.despawn(e).unwrap();
                table.remove(&net);
                history.despawn(net);
            }
            for (&net, &e) in &table {
                // The quiet entity, and this tick's class changes, change nothing.
                if Some(net) == quiet || new.iter().any(|(n, _)| *n == net) && rng.below(2) == 0 {
                    continue;
                }
                for _ in 0..rng.below(4) {
                    mutate(&mut world, e, &mut rng);
                }
            }
            if burst && tick % 20 == 0 {
                let e = world.spawn();
                for _ in 0..100 {
                    world.insert(e, Health(1)).unwrap();
                    world.remove::<Health>(e).unwrap();
                }
                world.despawn(e).unwrap();
            }
            // After the first ring one entity stops changing.
            if tick == u64::from(RING) {
                quiet = table.keys().next().copied();
            }
            history.begin_tick(tick);
            for &(net, _) in &new {
                history.spawn(net);
            }
            gatherer.gather(&mut world, &registry);
            if gatherer.changes.resync {
                resyncs += 1;
            }
            let by_entity: BTreeMap<u64, NetEntity> =
                table.iter().map(|(n, e)| (e.to_bits(), *n)).collect();
            let encoded = gatherer.encode(
                &world,
                &registry,
                |e| by_entity.get(&e.to_bits()).copied(),
                &new,
                table.iter().map(|(n, e)| (*n, *e)),
                &mut history,
                None,
                |_, _, e| panic!("{e}"),
            );
            assert_eq!(encoded.errors, 0);
            for (&net, &e) in &table {
                recorded.insert((net, tick), full(&world, &registry, e));
            }
            for &net in table.keys() {
                for b in tick.saturating_sub(u64::from(RING) - 1).max(1)..=tick {
                    let Some(want) = recorded.get(&(net, b)) else {
                        assert!(!history.state_at(net, b, &mut buf), "{net:?} before spawn");
                        continue;
                    };
                    assert!(history.state_at(net, b, &mut buf), "{net:?} at {b}");
                    let got: State = buf
                        .iter()
                        .map(|(c, bits, bytes)| (c, bits, bytes.to_vec()))
                        .collect();
                    assert_eq!(&got, want, "{net:?} at {b}, tick {tick}");
                }
                let older = tick.checked_sub(u64::from(RING));
                if let Some(older) = older.filter(|o| *o > 0) {
                    assert!(!history.state_at(net, older, &mut buf));
                }
            }
        }
        // The quiet entity's state came from the floor.
        let quiet = quiet.unwrap();
        assert!(history.changed_tick(quiet).unwrap() <= u64::from(RING));
        assert!(
            late_joins > 5 && class_changes > 5,
            "{late_joins} late, {class_changes} class"
        );
        resyncs
    }

    #[test]
    fn history_matches_full_encodes() {
        assert_eq!(
            history_matches_full_encodes_with(65_536, false),
            1,
            "only the first gather"
        );
    }

    #[test]
    fn removal_bursts_resync_and_still_match() {
        assert!(history_matches_full_encodes_with(64, true) > 1);
    }

    #[test]
    fn a_quiet_tick_encodes_nothing() {
        let mut world = World::new(WorldDesc::default());
        let mut builder = ReplicationRegistry::builder();
        builder.register::<Health>().unwrap();
        let registry = builder.finish(&mut world).unwrap();
        let mut gatherer = Gatherer::new(&registry);
        let mut history = StateHistory::new(registry.components().map(|c| (c.max_bits, true)), 32);
        let e = world.spawn();
        world.insert(e, Health(5)).unwrap();
        let net = NetEntity::new(0, 0).unwrap();
        let resolve = |x: Entity| (x == e).then_some(net);
        for tick in 1..5 {
            history.begin_tick(tick);
            if tick == 1 {
                history.spawn(net);
            }
            gatherer.gather(&mut world, &registry);
            let encoded = gatherer.encode(
                &world,
                &registry,
                resolve,
                &[],
                [(net, e)].into_iter(),
                &mut history,
                None,
                |_, _, _| {},
            );
            if tick == 1 {
                assert_eq!(encoded.changed, 1);
            } else if tick == 3 {
                assert_eq!(
                    encoded,
                    Encoded {
                        encoded: 1,
                        changed: 0,
                        errors: 0
                    },
                    "same value"
                );
            } else {
                assert_eq!(encoded, Encoded::default());
            }
            if tick == 2 {
                // Written after this tick's gather: caught by the next one (N1).
                world.insert(e, Health(5)).unwrap();
            }
        }
    }

    #[test]
    fn facts_and_identity_inputs_are_reported() {
        use euc_transport::ConnectionId;

        use crate::NetClass;

        let mut world = World::new(WorldDesc::default());
        let mut builder = ReplicationRegistry::builder();
        builder.register::<Health>().unwrap();
        let registry = builder.finish(&mut world).unwrap();
        let mut gatherer = Gatherer::new(&registry);
        let rep = |class| NetReplicate {
            class: NetClass::new(class),
            template: None,
        };
        let (a, b, idle) = (world.spawn(), world.spawn(), world.spawn());
        for e in [a, b, idle] {
            world.insert(e, rep(0)).unwrap();
            world
                .insert(e, NetId(NetEntity::new(e.index(), 0).unwrap()))
                .unwrap();
            world.insert(e, Owner(ConnectionId(1))).unwrap();
        }
        gatherer.gather(&mut world, &registry);
        assert!(gatherer.changes.resync, "the first gather resyncs");
        let mut step = |world: &mut World, f: &dyn Fn(&mut World)| {
            f(world);
            gatherer.gather(world, &registry);
            assert!(!gatherer.changes.resync);
            let has = |v: &[Entity], e: Entity| v.contains(&e);
            let c = &gatherer.changes;
            assert!(
                !has(&c.touched, idle) && !has(&c.owners, idle),
                "untouched: in neither"
            );
            (
                has(&c.touched, a),
                has(&c.owners, a),
                has(&c.touched, b),
                has(&c.owners, b),
            )
        };
        // Owner: insert, change, removal.
        assert_eq!(
            step(&mut world, &|w| w.remove::<Owner>(a).unwrap()),
            (false, true, false, false)
        );
        assert_eq!(
            step(&mut world, &|w| w
                .insert(a, Owner(ConnectionId(2)))
                .unwrap()),
            (false, true, false, false)
        );
        assert_eq!(
            step(&mut world, &|w| w
                .insert(a, Owner(ConnectionId(3)))
                .unwrap()),
            (false, true, false, false)
        );
        // NetReplicate: change, removal on a live entity.
        assert_eq!(
            step(&mut world, &|w| w.insert(a, rep(1)).unwrap()),
            (true, false, false, false)
        );
        assert_eq!(
            step(&mut world, &|w| w.remove::<NetReplicate>(a).unwrap()),
            (true, false, false, false)
        );
        // NetId: change, removal.
        assert_eq!(
            step(&mut world, &|w| w
                .insert(b, NetId(NetEntity::new(9, 0).unwrap()))
                .unwrap()),
            (false, false, true, false)
        );
        assert_eq!(
            step(&mut world, &|w| w.remove::<NetId>(b).unwrap()),
            (false, false, true, false)
        );
        // A despawn: NetReplicate and Owner removal records.
        assert_eq!(
            step(&mut world, &|w| w.despawn(b).unwrap()),
            (false, false, true, true)
        );
        // Nothing.
        assert_eq!(step(&mut world, &|_| {}), (false, false, false, false));
    }
}
