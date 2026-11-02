//! `euc_replication`: keeps every client's view of the world consistent with the authoritative
//! server (replication spec).
//!
//! REPL-01 lands the public skeleton: the declaration traits and their macros, network
//! identity, authority and ownership, and a plugin that does nothing yet.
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
//! - **Plugin.** [`ReplicationPlugin`] needs [`euc_transport::TransportPlugin`] first. It
//!   registers nothing yet; [`ReplicationConfig`] reads the `repl.*` settings, and nothing reads
//!   the config yet.
//!
//! Not built yet: the registry and schema hash (REPL-02), the server send path, client apply
//! and spawn (REPL-03), baselines (REPL-04), sending and validating RPCs (REPL-05), interest
//! management (REPL-06), sinks and ownership commands (REPL-08), replays (REPL-09), the shard
//! map (REPL-15), shard handoff (REPL-16) and custom conditions (REPL-17).

#![forbid(unsafe_code)]

mod config;
mod desc;
mod ids;
mod plugin;
mod rpc;

#[cfg(doctest)]
pub mod compile_checks;

pub use config::ReplicationConfig;
pub use desc::{ConditionId, ReplicatedDesc, ReplicationCondition, StreamKind};
pub use euc_replication_macros::{rpc, Replicated};
pub use ids::{
    Authority, ByteCount, ClientReplicationStats, ComponentNetId, NetClass, NetClassDesc,
    NetEntity, NetId, NetReplicate, Owner, ShardId,
};
pub use plugin::{NetRole, ReplicationPlugin, REPLICATION_PLUGIN};
pub use rpc::{Rpc, RpcDirection};

use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_transport::{BitError, NetCodec, SendError};

/// A component replication sends. Implement it with `#[derive(Replicated)]` and one
/// `#[replicated(..)]`; see the crate docs for the keys.
pub trait Replicated: Component + Reflect + NetCodec {
    const DESC: ReplicatedDesc;
}

/// What can go wrong in replication.
#[derive(thiserror::Error, Debug)]
#[non_exhaustive]
pub enum ReplicationError {
    #[error("replication schema mismatch (local {local:#x}, remote {remote:#x})")]
    SchemaMismatch { local: u64, remote: u64 },
    #[error("unknown net entity {0:?}")]
    UnknownEntity(NetEntity),
    #[error("decode error: {0}")]
    Decode(#[from] BitError),
    #[error("transport: {0}")]
    Send(#[from] SendError),
    #[error("replay io: {0}")]
    ReplayIo(String),
}
