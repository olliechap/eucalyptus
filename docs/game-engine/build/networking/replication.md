# Replication build spec (`euc_replication`)

| | |
|---|---|
| Module spec | [networking/replication.md](../../modules/networking/replication.md) |
| Crates | `euc_replication`, `euc_replication_macros`, `euc_replication_attrs` (the `replicated` key table and the `rpc` argument rules; no dependencies), `euc_replication_mesh` (P7); the first three built by REPL-01 |
| Level now | started: the API skeleton and macros (REPL-01, review), and the registry and schema hashes (REPL-02, review) |
| Next level | v1 for the multiplayer slice (P3b), v2 at 150 players (P6), server meshing (P7) |
| Checked against | `main` at `88ee5d59` |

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
  own codec is not in the hash yet (the nested-codec gap). Nothing is wired into the plugin, and
  nothing sends or applies yet.

## Work packages

### REPL-01 API skeleton and macros crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-01, ECS-09 | review |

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
   `NetEntity::stable(level, local)` lands with REPL-03, which owns `LevelInstanceId` and the guid
   table (the ECS-09 resolution).
5. `ReplicationPlugin` registers nothing and logs its role once at build. Its `dependencies()` are
   `[euc_transport::TRANSPORT_PLUGIN]` from REPL-01 on, so adding the dependency later breaks
   nobody. `ReplicationConfig::from_settings` reads the 14 keys by name with the settings file's
   defaults; a value out of range or of the wrong kind keeps the default. Nothing is marked
   `live`.

**Deferred, each to the WP that gives it behaviour.**
- `ReplicationRegistry`, `register`, `register_class`, `net_id_of`, `schema_hash` and
  `export_schema` go to REPL-02.
- `Snapshot`, `ApplyReport`, `NetEntityMap`, `NetSpawned` and `NetDespawned` go to REPL-03, with
  `NetEntity::stable` and `LevelInstanceId`.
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

Provisional on: TRAN-01, REFL-04, REFL-02 and ECS-09 (review).

### REPL-02 Registry and `#[replicated]`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-01, REFL-04 | review |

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
compile-error tests already exist after REPL-01. Name `export_schema` here when this WP is
expanded; REPL-11's `net.repl.registry` uses it.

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

Provisional on: REPL-01, REFL-04, REFL-02, TRAN-01 and ECS-09 (review).

### REPL-03 Full-state replication (the oracle)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-02, ECS-09 | todo |

**Goal.** Every relevant entity's full state every tick, client apply, `NetEntity` maps, spawn and
despawn. Slow on purpose: later steps test against it.

**Tests.** Integration test with 4 clients on loopback.

**From REPL-01.** REPL-03 encodes per client and honours `All`, `OwnerOnly` and `SkipOwner` from
the start (invariant 8), using `Owner`. It declares replication's `ChannelLayout` (`snapshot`,
`events`, `rpc_unreliable`, `blob`, in that order), so `layout_hash` is fixed once. It writes
decoded components directly; the `ReplicationSink` trait is REPL-08's. It adds `NetEntity::stable`,
`LevelInstanceId`, `Snapshot`, `ApplyReport`, `NetEntityMap`, `NetSpawned` and `NetDespawned`.

**From REPL-02.** REPL-03 builds the registry in the app. Every plugin registers its
replicated types and classes in shared code, so client and server register the same set.
`finish` runs once per world, after every component owner has registered its storage and
before the first tick. The kernel has no step after every plugin's `build` today, so REPL-03
says where `finish` runs and adds what it needs. `ReplicationPlugin` becomes
`#[non_exhaustive]` with a constructor when it gains a field. The first `events` message
carries `schema_hash` and `class_table_hash`, and `check_remote` refuses a mismatch with both
values. REPL-03 sends with `RegisteredComponent`'s erased `encode` and applies with
`decode_insert`. Authored data names a class by `NetClassDesc::name`, and REPL-03 decides how
a template or scene spells it.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Kept as a test oracle after deltas land.

### REPL-04 Baselines and deltas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-03, ECS-11 | todo |

**Goal.** Delta encoding against acked baselines with a state cache ring.

