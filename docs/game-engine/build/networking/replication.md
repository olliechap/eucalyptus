# Replication build spec (`euc_replication`)

| | |
|---|---|
| Module spec | [networking/replication.md](../../modules/networking/replication.md) |
| Crates | `euc_replication`, `euc_replication_macros`, `euc_replication_attrs` (the `replicated` key table and the `rpc` argument rules; no dependencies), `euc_replication_mesh` (P7); the first three built by REPL-01 |
| Level now | started: the API skeleton and macros (REPL-01, done), the registry and schema hashes (REPL-02, done), and full-state replication, the oracle (REPL-03, done) |
| Next level | v1 for the multiplayer slice (P3b), v2 at 150 players (P6), server meshing (P7) |
| Checked against | `main` at `e971ceee` |

## Where the code stands

Under option C, replication is the core of P3b: it puts the single-player slice (P3a) on the
network. Settings: 14 keys, none live.

- REPL-01 (review): `euc_replication`, `euc_replication_macros` and `euc_replication_attrs`.
  `#[derive(Replicated)]` and `#[rpc]` check their keys against the attrs crate's table at compile
  time; `NetEntity`, `NetReplicate`, `NetId`, `Authority`, `Owner` and the opaque ids; a
  `ReplicationPlugin` that needs transport's and registers nothing; `ReplicationConfig` reads the
  `repl.*` settings and nothing reads it.
- REPL-02 (review): `ReplicationRegistryBuilder` checks each `Replicated` type against its
  `TypeInfo` and derived codec plan, and `finish` sorts by `Replicated::NAME`, binds
  `ComponentId`s and returns an immutable `ReplicationRegistry` with `schema_hash`,
  `class_table_hash`, `check_remote`, `export_schema` (pinned by a golden) and erased
  `encode`/`decode_insert` functions. Classes register with `NetClassDesc::new`. A nested type's
  own codec is not in the hash yet (the nested-codec gap).
- REPL-03 (review): the full-state oracle. `replication_channels` declares the four channels and
  `ReplicationHost` checks the layout and the registry's world. Both ends exchange a versioned
  `Hello` (`WIRE_VERSION` 1, both hashes) before anything else. `ReplicationServer` assigns
  `NetEntity`s below 2^21, keeps each client's view of spawned entities and event-stream values,
  and every tick sends `Despawn`s, `Spawn`s and `EventState`s on `events` and condition-filtered
  snapshot chunks on `snapshot`; an entity too big for a chunk goes as `EventState`s.
  `ReplicationClient` validates each message before applying it, keeps a state tick per entity,
  and spawns, updates and despawns proxies. `ReplicatedState` is the comparison both ends give.
  `ReplicationPlugin` runs the cores in `NetReceive` and `NetSend` for the server and client
  roles. No setting is read.

## Work packages

### REPL-01 API skeleton and macros crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-01, ECS-09 | done |

**Goal.** Three crates join the workspace and `layers.ron`:
- `euc_replication` (L3);
- `euc_replication_macros` (L3, proc-macro);
- `euc_replication_attrs` (L3, no dependencies), the `replicated` key table and the `rpc`
  argument rules.

They carry the module spec's identity, declaration, authority and plugin types.
`ReplicationPlugin` builds and does nothing yet. `#[derive(Replicated)]` turns a type's one required
`#[replicated(..)]` into `Replicated::DESC`. `#[rpc(..)]` on a struct or enum implements `Rpc`. Both
check their keys at compile time with `euc_replication_attrs`, the table that REPL-02's runtime
parse also uses (TRAN-01 and REFL-04 decisions; `reviews/repl01-expansion-review.md`).

**Read first.**
- Replication spec: "Public API sketch", What-to-build items 1, 2, 12 and 13, and the REFL-04
  resolution under item 7.
- Reflection build spec REFL-04.
- `euc_transport_attrs`, `euc_transport_macros` and `euc_reflect_macros/src/foreign.rs`.
- `euc_transport::plugin` and `euc_kernel::EnginePlugin`.
- `reviews/repl01-expansion-review.md`.

**Change.**
- `engine/Cargo.toml`: members and workspace dependencies.
- `layers.ron`: the three crates at layer 3, and the peer edges `euc_replication →
  euc_replication_macros`, `euc_replication → euc_replication_attrs` and `euc_replication_macros →
  euc_replication_attrs`, with the rows the delegated review signed off.
- New crates under `crates/networking/`.
- `euc_transport`: `#[derive(Reflect)]` on `ConnectionId`, so `Owner` derives `Reflect`, with a
  one-line note in the transport spec's Implementation status.
- `euc_replication` depends on `euc_asset_db`, for `NetReplicate::template`. The edge points down
  from L3 to L1 and needs no `peers` row.
- Replication spec: Crate(s) row names `euc_replication_attrs`; Resolution notes under items 1
  and 12; Implementation status. Build spec: Crates row, Where the code stands, outline REPL-17,
  and the notes on REPL-02, 03, 05, 06, 08 and 16. `progress.md` row and section.
- No settings change: the 14 `repl.*` rows stay without `live`.

**API.** Names are binding.

```rust
// euc_replication_attrs: no dependencies. The macros use it at compile time; REPL-02 uses it at run
// time over TypeInfo::attrs. Values are REFL-04 canonical text; keys come without the
// `replicated.` prefix.
pub enum ReplicatedKey { Stream, Condition, Priority, MaxHz, Profile }
pub fn replicated_key(name: &str) -> Option<ReplicatedKey>;
pub enum Stream { Snapshot, Event }
pub enum Condition { All, OwnerOnly, SkipOwner, TeamOnly }          // custom conditions: REPL-17
pub enum Direction { ToServer, ToClient, Multicast }
pub struct ReplicatedSpec<'a> { pub stream: Stream, pub condition: Condition, pub priority: f32,
                                pub max_hz: Option<u16>, pub profile: Option<&'a str> }
pub struct RpcSpec { pub direction: Direction, pub reliable: bool, pub max_per_second: Option<u16> }
pub enum AttrError { /* each names its key */ }   // key(), blames_value(), Display: the key and what it accepts
pub fn parse_replicated<'a>(keys: impl IntoIterator<Item = (&'a str, Option<&'a str>)>)
    -> Result<ReplicatedSpec<'a>, AttrError>;
pub fn parse_rpc<'a>(args: impl IntoIterator<Item = (&'a str, Option<&'a str>)>)
    -> Result<RpcSpec, AttrError>;
pub fn token_kind_error(key: &str) -> AttrError;   // a value written as the wrong token kind (derive only)

// euc_replication
pub use euc_replication_macros::{rpc, Replicated};
pub trait Replicated: Component + Reflect + NetCodec { const DESC: ReplicatedDesc; }
#[derive(Clone, Copy, Debug, PartialEq)] #[non_exhaustive]
pub struct ReplicatedDesc { pub stream: StreamKind, pub condition: ReplicationCondition,
                            pub priority: f32, pub max_hz: Option<u16>, pub profile: Option<&'static str> }
impl ReplicatedDesc {
    pub const DEFAULT: ReplicatedDesc;   // Snapshot, All, 1.0, None, None
    pub const fn with_stream(self, v: StreamKind) -> Self;
    pub const fn with_condition(self, v: ReplicationCondition) -> Self;
    pub const fn with_priority(self, v: f32) -> Self;
    pub const fn with_max_hz(self, v: u16) -> Self;
    pub const fn with_profile(self, v: &'static str) -> Self;
}
#[non_exhaustive] pub enum StreamKind { Snapshot, Event }
#[derive(Reflect)] #[non_exhaustive]
pub enum ReplicationCondition { All, OwnerOnly, SkipOwner, TeamOnly, Custom(ConditionId) }
#[derive(Reflect)] pub struct ConditionId(/* private */);              // no public constructor
pub struct ComponentNetId(u16);  // pub const fn index(self) -> u16; pub(crate) constructor
#[derive(Reflect)] pub struct NetClass(u16);   // the same
#[derive(Reflect)] pub struct NetClassDesc { /* as the sketch */ }
#[derive(Reflect)] pub struct NetEntity(u32);   // bits = generation << 22 | index
impl NetEntity {
    pub const INDEX_BITS: u32 = 22; pub const GENERATION_BITS: u32 = 10;
    pub const fn new(index: u32, generation: u16) -> Option<NetEntity>;   // None when out of range
    pub const fn index(self) -> u32; pub const fn generation(self) -> u16;
    pub const fn to_bits(self) -> u32; pub const fn from_bits(bits: u32) -> NetEntity;   // every u32 is valid
}
#[derive(Reflect)] pub struct NetReplicate { pub class: NetClass, pub template: Option<AssetId> }
#[derive(Reflect)] pub struct NetId(pub NetEntity);
#[derive(Reflect)] pub enum Authority { Server, Shard(ShardId) }
#[derive(Reflect)] pub struct ShardId(pub u32);
#[derive(Reflect)] pub struct Owner(pub ConnectionId);
// NetId, NetReplicate, Owner and Authority implement Component with `const MUTABLE: bool = false`.
pub enum RpcDirection { ToServer, ToClient, Multicast }
pub trait Rpc: NetCodec + Send + Sync + 'static { const NAME: &'static str; const DIRECTION: RpcDirection;
    const RELIABLE: bool;
    const MAX_PER_SECOND: u16;  // 0: no receive limit (to_client and multicast only)
}
#[non_exhaustive] pub enum NetRole { DedicatedServer, ListenServer, Client, Gateway, Shard, ReplayPlayback }
#[non_exhaustive] pub struct ReplicationConfig { /* the 14 repl.* defaults; nothing reads them yet */ }
impl ReplicationConfig {
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self;
    pub fn from_cvars(cvars: &CVarRegistry) -> Self;
}
pub const REPLICATION_PLUGIN: &str = "euc.replication";
pub struct ReplicationPlugin { pub role: NetRole, pub config: ReplicationConfig }   // dependencies: [TRANSPORT_PLUGIN]
#[derive(Reflect)] #[non_exhaustive] pub struct ClientReplicationStats { /* as the sketch */ }
#[non_exhaustive]
pub enum ReplicationError { SchemaMismatch{..}, UnknownEntity(NetEntity), Decode(BitError), Send(SendError), ReplayIo(String) }
```

**Steps.**
1. `euc_replication_attrs`, modelled on `euc_transport_attrs`.
   - Keys: `stream` (`snapshot` or `event`, default `snapshot`); `condition` (`All`, `OwnerOnly`,
     `SkipOwner` or `TeamOnly`, default `All`); `priority` (a number from 0.01 to 100, default 1.0);
     `max_hz` (a whole number from 1 to 128, the most `repl.send_hz` allows); `profile` (a string
     literal holding `[a-z][a-z0-9_]*`, at most 32 bytes). `channel` is refused with "write
     `stream = snapshot` or `stream = event`"; `stream = events` suggests `event`. A key given with
     no value, and a value written as the wrong token kind (`profile = pawn`, `priority = "1"`), are
     errors from the derive. Numbers are parsed from REFL-04 canonical text, so `1`, `1.0`, `1.0f32`
     and `1_0e-1` give the same `f32`. A value that overflows `f32` or `u16` is refused, never
     rounded to infinity or wrapped.
   - The derive refuses every `condition` value except the four, including other words, strings
     and `Custom(..)`; the message names the four and says custom conditions arrive with REPL-17.
     `ReplicationCondition::Custom` stays in the type, and `ConditionId` is opaque.
   - `rpc` arguments: exactly one of `to_server`, `to_client` or `multicast`; at most one of
     `reliable` or `unreliable`, default `reliable`; `max_per_second = 1..=1000`, required for
     `to_server` and optional otherwise (absent gives `MAX_PER_SECOND = 0`, no receive limit). Any
     other argument is refused; `name` is reserved for REPL-05.
   - Every error names the key and what it accepts. Nothing panics. Both parsers borrow and do not
     allocate when they succeed.
   - `euc_replication` converts each attrs enum to its own enum with an exhaustive `match` in both
     directions, and a unit test checks that every variant maps to the variant of the same name.
2. `#[derive(Replicated, attributes(replicated, net))]`.
   - It declares the helpers `replicated` and `net`. The REFL-04 decision made `derive(Replicated)`
     declare `net` too, which is harmless. It reads only `#[replicated]`; `#[net]` belongs to
     `NetCodec` and `Reflect`.
   - It requires exactly one `#[replicated]` on the struct or enum. A bare `#[replicated]` gives the
     defaults; none at all is an error that says to add one. This keeps the `replicated` marker in
     `TypeInfo` true for every `Replicated` type.
   - It turns each value into REFL-04 canonical text the way `euc_reflect_macros/src/foreign.rs`
     does (base-10 digits, suffix and underscores dropped, words joined with `::`, strings
     unquoted), then calls `parse_replicated`. It reads tokens itself only to pick
     `token_kind_error`.
   - It emits `impl ::euc_replication::Replicated for T { const DESC: ::euc_replication::ReplicatedDesc = ::euc_replication::ReplicatedDesc::DEFAULT.with_..(..)...; }`,
     calling the `with_*` methods only for keys that are given, always in the order stream,
     condition, priority, max_hz, profile, whatever order the source uses. `priority` is emitted as
     `f32::from_bits(0x…)`, the bits `parse_replicated` produced, as `derive(NetCodec)` does.
   - Unions and any generic parameter (type, lifetime or const) are refused with a span.
   - The output depends only on the input tokens: no `HashMap` or `HashSet` iteration and no
     environment reads.
3. `#[rpc(..)]` on a struct or enum leaves the item as it is and adds `impl ::euc_replication::Rpc`
   with `NAME = concat!(module_path!(), "::", "<Type>")` (the identifier without `r#`). On a function
   it is an error that names REPL-05, which owns the function form (What-to-build item 12). On a
   union, or on an item with generic parameters, it is an error.
4. `NetEntity` is 22 index bits and 10 generation bits. `new` refuses out-of-range values.
   `NetEntity::stable(level, local)` and `LevelInstanceId` land with REPL-18 (REPL-03 delegated
   review).
5. `ReplicationPlugin` registers nothing and logs its role once at build. Its `dependencies()` are
   `[euc_transport::TRANSPORT_PLUGIN]` from REPL-01 on, so adding the dependency later breaks
   nobody. `ReplicationConfig::from_settings` reads the 14 keys by name with the settings file's
   defaults; a value out of range or of the wrong kind keeps the default. Nothing is marked
   `live`.

**Deferred, each to the WP that gives it behaviour.**
- `ReplicationRegistry`, `register`, `register_class`, `net_id_of`, `schema_hash` and
  `export_schema` go to REPL-02.
- `ApplyReport`, `NetEntityMap`, `NetSpawned` and `NetDespawned` go to REPL-03; `Snapshot` goes to
  REPL-04; `NetEntity::stable` and `LevelInstanceId` go to REPL-18.
- `Baseline` goes to REPL-04.
- `RpcValidator`, `RpcSender`, `RpcReceived`, `RpcRejected` and `RpcRejectReason` go to REPL-05.
- `RelevancyPolicy`, `ClientView`, `RelevancyCandidate` and `RelevancyVerdicts` go to REPL-06.
- `ReplicationSink` goes to REPL-08.
- `ReplicationCommandsExt` (sealed) is split: `set_owner` with REPL-08, `force_relevant` and `wake`
  with REPL-06; whichever lands first adds the trait.
- `ReplayLog`, `ReplayReader`, `ReplayDesc`, `ReplayManifest`, `ReplaySource` and `EncodedEvent` go
  to REPL-09.
- `ShardMap` goes to REPL-15, in `euc_replication_mesh`.
- `ShardHandoff` and `HandoffAbort` go to REPL-16.

**Tests.**
- `euc_replication_attrs` unit tests: every key's accepted and refused values, defaults, duplicate
  and unknown keys, and the `rpc` argument rules. A seeded xorshift loop over 10,000 inputs checks
  that no string panics either parser.
- Macros unit tests: `canonical_text_matches_reflection` (transport's test with replication's
  keys), and one exact message, through the `expand` functions with `parse_quote!` input, for: an
  unknown key, `channel` and a duplicate key; a bad value for each key, a wrong token kind and a
  bare key; `condition = Custom(X)`, `condition = "x"` and `condition = Other`; a missing
  `#[replicated]`, a union and a generic type; and for `rpc`, `to_server` without `max_per_second`,
  two directions, `reliable` with `unreliable`, `max_per_second = 0` and the function form.
- `tests/derive.rs`, with every fixture implementing `Component` by hand (ECS has no derive yet):
  - `desc_matches_the_keys`: the spec's `Health` and `Ammo` examples produce the expected `DESC`.
  - `desc_equals_the_runtime_parse`: for `Health`, `Ammo`, a bare `#[replicated]` and a type that
    sets every key, `parse_replicated` over the `replicated.*` entries of `T::type_info().attrs`
    equals `T::DESC` field by field (`priority` by bits). The entries start with the `replicated`
    marker.
  - `defaults_with_a_bare_replicated`, `derives_in_any_order`, `key_order_does_not_change_desc`
    and `spellings_give_one_desc` (`priority = 2`, `2.0`, `2f32` and `max_hz = 0x10` against `16`).
  - `rpc_consts_match_the_attribute` (the spec's `RequestReload`) and
    `rpc_with_derive_in_either_order`.
  - `net_entity_bits_round_trip`: a seeded loop over 10,000 values, refusing index ≥ 2^22 and
    generation ≥ 2^10, and the `generation << 22 | index` layout for fixed examples.
  - `plugin_builds_headless`: an `App` with `TransportPlugin` and then `ReplicationPlugin` for
    each `NetRole` builds and runs one frame; `ReplicationPlugin` without transport is refused with
    `KernelError::MissingPlugin`.
- `config_reads_the_defaults`: `ReplicationConfig::from_settings` with no values gives the
  settings file's defaults, reads one value by key, and keeps the default for an out-of-range value.
- `compile_fail` doctests, each with exactly one mistake and a comment naming the error it expects:
  an unknown key; a bad value for several keys; a custom condition; a missing `NetCodec`; a generic
  type; `to_server` without `max_per_second`; two directions; a missing `#[replicated]`;
  `#[replicated]` without `derive(Replicated)`; `channel = snapshot`; `profile = pawn`;
  `max_hz = 129`; `#[rpc]` on a function; `NetId` through `World::get_mut`; `ConditionId` built
  outside the crate; a `ReplicatedDesc` struct literal outside the crate.

**Done when.** `cargo build -p euc_replication`, `cargo test -p euc_replication -p
euc_replication_attrs -p euc_replication_macros`, `cargo run -p xtask -- check-deps` and `cargo run
-p xtask -- ci` all pass; the plan check accepts REPL-17.

**Review.**
- The types match the module spec's API sketch, except for the deferrals above.
- One key table serves both the macros and REPL-02.
- `euc_replication` and `euc_replication_attrs` stay `shared`, and `check-server` stays clean.
- No public struct gains a field, and no public enum gains a variant, without `#[non_exhaustive]`,
  except `Authority` and `RpcDirection`.
- `T::DESC` equals the runtime parse for every fixture.
- Every compile error names its key and what the key accepts.

Resolution (delegated review, 2026-11-02): crates, layers, the key grammar, the deferrals and the
tests as in `reviews/repl01-expansion-review.md`.

**Built.** The three crates as above: the key table and `rpc` rules in `euc_replication_attrs`,
`#[derive(Replicated)]` and `#[rpc]` in `euc_replication_macros`, and the types, conversions,
config and plugin in `euc_replication`. All the tests above pass, and each `compile_fail` doctest
was checked to fail with the error its comment names. Three additions the API above does not list:

- `euc_asset_db` gives `AssetId` a hand-written `Reflect` impl (its UUID text, `Value::Str`), so
  `NetReplicate` with `template: Option<AssetId>` can derive `Reflect`; reflection has no `u128`.
- `ClientReplicationStats::bytes_by_class` and `bytes_by_component` are `Vec<ByteCount>`
  (`name: String`, `bytes: u32`) instead of `Vec<(String, u32)>`, because reflection has no tuple
  impl.
- `NetEntity` derives `NetCodec` (its 32 bits), so an RPC can carry one, as the spec's
  `RequestReload` does.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A4, with the architect's `layers.ron` sign-off cited from `reviews/repl01-pr288-review.md`:231 to :257; record `reviews/done-sweep/REPL-01.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### REPL-02 Registry and `#[replicated]`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-01, REFL-04 | done |

**Goal.** `ReplicationRegistryBuilder` registers `Replicated` components and `NetClassDesc` classes,
checking each component against its reflected `TypeInfo` and its derived `NetCodec` plan.
`finish` sorts components by `Replicated::NAME` and classes by name, assigns `ComponentNetId`s
and `NetClass`es, binds each component to the world's `ComponentId`, and returns an immutable
`ReplicationRegistry`. That registry gives the `schema_hash` and `class_table_hash` both ends
compare at connect, the type-erased codec functions REPL-03 sends with, and `export_schema`,
which REPL-11's `net.repl.registry` returns.

**Read first.** Replication spec: Public API sketch (`ReplicationRegistry`), What-to-build item 1,
Data formats (handshake payload, class data), Agent surface (`net.repl.registry`). The REPL-01
section and `reviews/repl01-pr288-review.md` (N1). `euc_transport::codec_plan` (`check_net_plan`,
`net_plan`). `euc_ecs::World::register_component(name, sparse)` and `register_reflect`.
`euc_asset_db::ContentHash` and `ContentHasher`. `euc_transport::ChannelLayoutBuilder::build`
(the `layout_hash` precedent). The `NAME` emission in `euc_replication_macros::expand_rpc`.
`reviews/repl02-expansion-review.md`.

**API.** As the spec's sketch: `Replicated::NAME`, `ReplicationRegistryBuilder` (`new`,
`register::<T>`, `register_class`, `finish(self, &mut World)`), `ReplicationRegistry` (`builder`,
`net_id::<T>`, `net_id_of`, `component`, `components`, `class`, `class_desc`, `classes`,
`schema_hash`, `class_table_hash`, `check_remote`, `export_schema`), `RegisteredComponent`
(`#[non_exhaustive]`, with crate-private `encode` and `decode_insert`), `RegistryError`
(`NotReplicated`, `BadName`, `CustomCondition`, `Attr`, `DescMismatch`, `Codec`, `Duplicate`,
`DuplicateClass`, `BadClass`, `TooMany`), and `ReplicationError::ClassTableMismatch`.

**Steps.**

1. `register::<T>()` returns `Ok(())` at once if `T`'s `TypeId` is already registered. Otherwise
   it checks, in this order:
   - the first entry of `T::type_info().attrs` is the `replicated` marker (`NotReplicated`);
   - `T::NAME` is non-empty `::`-separated segments whose last equals `TypeInfo::name` without
     `r#` (`BadName`);
   - `T::DESC.condition` is built in (`CustomCondition`);
   - `parse_replicated` over the `replicated.*` entries succeeds (`Attr`);
   - `T::DESC` equals that parse field by field, through an exhaustive destructure of
     `ReplicatedDesc`, with `priority` compared by bits. The first field that differs, in the
     order stream, condition, priority, max_hz, profile, is named (`DescMismatch`). Because
     the parse enforces every range, this closes N1: a hand-written `Replicated` whose `DESC`
     is out of range, uses `Custom`, or has no `#[replicated]` is refused;
   - `euc_transport::check_net_plan::<T>()` passes. A hand-written `NetCodec` has no plan and
     is refused (`Codec`), so hand-written codecs go on field types;
   - no other type has taken `T::NAME` (`Duplicate`).
2. Ids are assigned by `finish`, never by `register`. `finish(self, world)` consumes the
   builder, so nothing can register afterwards. A new plugin, mod or hot-reloaded replicated
   type means a new registry and a new session.
3. `derive(Replicated)` also emits
   `const NAME: &'static str = ::core::concat!(::core::module_path!(), "::", "<Type>");`, the
   identifier without `r#`, exactly as `#[rpc]` emits `Rpc::NAME`. `finish` sorts components by
   `NAME` and classes by `NetClassDesc::name`, in byte order. `std::any::type_name` is never used
   for an id, a hash or the export. `TypeId` is used only for lookups, never for order.
4. `finish` calls `world.register_component::<T>(T::type_info().name, false)` for each entry,
   in net id order. A component its owner already registered keeps its id and storage, so
   `finish` runs after every plugin that owns a replicated component has registered it. Each
   world gets its own registry, built from the same registrations. Where `finish` runs in the
   app is REPL-03's.
5. Codec binding: each entry stores two monomorphised fn pointers (`encode`, `decode_insert`) that
   read `T` from the world and call `NetCodec::encode`, or decode and `World::insert`. REPL-02
   tests them on a world; REPL-03 sends with them. The erased functions use `World::get` and
   `World::insert` only. A replicated component may be immutable (ECS-09), and `get_mut` on one
   fails to build. `decode_insert` treats its input as untrusted: it returns an error and never
   panics.
6. The schema hash: blake3 through `euc_asset_db::ContentHash`, truncated to the first 8 bytes,
   little-endian, over this encoding (version 1). All integers are little-endian at the width
   given. `field(x)` is `ContentHasher::field`: a `u64` length, then the bytes. Codes are written
   by explicit `match`, never by `as` casts on discriminants or by `Debug` text.

   ```text
   schema_hash = ContentHash prefix_u64 of:
     field(b"euc.replication.schema")   u16 version = 1   u32 component count
     per component, in ComponentNetId order:
       field(NAME)
       u8  stream       Snapshot 0, Event 1
       u8  condition    All 0, OwnerOnly 1, SkipOwner 2, TeamOnly 3   (Custom is refused at register)
       u32 priority.to_bits()
       u16 max_hz       0 for none (the key's range is 1..=128)
       field(profile)   empty for none (a profile is never empty)
       u32 MAX_BITS     u32 MAX_DELTA_BITS
       u8  is_enum      u32 shape count (1 for a struct; enum variants in declaration order)
       per shape: u32 field count, then per field, from net_plan(TypeInfo) zipped with its FieldInfo:
         u8 codec       Inner 0, IntRange 1, UintBits 2, FloatRange 3
         Inner:         field(FieldInfo::type_name)
         IntRange:      i128 min, i128 max (16 bytes each), u32 bits
         UintBits:      u32 bits
         FloatRange:    u32 min.to_bits(), u32 max.to_bits(), u32 bits

   class_table_hash = ContentHash prefix_u64 of:
     field(b"euc.replication.classes")  u16 version = 1   u32 class count
     per class, in NetClass order:
       field(name)
       u32 relevancy_radius_m.to_bits()  u32 base_priority.to_bits()  u32 min_hz.to_bits()
       u32 max_hz.to_bits()              u32 dormancy_after_s.to_bits()
       u8  always_relevant_to_owner
   ```

   Field and variant names are not hashed. A nested type's codec is covered only through
   `MAX_BITS` and its spelled type name. Any encoding change bumps the version.
