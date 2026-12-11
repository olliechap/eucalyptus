//! Netcode sinks (REPL-22): decoded server state for chosen components goes to a
//! [`ReplicationSink`] instead of the world, routed by whether the client owns the entity.
//!
//! Replication keeps every replicated component present in the world: it inserts a routed
//! component on `Spawn` and when it appears, and removes it on the server's removal. A sink owns
//! a routed component's value: replication never writes it while it is routed.

use euc_kernel::code_pin::Pinned;
use std::any::Any;
use std::collections::BTreeMap;

use euc_ecs::{Entity, World};

use crate::{ComponentNetId, NetEntity, RegisteredComponent, Replicated, ReplicationError};

/// At most this many sinks: a route is a `u8`.
pub(crate) const MAX_SINKS: usize = 255;

/// Where decoded server state for chosen components goes on a client (netcode's reconciler and
/// interpolation buffers). Sinks cannot fail: they log and count on their own. A sink may write
/// components and resources; it must not despawn proxies or write `NetId`, `NetReplicate` or
/// `Owner`. If it despawns a proxy anyway, the rest of that proxy's state in the receive is
/// skipped and the proxy is unmapped on the next one.
pub trait ReplicationSink: Send + Sync + 'static {
    /// Asked once per registered component and per ownership at
    /// [`crate::ReplicationClient::add_sink`].
    fn accepts(&self, component: &RegisteredComponent, owned: bool) -> bool;
    /// One value the client applied, at the server tick it holds. Every applied state is handed
    /// over, changed or not ([`SinkValue::changed`]); one proxy's values from one state come
    /// contiguously, in component id order.
    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>);
    /// The sink no longer holds `component` for `entity`, for the reason `why`.
    fn remove(
        &mut self,
        world: &mut World,
        entity: Entity,
        tick: u64,
        component: ComponentNetId,
        why: SinkRemoval,
    );

    // The client keeps a sink outside the world and pins its code with this (SCRIPT-32).
    euc_kernel::code_pin_method!();
}

/// Why a sink lost a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SinkRemoval {
    /// The server removed it; replication then removes it from the world.
    Server,
    /// The proxy went: the server's `Despawn` or a lost connection (called before the despawn,
    /// the entity alive), or client code despawned it (the entity is already dead).
    Despawned,
    /// An ownership switch moved it to another route at this tick; the world value stays.
    Rerouted,
}

/// A sink's index, in the order it was added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SinkId(u8);

impl SinkId {
    pub fn index(self) -> u8 {
        self.0
    }
}

/// One decoded server value, borrowed for the call. Built only by replication; nothing is
/// allocated for it.
pub struct SinkValue<'a> {
    value: &'a dyn Any,
    component: &'a RegisteredComponent,
    bits: u32,
    bytes: &'a [u8],
    changed: bool,
    owned: bool,
    exact: bool,
}

impl<'a> SinkValue<'a> {
    pub(crate) fn new(
        value: &'a dyn Any,
        component: &'a RegisteredComponent,
        bits: u32,
        bytes: &'a [u8],
        changed: bool,
        owned: bool,
        exact: bool,
    ) -> Self {
        Self {
            value,
            component,
            bits,
            bytes,
            changed,
            owned,
            exact,
        }
    }

    /// Whether the value arrived in the exact codec, as the server sends an `owner_exact`
    /// component to the entity's owner (REPL-25): [`Self::encoding`] is then the exact
    /// encoding.
    pub fn exact(&self) -> bool {
        self.exact
    }

    /// The value as `T`; `None` when the component is not a `T`.
    pub fn downcast_ref<T: Replicated>(&self) -> Option<&T> {
        self.value.downcast_ref::<T>()
    }

    pub fn component(&self) -> &RegisteredComponent {
        self.component
    }

    /// The full value's encoding, as the client history holds it; never the wire delta.
    pub fn encoding(&self) -> (u32, &[u8]) {
        (self.bits, self.bytes)
    }

