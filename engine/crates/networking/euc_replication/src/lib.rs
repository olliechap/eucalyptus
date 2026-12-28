//! `euc_replication`: keeps every client's view of the world consistent with the authoritative
//! server (replication spec).
//!
//! REPL-01 lands the public skeleton: the declaration traits and their macros, network
//! identity, authority and ownership. REPL-02 adds the registry and its schema hashes. REPL-03
//! adds the full-state oracle: the server sends every replicated entity's whole,
//! condition-filtered state every tick, and clients spawn, update and despawn proxies from it.
//!
//! - **Declaring replicated state.** [`Replicated`] carries a [`ReplicatedDesc`], written by
//!   `#[derive(Replicated)]` from the type's one `#[replicated(..)]`:
//!
//!   ```
//!   use euc_ecs::Component;
//!   use euc_reflect::Reflect;
//!   use euc_replication::{Replicated, ReplicationCondition, StreamKind};
//!   use euc_transport::NetCodec;
//!
//!   // `#[replicated(..)]` goes after the `#[derive(..)]`: before it, the deny-by-default
//!   // `legacy_derive_helpers` lint fires.
//!   #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//!   #[replicated(stream = snapshot, condition = All, priority = 1.0, max_hz = 60,
//!                profile = "pawn")]
//!   pub struct Health {
//!       #[net(range = 0..=200)]
//!       pub value: u16,
//!   }
//!   impl Component for Health {}
//!
//!   assert_eq!(Health::DESC.stream, StreamKind::Snapshot);
//!   assert_eq!(Health::DESC.condition, ReplicationCondition::All);
//!   assert_eq!(Health::DESC.max_hz, Some(60));
//!   assert_eq!(Health::DESC.profile, Some("pawn"));
//!   ```
//!
//!   The keys are `stream` (`snapshot` or `event`), `condition` (`All`, `OwnerOnly`,
//!   `SkipOwner` or `TeamOnly`), `priority` (0.01 to 100), `max_hz` (1 to 128) and `profile` (a
//!   string such as `"pawn"`). Each is checked at compile time with `euc_replication_attrs`,
//!   the key table REPL-02's runtime parse of `TypeInfo::attrs` also uses. A bare
//!   `#[replicated]` gives [`ReplicatedDesc::DEFAULT`].
//! - **RPCs.** `#[rpc(to_server | to_client | multicast, reliable | unreliable,
//!   max_per_second = n)]` on a struct or enum implements [`Rpc`]; `max_per_second` is
//!   required for `to_server`:
//!
//!   ```
//!   use euc_replication::{rpc, NetEntity, Rpc, RpcDirection};
//!   use euc_transport::NetCodec;
//!
//!   #[rpc(to_server, reliable, max_per_second = 4)]
//!   #[derive(NetCodec, Clone, Debug, PartialEq)]
//!   pub struct RequestReload {
//!       pub weapon: NetEntity,
//!   }
//!
//!   assert_eq!(RequestReload::DIRECTION, RpcDirection::ToServer);
//!   assert!(RequestReload::NAME.ends_with("::RequestReload"));
//!   ```
//! - **Identity, authority and ownership.** [`NetEntity`] (22 index bits, 10 generation bits),
//!   [`NetReplicate`], [`NetId`], [`Authority`] and [`Owner`]. The four components are
//!   immutable: they change only by insert and remove.
//! - **Registry.** [`ReplicationRegistryBuilder`] checks each [`Replicated`] type against its
//!   reflected attributes and derived codec plan, and records [`NetClassDesc`]s; `finish` sorts
//!   by [`Replicated::NAME`], binds each component in the world and returns an immutable
//!   [`ReplicationRegistry`] with the `schema_hash` and `class_table_hash` both ends compare.
//!   [`ReplicationRegistry`]'s docs give the hash encoding:
//!
//!   ```
//!   # use euc_ecs::{Component, World, WorldDesc};
//!   # use euc_reflect::Reflect;
//!   # use euc_replication::{NetClassDesc, Replicated, ReplicationRegistry};
//!   # use euc_transport::NetCodec;
//!   # #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//!   # #[replicated]
//!   # pub struct Health { #[net(range = 0..=200)] pub value: u16 }
//!   # impl Component for Health {}
//!   let mut world = World::new(WorldDesc::default());
//!   let mut builder = ReplicationRegistry::builder();
//!   builder.register::<Health>()?;
//!   builder.register_class(NetClassDesc::new("pawn", 150.0).with_rates(1.0, 60.0))?;
//!   let registry = builder.finish(&mut world)?;
//!   assert!(registry.net_id::<Health>().is_some());
//!   assert!(registry.class("pawn").is_some());
//!   registry.check_remote(registry.schema_hash(), registry.class_table_hash())?;
//!   # Ok::<(), Box<dyn std::error::Error>>(())
//!   ```
//! - **Hosting.** The game's shared setup registers every replicated type through functions
//!   the owning modules expose (for example `register_replication(&mut
//!   ReplicationRegistryBuilder)`); no plugin registers replicated types in `build`. Each world
//!   finishes its own registry from a clone of the builder, and the registry remembers that
//!   world ([`ReplicationRegistry::world_id`]). Both ends add [`replication_channels`] to their
//!   channel layout at the same point, then build a [`ReplicationHost`] from the world, the
//!   endpoint, the `TransportEvents` that [`euc_transport::TransportPlugin`] polls into, and the
//!   registry.
//! - **Plugin.** [`ReplicationPlugin`] needs [`euc_transport::TransportPlugin`] first.
//!   `DedicatedServer` and `ListenServer` run [`ReplicationServer`], `Client` runs
//!   [`ReplicationClient`]; other roles are refused until their WPs. Tests and tools can drive
//!   the two cores directly. [`ReplicationConfig`] reads the `repl.*` settings, and nothing
//!   reads the config yet.
//! - **The oracle (REPL-03).** Both ends send a `Hello` first, carrying [`WIRE_VERSION`] and the
//!   registry's hashes, and refuse a mismatch. The server then keeps, for each client, the
//!   entities it has spawned there and the event-stream values it has sent, and diffs that view
//!   against the world every tick: `Despawn`s, `Spawn`s and `EventState`s go on the reliable
//!   `events` channel, and each spawned entity's snapshot-stream state goes in snapshot chunks.
//!   An entity too large for one chunk sends its snapshot state as `EventState`s. Conditions
//!   (`All`, `OwnerOnly`, `SkipOwner`) are checked per client on every path; `TeamOnly` reaches
//!   no client until REPL-06. [`ReplicatedState`] is the comparable form both ends produce
//!   ([`ReplicationServer::view`], [`ReplicationClient::state`]); REPL-04 and the desync
//!   detector compare against it.
//! - **Proxies.** A client's proxies belong to replication. Client code must not despawn or
//!   change them: one it despawns is unmapped and reported with [`NetDespawned`], and the next
//!   chunk overwrites its replicated components. Until REPL-18 gives level-placed entities
//!   stable ids, a game that loads a level on the client must not instantiate that level's
//!   replicated entities there, or the client holds both its copy and the server's proxy.
//!
//! - **Sinks (REPL-22).** A client can route chosen components' decoded values to a
//!   [`ReplicationSink`] (netcode's reconciler and interpolation buffers) by whether it owns the
//!   entity at the value's tick; the components stay present in the world.
//!
//! Not built yet: sending and validating RPCs (REPL-05), interest management and teams
//! (REPL-06), replays (REPL-09), the shard map (REPL-15), shard handoff (REPL-16), custom
//! conditions (REPL-17) and stable ids for level-placed entities (REPL-18).