7. `export_schema()` (`serde_json = { workspace = true }` in `euc_replication`'s
   `[dependencies]`; it is already in the crate's build through `euc_reflect`) returns:

   ```json
   {"encoding": 1,
    "schema_hash": "0x…",
    "class_table_hash": "0x…",
    "components": [{"net_id", "name", "type", "stream", "condition", "priority", "max_hz",
                    "profile", "max_bits", "max_delta_bits",
                    "fields": [..] | "variants": [{"name", "fields": [..]}]}],
    "classes": [{"net_class", "name", "relevancy_radius_m", "base_priority", "min_hz", "max_hz",
                 "dormancy_after_s", "always_relevant_to_owner"}]}
   ```

   Each field entry is `{"name", "type", "codec": "inner" | "int_range" | "uint_bits" |
   "float_range", "min"?, "max"?, "bits"?}`. The hashes are `{:#018x}` strings. `IntRange`
   bounds are numbers when they fit `i64` or `u64` and decimal strings otherwise; `f32` values go
   through `f64::from`. Enum values are written as the attribute spells them (`"snapshot"`,
   `"OwnerOnly"`).
8. `register_class` refuses: a name that is not `[a-z][a-z0-9_]*` of at most 32 bytes (the profile
   grammar), or that is a duplicate; a `relevancy_radius_m`, `base_priority`, `min_hz` or `max_hz`
   that is not finite and above 0; `max_hz` above 128; `min_hz > max_hz`; and a
   `dormancy_after_s` that is not finite or has its sign bit set. Strict now; widening later is
   additive.
9. Nothing is wired into `ReplicationPlugin` yet: REPL-03 builds the registry in the plugin when it
   has a send path. No setting changes.

Carried items: `AttrError` becomes `#[non_exhaustive]`, and the attrs crate's doc says other crates
read `replicated` keys through `euc_replication`'s registry. `NetClassDesc` becomes
`#[non_exhaustive]` with `new(name, relevancy_radius_m)` (the spec's `pawn` values otherwise) and
`with_base_priority`, `with_rates`, `with_dormancy_after_s` and `with_always_relevant_to_owner`.

**Tests.**
- `register_refuses_a_disagreeing_impl`: hand-written `Replicated` impls with no `#[replicated]`, a
  `DESC` that differs from the attrs in each field, an out-of-range `priority` and `max_hz`, and
  `Custom`, each refused with its error.
- `codec_plan_mismatch_is_refused`: a hand-written `NetCodec` with no plan, and one whose
  `NET_PLAN` differs from its reflection.
- `ids_are_sorted_by_name`: at least four types in every order give the same ids and both hashes.
- `name_is_the_module_path`, including a raw identifier, which loses its `r#`.
- `one_bare_name_in_two_modules`, `same_name_twice_is_refused` (`Duplicate`, `BadName`) and
  `registering_a_type_twice_does_nothing`.
- `the_hash_moves_when_anything_does`: each `DESC` field, `NAME`, a codec range of the same bit
  width, a field type, adding a type, and each class field; a field rename does not move it.
- `the_two_hashes_are_domain_separated`.
- `schema_golden`: the golden set's parsed `export_schema` against `tests/golden/repl_schema.json`,
  with the encoding version and both hashes pinned as constants (bless with `EUC_BLESS=1`).
- `finish_binds_in_any_world` and `finish_keeps_existing_storage`.
- `erased_codec_round_trips` (an immutable component, and an entity without one) and
  `decode_insert_refuses_bad_bits` (truncated and 10,000 seeded random inputs).
- `check_remote`, `class_validation` and `export_writes_hashes_as_hex_strings`.
- A `compile_fail` doctest: registering after `finish`. The REPL-01 `compile_fail` doctests stay.

**From REPL-01.** REPL-02 keeps the registry, the schema hash and golden, and registration from
`TypeInfo` through `euc_replication_attrs::parse_replicated`. `register::<T>()` refuses a type whose
`TypeInfo` disagrees with `T::DESC`. The schema hash hashes explicit codes for enum variants,
`priority.to_bits()` and the profile's bytes, never `Debug` text or declaration order. Its
compile-error tests already exist after REPL-01.

**Done when.** `cargo test -p euc_replication -p euc_replication_macros -p euc_replication_attrs`;
`cargo run -p xtask -- ci`.

**Review.**
- Ids and both hashes depend only on what is registered: any registration order, any world,
  every platform and toolchain give the same values. `std::any::type_name` and `TypeId` order
  never reach an id, a hash or the export.
- The hash covers every value that changes the wire, and field and variant names are not in it.
  The nested-codec gap is documented.
- A hand-written `Replicated` cannot skip the attribute rules. `DESC` is compared through an
  exhaustive destructure, so a field added to `ReplicatedDesc` fails to build until it is
  compared and hashed.
- The erased codec functions never call `get_mut`, and `decode_insert` never panics.
- The docs, the sketch, Implementation status and `progress.md` move with the code.

Resolution (delegated review, 2026-11-02): the builder, `NAME`, binding, the encoding, the export
and the tests as in `reviews/repl02-expansion-review.md`.

**Built.** As above, in `euc_replication`'s `registry` module, with unit tests for the erased
functions and the hand-written impls, and `tests/registry.rs` for the public API. Additions the
steps do not list:

- `ReplicationError::World(EcsError)`: `decode_insert` reports an insert the world refuses (a dead
  entity) with it, since no existing variant fit.
- `SCHEMA_ENCODING` (1) is public, and a unit test writes the documented bytes out by hand and
  checks both hashes against them.
- `euc_replication_macros` asks for `syn`'s `full` feature, which `#[rpc]` (REPL-01) already
  needed; without it `cargo test -p euc_replication_macros` alone did not build.
- `ConditionId`'s field is `pub(crate)`, so the registry's tests can build a `Custom` condition.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-a.md` A1; record `reviews/done-sweep/REPL-02.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### REPL-03 Full-state replication (the oracle)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-02, ECS-09 | done |

**Goal.** The server sends every replicated entity's full, condition-filtered state to every
connected client every tick, and keeps each client's reliable view (spawned entities and
event-stream values) equal to the server's by diffing it every tick. Clients spawn, update and
despawn proxies from it. Both ends check `WIRE_VERSION` and the registry's hashes in a `Hello`
first. Per-client conditions (`All`, `OwnerOnly`, `SkipOwner`) hold from the first byte. This is
the oracle that REPL-04's deltas and REPL-06's relevancy are tested against, through
`ReplicatedState`, so it stays simple and stays in the tree.

**API.**

```rust
/// What replication runs on. Checked when built.
pub struct ReplicationHost { /* private: world, endpoint, events, registry, channels */ }
impl ReplicationHost {
    /// `WrongWorld` if `registry` was finished in another world; `Layout` if the endpoint's
    /// layout fails `ReplicationChannels::from_layout`. `events` is the Arc `TransportPlugin`
    /// polls into. Logs a warning naming each `TeamOnly` component (withheld until REPL-06).
    pub fn new(world: Arc<Mutex<World>>, endpoint: Arc<Mutex<Endpoint>>,
               events: Arc<Mutex<TransportEvents>>, registry: Arc<ReplicationRegistry>)
        -> Result<Self, ReplicationError>;
}

/// Adds `snapshot` (Sequenced, 2), `events` (Reliable ordered, 3), `rpc_unreliable`
/// (Unreliable, 1) and `blob` (Reliable unordered, 0), in that order, each with
/// `MAX_MESSAGE_BYTES`. Both ends call it at the same point in their layout.
pub fn replication_channels(b: ChannelLayoutBuilder) -> ChannelLayoutBuilder;

/// Replication's channel ids, found by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplicationChannels { pub snapshot: ChannelId, pub events: ChannelId,
                                 pub rpc_unreliable: ChannelId, pub blob: ChannelId }
impl ReplicationChannels {
    /// `Layout` when a channel is missing, or its kind or `max_message_bytes` differs from what
    /// `replication_channels` writes. Priority and weight are the game's.
    pub fn from_layout(layout: &ChannelLayout) -> Result<Self, ReplicationError>;
}

/// Replication's wire version, sent first in `Hello` and compared for equality.
pub const WIRE_VERSION: u16 = 1;

#[non_exhaustive]
pub struct ReplicationPlugin { pub role: NetRole, pub config: ReplicationConfig, /* host, core */ }
impl ReplicationPlugin {
    /// `DedicatedServer` and `ListenServer` run the server core, `Client` the client core;
    /// `ReplayPlayback` a `ReplayPlayer` (REPL-27); other roles are `UnsupportedRole` until
    /// their WPs. Add it to one `App`.
    pub fn new(role: NetRole, host: ReplicationHost) -> Result<Self, ReplicationError>;
    pub fn with_config(self, config: ReplicationConfig) -> Self;
    pub fn server(&self) -> Option<Arc<Mutex<ReplicationServer>>>;
    pub fn client(&self) -> Option<Arc<Mutex<ReplicationClient>>>;
}

/// The sans-plugin cores. Tests and MCP-10 drive them directly.
pub struct ReplicationServer { /* NetEntity table, free list, per-client views */ }
impl ReplicationServer {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self;
    /// Applies disconnects, reconciles with `Endpoint::connections()`, reads `Hello`s, drops
    /// every other client message. `Err` only for `WrongWorld`.
    pub fn receive(&mut self, world: &mut World, endpoint: &mut Endpoint,
                   events: &TransportEvents, tick: u64) -> Result<(), ReplicationError>;
    /// Assigns ids, diffs each live client's view and sends; does nothing for a tick already
    /// sent. `Err` only for `WrongWorld`.
    pub fn send(&mut self, world: &mut World, endpoint: &mut Endpoint, tick: u64)
        -> Result<SendReport, ReplicationError>;
    pub fn net_entity(&self, entity: Entity) -> Option<NetEntity>;
    /// What `connection` should hold now: its spawned entities and their filtered components.
    pub fn view(&self, world: &World, connection: ConnectionId) -> Option<ReplicatedState>;
}

pub struct ReplicationClient { /* NetEntityMap with per-entity state ticks, handshake state */ }
impl ReplicationClient {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self;
    /// Sends the `Hello` once connected; applies `events` in order, then snapshot chunks.
    pub fn receive(&mut self, world: &mut World, endpoint: &mut Endpoint,
                   events: &TransportEvents) -> Result<ApplyReport, ReplicationError>;
    pub fn map(&self) -> &NetEntityMap;
    pub fn server_tick(&self) -> Option<u64>;
    /// What this client holds now, in the form `ReplicationServer::view` gives.
    pub fn state(&self, world: &World) -> ReplicatedState;
}

/// A replicated view as encoded bytes per NetEntity and ComponentNetId. Equal states mean equal
/// quantised values. The oracle comparison: REPL-03's tests, REPL-04, the desync detector.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplicatedState { /* BTreeMap<NetEntity, Vec<(ComponentNetId, Vec<u8>)>> */ }
impl ReplicatedState {
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    /// The first entity, and component if any, where the two differ, for test messages.
    pub fn first_difference(&self, other: &Self) -> Option<(NetEntity, Option<ComponentNetId>)>;
}

/// Client side: NetEntity <-> Entity. Read-only outside the crate.
pub struct NetEntityMap { /* BTreeMap<NetEntity, (Entity, state tick)> and the reverse */ }
impl NetEntityMap {
    pub fn entity(&self, net: NetEntity) -> Option<Entity>;
    pub fn net(&self, entity: Entity) -> Option<NetEntity>;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}

#[derive(Clone, Debug, Default, PartialEq)] #[non_exhaustive]
pub struct ApplyReport { pub spawned: u32, pub despawned: u32, pub updated: u32, pub removed: u32,
                         pub dropped_stale: u32, pub dropped_unknown: u32, pub malformed: u32 }
#[derive(Clone, Debug, Default, PartialEq)] #[non_exhaustive]
pub struct SendReport { pub clients: u32, pub entities: u32, pub bytes: u64, pub messages: u32,
                        pub blocked: u32, pub too_big: u32, pub encode_errors: u32 }

/// ECS events on the client (`Event + Clone`).
pub struct NetSpawned { pub entity: Entity, pub net: NetEntity }
pub struct NetDespawned { pub net: NetEntity }

// ReplicationError gains (non_exhaustive, additive):
//   Layout { detail: String }               "replication channel layout: {detail}"
//   Protocol { detail: &'static str }       "replication protocol error: {detail}"
//   ProtocolVersion { local: u16, remote: u16 }
//                                           "replication wire version mismatch (local {local}, remote {remote})"
//   WrongWorld                              "the replication registry was finished in another world"
//   UnsupportedRole(NetRole)                "replication does not run as {0:?} yet"
```

`ReplicationRegistry` gains `pub fn world_id(&self) -> WorldId`, recorded by `finish`.
`RegisteredComponent` gains three crate-private erased functions, under the
`World::get`/`insert`/`remove`-only rule:
- `remove(&mut World, Entity)`;
- `skip(&mut BitReader)`, which decodes and drops, to validate a message before applying it;
- `apply(&mut World, Entity, &mut BitReader, &mut Vec<u8>) -> bool`, which decodes, and inserts
  only when the entity holds no value or one that encodes differently. It returns `true` when it
  inserted.

**Steps.**

1. **Hosting (D1).** The plugin is given its world, endpoint, events and a finished registry in
   a `ReplicationHost`. The game's setup code builds the world, registers its components and
   replicated types, calls `ReplicationRegistryBuilder::finish(&mut world)`, then adds the
   plugins. This answers REPL-02's "where `finish` runs": in the app's setup, after the world
   exists and before any plugin is added, where a `Result` can be handled. It needs no kernel
   change, because the kernel has no post-build step, and `build` cannot return an error.
   - Rejected: finishing lazily in the first `NetReceive` callback. That hides a registration
     error until the first frame, and only as a log line.
   - Rejected: a new kernel phase. It is a kernel change for one caller.

   The game's shared setup registers every replicated type through functions the owning modules
   expose (for example `register_replication(&mut ReplicationRegistryBuilder)`); no plugin
   registers replicated types in `build`. Each world finishes its own registry from a clone of
   the builder, and `finish` records the world's `WorldId`, which `ReplicationHost::new` and both
   cores check (`WrongWorld`). `App::add_plugin` allows one plugin per name, so in-process runs
   with several worlds use one `App` per world, or drive the cores directly (MCP-10). Lock order:
   the core, then `world`, then `endpoint`, then `events`; a poisoned lock skips the frame with a
   warning.
2. **Sans-plugin cores (D2).** `ReplicationServer` and `ReplicationClient` take
   `(&mut World, &mut Endpoint, &TransportEvents, tick)` and hold no locks. The plugin adds two
   phase callbacks: `NetReceive` order 10, after `transport.poll` (`receive`), and `NetSend`
   order −10, before `transport.flush` (`send` on the server). The spec's `PreTick`/`PostTick`
   ECS schedules map onto these kernel phases; REPL-04 can move the gather and encode steps into
   ECS `PostTick` systems when it parallelises them. The tests drive the cores without an `App`,
   so four clients run deterministically in one process; one test adds both plugins to real
   `App`s.

   `send` runs at most once per kernel tick: a `NetSend` whose tick equals the last sent tick
   does nothing. Each call first applies `disconnected` events, then reconciles its
   per-connection state with `Endpoint::connections()`, so a frame that missed a `connected` event
   loses nothing. `send` never aborts a tick for one entity or one client; failures are counted in
   `SendReport` and logged once per entity.
3. **The channel layout (D3).** `replication_channels(builder)` appends the four channels in the
   spec's order with `MAX_MESSAGE_BYTES`; both ends call it at the same point, and `layout_hash`
   covers the result. `ReplicationChannels::from_layout` finds them by name and refuses
   (`Layout`) a missing channel, a wrong kind, or a different `max_message_bytes`; priority and
   weight are the game's. A game's channel with one of these names is refused by
   `ChannelLayoutBuilder::build`. Netcode's `input` channel is netcode's to add.
   `rpc_unreliable` and `blob` are declared now so the layout hash does not move when REPL-05 and
   REPL-10 use them; REPL-03 sends on neither.
4. **Handshake.** When a connection is up, each end sends `Hello` as its first `events` message
   (format in step 7). `kind` and `version` keep their position in every future version. The
   receiver checks, in order: `kind` 0 and at least 3 bytes; `version == WIRE_VERSION`
   (`ProtocolVersion`); exactly the v1 length; `check_remote` (`SchemaMismatch`,
   `ClassTableMismatch`). The server ignores a client's `tick_rate` and `server_tick`; the client
   refuses a server `tick_rate` outside 10..=240 (`Protocol`). On any failure the server logs both
   values and disconnects with `DisconnectReason::ProtocolError`; the client disconnects itself
   and returns the error from `receive`. A non-`Hello` first message, or a second `Hello`, is a
   protocol error and disconnects. Until a connection's `Hello` passes, the server sends it
   nothing but its own `Hello`; until the server's `Hello` passes, the client drops every
   snapshot chunk. There is no version negotiation, as in MNP: any change to replication's wire
   format bumps `WIRE_VERSION`. The spec's other handshake fields (`map`, `shard_map_version`,
   `input_schema_hash`, `module_hashes`) join with a bump when their owners exist.
5. **Server identity.**
   - Each `send` first gives every entity with `NetReplicate` and no NetEntity a `NetEntity`,
     then inserts `NetId` (immutable, so by insert). It walks entities in `Entity` order, so ids
     are deterministic for a deterministic world.
   - Indices come from a free list, lowest first, below 2^21. A reused index gets the next
     generation, wrapping at 10 bits.
   - An entity that despawned, or lost `NetReplicate`, gets a `Despawn` to every client that
     holds it.
   - **Stable ids for level-placed entities move to REPL-18 (D5).** `NetEntity::stable(level,
     local)` needs a cooked per-level-instance index range, and level instances are WPART-11 at
     P4. REPL-03 reserves the space now: dynamic indices are below 2^21, so stable ids can be
     added without moving dynamic ones.
   - The server's NetEntity table is the authority; `NetId` mirrors it. Each `send` restores a
     `NetId` that game code removed or changed on a replicated entity, and removes `NetId` from an
     entity that lost `NetReplicate`.
   - A changed `NetReplicate` (class or template) on a live entity is a `Despawn` and a `Spawn`
     under a new NetEntity.
   - An index is freed once every live client's view has accepted its `Despawn`.
   - When no dynamic index is free, the entity waits, counted in `SendReport` and logged once;
     nothing panics.
   - A REPL-03 client refuses (`Protocol`) a `Spawn` whose index is at or above 2^21.
6. **Conditions (invariant 8).** For each live client and entity, a component goes out only if
   its condition passes: `All` always passes; `OwnerOnly` passes when the entity's `Owner` is that
   connection; `SkipOwner` passes when it is not. With no `Owner`, `OwnerOnly` never passes and
   `SkipOwner` always does. `TeamOnly` never passes until REPL-06 brings teams; withholding is the
   safe direction. `Custom` cannot be registered (REPL-17). A condition-filtered component is
   absent from that client's state. The same check gates chunks, `Spawn` payloads and
   `EventState`s.
7. **The oracle's wire format, version 1** (`WIRE_VERSION` 1). Every message starts with a
   `u8` kind; fields use `BitWriter`; the writer pads to a byte with zeros, and a reader
   refuses more than 7 trailing bits or any set padding bit. `NetEntity` is 32 bits,
   `ComponentNetId` a varuint below the registry's count, ticks `u64`. Lists are strictly
   increasing by NetEntity, and within an entity by ComponentNetId. Kinds 5 to 255 are
   reserved; REPL-04's delta snapshot takes a new kind.

   ```text
   snapshot (Sequenced):
     SnapshotChunk { kind = 1, tick u64,
                     entities: count varuint, [ NetEntity, components: count varuint,
                                                [ ComponentNetId, encode(T) ] ] }
   events (Reliable ordered):
     Hello      { kind = 0, version u16, schema_hash u64, class_table_hash u64,
                  tick_rate u16, server_tick u64 (0 from a client) }          // 29 bytes
     Spawn      { kind = 2, tick u64, NetEntity, NetClass u16, template: bool [+ AssetId u128],
                  components: count varuint, [ ComponentNetId, encode(T) ] }  // full, filtered
     Despawn    { kind = 3, tick u64, NetEntity }
     EventState { kind = 4, tick u64, NetEntity, ComponentNetId, present: bool [+ encode(T)] }
   ```

   - Chunks carry only `stream = snapshot` components. An entity's snapshot state is never
     split: a chunk that lists an entity lists every snapshot component that passes for that
     client, possibly none.
   - The server packs chunks greedily in NetEntity order, up to the smaller of the
     connection's `max_unreliable_bytes()` and the channel's limit, and queues them starting
     at chunk `tick % n`, wrapping, so transport's per-flush packet cap never starves the same
     entities.
   - An entity whose snapshot state does not fit one chunk sends its snapshot components as
     `EventState`s through the view (step 8) instead. A `Spawn` or single component larger
     than the `events` limit is counted in `SendReport::too_big` and logged once per entity.
   - Losing a chunk costs one tick for its entities; the next tick resends them.
   - The spec's `SnapshotMsg` (groups, baselines, owner slot, despawn hints) is the delta format
     REPL-04 introduces under a new kind. This is the full-state subset, recorded with a
     Resolution note.
8. **The per-client view.** For each live client the server keeps the entities whose `Spawn`
   transport accepted, and for each, the bytes last accepted for each event-stream component
   and, while the entity is oversize, each snapshot component. Each `send` diffs it against
   the current filtered state and writes, per client: `Despawn`s; then `Spawn`s in NetEntity
   order (a reused index waits for its `Despawn`); then `EventState`s in (NetEntity,
   ComponentNetId) order, each when the filtered bytes differ from the last accepted ones
   (`present = false` when the component is gone or its condition now fails); then the
   snapshot chunks, for spawned entities only. The view changes only when `Connection::send`
   returns `Ok`; on `WouldBlock` that client's reliable writes stop for the tick and the next
   diff retries them, so nothing is lost or reordered. A `Spawn` records the bytes of every
   component it carries; the next chunk that lists the entity clears its snapshot entries.
   The view is bounded by the world, so it needs no queue or cap. A write of an equal value is
   not a change: the event stream carries every change of value, coalesced per tick and, under
   backpressure, until the client can take it. ECS change ticks are not used, because a write
   made after a send and before the next schedule run carries the tick that send recorded.
9. **Client apply**, in `receive`:
   - **Order.** `events` messages in order, then snapshot chunks in arrival order.
   - **Validate first.** Each message is decoded to the end (erased `skip`) before anything
     in it is applied. Counts never reserve memory and are bounded by the bits left and the
     registry's size. A wrong kind for the channel, an unknown or out-of-order id, a component
     of the wrong stream, an unknown `NetClass`, a `Spawn` of a mapped NetEntity or of an index
     at or above 2^21, an `EventState` or `Despawn` for an unmapped entity, or bad padding is
     `Protocol`.
   - **State ticks.** Each mapped entity has a state tick, set by its `Spawn`. A chunk entry,
     or an `EventState` for a snapshot component, applies only at or after it, and moves it
     (`dropped_stale` otherwise). Event-stream `EventState`s always apply.
   - **`Spawn`.** Spawn an entity; insert `NetId`, `NetReplicate { class, template }` and
     each component; map it; send `NetSpawned`. Template instantiation is REPL-04's; REPL-03
     records the template id and spawns empty, because the full state follows.
   - **`Despawn`.** Despawn the entity, unmap it, send `NetDespawned`.
   - **Chunk entry.** Unknown NetEntity: `dropped_unknown` (the spec's 1 s state buffer is
     REPL-04's). Known: apply each listed component (erased `apply`: insert only when the
     encoding differs), and remove the entity's other replicated `stream = snapshot`
     components. A full state is authoritative about absence for the entities it lists, which
     keeps `OwnerOnly` correct when ownership moves; a lost chunk lists nothing and removes
     nothing.
   - **`EventState`.** `present`: apply; absent: remove.
   - **Hostile input.** Nothing panics. A malformed chunk is dropped (`malformed`) and the
     connection stays. A malformed `events` message makes the client disconnect with
     `ProtocolError` and return `Protocol`, because a lost reliable message cannot heal. A
     mapped entity that the client's own code despawned is unmapped and sends `NetDespawned`.
     The server drops and counts every client message after its `Hello`, never decoding it.
10. **What REPL-03 does not do**, each named for its WP: baselines, deltas, the state ring,
    `Snapshot` and template deltas (REPL-04); RPCs (REPL-05); relevancy and `TeamOnly`
    (REPL-06); budgets and send rate (REPL-07); `ReplicationSink`, ownership commands and
    `Replicated<T>` change events (REPL-08); the replay log (REPL-09); `blob` (REPL-10); stable
    ids (REPL-18).
    - **No setting goes live (D7).** The oracle sends every tick by definition, and REPL-07
      owns the rate. `repl.ring_ticks` and the budgets stay unread.

**Tests.**
- `four_clients_converge_on_loopback`: on clean, zero-latency loopback, after the server's send
  for tick T and each client's next `receive`, `client.state(world) == server.view(world,
  connection)` exactly, every tick of the 300. The spawns, mutations, despawns and `Owner`
  changes include `OwnerOnly` and `SkipOwner` components on both streams.
- `converges_under_loss`: the conditioner with loss, reordering and duplication, then 1 s clean
  with no mutation; then equality for every client.
- `late_joiner_gets_everything`: the joiner's spawns exceed `net.reliable_unacked_cap_kb`, so
  `WouldBlock` occurs and is retried (`SendReport::blocked > 0`).
- `mismatched_schema_is_refused`, and the same for the class table and for `WIRE_VERSION`
  (`ProtocolVersion`).
- `oversize_entity_goes_on_events`: an entity larger than one chunk converges, shrinks back
  into chunks, grows again, and converges each time.
- `absence_is_judged_per_listed_entity`: a dropped chunk removes nothing, and an entity listed
  with none of its components loses them all.
- `same_seed_same_bytes`: two seeded runs send identical bytes per client per tick.
- `owner_change_moves_owner_only_state`: on both streams, the old owner loses the value and the
  new owner gains it.
- `event_stream_removal_and_condition_change_arrive`.
- `tail_entities_are_not_starved`: a world whose full state needs more than
  `MAX_PACKETS_PER_FLUSH` packets converges once mutation stops.
- `stale_state_is_not_applied`: a late chunk, a chunk that overtakes an `EventState`, and an
  index reused after a generation wrap.
- `index_reuse_orders_despawn_before_spawn`, under `WouldBlock`.
- `hello_rules`: a non-`Hello` first message, a second `Hello`, a short `Hello`, a bad
  `tick_rate`, and snapshot chunks before the `Hello`, which are dropped.
- `net_id_is_restored`, and `class_change_respawns`.
- `registry_from_another_world_is_refused` (`WrongWorld`), and
  `unsupported_roles_are_refused`.
- `send_runs_once_per_tick`: two `NetSend`s on one tick send once.
- `quantised_codecs_reencode_identically`: for every fixture, encode∘decode∘encode equals encode
  over 10,000 seeded values.
- `client_decoders_never_panic`, also covering `EventState` with and without `present`, counts
  far beyond the bits left (no large allocation), and the server's handling of random client
  messages before and after a `Hello`.
- `net_entity_ids`: lowest-first allocation, generation bump on reuse, dynamic ids below 2^21.
- `layout_is_checked`, and `plugins_run_in_apps`: a server `App` and a client `App`, each with
  `TransportPlugin` and `ReplicationPlugin` over loopback, step frames until a spawned entity
  appears on the client.
- REPL-01's `plugin_builds_headless` builds each role with a host, and refuses the others.
- In the `registry` tests: the empty registry's two hashes pinned, and
  `finish_is_all_or_nothing`.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`. The plan check
accepts REPL-18.

**Review.**
- Every client's `ReplicatedState` equals the server's view after convergence, under loss, and
  exactly every tick on clean loopback.
- A component whose condition fails for a client never reaches that client on any path:
  chunk, `Spawn` or `EventState`.
- The view records a reliable message as sent only when transport accepted it; nothing is
  lost or reordered by `WouldBlock`.
- The client never applies state older than what it holds for that entity.
- Hostile bytes from either side never panic or allocate from a decoded count, and a client
  cannot change server state.
- The same seed sends the same bytes.
- REPL-03 stays in the tree as the oracle, with its tests.

Resolution (delegated review, 2026-11-02): D1 to D7, the deviation and R1 to R16 as in
`reviews/repl03-expansion-review.md`.

