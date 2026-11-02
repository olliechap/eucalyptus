# Replication build spec (`euc_replication`)

| | |
|---|---|
| Module spec | [networking/replication.md](../../modules/networking/replication.md) |
| Crates | `euc_replication`, `euc_replication_macros`, `euc_replication_attrs` (the `replicated` key table and the `rpc` argument rules; no dependencies), `euc_replication_mesh` (P7); the first three built by REPL-01 |
| Level now | started: the API skeleton and macros (REPL-01, review) |
| Next level | v1 for the multiplayer slice (P3b), v2 at 150 players (P6), server meshing (P7) |
| Checked against | `main` at `06e698b5` |

## Where the code stands

Under option C, replication is the core of P3b: it puts the single-player slice (P3a) on the
network. Settings: 14 keys, none live.

- REPL-01 (review): `euc_replication`, `euc_replication_macros` and `euc_replication_attrs`.
  `#[derive(Replicated)]` and `#[rpc]` check their keys against the attrs crate's table at compile
  time; `NetEntity`, `NetReplicate`, `NetId`, `Authority`, `Owner` and the opaque ids; a
  `ReplicationPlugin` that needs transport's and registers nothing; `ReplicationConfig` reads the
  `repl.*` settings and nothing reads it. No registry, sending or applying yet.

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
| P3b | M | REPL-01, REFL-04 | todo |

**Goal.** Components marked `#[replicated]` (with quantisation, priority and owner-only attributes)
register from reflection, with a schema hash for the handshake and codec binding through `NetCodec`.

**Tests.** Unit tests; a schema golden; a fixture component's `TypeInfo` carries `replicated`,
`replicated.*` and `net.*` (the REFL-04 keys), and `T::DESC` equals the runtime parse of those attrs;
`#[replicated]` without the derive and an unknown key are compile errors (`compile_fail` doctests).

**From REPL-01.** REPL-02 keeps the registry, the schema hash and golden, and registration from
`TypeInfo` through `euc_replication_attrs::parse_replicated`. `register::<T>()` refuses a type whose
`TypeInfo` disagrees with `T::DESC`. The schema hash hashes explicit codes for enum variants,
`priority.to_bits()` and the profile's bytes, never `Debug` text or declaration order. Its
compile-error tests already exist after REPL-01. Name `export_schema` here when this WP is
expanded; REPL-11's `net.repl.registry` uses it.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Registration order is sorted; the hash is stable across builds.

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
(`name` is reserved).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Every client-to-server RPC has a validator.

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