    /// The value differs from the last one handed for this (entity, component); true on a
    /// route's first value.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// The ownership the route used. Read this, not `Owner`, inside the call: within a receive,
    /// a state at the switch tick reaches the owned route before the proxy's `Owner` switches.
    pub fn owned(&self) -> bool {
        self.owned
    }
}

impl std::fmt::Debug for SinkValue<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SinkValue")
            .field("component", &self.component.name)
            .field("bits", &self.bits)
            .field("changed", &self.changed)
            .field("owned", &self.owned)
            .finish_non_exhaustive()
    }
}

/// The newest server value of one (proxy, component) that some sink accepts, and its route.
pub(crate) struct Record {
    /// The sink it went to; `None`: the world.
    pub route: Option<u8>,
    pub tick: u64,
    pub bits: u32,
    pub bytes: Vec<u8>,
    /// Whether `bytes` is the exact codec's encoding (REPL-25).
    pub exact: bool,
}

/// The client's sinks, their routes and records.
#[derive(Default)]
pub(crate) struct Sinks {
    /// Each with the pin on its code (SCRIPT-32), dropped after the sink.
    pub sinks: Vec<Pinned<Box<dyn ReplicationSink>>>,
    /// Per component by net id: the sink for `[not owned, owned]`; `None`: the world.
    routes: Vec<[Option<u8>; 2]>,
    pub records: BTreeMap<(NetEntity, ComponentNetId), Record>,
    pub closed: bool,
}

impl Sinks {
    pub fn new(components: usize) -> Self {
        Self {
            routes: vec![[None, None]; components],
            ..Self::default()
        }
    }

    pub fn add<'a>(
        &mut self,
        components: impl Iterator<Item = &'a RegisteredComponent>,
        sink: Box<dyn ReplicationSink>,
    ) -> Result<SinkId, ReplicationError> {
        if self.closed || self.sinks.len() >= MAX_SINKS {
            return Err(ReplicationError::SinksClosed);
        }
        let id = self.sinks.len() as u8;
        for c in components {
            let routes = &mut self.routes[usize::from(c.net_id.index())];
            for (i, owned) in [false, true].into_iter().enumerate() {
                if routes[i].is_none() && sink.accepts(c, owned) {
                    routes[i] = Some(id);
                }
            }
        }
        let pin = ReplicationSink::code_pin(&*sink, &format!("replication client sink {id}"));
        self.sinks.push(Pinned::new(sink, pin));
        Ok(SinkId(id))
    }

    /// Whether some sink accepts `id` in either table.
    pub fn tracked(&self, id: ComponentNetId) -> bool {
        self.routes
            .get(usize::from(id.index()))
            .is_some_and(|r| r[0].is_some() || r[1].is_some())
    }

    pub fn route(&self, id: ComponentNetId, owned: bool) -> Option<u8> {
        self.routes[usize::from(id.index())][usize::from(owned)]
    }

    /// Whether `id`'s owned and unowned routes differ.
    pub fn switches(&self, id: ComponentNetId) -> bool {
        let r = self.routes[usize::from(id.index())];
        r[0] != r[1]
    }

    /// `net`'s records, from the first component id.
    pub fn of(&self, net: NetEntity) -> impl Iterator<Item = (ComponentNetId, &Record)> + '_ {
        self.records
            .range((net, ComponentNetId::new(0))..=(net, ComponentNetId::new(u16::MAX)))
            .map(|((_, id), r)| (*id, r))
    }

    /// Tells each sink holding one of `net`'s components that the proxy went, and drops its
    /// records. Returns the number of `remove` calls.
    pub fn despawned(
        &mut self,
        world: &mut World,
        net: NetEntity,
        entity: Entity,
        tick: u64,
    ) -> u32 {
        let mut calls = 0;
        let range = (net, ComponentNetId::new(0))..=(net, ComponentNetId::new(u16::MAX));
        while let Some((&key, _)) = self.records.range(range.clone()).next() {
            if let Some(record) = self.records.remove(&key)
                && let Some(s) = record.route
            {
                self.sinks[usize::from(s)].remove(
                    world,
                    entity,
                    tick,
                    key.1,
                    SinkRemoval::Despawned,
                );
                calls += 1;
            }
        }
        calls
    }
}