**Carried items.**
- **From REPL-01:** REPL-03 honours `All`, `OwnerOnly` and `SkipOwner` (step 6), declares the
  layout (step 3), writes components directly (step 9), and adds `ApplyReport`, `NetEntityMap`,
  `NetSpawned` and `NetDespawned`. `NetEntity::stable` and `LevelInstanceId` go to REPL-18 (D5).
  `Snapshot` (the spec's canonical type for an encoded state set) is REPL-04's, with the state
  ring; REPL-03's chunks are wire messages, and `ReplicatedState` is its comparable state.
- **From REPL-02:** step 1 says where `finish` runs; `ReplicationPlugin` is `#[non_exhaustive]`
  with a constructor; the `Hello` carries both hashes (step 4); the erased functions send and
  apply. Authored data naming a class by name moves to REPL-04 with templates.
- **REPL-02 PR review notes, folded in:** N1 (`finish` checks both counts, components and
  classes, each at most 65,536, before any `bind`, so it is all-or-nothing); N3 (the empty
  registry's two hashes pinned); N4 (REPL-02's stale "Name `export_schema` here" sentence
  trimmed); N6 (rustdoc on four `RegistryError` variants).

**Built.** As above, in `euc_replication`'s `host`, `wire`, `server`, `client` and `state`
modules and the plugin, with `tests/oracle.rs` (convergence, loss, joins, conditions, ids,
determinism), `tests/handshake.rs` (the `Hello`, hand-made server messages against a real
client, the host and the plugin in apps), `tests/codecs.rs`, and unit tests for the wire format,
the erased functions and the client decoders. Additions the steps do not list:

- `SendReport::waiting` counts entities waiting for a free dynamic index (step 5's "counted").
- `ReplicationServer::set_tick_rate` sets the tick rate its `Hello` announces (the plugin sets it
  from the kernel clock; 60 until then), and `ReplicationServer::dropped_client_messages` and
  `clients` (the connections whose `Hello` passed) report the handshake and step 9's "counts".
- `ReplicationClient::server_tick_rate` reads the server's `Hello`; `server_tick` is `Some` once it
  has passed.
- `ReplicatedState::iter` and `NetEntityMap::iter` list their entries in NetEntity order.
- The erased `remove` returns whether it removed, so `ApplyReport::removed` counts real removals.
- The client keeps the NetEntities of proxies its own code despawned until the server's
  `Despawn`, so the server's later messages for them are ignored rather than refused as
  `Protocol`, and logs a warning for each; when its connection goes, it despawns every proxy and sends `NetDespawned`.
- A `NetReplicate` naming a class the registry does not hold is not replicated, counted in
  `encode_errors` every tick and logged once; an entity that moves to such a class is despawned
  on clients and loses its `NetId`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-a.md` A1; the `u64::MAX` tick overflow it found is REPL-04's and REPL-08's; record `reviews/done-sweep/REPL-03.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### REPL-04 Baselines and deltas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-03, ECS-11, ECS-19 | done |

**Goal.** The server gathers only what changed (ECS-11 changes, ECS-19 removals), keeps each
entity's recent encoded states in a state history shared by all clients, and sends each client
deltas against the newest state that client acknowledged, resending only on loss. Wire version 2:
`SnapshotMsg` replaces the full-state chunk, and a client that lacks a baseline skips the entity
and nacks it. The full-state mode stays in the tree as the oracle. Rulings and reasons:
reviews/repl04-expansion-review.md (R1 to R16).

**Read first.** That review and reviews/repl04-expansion.md; the module spec's What to build
items 4 to 7, "Server tick pipeline", "Data model on the server", "Delta encoding", "Events, RPCs
and ordering", the `Snapshot` and `Baseline` sketch, "Data formats" (SnapshotMsg and its
resolutions), the budgets and invariants 2, 6, 7 and 8; reviews/ecs19-expansion-review.md (R12);
reviews/repl03-expansion-review.md (N1, N8) and repl03-pr290-review.md (N4); `server.rs`,
`client.rs`, `wire.rs`, `state.rs`, `registry.rs`, `host.rs`; ECS `changed_since`,
`advance_change_tick`, `track_removals`, `removals_since`, `has_component`; transport
`Connection::send`, `TransportEvents::acked`/`lost`, `scan_losses` and the `Sequenced` receive path
in `connection.rs`; `NetCodec::encode_delta`/`decode_delta` and the derive's enum delta.

**Change.** `euc_replication`: `wire.rs`, `host.rs`, `server.rs`, `client.rs`, `state.rs`,
`registry.rs`, `plugin.rs`, new `gather.rs` and `history.rs`; tests `deltas.rs`, `bench.rs` and
`alloc.rs` (new), `oracle.rs` and `handshake.rs` (both modes, v2). Docs as listed under Docs.

**API.**

```rust
/// Replication's wire version, sent first in `Hello` and compared for equality.
pub const WIRE_VERSION: u16 = 2;

/// Adds `snapshot` (Unreliable, 2), `events` (Reliable ordered, 3), `rpc_unreliable`
/// (Unreliable, 1) and `blob` (Reliable unordered, 0). `snapshot` was `Sequenced` in v1:
/// replication orders snapshot state by tick itself, so every acked message was delivered.
pub fn replication_channels(b: ChannelLayoutBuilder) -> ChannelLayoutBuilder;

/// How the server sends snapshot state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] #[non_exhaustive]
pub enum SendMode {
    /// Deltas against acked baselines (REPL-04).
    #[default] Delta,
    /// Every spawned entity's whole filtered state every tick: the oracle (REPL-03's behaviour on
    /// the v2 wire). Shares no state with `Delta`'s gather or history.
    FullState,
}

impl ReplicationServer {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self; // defaults
    pub fn with_config(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels,
                       config: &ReplicationConfig) -> Self;
    pub fn set_mode(&mut self, mode: SendMode);
    /// The newest sent tick's encoded state; `None` before the first send.
    pub fn snapshot(&self) -> Option<Snapshot<'_>>;
}

/// One encoded server state for every replicated entity at a tick (snapshot stream, unfiltered):
/// a view into the state history. `decode_into` comes with REPL-09/REPL-10.
pub struct Snapshot<'a> { /* private */ }
impl<'a> Snapshot<'a> {
    pub fn tick(&self) -> u64;
    pub fn entities(&self) -> impl Iterator<Item = NetEntity> + 'a;                 // NetEntity order
    pub fn components(&self, net: NetEntity) -> impl Iterator<Item = EncodedComponent<'a>> + 'a; // id order
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedComponent<'a> { pub id: ComponentNetId, pub bits: u32, pub bytes: &'a [u8] }

// SendReport gains (non_exhaustive, additive): encoded, candidates, deltas, full_states,
//   cache_hits, resyncs, nacks, nacks_dropped.
// ApplyReport gains: deltas, full_states, buffered, buffer_dropped, missing_baseline, nacks_sent.
```

`ReplicationPlugin` builds its server with `with_config`. Nothing else public changes.

**Steps.**

1. **Wire v2** (`wire.rs`; the module doc gives this exactly). Every message starts with its kind,
   then the tick. Kinds are append-only; kind 1 (v1's `SnapshotChunk`) is retired and never
   reused, and the decoder refuses it.

   ```text
   events (Reliable ordered):
     Hello      { kind 0, version u16 = 2, schema_hash u64, class_table_hash u64, tick_rate u16,
                  server_tick u64, ring_ticks u16 (0 from a client) }        // 31 bytes
     Spawn, Despawn, EventState: v1 layouts, kinds 2, 3, 4
   snapshot (Unreliable), server to client:
     SnapshotMsg { kind 5, tick u64,
       owner_slot: len varuint (0..=64), bytes,          // empty until REPL-08
       groups: count varuint,                            // offsets strictly decreasing (oldest first)
         [ baseline: varuint (0 = full state, else T − b in 1..ring_ticks),
           entities: count varuint,
             [ index: varuint (first: the index; then index − previous − 1),
               generation: 10 bits,
               len: varuint (bits of the body that follows),
               body ] ],
       despawn_hints: count varuint (0 until REPL-06), [ NetEntity 32 bits ] }
     full body:  count varuint, [ id-gap varuint (first: the id; then id − previous − 1), encode(T) ]
     delta body: changed mask (1 bit per component present in the baseline state, id order),
                 for each set bit: present bool [ encode_delta(T, base) ],
                 additions bool [ count varuint, [ id-gap varuint, encode(T) ] ]
   snapshot (Unreliable), client to server:
     SnapshotNack { kind 6, tick u64, entities: count varuint (1..=64), [ NetEntity 32, increasing ] }
   ```

   A full-state entity is authoritative about absence for its snapshot-stream components. A delta
   reconstructs the whole state: base, then changes, removals and additions. A NetEntity appears
   at most once per message. The decoder refuses, without panicking and applying nothing from
   the message:
   - an offset of `ring_ticks` or more, or past the tick;
   - groups out of order;
   - indices that overflow 22 bits;
   - a duplicate entity;
   - a body that does not consume exactly `len` bits, or a `len` over the bits left;
   - unknown or out-of-order ids;
   - an event-stream component;
   - an addition already in the base;
   - an owner slot over 64 bytes;
   - counts the bits left cannot hold;
   - set padding.

   An entity whose baseline the client lacks is not malformed: it is skipped by `len`.
2. **Channels and handshake** (`host.rs`, `server.rs`). `snapshot` is `Unreliable`. The server
   keeps its `Hello`'s `MessageId` per client and sends no `SnapshotMsg` until transport acks it.
   It sends its `ring_ticks`. The client refuses a server `ring_ticks` outside 32..=512 as
   `Protocol`, and sizes its history from it.
3. **Gather** (`gather.rs`).
   - At bind (the first send), the gatherer calls `track_removals` for every bound component and
     for `NetReplicate`, `NetId` and `Owner`. Every input to the per-client facts is read through
     both `changed_since` and removal records.
   - Each send:
     1. `now = world.advance_change_tick()`;
     2. `removals_since(last)` once;
     3. `changed_since(id, last)` for each bound component and for `NetReplicate`, `NetId` and
        `Owner`;
     4. `last = now`.

     That settles N1.
   - The removal rules are the ECS-19 note's:
     - a dead entity's `NetReplicate` record is a despawn;
     - a live entity without `NetReplicate` has left replication;
     - any other record clears that component unless `has_component` says it is back, which
       makes it a change;
     - a record for an entity outside the table is ignored.
   - `assign` and the NetId restore run from these records. Entities waiting for a free index
     stay on a waiting list.
   - Changes are `(NetEntity, ComponentNetId)`, sorted and deduplicated, then encoded once. Only
     a different encoding is a change: a same-value write, or a stamp ECS-11's window reports
     twice, is not.
   - On `RemovalsLost`, and on the first send, the gatherer resyncs: it walks the table and
     re-encodes, as REPL-03 does, and emits only the differences from the latest state. It never
     touches baselines or history. Then `last = now`. `SendReport::resyncs` counts it.
   - `Owner` changes and removals recompute the entity's facts.
   - Entities `assign` gives a new NetEntity this tick (a new `NetReplicate`, one that waited for
     an index, a class change) are encoded whole.
4. **State history** (`history.rs`, shared by the server and, in its client form, the client).
   - Per entity it keeps:
     - the latest encoding per component;
     - per-component change records (a removal is a record without payload) whose payloads sit in
       per-tick arenas, reused as ticks leave the `repl.ring_ticks` ring;
     - a floor: the records that left the ring.
   - `state_at(e, b)` is exact for every `b` in the ring, and `None` only for an older `b`.
   - No change allocates once the ring is warm. `memory_bytes()` reports capacity.
   - Event-stream components live in `latest` only.
5. **Per-client baselines** (`server.rs`).
   - Each spawned entity's per-client entry gains `acked: Option<(tick, facts)>`,
     `covered: Option<(tick, facts)>` and a pending flag. `facts` is the client's condition inputs
     for the entity; in REPL-04 that is "owns it".
   - The entity needs sending when:
     - nothing is covered;
     - `latest_tick > covered`;
     - or the facts now differ from `covered`'s.
   - **Send at T:** `covered = (T, facts)`, and an in-flight entry `(MessageId, T, [(NetEntity,
     full, facts)])` is recorded in a reused per-client arena.
   - **`acked(id)`**, read in `receive`: `acked = max(acked, (T, facts))` for each entry still
     spawned.
   - **`lost(id)`, or an in-flight entry older than `ring_ticks`:** for each entry whose `covered`
     tick is T, `covered = acked`, and the entity is queued.
   - **`Despawn` accepted:** the entity's entry and its in-flight membership go.
   - **`SnapshotNack`** (decoded in `receive` once the client's `Hello` has passed; malformed ones
     dropped and counted): for each named entity in the client's view, `acked = covered = None`.
     Its delta in-flight entries are dropped, its full ones kept, and it is queued. At most 64
     entities per client per tick are honoured (`nacks`, `nacks_dropped`).
6. **Selection and encoding.**
   - The candidates are this tick's changed entities the client holds, plus its pending queue.
     They are taken from a per-client round-robin cursor that resumes after the last entity sent,
     until `MAX_PACKETS_PER_FLUSH` messages of at most the connection's unreliable limit are
     queued. The rest stay pending. Selection is one function, which REPL-07 replaces.
   - The encoding is:
     - a delta against `acked` when it exists, is newer than `T − ring_ticks`, and has the same
       facts;
     - full state otherwise.
   - Base and target are filtered by the client's facts.
   - An update that comes out empty is not written, and counts as covered.
   - Encodings are shared through a serialise-once cache, cleared each tick, keyed by (NetEntity,
     baseline tick or full, facts), and held on the tick's change entry, not in a global map.
   - Only the tick's first message carries the owner slot. REPL-04 sends no message when nothing
     needs sending.
   - An entity whose full state does not fit one message keeps REPL-03's `EventState` path and is
     never put in a snapshot.
   - The `Despawn`, `Spawn` and `EventState` path stays REPL-03's whole-view walk until REPL-20.
7. **Erased delta functions** (`registry.rs`). `RegisteredComponent` gains crate-private
   `delta_encode(base: &[u8], target: &[u8], w)` and `delta_decode(base: &[u8], r, out)`. The
   second writes the new state's `encode` into a reused arena. Both decode `T` and use its
   `encode_delta`/`decode_delta`, size buffers by `max_bits`/`max_delta_bits`, and return errors,
   never panic. There is no skip function: validation is the decode.
8. **Client** (`client.rs`).
   - It handles `events` first, then each `SnapshotMsg`. It validates the whole message by
     decoding every entity into a reused per-receive arena, and applies only if the message passes.
   - **History.** The client keeps a history by `NetEntity`, mapped or not: the full state per
     received tick, in arenas, kept for the server's `ring_ticks` behind the newest `SnapshotMsg`
     tick received. It always keeps each entity's newest entry. It stores every decoded update,
     even one older than the entity's applied state.
   - **Apply.** It applies a state only when it is newer than the entity's state tick: it
     inserts a component when its encoding changed and removes the absent ones. It hands the owner
     slot on only from the newest message (REPL-08).
   - **Unmapped entities.** The history of an unmapped NetEntity is the spec's 1 s buffer. It is
     dropped 1 s of server ticks after its newest entry, and at most 1,024 such entities are kept,
     oldest dropped first (`buffered`, `buffer_dropped`). On `Spawn` at Ts, the newest buffered
     state newer than Ts is applied after the spawn's.
   - **`Despawn`** drops the history.
   - **Missing baseline.** The client skips the entity and counts `missing_baseline`. When the
     message is at least as new as the newest received, it adds the entity to this receive's
     `SnapshotNack` (at most 64 entities, at most once per entity every 250 ms, `nacks_sent`).
   - N4 from PR #290: `Spawn` maps before inserting, and despawns on a world error.
9. **The oracle mode.** `SendMode::FullState` sends every spawned entity's full filtered state
   every tick as full-state groups, from REPL-03's full gather. It keeps the chunk rotation's
   fairness through the cursor.
10. **Settings and reports.** `repl.ring_ticks` goes live on the server (`live: true`). The reports
    gain the fields in the API block.

**Tests.**

`delta_round_trip_property`, `history_matches_full_encodes` and
`state_history_memory_at_p6_shape` need crate-private items, so they are in `registry`'s,
`gather`'s and `history`'s unit tests; the rest are in `tests/deltas.rs`:
- `delta_round_trip_property`: for every fixture component, random value pairs and every baseline
  in a ring filled from random histories, `delta_decode(base, delta_encode(base, target)) ==
  encode(target)`; 10,000 cases.
- `history_matches_full_encodes`: random mutations over 3 × `ring_ticks` ticks; for every live
  entity and every `b` in the ring, `state_at(e, b)` equals REPL-03's full gather recorded at `b`,
  including a component whose previous change left the ring.
- `state_history_memory_at_p6_shape`: 60,000 entities with 4 snapshot components of 8 encoded
  bytes, 3,000 component changes a tick over 1,500 entities, 128 ticks: `memory_bytes()` ≤ 24 MB.
- `convergence_under_loss`: the conditioner at 10% and 30% loss with jitter, reordering and
  duplication. Spawns, despawns, index reuse, condition and owner changes, removals and re-adds,
  and oversize transitions all happen during the run. Then 1 s clean:
  `ReplicationClient::state == ReplicationServer::view` for every client.
  `missing_baseline` stays 0. At least 64 seeded cases in CI. The spec's 10,000 per CI run is
  recorded as not met in Implementation status, for the nightly runner.
- `client_states_existed_on_the_server`: in the same runs, every tick, each entity's
  snapshot-stream state on each client equals that client's recorded `view` at the entity's state
  tick.
- `reordering_keeps_baselines`: reordering only, no loss: `missing_baseline` stays 0 and no nack is
  sent.
- `missing_baseline_recovers_by_nack`: a test hook clears one entity's client history. The client
  skips it, parses the rest of the message, nacks, and converges within 2 RTT plus 1 tick.
- `late_loss_notice_converges`: a high-latency profile where `lost` arrives after later sends; the
  run converges, and no entity is sent more than once per loss.
- `static_entities_are_sent_once`: with no loss, one carrier per static entity per client; one
  loss resends it once.
- `a_quiet_tick_encodes_nothing`: after convergence with no mutation, `encoded`, `candidates` and
  snapshot `bytes` are 0.
- `owner_change_across_a_baseline`: ownership moves while a client's baseline predates it. The old
  owner loses `OwnerOnly` values, the new owner gains them, and no non-owner's received bytes ever
  decode to an `OwnerOnly` component.
- `serialise_once_never_crosses_owners`: two clients with one baseline tick, one the owner. Both
  are correct, and `cache_hits` counts only same-facts sharing.
- `baseline_older_than_the_ring_sends_full_state`: a client stalled past `ring_ticks` gets full
  state and converges.
- `removal_burst_resyncs`: `WorldDesc::removal_log_capacity` at 64 and a burst of removals.
  Convergence holds, `resyncs` ≥ 1, and no baseline is dropped by the resync.
- `a_write_after_a_send_is_caught` (N1).
- `state_before_spawn_is_buffered`: full and delta states delivered before their `Spawn` apply
  once it arrives within 1 s, and are dropped after.
- `snapshot_view_matches_the_gather`: `snapshot()` equals the full gather at that tick.
- Decoder hardening: random bytes, bit flips, truncation, `len` over or under its body, offsets out
  of range, groups out of order, duplicate entities, an event-stream component, an addition
  already in the base, kind 1, and an owner slot over 64 bytes. Each is refused without a panic or
  a large allocation, and nothing is applied.
- `hostile_nacks_are_bounded`: random, truncated and oversized nacks, entities outside the view,
  and a flood. Each is counted; at most 64 entities a tick are honoured; no panic.

`tests/oracle.rs`: every test runs in both `SendMode`s, including `four_clients_converge_on_loopback`
(exact equality every tick on clean loopback), `tail_entities_are_not_starved` and
`same_seed_same_bytes`.

`tests/handshake.rs`: a hand-made v1 `Hello` on a v2 layout is refused as `ProtocolVersion { local:
2, remote: 1 }`; a server `ring_ticks` of 31 or 513 is refused; no `SnapshotMsg` reaches a client
before its `Hello` is acked.

`tests/alloc.rs` (its own binary, counting allocator): `steady_send_allocates_nothing`: a warmed
fixture with changes but no spawns or despawns.

`tests/bench.rs`: a smoke run of the fixture in `cargo test`, and `bench_repl_16x60` (16 clients,
2,000 entities, 10% changing a tick, every client holding every entity) as an ignored test through
`euc_verify` budgets.

**Done when.** `cargo test -p euc_replication`; `cargo test -p euc_replication --release --test
bench -- --ignored` with its result in the Built note; `cargo run -p xtask -- ci`.

**Review.**
- No state change is lost when baselines are dropped. A delta is only ever encoded against a state
  the client acknowledged, filtered by the facts recorded with it.
- Change gathering uses `World::changed_since` and removals `World::removals_since` by
  `ComponentId`, resolved per world. `since` is a change tick from `World::advance_change_tick`,
  not a server tick number.
- Wire order does not depend on ECS storage order. The gatherer orders its change list by
  `NetEntity`.
- Owner-only state never reaches another client on any path: delta, full, cache hit.
- A missing baseline never ends in permanent divergence.
- Hostile bytes from either side never panic or allocate from a decoded count.
- A steady send allocates nothing.
- The oracle mode stays, with its tests.
- `repl_schema.json` and `verify/baselines` are unchanged.

**Docs.**
- Module spec:
  - the Implementation status gets "**Done (baselines and deltas, REPL-04, review).**";
  - the Resolution notes below;
  - "Baseline resolution" and the in-flight line as built;
  - the `Snapshot` sketch as in the API block;
  - the Definition of done line from Q1.
- This build spec:
  - REPL-04 at `review` with a Built note;
  - REPL-19 and REPL-20 added;
  - REPL-06's dependency changed to REPL-20;
  - the notes below on REPL-06, -07, -08, -09, -10, -12 and -13.
- The netcode build spec: the NETC-03 note below.
- `replication.settings.ron`: `repl.ring_ticks` gets `live: true`.
- `progress.md`: replication's row.

**From REPL-03** (kept). Its convergence test compares `ReplicationClient::state` under REPL-04 with
`ReplicationServer::view`, and the oracle is `SendMode::FullState`. Templates, deltas against
templates and how authored data spells a class moved to REPL-19.

**Removals (from ECS-19)** (kept as Step 3).

**Built.** In two PRs: the state history, erased delta functions and change-driven gather
(#332), then wire version 2, per-client baselines, selection, the client's history and nacks, and
`SendMode` (this PR). As specified, with these choices:
- An empty delta counts as covered only when nothing newer is in flight (`covered == acked`);
  otherwise it is sent, so a client whose in-flight state later toggled back still ends on the
  newest state.
- An entity that becomes oversize drops its baselines, its in-flight full states included: its
  `EventState`s move the client past them, and an empty delta against one would leave stale
  bulk components on the client (`oversize_drops_a_full_state_in_flight`, which loses the first
  message after the entity fits again).
- On the client, a delta whose baseline is gone is counted as `dropped_stale` when the client
  already holds newer state for the entity, and `dropped_unknown` when it is older than the
  newest server tick heard and the entity is neither mapped nor buffered (its `Despawn`
  overtook it). Only the rest is `missing_baseline`, so reordering and loss leave it at 0.
- The reliable path is still a walk of the whole view, but as one ordered pass over the view
  and the table, skipped while the table's epoch and the view are unchanged. In delta mode the
  `EventState` and oversize checks look only at entities whose snapshot state, event state,
  owner or snapshot limit changed, new ones, and ones a refused write skipped
  (`a_refused_event_write_is_resent`).
- `Snapshot::entities` lists the table's entities born by the tick. `RegisteredComponent` gains
  a third crate-private function, `read_value`, which the client's full-body decode uses.
- `client_states_existed_on_the_server` runs inside `convergence_under_loss` and
  `late_loss_notice_converges`, and skips oversize entities, whose `EventState`s apply one at a
  time (REPL-20). `state_before_spawn_is_buffered`, the owner-slot refusal,
  `no_snapshot_before_the_hello_is_acked` (the client is let in on a `Connected` copy without
  the server's `Hello`, then its acks of the resent one are lost; since TRAN-31 the order is forced
  by the link, and `Session::step` checks the gate at every send in every scene) and `hostile_nacks_are_bounded` are in `tests/handshake.rs`,
  which has the hand-made server and client. The decoder hardening is in `client/tests.rs`
  (including bodies that under- or over-fill their `len`) and `tests/handshake.rs`.
- The client history is not in arenas (R4, Step 8): it is a `BTreeMap` per entity of states by
  tick, each a `Vec` of `(id, bits, Vec<u8>)`. REPL-08 moves it to per-tick arenas before it
  gates client allocations. An entity's states leave the ring when it gets a new one, and the
  buffered (unmapped) entities are kept in order of their newest tick, so a receive's pruning
  costs what it removes (`an_entity_keeps_only_the_ring`, `at_most_1024_entities_are_buffered`).
- `tests/alloc.rs` also reports a steady client receive (R9): 145 allocations per receive, 7.6
  per applied delta (4 clients, 200 entities, 20 changes a tick, 800 receives), mostly the
  decoded states' `Vec`s.
- `convergence_under_loss` runs 64 seeded cases (32 at 10% loss, 32 at 30%) in CI; the spec's
  10,000 per CI run are not met (nightly runner).
- `tests/alloc.rs` runs without libtest's harness: 4 clients, 200 entities, 20 changes a tick,
  400 warm ticks, then 200 counted sends with 0 allocations.
- `cargo test -p euc_replication --release --test bench -- --ignored`: `bench_repl_16x60`
  median 2.4 to 2.6 ms a tick over 15 samples (each the mean of 60 ticks), against the 0.2 ms
  target and 0.4 ms hard limit. Measured in a shared cloud container, whose medians vary about
  30% from run to run (the reviewer measured 3.3 ms there). A first version measured 13.9 ms;
  the ordered view pass and the changed-only `EventState` checks brought it to 2.5 ms.
- Where the time goes (the reviewer's callgrind profile at the first push, timed ticks only):
  `send_client` is 96% of `ReplicationServer::send`. Of that, `send_deltas` is about 62%
  (message writing in `flush_plan` about 27%, the candidate loop's map lookups about 25%,
  `encode_entity` about 10% with about 15 cache hits per encode), and the `EventState` and
  oversize checks about 35%. Gather and history are about 4%, transport about 0.1%. All of it
  is REPL-04's own selection and checks: REPL-21, REPL-20 and REPL-07 take it on, in that order.
- The bench also prints the mean client receive (200 changed entities of 2,000 held): 0.61 ms,
  from 1.07 ms before the prune change above.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): networking code review (module rule 4): met, reviews/repl04a-pr332-review.md:202, reviews/repl04b-pr333-review.md:567 and reviews/done-sweep/batch14-ruling-a.md A1 (a full read of the merged code on main 9a64816a).
- Person check (delegated, Decision Maker, 2026-11-06, recorded 2026-11-21): merging with bench_repl_16x60 over the 0.4 ms hard limit, on the report-not-gate ruling (Q5): met. The gate moved unchanged to REPL-12 (REPL-07's Built note), not "REPL-07 gates it". At 9a64816a it measures 0.663 ms (ci-logs/done-sweep/extra-b14.log:17).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-a.md` A1, marked with REPL-08; both person checks met (delegated); its release bench passed at 9a64816a (`ci-logs/done-sweep/extra-b14.log`:17 to :23, and alone :89 to :103), the parallel run's one failure being REPL-09's assertion (a before-done item there); VER-26 filed; record `reviews/done-sweep/REPL-04.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### REPL-05 RPCs and validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-02 | done |

**Goal.** `#[rpc]` client-to-server and server-to-client calls with server-side validators and rate
limits.

**Tests.** Security tests; robustness tests on RPC decode.

**From REPL-01.** REPL-05 keeps sending, validation, rate limits, `RpcRejectReason`, the function
form of `#[rpc]`, and a refusal of two RPCs with the same `NAME`. It may add a `name = ".."` key
(`name` is reserved). `Rpc` is not sealed, so registration refuses a `ToServer` RPC whose
`MAX_PER_SECOND` is 0 (`reviews/repl01-pr288-review.md`, N1). The rate limit never rests on
`#[rpc]` alone. RPCs register in `ReplicationRegistryBuilder`, sorted by `Rpc::NAME`, and join the
schema hash as a new section under encoding version 2.

**From REPL-08.** When REPL-05 decodes client `events` messages, a server-to-client kind from a client (`Spawn`, `Despawn`, `EventState`, `Ownership`) is a `ProtocolError`.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Every client-to-server RPC has a validator and a rate limit above 0, hand-written `Rpc`
impls included.

**Built.** On the plan ruled in `reviews/repl05-plan-review.md` (Q1 and Q3 as proposed; Q2
amended so protocol errors disconnect and gameplay rejections never do), with its six required
items.
- **Registry.** `register_rpc` (`ToClient`, `Multicast`) and `register_rpc_validated(validator)`
  (`ToServer` only), so every `ToServer` RPC has a validator and a limit above 0, hand-written
  impls included; `DuplicateRpc`, `BadRpcName`, `RpcNeedsValidator`, `RpcValidatorUnused`,
  `RpcWithoutLimit`, `TooManyRpcs` (4,096). Sorted by `NAME`; the id is the index. The RPC
  section joins the schema hash under `SCHEMA_ENCODING` 2, and `export_schema` lists `rpcs`.
- **Wire version 4**, `Rpc` kind 8 `{kind, tick, id u16, [NetEntity], payload}`, at most 1,024
  payload bytes, reliable on `events` and unreliable on `rpc_unreliable`.
- **Sending.** Client `send_rpc` with a local token bucket matching the server's
  (`RpcRateLimited`), written by the new `ReplicationClient::send` in `NetSend`; server
  `send_rpc_to` and `multicast`, written after the tick's `Spawn`s. Queues of 64. Multicast
  relevance is one function, `multicast_relevant`, for REPL-06 to replace.
- **Receiving.** Unknown id, wrong direction, oversize and malformed are recorded, counted and
  disconnect; the rate limit and the validator never disconnect. Accepted RPCs go into the
  `RpcInbox<R>` resource, emptied and refilled by each `receive`, so gameplay reads tick N's RPCs
  on tick N (deviation: a resource, not an ECS event, which would arrive a run later).
  Rejections go into `RpcRejections` and `rpc_stats()` (by reason, by RPC, disconnects). Buckets
  only for the `ToServer` RPCs a connection sent, freed with it. Server kinds from a client
  (REPL-08's note) disconnect it.
- **Function form** of `#[rpc]`: a `PascalCase` struct with the parameters as fields, `Rpc`, and
  `call(self)`.
- **Tests.** `tests/rpc.rs` (11), `tests/registry.rs` (RPC registration, hash, golden),
  `tests/alloc.rs` (20,000 random messages into each decoder through `euc_replication::fuzz`, no
  panic, no allocation over 64 KB), macro unit tests and compile checks. Pins that moved on
  purpose: the empty-registry hashes, the golden schema, and `every_payload_sent_is_pinned`
  (only the server `Hello` changed: version and hashes). `tests/ownership.rs`'s client-claims
  test now expects the disconnect.
- **Review fixes (`reviews/repl05-pr380-review.md`).**
  - R1: the client's bucket refills by its simulation tick (`set_tick`, called by the plugin
    with the kernel's tick), not per `receive`; the server's holds a burst of two seconds' worth
    (`SERVER_BURST_SECONDS`), documented on `Rpc::MAX_PER_SECOND`. Tests:
    `a_client_receiving_every_frame_sends_no_faster` and
    `an_honest_client_at_its_limit_is_never_rate_limited_over_a_jittery_lossy_link` (six seeds,
    0 and 10% loss, 8 ms jitter); the flood test now passes eight of 40.
  - R2: under the plugin, inboxes and `RpcRejections` are emptied only in the first
    `NetReceive` after a `Tick`. Test: `rpcs_reach_each_tick_once_on_a_frame_loop_faster_than_the_tick`
    (240 Hz frames, 60 Hz ticks, both ways).
  - R3: a reliable multicast copy blocked by backpressure waits in that client's queue, in order
    behind its blocked RPCs. Test: `a_reliable_multicast_behind_backpressure_waits_in_order`.
  - Each test was checked against the old behaviour (a server burst of one, a refill per
    `receive`, no hold in the plugin, a dropped multicast copy) and fails on it.
  - N1: at most 16 rejections recorded per connection between emptyings; all counted. N3: the
    `UnknownRpc` doc. N4: a queued message is copied at its exact length. N5 and N6: documented
    on `register_rpc_validated` and `RpcValidator`. N2 is not done: the hand-written test codecs
    declare a loose `MAX_BITS` on purpose to reach the runtime cap, and a derived codec's bound is
    already exact, so the runtime check stays the proof.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-a.md` A3; record `reviews/done-sweep/REPL-05.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### REPL-06 Interest management

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-20 | done |

**Goal.** A spatial grid, relevancy classes, hysteresis and dormancy at 16 clients.

**Tests.** Relevancy unit tests; P3 mission budget rows.

**From REPL-01.** REPL-06 adds `TeamOnly`, a team id at replication's layer or below (gameplay's
`TeamId` is at L4), and `force_relevant` and `wake` on the sealed `ReplicationCommandsExt`.
Relevancy filters REPL-03's per-client view: an entity entering the relevant set gets a `Spawn`,
one leaving gets a `Despawn`, and the oracle comparison filters `ReplicationServer::view` by the
same verdicts.

**From REPL-04.** Dormancy never hides an entity that needs sending (nothing covered, or
`latest_tick > covered`). `TeamOnly` adds "same team" to the per-client facts a baseline records
(REPL-04 records "owns it"); a change of facts sends full state. Every input to the per-client
facts, the team input included, is read through both `changed_since` and removal records.

**From REPL-20.** The per-tick send caches key on "owns it" alone: each `Spawn` message per
(entity, owned) and each filtered `StateBuf` per (entity, owns). When `TeamOnly` adds "same team"
to the facts, both caches key on the full facts value, or two clients with different teams share
one message.

**From the REPL-20 review (N1).** The `TooBig`, `Failed` and encode-error retries on the reliable
path have no tests, because nothing can inject a send failure. Relevancy sends `Spawn`s and
`Despawn`s through the same path, so this WP adds a test-only send-fault hook and tests each
retry.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy hook ready for anti-cheat's visibility rules (REPL-14).

**Built.** On the plan ruled in `reviews/repl06-plan-review.md` (R1 to R10, Q4 overruled: a
policy's `Drop` acts at once). The module spec's Implementation status has the whole; in short:
- `RelevancyMode::Spatial` is the default and withholds an entity that is not global, owned (when
  its class is owner-always), forced or placed in range. The shared test `Session`, the netcode
  plugin tests and `euc_gameplay_net`'s harness set `Everyone`, until GAME-41 gives the pawn its
  inputs. From GAME-41 (done): `euc_gameplay_net`'s harness now runs in spatial mode,
  fed by `gameplay_net.publish_interest`.
- `NetOrigin(WorldPos)` places an entity; `set_view` or the `NetViews` resource (which wins under
  the plugin) places a client. A 2D grid of 128 m columns, no hashing, behind a crate-private
  `CellIndex` seam shaped like `cell_membership` (one batched query, members listed once per
  cell), so WPART-17 replaces the grid and not the pass.
- Enter at `r`, stay to `repl.relevancy_hysteresis × r`, then `repl.despawn_grace_s` (as
  `ceil(s × tick_hz)` ticks) before leaving; both settings are live. Squared distances, `≤` at both
  edges, NetEntity order.
- Policies: new candidates are judged by every policy the tick they enter, the rest on each
  policy's cadence offset by connection; `Drop` acts at once; `Scale` is kept (counted as `Keep`
  until REPL-07). `force_relevant` skips policies and distance, by design (kill cams, spectating a
  killer), as do global and owner-always entities.
- The reliable path's spawn and despawn lists check relevance (R3); the oracle `view()` filters by
  the relevant set, computed apart from `spawned`, so a lost `Spawn` fails `check_all` (R4, and
  REPL-20's N2).
- `NetTeam(u16)`: facts are a bitset (owns, same team), every per-tick cache keys on the whole
  value, `None` never matches.
- Dormancy is state and stats only (`is_dormant`, `wake`), the class value always wins, and
  `repl.dormancy_s` stays not live.
- The `test-faults` feature's send-fault hook closes REPL-20's N1: tests inject `Blocked`,
  `TooBig`, `Failed` and a swallowed send per connection and message kind. It found that an
  `EventState` or `Ownership` send transport failed was never retried; both are now.
- **Measured.** `bench_repl_relevancy_16x60` (mixed radii over 1 km², reported, no gate row):
  1.0 ms a tick median, 357 relevant per client. `measure_relevancy_64x10k` (the pass alone, 64
  clients, 10,000 entities over 11 km × 11 km, for REPL-13): 7.1 µs per client per tick, 0.46 ms
  a tick, 327 grid visits and 20 relevant per client. `bench_repl_16x60` unchanged at 0.6 ms.
- From the REPL-05 recheck: a client that sends an RPC before any `set_tick` warns once.
- From the PR review (`reviews/repl06-pr381-review.md`, R1): every send path (full states,
  deltas and resends, `EventState`s, `Ownership`, multicast) requires spawned **and** relevant,
  so a client that withholds acks to hold a `Despawn` back gets nothing more about the entity; an
  entity back in view before its `Despawn` went is marked dirty and starts over in full. Tests:
  `nothing_about_a_dropped_entity_reaches_a_client_holding_back_its_despawn` (both send modes),
  `nothing_about_an_entity_past_its_grace_reaches_a_client_holding_back_its_despawn`,
  `a_multicast_about_an_entity_out_of_view_is_not_delivered`; all three fail on the previous
  head, and the first also on a return without the full resend. Docs for N1 to N3 (late
  policies, `set_view` entries, force expiry).
- **Allocation.** A spatial send with moving views allocates nothing once warm
  (`tests/alloc.rs`); a tick with entities entering and leaving does, in the spawn and despawn
  path, which is not gated here (REPL-23).
- Tests: `tests/relevancy.rs` (15), mutation-checked for the team cache keyed on owns only, new
  candidates judged only on the policy's cadence, and an `EventState` failure not retried.

Still open:
- Person check (delegated, Decision Maker, 2026-11-09): networking review (module rule 4): met, `reviews/repl06-pr381-review.md`:86 and :92 (recheck at 544802df).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A6, with its networking person check recorded; record `reviews/done-sweep/REPL-06.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### REPL-07 Priorities and the bandwidth budgeter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06 | done |

**Goal.** Priority accumulation and a per-client budget (≤ 24 KB/s average downstream on the slice).

**Tests.** Fairness property test; bandwidth goldens.

**From REPL-04.** The accumulator replaces REPL-04's round-robin selection function. It resets when
a send is acked, or is restored on loss, not zeroed on send, because REPL-04 resends only on
loss. REPL-07 may give near pawns resend-until-acked (REPL-08's rule for owned entities, capped at 8 per client per tick in REPL-08; the accumulator replaces the cap). Done
when gains: `bench_repl_16x60` passes its 0.4 ms hard limit at P3b, measured on REPL-04's
fixture (every client holding every entity, so relevancy does not count toward it), with the
target (0.2 ms) reported. The accumulator reads REPL-21's records in O(1) per candidate, and
the budget limits what is written, not only what is sent. If the gate cannot be met, the WP
stops and brings the profile to review: the gate does not move to a later milestone without a
ruling.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** No entity starves indefinitely.

**From REPL-24.** Budgets never drop an owned entity's entry to its owner.

**From REPL-06.** Policies run before priority, and the pass already computes, per candidate,
`distance_m`, `in_view` and the `Scale` verdict, and per entity whether it is dormant
(`is_dormant`). REPL-06 keeps only membership: REPL-07 stores what the accumulator needs (the
verdict's scale is treated as `Keep` until then), and gives dormancy its bandwidth effect. For
headroom: `bench_repl_relevancy_16x60` (357 relevant per client) takes about 1.0 ms a tick against
the 0.4 ms gate, which is measured on REPL-04's fixture and does not move.

**From REPL-20.** At REPL-20 `bench_repl_16x60` measured a 0.6 ms median, and gather (0.10 ms)
and the reliable checks (0.20 ms) sit outside the accumulator and the budget. If the 0.4 ms gate
needs more than REPL-07's levers, the first extra lever is the shared event-stream diff in
REPL-20's Goal, which REPL-20 did not build: compute each changed entity's event-stream diff once
per facts value per tick, so per client only the filter and the record update remain.
A bench of spawn and despawn churn (REPL-20 review N5) belongs with this WP's bandwidth goldens:
REPL-20's bench changes state and not membership, so nothing measures the reliable path under
churn.

**Built.** One PR, on the plan ruled in `reviews/repl07-plan-review.md` (R1 to R8), with the gate
miss ruled in its appendix. Profile: `reviews/repl07-gate-profile.md`.
- **Gate missed:** `bench_repl_16x60` 0.59 to 0.64 ms (mean of the timed ticks, after option A,
  measured; median 0.0006 s) against the 0.4 ms hard limit and 0.2 ms target, at the default
  64/128 KB/s, saturated (1,618 deferred a tick, 64.0 KB/s a client). Unbudgeted
  (`bench_repl_16x60_unbudgeted`) 0.64 ms; CPU per KB/s of budget about 0. Profile in
  `reviews/repl07-gate-profile.md`, ruled in `reviews/repl07-plan-review.md` (appendix). The gate
  moves unchanged to REPL-12. A `verify/baselines` ceiling row was not added (the appendix's
  person check).
- **The split, per tick, of the gated run** (release, this container, timers since removed):
  receive and acks 40 µs; gather 62 µs; relevancy 6 µs; `ent_prio` 6 µs; per client, the
  reliable steps (despawns, spawns, ownership, event states) 55 µs in all, building candidates 55
  µs, judging 3,500 candidates 106 µs (about 30 ns each after option A; 50 ns before), selection
  and writing 1,884 entities 252 µs. Per candidate, building and judging cost about 45 ns.
  Written entities cost about 20 ns more each (3,046 unbudgeted against 1,884, for 0.01 ms).
- **The priority** is REPL-04's accumulator evaluated lazily: `age = tick − covered` (falling
  back to `acked` on loss, or birth), times a `u8` log-quantised weight read through a fixed
  256-entry table, boosted by `repl.change_boost` only when the newest change is this tick. Keys
  are integers, ties by index (`priority.rs`).
- **The weight** is class `base_priority` × the highest component `priority` × `clamp(1 − d/r,
  0.05, 1)²` × 2 in view × the policy `Scale`. The relevancy pass computes it beside each relevant
  entity. Global, owned and forced entities get the class and component part only; an entity in
  grace gets the distance floor, as does `Everyone` mode (class part only).
- **Option A** (the appendix): each held record caches its relevant weight, 0 meaning not
  relevant, with the low byte of a relevancy epoch that changes only when a pass changes the
  relevant set or a weight. This is 2 bytes per held record beside the `spawned` dense slots (R4
  preferred 1; the epoch byte replaces a binary search over the relevant set). Birth and the
  newest change tick live in the server-wide per-entity entry beside the component priority, so
  judging reads no history. Records at the P6 shape are 23.4 bytes per entity (28.1 MB).
- **Selection** (`priority::select`): owned entities first, written even in debt and counted
  (`owned_in_debt`); then due entities, those whose age reached `tick_rate / min_hz`, most
  ticks past its deadline first (earliest deadline first); then the top `k` by priority. The first entry that does not fit ends the walk, so a lower
  priority never overtakes a higher one. Due entries held back count as `deadline_misses`.
  `max_hz` skips an entity sent under `tick_rate / max_hz` ago; it waits in the queue.
- **The backlog.** What the budget holds back goes into a per-client backlog sorted by `(base
  tick, NetEntity)`, a total order with the oldest first. This tick's changes join it unjudged.
  A send judges the queue, resends and owned entities, then only the backlog's head
  (`priority::scan_held`): every due entry, then entries until `largest weight × age` cannot beat
  the `k`-th best priority. One that can only tie it waits, so held ties go oldest first, the R3
  amendment the appendix accepted. A changed held entity the scan did not reach is judged if,
  boosted, it could make the cut. Arrivals are counting-sorted and merged in runs. Before the
  backlog, re-judging every held entity cost 1.3 to 1.4 ms.
- **The budget** (R1): a per-client bucket refilled at the lower of `repl.budget_kbps_avg` and
  transport's `available_bandwidth()`, holding one send's worth of `repl.budget_kbps_peak`.
  Transport is told the peak once (`set_send_budget`). `Despawn`, `Spawn`, `Ownership`,
  `EventState` and RPC bytes are charged and never deferred, into debt floored at a second of
  the peak. The snapshot path spends only what is positive, and the budget limits what is
  encoded, not only what is sent.
- **Levers 2 and 3.** The reliable step merges its sorted inputs instead of re-sorting them. It
  skips a snapshot-only change when the client holds the entity as fitting and a facts-free bound
  on its body (24 bits of id gap plus the value per snapshot component) fits the client's limit
  (`reliable_skipped`). It went from about 0.20 ms to 0.05 ms. Lever 4, the shared event-stream
  diff, cannot help this fixture (no event-stream changes) and was not built.
- **Owned turns** (REPL-24's cap of 8 owned entries a send). Changed owned entities are judged
  first, so when they alone fill the cap, an unchanged one that missed the last send still goes,
  the next in turn; otherwise an unchanged weapon waited forever behind ten moving projectiles
  (`owned_projectiles_never_starve` in `euc_gameplay_net`, caught by the full CI run).
  The bound (PR review): with I unchanged owned entities, each is resent within 2·I ticks, and
  at most one goes past the cap a send. Owned bytes written below the budget's debt floor go
  uncharged, as owned writes in debt always did, so sustained owned overload can exceed the
  average rate; `owned_in_debt` shows it. Tested by `idle_owned_entities_take_turns_behind_a_full_cap`
  (`tests/ownership.rs`), which fails without the rule. `owned_resends_deferred` counts both
  unchanged owned entities that waited their turn and owned writes past the resend list's cap.
- **Deviation from the appendix:** `ent_prio` still runs per changed entity each tick, O(changes)
  and about 6 µs on the gated bench, shared by every client, because each entry carries lever 3's
  per-change body bound as well as the component priority. Accepted in the PR review.
- **Stats** (R7): `SendReport` gains `budget_bytes`, `budget_deferred`, `deadline_misses`,
  `max_age_ticks`, `owned_in_debt` and `reliable_skipped`. `ClientReplicationStats` fills
  `mean_staleness_ms`, `budget_saturation`, `bytes_per_s` and `sent_entities_per_s`.
- **Settings** (R8): `repl.budget_kbps_avg`, `repl.budget_kbps_peak` and `repl.change_boost` are
  live, with their help saying what the boost means and the transport clamp.
  `repl.budget_upstream_kbps` stays not live.
- **Dormancy (N4).** An unchanged entity is never a candidate, which is dormancy's bandwidth
  effect. `is_dormant` stays a stat until REPL-13's dormancy at scale.
- **Tests.**
  - `no_entity_starves_over_100k_schedules`: the send's own backlog, scan and selection over
    100,000 seeded schedules (up to 16 entities, random weights, sizes, deadlines, change rates,
    boost and `k`, 7.8 million deferrals). With the budget covering the sum of the minimum rates
    plus one largest entity a tick, nothing lacks a change for more than its deadline and one
    tick. A failure prints its seed. The extra tick is needed: a change can land just after a
    send, and 38 schedules in 100,000 are one tick past a bound with no grace.
  - `bandwidth_golden` (`tests/golden/bandwidth.txt`, `EUC_BLESS=1`): 8 clients over 400 m ×
    400 m, 900 props and 100 moving pawns, 300 changes a tick, saturated. It pins every
    client's snapshot and event bytes a send and the entities sent over 120 ticks, and runs the
    scene twice in-process, which must match. (The determinism double run in `xtask ci` covers
    `euc_ecs` only.) Staleness, as age where a send is needed: props p99 58, max 59 ticks; pawns
    p99 2, max 2; pawns within 100 m p99 1, max 2. So the spec's "≤ 1 send interval, 2 hard" row
    holds without a near-pawn tier, and the 1 s hard row holds. The "≤ 500 ms p99" target is
    missed for far props in this saturated scene.
  - `a_held_entity_that_leaves_is_never_written_and_leaves_the_backlog` (R5).
  - `a_saturated_budgeted_send_with_moving_views_allocates_nothing` (R6), warmed 2,000 sends: the
    backlog's buffers peak late, and none grows over 3,000 more.
  - Unit tests on the weight table, order, selection, the budget and its debt.
  - Every payload pin is unchanged; the delta-mode ones were re-pinned earlier in this WP, when
    the round robin went (`tests/deltas.rs`).
- **Benches**, reported beside the gate:
  - `bench_repl_16x60_unbudgeted` 0.64 ms, with 104.2 KB/s a client and client receive 0.50 ms
    (0.25 ms budgeted).
  - `bench_repl_churn_16x60` (N2: 10 spawns and 10 despawns a tick beside the 200 changes) 1.18
    to 1.22 ms, the reliable steps 0.22 ms of it (18%).
  - `bench_repl_relevancy_16x60` 1.3 ms against main's 1.2 ms on the same container (+8%).
  - `measure_relevancy_64x10k` 8.7 to 9.1 µs per client against main's 7.9 µs (+10 to 16%),
    the weight computed in the pass.
- **Not done here.** A near-pawn tier was not needed. Bucketed priorities (option B) and
  parallel sends (D) are REPL-13's and REPL-12's.
- Person check (delegated, Decision Maker, 2026-11-22): met by `reviews/repl07-pr385-review.md` (approve; person checks of 2026-11-09) and `reviews/done-sweep/batch19-ruling-a.md` A6. From the plan review: design approved with R1 to R8; the gate miss was accepted on condition that option A lands and is re-measured, and that the four records are made, which this PR did.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A6, with its person check met (delegated); record `reviews/done-sweep/REPL-07.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### REPL-08 Ownership and the owner slot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | done |

**Goal.** The server changes ownership at a stamped tick, the client knows what it owns and from
when, owned entities resend until acked, the owner slot carries netcode's report both ways, and a
client can ask for full state. Wire version 3. Rulings: `reviews/repl08-expansion-review.md`.

**Steps.**
1. **`set_owner`** (`src/commands.rs`) on the sealed `ReplicationCommandsExt`, for `Commands` and
   `World`. `at_tick: None` writes `Owner` at the sync point and removes a pending change;
   `Some(t)` inserts the server-only immutable `OwnerChange { owner, at_tick }`, which a later
   call replaces. The server core's `receive` applies it in `NetReceive` of the first tick ≥ `t`,
   before that tick's simulation, so the tick's inputs and its snapshot both use the new owner.
   A `t` the server can no longer meet applies next tick. Pending changes are read through
   `OwnerChange`'s change stamps and removals into a schedule by tick.
2. **Wire version 3.** `Spawn` gains `owned: bool` after the template. `Ownership { kind 7, tick
   u64, NetEntity 32, owned: bool, at_tick u64 }`, server to client, carries the effective tick
   (`at_tick ≥ tick`, else malformed). It goes from the tick's owner changes and the schedule to
   the old and new owner when they hold the entity, as soon as a change is scheduled, retried
   through the dirty queue on `WouldBlock`; a pending change for a just-spawned entity follows its
   `Spawn` in the same tick. A v2 `Hello` is refused.
3. **Client ownership.** The proxy gets `Owner(c)`, `c` being the client endpoint's own id for
   its server connection, at the first server tick heard ≥ `at_tick`, and loses it the same way.
   `NetOwnership { entity, net, owned, at_tick }` fires on receipt (and on a `Spawn` with the owned
   bit). `ReplicationClient::ownership(net)` gives the current and pending state. Replication owns
   `Owner` on proxies: client writes are restored (`owner_restored`). An `Ownership` whose
   `at_tick` is at or before the newest server tick heard counts `ownership_late`.
4. **Resend until acked.** An owned entity is a candidate every tick while `covered != acked`,
   each send setting `covered` back to `acked`, for at most 8 owned entities per client per tick
   (`owned_resends_deferred` counts the rest, which resend on loss). REPL-07 replaces the cap.
5. **The owner slot.** `ReplicationServer::set_owner_slot(conn, &[u8])` (at most 64 bytes, else
   `Protocol`) goes in that client's first `SnapshotMsg` of the next send, then clears; with
   nothing else to send, an empty `SnapshotMsg` carries it. `ReplicationClient::take_owner_slot()
   -> Option<(u64, &[u8])>` gives the newest slot received since the last take, only when its tick
   is newer than any handed over (`owner_slots`). Server `tests/alloc.rs` stays at 0 with it set.
6. **`ReplicationClient::request_full_state(&[NetEntity])`** queues entities for the next
   `receive`'s `SnapshotNack`, before the missing-baseline nacks, under the same cap and throttle.

**Tests.**
- `vehicle_entry_transfers_ownership` (`tests/ownership.rs`): a pawn owned by client 1 and a
  generic prop with an `OwnerOnly` and a `SkipOwner` component. `set_owner(prop, Some(c1),
  Some(t))`: a `Tick` system on the server sees `Owner(c1)` at tick `t` and not at `t − 1`;
  snapshot `t` is the first with owner-only data for client 1 and is full state; client 1 gets
  `NetOwnership` before `t` (`ownership_late` 0 on a clean link) and `Owner` from `t`; client 2
  sees only the `SkipOwner` change. Exit with `None` at `t2`. Clean and at 10% loss with jitter,
  `check_all` every tick.
- `late_scheduled_change_applies_next_tick`, `scheduled_owner_can_be_replaced_and_cancelled`,
  `direct_owner_writes_still_work`, `client_owner_writes_are_restored`.
- `owned_entities_resend_until_acked` (blackout: owned resent next tick, unowned after loss
  detection) and `owned_resends_are_capped` (12 owned entities: 8 resent, 4 deferred).
- `owner_slot_round_trips`: set every tick, handed over once per newer tick, survives reordering,
  empty `SnapshotMsg` when nothing else changes, none before the `Hello` is acked, 65 bytes
  refused.
- `request_full_state_sends_full_states`.
- `client_cannot_claim_ownership`: hand-made kinds 7, 2 and 4 on `events` and a kind 5 with a slot
  on `snapshot` from a client change no `Owner`, facts or view, are counted, and do not disconnect.
- Hostile: malformed `Ownership` (`at_tick < tick`, length, padding) is a protocol error; one for
  an unknown or gone entity is counted; `ProtocolVersion { local: 3, remote: 2 }`; decoder seeds
  and the never-panic fuzz cover kind 7 and the `Spawn` bit.
- Every REPL-03 and REPL-04 test, in both modes.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Authority changes only on the server, at the stamped tick, before that tick's
simulation. No client message changes ownership. The wire matches the signed-off v3 layout.

**Docs.** Module spec Implementation status and a Resolution note for wire v3 (layout above);
progress.md; NETC-03's From REPL-08 note.

**Built.** As specified, in `euc_replication`'s `commands` (new), `wire`, `server`, `client`,
`ids` and `state` modules, with `tests/ownership.rs` (new). These choices:
- A scheduled change takes effect at `max(at_tick, tick)` of the `receive` that first reads it,
  so a tick already past applies on the next tick the server runs, and the `Ownership` carries
  that tick. A replacement or cancellation (removing `OwnerChange`, or `set_owner` with
  `at_tick: None`) tells the client whose pending change it withdrew, with `owned: false`.
- `OwnerChange` holds a `u64`, which reflection cannot hold yet, so it is not `Reflect` and is
  registered by name (`euc_replication::OwnerChange`); it never goes on the wire.
- Owned resend: a resent entity's empty delta is never skipped as covered, and an owned send
  puts `covered` back to `acked`. An ack newer than `covered` raises `covered` to it, so a facts
  change compares against the state the client really holds (convergence at 30% loss found it).
- The client drops a snapshot state for an unmapped entity older than the newest `events` tick
  (the `Hello`'s included), since no `Spawn` can still come for it, instead of buffering it.
- Client messages of kinds 7, 2 and 4 on `events`, and anything but a nack on `snapshot`, are
  counted in `dropped_client_messages`; none disconnects.
- The server announces a scheduled change, then sends it again as it applies; the client ignores
  an `Ownership` equal to its pending or applied state (no event, no count), so each switch fires
  one `NetOwnership` (#334 review, M1).
- `tests/common` gains `Session::simulate`, which runs each world's `Tick` schedule per step, so
  a server system sees the owner a tick's simulation sees and client events flip.
- Server `tests/alloc.rs` stays at 0 with 12 owned entities and every client's slot set every
  tick; the client receive is still reported (144 allocations), for REPL-23 to gate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-a.md` A2, marked with REPL-04; N1 (`owner_due`) noted in REPL-23; record `reviews/done-sweep/REPL-08.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### REPL-09 Replay log

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | done |

**Goal.** The server records the replicated stream to a log that plays back as a spectator client.
Planned in `reviews/repl09-plan.md` and ruled in `reviews/repl09-plan-review.md` (go, with C1 to
C14).

**Tests.** Replay golden.

**From REPL-04.** `ReplicationServer::snapshot()` gives the newest tick only; this WP adds
`Snapshot::decode_into` and any view of other ticks it needs.
Resolution (delegated review, 2026-11-13): REPL-09 records inside `ReplicationServer` (`record_tick`) in the live wire format and does not add `Snapshot::decode_into`; REPL-10 adds a view of other ticks if join in progress needs one (`reviews/repl09-plan-review.md`).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Log format versioned.

**Built.**
- **The recorder** (`server/record.rs`). `start_replay(desc, out)`, `replay_status()` and
  `finish_replay()` on `ReplicationServer`; `send` appends each tick in `SendMode::Delta`. The
  log is the live wire stream (version 4) of a viewer that owns nothing, has no team and sees
  every entity: `Spawn`, `Despawn`, `EventState`, snapshot chunks and multicast RPCs. A chunk
  (10 s by default) starts with a keyframe; between keyframes a changed entity is a delta
  against its last recorded tick while the ring holds it. Recording changes no client's bytes
  and does not depend on the clients or the network.
- **The container** (`replay/container.rs`), format version 1: a header with the format and wire
  versions, both registry hashes and an opaque `replay_id`; self-delimiting chunks of zstd
  blocks (level 3, through `euc_compress`); a trailing index. The tick thread only encodes and
  allocates nothing once warm; a writer thread compresses and writes; a full queue or a write
  error stops the recording and is reported once, and the tick never waits
  (`WhenBehind::Stop`).
- **The reader** (`replay/mod.rs`). `ReplayReader::open`, `step_into` and `seek` drive a
  `ReplicationClient` through its own apply path (`playback_*`); another format version, wire
  version or registry is refused; a file with no index is scanned and plays its complete
  chunks (`recovered`). Every count and length has a named cap checked before allocation.
- **Privacy** (C3). `ReplayDesc::exclude` and `public`, by name; `start_replay` refuses with
  `ReplayPrivacy(names)` while a public component or multicast RPC has a name with a word of
  `PERSONAL_WORDS`, which starts with `euc_telemetry`'s `PII_NAMES` (each list's doc names the
  other).
- **The plugin and the setting.** `repl.replay.enabled` is `live` and `restart`. The server
  plugin records only with the setting on and a `ReplayRequest` resource inserted by the host; on
  without a sink it logs once. `NetRole::ReplayPlayback` is still refused (REPL-27).
- **The full-information rule** (C2) is in the replication spec's Replay log section and the
  anti-cheat spec; its points 3 and 4 stay Open. The per-player-view need is noted, undecided,
  under ACHT-08.
- **Budget** (C12). `bench_replay_append`, 150 pawns whose position, facing and velocity change
  every tick and 200 other entities with 100 changes a tick, keyframe every 10 s, release build,
  recording in `WhenBehind::Stop` (a live server's mode, in which the tick cannot wait for the
  writer): mean 0.08 ms a tick (target 0.1 ms); worst tick 0.09 ms taking each tick's least
  over three runs of the same session (hard limit 0.3 ms); keyframe ticks 0.06 to 0.08 ms, so
  no "spread the keyframe" WP is filed. The bench prints each run's own worst tick and how many
  of its ticks were over 0.3 ms: 0.10 to 0.18 ms and none over in the runs recorded here. Stray
  slow ticks on a shared machine do not repeat at the same tick, which is why the gate takes
  the least of three. The writer thread compresses for about 1 ms per second of session.
  - **Corrected after merge (2026-11-13): the mean is met on the build machine and missed on a
    second one.** The figures above are the build machine's first runs at `72b0b1c4`. The
    dashboard thread ran the bench at the merge commit `866c521c` on its own 4-core cloud
    machine and the mean assert failed in all three runs: 0.107, 0.108 and 0.135 ms. A follow-up
    took what could be had without changing the codec (the derive quantises a ranged float once
    for its test and its write; `write_delta_body` pairs base and target in one walk;
    `quantize_f32` rounds without a library call; bytes identical, goldens untouched). Measured
    at `fa5b9cfd`:

    | Machine | Mean, before (`866c521c`) | Mean, after (`fa5b9cfd`) | After, each tick at its least of three runs |
    |---|---|---|---|
    | Build machine | 0.084 to 0.097 ms | 0.075 to 0.090 ms | 0.072 to 0.076 ms |
    | Dashboard thread's machine | 0.107, 0.108, 0.135 ms | 0.131, 0.111, 0.110 ms | 0.087 to 0.089 ms |

    So the 0.1 ms target is met on the build machine with little margin and is still missed by
    the plain mean on the second machine, where the change is within noise; with the
    scheduler's stray ticks left out that machine is at 0.088 ms. The hard limit holds on both
    (least-of-three worst tick 0.09 to 0.16 ms). Interleaved runs on the build machine put the
    follow-up's gain at about 6%. About 70% of the tick is the shared delta codec decoding both
    encodings and quantising them again; TRAN-22 (bitwise deltas, on the P3b → P4 gate) is the
    fix for margin, with 0.06 ms on both machines in its Done when. Raw output:
    `dashboard/capture/raw-p3b/REPL-09/bench.txt` and `bench-after.txt`.
  - **Hosts (2026-11-14).** The dashboard thread's machine is a cloud container whose host can
    change at a restart. The runs above at `866c521c` and `fa5b9cfd` were on a 4-core Intel Xeon
    @ 2.10 GHz host. After TRAN-22 the mean was missed on that host (0.1144 ms in one of three
    runs, tree `3c287cf1`) and met on the 4-core Intel Xeon @ 2.30 GHz host it later moved to
    (0.046 ms at `c1e858fb`; 0.066 to 0.073 ms before TRAN-22 at `6a280e64`). So the target is
    missed on a 2.10 GHz host and met on a 2.30 GHz host; it is not plainly met. TRAN-23 asks
    for a ruling on how a host's figure is judged (TRAN-22's Built note,
    `dashboard/capture/raw-p3b/TRAN-22/bench.txt`). Its ruling (2026-11-19) judges a cloud
    host's figure by margin, with noise able to make a run inconclusive but never a pass; that
    failure was contention, and at main `01a1485b` two different 2.10 GHz hosts measured 0.055
    to 0.060 ms and 0.066 to 0.076 ms, three passes each (the transport build spec's TRAN-23
    note).
  - **The bench is `#[ignore]`.** Only the perf gate runs it, so a regression does not show in
    `xtask ci`.
  - **Why this fixture is the gated one.** Its pawn changes a 19-byte `Motion` and a `Pose`
    every tick at 60 Hz. The engine's real pawn (`euc_gameplay_net`'s `NetPawn`: position
    3 × 21 bits, yaw 16 bits, velocity 3 × 16 bits, a mode and three bools) is about 17 bytes a
    tick, 17 to 22 with aim and weapon changes; its large components are configuration that
    costs bytes in keyframes, and its `OwnerOnly` ones are never recorded. The spec's model is
    150 pawns at 30 Hz effective, so the fixture is conservative against it.
  - **Cost scales with the bytes that change.** `bench_replay_append_heavy` (reported, not
    gated) adds a `Bulk0` to every pawn with a fresh random 64-bit field every tick, about 16
    more changing bytes a pawn, incompressible and unlike gameplay state: the mean rises from
    0.08 to 0.14 ms.
- **File size** (a measurement, not a gate). The bench scene, which is the spec's model sent at
  60 Hz: 66.0 KB a player-minute compressed (80.3 KB raw), 165 KB/s, 290 MB for 30 minutes at
  150 players, inside the spec's 150 to 300 MB at its top; keyframes are 1% of the records. The
  16-client soak scene (`measure_replay_16x60`: 2,000 entities, 200 random position changes a
  tick) gives 318.3 KB a player-minute (440.2 raw): that is 12.5 random, poorly compressible
  changes a player a tick, 5.4 times the spec's model (about 2.3), so it predicts nothing about
  a 150-player match and no 150-player figure is drawn from it. Whether real matches churn more
  than the model is measured at P6 (noted under REPL-13).
- **Hostile files.** Memory is bounded by the caps. CPU is bounded only by the decompressed
  size, so a small file of highly compressible blocks can cost seconds of decompression;
  REPL-28's fuzz target tracks time per input.
- **Tests.** `tests/replay.rs` (20), `tests/replay_alloc.rs` (1, its own binary so the engine
  allocator counts the tick thread alone), `damaged_replay_files_allocate_no_more_than_a_block_and_a_message`
  in `tests/alloc.rs`, `the_plugin_records_only_with_the_setting_on_and_a_sink` in
  `tests/handshake.rs`, the unit tests of the name check, and the bench's smoke test. Golden:
  `tests/golden/replay.txt`. Eleven mutations each fail a named test (the PR's table; log in
  `ci-logs/repl09-mutations.log`).

Still open:
- **Fixed in the done sweep** (`reviews/done-sweep/batch15-ruling-a.md` A4):
  - H1 (rule 11): `tests/bench.rs`'s two wall-clock `assert!`s on the mean and the worst tick
    are gone. `run_replay_append` records `euc_replication::bench_replay_append_worst` beside
    the mean: one sample, the session's worst tick, with each tick at its least over the three
    runs, so the gate's median is that tick (A-P1). Its row is the module spec's new "Replay
    log write cost on server, worst tick of the session" (0.3 ms hard limit), synced into `verify/baselines/reference/euc_replication.json` by `budgets-sync`
    (a `verify/baselines` edit for the qa-lead's sign-off). `gate.perf` judges the mean and
    the worst.
  - H2: `replay_fixture` waits, before each tick and outside the timed region, until the
    writer has nothing pending (`writer_caught_up`: a condition loop with `yield_now`, a hang
    guard and no sleep), as a live server's writer idles most of each 16.7 ms tick.
    `WhenBehind::Stop` and the check after the loop stay, so a writer error or a dropped
    message still fails the fixture, and no measured tick holds a wait.
  - H3: `indexed` (`container.rs`) takes a chunk's last tick with `checked_add`, so an index
    and chunk that agree on a first tick whose ticks run past `u64::MAX` are not trusted and
    the scan reads the file (`a_chunk_whose_ticks_run_past_the_last_tick_never_panics`).
    `ReplayReader::records` counts each tick's 12-byte header against `limit`
    (`records_keep_to_their_limit_over_empty_ticks`). Both tests fail on the old code.
- The golden was approved under delegated qa-lead sign-off, `reviews/repl09-plan-review.md`,
  and signed in `reviews/repl09-pr416-review.md`.
- A host that never calls `finish_replay` loses the open chunk (up to 10 s) and the index; the
  scan recovers everything before it. The plugin does not finish the recording on shutdown.
- Rule points 3 (a live spectator's delay) and 4 (replays offered after a match), and retention,
  are a person's decisions and stay Open.
- Follow-ups filed: REPL-27 (the playback role), REPL-28 (the nightly fuzz target), REPL-29
  (field names in the privacy check) and TRAN-22 (bitwise deltas, for the append budget's
  margin).
- Not built: client-side recording of a received stream, inputs referenced from netcode's log,
  schema migration on playback, level 19 archival re-compression, upload, the `repl_replay_*`
  agent tools.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-a.md` A4 and its addendum for PR #554 (A-P1 to A-P5), H1 to H3 fixed in #554 and cleared by the Decision Maker at 854c71f2, merged as 459fcad3, with the qa-lead sign-off (delegated) for the `euc_replication::bench_replay_append_worst` baseline row (`ci-logs/b15-targeted-854c71f2.log`); record `reviews/done-sweep/REPL-09.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the fixes were read at 854c71f2). Every dependency is `done`.

### REPL-10 Join in progress

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06, TRAN-21 | done |

**Goal.** A client joining mid-session catches up with blob transfer of large state on the `blob`
channel (`Reliable { ordered: false }`), in messages within the channel's limit (256 KB at most),
under the joining client's send budget. QUIC is not used (reviews/tran05-phase-decision.md).
Resolution (delegated review, 2026-11-13): catch-up of replicated entities goes on `blob` as
`SpawnBatch`; other modules' large state is not built (`reviews/repl10-plan-review.md`).

**Tests.** The JIP budget test at 16 clients.

**From REPL-03.** `blob`'s first user: REPL-03 declares it and sends nothing on it.

**From REPL-04.** `ReplicationServer::snapshot()` gives the newest tick only; this WP adds
`Snapshot::decode_into` and any view of other ticks it needs.
A new client's first snapshot of each entity is full state, a second copy of
what `Spawn` carried. REPL-19 decides whether the `Spawn` becomes a baseline. Budget the join
with that.
Resolution (delegated review, 2026-11-13): REPL-10 sends the spawn cache's and the history's
encodings and does not add `Snapshot::decode_into` (`reviews/repl10-plan-review.md`).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**From REPL-32.** The send path keeps one invariant: never count an entity covered without a
send while a state newer than `acked` may be in flight. `SpawnBatch` must keep it, and the plan
says how (its state sent reliable and ordered, or the unsettled flag set wherever it sends past
`acked`). REPL-10's join path first brought REPL-32's bug into `convergence_under_loss`'s
pinned set, at seed 8 at 10% loss; that seed is not re-pinned and must pass on its merits.

**From REPL-33.** A snapshot sent while its entity's `Spawn` is undelivered makes no baseline:
delivered, not acked, since a client applies an `events` message only after every earlier one
(transport's `Connection::delivered_below` and `is_delivered`). One stall rule,
`RELIABLE_STALL_TIMEOUT_S` (10 s) with a probe re-armed from the last `events` message sent,
ends a connection with `Timeout`. REPL-10's unacked `SpawnBatch` has its own rule instead,
`JOIN_ACK_TIMEOUT_S` (10 s), with its own stat (`join_timeouts`) and test, since a batch on
`blob` is not on `events` (the ruling's C3). A batch
entity enters `spawned` on the batch's ack with **no** undelivered entry, because `blob` is
unordered and its ack is its delivery (the addendum's Q6 and A9). Seed 8 at 10% loss passed on
its merits in REPL-33's sweep.

**Review.** Catch-up does not starve other clients' budgets.

**Built (review).** Wire version 5; ruling `reviews/repl10-plan-review.md` (GO with C1 to C13).
What it does is in the spec's Implementation status; the figures are here. `JoinProgress::check` refuses a `seq` of `u32::MAX` (8eb084e6, batch19-ruling-a A7).

- **Join time.** `tests/jip.rs`: 15 settled clients, 2,000 entities, 200 position changes a tick
  and a birth every half second, at the 64 KB/s and 128 KB/s defaults. The 16th client's join
  takes 64 ticks (1.07 s) against a bound of 121 ticks: ⌈catch-up bits ÷ (3/4 × the per-tick
  refill)⌉ plus two round trips (6 ticks each at 50 ms each way) plus 60 ticks of slack for the
  connection and the first walk. The other 15 receive byte-identical messages tick for tick;
  with despawn churn as well, each one's bytes a second, budget saturation and staleness are no
  worse than without the joiner.
- **Batch bytes against first-snapshot bytes.** 45 batches, 2,005 entries, 39,944 bytes (about
  20 bytes an entity). Over the join and a round trip after it (76 ticks) the joiner
  was put 63,946 bytes: 39,944 of batches and 24,002 of snapshots, mostly each entity's first
  full state (about 12 bytes an entity) with the churn's deltas after it. REPL-19's spawn baseline would remove the second copy.
- **Budget.** The joiner's worst 60-tick window of put bytes is 65,606 B against a peak of
  131,072. Overdrafts: 0 in the JIP fixture, whose entries are smaller than the share; the rule
  is pinned by `an_entity_larger_than_the_share_goes_alone_and_never_with_debt`. The share is of
  what the send's `Despawn`s and steady `Spawn`s on `events` left, since those are put first and
  charged with the batches (PR review F1): with two births and two deaths a tick during a
  700-entity join, the least the budget held after a send's batches is 1,588 bits, and taking
  the share of the whole budget instead takes it to −399
  (`births_and_deaths_during_a_join_never_take_the_budget_below_zero`,
  `JoinStatus::least_budget_bits`). A joiner whose steady reliable writes alone exceed its
  refill gets no batch until they ease, as any send in debt.
- **Resends under loss.** At 5% loss with reordering jitter the join takes 70 ticks (64 without loss):
  transport sent 45,092 bytes on `blob` for the same 39,944 bytes of batches, 6 fragments
  resent, and the joiner refused no message (`a_join_under_loss_and_reordering_completes`).
  Resends are transport's and are not charged to the budget.
- **The `Budget` floor.** `Budget::charge` clamps debt at one second of the peak, so a lone
  entry over 128 KB (possible only for an entity close to the 256 KB message limit) is
  under-charged. Noted, not fixed here (the ruling's section 3).
- **Full-state mode.** The join is paced by the 32 KB in-flight cap and the datagram only:
  700 entities join in 114 ticks at 2,104 B a tick, never more than 32,560 B unacked
  (`a_full_state_join_stays_under_the_in_flight_cap`). C6's share and no-debt rule are for
  `SendMode::Delta`; the oracle has no budget.
- **CPU** (reported, not gated; the P3 CPU gate is REPL-12's). `bench_repl_16x60_join`, release,
  4-core Xeon @ 2.10 GHz: the join takes 37 ticks there; the server's mean tick during it is
  0.778 ms and the worst 1.209 ms, against 0.613 ms and 0.716 ms for the same ticks without the
  joiner; the first walk's ordering tick is 0.960 ms.
- **Allocation.** `tests/alloc.rs`: a steady send to three clients and one that has finished
  its join still allocates nothing; a damaged batch allocates within the row.
- **Pins** (C10). `WIRE_VERSION` 4 to 5 and the `Hello` version value. `tests/golden/replay.txt`
  moves only its `wire` text and the header's version bytes. The REPL-21 digests and both
  bandwidth goldens move for the join path; with the test-only hook that sends the old burst on
  `events` and a `Hello` version read as 4, every pin on `main` after TRAN-21 (181ac17f)
  reproduces, and with late acks ignored as well the pins before TRAN-21 reproduce
  (`ci-logs/repl10-pins.log`). No pin in another crate moved.
- **Mutations** (C11). `ci-logs/repl10-mutations.log`; each run against the join, jip,
  delivery, deltas, relevancy, handshake, ownership, oracle, bandwidth, replay and sinks tests.

  | Mutation | Caught by |
  |---|---|
  | J1 the join spends the whole budget | `the_join_leaves_a_quarter_for_the_snapshots` |
  | J2 the join goes into debt | `a_16th_client_joins_within_its_budget_and_the_bound` |
  | J3 a sent batch counts as spawned before its ack | `a_batch_never_acked_ends_the_join` |
  | J4 a `Despawn` goes for an in-flight entity | `changes_to_entities_in_flight_reach_the_client_after_the_ack` |
  | J5 owned entities are not ordered first | `an_owned_entity_goes_in_the_first_batch` |
  | J6 the datagram size check is skipped | `a_full_state_join_stays_under_the_in_flight_cap` |
  | J7 a batch is applied partially | `bad_batches_are_refused_and_apply_nothing` |
  | J8 a settled client spawns through the join path | `a_16th_client_joins_within_its_budget_and_the_bound` and many more |
  | J9 a batch goes before the `Hello` ack | `a_join_under_loss_and_reordering_completes`, `no_snapshot_before_the_hello_is_acked`, `convergence_under_loss` and 17 others (the log lists them) |
  | J10 the client takes `events` before `blob` | `a_batch_is_applied_before_events_in_the_same_receive` |
  | J11 an in-flight index is freed | `convergence_under_loss` |
  | J12 `Unknown` is taken as acked | `a_batch_transport_forgot_ends_the_join` |
  | J13 the ack timeout is skipped | `a_batch_never_acked_ends_the_join` |
  | J14 owned entities are ordered only at the first walk | `an_entity_owned_mid_join_moves_to_the_front` |
  | J15 a re-walk queues an in-flight entity | survives: equivalent (below) |
  | J16 the values at the ack are stored, not the batch's | `changes_to_entities_in_flight_reach_the_client_after_the_ack` |
  | J17 the share ignores what the send already put (review F1) | `births_and_deaths_during_a_join_never_take_the_budget_below_zero` |
  | J18 an enter of an in-flight entity is spawned as well (review F2) | `an_entity_in_flight_that_leaves_and_comes_back_is_not_spawned_twice` |
  | J19 a client's `SpawnBatch` on `events` is only dropped (review N1) | `hello_rules_on_the_server` |

  J15 is equivalent: a view walks the table again only while its connection is gone or not
  connected, or its `Hello` is not verified (`walked = false`), and a join starts only at the
  first walk after the `Hello`, so no re-walk can meet a join in progress. The filter stays as
  a defence. J12 needs transport to forget a batch's id (16,384 later messages), so its test
  reads the ack state as `Unknown` through a `test-faults` hook,
  `faults::set_join_acks_forgotten`. C2's "a re-walk during a join sends no entity twice" has
  no reachable case for the same reason. Instead the test session checks every client's four
  states (queued, in flight, spawned, parked) pairwise disjoint after every send of every
  `euc_replication` test (`join_states_disjoint` in `tests/common`), and an entity in flight that
  leaves and comes back is not spawned a second way (PR review F2; J18).

  Notes from the PR review (`reviews/repl10-pr431-review.md`): a client's `SpawnBatch` on
  `events` is a protocol error, as every server kind is (N1); the bench output is
  `ci-logs/repl10-bench.log` (N2); the parked count joins `client_stats` when REPL-11's surface
  next changes (N3); cargo-fuzz targets are REPL-34 (N4); the burst hook and `hello_version`
  go in the first WP that moves these pins for another reason, likely REPL-19 (N5); the
  `Budget` floor is carried to REPL-13 (N6).

**From the REPL-04 done review** (`reviews/done-sweep/batch14-ruling-a.md` A1). `JoinProgress::take`'s `self.next += 1` (`client.rs`:195, :197) is a `u32` the server can advance with empty batches; it overflows in a debug client after 2^32 of them. Refuse a batch at `seq == u32::MAX`, or use `checked_add` (XS, for this WP's own done review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B9, closing `reviews/done-sweep/batch19-ruling-a.md` A7 with #567 (8eb084e6, merged as e3dc3ebc), checked against `ci-logs/repl10-seq-oldcode-ee0fb23.log` (fails on the old code) and `ci-logs/repl10-seq-targeted-8eb084e.log` (passes, with fmt, clippy and every dependent's tests); record `reviews/done-sweep/REPL-10.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the fix was read at e3dc3ebc, whose tree equals 8eb084e6's). Every dependency is `done`.

### REPL-11 Tooling and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-07 | done |

**Goal.** `repl.*` tools (per-entity bandwidth, relevancy for a client, priorities) and per-component
bandwidth goldens that flag outliers.

**Tests.** Contract tests.

**From REPL-02.** `net.repl.registry` returns `ReplicationRegistry::export_schema()`. Update
the Agent surface table's output to its shape.

**Done when.** `cargo test -p euc_replication -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Outlier flags name the component.

**Built.**
- **Bandwidth accounting.** The snapshot writers record each component's bits, and each body
  transport accepts adds them to its client's totals by class and component, so
  `client_stats` fills `bytes_by_class` and `bytes_by_component` (bytes a second over the
  client's sends, largest first). Only snapshot bodies count.
- **`ReplSurface`** (namespace `repl`, `tools` feature, registered in `euc_engine_mcp`, with
  `catalogue.json` regenerated): `repl_registry` (`export_schema()`, the shape now in the Agent
  surface table), `repl_clients`, `repl_client_view` (relevant entities nearest first with
  class, distance, priority weight and baseline tick), `repl_bandwidth` (one client or all) and
  `repl_explain_relevancy`, on the new `ReplicationServer::explain_relevancy` and its
  `RelevancyExplanation`. The tool names follow the registry's `<namespace>_<verb>` rule, so
  `net.repl.*` became `repl_*`.
- **Outliers.** `bandwidth_outliers` and `GOLDEN_RISE` (10%), and the per-component golden
  `tests/golden/bandwidth_components.txt` over `bandwidth_golden`'s scene: a component or class
  more than 10% over it, or new, fails the test with its name and rise.
- **Tests.** `tests/surface.rs` (contracts, no server attached, the registry equal to
  `export_schema`, client views nearest first with a limit, bandwidth by class and component,
  explanations inside and outside the radius, unknown connections and entities);
  `per_component_bandwidth_golden_names_outliers`; the unit test of `bandwidth_outliers`.
- **Left out.** `force_relevant`, `desync_report`, `encode_preview` and the replay commands
  (REPL-09), and `by_entity_top20`, which needs a per-entity count on the send path.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A9, with REPL-37 filed and a line added to REPL-12; record `reviews/done-sweep/REPL-11.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### REPL-14 Visibility policy hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-06 | done |

**Goal.** A `RelevancyPolicy` hook anti-cheat implements, so a client never receives an entity the
policy drops.

**Tests.** The policy drop test.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy runs before priority.

**From REPL-06.** The chain is in place: `add_policy`, new candidates judged by every policy the
tick they enter, `Drop` acting at once with no grace, and `force_relevant` skipping policies.
`tests/relevancy.rs` already has a cadence-4 policy dropping an entity that enters between its
runs and is never spawned. What is left is the hook anti-cheat registers through and ACHT-03's
policy, which keeps its own 150 ms hysteresis.

**Built.** On the plan ruled in `reviews/repl14-plan-review.md`:
- `RelevancyPolicy::ClientState` (`Default + Send`), passed to `filter` as `&mut`. The server keeps
  it erased (`Box<dyn Any + Send>`, downcast inside a typed wrapper), one slot per (client,
  policy): made on the client's first pass, fresh for a new connection on a reused id, freed with
  the client; never made for an id that is not connected.
- `ReplicationCommandsExt::add_relevancy_policy` on `World` and `Commands` queues a policy in
  `RelevancyRequests`; the server takes it at its next send, after its own, in queued order. On a
  client it does nothing and warns once. `ReplicationServer::policies()` lists names in order.
- A policy added through the queue or `add_policy` judges every candidate at its first send.
- Policies run in the relevancy pass, before the send is built, so before REPL-07's priorities.
- Tests (`tests/relevancy.rs`): `a_policy_drop_reaches_no_send_path` (seeded; two random-drop
  policies at cadence 1 and 4, two clients over 30 ms, 8 ms jitter and 10% loss, delta and full
  state, with and without held `Despawn`s; no snapshot value, event state, ownership change or
  multicast about a dropped entity), `a_policy_added_mid_session_drops_at_the_next_send` (queue
  and handle, cadence 64), `queued_policies_follow_the_servers_in_order_and_do_nothing_on_a_client`
  and `policy_state_is_per_client_and_per_policy_and_goes_with_the_client`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A8; record `reviews/done-sweep/REPL-14.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### REPL-12 Serialise-once cache and parallel packet build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-07 | review |

**Scope.** Build packets in parallel, sharing REPL-04's per-tick serialise-once cache across workers. Gate:
`bench_repl_150x60`, `bench_repl_48x128`.

**From REPL-11** (delegated review, Decision Maker, 2026-11-22). Include REPL-11's per-component accounting in the critical-path measurement.

**From REPL-04.** Per-client records are dense since REPL-21; keep them within the views memory budget at 150
clients.
Compacting ticks to `u32` needs a clamp pass that turns baselines older than the ring into none.
If delta encodes dominate `bench_repl_150x60`, coalesce baselines: delta against an acked tick
other clients share, which means keeping more than the newest acked tick per entry. A spawn wave
allocates twice per component per entity in the state history; size an entity's buffers once.

**From REPL-07.**
- `bench_repl_16x60` ≤ 0.4 ms (target 0.2 ms) is part of this WP's gate, unchanged from P3. At
  P3b it measured 0.59 to 0.64 ms single-threaded, saturated at the default budget
  (`reviews/repl07-plan-review.md`, appendix).
- How the row is read was decided there: the critical path of the send phase (its wall time),
  as the P6 rows are, with the single-threaded total reported next to it in every run, budgeted
  and unbudgeted (`bench_repl_16x60_unbudgeted`). A jump of more than 15% against the recorded
  figures is flagged in review.
- What is left is about 37 µs per client per send, so fewer clients per thread is the lever.
- **Encode reuse.** Budgeted clients write different subsets at different baselines, so the
  serialise-once cache hits less than when every client writes the same changes. Coalescing
  baselines, already in scope here, is the matching lever. Per-client encode reuse across ticks
  (option C) was not adopted for its memory; revisit it only with numbers.

**From TRAN-22.** A profile of the replay-append bench's binary (callgrind, at TRAN-22's head;
`ci-logs/tran22-callgrind-after-inclusive.txt`): `ReplicationServer::send` is 60% of the instructions, and
gather's encode of world values 43% (`Gatherer::encode`, with `quantize_f32` at 5% of the
binary). The replay bench does not time it; the live send's CPU gate does. Start here.

**Spec.** Task slicing step 10.

**From GAME-41.** The critical-path measurement includes `gameplay_net.publish_interest`, which
writes `NetOrigin` and the views on the server tick before the send.

**Built.** `ReplicationServer::set_jobs(Option<Arc<JobSystem>>)`; `ReplicationPlugin` gives the app's pool
(`kernel.workers`). `send` pairs each client with its connection, in id order, and makes the checks that end a
client's send before it starts. Then the clients go out in bands, one job each: as many as the pool has workers and one for the
calling thread, of at least eight clients. A band keeps its own serialise-once cache and counts, added up in client order.
`Relevancy::pass` is split the same way. With no pool, or one without workers, there is one band, on the calling thread.

- **The cache is per band, not shared across workers as the scope says.** A shared one needs a lock or a second pass on
  every encode. Two bands that need the same body each encode it, so `SendReport::cache_hits` falls; no byte changes.
- **Same bytes.** `tests/parallel_send.rs`: 24 clients at 5% loss, moving views, teams, owners, spawns and despawns, a budget
  that holds entities back and a late joiner. Every client gets the same messages in the same order with no pool and with 0, 1 and
  3 workers, and every report is equal but for `cache_hits`. `tests/alloc.rs`: a warm split send allocates nothing.
- **Measured** on a 4-core 2.3 GHz cloud machine, in release, so with at most two workers:

  | Scene | One thread | Two workers |
  |---|---|---|
  | `harness:crowd`, 100 players: the server's whole frame, median (p99) | 10.95 ms (17.3) | 8.50 ms (13.9) |
  | `bench_repl_150x60` (new), mean | 30.4 ms | 15.4 ms |
  | `bench_repl_48x128` (new), mean | 5.1 ms | 3.1 ms |

  `bench_repl_16x60` on one thread is unchanged within its noise (0.82 to 1.07 ms in turn, before and after).
- **Memory.** A band keeps three arrays by NetEntity index (`change_pos`, `spawn_at`, `state_at`), about 80 bytes an index. At
  60,000 entities that is 4.8 MB a band and 72 MB at 15 bands, more than the module's whole 64 MB.
- **Not shown, so open in REPL-49:** every gate row. `bench_repl_16x60` still runs on one thread, and bands of eight would split it in
  two at most. The CPU of `bench_repl_150x60` summed across workers (≤ 16 ms, limit 24) is not measured; one thread takes 30.4 ms here,
  and separate caches can only add to it. The rest need the reference machine and, for 150 clients, 14 workers. What stays on one thread is the gather, the
  relevancy bookkeeping before the pass, and each changed entity's priority: over 1 ms at 48 clients, near that row's 1.2 ms
  limit on this machine. That, coalesced baselines and policies on the pool are REPL-49.

**Review (Decision Maker, delegated; not the owner's).** Accepted at `review`. By reading, not by a run: each client's send writes only
its own connection, view and band, and every encode is a function of tick, entity, base and facts, so the bytes do not depend on
the band count. `tests/parallel_send.rs` checks this under loss. Clients and connections are paired by full id; closed, stalled and
timed-out clients are handled as before.

- **A cache per band is accepted** in place of one shared across workers: it needs no lock, and output does not depend on timing. It
  costs repeated encodes and the memory above. REPL-49 must bring that inside the row.
- **Policies keeping the pass on one thread is accepted** until REPL-49, since `&World` cannot be shared between jobs.
- **No job on the server's pool may take the replication server, world or endpoint lock**, because a waiting send runs other queued
  jobs while it holds them.
- **`bench_crowd_100` may use the machine's default workers**, with its limits unchanged. Compare its baselines only at the same
  worker count.
- **The gate is not met or shown here.** `bench_repl_16x60`, `bench_repl_150x60` with its summed CPU, and `bench_repl_48x128` stay open
  in REPL-49 for the reference machine. Nothing here relaxes a limit, and REPL-12 is not to be marked `done` on the cloud figures.

### REPL-49 The rest of the send on the job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REPL-12 | todo |

**Scope.** What REPL-12 left.

- **Policies.** A `RelevancyPolicy` reads `&World`, which is not `Sync`, so a server with one (anti-cheat's `VisibilityPolicy`)
  computes the whole pass on one thread. Give policies a view of the world that jobs can share, or run their rays as a batch
  between two split halves of the pass. Measure `harness:crowd` with visibility on first.
- **The serial part.** The gather's encodes and each changed entity's priority, over the pool. `Relevancy::quiet_count` walks every entity each
  send for one number in the report: keep a count.
- **Coalesced baselines**, if delta encodes still dominate `bench_repl_150x60` (REPL-12's "From REPL-04").
- **Memory.** Bring the bands inside the module's server row: one shared, read-only table of change positions, and band maps
  sized by what a band touches.
- **The gate rows** of REPL-12, on the reference machine: `bench_repl_16x60` (≤ 0.4 ms) over a pool as well, with its one-thread total
  beside it, which needs a smaller least band; `bench_repl_150x60`, its critical path and its CPU summed across workers; and
  `bench_repl_48x128`.

### REPL-13 Fair accumulators, quantisation profiles and JIP at 150

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-12 | todo |

**Scope.** Fairness guarantees, distance-based quantisation, dormancy at scale, JIP at 150 players,
replay compression with trained dictionaries.

**From REPL-09.** When a 150-client bot session exists, measure the replay file's bytes per
player-minute and the recorder's mean and worst tick with the real `euc_gameplay_net` component
set, against the spec's 150 to 300 MB for 30 minutes and the 0.1 ms and 0.3 ms budget
(`reviews/repl09-pr416-review.md`, N3).

**From REPL-06.** The relevancy pass for 64 clients over 10,000 entities on 11 km × 11 km costs
7.1 µs per client per tick (0.46 ms a tick; `measure_relevancy_64x10k`). For 150 clients at 128 Hz
stagger clients across ticks and gather by radius tier, and skip re-checking a dormant entity only
with an epsilon measured from its last check.

**From REPL-04.** `net.delta` (integer delta coding of slowly changing fields, What to build
item 7) stays refused by `derive(NetCodec)` until this WP gives it a meaning in transport's key
table. It changes the codec plan, the schema hash and `repl_schema.json`, which needs qa approval.

**From REPL-07.**
- **Far-prop staleness (PR #385 review).** Measure far props at class `min_hz` 2 (a 30-tick
  deadline) on `bench_repl_16x60` and `bandwidth_golden` at the default budget, and adopt it as
  the default if the near-entity staleness rows still hold. If they do not, bring the trade-off
  back to review with the numbers. At `min_hz` 1 the "≤ 500 ms p99" row is missed for far props
  under saturation (58 ticks at p99) and the 1 s hard limit is met.
- **Bucketed priorities (option B).** If the 150-client gate needs it, the next step is age bands
  × weight classes in place of the backlog's scan, `k`-heap and selection sort. The order becomes
  approximate within a band, which changes the goldens.
- At P3b judging costs about 30 ns a candidate (45 ns with building).
- **Backlog shape.** On the 16×60 fixture a client judges about 219 entities a send to write 118:
  2,000 held, uniform weights, every entity changing every 10 ticks, entries about 17 ticks old.
- The backlog is sorted by `(base tick, NetEntity)` and holds stale copies until its scan
  reaches them, at most about twice the relevant set.
- `is_dormant` is still only a stat. An unchanged entity is never a candidate, so dormancy at
  scale is about skipping relevancy rechecks, not sends.

**From REPL-10.** A join is paced under the joiner's steady budget, so at the 64 KB/s default
about 2.5 MB of state (2 s on 10 Mbit/s, the P6 row) takes about 40 to 50 s. The P6 row needs a
join rate above the steady budget, capped by congestion control; this WP decides it, and whether
a `repl.join_*` setting exists. Open. Measured at P3b: 39,944 bytes of batches for 2,000
entities in 64 ticks at 16 clients, about 0.62 KB a tick against 1.09 KB of refill; 2.5 MB at
that rate is about 4,000 ticks (67 s), or about 40 s at the whole average rate. Method: the
batch bytes over the join time in `tests/jip.rs`, scaled linearly in bytes.

The `Budget` floor (from the REPL-10 PR review, N6): `Budget::charge` clamps debt at one second
of the peak, so a lone entry over 128 KB is under-charged. Decide it with the join rate.

**Spec.** Evolution path v2.

### REPL-15 Shard map and ghosts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | REPL-13 | todo |

**Scope.** `euc_replication_mesh`: shard map, ghost entities across borders.

**Spec.** Task slicing step 13.

### REPL-16 Handoff protocol and gateways

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | REPL-15 | todo |

**Scope.** Model-checked `ShardHandoff`, gateway pipeline, cross-shard damage events, live
rebalancing.

**From REPL-01.** REPL-16 owns `ShardHandoff` and `HandoffAbort`.

**Spec.** Task slicing step 13.

### REPL-17 Custom replication conditions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REPL-06, REPL-08 | todo |

**Scope.** A registry of named per-client conditions a game adds at startup, and the
`#[replicated(condition = ..)]` spelling that names one, inside the reflection spec's attribute value
grammar (a string or a word; `Custom(..)` is outside it). Decide what `ConditionId` holds (a const
name or a cook-time index) so that `Replicated::DESC` stays a const, how names enter the schema
hash, and the cost per client per tick. Conditions run in the per-client encode before any byte is
written (invariant 8). An unknown name refuses to register. A game that needs this earlier records
it in its `docs/engine-improvements.md`, and the WP moves to that milestone.

**Spec.** What to build items 1 and 8; Interest management; Invariants 8.

**From REPL-20.** The per-tick send caches (each `Spawn` per (entity, owned), each filtered
`StateBuf` per (entity, owns)) key on the facts a condition reads. A custom condition adds its
inputs to those facts, so the caches key on the full facts value, not on "owns it" alone.

### REPL-18 Stable ids for level-placed entities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REPL-03, WPART-11 | todo |

**Conditions (PR 1087 ruling, 2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Each binds this WP:
- **Hello.** The stable table hash is its own u64 `Hello` field, appended after the existing
  ones (the template table hash is another, REPL-19). The wire version is checked first; the
  hash must match exactly, with no wildcard value, and nothing about it is exchanged after the
  handshake. A map change re-runs the `Hello`.
- **Despawns** of stable ids are coalesced per send: one message per client per send carries
  every stable id destroyed since the last.
- **`repl.stable_pending` is a constant,** `STABLE_PENDING` (4,096) in `euc_replication`, not a
  setting; the Change and Settings lines below say so.


**Scope.** `NetEntity::stable(level, local)` and `LevelInstanceId`. Each level instance gets an
index range at or above 2^21 (REPL-03 keeps dynamic indices below it), and `local` is the
entity's index in the level's cooked, sorted guid table (the ECS-09 resolution under
What-to-build item 2), so server and client compute the same `NetEntity` and the client finds
its entity with `World::guid_entity`. Such entities need no `Spawn`. Decide how instance ranges
are assigned when a level is instanced several times or nested, how a client learns that a
stable entity was destroyed, and how replays name them. Its ranges exclude `NetEntity::UNMAPPED`
(`u32::MAX`), which a replay recording writes for a reference it cannot map (REPL-38); decide
whether stable ids pass through the recorder unchanged. Until then the recorder maps any id it
does not hold, one at or above 2^21 included, to that sentinel. Bumps `WIRE_VERSION`. Until this lands,
a game spawns its replicated level entities on the server only, and clients receive them by
`Spawn`.

**Spec.** What to build item 2 and its resolutions; world-partition Level instances.

**Goal.** Entities placed in a cooked level (doors, pickups, switches, destructibles) replicate
with no `Spawn`: server and client derive the same `NetEntity` from the cooked world, the client
binds it to the entity its own cell activation made, and only state crosses the wire. A
destroyed one stays destroyed for a client that joins later or activates its cell afterwards.
Expanded from the outline against `main` at `2b25b29c7`.

**Read first.** Module spec: What to build item 2 with both Resolutions (the guid-table rule and
the ranges above 2^21), the `NetEntity::stable` API line, Data formats (Hello, Spawn, Despawn),
"Replays". `euc_replication`: `ids.rs` (`NetEntity`, `UNMAPPED`), `wire.rs` (`WIRE_VERSION` 6,
`DYNAMIC_INDEX_LIMIT`, `Hello`), `state.rs` (`NetEntityMap`), the server's allocator and the
recorder's ids (REPL-38). World partition's Level instances (WPART-11 Built: `expand_instances`,
`derive_instance_guid`, `MAX_EXPANDED_INSTANCES`, `LevelPayload`) and `euc_world_cook`'s level
and instance builders. `euc_ecs::World::guid_entity`.

**Decisions taken here** (the outline's "decide" items; recorded in the spec's Implementation
status, the Resolutions stay a person's):
- **Ranges.** A stable id has generation 0 and an index in `[2^21, 2^22)`, so it can never be
  `UNMAPPED` (generation 1023) or a dynamic id (below 2^21), and 2^21 stable entities fit a
  world. The world cook assigns them: it walks the world's top-level entities (instance 0) and
  then every expanded level instance in `expand_instances` order, which already covers several
  placements of one level and nesting to depth 4, and gives each a contiguous range the size of
  its level's replicated-guid table. `LevelInstanceId` is the instance's position in that walk.
  A level instanced at run time by gameplay (not cooked into the world) gets no range, and its
  replicated entities are spawned by message as today. The cook refuses a world over 2^21
  stable entities and names the largest levels.
- **The table.** `local` is the entity's index in its level's cooked, sorted table of the guids
  of entities that carry `NetReplicate` (the Resolution's guid table, narrowed to replicated
  entities so ranges stay small). The cook writes a `net_ids` section (`MNID`, version 1): per
  instance its guid and base, per level its sorted replicated guids, and a content hash.
- **Agreement.** The `Hello` gains the stable table's hash; a mismatch refuses the connection
  (`ReplicationError::StableTableMismatch`), as a schema mismatch does. A world with no table
  sends 0 and accepts only 0.
- **Destroyed.** The server keeps a bitset of destroyed stable ids for the session. A `Despawn`
  of a stable id goes to every client, relevant or not (4 bytes, reliable), and a joining client
  gets the whole set, run-length coded, in a new `StableDestroyed` message before its first
  state. A client keeps the set and despawns, at activation, any entity whose stable id is in
  it. A stable id is never reused in a session; a level reset is a map reload.
- **Replays.** Stable ids pass through the recorder unchanged: they depend on the cooked world
  alone, which REPL-38 asks of every recorded id. The recorder's own ids stay below 2^21, and
  its header carries the stable table hash; playback refuses another world's table. The
  recorder stops mapping ids at or above 2^21 to `UNMAPPED` for stable ids it holds.

**Change.**
- `euc_world_cook`: the `net_ids` section, built with the world (`NetIdTableBuilder`), the cap
  and its refusal, and the cook report's `stable_entities` count. An entity is replicated when
  its payload holds `euc_replication::NetReplicate` by type path (the cook links no networking
  crate).
- `euc_world`: activation inserts `LevelNetSlot { instance: LevelInstanceId, local: u32 }` on
  each replicated level entity from the table (a world-layer component; no networking
  dependency), and `WorldPartition::net_ids()` gives the parsed table.
- `euc_replication`: `LevelInstanceId`, `NetEntity::stable(level, local)` (with
  `NetEntity::is_stable`), a `StableIds` resource built from the table, the server treating an
  entity with `LevelNetSlot` and `NetReplicate` as holding its stable id (never allocated or
  freed, no `Spawn`; its first send to a client is a full-state baseline), the client binding
  `Added<LevelNetSlot>` to its stable id in `NetEntityMap`, state for a stable id not yet bound
  held newest-per-entity up to `STABLE_PENDING` (4,096) entities and applied at binding (older
  pending entries dropped and counted), the destroyed set and `StableDestroyed`, the `Hello`
  hash, and the recorder change. `WIRE_VERSION` 8 (REPL-31 took 7), with the wire goldens re-pinned.
- No new setting: `STABLE_PENDING` is a named constant (PR 1087 ruling).

**API.**

```rust
// euc_replication
pub struct LevelInstanceId(pub u32);
impl NetEntity {
    pub const STABLE_BASE: u32 = 1 << 21;
    pub fn stable(level: LevelInstanceId, local: u32, ids: &StableIds) -> Option<NetEntity>;
    pub const fn is_stable(self) -> bool;  // generation 0 and index >= STABLE_BASE
}
pub struct StableIds { /* bases per instance, hash */ }  // Resource; from_table, hash, len
// euc_world
pub struct LevelNetSlot { pub instance: u32, pub local: u32 }   // Component, immutable
```

`stable` takes the table, so it returns `None` for an instance or `local` outside it; the
spec's two-argument form is recorded as a deviation.

**Tests.**
- `euc_world_cook`: one level placed three times and nested twice gets five disjoint ranges in
  expansion order; the table round-trips; a world over the cap is refused; two cooks of one
  world give one hash.
- `euc_replication/tests/stable.rs` on loopback with a cooked test world: a level door
  replicates with no `Spawn` and both ends hold the same id; a client whose cell activates after
  the door's first state applies the held state at binding; a door destroyed before a client
  joins never appears on it; destroyed while the client's cell is inactive, it is despawned at
  activation; mismatched tables refuse the connection; dynamic spawns at the 2^21 limit never
  collide with a stable id; the oracle comparison (server view equals client state) holds
  every tick at 5 % loss with stable and dynamic entities mixed.
- Replay: a recording with stable entities plays back with their ids unchanged and refuses a
  world with another table.
- Wire goldens re-pinned at version 8.
- A map change re-runs the `Hello`; a `Hello` that differs only in the stable hash is refused.

**Settings.** None (`STABLE_PENDING` is a constant).

**Done when.** `cargo test -p euc_replication -p euc_world -p euc_world_cook`;
`cargo run -p xtask -- ci`.

**Review.** Networking code: a person reviews it, and the five decisions above.

### REPL-19 Spawn from entity templates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REPL-04, ECS-38 | todo |

**Conditions (PR 1087 ruling, 2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Each binds this WP:
- **Hello.** `template_table_hash` is its own u64 `Hello` field, appended after the existing ones
  and after REPL-18's stable hash. The wire version is checked first; the hash must match
  exactly, with no wildcard value, and nothing about it is exchanged after the handshake. A map
  change re-runs the `Hello`.
- **Replays.** A recording's header carries the template table hash; playback refuses another.
- **ECS-38** stays at layer 0, and a template's defaults are its canonical encoding.


**Scope.**
- `Spawn` names a template and carries its state as a delta against the template's defaults.
- Clients spawn from their local copy of the template, and the first snapshot baseline may be
  the template.
- Authored data names a class by `NetClassDesc::name`, as REPL-03 deferred.
- Decide:
  - how a template's encoded defaults join the schema or class-table hash, so both ends agree;
  - what a client does with a template it does not hold;
  - whether the `Spawn` itself becomes a baseline, which also halves the first send of every
    entity for REPL-10.
- Bumps `WIRE_VERSION`.
- **From REPL-10.** A `SpawnBatch` entry is a `Spawn`'s body written by the same function, so
  the `Spawn` change also changes batch entries, and their goldens. This WP removes REPL-10's
  test-only burst hook (`EUC_REPL10_BURST_JOIN`, `wire::hello_version`) when it re-pins: after
  a second pin move the hook proves nothing (REPL-10 PR review, N5).
- It needs an entity-template runtime in ECS (the ECS spec's "Entity templates"), which has no WP
  yet. Add that WP to Depends on when it exists. A game that needs templates at P3b records it in
  its `docs/engine-improvements.md`, and this WP moves to P3b.

**Spec.** What to build items 3 and 6; Data formats (Event message, Spawn); "Baseline resolution".

**Goal.** A `Spawn` names a registered template by a 16-bit id and carries only the replicated
values that differ from the template's defaults; the client spawns from its own copy, and the
`Spawn` is the entity's first baseline, so the first snapshot after it is a delta and every
entity's first send is about half what it is now. Expanded from the outline against `main` at
`2b25b29c7`; it waits on ECS-38 (entity templates), added to Depends on by this expansion.

**Read first.** Module spec: What to build items 3 and 6, Data formats (Event message, Spawn),
"Baseline resolution", the `NetReplicate` API. ECS-38 (the template runtime and its encoded
defaults). `euc_replication`: `wire.rs` (Spawn, `SpawnBatch`, `WIRE_VERSION`, `hello_version`),
`registry.rs` (hashes, `register_class`), `server.rs` and `client.rs` (spawn path, REPL-10's
join and its `EUC_REPL10_BURST_JOIN` hook), the ring and baselines (REPL-04).

**Decisions taken here** (recorded in the spec's Implementation status):
- **Registration and hash.** A game registers the templates it replicates with
  `ReplicationRegistryBuilder::template(asset)` on both ends. `finish` sorts them by `AssetId`,
  numbers them (`NetTemplateId`, u16, at most 65,535), and computes `template_table_hash`: blake3
  over each template's id and the encoded defaults of its replicated components only (cosmetic
  and unreplicated values do not change the hash). The `Hello` carries it beside the schema and
  class-table hashes, and a mismatch refuses the connection (`TemplateTableMismatch`). Folding it
  into the class-table hash was rejected: the two change for different reasons, and a separate
  value names the cause.
- **A template the client does not hold** cannot reach it once the hashes agree. A server entity
  whose `NetReplicate::template` is not registered spawns as today (full state, template id
  none), counted in `SendReport::unregistered_templates` with one warning a template.
- **The `Spawn` is a baseline.** A reliable `Spawn` at tick `t` holds the entity's full
  replicated state at `t` as a delta against the template; once transport acks it, `t` is the
  client's baseline for that entity, so the next snapshot deltas against it instead of sending
  full state. A baseline that leaves the ring falls back to the template's defaults, not to full
  state, which closes "Baseline resolution"'s REPL-19 note.
- **Authored classes.** `NetReplicate` in authored data (a template or a level payload) names its
  class by `NetClassDesc::name`; `NetClass` is resolved at registry finish and at template load,
  and an unknown name is refused there.
- `WIRE_VERSION` 8 (after REPL-18's 7; whichever lands first takes 7). `SpawnBatch` entries are
  written by the same function and re-pinned with it. REPL-10's test-only burst hook
  (`EUC_REPL10_BURST_JOIN`, `wire::hello_version`) is removed.

**Change.** `euc_replication`: `NetTemplateId`, the builder's `template`, the template table and
its hash, the `Hello` field, the `Spawn` body (template id, then a changed-component mask and the
changed values, each by the component's existing delta codec against the default), the client's
spawn from template, baseline on ack, the template floor in the ring, class names in authored
`NetReplicate`, and the hook's removal. No new setting, crate or dependency.

**Tests.**
- A spawned pawn from a template with two changed components: the `Spawn` holds those two only;
  the client's entity equals the server's (the oracle comparison, every tick, at 5 % loss).
- The first snapshot after an acked `Spawn` is a delta: bytes for the first second of 200
  template spawns are at most 0.6 of the main-branch figure, measured and written down.
- A baseline out of the ring deltas against the template.
- Mismatched template tables refuse the connection; an unregistered template spawns full state
  and counts.
- A template naming an unknown class is refused at load.
- REPL-10's join tests pass without the hook; wire and batch goldens re-pinned.

**Done when.** `cargo test -p euc_replication -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** Networking code: a person reviews it, and the four decisions above.

### REPL-20 Change-driven reliable sends

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-21 | done |

**Goal.** A server send does per-client work in proportion to what changed, on the reliable path too.
- `Despawn`s come from the tick's retired list, `Spawn`s from the tick's new entities, and
  `EventState`s from the tick's changed event-stream components (and the changed snapshot
  components of oversize entities).
- Each changed entity's filtered size, oversize verdict and event-stream diff are computed once
  per entity, per facts value, per tick, and shared by every client, like REPL-04's serialise-once
  cache. Per client only the filter and the record update remain.
- Each of these is filtered per client, plus a per-client pending queue for what `WouldBlock`
  held back.
- This replaces REPL-03's walk over every spawned entity and every registered component per
  client per tick.

**Tests.**
- REPL-03's oracle tests in both modes, unchanged (`late_joiner_gets_everything`,
  `index_reuse_orders_despawn_before_spawn` under `WouldBlock`,
  `event_stream_removal_and_condition_change_arrive`, `oversize_entity_goes_on_events`).
- `a_quiet_tick_visits_no_entity`: with no change, the reliable path visits no entity (a counter
  in `SendReport`).
- `bench_repl_16x60` reported again, with the profile split. This is a checkpoint, not a gate:
  above 1.0 ms, the reviewer re-plans REPL-07's scope before REPL-07 starts.

**From REPL-33 (review N2).** `faults::set_delivery_rule_off`, the test-only switch that turns REPL-33's rule off, is thread-local. A send parallelised across workers would silently stop applying it: make it a flag the server holds, still only under `test-faults`, before the send goes parallel.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Nothing reliable is lost or reordered under `WouldBlock`. A new client still gets every
spawned entity.

**Built (review).**
- `server.rs`: `ClientView::walked` replaces the table-epoch check. The first send walks the table;
  after that `Despawn`s come from `retired_now` (what this send's `retire` took out, sorted) and
  `Spawn`s from `new`, merged with the view's `pending_despawn` and `pending_spawn`. A write that
  `WouldBlock` refuses puts the rest of the list in pending; one that fails or is too big puts
  itself there, so it is tried again next send as the walk did. The table epoch is gone.
- Shared per tick, by NetEntity index stamped with the tick (`FactsAt`, no hash map, so no
  determinism lint): each `Spawn` message and its components per (entity, owned), and each
  entity's filtered `StateBuf` and snapshot body bits per (entity, owns). The oversize verdict is
  that body against each client's limit. Per client: the filter lookup, the compare against its
  reliable records, and the record update.
- `SendReport::reliable_visits`: entities the `Despawn`, `Spawn` and `EventState` steps looked at,
  over every client.
- Tests: every oracle test unchanged in both modes, and `every_payload_sent_is_pinned` unchanged.
  `a_quiet_tick_visits_no_entity`: 3 clients and 200 entities, then a quiet tick visits 0, a tick
  with one spawn visits at most 2 per client (the old walk visited the whole table for every
  client), and the next quiet tick 0 again.
- `a_spawn_behind_a_blocked_despawn_still_arrives`, in both modes: with the link dropping
  everything, the unacked cap fills, then a `Despawn` is refused in the same tick an entity
  spawns; once the link recovers the new entity reaches the client. Removing the branch that
  sends a blocked tick's `Spawn`s to pending fails it.
- The oracle tests call `Session::check_complete` once the link has settled: besides comparing
  each client with the server's view of it, every live entity the server replicates must have a
  proxy on every client, so a `Spawn` that was never sent no longer passes.
- Not built: the shared event-stream diff in the Goal. Each client still compares a changed
  entity's event stream with its own records; the filtered state is shared, the diff is not.
  REPL-07's From REPL-20 note names it as the first extra lever.
- Not tested: the `TooBig`, `Failed` and encode-error retries (the test layout's `events` limit
  is 256 KB and nothing injects a send failure), and no bench measures spawn and despawn churn.
  Since covered for `Failed` on `Spawn`, `Despawn`, `EventState` and `Ownership` by
  `failed_reliable_sends_are_retried` (`tests/relevancy.rs`:604), through `faults::inject`.
- Bench (release, the same container, the same hour): `bench_repl_16x60` median 0.6 ms (means
  0.62 ms, and 0.63 and 0.66 ms on `main`). The profile split, from temporary timers that are not
  committed: gather 0.10 ms, the reliable checks 0.20 ms, the snapshot send path 0.33 ms; client
  receive 0.58 ms. The bench changes state and not membership, so its walk was already skipped by
  REPL-21's epoch check and its reliable cost is the per-client compare of 200 changed entities'
  event streams with each client's records. It is under the 1.0 ms re-plan line, so REPL-07 keeps
  its scope.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A6; record `reviews/done-sweep/REPL-20.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### REPL-21 Dense per-client records and the snapshot send path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | done |

**Goal.** The per-client snapshot path costs a few array or hash-slot reads per candidate, never a
tree search, in the layout P6 keeps, so REPL-07 can gate `bench_repl_16x60` at P3b.
- Each client's records (`acked`, `covered`, pending, oversize, flags) sit in a compact list, at
  most 16 bytes of hot fields each, found from a NetEntity index in O(1) (for example an
  open-addressed index → slot table sized to the client's entities), with the generation checked
  on every lookup. A cold side table may hold what the hot record does not.
- The server table and the state history's per-entity lookups (`born`, `changed_tick`, owner) are
  O(1) by index.
- `write_snapshot` copies a cached body word-wise, not per byte.
- A message's plan is built in wire order (groups by offset, then index), with no sort per flush.
- No behaviour change: wire version 2 is unchanged, every REPL-03 and REPL-04 test passes
  unchanged, and `tests/alloc.rs` still counts 0.

**Tests.**
- Every existing `euc_replication` test, unchanged.
- `reused_index_never_reads_the_old_record`: a despawned index reused with a new generation
  starts with no baseline on every client.
- `client_records_memory_at_p6_shape`: 150 clients with 8,000 entities each over 60,000 indices
  fit the spec's per-client views estimate (about 19 MB, 16 bytes per relevant entity), with the
  lookup table counted.

**Done when.** `cargo test -p euc_replication`; `cargo test -p euc_replication --release --test
bench -- --ignored` with its result and a profile split (send path, reliable checks, gather) in the
Built note; `cargo run -p xtask -- ci`.

**Review.** No per-candidate tree or map search remains on the snapshot path. It does not delay
REPL-08: both edit `server.rs`, and the second to merge rebases.

**Built (review).**
- `src/records.rs`: `Views` (a client's 16-byte hot records, an open-addressed index → slot table at most 3/4 full, and a cold side table for the `events` bookkeeping), `Table` and `ByEntity` (the server's tables by index), all generation-checked.
- `server.rs`: every per-candidate lookup on the snapshot path is an array read or a hash slot: the view's record, the server table, the state history (`born`, `changed_tick`, already by index) and the serialise-once cache's change position. The resent check is a flag on the record. Candidates are ordered by index, so `flush_plan` puts the plan in wire order with a counting pass over its offsets (kept largest first as they are added) and the round-robin wrap, with no sort; a debug assertion checks the order. REPL-07 replaced the counting pass with a sort of each message's plan, since priority order is not index order; its cost is REPL-35's.
- `wire.rs`: `write_raw` copies 64-bit words.
- Ticks in the hot record are their low 32 bits, read back against the newest tick sent. Whenever the send tick moves 2^30 past the last sweep (at once on a jump), `Views::raise_older` raises every `acked` and `covered` older than `now − 2^30` to `now − 2^30`, reading them against the previous send, so stored ticks stay within 2^31 of now and never alias. Raised, not cleared: an idle entity stays covered, and a raised `acked` is far outside the ring, so never a baseline (review M1).
- The walk looks each side up in the other and sorts only what it found; spawns and despawns go in NetEntity order as before. `Snapshot::entities` is now in index order (no test depended on the order).
- Tests: every existing test unchanged.
  - `every_payload_sent_is_pinned`: a digest of every payload three seeded sessions send (delta and full-state modes, 10% loss, spawns, despawns, index reuse, ownership, oversize), generated on `main` at cbcacbc3 before this change and unchanged by it (review M3). REPL-20 and REPL-07 reuse it; a deliberate change updates it with a note.
  - `a_change_after_a_2_pow_32_tick_jump_arrives` and its `+ 5` variant: an entity sent at t0 changes again at t0 + 2^32 (+ 5) and reaches every client with no nack. Both fail without the sweep.
  - `reused_index_never_reads_the_old_record` covers the reuse path: 3 clients, the old and new entity with equal state, the old baseline inside the ring, and every client gets full state. It cannot reach a stale record, since an index is freed only once every view dropped it, so the generation checks are pinned by unit tests: `table_and_by_entity_check_generations` (`Table` and `ByEntity`), `views_match_a_map` (40,000 random inserts and removes with reused indices against a `BTreeMap`) and `a_reused_index_replaces_the_old_record` (review M2).
  - `client_records_memory_at_p6_shape`, `write_raw_matches_a_bitwise_copy`, record and tick round trips.
- Bench (release, `cargo test -p euc_replication --release --test bench -- --ignored`, the same container, two runs each): `bench_repl_16x60` 0.7 ms a tick, from 2.6 ms on `main`. Profile split per tick: gather 0.10 ms (from 0.15), the `Spawn`, ownership and `EventState` checks 0.20 ms (from 0.95), the snapshot send path 0.36 ms (from 1.21). Client receive 0.62 ms (unchanged).
- Memory at the P6 shape: 25.6 MB, 21.3 bytes per relevant entity: 16 for the hot record and 5.3 for the lookup table at its 3/4 maximum load (review M4: a miss reads about 8.5 buckets, against about 32 at 7/8). The test bounds the total at 16 + 4 × 4/3 bytes per entity. The module spec's estimate is now about 21 bytes per entity, about 25 MB (delegated review call 1).

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): networking code review (module rule 4): met. A full read of the merged code on main cd2c9ecc:
  - `records.rs`: every lookup checks the generation; probing always ends, since the index is at most 3/4 full; deletion is backward-shift; 32-bit ticks are widened against the newest send and raised every 2^30 ticks.
  - `wire.rs` `write_raw`.
  - The snapshot path in `server.rs`: the sweep at :1409 to :1418, `settle`/`resolve`, `send_deltas`, `judge` and `flush_plan`.

  No `unsafe`. Acks, losses and nacks reach a record only through a lookup of the server's own flight or a generation-checked slot. No peer count allocates, and no peer value feeds an unchecked sum. Earlier review: `reviews/repl21-pr336-review.md` (recheck at 70379773, approved). Ruling: `reviews/done-sweep/batch15-ruling-a.md` A3.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-a.md` A3, marked with REPL-22 and REPL-24; the person check met (delegated); its release bench passed at cd2c9ecc in both runs (`ci-logs/done-sweep/extra-b15.log`:14 parallel, :62 and :95 alone), the parallel run's two failures being REPL-09's :639; the send-path docs now say REPL-07 replaced the counting pass with a sort; record `reviews/done-sweep/REPL-21.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### REPL-22 Netcode sinks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-08 | done |

**Goal.** Netcode takes decoded server state for chosen components, by ownership, instead of the
world: predicted components of owned entities go to the reconciler, and interpolated components
of the others go to interpolation buffers. Replication keeps every replicated component present
in the world. A sink owns a routed component's value.

**Steps.**
- `src/sink.rs`:

  ```rust
  pub trait ReplicationSink: Send + Sync + 'static {
      /// Asked once per registered component and per ownership at `add_sink`.
      fn accepts(&self, component: &RegisteredComponent, owned: bool) -> bool;
      fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>);
      fn remove(&mut self, world: &mut World, entity: Entity, tick: u64,
                component: ComponentNetId, why: SinkRemoval);
  }
  /// One decoded server value, borrowed for the call. Built only by replication.
  pub struct SinkValue<'a> { /* private */ }
  impl SinkValue<'_> {
      pub fn downcast_ref<T: Replicated>(&self) -> Option<&T>;
      pub fn component(&self) -> &RegisteredComponent;
      /// The full value's encoding, as the client history holds it; never the wire delta.
      pub fn encoding(&self) -> (u32, &[u8]);
      /// Differs from the last value handed for this (entity, component); true on a route's first.
      pub fn changed(&self) -> bool;
      /// The ownership the route used (read this, not `Owner`, inside the call).
      pub fn owned(&self) -> bool;
  }
  #[non_exhaustive]
  pub enum SinkRemoval { Server, Despawned, Rerouted }
  ```

- **`add_sink`.** `ReplicationClient::add_sink(Box<dyn ReplicationSink>) -> Result<SinkId,
  ReplicationError>` builds two routes per component (owned and not owned) by asking `accepts`.
  - The first sink that accepts wins, and unrouted components go to the world.
  - It is refused after the first `receive`, and past 255 sinks, with
    `ReplicationError::SinksClosed`.
- **Routing.**
  - A value at tick `T` uses the owned route when the client owns the entity at `T`: a pending
    `(o, at)` with `at <= T` gives `o`, otherwise the current ownership.
  - Snapshot-stream and event-stream components both route. A snapshot-stream component that
    arrives on `events` (oversize) keeps the snapshot rules.
- **Handover.**
  - A routed value is decoded on the stack by a new erased `decode_with`.
  - Every applied state hands each routed component present in it, as do every `EventState` of
    a routed component and every `Spawn` value.
  - One proxy's values from one state are contiguous, in component id order.
  - For one (entity, component), a value or removal older than the last one handed is not
    handed (`dropped_stale`).
- **The switch.** When an ownership switch applies, each component whose two routes differ
  changes route:
  - the old sink gets `remove(.., at_tick, .., Rerouted)`;
  - the new route gets the newest value the client holds, at that value's tick: a sink through
    `receive`, the world through `apply`.

  This happens unless the new route already received a value at or after `at_tick`.
- **Presence.**
  - On `Spawn`, and when a routed component appears, replication inserts the component into
    the world with the server's value, then hands it over.
  - While routed, replication never writes its value.
  - The server's removal calls `remove(.., Server)`, then removes the component from the world.
  - When the proxy goes (the server's `Despawn`, `reset`, or client code despawned it), every
    component a sink holds gets `remove(.., Despawned)`. When replication despawns the proxy,
    this comes before the despawn.
- **The record.** One record per (proxy, component) that any sink accepts in either table:
  `{ route, tick, bits, bytes }`, with its bytes reused in place.
  - It is created with the component's first value, and dropped on removal, despawn, unmap and
    `reset`.
  - `state(world)` reports a sink-routed component from its record, so `check_all` covers it.
- **Sinks cannot fail.** If a sink despawns its proxy, the rest of that proxy's state in this
  receive is skipped and the proxy is unmapped on the next one; the receive does not fail.
- **Counts:** `ApplyReport::routed` and `routed_removed`.

**Tests** (`tests/sinks.rs`).
- `sinks_receive_routed_components`: a test sink records `(entity, tick, component, value,
  changed)` and its removals with their reasons. It covers:
  - every applied state, including an unchanged routed component while another component of the
    entity changes;
  - `Spawn` values, with the component present in the world;
  - a server removal (`Server`, and the component leaves the world);
  - despawn and `reset` (`Despawned`);
  - unrouted components in the world;
  - a value the sink wrote to the world surviving later states;
  - `add_sink` refused after `receive`;
  - `check_all` every tick.
- `routes_follow_ownership`: owned and unowned sinks for one component, through a vehicle entry
  and exit, clean and at 10% loss with a clean settle.
  - The owned sink gets the state at `t`, and nothing before it.
  - The old sink gets `Rerouted` at `t`.
  - On exit with the entity still (no state after the switch), the unowned sink gets the newest
    value at the switch.
- `late_ownership_hands_over_at_switch`: the `Ownership` message is held until snapshots past
  `at_tick` have been handed to the old route. At the switch, the new sink gets the newest value
  and the old sink gets `Rerouted`.
- `sink_ticks_never_go_backwards`: reordered snapshots, and a switch with a late older state.
- `event_stream_components_route`: an event-stream component, and an oversize entity's
  snapshot-stream component on `events`.
- `routed_world_switch`: a component routed only when owned returns to the world on exit with
  the newest value, with no further state needed.
- A counting-allocator check: a steady receive with one routed component allocates no more than
  without it.
- Every existing test.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.**
- The sink path allocates nothing per value for a component whose decode does not allocate.
- A sink never sees a tick go backwards for one (entity, component).
- Replication never writes a routed component's value while it is routed.

**Built.** As specified, in `euc_replication`'s new `sink` module and `client`, with
`tests/sinks.rs` (new). `RegisteredComponent` gains two crate-private functions, `decode_with` and
`has`. These choices:
- A value equal to the record's, at the record's tick and on the same route, is not handed
  again. This happens for a `Spawn` and the snapshot of its tick in one receive, so the sink sees
  that state once.
- A state on the new route before the switch applies (the snapshot at `at_tick`, routed by
  ownership at its tick) tells the old sink `Rerouted`, stamped with the pending change's
  `at_tick` even when the state at it was lost and a later one came first. The switch then finds
  the record already on the new route and hands nothing (#335 review, M3).
- An `events` message for a mapped proxy a sink despawned earlier in the same receive is skipped,
  like the rest of a snapshot state, so it cannot fail the receive (#335 review, M4).
- The record's tick guard sits under the per-entity state tick and the ordered `events`, so no
  wire sequence reaches it. `a_sink_never_sees_an_older_tick` drives it directly.
- `tests/common/raw.rs` now holds the hand-made-message client (`RawServer`, with `ready_with`
  for adding sinks before the first receive) and the message builders. It moved out of
  `handshake.rs`, which `sinks.rs` shares it with.
- `tests/alloc.rs` runs the routed and world fixtures. Both allocate the same per receive
  (14,680 over 200 receives of 2 clients), and an extra copy per routed value fails it.
- `a_sink_that_despawns_its_proxy_cannot_fail_the_receive` and
  `a_sink_despawn_before_an_event_state_cannot_fail_the_receive` cover the sink rule;
  `event_states_route_by_ownership_at_their_tick`, `rerouted_is_stamped_with_the_switch_tick`,
  `a_proxy_client_code_despawns_is_despawned_for_its_sink` and
  `the_first_sink_that_accepts_wins_and_sinks_are_capped` pin the rest (13 tests in all).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-a.md` A1, marked with REPL-21 and REPL-24; record `reviews/done-sweep/REPL-22.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### REPL-23 Client history arenas, change events and the client allocation gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | REPL-22 | done |

**Goal.** A steady client receive allocates nothing. The spec's `Replicated<T>` change events
(item 14) exist for the types that ask for them.

**Steps.**
- The client history becomes a ring of `ring_ticks` per-tick arenas with a reused per-entity
  index, reclaimed as ticks leave the ring; `Staged` decodes into a reused scratch arena (R4).
- The sink record (REPL-22) moves into the reused per-entity index, and its bytes into the
  arenas. For snapshot-stream components it may refer to the newest held state instead of
  copying it.
- `ReplicationClient::notify::<T>()` (before the first `receive`) turns on `Replicated<T> {
  entity, net, tick }` for `T`, and `NetRemoved` for it; with none registered, no change event is
  sent. Events go after the whole message applies.

**Tests.** `tests/alloc.rs` gates a steady client receive at **0 allocations in total** (world and
event queues included): 4 clients, 200 entities, 20 value changes a tick, no structural change, no
`notify`, one component routed to a test sink, 400 warm then 200 counted receives a client. It
reports, without gating, a structural-change fixture and a `notify` fixture.
`replicated_events_fire_on_change_only`. Every existing test.

**Done when.** `cargo test -p euc_replication`; `cargo test -p euc_replication --release --test
bench -- --ignored` with the client receive mean in the Built note; `cargo run -p xtask -- ci`.

**Review.** The client gate counts everything; nothing is exempted by category.

**From REPL-33 (its ruling's N5).** A client-side heal, as a defence against a server path that
breaks REPL-33's rule: when a `Spawn` applies at tick T and the client pruned a buffered state of
that entity newer than T, it sends a `SnapshotNack` for it (the existing nack path; no format
change). Not required by REPL-33.

**From REPL-07.** Gather took 62 µs a tick on `bench_repl_16x60` at P3b, for 200 changes: about
300 ns a change, shared by every client. Its cost sits in the gatherer and change iteration, so it
is this WP's (arenas and change events), not the budgeter's.

**From the REPL-08 done review** (`reviews/done-sweep/batch14-ruling-a.md` A2, N1). When the client replaces an entity's `pending` owner change, it does not remove the old `(old_at, net)` entry from `owner_due` (`client.rs`:1523). Fix when the file next changes (XS): `owner_due.remove(&(old_at, net))` when `pending` is replaced.

**Built (review).**
- **Arenas.** `src/client/history.rs`: one arena a tick of the ring (`tick % ring_ticks`), each its components and encodings; per entity a sorted deque of `(tick, place)` (24 bytes an entry) that starts at 8 entries, grows to 32 when full, then doubles, capped at the ring plus two, and keeps its capacity when the entity leaves (review S2). So an entity costs 192 bytes of index, 768 once it has held more than 8 states at once, and at most 24 × (ring + 2): 3.1 KB at the default ring of 128, 12.3 KB at the largest a server may announce (512), for one that changed nearly every tick of the ring. Each held state is bytes the server sent inside the ring, so a hostile server grows an index no faster than it fills the arenas; the entities it can make a client hold are 1,024 unmapped (`MAX_BUFFERED`) and, as before this WP, any number of mapped proxies. A tick that needs an arena whose tick left the ring reclaims it: a state there that is still its entity's newest moves to a kept store (pooled slots), and any other leaves its entity's index. A state is held while it is in the ring or is its entity's newest, as the spec says; one older than the ring is no longer kept as a baseline just because nothing newer reached the entity. `Staged` decodes into a reused `Decoded` (entities, components, bytes, the sorted entity list for the duplicate check and a delta's flags), and a `Spawn` applies a buffered state through a reused copy.
- **Gate.** `tests/alloc.rs` `a_steady_client_receive_allocates_nothing`: 4 clients, 200 entities, 15 `Position` changes a tick in the world and 5 `Pose` changes routed to a test sink, 1,000 warm and 200 counted receives a client, each receive's schedule run (which flips the event queues) counted too, less that run's own cost on an empty world (euc_ecs's sync list, one allocation a run, not the receive's): **0** (it was 145 a receive; the history and its decode were all of them). The warm-up is longer than the WP's 400 because indexes grow to their peak (review S2); with 400 the growth left 4 allocations in the counted window. Reported, not gated: a spawn and a despawn a tick, 30,788 in 800 receives; change events on for both components, 14,552 (each ECS event is a box). `steady_send_allocates_nothing` still reports 0 a receive.
- **Change events.** `ReplicationClient::notify::<T>()` before the first `receive` (`NotifyClosed` after it, `ComponentNotRegistered` for a type not in the registry) turns on `NetReplicated<T> { entity, net, tick }` and `NetRemoved { entity, net, component, tick }` for `T`. They are held until the message that carried them has applied and dropped if it failed. A value counts when the world's changes (`apply` returns true), when a routed value's record changes, or on a `Spawn`; a removal counts when the proxy stays (a despawn sends `NetDespawned` only). `NetReplicated` is the spec's `Replicated<T>`: the derive trait has that name in the same crate. Test: `tests/notify.rs` `replicated_events_fire_on_change_only` (spawn, same value, new value, a stale state, removal, a despawn, and a client with none on), `notify_refuses_a_type_not_registered`.
- **REPL-33's N5.** A buffered state the prune drops is remembered (at most 1,024 entities); a `Spawn` older than it, with nothing newer held, asks for full state in the same receive's `SnapshotNack` and counts `pruned_heals`. `tests/notify.rs` `a_spawn_older_than_a_pruned_state_asks_for_full_state`; `tests/delivery.rs` `the_client_heal_corrects_a_held_spawn_without_the_rule` shows it corrects REPL-33's case with the server rule off, so every REPL-33 case with the rule on runs with the heal off (`faults::set_pruned_heal_off`) and asserts `pruned_heals` stayed 0, and `without_the_rule_a_held_spawn_leaves_the_client_behind` turns both off (review S1): `head_of_line`, `a_spawn_held_at_the_front_of_events_is_corrected`, `a_quiet_entity_gets_one_full_state_once_its_spawn_is_delivered`.
- **REPL-08 N1.** A replaced pending owner change removes its old `owner_due` entry: `a_replaced_owner_change_leaves_the_queue`.
- **History tests (review point 1).** `src/client/history.rs`: `a_reclaim_keeps_the_newest_state`, `a_state_older_than_the_ring_is_gone_unless_it_is_the_newest`, `a_stale_owner_entry_after_remove_and_reinsert_is_skipped`, `an_index_grows_with_its_states_and_stops_at_the_ring`. `src/client/tests.rs` `a_late_delta_against_a_baseline_older_than_the_ring_applies_nothing`: a late message's delta against a baseline inside its own ring but older than the client's counts `missing_baseline` and applies nothing; only the newest message nacks, so the same delta there asks for full state. `a_failed_message_drops_its_change_events` (N4).
- **Waived and filed.** The Step moving the sink record into the index is waived by the delegated review (2026-11-23): the record stays in `Sinks::records`, per entity and component, its bytes reused in place, and the gate shows a steady routed receive allocates nothing. It costs one copy of each routed component per entity, which referring to the newest held state would have saved. The REPL-07 note on the server's gather (62 µs a tick) is server-side, which the client arenas do not reach: it is [REPL-39](#repl-39-server-gather-cost).
- **Bench.** `cargo test -p euc_replication --release --test bench -- --ignored`, same machine, against main a16e453 run after it (`ci-logs/p4m/repl23-bench.log`): client receive mean `bench_repl_16x60` 0.214 ms (0.293 before), `bench_repl_16x60_unbudgeted` 0.372 ms (0.598 before). Candidates, writes and bytes a client are identical, so the wire is unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, with every ask of `reviews/p4m-b3c-pr641-review.md` carried on main; record `reviews/done-sweep/REPL-23.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.


### REPL-24 Owned entities in every snapshot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-08 | done |

**Goal.** Each entity a client owns is a candidate in every snapshot to that client, written as an
empty delta when unchanged, so prediction gets a server state every tick (NETC-03). No wire change.

**Steps.** The owned-candidate rule replaces "while `covered != acked`" for owned entities, under
REPL-08's cap of 8 a client a tick in round-robin order (`owned_resends_deferred` counts the rest).

**Tests.** `owned_entities_are_in_every_snapshot` (an unchanged owned entity reaches its owner's
sink each tick, and no other client sees an entry); every existing test; the server alloc gate
stays at 0.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Unowned entities keep the empty-delta skip.

**Built (review).**
- Each view keeps a sorted `owned` list: an entity joins on its `Spawn` with the owned bit or on an owner change to the client, and leaves on its `Despawn` or an owner change away. Its entities are candidates every tick in delta mode.
- In `send_deltas` an owned entity is never skipped as unneeded or as an empty body: it goes as an empty delta entry (or full state when no baseline is in the ring) every tick. Up to 8 owned entries go a client a tick; an owned entity that needs nothing is deferred past that (`owned_resends_deferred`) and comes round again by the round-robin cursor. Owned entities with a change still go past the cap, as before. Unowned entities keep the empty-delta skip. The full-state mode is unchanged.
- Tests: `owned_entities_are_in_every_snapshot` (2 clients: the owner's sink gets the unchanged value every tick, `owned: true`; the other client gets no entry and its sink nothing); `owned_entities_beyond_the_cap_take_turns` (12 owned entities: 8 entries a tick, each entity at least twice in 6 ticks; fails without the owned list). Mutation: without the owned rule, `owned_entities_are_in_every_snapshot` fails.
- Existing tests changed on purpose: `late_loss_notice_converges` and `a_quiet_tick_encodes_nothing` expected nothing on a quiet tick; they now expect exactly the owned entries (each client's owned entities that fit a snapshot, at most 8). REPL-21's byte pin changes its two delta-mode digests (the full-state digest is unchanged), with the old values kept in a comment. `tests/alloc.rs` still counts 0.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-a.md` A2, marked with REPL-21 and REPL-22, whose files its commit edits; record `reviews/done-sweep/REPL-24.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### REPL-25 Owner precision profile

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REPL-24, NETC-12 | done |

**Goal.** Predicted fields (marked by NETC-12's `predicted` attribute) go lossless to their
owner, so a corrected client carries no quantisation error and prediction tolerances can drop
below the codec's step. Other clients keep the quantised codec. From the PR #337 review of
NETC-03.

> **From NETC-12's review.** This relaxes NETC-12's derive rules (a tolerance at least the
> step; a quantised field needs a tolerance) for owner-lossless predicted fields. Values that
> can still arrive quantised (a predicted entity the client does not own yet, which NETC-03's
> sink also routes to the reconciler) keep them. A runtime check of nested quantised fields can
> use reflection's `net.*` attrs at `Prediction::register`.

> **From the review of #364 (GAME-13).** `euc_gameplay_net` stores its quantised pawn mirrors on
> their codec grid (`on_grid`) as an interim fix for owner mispredictions, which ties gameplay
> to the wire format. Once the owner gets exact values this WP removes that grid: the mirrors
> store exact values, `on_grid` and its range constants go, and GAME-13's tests still show no
> rollbacks on a clean link.

> **From the review of #408 (ACHT-11).** The server's motion record
> (`gameplay_net.record_motion`) reads a pawn's feet from its `NetPawn` mirror, which is on the
> codec's 2^-10 m grid inside ±1024 m today. When this WP gives the mirrors exact values, or a
> large world leaves that range, the record must move with it to the step's exact pose.

**Tests.** An owned predicted component round-trips bit-exact to its owner and quantised to
everyone else; the wire digests are re-pinned on purpose.

**Done when.** `cargo test -p euc_replication -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** No owner-only precision reaches a client that does not own the entity.

**Built (review).** On `reviews/repl25-plan.md`, with these choices made in the build:
- **The marker.** `#[replicated(owner_exact)]`, a bare flag (`ReplicatedKey::OwnerExact`, a new
  `ValueKind::Flag`; `owner_exact = …` is refused), in `ReplicatedDesc` and the schema hash
  (`SCHEMA_ENCODING` 3: a byte for the flag, and the exact codec's two sizes or a 0). It marks the
  component, not fields: every quantised field in it goes exact to the owner. NETC-12's
  `predicted` attribute is not what turns it on, so a type opts in where the plan's reflection
  read would have needed a runtime check.
- **The codec.** `NetCodec` gains `EXACT`, `MAX_EXACT_BITS`, `MAX_EXACT_DELTA_BITS` and
  `encode_exact`, `decode_exact`, `encode_delta_exact`, `decode_delta_exact`, defaulting to the
  shared form. The derive sends a ranged `f32` as its 32 bits, compares floats by `to_bits` in
  exact deltas (a last-bit change or `-0.0` is a change), and reaches nested types and enum
  variants through their exact calls. Each of the registry's codec functions is a pair, shared
  and exact (so the plugin code-pin table gains no rows); the exact one is used only for a
  snapshot-stream component with the flag and an exact form (`ExactSizes`).
- **The wire, version 6.** The plan expected the owned bit to ride each snapshot entry; it rides
  only `Spawn` and `Ownership`. So every full body starts with an `exact` bit, a delta inherits
  its baseline's, and the client stores it with each state (`StateRef`, `Staged`, sink
  `Record`/`SinkValue::exact`). A baseline whose exactness differs from the target (the owner
  changed) is not used: the entity goes as full state.
- **The server.** A second `StateHistory` holds exact encodings for owner-exact components on
  entities with an `Owner`; it is filled in the same gather, mirrored on spawn and despawn, and
  re-encoded on an owner change. A send to the owner substitutes them (`filtered`); the judge,
  the resent loop and dormancy take the newer of the two histories' changed ticks for an owner.
  Spawns, `EventState`, the full-state oracle and replay records stay quantised; an owner gets
  exact values from its next snapshot.
- **Prediction (NETC-12's rules).** The derive now requires `#[replicated(owner_exact)]` on a
  type with a quantised predicted field and takes tolerances below the step. A game that predicts
  entities it does not own keeps tolerances at least the step for them (documented).
- **Gameplay.** `NetPawn`, `NetAimStance`, `NetWeapon` and `NetProjectile` are `owner_exact` and
  store exact values: `on_grid`, `PROJECTILE_POSITION_RANGE`, `PROJECTILE_VELOCITY_RANGE`,
  `BLOOM_RANGE` and `RECOIL_RANGE` are gone. GAME-13's scenes still show no rollbacks on a clean
  link. ACHT-11's motion record reads the mirror, which is now the step's exact pose.
- **Tests.** `tests/owner_exact.rs`: the owner's sink gets bit-exact values and every other
  client the quantised encoding byte for byte, on a clean link and through loss and an owner
  change; the registry reads the flag. `net_codec_derive.rs`: exact round trips and deltas for
  structs, nested types and enums, last-bit and signed-zero changes. Mirror tests check the
  owner gets the value exact and others the grid.
- **Re-pinned on purpose:** both empty hashes and the golden schema, the wire digests in
  `tests/deltas.rs` (old values in comments), the bandwidth goldens, the replay golden and fuzz
  seeds, the duel capture golden in `euc_netcode`, the gameplay registry's schema hashes, and the
  anti-cheat scenes' end positions, which leave the 2^-10 m grid.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1025, reviewed and approved there. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### REPL-26 Hide with the parent (`NetRelevancyParent`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06, REPL-14, GAME-41 | done |

**Goal.** A carried entity is relevant to a client exactly when its carrier is, under every
policy, so a policy that hides a pawn does not leak it through its weapon (GAME-41's `place_of`
gives a carried weapon its carrier's place). Filed by the ACHT-03 ruling
(`reviews/acht03-plan-review.md`, R1); planned in `reviews/repl26-plan.md` and ruled in
`reviews/repl26-plan-review.md` (approved with C1 to C3).

**Tests.** A child is relevant exactly when its parent is, through enter, leave, grace and
removal; a policy that drops the parent drops the child and is never asked about it; the owner
and forced clients hold a child whose parent is hidden; a pending parent withholds the child but
for its owner, then falls back; a hidden pawn's weapon never reaches another client.

**Done when.** `cargo test -p euc_replication -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** No path sends a child to a client its root is hidden from but the owner and forced
paths.

**Built.**
- **The component.** `NetRelevancyParent(Entity)`, server-only, gathered with the placement
  inputs. The server resolves every parented entity's root when entities, origins or parents
  change, or one is pending (`resolve_links`), and stores it on the entity's placement, so the
  relevancy pass never walks a chain. It follows up to `MAX_PARENT_DEPTH` (4) levels.
- **The rule.** A parented entity is never a candidate, spatial or in grace, and no policy judges
  it. After the next set is built, each root's children join it with the root's weight, so they
  enter, take grace and leave with it in the same send. The owned and forced paths still add a
  child directly. A parent beats a global class (Q1: a game that wants a carried objective seen
  globally does not parent it, or replicates a global marker).
- **C1, pending.** A parent that is alive with `NetReplicate` but no NetEntity yet is pending:
  the child reaches only its owner and forced clients, for at most the despawn grace in ticks,
  then counts as missing.
- **Missing.** A parent that is gone or not replicated, a cycle, or a chain past depth 4: the
  child follows the ordinary rules and the server warns once per entity (fails open).
- **C2, order.** `Spawn`s go in NetEntity order on the reliable channel, so a child can reach a
  client before its parent when the parent's index is higher or a blocked write holds it. The
  client tolerates that: `euc_gameplay_net` resolves a weapon's carrier by NetEntity each frame
  (`pawn_of`) and skips a weapon whose carrier it does not hold. The networked test forces one
  of pawn 1's weapons relevant to client 0 while pawn 1 stays hidden, and client 0 holds it.
- **C3, drops.** `euc_gameplay_net` sets the component on each replicated weapon at
  `make_networked_weapon` and keeps it in `publish_interest` every tick on the carrier, which is
  `NetWeaponOf`'s pawn, else `Weapon::owner` (networked weapons reload the owner from
  `NetWeaponOf` each tick, so that is the source of truth). It goes in the tick the carrier is
  gone, not replicated, or the weapon itself.
- **Diagnostics.** `RelevancyExplanation` gains `root` and `parent_pending`, and lists no
  policies for a parented entity.
- **What else takes a carrier's position.** In `euc_gameplay_net`, `place_of` gives a carrier's
  place only to a weapon with no transform. Projectiles have their own (`ProjectileShot`), pawns
  their own; nothing else replicated is placed through another entity today.
- **Tests.** `euc_replication/tests/relevancy.rs` (7 new: together through grace and removal,
  the policy drop, owner and forced, global and a 2-level chain with the explanation, missing
  and cycle, pending then missing, spawned together); `euc_gameplay_net/tests/relevancy_parent.rs`
  (a hidden pawn's weapons never reach another client over 10 s of firing and swapping; a dropped
  weapon reaches the client it lies by while its carrier stays hidden; a forced weapon of a
  hidden pawn arrives first); `euc_replication/tests/alloc.rs`'s spatial send now parents every
  fifth entity and still allocates nothing in a steady tick (link bookkeeping is a sorted `Vec`
  reused in place).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 18, reviewed in `reviews/repl26-pr391-review.md`; record `reviews/done-sweep/REPL-26.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### REPL-32 A client keeps a state the server stopped counting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-21 | done |

**Goal.** Under loss a client could end on a state the server's view no longer has, for good: a
removed component kept, an owner-only one kept after ownership moved. Found by REPL-10 while
widening `convergence_under_loss`; on the P3b → P4 gate. Plan and ruling:
`reviews/repl32-plan.md`, `reviews/repl32-plan-review.md` (C1 to C9).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22, recording what `reviews/repl32-pr423-review.md` accepted). `cargo test -p euc_replication`, with `convergence_under_loss` at 160 seeds a rate and the six route tests at 48 seeds each; `cargo run -p xtask -- ci`.

**Built (review).** The server keeps one invariant, stated in the code: never count an entity
covered without a send while a state newer than `acked` may be in flight. Four holes broke it, each found by the seed named.

- **A loss is a guess.** The snapshot send's shortcut (an empty delta against `acked`, with
  `covered == acked`, marked covered with no send) read `covered == acked` as "nothing newer is
  in flight". After a loss `resolve` puts `covered` back to `acked`, but the "lost" datagram can
  still arrive. Its ack never reaches replication: transport ignores an ack for a packet it has
  declared lost, and `settle` skips a flight already settled. So the server never learns the
  client holds it. Seed 1138 at 30% loss.
- **An owner's sends.** `flush_plan` leaves `covered == acked` after each owned send so it
  resends. When ownership moves away and the non-owner state equals the acked one, the shortcut
  fired with the owner's states in flight, and `judge` dropped an entity with nothing newer than
  its covered state. This needs no loss on the server-to-client path: only that the owner's
  acks are not counted before the move. Seed 1317 at 30% loss.
- **A `Despawn` dropped the next stay's state (client).** The plan's route list called a
  relevance leave and re-enter safe; it was not. A `Despawn` dropped every state held for the
  entity, including one of its next stay that had overtaken the `Despawn` and `Spawn` on
  `events` and been applied and acked; the `Spawn` then made a proxy with its older state. Seed
  16 of the every-route test at 30% loss, with the first two fixes in.
- **A flight from before a `Despawn` made a baseline (server).** A snapshot flight sent before
  the `Despawn` could still be acked after the entity came back with the same `NetEntity`, and
  become a baseline the client had dropped with its proxy. Seed 27 of the leave and re-enter
  test at 30% loss, with the first three fixes in.

The fixes, with no wire, handshake, `Hello` or `DisconnectReason` change:

- `Hot`'s `RESENT` bit becomes `UNSETTLED`, kept across sends: set by a send to the owner and by
  a loss guess, cleared by a send to a non-owner (that state is then the newest sent, and its
  ack or loss settles the rest). The shortcut requires it clear; `judge` counts a non-owned
  unsettled entity as needing a send. No bit is taken from the cold-slot index, so `MAX_COLD`
  is unchanged.
- The client's `Despawn` at tick D keeps the states held for the entity from after D, buffered,
  for the next `Spawn`'s existing "applied if newer" step, and drops the rest, D included. In one
  send the server writes `Despawn`s, then `Spawn`s, then the snapshot, and a despawned entity
  leaves the client's records before the snapshot is planned, so no state of the ended stay is
  at or after D. What is kept is bounded as any state held without a proxy: `prune` frees it
  after a second or past `MAX_BUFFERED` entities, with or without a `Spawn`, and one entity
  holds at most the ring.
- The server marks every snapshot flight member of an entity it sends a `Despawn` for as
  dropped, so its ack makes no baseline. The entity's next stay starts with no baseline and a
  full state. For REPL-10: a `SpawnBatch` entry is a `Spawn` on `blob`, so the same rule holds
  for an entity despawned and joined again, and the batch's own ack is what makes its
  snapshot baseline count (REPL-10's C2). For REPL-33: this closes the old stay's flights; what
  REPL-33 closes is the new stay acked before its `Spawn` applies, and either of its designs
  leaves this marking as it is.
- `SendReport::unsettled_candidates` and `unsettled_records` count what the fix adds.

**Tests.** `a_state_reported_lost_that_arrives_late_is_corrected` (seed 1138) and
`an_owner_s_states_in_flight_when_ownership_moves_are_corrected` (seed 1317);
`an_ownership_move_at_no_loss_takes_back_what_the_owner_saw` (no loss, 100 ms each way);
`an_unchanged_entity_whose_owner_acks_were_lost_is_corrected` (the owner's acks lost, nothing
changed); `a_nacked_entity_left_with_nothing_still_gets_its_state`;
`a_state_that_overtook_its_despawn_and_spawn_is_kept` (the boundary, a state at the `Despawn`'s
tick, two leaves and re-enters inside one resend delay, a `Despawn` with no `Spawn`, and the
stale drop the fix relies on); one test a route at 30% loss with values from small sets, 48
seeds each, in `tests/relevancy.rs` (values and removals, despawns, ownership, leave and
re-enter, team changes, every route at once); `unsettled_records_are_a_small_share`.
`convergence_under_loss` goes from 32 to 160 seeds a loss rate (about 45 s in a debug build on
4 cores; 32 took 9 s).

**Counts.** `convergence_under_loss` at 640 seeds a rate: on `main` 0 of 640 fail at 10% loss
and 7 of 640 at 30% (1138, 1196, 1317, 1399, 1440, 1506, 1533); after, 0 of 1,280. The route
tests: with the server fix alone, seed 16 failed; with the client fix too, seed 27 (leave and
re-enter); after all three, 0 of 400 seeds a route. Log: `ci-logs/repl32-seeds.log`.

**Cost.** The pinned churn (three clients, 400 ticks, delta mode), before and after:

| Loss | Seed | Records | Bytes a client | Added records |
|---|---|---|---|---|
| 10% (pinned) | 21 | 5,183 → 5,186 | 89,144 → 89,150 | 4 |
| 10% (pinned) | 7 | 4,229 → 4,232 | 99,725 → 99,905 | 6 |
| 0% | 21 | 5,141 → 5,144 | 88,099 → 88,103 | 5 |
| 0% | 7 | 4,177 → 4,180 | 98,741 → 98,801 | 6 |
| 1% | 21 | 5,143 → 5,145 | 87,732 → 87,735 | 3 |
| 1% | 7 | 4,183 → 4,186 | 98,491 → 98,664 | 6 |
| 30% | 21 | 5,297 → 5,308 | 94,520 → 94,538 | 13 |
| 30% | 7 | 4,329 → 4,347 | 102,730 → 102,345 | 14 |

At 0% loss the churn moves ownership, which is where its added records come from. The added
records are not the difference in records exactly: an added record moves a baseline, and later
deltas are written against it. Once settled nothing is added
(`an_ownership_move_at_no_loss_takes_back_what_the_owner_saw` asserts no record on a quiet tick).

**Pins.** Only the two delta-mode digests of `every_payload_sent_is_pinned` move, as approved
(ruling (a)); the full-state digest, the bandwidth goldens, both replay goldens and the oracle
digests do not. The recorder keeps no acked or covered state for a viewer, so it is not exposed.

**Mutations** (`ci-logs/repl32-mutations.log`), each caught by a named test: the shortcut
ignores the flag; a loss does not set it; an owned send does not set it; `judge` does not add an
unsettled entity; the flag is never cleared; an owned send clears it; the client's `Despawn`
drops every held state; a flight from before a `Despawn` still makes a baseline; the client
keeps a state at the `Despawn`'s own tick.

**Not in this WP.** REPL-33: `prune` frees a buffered state after a second, so a `Spawn` held
up longer than that on `events` ends the same way. Built in REPL-33.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A7, with the Done when line added from `reviews/repl32-pr423-review.md`; record `reviews/done-sweep/REPL-32.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### REPL-33 A snapshot counts only once its entity's `Spawn` is delivered

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-32 | done |

**Goal.** A client can never be counted as holding a state of an entity whose `Spawn` it has not
applied. Before this, the client kept a state that overtook the `Spawn` for one second
(`prune`); a `Spawn` held up on `events` for longer left the client on the `Spawn`'s older state
while the server counted the newer one acked, for good. Not only a re-entry: any `Spawn` behind
a stalled `events` message. Filed by REPL-32's ruling; on the P3b → P4 gate. Plan
`reviews/repl10-repl33-plan.md`; ruling: the addendum to `reviews/repl10-plan-review.md` (GO
with A1 to A10).

**Built (review).** One rule, in the server: **a snapshot sent while its entity's `Spawn` is
undelivered makes no baseline.** No wire, handshake, `Hello`, `DisconnectReason`, schema or
replay change; the client changes nothing.

- **Delivered, not acked (A1).** A client acks an `events` message when it arrives and applies
  it only after every earlier one. Transport's new `Connection::delivered_below(channel)` is the
  oldest message on a reliable ordered channel not yet delivered, read from the channel's unit
  queue: every message below it is acked, and so is every earlier one. The answer does not
  depend on transport's 16,384-message ring of message states, so a `Spawn` held through a
  long stall is still delivered once `events` recovers (the review's F1).
  `Connection::is_delivered(channel, id)` answers the same per message; on an unordered or
  unreliable channel it is `is_acked`, and its `Unknown` is never taken as delivered.
- **The list.** A view keeps `undelivered: Vec<(NetEntity, MessageId)>`, sorted by entity: one
  entry for each spawned entity whose `Spawn` is undelivered, added when the `Spawn` is sent,
  removed when it is delivered (checked at the top of each send, one comparison with
  `delivered_below` an entry in one `retain` pass) and when its `Despawn` is sent. It is
  bounded by the relevant set and allocates nothing in a steady send.
- **Decided at send (A3).** A snapshot member written while its entity is listed is created
  dropped; its ack never makes a baseline, whenever it comes back.
- **No forced sends in the window (A2).** `UNSETTLED` is set at the `Spawn` and `flush_plan`
  keeps it while the entity is listed; `judge` does not make a listed entity a candidate for it
  alone. A changing entity sends what it sends today, as full states, since it has no baseline;
  a quiet one sends nothing in the window. After delivery the flag works as REPL-32 has it, so
  exactly one record follows (`SendReport::spawns_delivered` counts the deliveries).
- **One stall rule (A4).** An `events` message a client has not been given, tracked by a
  probe, older than `RELIABLE_STALL_TIMEOUT_S` (10 s, `net.timeout_s`'s default) ends the
  connection with `DisconnectReason::Timeout`, logged once and counted in
  `SendReport::reliable_stalls`. The probe is the first `events` message sent while there is
  none; when it is delivered, the last `events` message sent becomes the probe at once if it is
  undelivered (the review's F2). Every undelivered message is then at or before it and was sent
  after the old probe, which was delivered within the timeout, so the oldest undelivered
  message ends the connection within 2 × 10 s, whether or not anything more is sent.
  Transport resends a reliable unit at least once a second, so an honest connection does not
  trip it; REPL-10 adds its unacked `SpawnBatch` to the same rule.
- **Full-state mode** is untouched: its payloads are byte-identical with the rule on and off
  under the same stall.
- **The REPL-32 review's N1.** The `Despawn` member drop walks the flights once a send for every
  `Despawn` of the send (`forget_gone`), not once for each.

**Tests.** `euc_transport`:
`an_ordered_message_acked_behind_a_missing_one_is_not_delivered` (a path that drops large
datagrams; the wrong channel or an unsent id is `Unknown`) and
`an_ordered_message_out_of_the_ring_is_answered_from_its_channel` (F1). `tests/delivery.rs` holds `events` the same way, behind a large `EventState`, while
small snapshots and the `Spawn` behind it pass:
`a_spawn_acked_behind_a_held_message_is_corrected` (1.5 s) and
`a_held_spawn_three_seconds_long_is_corrected`;
`a_spawn_held_at_the_front_of_events_is_corrected` (the recheck: the `Spawn` itself, made large
by an event-stream component, is held 1.5 s at the front of `events` while the entity moves,
then goes quiet); `without_the_rule_a_held_spawn_leaves_the_client_behind` (the same run with the rule off ends
behind, so the test shows the defect); `a_quiet_entity_gets_one_full_state_once_its_spawn_is_delivered`
(nothing in the window, an event-stream change included, then exactly one full state);
`a_mass_enter_during_a_stall_stays_within_the_budget` (200 entities, a 3 s stall, a small
budget: no record only because unsettled in the window, at most one an entity after, within the
budget); `an_ownership_change_in_the_window_converges`; `full_state_mode_is_unchanged_by_the_rule`;
`events_held_past_the_timeout_ends_the_connection` and
`events_held_three_seconds_then_released_keeps_the_connection`;
`a_message_held_behind_a_delivered_probe_still_ends_the_connection` (F2: the probe delivered,
a later message held, nothing more sent; ends 10 to 20 s after the held message);
`a_spawn_whose_state_left_transport_s_ring_is_delivered_once_events_recovers` (F1: 17,920
messages push the `Spawn` out of the ring; not delivered while held, delivered after, the
entity settles and the connection stays);
`a_despawn_while_the_spawn_is_held_frees_its_entry`. `tests/relevancy.rs`:
`a_re_entry_while_events_is_held_converges` (spawn, leave, re-enter, all undelivered) and
`a_flight_from_before_a_despawn_makes_no_baseline_after_re_entry` (the REPL-32 review's N2:
REPL-32's M8 now fails a deterministic test). `with_the_delivery_rule_off_the_payloads_are_as_before_it`
is the pin proof.

**Cost.** The pinned churn (three clients, 400 ticks, delta mode), before (`main` after #423)
and after:

| Loss | Seed | Records | Bytes a client | Spawns delivered |
|---|---|---|---|---|
| 10% (pinned) | 21 | 5,186 → 5,306 | 89,150 → 90,006 | 119 |
| 10% (pinned) | 7 | 4,232 → 4,341 | 99,905 → 100,698 | 126 |
| 0% | 21 | 5,144 → 5,267 | 88,103 → 88,863 | 123 |
| 0% | 7 | 4,180 → 4,284 | 98,801 → 99,299 | 127 |
| 1% | 21 | 5,145 → 5,268 | 87,735 → 88,510 | 122 |
| 1% | 7 | 4,186 → 4,290 | 98,664 → 99,175 | 127 |
| 30% | 21 | 5,308 → 5,423 | 94,538 → 96,315 | 111 |
| 30% | 7 | 4,347 → 4,448 | 102,345 → 103,290 | 124 |

About one record a spawn, as ruled: 0.5% to 1.9% more bytes. The stall test (1.5 s held):
1,974 bytes to the client with the rule off, 2,090 with it on. An owned entity holds a place in
`OWNED_RESEND_CAP` for the window, as before its first ack.

VER-05's short soak (16 clients, 10 s, 1% loss) gives a report identical to `main`'s
(`ci-logs/repl33-short-soak.log`): no snapshot in it was sent while its entity's `Spawn` was
undelivered, so the rule did not fire there. The delivery tick of a join (16 clients, 2,000
entities, release): the send with 3,200 deliveries took 0.26 to 0.31 ms with one `retain` pass,
0.89 to 1.57 ms with `Vec::remove` in a loop (`ci-logs/repl33-f3-join-tick.log`); the join's
`Spawn`s are budgeted, so at most 200 a client resolve in one tick here.

**Pins** (delegated qa-lead, A8). The two delta-mode digests of `every_payload_sent_is_pinned`
and both bandwidth goldens move; with the rule off (`faults::set_delivery_rule_off`, compiled
only under `test-faults`, no setting or cvar) every one reproduces `main` after #423
(`ci-logs/repl33-pins.log`). The full-state digest, the replay golden and `repl_schema.json` do
not move.

**Mutations** (`ci-logs/repl33-mutations.log`), fourteen, each caught by a named test. In
transport: `is_delivered` ignores its channel's order (T1); it answers only from the ring (T2,
F1); `delivered_below` counts the oldest unacked message as delivered (T3). In replication: a
member is not dropped while listed (R1); a `Spawn` at `delivered_below` itself is taken as
delivered (R2); the entry is cleared at send (R3); the list is keyed on `is_acked` (R4); dropped
is decided at ack time (R5); candidacy is forced in the window (R6); `flush_plan` clears the flag
for a listed entity (R7); the stall timeout never fires (R8); a flight from before a `Despawn`
still makes a baseline (R9); a `Despawn` keeps the entry (R10); a delivered probe is not re-armed
from the last `events` message (R11, F2). R2 is caught by
`a_spawn_held_at_the_front_of_events_is_corrected`, added for it at the recheck
(`ci-logs/repl33-r2.log`); the stall fixtures before it held another message ahead of the
`Spawn`. Two are caught only by `every_payload_sent_is_pinned` (and the by-value run of it): R5
differs only when a member's ack is
processed after the next send's delivery check, which needs a snapshot reordered past a later
resend; R6 differs only when the held-back list judges a listed entity again, which the churn
reaches and the stall fixtures did not.

**Seeds.** `convergence_under_loss` at 640 seeds a rate and the six heavy-loss route tests at 400
seeds each: `ci-logs/repl33-seeds.log`. Seed 8 at 10% loss passes on its merits.

**Also in this PR, from TRAN-22's merge** (reviewer's ruling on the host change):
`euc_verify_harness::bench::host_header` (CPU model line, core count, a fixed calibration loop)
printed by the replication budget benches, and the REPL-09, TRAN-22 and TRAN-23 notes corrected
to "missed on a 2.10 GHz host, met on a 2.30 GHz host" with commits.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_replication -p euc_transport`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A4, with the Done when line added; record `reviews/done-sweep/REPL-33.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### REPL-36 Replay writer headroom in seconds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REPL-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the REPL-09 ruling (`reviews/done-sweep/batch15-ruling-a.md` A5). The replay writer's
hand-over pool is 8 buffers of 32 KB: at real time about 1.3 s of the spec model's stream (0.8 s for
the heavy fixture), and a sink that stalls longer (a cloud disk's fsync, a network sink) stops the
match's recording for good. Stopping, not stalling the tick, is the spec's rule, but the headroom
is a constant nobody chose against a stall budget, it is not reported, and no test pins it. Size
the pool by seconds of session at the measured raw rate, not a buffer count; declare the seconds
as a setting in `replication.settings.ron` (not `live` until read); report the pool's high-water
mark and the headroom in `ReplayStatus`; state in the module spec what stall a recording survives.

**Tests.** A sink stalled for less than the headroom, with ticks paced at the tick rate on a test
clock, keeps recording; one stalled past it stops once and says why.

**Review.** Networking code, a person's review (module rule 4).

**Spec.** [replication.md](../../modules/networking/replication.md) (replays).

**Built (review).** `repl.replay.headroom_s` (1 to 60 s, default 5, restart, `live: true`) sets how
long a stalled sink may hold the writer; `ReplayDesc::headroom_s` overrides it for one recording.
In `WhenBehind::Stop` the pool starts at 8 buffers and, once a second of stream has been handed
over, the writer thread sizes it to `ceil(headroom_s × raw rate / 32 KB) + 1` buffers (at most
1,024), making the new buffers itself, so the tick thread still allocates nothing. `Wait` mode keeps
its 8 buffers, since it waits instead. A recording that stops for lack of a buffer says
"the sink held it past the replay headroom (N s, M buffers)". `ReplayStatus` adds `headroom_s`,
`headroom_ms` (the seconds the spare buffers hold at the measured rate), `pool_buffers` and
`pool_high_water`. Tests in `replay/container.rs`:
`the_pool_is_sized_by_seconds_of_the_measured_stream`, and
`a_stall_inside_the_headroom_keeps_recording_and_one_past_it_stops_once` (a 3 s headroom at about
241 KB/s gives 24 buffers; a 2 s stall keeps recording, a 5 s stall stops once, 2 to 4 s in). The
ticks are paced by tick count against the measured rate, not by a wall clock. Still open:
- Networking review made (delegated, 2026-12-08, `reviews/done-sweep/batch38-ruling-a.md`).
- The first second of a recording still has only the 8-buffer pool (about 1 s of the spec model's
  stream), so a sink that stalls at the very start can stop it sooner than the headroom.
- The stall test was timing-dependent and the pool's size could vary by one buffer; REPL-44 fixes both. Confirmed at 356e91b5: 0 failures in 300 runs and in 600 under load.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK); security read `reviews/p4-pr927-postmerge-review.md`, its M1 built by REPL-43 (`reviews/p4m-pr943-review.md`), the stall test by REPL-44 (`reviews/p4m-pr938-review.md`); record `reviews/done-sweep/REPL-36.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693). Every dependency is `done`.

### REPL-37 Replication tooling follow-ups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-11 | done |

**Goal.** Off the P3b → P4 gate. Filed by the REPL-11 done ruling (`reviews/done-sweep/batch22-ruling-a.md` A9, F2), from three items
REPL-11 left open.
- The Goal's per-entity bandwidth (`by_entity_top20`), which was left out.
- The PR #389 review's N1: release `bench_repl` figures before and after the always-on
  per-component accounting.
- Its N2: the last relevancy policy verdict per (client, entity), under `tools`.

**Tests.** `client_stats` lists the top 20 entities by bytes; the verdict tool returns the last
verdict for a known pair and an error for an unknown one; the bench figures are logged.

**Spec.** [replication.md](../../modules/networking/replication.md) (agent surface).

**Built.** Each client's `Bandwidth` keeps snapshot bits by entity index beside its class and component counts, with the id each counts for (a reused index starts over), in `tools` builds only (PR #630 review S3): 16 bytes a slot up to the highest index sent to the client, about 1 MB a client at 60,000 indices, never shrunk, and nothing in a build without `tools`. `client_stats` lists `bytes_by_entity_top20` (`TOP_ENTITIES`, 20), largest first, empty without `tools`, and `repl_bandwidth` returns `by_entity_top20` (summed over clients from each client's top 20 when `connection` is left out). Under `tools` each client keeps the last verdict a relevancy policy gave each entity, with the policy and tick, read by `ReplicationServer::last_relevancy_verdict` and the new MCP tool `repl_last_verdict` (not found for an unknown connection or a pair no policy judged). N1, `bench_repl_16x60` at 5052a2c (release, 4-core Xeon @ 2.10 GHz cloud host, 7 interleaved runs of each build, `ci-logs/p4m/repl37-bench-5052a2c.log`, which prints the B and C patches): A, the commit as tested (test builds enable `tools`: class, component and entity counts), 0.725 to 0.899 ms, mean 0.787; B, without the per-entity count (what a build without `tools` runs), 0.696 to 0.770, mean 0.717; C, no accounting at all, 0.686 to 0.732, mean 0.705. The always-on class and component accounting costs nothing this bench can see (B against C); the per-entity count costs about 0.07 ms a tick in `tools` builds, within the spread of A's runs, which is one more reason it stays out of shipping builds. Tests: `tests/surface.rs` `bandwidth_is_by_component_and_class` (the top entities: the two in range, largest first, not the far pawn, the same in the tool and `client_stats`), `the_last_verdict_is_kept_per_client_and_entity` (a known pair, a pair no policy judged and an unknown connection) and `every_tool_keeps_its_contract`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REPL-37; record `reviews/done-sweep/REPL-37.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-38 Recorder-local net ids

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | REPL-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the batch 3 ruling J12 (`plans/p4m-b3-transport-plan.md`).
The replay recorder writes the server's net ids, and an index is reused only once every client
has been sent its `Despawn`, so a `Despawn` refused for backpressure, or a join in flight, gives
a respawn a fresh index and the clients reach the file (C7). Give the recorder ids of its own,
assigned in its own order and reused by its own rule, so the file depends on the server's world
alone; and map every `NetEntity` inside a recorded payload to them, so the file is
self-consistent (`NetWeaponBinding::pawn`, `NetProjectileSpec::shooter`, and any game's).
Plan: `plans/repl38-entity-refs-plan.md`; ruling, conditions E1 to E20 and tests T1 to T12:
`reviews/repl38-plan-ruling.md` (after the PR #691 review, B1 and B2).

**Crates.** `euc_transport` (the `EntityRefs` trait; `NetCodec` unchanged),
`euc_transport_macros`, `euc_replication` (ids, registry, recorder, the server's create order),
`euc_narrative` (one `EntityRefs` impl), and the tests of `euc_replication`, `euc_transport` and
`euc_gameplay_net` (whose dev-dependency on `euc_replication` turns on `test-faults`, so T12 can
refuse a client's `Despawn`s).

**Tests.** T1 to T12 of the ruling: `tests/replay.rs`
`a_reference_in_a_payload_reaches_the_same_entity_on_playback` (T1),
`a_file_with_references_does_not_depend_on_the_clients` (T2),
`the_file_does_not_depend_on_the_clients_or_the_network` and
`the_file_does_not_depend_on_the_servers_net_ids` with a second pawn at 95 (T3),
`a_reference_to_a_despawned_entity_reaches_nothing` (T5),
`the_recorder_gives_ids_in_the_order_the_server_created_them` (T7); `record.rs`
`an_index_is_retired_at_its_last_generation_and_no_id_is_issued_twice` (T6); `euc_transport`
`tests/entity_refs.rs` (T8); `compile_checks.rs` (T9); `tests/replay_alloc.rs` with a `Link`
component (T10); `registry/tests.rs` `a_hidden_entity_reference_is_refused_and_the_flag_is_not_schema`
(T11); `euc_gameplay_net` `tests/projectile.rs`
`a_replayed_duel_binds_weapons_and_projectiles_to_the_same_entities` (T12). T4: see Built.

**Done when.** The tests above, `tests/golden/replay.txt` unmoved, and `cargo run -p xtask -- ci`.

**Review.** Networking code, a person's review (module rule 4).

**Spec.** [replication.md](../../modules/networking/replication.md) (replays).

**Built.**
- **`EntityRefs`** (`euc_transport`): `ENTITY_REFS` and `map_entity_refs`, with no defaults. A
  supertrait of `Replicated` and `Rpc`, so a type that does not say is a compile error.
  `#[derive(NetCodec)]` implements it from the sent fields (an enum's active variant; never a
  `#[reflect(skip)]` field), and `#[net_entity_ref]`, read by the NetCodec derive only, marks
  `NetEntity` itself: `NetEntity`'s `TypeInfo` and every schema hash are unchanged.
  `no_entity_refs!` covers transport's primitives, `Vec3` and `NetObjectives`.
- **The registry.** Each component and RPC carries `entity_refs` and a decode, map and encode
  function; neither enters `schema_hash`, `class_table_hash` or `export_schema`. A second
  check at registration refuses a type that says `false` while its reflected fields reach a
  `NetEntity` (`RegistryError::HiddenEntityRef`, with the field's path); it is blind inside
  `Option`, arrays and `Opaque` types.
- **Ids.** The server keeps the order `create` made this send's entities (`created`); the
  recorder gives every one still held an id in that order, before any payload is mapped,
  whether or not its `Spawn` is written then (Decision 2). Entities held before the recording
  started get one at its first keyframe, by `Entity` bits. Lowest free index below 2^21, at its
  next generation; an index freed at a `Despawn` is free from the next send, and one whose
  generation reaches 1023 is retired (Decision 3).
- **Mapping.** Every recorded value of a flagged type is decoded, mapped and encoded again,
  never copied: `Spawn` state, `EventState` values, snapshot full and delta bodies, and multicast
  RPC arguments. A reference the recorder does not hold becomes `NetEntity::UNMAPPED`
  (`u32::MAX`), counted in `ReplayStatus::unmapped_refs`. A snapshot delta's base for a flagged
  component is its mapped value as recorded then, kept per entity, since mapping the server's
  state at that tick again could differ.
- **T4 (waived by the PR #703 review, `reviews/repl38-pr703-review.md`).** A game learns an
  entity's `NetEntity` only after the send that creates it (`assign` runs after the simulation),
  so a value cannot name an entity created later in the same send. In delta mode every created
  entity is born in history and written in the send that creates it, so reserving ids at creation
  and reserving them when the `Spawn` is written give the same ids on every path but one: a
  `Spawn` over the message limit, which is dropped and counted in `dropped_messages`. The order
  of reservation is what the tests pin: ids in server-`NetEntity` order, as at 1f575f7a, fail T3
  (`the_file_does_not_depend_on_the_servers_net_ids`, the second pawn at 95), and ids in `Entity`
  bits order, B2's, fail T7. Not written as its own test.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row REPL-38; record `reviews/done-sweep/REPL-38.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-39 Server gather cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-23 | done |

**Goal.** Filed by the REPL-23 review (`reviews/p4m-b3c-pr641-review.md`, point 4). REPL-07 found
gather took 62 µs a tick on `bench_repl_16x60` at P3b for 200 changes, about 300 ns a change shared
by every client, in the gatherer and change iteration, and gave it to REPL-23. REPL-23's arenas are
the client's, so the server's gather is still untouched. Measure it, and cut it where the gatherer
and change iteration spend it.

**Tests.** The bench prints gather's mean a tick beside the server mean, before and after.
`steady_send_allocates_nothing` stays at 0.

**Done when.** `cargo test -p euc_replication --release --test bench -- --ignored` with the gather
figure in the Built note; `cargo run -p xtask -- ci`.

**Review.** Networking code, a person's review (module rule 4).

**Built.**
- **Measured.** Under `test-faults` the delta gather times its parts and the bench prints them
  beside the server mean (`faults::take_gather_ns`; without the feature the clock is empty). At
  the base (`history.rs` at 365fd98, the NETC-49 commit before this one, the timing kept), on one
  cloud host, three runs alternating with the cut's: gather 90.6, 92.5 and 93.1 µs a tick, of
  which reading the ECS's changes 23.8 to 24.3, assigning NetEntities 0.5, encoding into the
  history 65.9 to 68.0, and the rest 0.4 to 0.6. Encoding was not the encoders: an instrumented run put about 68 µs a
  tick in `StateHistory::set`, about 300 ns over each of its 190 calls a tick, walking to the
  newest record of the component to compare it (a cache miss a step), against 16 µs in the
  encoders and 16 µs in the liveness check and scratch clearing.
- **Cut.** Each component's history keeps a 64-bit hash of its newest encoding (`CompHist::hash`,
  0 for absent, odd for any value), set on every write; `set` compares the hash first and walks
  to the record only when it matches, so a changed value, the common case, costs no walk. Equal
  encodings hash equal, so the result is unchanged; a collision only costs the full compare. The
  three runs after: gather 53.8, 57.8 and 54.9 µs a tick (encode 28.0 to 30.3), about 92 to 55,
  a 40% cut; candidates, writes and bytes a client are identical (3501, 1884, 64.0 KB/s), and the
  history's model test asserts `set` reports a change exactly when the value differs, so the wire
  is unchanged. Dropping the liveness check
  and the clearing measured within noise and is not in.
- **Not cut.** Reading the changes (about 22 µs) is `euc_ecs::changed_since` scanning each of the
  17 registered components' change stamps; it is the ECS's, unchanged here.
- **Tests.** `steady_send_allocates_nothing` stays at 0, and every `euc_replication` test passes.
  Bench: `cargo test -p euc_replication --release --test bench -- --ignored --exact
  bench_repl_16x60 --nocapture --features test-faults`, log `ci-logs/p4m/repl39-bench-2.log`
  (base and head named). An earlier log, `repl39-bench.log`, named a worktree base that is not
  in the repository; its figures (about 87 to 51) agree, and the PR review replaced it.

**Spec.** [replication.md](../../modules/networking/replication.md) (server data model).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REPL-39; record `reviews/done-sweep/REPL-39.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-48 How stale near pawns get in a crowd

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | VER-81 | todo |

**Scope.** Filed by `reviews/crowd-ruling.md`. With 100 players in one place a client's send budget is full
(`repl.budget_kbps_avg`), so updates are put off, and nobody has measured for how long. Measure the age of the newest state
each client has of every pawn within 100 m in `harness:crowd`, against the module spec's budget of two send intervals, and
say what it would take to meet it: the budget, the priority of near pawns, or fewer bytes for each.

## Module rules for implementers

1. The server is authoritative; clients never decide replicated state.
2. Full-state replication (REPL-03) stays as the oracle every optimisation is tested against.
3. Decoding hostile bytes never panics.
4. Networking code gets a person's review (phase 3 risk table).


### REPL-40 The replay writer's Wait mode parks instead of polling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-09 | done |

**Goal.** Filed by the #665 recheck (`reviews/p4m-b4b-pr665-review.md`, "New fix 2"). In
`WhenBehind::Wait`, the tick thread waits for a free buffer by polling `try_recv` with a 100 µs
sleep, since a blocking `recv` on std mpsc allocated on the tick thread (REPL-09's
`replay_alloc`). Park instead: store the tick thread's `Thread` handle in `Shared` at `start`
(which runs on the tick thread), have the writer `unpark()` it after returning each buffer, and
have the tick loop `try_recv` then `thread::park_timeout(1 ms)`. This wakes with no 100 µs
quantum and allocates nothing. `WhenBehind::Stop`, a live server's mode, never waits and is not
affected.

**Tests.** `tests/replay_alloc.rs` still finds no allocation on the tick thread, run beside busy
cores so the writer falls behind; a Wait-mode recording behind a slow writer still writes every
tick.

**Review.** Networking code, a person's review (module rule 4).

**Spec.** [replication.md](../../modules/networking/replication.md) (replays).

**Built.** As the goal says: `Shared::waiter` holds the thread that called `start`, the
writer unparks it after returning each buffer and as it ends (a drop guard, so an early end
wakes it too), and `wait_for_buffer` does `try_recv` then `park_timeout(1 ms)`. New:
`ReplayStatus::waits`, the hand-overs that waited, so a test can show the wait path ran.
`tests/replay_alloc.rs` `a_send_waiting_on_a_slow_writer_allocates_nothing`: a writer that
sleeps 10 ms on each write, a thread spinning on every other core, 10 waits in the 300
measured sends, 0 allocations and 0 bytes on the tick thread, and all 1200 ticks in 40 chunks
written.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row REPL-40; record `reviews/done-sweep/REPL-40.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-27 Replay playback role

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-09 | done |

**Goal.** `ReplicationPlugin::new(NetRole::ReplayPlayback, ..)` builds a client with no endpoint
and drives a `ReplayReader`'s `step_into` on the kernel's tick, with seek and pause; gameplay
framework's replay viewer is its first user. Filed by the REPL-09 ruling
(`reviews/repl09-plan-review.md`, R2). Until then the role is refused and a host drives the
reader itself.

**Tests.** A recorded session played by the plugin in an app equals the same file played by
`step_into` directly, at every tick; a seek while playing; a file that fails to open is reported
and nothing is applied.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Playback sends nothing and needs no transport.

**Built.** `ReplicationPlugin::new(NetRole::ReplayPlayback, host)` builds a `ReplayPlayer`: a `ReplicationClient` with no connection and the `ReplayReader` it plays, behind `ReplicationPlugin::player()`. A `Tick` callback at order -100, before gameplay, applies one recorded tick per kernel tick through `step_into`; `open(ReplaySource)` replaces the file, `seek(tick)` lands at the next kernel tick, playing or paused, and `pause`/`resume` hold and restart stepping; `ended()`, `tick()`, `client()` and `last_error()` report. A file that fails to open returns its error, keeps it in `last_error` and applies nothing; an error while playing pauses and is kept the same way. In this role the plugin depends on no transport plugin, never locks the endpoint and sends nothing. `Gateway` and `Shard` stay `UnsupportedRole`. Tests: `tests/replay.rs` `the_playback_plugin_plays_what_step_into_plays_at_every_tick` (1,200 ticks, the plugin alone in an app), `a_seek_while_playing_and_a_pause` (forwards, backwards, paused, and a seek before the file) and `a_file_that_fails_to_open_is_reported_and_nothing_is_applied`; `handshake.rs` and `derive.rs` move `ReplayPlayback` out of the refused roles.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REPL-27; record `reviews/done-sweep/REPL-27.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-28 Nightly fuzz target for the replay reader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-09 | done |

**Goal.** A `cargo fuzz` target in `engine/fuzz` that calls `euc_replication::fuzz::replay_file`,
with seeds from `tests/replay.rs`'s short recording, for the spec's fuzz row (zero crashes, no
allocation over 64 KB an input beyond the declared block, 1 CPU-hour nightly). Filed by the
REPL-09 ruling (`reviews/repl09-plan-review.md`, C8); CI's deterministic sweep
(`a_damaged_file_never_panics`) covers the same entry until then. The target also tracks time per
input: a small file of highly compressible blocks can cost seconds of decompression, and a cap on
decompressed bytes per compressed byte across the file would bound it
(`reviews/repl09-pr416-review.md`, N2).

**From the REPL-09 review** (`reviews/done-sweep/batch15-ruling-a.md` A4 H3). Seed the fuzz target with a structure-aware case of a matched index entry and chunk header near `u64::MAX`; random bytes will not reach it.

**Tests.** The target builds on the fuzz crate's toolchain and runs its seeds.

**Done when.** `cargo fuzz run replay_file -- -runs=10000` from `engine/fuzz`; `cargo run -p xtask -- ci`.

**Review.** The target links no feature a shipped build lacks.

**Built (review).** `engine/fuzz/fuzz_targets/replay_file.rs` opens each input with `fuzz::replay_file` and plays it to its end into a client of its own, with `euc_replication`'s test registry (`tests/common`, included by path from `engine/fuzz/src/lib.rs`), in a fresh world and registry for each input, so no input depends on the ones before it and a crash reproduces from its artifact alone (review N1). The registry's names carry their crate's module path, so this copy hashes differently from the tests'; the target writes its own `schema_hash` and `class_table_hash` into bytes 8 to 24 of each input before reading, so seeds and mutations reach the chunks, blocks and records (the hash check itself is `a_header_of_another_format_version_or_registry_is_refused`). Seeds, written and checked by `tests/replay.rs` `the_replay_fuzz_seeds_are_current`: `short`, 60 ticks of the seeded recording, and `index_near_u64_max`, a file whose chunk header and matched index entry sit at `u64::MAX - 1` (A4 H3). A stale seed fails the test; `EUC_FUZZ_BLESS=1` rewrites it. Log: `ci-logs/p4m/repl28-34-fuzz-90ddcd4.log`, every run passing `-malloc_limit_mb=64 -rss_limit_mb=2048 -max_len=16384` (none is a cargo-fuzz default). 10,000 runs pass with no crash or artifact, coverage 4,117 to 4,486 edges. Then 15 minutes with `-timeout=5 -report_slow_units=1` (time per input, N2): 619,971 runs, no slow unit and no finding, coverage 5,186 edges, the input length limit grown to 4,693 bytes, and memory level at 452 to 455 MB from the first minute to the last (`-print_final_stats`: peak 455 MB). The level is the allocator's high water from a world a run, not growth. The fuzz crate is its own workspace on its nightly toolchain, outside `xtask ci`; its `deny.toml` now carries the engine's `webpki-root-certs` exception, which `euc_online` already reached through `euc_tls`. Scheduling the nightly hour is not part of this WP.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, approved in `reviews/p4m-b3c-pr641-review.md`, with the 10,000-run fuzz in `ci-logs/done-sweep/extra-b27.log`; record `reviews/done-sweep/REPL-28.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REPL-29 Field names in the replay privacy check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-09 | done |

**Goal.** `start_replay`'s deny-by-default check reads the reflected field names of every public
component and multicast RPC as well as the type's name, so a public
`PawnCard { display_name: String }` is refused until it is excluded or listed as public. Filed by
the REPL-09 review (`reviews/repl09-pr416-review.md`, N1); do it before any game ships recording.

**Tests.** A public component with a personal field name refuses to start and names the type and
the field; `exclude` and `public` each clear it; nested types are read.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** The refusal names every offending field, and no recorded type is skipped.

**Built.** The replay privacy check reads every component's fields, not its type name alone: `personal_fields` walks each replicated component's reflected fields (to depth 16, through nested types, enum variants and their fields), checking each field's name, its type's name and the nested type's own name, and a recording refuses to start naming each hit as `Type.field`. `#[rpc]` now emits `Rpc::FIELDS` (the struct's or the function form's parameter names and types), and `Rpc::field_types` (each field's type as written, with its `TypeInfo` where the type is reflected), so a multicast RPC is checked the same way: its field words, then each field's reflected type walked as a component's nested type is (PR #626 review S1). The check fails closed: an RPC whose fields or field types are not described (a hand-written `Rpc`) is refused as `"{name} (fields not described)"`, a field whose type is neither reflected nor plain (`PLAIN_TYPES`: the integer and float primitives, `bool`, `char` and `NetEntity`) as `"{name}.{field} (type T not reflected)"`, a hand-written reflected type that does not describe itself as `(type T not described)`, and a type nested past depth 16 as `(nested past 16)` (review N1), each until the RPC or component is listed. Tests: `tests/replay.rs` `a_personal_field_name_refuses_to_start_and_is_named` (a field, a nested holder and an RPC parameter), `a_multicast_rpc_without_described_fields_is_refused` and `a_multicast_rpc_is_refused_for_a_personal_field_in_a_nested_type` (the review's probe `{ who: Holder { user_id } }`, which recorded before the fix, `ci-logs/p4m/repl29-s1-probe.log`, and an enum variant's unreflected field). ONLN-25's follow-up from the #589 review rides with it: the key file opens with `libc::O_NONBLOCK | libc::O_NOFOLLOW` on Unix, so no flag value is spelled per target.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REPL-29; record `reviews/done-sweep/REPL-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-30 Finish the replay on shutdown

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-09 | done |

**Goal.** The server plugin calls `finish_replay` when the session or the app shuts down, with a
bounded wait for the writer that never blocks for ever. Today a server that ends a match
normally loses up to 10 s and the index of every recording. Filed by the REPL-10 ruling
(`reviews/repl10-plan-review.md`, C13; REPL-09's N5).

**Tests.** A session ended through the kernel's shutdown path leaves a file with its index that
is not `recovered`.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** The wait is bounded, and a writer that fails is reported, not waited on.

**Built (review).** `ReplicationServer` finishes a running recording when it is dropped, which is how a session ends and how its app shuts down today: the kernel has no plugin shutdown hook yet (runtime kernel spec item 15). The wait is bounded by `REPLAY_SHUTDOWN_WAIT` (2 s, the kernel spec's hard limit on draining at shutdown) through the new `finish_replay_within(limit)`; a writer that failed or is still busy then is reported with a warning, and a busy one is left to end on its own (the writer thread closes a channel as it ends, which the finish waits on with `recv_timeout`). Tests: `a_recording_is_finished_when_the_app_shuts_down` (the app and the plugin are dropped with nothing calling `finish_replay`; the file opens and is not `recovered`; with the drop's finish taken out it is) and `a_stuck_replay_writer_is_reported_not_waited_on` (a sink that blocks: the finish returns `ReplayIo` "did not finish within 50 ms"). The limit covers the whole finish (review M2, `reviews/p3b-batch1-pr559-review.md`): in Wait mode the last chunk's hand-over does not wait for a free buffer either (with none free the recording stops, as in Stop mode), so a drained pool cannot block the drop; test `a_bounded_finish_does_not_wait_for_a_buffer` (with the hand-over's bound taken out it hangs). The kernel hook that should own this finish is KERN-27.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A10 (built in 96af1d93); record `reviews/done-sweep/REPL-30.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### REPL-31 Paced mass enter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REPL-10 | done |

**Goal.** When one send's enters exceed a stated byte threshold (a teleport into a dense area),
they go through REPL-10's catch-up path instead of `Spawn`s on `events` in debt. The P4
streamed-roads soak is its first fixture. Filed by the REPL-10 ruling
(`reviews/repl10-plan-review.md`, C13).

**Ruling (2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** The threshold is
a named constant, not a setting: `MASS_ENTER_SHARE`, one half of one send's byte budget. Enters
owned by the client and `SpawnKey` entities always go on `events`. Other enters go on `events` in
weight order up to the share; the first always goes, and the rest take the catch-up path. Steady
play diverts nothing. With data, the share may later be set anywhere in [1/4, 1].

**Tests.** A mass enter past the threshold is paced under the budget and converges; one under it
still goes on `events` with no ack round trip.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** An entity born near the client still reaches it within the spawn-to-visible bound.

**Built.** `MASS_ENTER_SHARE` (1/2) in `server.rs`: after the join's first walk, a send whose
enters' `Spawn`s together exceed half of one send's budget (the client's refill for one send,
less what this send already wrote) orders them: the client's own and `EnterPromptly` ones first, then by REPL-07's
weight, then by NetEntity. They go on `events` while their bits fit the share, the first of the
others always. The rest are paced through the catch-up path: queued for `SpawnBatch`es on
`blob` under REPL-10's share and in-flight cap, this same send. A join still sending takes them
into its queue. A closed join opens a new catch-up round, but only once every batch of the last
round is acked; until then they are held to the next send's enters, which are judged again. A
full-state source (its budget is always spent) and the join itself are not paced, and enters
that fit the share change nothing.
- `EnterPromptly` (new, `ids.rs`): a server-side marker read when an entity gets its NetEntity,
  so the entity enters every view on `events`. Netcode's `PredictionContext::spawn` adds it
  with `SpawnKey` on the server, since replication cannot name netcode's type.
- Wire version 7: the client accepts a catch-up round after the join's last batch. Its `seq`
  goes on from the last, with a `remaining` of its own (`JoinProgress::next_round`).
  `catching_up` is `None` after the first round: a later round is not a loading screen.
- `SendReport::mass_enter_paced` and `mass_enter_held`, and `JoinStatus::rounds`.

Tests (`tests/mass_enter.rs`):
- 600 entities entering at once put 11 `Spawn`s on `events`, pace 589 and converge. The client
  never reports catching up. There is one round, no overdraft, and the budget never goes below 0.
- A second mass enter opens a second round.
- Three enters go on `events` in the same step, with no batch or ack round trip.
- The client's own entity and two `EnterPromptly` ones enter at once from inside a mass enter.
- Two enters a tick for 120 ticks pace nothing.

Other tests: the payload pins (`tests/deltas.rs`) moved only through wire version 7, re-pinned
with each value before REPL-31 in a comment; with the pacing off (`faults::set_mass_enter_off`)
the pinned runs are unchanged, and the older switch proofs run with it off. The bandwidth golden
paces only its spawn at t=0. The tests whose world spawns in bulk with a client already
connected (join, oracle, delivery) now see that client's mass enter and wait for it or count it.
The replay golden and fuzz seeds were re-blessed for the version byte alone.

**For a person.** Networking code, so a person reviews it. Points to check: the new round's
gate (every batch of the last acked), the held enters, wire version 7 (REPL-18 moves to 8),
and whether the first walk should stay unpaced.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 1: built in #1097. `MASS_ENTER_SHARE` as ruled (`reviews/p4-architect-questions-2026-12-15-ruling.md`); `tests/mass_enter.rs` passes; the review points (the round gate, held enters, wire version 7) confirmed by delegated review; the join's first walk stays unpaced. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### REPL-34 Cargo-fuzz targets for the RPC and batch decoders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-10, REPL-28 | done |

**Goal.** `cargo fuzz` targets in `engine/fuzz` for `euc_replication::fuzz::server_rpc`,
`client_rpc` and `client_batch`, beside REPL-28's `replay_file`, so every replication decoder a
peer's bytes reach has a nightly target. Seeds from `tests/rpc.rs` and `tests/join.rs`. CI's
deterministic sweeps (the RPC rows and `alloc.rs`'s damaged batch) cover the same entries until
then. Filed by the REPL-10 PR review (`reviews/repl10-pr431-review.md`, N4).

**Tests.** Each target builds on the fuzz crate's toolchain and runs its seeds.

**Done when.** `cargo fuzz run <target> -- -runs=10000` for each, from `engine/fuzz`;
`cargo run -p xtask -- ci`.

**Review.** The targets link no feature a shipped build lacks.

**Built.** `server_rpc`, `client_rpc` and `client_batch` targets beside `replay_file`, each calling its `euc_replication::fuzz` entry with a fresh world and registry for each input. An RPC input is a flags byte, bit 0 meaning the message came on `events` (a reliable RPC is refused anywhere else), then the message. Seeds come from `tests/fuzz_seeds.rs` rather than `rpc.rs` and `join.rs`, so each is built with the registry the target uses and checked against its entry: `server_rpc` chat, aim, a reload the validator refuses, spray and upload (accepted, accepted, refused, accepted, accepted); `client_rpc` hint, ping, a wave about an entity and download; `client_batch` three entities, one, and a count its entries do not fill (3, 1, refused). 10,000 runs of each pass with no crash or artifact under `-malloc_limit_mb=64` (`ci-logs/p4m/repl28-34-fuzz-90ddcd4.log`; coverage `server_rpc` 1,873, `client_rpc` 1,859, `client_batch` 2,824 edges). Every target uses `euc_replication`'s default features only.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REPL-34; record `reviews/done-sweep/REPL-34.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REPL-35 The replay recorder's shared costs: `value_at` and the plan sort

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TRAN-28 | todo |

**Goal.** After TRAN-28, the replay recorder's tick still spends instructions in history
`value_at` (6.4M of 66.4M in a working tick at TRAN-22's profile) and the plan sort in
`order_plan` (4.5M). Both are shared with the live send path: gather and the live send call
`value_at`, and `flush_plan` calls `order_plan`, whose key `(Reverse(offset), net.index())` sets a
snapshot's wire order. Filed by TRAN-23's plan ruling (`reviews/tran23-plan-review.md`,
delegated review, 2026-11-19, T19): this was TRAN-23's step 3, and it is not transport's work.

**Scope.** Measure both after TRAN-28, with instruction shares per delta tick past the bench's
warm-up, on the replay recorder and on `bench_repl_16x60`. Propose cuts that keep the wire order
byte for byte (the key is unique, so a different sort can keep it). The reader set-up in
`delta_encode` is not in scope: it is about 1% of the tick, and TRAN-28's slice method removes it.

**Done when.** A plan ruling first. Then `cargo test -p euc_replication`; `cargo run -p xtask --
ci`; every payload pin, the bandwidth goldens and `tests/golden/replay.txt` unchanged.

**Review.** Networking code gets a person's review; a plan ruling before code, since this is the
live send path.

### REPL-41 Voxel region state in replay keyframes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | VOX-08d, VOX-08e, REPL-43 | done |

**Goal.** Filed by VOX-08d (`reviews/p4m-b16-vox08-plan-ruling.md` V18). A replay keyframe holds
every entity's components but not a voxel field's edits, which travel as multicast batches. After
a seek, a client following a replayed field resets it and shows every edited region at its base,
`Unsynced`, until the end of the replay (VOX-08d's `a_seek_shows_the_base_not_stale_state`). A
seek should show the field as it was at the tick sought.

**Scope.** A keyframe hook: a way for a crate above replication to write its own state into each
keyframe and read it back on a seek, without replication knowing the state's type. Voxel uses it
to write each edited region's chunk edits (`MVCE`, VOX-08b) and seq, so a seek loads them and
follows from there. The hook adds no byte to a replay that does not use it, and the replay
format's version moves only if the container changes.

**Done when.** A plan ruling first. Then a seek forward and back shows every region as the server
held it at that tick; `cargo test -p euc_replication` and `-p euc_voxel_net`; `cargo run -p
xtask -- ci`; `tests/golden/replay.txt` unchanged for replays without the hook.

**Plan ruling** (`reviews/p4m-repl41-plan-ruling.md`, on `plans/p4m/repl41-plan.md`): approved
with conditions R1 to R9, which bind the implementation. Among them: a recording with a keyframe
source writes format version 2, with a header table of source ids and names, and one without
stays version 1, byte for byte (R1); a per-source byte cap through a new setting, and REPL-43
first (R3); hooks close when a session starts (R4); `playback_start` clears the RPC inboxes and
the follow seeds before its batches (R5). The size is restated as M, and REPL-43 added to Depends
on, as the ruling allows.

**Review.** Networking code gets a person's review; the replay format is a stable file format.

**Built.** The plan ruling's R1 to R9 as written, with two changes. The R6 collision
check and R2's warning for a source with no sink run at the first seek, not at `open`, since the
sinks are the client's and `open` does not take the client; and R8's cache is the source's own
(below). The file's source table is checked
at `open` (ids, order, names).
- *Replication* (`replay/keyframe.rs`, `server/record.rs`, `replay/mod.rs`, `container.rs`,
  `client.rs`). `ReplicationServer::add_keyframe_source` and
  `ReplicationClient::add_keyframe_sink` (and `ReplayPlayer::add_keyframe_sink`), plain `fn`s,
  closed when a session starts, refused for a name that is not `module::Name` (the RPC name
  rule, draft review D3) or a second hook with the same FNV-1a id (R4, R6). Sources run in each keyframe tick after the snapshots, in ascending id order, into a
  `KeyframeOut` capped by the new setting `repl.replay.keyframe_ext_max_bytes` (default 4 MiB,
  64 KiB to 16 MiB; R3). Records go on a new channel tag, `keyframe_ext`, keyframe-only, behind
  the source id. A recording with a source is format version 2 with a header source table; one
  without stays version 1 byte for byte (R1; `tests/golden/replay.txt` unchanged). On a seek a
  sink gets its records; a record with no sink is skipped and counted per id in
  `ReplayReader::seek_report()`; a sink error refuses the file naming the source (R2).
  `playback_start` clears every RPC inbox (R5). `ReplayStatus::keyframe_sources` gives each
  source's bytes, refusals and time per keyframe (R8). `exclude` and `public` and the personal
  name check apply to source names (R9).
- *Voxel* (`euc_voxel_net` `keyframe.rs`, `server.rs`, `follow.rs`). The source
  `voxel_net::Regions` writes a `begin` record, then each edited region's chunk edits (`MVCE`,
  the catch-up's canonical encoding) and seq in pages, fields by id and regions by index (R7). A
  region that does not fit the cap is left out whole and stays `Unsynced` on a seek. The
  encoding is cached per region while its seq is unchanged (R8). R8 asked to reuse the
  catch-up's cache, but the catch-up encodes on demand and keeps none, so the source keeps its
  own. It holds only the regions the last keyframe wrote, so it stays within the source's cap:
  a region left out, back at seq 0 or of a field that is gone leaves no entry (draft review
  D2). The sink fills
  `ReplayRegionSeed`, which a later `begin` replaces whole; the follow's seed pass runs after the
  regions pass and before the batches, loads a region only when it is `Unsynced` with a proxy,
  and counts `seeds_loaded`, `seeds_refused` and `seeds_dropped` (R5). A batch at or below a
  seeded seq is dropped as old, so the keyframe tick's own batch is a no-op (R7).
- *R7's double run.* `xtask`'s determinism step runs the `euc_ecs` headless world, which cannot
  link replication, so the hooked replay's double run is a test:
  `a_hooked_recording_is_the_same_bytes_twice` records the same session twice and compares the
  version 2 files byte for byte.
- *REPL-43 carry.* The windowed pool rate and the tick-thread trim (REPL-43's Built section).
- *Draft review* (`reviews/p4m-repl41-draft-review.md`): the three changes above accepted; D2
  and D3 done; follow-ups filed as REPL-45 (a hooked replay in the determinism double run) and
  SCRIPT-31 (the plugin host enforces R4's no-unload rule).

Provisional on: VOX-08d, VOX-08e, REPL-43 (review). Carried from VOX-08d: its person checks P1
(`"euc_voxel_net": 4` in `engine/layers.ron`, no peer edge) and P2 (`schema_hash` and
`class_table_hash` gain the voxel RPCs and classes; the replication goldens do not move) stand.

Tests: `tests/keyframe_hooks.rs` (7) and the `keyframe.rs` and `container.rs` unit tests in
`euc_replication`; in `euc_voxel_net`, the `keyframe.rs` unit tests and, in
`tests/edits_net.rs`, `a_seek_shows_the_field_as_it_was_at_the_tick_sought` (forward, back,
forward, in and either side of a keyframe tick with an edit, after the last keyframe, each
compared with the server's field at that tick and then three ticks on, and sequential play
compared tick by tick), `a_hooked_recording_is_the_same_bytes_twice`, and
`a_seek_with_no_voxel_sink_shows_the_base_not_stale_state` (the degraded path). Checks: `cargo
test -p euc_replication` and `-p euc_voxel_net`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch54-ruling.md` B1: MARK WITH FILING (VOX-16, security: the voxel keyframe sink's memory bound and version 2 replay fuzzing), with the module-rule-4 networking and security review of the code given there; record `reviews/done-sweep/REPL-41.md`, built in #945 (`df7e48c8`), merged tree = #945's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### REPL-42 RPC burst headroom against loss stalls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VOX-08e | done |

**Goal.** Filed by the #878 review (`reviews/p4m-b17-pr878-review.md`, note 1). `Rpc::MAX_PER_SECOND`'s
doc said an honest client that keeps to its limit is never rate-limited by the server, even under
loss. VOX-08e's bad-link test disproved it: `events` is one reliable ordered stream, so a loss
burst holds back everything behind it for `H` seconds while the client's limiter, refilled by the
server ticks it still hears, keeps sending. When the stream clears the server gets up to the
client's one-second burst plus the rate times `H` at once, against its bucket of
`SERVER_BURST_SECONDS` (2), so a stall of over about a second refuses an honest client at its
full rate (`two_clients_at_the_full_request_rate_converge_over_a_bad_link` in `euc_voxel_net`).
A bucket of `W` seconds rides out a stall of about `W - 1` s, but lets a client that idles put
`W` seconds' worth through at once, so flood resistance falls in step; no refill rule tells a
delayed honest burst from a banked one. The capacity is a trade-off, and the right value is a
measured one.

**Scope.** Measure the longest head-of-line stall on `events` at the conditioner's worst
supported link. Set `SERVER_BURST_SECONDS` to at least the client's burst plus the rate times
that stall, or state why not, with the flood-resistance cost either way. Bring the
`Rpc::MAX_PER_SECOND` doc to match.

**Done when.** The measurement and the chosen value are in the replication spec; the full-rate
bad-link test reports no `RateLimited` at the supported links, or the spec says why some remain;
`cargo test -p euc_replication` and `-p euc_voxel_net`; `cargo run -p xtask -- ci`.

**Review.** Owned by security: it is the RPC rate limiter's flood resistance. Networking code
gets a person's review (module rule 4).

**Built.**
- *The measurement.* An honest client sends whenever its own limiter allows (`Reload` at 4 a
  second and `Chat` at 60), 40 s on each of 64 seeds over each named conditioner link but `lan`
  and over VOX-08e's 20%-random-loss link. Every arrival at the server, passed or refused, is
  recorded by tick, and the smallest server bucket that would have refused none is found by
  running the server's own bucket arithmetic. Worst, in seconds of the rate (4/s; 60/s):
  `good_wifi` 1.00; 1.00, `cross_continent` 1.42; 1.32, `mobile_hotspot` 1.27; 1.23, `terrible`
  2.07; 2.05 (longest gap between arrivals 124 ticks), 20% loss 2.22; 1.67 (131 ticks). So the
  longest head-of-line stall measured is about 1.2 s past the client's one-second burst.
- *The value.* `SERVER_BURST_SECONDS` 2 → 3: at 2, `terrible` and the 20% link refused an
  honest client on 5 of 256 runs; at 3, none of the 640, with 0.78 s to spare on the worst of 64 seeds (0.45 s on 256: `terrible` 2.53 s and 20% loss 2.55 s at 4/s; on 4,096 seeds one honest run of 40,958 was refused, `terrible` at 4/s needing 3.02 s, within the burst ruling's accepted rate; batch54-ruling Q3).
  Flood resistance falls in step: a client that ignores its limit, or banks an idle bucket, gets
  two extra seconds' worth through at once instead of one, then its rate. A stall past about 2 s
  can still refuse part of what it held; no refill rule tells a delayed honest burst from a
  banked one.
- *Docs.* `Rpc::MAX_PER_SECOND`, `ReplicationClient::send_rpc` and the spec's RPC section give
  the measurement, the value and its cost.

- *Security person check.* Approved, kept a constant rather than a setting, with 2.5 s and a
  loss-triggered recovery allowance rejected (`reviews/p4m-repl42-burst-ruling.md`). Its five
  test conditions are the tests below.

Tests, by the ruling's conditions:
1. `the_server_burst_is_three_seconds` pins the value, citing the ruling.
2. `the_server_bucket_admits_exactly_its_burst_then_its_rate` (replacing the old hard-coded 8):
   at r = 4 and r = 60 and 60 Hz, a full bucket admits exactly 3r and refuses the next, after
   1 s admits exactly r, and after 10 s idle still admits only 3r.
3. `a_flooder_gets_the_burst_once_and_then_the_rate`: a client past its own limiter sends 4r of
   `Reload` in one tick, and 3r are accepted and r rate-limited; then at 2r for 10 s, at most
   r × 10 + 3r are accepted. The flood test counts twelve, not eight.
4. `euc_voxel_net`'s `two_clients_at_the_full_request_rate_converge_over_a_bad_link` requires
   0 `RateLimited` on all eight seeds (it was 1 on seed 3 at two seconds), with convergence and
   0 `Invalid` as before.
5. `an_honest_client_at_its_full_rate_is_never_rate_limited_on_the_supported_links` (64 seeds
   per link and rate, on a thread each) fails on any refusal or a worst need over
   `SERVER_BURST_SECONDS` − 0.5; `rpc_burst_measurement` (`#[ignore]`, 256 seeds) prints its own
   table (256 seeds: `terrible` 2.53; 2.38, 20% loss 2.55; 2.08).

Checks: `cargo test -p euc_replication` and `-p euc_voxel_net`; `cargo run -p xtask -- ci`.
The networking person review of the code (module rule 4): given in `reviews/done-sweep/batch54-ruling.md` B2.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch54-ruling.md` B2: MARK WITH FILING (REPL-46, the burst harness's tail counted); the security person check as `reviews/p4m-repl42-burst-ruling.md` approved it, its five conditions met; the margin measured on 256 and 4,096 seeds (`ci-logs/sweep2/extra-b54.log`, `extra-b54-ruler.log`); record `reviews/done-sweep/REPL-42.md`, built in #942 (`de726364`), merged tree = #942's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### REPL-43 The replay pool's bytes stay within its headroom

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REPL-36 | done |

**Goal.** Filed by the #927 post-merge review (`reviews/p4-pr927-postmerge-review.md`, H1/M1).
The replay writer sizes its pool in buffers (`pool_for(headroom_s, rate)` in units of
`BLOCK_BYTES`, at most `MAX_POOL_BUFFERS` = 1024). Every buffer, though, is given the capacity of
the largest tick buffer it has seen (`high`, which never shrinks). In Stop mode, new buffers are
made with `Vec::with_capacity(high)`. So one large keyframe multiplies the pool. A 4 MiB
keyframe on a 1 MiB/s stream at the default 5 s headroom holds about 161 × 4 MiB = 644 MiB,
not the "32 MiB of raw stream" the constant's comment states. The ceiling is 1024 × `high`,
with `repl.replay.headroom_s` up to 60. On Windows that is commit charge.
- A game whose clients can drive entity or component volume can grow keyframes, so a dedicated
  server can be pushed toward this bound.
- No packet sets `high` directly.

**Scope.**
- Bound the bytes the pool holds, either way:
  - give the buffers the writer makes and returns a capacity of `min(high, 2 × BLOCK_BYTES)`, so a large tick regrows one buffer on the tick thread once; or
  - cap the pool by a byte budget (the sum of capacities ≤ headroom × rate + one block) instead of a buffer count.
- Fix the `MAX_POOL_BUFFERS` comment.

**Done when.**
- A test writes one 4 MiB keyframe, then a steady 64 KiB/s stream. It asserts that the pool's total capacity stays under the budget, and it fails without the fix.
- `the_pool_is_sized_by_seconds_of_the_measured_stream` and the stall tests still pass.
- The replication spec states the pool's byte bound.
- `cargo test -p euc_replication` and `cargo run -p xtask -- ci` pass.

**Review.** Owned by networking and security: it is a server memory bound that clients can
push. Networking code gets a person's review (module rule 4).

**Built.**
- *The bound.* The first of the scope's two ways: every buffer goes into the pool at
  `BUFFER_BYTES`, two blocks (64 KiB). The writer clears a returned buffer and shrinks it to that
  on its own thread (`shrink_to`), and makes the buffers it adds at that size; the `high`
  watermark is gone. So the buffers waiting in the pool hold at most `MAX_POOL_BUFFERS` × 64 KiB
  = 64 MiB, whatever the largest tick. A tick larger than a buffer (a big world's keyframe) grows
  the one buffer the tick thread writes it into, on the tick thread, each time; ticks that fit
  two blocks still allocate nothing once warm (`tests/replay_alloc.rs` unchanged and passing).
  The rest of a recording's memory is the stream's own bytes: the buffer being filled and those
  the writer has not yet written, at most the headroom's worth before a Stop-mode recording
  stops.
- *Counting it.* `Shared::pool_bytes` counts the capacity of the buffers waiting in the pool: the
  writer adds a buffer's as it puts it in (`put`), the tick thread takes it off as it takes the
  buffer out. `ChunkWriter::pool_capacity` reads it, and `ReplayStatus::pool_bytes` reports it.
- *Docs.* The `MAX_POOL_BUFFERS` comment states the 64 MiB bound and what lies outside it; the
  replication spec's replay section states the pool's byte bound and the cost for large ticks.

Tests: `one_large_keyframe_does_not_grow_the_pool_s_buffers` writes one 4 MiB keyframe tick,
then about 64 KiB/s for 3 s at the default 5 s headroom, and asserts the pool's capacity is at
most its buffers × `BUFFER_BYTES`. Without the fix it held 2,684,594,176 bytes in 641 buffers
(bound 42,008,576). `the_pool_is_sized_by_seconds_of_the_measured_stream`, the stall test and
`tests/replay_alloc.rs` pass. Checks: `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

*Carried by REPL-41 from the #943 review.* The pool's rate is the last window's (the headroom,
at least a chunk of ticks), not the recording's highest, so a large keyframe stops counting once
it is a window old. The writer then lowers the pool's target (`Shared::want`), and the tick
thread drops the idle buffers above it at its next hand-over (`ChunkWriter::trim`), freeing and
never allocating. The test now runs 600 steady ticks after the keyframe and asserts the pool is
back at `pool_for(5, 65520.0)` buffers (11), holding at most 11 × `BUFFER_BYTES`, after more
than 100 at the keyframe.
Still open:
- Networking and security review made (delegated, 2026-12-08, `reviews/done-sweep/batch42-ruling-a.md` R3, with `batch38-ruling-a.md` §7).
- Optional, from the #943 review (`reviews/p4m-pr943-review.md`): C3, hysteresis, shrinking to `max(BUFFER_BYTES, recent typical tick)` under the byte budget, so a steady large-tick stream stops reallocating; C4, assert `pool_capacity() <= pool_buffers() * BUFFER_BYTES` after every tick and that no waiting buffer exceeds `BUFFER_BYTES`; C5, a scoped `build-override` opt-level for the slow unoptimised hash.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R3, #943 merged at `a897a1f9` (tree eb86eca5), the reviewed head `1fdab01d` plus a doc-link fix, a test spawn retry and a serde_json advisory bump, regated (`ci-logs/p4m/b10-a897a1f9-regate.log`, REGATE EXIT 0); record `reviews/done-sweep/REPL-43.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### REPL-44 The replay stall test stalls the writer on every run

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | REPL-36 | done |

**Goal.** Filed from the #932 gate, against REPL-36 as #927 brought it in (the post-merge review of
#927, `reviews/p4-pr927-postmerge-review.md`, read the stall tests as passing).
`a_stall_inside_the_headroom_keeps_recording_and_one_past_it_stops_once` failed about one run in
20 on main 1e365ccb and in the full ci at 5293680c ("it stopped about 3 s into the stall: tick 362",
outside the 240..360 window). Two causes:
- The test never stalled the writer. `warm` closes its last chunk, so the `end_chunk` after the sink
  was shut closed nothing, and the writer never wrote while the sink was shut. The recording
  stopped only because the tick thread filled buffers faster than the writer compressed them, a
  race whose end point moved with the machine's load.
- The writer sized the pool from the tick count and raw bytes in two separate atomics, which the
  tick thread stored after handing each buffer over. A read that paired one hand-over's ticks with
  a later one's bytes measured a higher rate, so the pool could reach 25 buffers instead of 24.

**Built.** Each `Job::Data` carries the tick count at its hand-over, and the writer
sizes the pool from the raw bytes it has itself been handed over that tick count, so the pool's
size depends only on the stream and not on when the writer reads. The two atomics are gone. The test
records one tick after the sink is shut, closes that chunk, and waits (`stuck`) until the writer
has returned the chunk's buffer and is held writing it, so both stalls start at the same point
on every run; the 240..360 window and the 2 s and 5 s stalls are unchanged, still paced by tick
count. The 5 s stall now stops the recording at tick 345 (3.7 s in) on every run. With the fix, 300 runs in a row passed, and so did the whole `euc_replication` suite.
Before it, 8 of 300 runs of the test-only half failed (all 25-buffer pools), and 1 of 20 runs of
the original failed on main.

**Review.** Networking code, a person's review (module rule 4).
Networking review made (delegated, 2026-12-08, `reviews/done-sweep/batch42-ruling-a.md` R3; 300 + 600 runs, 0 failures, `batch38-ruling-a.md` §7).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R3, #938 merged tree e51f08f5 = the reviewed head `59a17947`, its condition log ci ok; the flake fix confirmed; record `reviews/done-sweep/REPL-44.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### REPL-45 A hooked replay's bytes in the determinism double run

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | REPL-41 | done |

**Scope.** Filed by the review of REPL-41's draft (`reviews/p4m-repl41-draft-review.md` F1).
REPL-41 checks that a recording with keyframe hooks is the same bytes twice in one test process
(`a_hooked_recording_is_the_same_bytes_twice`); `xtask`'s determinism double run covers only
the `euc_ecs` headless world, so a difference between processes or platforms in the version 2
file would not show. Add a hooked replay's file digest to the double run: record a short
session with a keyframe source (the voxel source, or a test source) in each of the two runs and
compare the digests, so the v2 bytes are compared across processes, and across platforms where
the double run's results are compared.

**Built.**
- `euc_replication` `tests/keyframe_hooks.rs`: `hooked_replay_trace`, ignored, run by the
  determinism step with `EUC_DETERMINISM_TRACE` and `EUC_DETERMINISM_TRACE_TICKS`. It records
  the hooked session (the test source `test::Counter`, two moving entities, one multicast at
  tick 10) for `verify.cross_build_ticks` ticks, plays it back a tick at a time and writes a
  line per tick with a hash of the client's replicated state, then a line per keyframe after a
  seek with the state and what the counter sink was handed, then the finished file's length
  and a hash of its bytes. The test source rather than the voxel one keeps build B's extra
  release build to the replication stack.
- `xtask` `cross_build::REPLAY`. The pre-merge determinism step runs it twice in build A, in two
  processes, and the two must match (`cross_build::check_within`, about 22 s). The nightly
  `xtask determinism-net` compares it across builds beside the networked scene: build B
  (`tools`, `codegen-units=1`) must match A. A change to the replay recorder or reader
  (`replay/` or `server/record.rs`) runs `cargo run -p xtask -- determinism-net` before it
  merges.
- The hashes are std's `DefaultHasher` (SipHash, zero keys) over the bytes alone, with no
  length prefix. The trace compares runs and builds within one toolchain and target; it is not
  evidence across platforms or Rust releases yet.
- `cross_build::compare` fails two traces of different lengths, so a trace with lines after
  the ticks cannot pass by stopping early.
- Not traced: the bytes written so far at each tick. A first version did, and two processes
  differed there while the finished files were equal: the recording's writer thread decides
  when bytes land, so that is timing, not the format.

**Tests.** The trace is the test: `cargo run -p xtask -- determinism` prints
`euc_replication hooked replay: same in two runs of build A over 600 ticks`, and
`cargo run -p xtask -- determinism-net` prints `euc_replication hooked replay: same across
builds over 600 ticks`. `xtask`'s `traces_of_different_lengths_fail` and
`a_scene_within_build_a_builds_nothing_else`.

**Spec.** [replication.md](../../modules/networking/replication.md) (replay, format version 2).

**Review.** Networking code, a person's review (module rule 4).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 16: MARK (module rule 4 review given here); record `reviews/done-sweep/REPL-45.md`; built in #970 (4537e9be); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Module rule 4 review given in the ruling.

### REPL-46 The RPC burst harness counts its tail

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | REPL-42 | done |

**Goal.** Filed by `reviews/done-sweep/batch54-ruling.md` B2 (Q3). `rpc_burst_measurement`
runs 256 seeds and asserts that nothing is refused at `SERVER_BURST_SECONDS`, but the tail
grows with the seeds: 2.55 s on 256 and 3.02 s on 4,096, where one honest run of 40,958 was
refused (`terrible`, 4/s; `ci-logs/sweep2/extra-b54-ruler.log`). The burst ruling accepted a
refusal rate below about 0.47%, so the harness should measure that rate. It also cannot run
past 256 seeds: the session's `connect_all` gives up on seed 1002 of the 20% link, and the
panic ends the run.

**Scope.** Test code only (`euc_replication` `tests/rpc.rs` and `tests/common`): the harness
runs 4,096 seeds a case (about two minutes in release); a session that does not connect is
counted and printed as its own line, not a panic; each case prints its refused runs and the
rate's 95% upper bound; it asserts that bound is under 0.5% per case. The ci guard (64 seeds,
`SERVER_BURST_SECONDS` − 0.5) does not change. Update the replication spec's REPL-42
paragraph with the 4,096-seed figures. No change to the limiter or its constant: a change
there goes back to security.

**Done when.** `cargo test --release -p euc_replication --test rpc -- --ignored
rpc_burst_measurement` passes and prints the rates; `cargo test -p euc_replication`;
`cargo run -p xtask -- ci`.

**Review.** Security (the flood cap's evidence). Networking code gets a person's review.

**Spec.** [replication.md](../../modules/networking/replication.md) (Burst headroom against
loss stalls); `reviews/p4m-repl42-burst-ruling.md`.

**Built.** Test code only; the limiter and `SERVER_BURST_SECONDS` do not change.
- `rpc_burst_measurement` (ignored, run by hand in release) runs 4,096 seeds a case, about
  2.5 minutes on 10 threads here. Each case prints the bucket its runs needed, its refused runs
  with their seeds, and its sessions that did not connect. Refusals and sessions that did not
  connect count together as failures over every seed, and the case prints their rate and its
  one-sided 95% upper bound (Clopper-Pearson, `rate_upper_95`). It asserts each bound is under
  0.5%. A change that stops sessions connecting cannot pass by shrinking the runs (#982 review
  C1).
- A session that does not connect is counted per case and printed as its own line, not a panic:
  `Session::try_connect_all` (`tests/common`) answers whether every client connected, and
  `connect_all` asserts it as before. `arrivals_at_the_limit` returns `None` for such a session.
- The ci guard (64 seeds, `SERVER_BURST_SECONDS` − 0.5) is unchanged: it still fails on any
  refusal, any run over its limit, and now on a session that does not connect (before, a panic).

**Measured** (release, 4,096 seeds a case, 40,958 runs, `ci-logs/p4m/r46-measure.log`):
- `terrible` 4/s: 1 of 4,096 refused (seed 1412, needing 3.017 s): 1 failure in 4,096, a rate
  of 0.024% with a 95% bound of 0.116%.
- The 20% link: seed 1002 did not connect at either rate (2 sessions), and no run was refused:
  1 failure in 4,096 at each rate, a 95% bound of 0.116%.
- Every other case: 0 failures in 4,096, a 95% bound of 0.073%.
- The worst bucket needed: 1.050 s (`good_wifi`), 1.633 s (`cross_continent`), 1.717 s
  (`mobile_hotspot`), 3.017 s (`terrible`) and 2.950 s (the 20% link).

**Tests.** `the_rate_bound_is_clopper_pearson`: `1 − 0.05^(1/n)` at k = 0 for 64, 256 and
4,096, 0.1158% for 1 in 4,096, and 1 at k = n. The guard
`an_honest_client_at_its_full_rate_is_never_rate_limited_on_the_supported_links` passes as before.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 17: MARK (module rule 4 review given here); record `reviews/done-sweep/REPL-46.md`; built in #982 (6b7a10c8); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Module rule 4 review given in the ruling.

### REPL-47 A snapshot digest for state checks across processes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | — | done |

**Goal.** Filed by `reviews/ver34-scope-ruling.md`. VER-34 must show that a browser client holds the
same server state as native clients over real sockets. The UDP soak compares only positions after a
stand-still. A digest of each sampled snapshot compares the whole replicated state exactly. The
server computes it as it builds snapshot T for a connection, and the client computes it once it has
applied that snapshot. Both sides hash the same quantity, so the comparison does not depend on timing.

**Scope.** `tools` feature only. No wire change. Off unless asked for.
- `DigestSampler { every_ticks: u64 }`, set with `ReplicationServer::set_digest_sampler` and
  `ReplicationClient::set_digest_sampler`.
- **The server.** For each snapshot it builds at a tick divisible by `every_ticks`, it computes one
  digest per connection over the entities that snapshot carries:
  - entities in ascending network id, and within each, replicated components in ascending component
    net id;
  - each component's absolute encoded value at that tick: the bytes a delta decodes to, not the delta;
  - a marker for a component removed in the snapshot.
  The server keeps the last 256 as (tick, connection, digest, entity count).
- **The client.** It computes the same digest over the same entities once the snapshot is applied, from
  the values it now holds, and keeps the last 256.
- **Reading them.** `ReplicationServer::snapshot_digests(conn)` and
  `ReplicationClient::snapshot_digests()`.
- **Split snapshots.** If the code applies a snapshot in more than one piece, the digest is per piece,
  keyed by (tick, piece). Stop and ask if that does not fit the code.
- **The hash and its cost.** FNV-1a 64, fixed by a golden. The rings are allocated when the sampler is
  set, so nothing allocates per snapshot. With the sampler off, nothing is computed: the alloc test and
  the bench are unchanged.

**Tests.**
- On loopback, one server and two clients behind a conditioner at 5% loss for 600 ticks: every client
  digest equals the server's for the same (tick, connection).
- A `test-faults` change to one decoded value makes exactly that tick's digest differ.
- A golden digest of a fixed snapshot.
- The alloc test with the sampler on.
- `cargo test -p euc_replication --features tools`; `cargo run -p xtask -- ci`.

**Spec.** [replication.md](../../modules/networking/replication.md); update its Implementation status
and `progress.md`.

**Built.** As the module spec's Implementation status says (`src/digest.rs`, the `sample_digest`
functions in `server.rs` and `client.rs`, `tests/digest.rs`, `tests/alloc.rs`). Three choices the
scope left open:
- **The piece key.** The code sends a tick's snapshot as several `SnapshotMsg`s, each planned per
  connection, so the digest is per message. `piece` is the first entity the message lists
  (`NetEntity::to_bits`, `u64::MAX` for an empty message), not a count of messages, which a lost
  message would shift on the client.
- **Order.** Within a message, entities are hashed in its wire order (baseline offset largest first,
  then index), which both sides share, rather than re-sorted by network id; components are in
  ascending net id.
- **The client side.** The client hashes the decoded message's absolute state as `apply_snapshot`
  starts: every entity that decoded, including one it then drops as gone, unknown or stale. The
  digest attests the decoded message, and so the client's snapshot history, not the world after
  apply. An entity whose delta baseline is gone is skipped and the digest's `entities` count says
  so; the comparison rule is in the module spec's REPL-47 status (#1041 review C4). The `test-faults` hook (`faults::set_digest_flip_tick`) flips
  one bit of the first component's value as the client hashes that tick's message, not in the
  world.

Checked: `cargo test -p euc_replication --features tools,test-faults` (every test), clippy with
`-D warnings` for default, `tools`, `tools,test-faults` and no default features, fmt.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 2: MARK; built in #1041 (`957b5c311`), reviewed in `reviews/tran41-pr1041-review.md` (its conditions met); its comparison rule (C4) in the replication spec's REPL-47 status, which VER-34's `same_state` row applies; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). It has no dependency.
