//! End-to-end compile checks, run by `cargo test --doc`. Stable rustdoc does not check a
//! `compile_fail`'s error, so each holds exactly one mistake against the example below, which
//! builds, and names the error it expects. The macros' unit tests check the message text.
//!
//! The example every check changes one thing in:
//!
//! ```
//! use euc_ecs::{Component, World, WorldDesc};
//! use euc_reflect::Reflect;
//! use euc_replication::{
//!     rpc, NetClassDesc, NetEntity, NetId, Replicated, ReplicatedDesc, ReplicationRegistry,
//! };
//! use euc_transport::NetCodec;
//!
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn")]
//! pub struct Health {
//!     pub value: u16,
//! }
//! impl Component for Health {}
//!
//! #[rpc(to_server, max_per_second = 4)]
//! #[derive(NetCodec, Clone, Debug, PartialEq)]
//! pub struct RequestReload {
//!     pub weapon: NetEntity,
//! }
//!
//! let mut world = World::new(WorldDesc::default());
//! let e = world.spawn();
//! world.insert(e, NetId(NetEntity::from_bits(1))).unwrap();
//! let _ = world.get::<NetId>(e);
//! let _ = ReplicatedDesc::DEFAULT.with_max_hz(60);
//!
//! let mut builder = ReplicationRegistry::builder();
//! builder.register::<Health>().unwrap();
//! builder.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
//! let registry = builder.finish(&mut world).unwrap();
//! let _ = registry.net_id::<Health>();
//! ```
//!
//! No `#[replicated]` ("derives `Replicated` but has no `#[replicated]`"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! `#[replicated]` without `derive(Replicated)` ("cannot find attribute `replicated`"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! `channel` ("`channel` is not a `replicated` key"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(channel = snapshot, max_hz = 128, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! An unknown key ("unknown `replicated` key `rate`"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, rate = 128, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! A profile written as a word ("`profile` takes a string"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = pawn)]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! `max_hz` over 128 ("`max_hz` takes a whole number from 1 to 128"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 129, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! A bad stream ("`stream` takes `snapshot` or `event`"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = events, max_hz = 128, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! A custom condition ("custom conditions arrive with REPL-17"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn", condition = Hostile)]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! A priority out of range ("`priority` takes a number from 0.01 to 100"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn", priority = 101)]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! No `NetCodec` ("`Health` has no `NetCodec`"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn")]
//! pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! ```
//!
//! A generic type ("does not take generic parameters"):
//!
//! ```compile_fail
//! # use euc_ecs::Component; use euc_reflect::Reflect; use euc_transport::NetCodec;
//! # use euc_replication::Replicated;
//! #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! #[replicated(stream = snapshot, max_hz = 128, profile = "pawn")]
//! pub struct Health<const N: u16> { pub value: u16 }
//! # impl<const N: u16> Component for Health<N> {}
//! ```
//!
//! `to_server` without `max_per_second` ("a `to_server` RPC needs `max_per_second = n`"):
//!
//! ```compile_fail
//! # use euc_replication::{rpc, NetEntity}; use euc_transport::NetCodec;
//! #[rpc(to_server)]
//! #[derive(NetCodec, Clone, Debug, PartialEq)]
//! pub struct RequestReload { pub weapon: NetEntity }
//! ```
//!
//! Two directions ("`rpc` takes one direction"):
//!
//! ```compile_fail
//! # use euc_replication::{rpc, NetEntity}; use euc_transport::NetCodec;
//! #[rpc(to_server, to_client, max_per_second = 4)]
//! #[derive(NetCodec, Clone, Debug, PartialEq)]
//! pub struct RequestReload { pub weapon: NetEntity }
//! ```
//!
//! `#[rpc]` on a function (REPL-05) builds: it generates the message `RequestReload`, whose
//! fields carry the parameters' `#[net]`, and `call` runs the function:
//!
//! ```
//! # use euc_replication::{rpc, NetEntity, Rpc, RpcDirection};
//! #[rpc(to_server, max_per_second = 4)]
//! pub fn request_reload(weapon: NetEntity, #[net(range = 0..=3)] slot: u8) -> u8 {
//!     slot
//! }
//! let message = RequestReload { weapon: NetEntity::from_bits(1), slot: 2 };
//! assert_eq!(RequestReload::DIRECTION, RpcDirection::ToServer);
//! assert!(RequestReload::NAME.ends_with("::RequestReload"));
//! assert_eq!(message.clone().call(), 2);
//! assert_eq!(request_reload(message.weapon, 1), 1);
//! ```
//!
//! `#[rpc]` on a method ("`#[rpc]` does not take `self`"):
//!
//! ```compile_fail
//! # use euc_replication::{rpc, NetEntity};
//! struct Gun;
//! impl Gun {
//!     #[rpc(to_server, max_per_second = 4)]
//!     pub fn request_reload(&self, weapon: NetEntity) {}
//! }
//! ```
//!
//! An `impl Trait` parameter ("parameter `slot` is `impl Trait`"):
//!
//! ```compile_fail
//! # use euc_replication::rpc;
//! #[rpc(to_server, max_per_second = 4)]
//! pub fn request_reload(slot: impl Into<u8>) {}
//! ```
//!
//! An `async` function ("`#[rpc]` does not take an `async` function"):
//!
//! ```compile_fail
//! # use euc_replication::rpc;
//! #[rpc(to_server, max_per_second = 4)]
//! pub async fn request_reload(slot: u8) {}
//! ```
//!
//! `NetId` written in place ("this component is immutable"):
//!
//! ```compile_fail
//! # use euc_ecs::{World, WorldDesc}; use euc_replication::{NetEntity, NetId};
//! let mut world = World::new(WorldDesc::default());
//! let e = world.spawn();
//! world.insert(e, NetId(NetEntity::from_bits(1))).unwrap();
//! let _ = world.get_mut::<NetId>(e);
//! ```
//!
//! A `ConditionId` made outside this crate ("cannot initialize a tuple struct which contains
//! private fields"):
//!
//! ```compile_fail
//! let _ = euc_replication::ConditionId(1);
//! ```
//!
//! A `ReplicatedDesc` struct literal outside this crate ("cannot create non-exhaustive
//! struct"):
//!
//! ```compile_fail
//! # use euc_replication::{ReplicatedDesc, ReplicationCondition, StreamKind};
//! let _ = ReplicatedDesc {
//!     stream: StreamKind::Snapshot,
//!     condition: ReplicationCondition::All,
//!     priority: 1.0,
//!     max_hz: Some(60),
//!     profile: None,
//! };
//! ```
//!
//! Registering after `finish`, which consumes the builder ("borrow of moved value:
//! `builder`"):
//!
//! ```compile_fail
//! # use euc_ecs::{Component, World, WorldDesc}; use euc_reflect::Reflect;
//! # use euc_transport::NetCodec; use euc_replication::{Replicated, ReplicationRegistry};
//! # #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
//! # #[replicated(stream = snapshot, max_hz = 128, profile = "pawn")]
//! # pub struct Health { pub value: u16 }
//! # impl Component for Health {}
//! let mut world = World::new(WorldDesc::default());
//! let mut builder = ReplicationRegistry::builder();
//! let registry = builder.finish(&mut world).unwrap();
//! builder.register::<Health>().unwrap();
//! ```
//!
//! A `NetClassDesc` struct literal outside this crate ("cannot create non-exhaustive struct"):
//!
//! ```compile_fail
//! let _ = euc_replication::NetClassDesc {
//!     name: "pawn".to_string(),
//!     relevancy_radius_m: 150.0,
//!     base_priority: 1.0,
//!     min_hz: 1.0,
//!     max_hz: 60.0,
//!     dormancy_after_s: 2.0,
//!     always_relevant_to_owner: true,
//! };
//! ```
//!
//! REPL-38: every wire type says whether it holds entity references (`EntityRefs`, with no
//! defaults). A derived type holding a field whose hand-written codec does not say ("does not
//! say whether it holds entity references"):
//!
//! ```compile_fail
//! # use euc_transport::{BitError, BitReader, BitWriter, NetCodec};
//! #[derive(Clone, Debug, PartialEq)]
//! pub struct Raw(u8);
//! impl NetCodec for Raw {
//!     const MAX_BITS: u32 = 8;
//!     fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> { self.0.encode(w) }
//!     fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> { u8::decode(r).map(Raw) }
//! }
//! #[derive(NetCodec, Clone, Debug, PartialEq)]
//! pub struct Holder { pub raw: Raw }
//! ```
//!
//! A hand-written `Rpc` that does not say ("does not say whether it holds entity references"):
//!
//! ```compile_fail
//! # use euc_transport::{BitError, BitReader, BitWriter, NetCodec};
//! # use euc_replication::{Rpc, RpcDirection};
//! #[derive(Clone, Debug, PartialEq)]
//! pub struct Poke(u8);
//! impl NetCodec for Poke {
//!     const MAX_BITS: u32 = 8;
//!     fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> { self.0.encode(w) }
//!     fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> { u8::decode(r).map(Poke) }
//! }
//! impl Rpc for Poke {
//!     const NAME: &'static str = "game::Poke";
//!     const DIRECTION: RpcDirection = RpcDirection::ToClient;
//!     const RELIABLE: bool = true;
//!     const MAX_PER_SECOND: u16 = 0;
//! }
//! ```
//!
//! The entity-id marker on a type that is not a tuple struct of one `u32` ("must be a tuple
//! struct of exactly one `u32`"):
//!
//! ```compile_fail
//! # use euc_transport::NetCodec;
//! #[derive(NetCodec, Clone, Debug, PartialEq)]
//! #[net_entity_ref]
//! pub struct Id(u16);
//! ```
