//! What replication runs on: the world, the endpoint, transport's events and the registry, and
//! replication's four channels.

use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_transport::{
    Channel, ChannelId, ChannelLayout, ChannelLayoutBuilder, Endpoint, TransportEvents,
    MAX_MESSAGE_BYTES,
};

use crate::{ReplicationCondition, ReplicationError, ReplicationRegistry};

const SNAPSHOT: &str = "snapshot";
const EVENTS: &str = "events";
const RPC_UNRELIABLE: &str = "rpc_unreliable";
const BLOB: &str = "blob";

/// The four channels, in the spec's order, with their kinds and priorities.
const CHANNELS: [(&str, Channel, u8); 4] = [
    (SNAPSHOT, Channel::Unreliable, 2),
    (EVENTS, Channel::Reliable { ordered: true }, 3),
    (RPC_UNRELIABLE, Channel::Unreliable, 1),
    (BLOB, Channel::Reliable { ordered: false }, 0),
];

/// Adds `snapshot` (Unreliable, 2), `events` (Reliable ordered, 3), `rpc_unreliable`
/// (Unreliable, 1) and `blob` (Reliable unordered, 0), in that order, each with
/// `MAX_MESSAGE_BYTES`. Both ends call it at the same point in their layout; transport's
/// `layout_hash` covers the result. `snapshot` was `Sequenced` in wire version 1: replication
/// orders snapshot state by tick itself, so every acked message was delivered. Nothing is sent
/// on `rpc_unreliable` or `blob` yet: they are declared now so the hash does not move when
/// REPL-05 and REPL-10 use them.
pub fn replication_channels(b: ChannelLayoutBuilder) -> ChannelLayoutBuilder {
    CHANNELS.iter().fold(b, |b, (name, kind, priority)| {
        b.channel(name, *kind, *priority)
    })
}

/// Replication's channel ids, found by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplicationChannels {
    pub snapshot: ChannelId,
    pub events: ChannelId,
    pub rpc_unreliable: ChannelId,
    pub blob: ChannelId,
}

impl ReplicationChannels {
    /// `Layout` when a channel is missing, or its kind or `max_message_bytes` differs from what
    /// [`replication_channels`] writes. Priority and weight are the game's.
    pub fn from_layout(layout: &ChannelLayout) -> Result<Self, ReplicationError> {
        let find = |name: &str, kind: Channel| {
            let id = layout.id(name).ok_or_else(|| ReplicationError::Layout {
                detail: format!("no `{name}` channel; add `replication_channels`"),
            })?;
            let desc = layout.get(id).ok_or_else(|| ReplicationError::Layout {
                detail: format!("`{name}` has no description"),
            })?;
            if desc.kind != kind {
                return Err(ReplicationError::Layout {
                    detail: format!("`{name}` is {:?}, not {kind:?}", desc.kind),
                });
            }
            if desc.max_message_bytes != MAX_MESSAGE_BYTES {
                return Err(ReplicationError::Layout {
                    detail: format!(
                        "`{name}` allows {} bytes, not {MAX_MESSAGE_BYTES}",
                        desc.max_message_bytes
                    ),
                });
            }
            Ok(id)
        };
        Ok(Self {
            snapshot: find(CHANNELS[0].0, CHANNELS[0].1)?,
            events: find(CHANNELS[1].0, CHANNELS[1].1)?,
            rpc_unreliable: find(CHANNELS[2].0, CHANNELS[2].1)?,
            blob: find(CHANNELS[3].0, CHANNELS[3].1)?,
        })
    }

    pub(crate) fn contains(&self, id: ChannelId) -> bool {
        [self.snapshot, self.events, self.rpc_unreliable, self.blob].contains(&id)
    }
}

/// What replication runs on, checked when built. Lock order, in replication's callbacks and in
/// any code that holds more than one of these: the core, then `world`, then `endpoint`, then
/// `events`.
#[derive(Clone)]
pub struct ReplicationHost {
    pub(crate) world: Arc<Mutex<World>>,
    pub(crate) endpoint: Arc<Mutex<Endpoint>>,
    pub(crate) events: Arc<Mutex<TransportEvents>>,
    pub(crate) registry: Arc<ReplicationRegistry>,
    pub(crate) channels: ReplicationChannels,
}

impl std::fmt::Debug for ReplicationHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationHost")
            .field("registry_world", &self.registry.world_id())
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl ReplicationHost {
    /// The world replication runs on. Lock order: a core, then this, then the endpoint, then
    /// the events.
    pub fn world(&self) -> &Arc<Mutex<World>> {
        &self.world
    }

    pub fn endpoint(&self) -> &Arc<Mutex<Endpoint>> {
        &self.endpoint
    }

    pub fn events(&self) -> &Arc<Mutex<TransportEvents>> {
        &self.events
    }

    pub fn registry(&self) -> &Arc<ReplicationRegistry> {
        &self.registry
    }

    /// `WrongWorld` if `registry` was finished in another world; `Layout` if the endpoint's
    /// layout fails [`ReplicationChannels::from_layout`]. `events` must be the `Arc`
    /// `euc_transport::TransportPlugin` polls into, or replication never sees a message. Logs a
    /// warning naming each `TeamOnly` component, which no client receives until REPL-06.
    pub fn new(
        world: Arc<Mutex<World>>,
        endpoint: Arc<Mutex<Endpoint>>,
        events: Arc<Mutex<TransportEvents>>,
        registry: Arc<ReplicationRegistry>,
    ) -> Result<Self, ReplicationError> {
        registry.check_world(&world.lock().unwrap_or_else(PoisonError::into_inner))?;
        let channels = ReplicationChannels::from_layout(
            endpoint
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .layout(),
        )?;
        let team_only: Vec<&str> = registry
            .components()
            .filter(|c| c.desc.condition == ReplicationCondition::TeamOnly)
            .map(|c| c.name)
            .collect();
        if !team_only.is_empty() {
            tracing::warn!(
                components = ?team_only,
                "`TeamOnly` components reach no client until REPL-06 adds teams"
            );
        }
        Ok(Self {
            world,
            endpoint,
            events,
            registry,
            channels,
        })
    }
}