#![forbid(unsafe_code)]

mod agreed;
mod bandwidth;
mod client;
mod commands;
mod config;
mod desc;
#[cfg(feature = "tools")]
mod digest;
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub mod faults;
#[doc(hidden)]
pub mod fuzz;
// The state history and the gather are wired into sending by the rest of REPL-04.
#[cfg_attr(not(test), allow(dead_code))]
mod gather;
#[cfg_attr(not(test), allow(dead_code))]
mod history;
mod host;
mod ids;
mod plugin;
mod priority;
mod recorder;
mod records;
mod registry;
mod relevancy;
pub mod replay;
mod rpc;
mod server;
mod sink;
mod state;
#[cfg(feature = "tools")]
mod surface;
mod wire;

// `derive(Replicated)` writes `::euc_replication::` paths; this lets the crate's own tests use it.
#[cfg(test)]
extern crate self as euc_replication;

#[cfg(doctest)]
pub mod compile_checks;

pub use agreed::{
    AgreedSetting, AgreedSettings, AgreedSource, SettingMismatch, MAX_AGREED_BYTES,
    MAX_AGREED_SETTINGS,
};
pub use bandwidth::{bandwidth_outliers, BandwidthOutlier, GOLDEN_RISE};
pub use client::{OwnershipState, ReplicationClient};
pub use commands::ReplicationCommandsExt;
pub use config::ReplicationConfig;
pub use desc::{ConditionId, ReplicatedDesc, ReplicationCondition, StreamKind};
#[cfg(feature = "tools")]
pub use digest::{DigestSampler, SnapshotDigest, DIGEST_RING};
pub use euc_replication_macros::{rpc, Replicated};
pub use host::{replication_channels, ReplicationChannels, ReplicationHost};
pub use ids::{
    Authority, ByteCount, ClientReplicationStats, ComponentNetId, EnterPromptly, EntityBytes,
    NetClass, NetClassDesc, NetEntity, NetId, NetReplicate, Owner, OwnerChange, ShardId,
    TOP_ENTITIES,
};
pub use plugin::{NetRole, ReplayPlayer, ReplicationPlugin, REPLICATION_PLUGIN};
pub use recorder::{RecorderPlugin, Recording, ReplicationRecorder, RECORDER_PLUGIN};
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub use registry::value_deltas;
pub use registry::{
    RegisteredComponent, RegisteredRpc, RegistryError, ReplicationRegistry,
    ReplicationRegistryBuilder, MAX_RPCS, SCHEMA_ENCODING,
};
pub use relevancy::{
    ClientView, LastVerdict, NetOrigin, NetRelevancyParent, NetTeam, NetViews, RelevancyCandidate,
    RelevancyExplanation, RelevancyMode, RelevancyPolicy, RelevancyVerdict, RelevancyVerdicts,
    ViewPoint, CELL_SIZE_M, MAX_PARENT_DEPTH,
};
pub use replay::keyframe::{
    keyframe_hook_id, KeyframeOut, KeyframeSink, KeyframeSource, KeyframeSourceStatus,
    KEYFRAME_EXT_MAX_BYTES, KEYFRAME_EXT_MAX_BYTES_RANGE, MAX_KEYFRAME_HOOK_NAME_BYTES,
    MAX_KEYFRAME_RECORD_BYTES,
};
pub use replay::{
    reads_as_personal, ReplayDesc, ReplayHeader, ReplayManifest, ReplayOut, ReplayReader,
    ReplayRequest, ReplaySource, WhenBehind, BLOCK_BYTES, KEYFRAME_SECONDS, MAX_BLOCK_BYTES,
    MAX_BUILD_ID_BYTES, MAX_CHUNK_TICKS, MAX_POOL_BUFFERS, MAX_REPLAY_MESSAGE_BYTES,
    MAX_TICK_MESSAGES, PERSONAL_WORDS, REPLAY_FORMAT_VERSION, REPLAY_HEADROOM_S,
    REPLAY_HEADROOM_S_RANGE,
};
#[doc(hidden)]
pub use rpc::{ProbeOpaque, ProbeReflected, TypeProbe};
pub use rpc::{
    Rpc, RpcCount, RpcDirection, RpcFieldType, RpcInbox, RpcReceived, RpcRejectReason, RpcRejected,
    RpcRejectionTotals, RpcRejections, RpcStats, RpcValidator, MAX_QUEUED_RPCS,
    MAX_RECORDED_REJECTIONS, MAX_RPC_BYTES, SERVER_BURST_SECONDS,
};
pub use server::{
    EncodedComponent, ReplayStatus, ReplicationServer, SendMode, Snapshot, REPLAY_SHUTDOWN_FLOOR,
    REPLAY_SHUTDOWN_WAIT,
};
pub use sink::{ReplicationSink, SinkId, SinkRemoval, SinkValue};
pub use state::{
    ApplyReport, JoinStatus, NetDespawned, NetEntityMap, NetOwnership, NetRemoved, NetReplicated,
    NetSpawned, ReplicatedState, SendReport,
};
#[cfg(feature = "tools")]
pub use surface::ReplSurface;
pub use wire::WIRE_VERSION;