**Tests.** Delta round-trip property test; convergence against REPL-03 under loss.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** No state change is lost when baselines are dropped.

### REPL-05 RPCs and validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-02 | todo |

**Goal.** `#[rpc]` client-to-server and server-to-client calls with server-side validators and rate
limits.

**Tests.** Security tests; robustness tests on RPC decode.

**From REPL-01.** REPL-05 keeps sending, validation, rate limits, `RpcRejectReason`, the function
form of `#[rpc]`, and a refusal of two RPCs with the same `NAME`. It may add a `name = ".."` key
(`name` is reserved). `Rpc` is not sealed, so registration refuses a `ToServer` RPC whose
`MAX_PER_SECOND` is 0 (`reviews/repl01-pr288-review.md`, N1). The rate limit never rests on
`#[rpc]` alone. RPCs register in `ReplicationRegistryBuilder`, sorted by `Rpc::NAME`, and join the
schema hash as a new section under encoding version 2.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Every client-to-server RPC has a validator and a rate limit above 0, hand-written `Rpc`
impls included.

### REPL-06 Interest management

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-04 | todo |

**Goal.** A spatial grid, relevancy classes, hysteresis and dormancy at 16 clients.

**Tests.** Relevancy unit tests; P3 mission budget rows.

**From REPL-01.** REPL-06 adds `TeamOnly`, a team id at replication's layer or below (gameplay's
`TeamId` is at L4), and `force_relevant` and `wake` on the sealed `ReplicationCommandsExt`.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy hook ready for anti-cheat's visibility rules (REPL-14).

### REPL-07 Priorities and the bandwidth budgeter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06 | todo |

**Goal.** Priority accumulation and a per-client budget (≤ 24 KB/s average downstream on the slice).

**Tests.** Fairness property test; bandwidth goldens.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** No entity starves indefinitely.

### REPL-08 Ownership and netcode sinks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** Ownership and authority, with sinks that hand predicted and interpolated components to
netcode.

**Tests.** The vehicle-entry style ownership transfer test (on a generic prop).

**From REPL-01.** REPL-08 owns `ReplicationSink` and `set_owner` on the sealed
`ReplicationCommandsExt`.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Authority changes only on the server.

### REPL-09 Replay log

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** The server records the replicated stream to a log that plays back as a spectator client.

**Tests.** Replay golden.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Log format versioned.

### REPL-10 Join in progress

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06 | todo |

**Goal.** A client joining mid-session catches up with blob transfer of large state on the `blob`
channel (`Reliable { ordered: false }`), in messages within the channel's limit (256 KB at most),
under the joining client's send budget. QUIC is not used (reviews/tran05-phase-decision.md).

**Tests.** The JIP budget test at 16 clients.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Catch-up does not starve other clients' budgets.

### REPL-11 Tooling and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-07 | todo |

**Goal.** `repl.*` tools (per-entity bandwidth, relevancy for a client, priorities) and per-component
bandwidth goldens that flag outliers.

**Tests.** Contract tests.

**From REPL-02.** `net.repl.registry` returns `ReplicationRegistry::export_schema()`. Update
the Agent surface table's output to its shape.

**Done when.** `cargo test -p euc_replication -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Outlier flags name the component.

### REPL-14 Visibility policy hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-06 | todo |

**Goal.** A `RelevancyPolicy` hook anti-cheat implements, so a client never receives an entity the
policy drops.

**Tests.** The policy drop test.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy runs before priority.

### REPL-12 Serialise-once cache and parallel packet build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-07 | todo |

**Scope.** Serialise each component once per tick and build packets in parallel. Gate:
`bench_repl_150x60`, `bench_repl_48x128`.

**Spec.** Task slicing step 10.

### REPL-13 Fair accumulators, quantisation profiles and JIP at 150

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-12 | todo |

**Scope.** Fairness guarantees, distance-based quantisation, dormancy at scale, JIP at 150 players,
replay compression with trained dictionaries.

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

## Module rules for implementers

1. The server is authoritative; clients never decide replicated state.
2. Full-state replication (REPL-03) stays as the oracle every optimisation is tested against.
3. Decoding hostile bytes never panics.
4. Networking code gets a person's review (phase 3 risk table).