impl From<SettingMismatch> for ReplicationError {
    fn from(m: SettingMismatch) -> Self {
        Self::SettingMismatch(m)
    }
}

use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_transport::{BitError, NetCodec, SendError};

/// A component replication sends. Implement it with `#[derive(Replicated)]` and one
/// `#[replicated(..)]`; see the crate docs for the keys.
pub trait Replicated: Component + Reflect + NetCodec + euc_transport::EntityRefs {
    /// The type's reflected path, `TypeInfo::path` (ECS-22): `concat!(module_path!(), "::",
    /// "<Type>")` without `r#`, as `Rpc::NAME`, or the type's `#[reflect(path = "...")]` pin. The
    /// registry's sort key, the world's component name, and the name the schema hash,
    /// `export_schema` and tools use. The derive writes it from `derive(Reflect)`'s `TypePath`, so
    /// pinning a replicated type changes its name and the schema hash, like any rename.
    const NAME: &'static str;
    const DESC: ReplicatedDesc;
}

/// What can go wrong in replication.
#[derive(thiserror::Error, Debug)]
#[non_exhaustive]
pub enum ReplicationError {
    #[error("replication schema mismatch (local {local:#x}, remote {remote:#x})")]
    SchemaMismatch { local: u64, remote: u64 },
    #[error("replication class table mismatch (local {local:#x}, remote {remote:#x})")]
    ClassTableMismatch { local: u64, remote: u64 },
    #[error("unknown net entity {0:?}")]
    UnknownEntity(NetEntity),
    #[error("decode error: {0}")]
    Decode(#[from] BitError),
    #[error("transport: {0}")]
    Send(#[from] SendError),
    #[error("replay io: {0}")]
    ReplayIo(String),
    /// A replay file a reader refuses: cut, damaged or hostile (REPL-09).
    #[error("replay file: {0}")]
    ReplayFormat(String),
    /// A replay file of another container version (`what` is "container") or replication wire
    /// version ("wire").
    #[error("replay {what} version mismatch (local {local}, file {found})")]
    ReplayVersion {
        what: &'static str,
        local: u32,
        found: u32,
    },
    /// A replay file recorded with another registry or class table.
    #[error("replay {what} mismatch (local {local:#x}, file {found:#x})")]
    ReplaySchema {
        what: &'static str,
        local: u64,
        found: u64,
    },
    /// A recording that cannot start: see [`ReplicationServer::start_replay`].
    #[error("replay recording cannot start: {0}")]
    ReplayStart(&'static str),
    /// [`ReplayDesc::exclude`] entries that name no registered component or RPC.
    #[error("the replay exclude list names nothing registered: {0:?}")]
    ReplayExclude(Vec<String>),
    /// Public components or multicast RPCs whose names read as personal data and are in
    /// neither [`ReplayDesc::exclude`] nor [`ReplayDesc::public`].
    #[error("replay recording would hold what reads as personal data: {0:?}; list each in `exclude` or `public`")]
    ReplayPrivacy(Vec<String>),
    /// A seek to a tick before the file's first, or in a file with no chunk.
    #[error("the replay holds no tick at or before {tick}")]
    ReplaySeek { tick: u64 },
    /// The world refused a decoded component, such as an insert on a dead entity.
    #[error("world: {0}")]
    World(#[from] euc_ecs::EcsError),
    /// The endpoint's channel layout lacks replication's channels, or declares one differently
    /// from [`replication_channels`].
    #[error("replication channel layout: {detail}")]
    Layout { detail: String },
    /// A peer sent a message replication refuses.
    #[error("replication protocol error: {detail}")]
    Protocol { detail: &'static str },
    /// The peer's `Hello` carries another [`WIRE_VERSION`].
    #[error("replication wire version mismatch (local {local}, remote {remote})")]
    ProtocolVersion { local: u16, remote: u16 },
    /// The peer's `Hello` has one of the [`AgreedSettings`] otherwise.
    #[error(
        "the setting `{}` is `{}` here and `{}` at the other end",
        .0.name, .0.local, .0.remote
    )]
    SettingMismatch(SettingMismatch),
    /// The registry's component ids belong to another world.
    #[error("the replication registry was finished in another world")]
    WrongWorld,
    /// [`ReplicationClient::add_sink`] after the first `receive`, or past 255 sinks.
    #[error("replication sinks are added before the first receive, at most 255")]
    SinksClosed,
    /// A keyframe source or sink registered after recording or playback started (REPL-41).
    #[error("keyframe hooks are registered before recording or playback starts")]
    KeyframeHooksClosed,
    /// A keyframe hook whose id another already has, or whose name is empty or too long.
    #[error("keyframe hook: {0}")]
    KeyframeHook(String),
    /// [`ReplicationClient::notify`] after the first `receive`.
    #[error("replication change events are turned on before the first receive")]
    NotifyClosed,
    /// The component type is not in the registry.
    #[error("component `{name}` is not registered for replication")]
    ComponentNotRegistered { name: &'static str },
    /// A [`NetRole`] whose replication is not built yet.
    #[error("replication does not run as {0:?} yet")]
    UnsupportedRole(NetRole),
    /// The RPC type is not in the registry.
    #[error("RPC `{name}` is not registered")]
    RpcNotRegistered { name: &'static str },
    /// The RPC goes the other way: `send_rpc` takes `ToServer` RPCs, `send_rpc_to` `ToClient`
    /// ones and `multicast` `Multicast` ones.
    #[error("RPC `{name}` does not go this way")]
    RpcWrongDirection { name: &'static str },
    /// The payload is over [`MAX_RPC_BYTES`].
    #[error("RPC `{name}` is over 1,024 bytes")]
    RpcTooLarge { name: &'static str },
    /// [`MAX_QUEUED_RPCS`] are already waiting for the connection, or for multicast.
    #[error("too many RPCs are queued")]
    RpcQueueFull,
    /// The client's own limiter: over the RPC's `MAX_PER_SECOND`. Nothing was queued.
    #[error("RPC `{name}` is over its rate limit")]
    RpcRateLimited { name: &'static str },
    /// No connection to send on: the client is not connected, or the server has no such client.
    #[error("no replication connection to send the RPC on")]
    RpcNotConnected,
}
