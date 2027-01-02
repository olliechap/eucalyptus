# Replication (`euc_replication`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-11-06 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | networking |
| Layer | L3 World and systems |
| Crate(s) | `euc_replication`, `euc_replication_macros` (`#[replicated]` attribute and `#[rpc]`), `euc_replication_attrs` (the `replicated` key table and the `rpc` argument rules; no dependencies), `euc_replication_mesh` (server meshing: shard links, handoff, gateway; feature `server`, needed from P7) |
| Depends on | [transport](transport.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [asset-database](../assets/asset-database.md) (`AssetId`, `ContentHash`), [world-partition](../world/world-partition.md), [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [diagnostics](../core/diagnostics.md) |
| Used by | [prediction-lag-compensation](prediction-lag-compensation.md), [anti-cheat](anti-cheat.md), [online-services](online-services.md), [gameplay-framework](../gameplay/gameplay-framework.md), [vehicles](../simulation/vehicles.md) (via reflection attributes), [destruction](../simulation/destruction.md) (via a gameplay adapter), [animation](../simulation/animation.md) (via data, registered by gameplay), [narrative-cinematics](../gameplay/narrative-cinematics.md) (`#[replicated]` on the journal), [time-weather](../world/time-weather.md) (via data), editor-shell (studio) (PIE), [verification](../ai-tooling/verification.md), [telemetry-liveops](../build-ops/telemetry-liveops.md) (via metrics), [voxel](../rendering/voxel.md) (`euc_voxel_net`: edit RPCs, region entities, `multicast_reaches` (VOX-08d) and `multicast_reached` (VOX-12)) |
| Phase first needed | P3 (v1), v2 by P6, v3 (server meshing) by P7 |
| Status | Design |

## Implementation status

**Done.** The API skeleton and macros (REPL-01, done), the registry and schema hashes (REPL-02, done), and full-state replication, the oracle (REPL-03, done). Three crates at L3: `euc_replication`, `euc_replication_macros` and `euc_replication_attrs` (no dependencies). `#[derive(Replicated)]` requires exactly one `#[replicated(..)]` and writes `Replicated::DESC` from its keys: `stream` (`snapshot` or `event`), `condition` (`All`, `OwnerOnly`, `SkipOwner` or `TeamOnly`), `priority` (0.01 to 100), `max_hz` (1 to 128) and `profile` (a string holding `[a-z][a-z0-9_]*`, at most 32 bytes). `channel` and custom conditions are refused. Values go through REFL-04 canonical text and `euc_replication_attrs::parse_replicated`, the parser REPL-02 uses over `TypeInfo::attrs`, and a test shows `DESC` equals that runtime parse for every fixture. `#[rpc(to_server | to_client | multicast, reliable | unreliable, max_per_second = n)]` on a struct or enum implements `Rpc`, with `NAME` from `module_path!()`; `max_per_second` is required for `to_server`. Every key error is a compile error naming the key and what it accepts. `ReplicatedDesc` is `#[non_exhaustive]` with `DEFAULT` and const `with_*` builders. `NetEntity` is 22 index and 10 generation bits (`generation << 22 | index`). `NetReplicate` (with `template: Option<AssetId>`), `NetId`, `Authority` and `Owner` are immutable components. `ConditionId`, `ComponentNetId` and `NetClass` are opaque. `ReplicationConfig` reads the 14 `repl.*` settings; `repl.ring_ticks` is live (REPL-04), the rest are not. `ClientReplicationStats` lists bytes as `ByteCount { name, bytes }`, since reflection has no tuples. The registry (REPL-02): `ReplicationRegistryBuilder` registers `Replicated` components and `NetClassDesc` classes, and `finish(&mut World)` consumes it and returns an immutable `ReplicationRegistry`. `derive(Replicated)` also writes `Replicated::NAME`: since ECS-22 it is `<Self as TypePath>::PATH`, the type's reflected path, which is `concat!(module_path!(), "::", "<Type>")` unless the type pins `#[reflect(path)]`. `register` checks, in order, the `replicated` marker, that `NAME` is non-empty segments equal to `TypeInfo::path`, a built-in condition, the runtime parse of the stored keys, `DESC` against that parse (an exhaustive destructure, `priority` by bits), the derived `NetCodec` plan against reflection (a hand-written codec is refused), and that no other type has `NAME`; registering a type twice does nothing. `register_class` refuses a bad or duplicate name and any radius, priority or rate that is not finite and above 0, `max_hz` above 128, `min_hz` above `max_hz`, and a negative or non-finite dormancy. `finish` sorts components by `NAME` and classes by name in byte order, binds each component, keeping a registration the world already has (`World::component_id_of`) and otherwise registering it under `NAME` (ECS-11: a world refuses one name for two types, and the bare `TypeInfo::name` is not unique; since ECS-22 `World::register_reflect` uses the same path, so the two run in either order), keeping storage its owner chose, and computes `schema_hash` and `class_table_hash`: the first 8 bytes of blake3 (`ContentHash`) over a versioned (`SCHEMA_ENCODING` 1), domain-separated, fixed-width encoding that covers every `DESC` value, `MAX_BITS`, `MAX_DELTA_BITS` and the reflected codec plan, but not field or variant names. **Gap:** a nested type's own codec reaches the hash only through the outer `MAX_BITS` and the field's spelled type name, so a nested range change of the same width is not detected until the encoding recurses (version 2). `check_remote` gives `SchemaMismatch` or the new `ClassTableMismatch`. `export_schema` writes the JSON `repl_registry` returns, hashes as `{:#018x}` strings, pinned by a golden file. Each `RegisteredComponent` carries crate-private `encode` and `decode_insert` functions for REPL-03, which use `World::get` and `World::insert` only and return errors (`Decode`, or the new `ReplicationError::World`) on bad input. `NetClassDesc` and `AttrError` are `#[non_exhaustive]`; `NetClassDesc::new` and `with_*` build a class. `finish` checks both counts before binding anything, and records its world's `WorldId` (`ReplicationRegistry::world_id`). The oracle (REPL-03): the game's setup finishes each world's registry, adds `replication_channels` (`snapshot`, `events`, `rpc_unreliable`, `blob`, each at `MAX_MESSAGE_BYTES`) to both ends' layouts, and builds a `ReplicationHost` from the world, endpoint, transport events and registry; the host refuses a registry from another world (`WrongWorld`) or a layout without replication's channels (`Layout`). `ReplicationPlugin::new(role, host)` is `#[non_exhaustive]`: `DedicatedServer` and `ListenServer` run `ReplicationServer`, `Client` runs `ReplicationClient`, and the other roles are `UnsupportedRole`; the cores run in `NetReceive` (order 10) and the server's send in `NetSend` (order −10), at most once per tick, and tests drive them directly. At wire version 1, superseded by REPL-04's version 2 below, both ends sent a 29-byte `Hello` first (`WIRE_VERSION` 1, both hashes, the server's tick rate and tick); both still refuse a mismatch (`ProtocolVersion`, `SchemaMismatch`, `ClassTableMismatch`, `Protocol`), the server by disconnecting with `ProtocolError`. The server gives every entity with `NetReplicate` a `NetEntity` (lowest free index below 2^21, generation bumped on reuse, index freed once every client's view has accepted its `Despawn`), mirrors it in `NetId`, and keeps per client the entities it has spawned there and the encoded event-stream values it has sent. Each tick it diffs that view against the condition-filtered world and sends `Despawn`s, `Spawn`s (full state) and `EventState`s on `events`, recording each only when transport accepts it, then, at wire version 1, each spawned entity's whole snapshot-stream state in chunks (kind 1, retired by REPL-04, whose `SendMode::FullState` keeps this behaviour in `SnapshotMsg`s) on `snapshot`, packed in NetEntity order and queued from chunk `tick % n`; an entity too large for a chunk sends its snapshot components as `EventState`s. `All`, `OwnerOnly` and `SkipOwner` are checked per client on every path; `TeamOnly` reaches no client until REPL-06 (the host warns). The client validates each message whole before applying it, keeps a state tick per entity so it never applies older state, spawns proxies with `NetId` and `NetReplicate` and sends `NetSpawned` and `NetDespawned`, removes snapshot components a listed entity no longer has, and inserts a component only when its encoding changed. A malformed chunk is dropped; a malformed `events` message disconnects. `ReplicatedState` (encoded bytes per NetEntity and component) is what `ReplicationServer::view` and `ReplicationClient::state` give, and the tests compare them every tick on loopback, under loss and for late joiners. `ApplyReport` and `SendReport` count what each call did.

**Done (baselines and deltas, REPL-04, done).** Wire version 2, a change-driven gather into a shared state history, per-client acked baselines and the client's history:
- **Wire v2.** `snapshot` is `Unreliable`. `Hello` is 31 bytes: it adds the server's
  `ring_ticks` (0 from a client), which a client refuses outside 32 to 512. A v1 `Hello` is
  refused as `ProtocolVersion { local: 2, remote: 1 }` (`local: 3` since wire v3). `SnapshotMsg`
  (kind 5) carries groups ordered oldest baseline first (offset 0 is full state); each entity is
  an index delta, a 10-bit generation and its body's length in bits. A full body lists components
  by id gap; a delta body is a changed mask over the baseline's components, then presence and
  `encode_delta` for each changed one, then additions. Despawn hints are written empty, and so
  was the owner slot until REPL-08. `SnapshotNack` (kind 6, client to server) names 1 to 64
  entities. Kind 1 is refused. The decoder refuses every case the build spec lists without
  panicking or allocating from a decoded count, and applies nothing from a refused message.
- **Erased delta functions.** Each `RegisteredComponent` has crate-private `delta_encode(base,
  target, w)`, `delta_decode(base, r, arena)` and `read_value(r, arena)`. They decode `T`, use
  its `encode_delta`, `decode_delta` or `decode`, and return errors, never panic; the decoders
  append the value's encoding to a reused arena and leave it unchanged on an error. A type
  whose `NetCodec::DELTA_BITS` is set (TRAN-22) has its `delta_encode` work on the two encodings
  directly, with no decode and no float work, and write the same bits; `RegisteredComponent::
  delta_bits` says which.
- **The state history** (`history.rs`):
  - Per entity, it keeps a floor of every component's encoding plus per-component change
    records, linked newest first. Their payloads sit in a ring of `repl.ring_ticks` per-tick
    arenas.
  - A tick that leaves the ring folds into the floors, clears any head link to it, and its arena
    is reused.
  - An arena is kept while its capacity is at most twice the ring's peak use, so steady and
    periodic loads allocate nothing per change once the ring is warm. A one-off burst is freed
    once nothing in the ring comes near it. A load whose period is longer than the ring
    reallocates once per period.
  - `state_at(e, b)` is exact for every `b` in the ring and `None` outside it.
  - Encodings over 65,535 bytes, and entity floors that would pass it, are refused and counted
    (`SendReport::history_refused`).
  - At the P6 shape (60,000 entities, 4 components of 8 bytes, 3,000 changes a tick, 128 ticks)
    it holds 22,774,808 bytes of capacity, against the test's 24 MiB limit.
- **The change-driven gather** (`gather.rs`):
  - At bind it tracks removals for every bound component and for `NetReplicate`, `NetId` and
    `Owner`. Every input to the per-client facts is read through both changes and removals.
  - Each gather advances the change tick once, reads `removals_since` once and `changed_since`
    per component.
  - `assign` and the `NetId` restore run from its `NetReplicate` and `NetId` records, plus the
    entities waiting for an index; `Owner` changes and removals recompute the facts.
  - It encodes the changed components once, sorted by NetEntity, plus every component of the
    entities `assign` created this tick. A same-value write records nothing.
  - On `RemovalsLost`, and at the first send, it resyncs from the whole table, and `assign` and
    the facts use their full scans (`SendReport::resyncs`). Baselines are untouched.
- **Per-client baselines** (`server.rs`). Each spawned entity in a client's view has `acked` and
  `covered`, each a tick with the client's facts (whether it owns the entity), and a pending
  flag. In-flight snapshot messages are kept per client in send order with their entities;
  transport's ack raises `acked`, a loss (or a flight older than the ring) puts `covered` back to
  `acked` and queues the entity. No `SnapshotMsg` goes before transport acks the server's
  `Hello`. A `SnapshotNack` drops the named entities' baselines and their delta flights and
  queues them, at most 64 a client a tick (`nacks`, `nacks_dropped`).
- **Selection and encoding.** The candidates are the tick's changed entities the client holds
  and its queue, taken round-robin from a cursor after the last entity sent, until
  `MAX_PACKETS_PER_FLUSH` messages are queued. An entity goes as a delta against `acked` when
  that is inside the ring and has the same facts, else as full state; base and target are
  filtered by the facts. An empty delta is skipped and counts as covered when nothing newer is in
  flight, and is sent otherwise. Bodies are shared between the clients of one band (REPL-12)
  through a serialise-once cache keyed by (NetEntity, baseline tick or full, facts), cleared each tick
  (`cache_hits`). A steady send allocates nothing (`tests/alloc.rs`).
- **The reliable path.** `Despawn`, `Spawn` and `EventState` stay REPL-03's walk of the whole
  view, as one ordered pass over the view and the table, skipped while neither changed. In delta
  mode the `EventState` and oversize checks look only at entities whose state, owner or limit
  changed, new ones, and ones a refused write skipped. An entity whose full state does not fit
  one message keeps the `EventState` path; becoming oversize drops its baselines, so it starts
  over with full state once it fits.
- **The oracle.** `SendMode::FullState` sends every spawned entity's full filtered state every
  tick, packed in index order and rotated by `tick % n`, from REPL-03's full gather.
- **Client.** It handles `events` first, then each `SnapshotMsg`, which it decodes whole
  (duplicates, ranges, lengths, padding, deltas against its history) before applying any of it.
  Its history keeps, per NetEntity, mapped or not, each received tick's full state for the
  server's `ring_ticks` behind the newest `SnapshotMsg`, always keeping each entity's newest;
  an entity's older states go when it gets a new one. States live in per-tick arenas, one per
  tick of the ring, with a reused per-entity index; an arena is reclaimed when a tick of the
  ring needs it, and a state in it that is still its entity's newest moves to a kept store
  first. A message decodes into a reused scratch before anything applies, and a steady receive
  allocates nothing (REPL-23, `tests/alloc.rs`). It
  applies a state only when it is not older than the entity's state tick. An unmapped entity's
  states are the 1 s buffer, kept in order of their newest tick: dropped 1 s after their
  newest, at most 1,024 entities, oldest dropped first, so pruning costs what it removes; a `Spawn` applies the newest buffered state newer than it. A missing baseline
  skips the entity (`missing_baseline`) and, in the newest message, nacks it, at most once per
  entity every 250 ms; an older message for an entity already holding newer state, or one whose
  `Despawn` overtook it, is dropped as stale or unknown. `Spawn` maps before inserting and
  despawns on a world error (N4). `Despawn` drops the history.
- **Snapshot.** `ReplicationServer::snapshot()` is a borrowed view of the newest sent tick's
  unfiltered snapshot-stream state in the history (`None` in `FullState`).
- **Tests.** `tests/deltas.rs` runs 64 seeded cases at 10% and 30% loss with jitter,
  reordering and duplication through spawns, despawns, index reuse, owner and condition changes,
  removals, re-adds and oversize transitions, and checks every tick that each client's
  snapshot-stream state equals the server's view at its state tick (oversize entities, whose
  `EventState`s apply one at a time, are skipped); `missing_baseline` stays 0. The spec's 10,000
  cases per CI run are not met; they are for the nightly runner. `tests/oracle.rs` runs in both
  modes.
- **Budget.** `bench_repl_16x60` (16 clients, 2,000 entities, 10% changing a tick, every client
  holding every entity, release, a shared cloud container that varies about 30% run to run):
  2.5 ms a tick against the 0.2 ms target and 0.4 ms hard limit, merged as a delegated person
  check. About 62% is selection and message writing and 35% the `EventState` and oversize
  checks, all per client and single-threaded: REPL-21 (dense records), REPL-20 (per-entity
  checks shared across clients) and REPL-07 (the budget, which gates 0.4 ms at P3b) take it on.
  One client's receive of 200 changed entities of 2,000 held is 0.61 ms.

**Done (ownership and the owner slot, REPL-08, done).** Wire version 3:
- **`set_owner`.** `ReplicationCommandsExt` (sealed, for `World` and `Commands`) has
  `set_owner(e, owner, at_tick)`. `at_tick: None` writes or removes `Owner` and cancels a pending
  change. `Some(t)` inserts the server-only `OwnerChange { owner, at_tick }`, which a later call
  replaces and removing it cancels. The server core reads it through change stamps and removals
  in `receive` and applies it in `NetReceive` of tick `max(t, now)`, before that tick's
  simulation. Writing `Owner` directly still works.
- **Telling the client.** `Spawn` carries an `owned` bit; `Ownership` (kind 7: tick, NetEntity,
  `owned`, `at_tick ≥ tick`) goes to the old and new owner as soon as a change is scheduled, and
  for a direct write on the tick it is gathered, retried on `WouldBlock`. The client sets the
  proxy's `Owner(c)` (its own connection id) at the first server tick heard at or after
  `at_tick`, fires `NetOwnership` once per change on receipt (a repeat of the pending or applied
  state is ignored), gives `ownership(net)` (current and pending), and
  restores `Owner` where client code changed it (`owner_restored`). Counts: `ownership`,
  `ownership_late`. An `Ownership` for an entity it does not hold is `dropped_unknown`.
- **Owned resend.** An owned entity is sent every tick until acked, at most 8 per client per tick
  (`owned_resends_deferred`); the rest resend on loss.
- **The owner slot.** `ReplicationServer::set_owner_slot(conn, bytes)` (at most 64 bytes, else
  `Protocol`) goes in that client's first `SnapshotMsg` of the next send, or an empty one, never
  before the `Hello` is acked; `ReplicationClient::take_owner_slot()` hands over the newest slot
  once, only when newer than any handed over (`owner_slots`).
  `ReplicationServer::slot_acked_tick(conn)` (NETC-32) gives the newest tick whose message
  carrying a slot was acked, from the last 64 slot messages in flight, so netcode can repeat a hit
  confirm until a snapshot sent at or after it arrives; a lost message drops out of the list.
- **`request_full_state(&[NetEntity])`** puts entities in the next `SnapshotNack`, ahead of
  missing baselines, under the same cap and throttle.
- No client message changes ownership: kinds 7, 2 and 4 from a client, and anything but a nack
  on `snapshot`, are counted and dropped.
- **Tests.** `tests/ownership.rs`: vehicle entry and exit on a generic prop (clean and at 10%
  loss, both modes, a server `Tick` system checking the switch tick), late, replaced, cancelled
  and direct changes, restored client writes, owned resend and its cap, the slot (clean and
  reordered), full-state requests, and client claims. Server `tests/alloc.rs` stays at 0 with
  owned entities and slots set.

**Done (netcode sinks, REPL-22, done).** `ReplicationSink` (`accepts(&RegisteredComponent,
owned)`, `receive(world, entity, tick, SinkValue)`, `remove(.., SinkRemoval)`) and
`ReplicationClient::add_sink`:
- **Routes.** Each component has an owned and an unowned route, built at `add_sink`. The first
  sink that accepts wins, and unrouted components go to the world. `add_sink` is closed at the
  first `receive` and after 255 sinks (`SinksClosed`).
- **Pinned** (SCRIPT-32a, done). `ReplicationSink` carries `euc_kernel::code_pin_method!()`,
  and the client keeps each sink with the pin on its type's code until it drops, so a plugin
  host refuses to unload the plugin a sink came from while the client lives. A relevancy policy
  is pinned the same way from when the server holds it (added with `add_policy`, or queued
  through the world and taken at the next send).
- **Ownership at the value's tick.** A value at `T` routes by ownership at `T`, counting an
  announced change from its `at_tick`. Both streams route, including an oversize entity's
  snapshot-stream components on `events`.
- **What a sink gets.** Every applied state hands each routed component as a `SinkValue`:
  - `downcast_ref::<T>()`;
  - `component()`;
  - the full `encoding()`;
  - `changed()` and `owned()`.

  It is decoded on the stack, with no allocation per value. In delta mode an entity is in a
  snapshot only when it changed, so a still entity's sink gets nothing until it changes
  (NETC-05 holds it at its newest state).
- **Presence.** Replication keeps routed components present in the world: it inserts them on
  `Spawn` or when they appear, and removes them on the server's removal (`Server`). The sink owns
  the value.
- **The switch.** When ownership switches, the old sink gets `Rerouted` and the new route the
  newest value held.
- **The proxy going.** A despawn or a lost connection gives `Despawned`.
- **The record.** Each (proxy, component) has a record of the newest value. It keeps a sink's
  ticks from going backwards and feeds `state()`, so the oracle covers routed components.
- **Sinks cannot fail.** One that despawns its proxy skips the rest of that proxy's state.
- **Counts:** `routed` and `routed_removed`.

**Done (dense records and the send path, REPL-21, done).** No wire or behaviour change; every earlier test passes unchanged and `tests/alloc.rs` still counts 0.
- **Per-client records.** Each view's records are 16 bytes of hot fields in a compact list: the NetEntity, `acked` and `covered` as the low 32 bits of their ticks (read back against the newest tick sent), and flags. Every time the send tick moves 2^30 past the last sweep, at once on a jump, stored ticks older than 2^30 are raised to that age, so none can alias; raising rather than clearing keeps idle entities covered. An open-addressed index (linear probing, at most 3/4 full) maps a NetEntity index to its slot in O(1), with the generation checked on every lookup. The `events` bookkeeping sits in a cold side table that only entities with event-stream state or a pending `Spawn` use.
- **Server tables.** The NetEntity table and the entity-to-NetEntity map are arrays by index. The serialise-once cache finds a change by index, not by searching the change list.
- **The send path.** `write_snapshot` copies cached bodies 64 bits at a time. Candidates go round-robin in index order, so a message's plan is put in wire order (groups by offset, then index) by a counting pass, with no sort per flush. REPL-07 replaced the counting pass with a sort of each message's plan, since priority order is not index order; its cost is REPL-35's.
- **Order.** Spawns and despawns keep NetEntity order; `Snapshot::entities` is in index order. The per-client walk looks each side up in the other instead of merging two trees.
- **Memory.** At the P6 shape (150 clients holding 8,000 of 60,000 indices each) the hot records are 19.2 MB; the lookup tables add 6.4 MB, 25.6 MB in all (21.3 bytes per entity), inside the 64 MB server budget.
- **Pinned bytes.** `every_payload_sent_is_pinned` asserts a digest of every payload a seeded session sends (both modes, loss, spawns, despawns, index reuse, ownership, oversize), generated on `main` before REPL-21. REPL-20 and REPL-07 reuse it.
- **Budget.** `bench_repl_16x60`: 0.7 ms a tick, from 2.6 ms on the same container (gather 0.10 ms, `Spawn`/`EventState` checks 0.20 ms, snapshot selection and writing 0.36 ms). REPL-20 and REPL-07 take on the rest of the 0.4 ms limit.

**Done (change-driven reliable sends, REPL-20, done).** No wire or behaviour change: `every_payload_sent_is_pinned` and every oracle test pass unchanged in both modes.
- **Despawns and spawns.** A view walks the table once, on its first send. After that its `Despawn`s are the send's retired entities it holds and its `Spawn`s the send's new entities, plus a per-client pending list of each for what `WouldBlock` held back or a write failed on, each in NetEntity order.
- **Shared per-entity work.** A `Spawn` is encoded once per entity and facts value (owned or not) a tick and sent to every client with those facts; an entity's condition-filtered state and its snapshot body size, which gives the oversize verdict against each client's limit, are computed once per entity and facts value a tick. Per client only the filter, the comparison with its records and the record update remain. The caches are arrays by NetEntity index stamped with the tick, so nothing is cleared per send.
- **Measured.** `SendReport::reliable_visits` counts the entities the reliable path looks at: 0 on a quiet tick (`a_quiet_tick_visits_no_entity`), and only a new entity when one spawns.
- **Budget.** `bench_repl_16x60` 0.6 ms a tick (0.62 ms mean, against 0.63 to 0.66 ms on `main` the same hour), split gather 0.10 ms, reliable checks 0.20 ms, snapshot send path 0.33 ms. The bench changes state, not membership, so the walk REPL-20 removes was already skipped there; what is left on the reliable path is each client's comparison of 200 changed entities with its records. REPL-07 takes on the 0.4 ms limit.

**Done (owned entities in every snapshot, REPL-24, done).** Each entity a client owns is a candidate in every snapshot to that client, sent as an empty delta entry when unchanged, so its sink (prediction) gets a server state every tick. Up to 8 a client a tick go, in round-robin order; the rest count in `owned_resends_deferred`. No wire change; unowned entities keep the empty-delta skip.

**Done (owner-exact values, REPL-25, done).** Wire version 6 and schema encoding 3, on the plan in `reviews/repl25-plan.md`. A component marked `#[replicated(owner_exact)]` (a bare flag in the `replicated` key table, stored in `ReplicatedDesc::owner_exact`) goes to its entity's owner bit-exact and to every other client on its codec's grid. `NetCodec` has an exact form beside the shared one (`EXACT`, `MAX_EXACT_BITS`, `MAX_EXACT_DELTA_BITS`, `encode_exact`, `decode_exact` and the two delta calls); the derive writes it for every type with a quantised `f32` in it, sending such a field as its 32 bits, comparing floats by bits in deltas, and nesting through `encode_exact`; a type with none keeps its shared form. The registry builds an exact codec for a snapshot-stream component that has the flag and an exact form. The server keeps a second `StateHistory` of exact encodings for those components on entities with an `Owner`, re-encoded when the owner changes, and a send to the owner substitutes them; every full body on the wire starts with an `exact` bit, a delta inherits its baseline's exactness, a baseline whose exactness differs from the target goes as full state, and the client stores the bit with each state. Spawns, `EventState`, the full-state oracle and replay records stay quantised. The schema hash covers the flag and the exact sizes, so builds before and after refuse each other; both pinned empty hashes, the golden schema, the wire digests, the bandwidth goldens and the replay golden moved. `owner_exact.rs` checks that only the owner gets exact values, bit-equal to the server's, through loss and an owner change, and that everyone else gets the quantised encoding byte for byte. The gameplay mirrors (`NetPawn`, `NetAimStance`, `NetWeapon`, `NetProjectile`) use it and no longer store their values on the codec grid.

**Done (RPCs and validators, REPL-05, done).** Wire version 4 and schema encoding 2, on the
plan the Decision Maker ruled on in `reviews/repl05-plan-review.md`:
- **Registration.** `register_rpc::<R>()` takes `ToClient` and `Multicast` RPCs;
  `register_rpc_validated::<R>(validator)` takes `ToServer` ones, so every client-to-server RPC
  has an `RpcValidator` (`validate(from, &R, &World) -> Result<(), RpcRejectReason>`, closures
  included) by construction. Refused: a `ToServer` RPC without a validator
  (`RpcNeedsValidator`), a validator on another direction (`RpcValidatorUnused`), a `ToServer`
  `MAX_PER_SECOND` of 0, hand-written impls included (`RpcWithoutLimit`), a `NAME` that is not
  `path::Type` (`BadRpcName`), two RPCs with one `NAME` or one RPC twice (`DuplicateRpc`), and
  more than `MAX_RPCS` (4,096). `finish` sorts RPCs by `NAME`; an RPC's wire id is its index
  (`rpc_id::<R>()`, `rpc(id)`, `rpcs()`).
- **Schema hash, encoding 2.** After the components, a `u32` RPC count and, per RPC in id order,
  its name, direction, reliability, limit, `MAX_BITS` and derived codec plan (or a marker for a
  hand-written codec; an inner field's type is covered by `MAX_BITS` only, since RPCs need not
  reflect). Validators are not hashed. Both pinned empty hashes and the golden schema moved;
  `export_schema` lists `rpcs` (id, name, direction, reliable, max_per_second, max_bits, plan).
  The nested-codec gap above stands: version 2 does not recurse.
- **Wire version 4.** `Rpc` is kind 8 both ways: `{kind, tick u64, rpc id u16, [NetEntity 32,
  multicast only], payload}`, the payload the RPC's `NetCodec` bits padded to a byte and at most
  `MAX_RPC_BYTES` (1,024). Reliable RPCs go on `events`, unreliable ones on `rpc_unreliable`. The
  server's tick goes in server messages, the newest server tick heard in client ones.
- **Sending.** `ReplicationClient::send_rpc(rpc)` (`ToServer`) and the server's
  `send_rpc_to(connection, rpc)` (`ToClient`) and `multicast(about: NetEntity, rpc)` queue the
  encoded message, at most `MAX_QUEUED_RPCS` (64) per connection or for multicast
  (`RpcQueueFull`); the wrong direction, an unregistered RPC, an oversize payload and no
  connection are refused. The server writes queues in `send` after the tick's `Spawn`s; the client
  in the new `ReplicationClient::send`, which the plugin runs in `NetSend`. A reliable RPC that
  transport refuses for backpressure stays queued in order, a reliable multicast copy included (in
  that client's queue, dropped and counted only past 64). A multicast goes to each client whose
  view holds `about` then, decided in one function (`multicast_relevant`), which REPL-06 keeps.
  `SendReport` counts `rpcs` and `rpcs_dropped`.
- **The client's limiter.** `send_rpc` takes a token from its own bucket (`MAX_PER_SECOND` a
  second, a burst of the same, refilled by the client's simulation tick, which the plugin sets
  each `NetReceive` from the kernel with `set_tick`, so frames without a tick add nothing) and
  refuses `RpcRateLimited` locally. The server's bucket holds three times the burst
  (`SERVER_BURST_SECONDS` 3, since REPL-42), so a burst the network delays and delivers at once
  still fits: an honest client at its limit gets 0 server rate-limit rejections over a 30 ms link
  with 8 ms of jitter and 0 or 10% loss, on six seeds.
- **Burst headroom against loss stalls (REPL-42).** A loss holds the reliable `events` stream
  back, and what queued behind it lands at once when it clears: the client's burst plus its
  rate times the stall `H`, so the server needs a bucket of about `1 + H` seconds of the rate.
  Measured with an honest client at its full rate (4 and 60 a second), 64 seeds of 40 s on each
  named conditioner link but `lan` and on VOX-08e's 20%-random-loss link (80 ms, 15 ms jitter):
  the smallest bucket that refused nothing was at most 1.42 s on `cross_continent`, 1.27 s on
  `mobile_hotspot`, 2.07 s on `terrible` (longest gap between arrivals 124 ticks, about 2 s) and
  2.22 s on the 20% link (131 ticks), with p90s of 1.73 s and 1.82 s on the last two. At 2 s,
  `terrible` and the 20% link refused an honest client on 5 of 256 runs. `SERVER_BURST_SECONDS`
  is 3: it holds every stall measured on 64 seeds with 0.78 s to spare and on 256 with 0.45 s (2.55 s, the 20% link at 4/s); on 4,096 seeds a case (`rpc_burst_measurement`, REPL-46; 40,960 sessions, of which seed 1002 on the 20% link did not connect at either rate, 2 sessions, and 40,958 ran) one honest run was refused (`terrible` at 4/s, seed 1412, needing 3.02 s). Counting refusals and sessions that did not connect together over every seed, `terrible` at 4/s and the 20% link at each rate had 1 failure in 4,096, a rate of 0.024% with a one-sided 95% upper bound of 0.116%, and every other case 0 with a bound of 0.073%, all under the 0.5% the harness asserts and the about 0.47% security accepted (batch54-ruling Q3). The worst needs on 4,096 seeds: 1.63 s on `cross_continent`, 1.72 s on `mobile_hotspot`, 3.02 s on `terrible` and 2.95 s on the 20% link. A stall longer than about 2 s
  can still refuse part of what it held. The cost is flood resistance: a client that ignores its
  limit, or idles and then floods, gets two extra seconds' worth through at once, not one; after
  that it is held to its rate as before. No refill rule tells a delayed honest burst from a
  banked one: a client that ignores its limit gets at most two extra seconds' worth through,
  once per idle. Security approved the trade and kept it a constant, not a setting
  (`reviews/p4m-repl42-burst-ruling.md`). The guard test
  `an_honest_client_at_its_full_rate_is_never_rate_limited_on_the_supported_links` fails if the
  worst need on its fixed seeds passes `SERVER_BURST_SECONDS` − 0.5, `rpc_burst_measurement`
  (ignored) prints the table, and `euc_voxel_net`'s full-rate bad-link test requires no
  `RateLimited` on its eight seeds.
- **Receiving on the server.** In `receive`, before the tick's gameplay: an unknown id, a
  `ToClient` or `Multicast` id, an oversize payload, and a malformed one (a decode error, a value
  outside its declared range, trailing bytes, a set padding bit, or the wrong channel for its
  reliability) are protocol errors: the rejection is recorded, then the client is disconnected.
  The rate limit (a token bucket per connection and `ToServer` RPC, refilled by the server tick)
  and the validator are gameplay rejections that never disconnect. An accepted RPC goes into the
  world resource `RpcInbox<R>` as `RpcReceived { from, rpc, tick, about }`, so gameplay reads
  them during the next tick (ECS events reach readers one run later, which is why RPCs use a
  resource; deviation from the spec's `Events<RpcReceived>`). Under the plugin the inboxes are
  emptied in the first `NetReceive` after a `Tick` has run, so on a client or listen server whose
  frames outrun its ticks every RPC still reaches a tick; a frame with several ticks shows them to
  each, and a reader that must see each once drains. A core driven directly empties them in each
  `receive`. A rejection goes into the resource `RpcRejections` as
  `RpcRejected { from, rpc, reason, disconnected }`, at most 16 per connection between emptyings
  (`MAX_RECORDED_REJECTIONS`), and always into `rpc_stats()` (per reason, per RPC, and
  disconnects); its bytes are not kept. Validators must not panic (under the plugin a panic
  poisons the world's lock), and an RPC with a hand-written codec parses client bytes with game
  code, which the registration docs say. A queued message holds its exact length. Buckets exist only for the `ToServer` RPCs a
  connection has sent and go with it (`rpc_buckets()`).
- **Server kinds from a client.** `Spawn`, `Despawn`, `EventState` and `Ownership` from a client
  are now protocol errors that disconnect it (the note REPL-08 left for REPL-05), where REPL-08
  dropped and counted them; other unknown kinds are still dropped and counted.
- **Receiving on the client.** A `ToClient` or `Multicast` RPC goes into its `RpcInbox` with the
  server's tick (and `about` for a multicast). A `ToServer` id, an unknown id, a malformed or
  oversize payload or the wrong channel from the server is a protocol error.
- **The function form of `#[rpc]`.** On a free function it keeps the function and generates a
  struct named for it in `PascalCase`, a public field per parameter carrying the parameter's
  `#[net(..)]`, deriving `NetCodec`, `Clone`, `Debug` and `PartialEq`, with `Rpc` and `call(self)`,
  which calls the function. `self`, generics, `async`, variadics, patterns and `impl Trait`
  parameters are compile errors naming the parameter. `name = ".."` stays reserved.
- **Tests.** `tests/rpc.rs`: reliable RPCs arrive once in order and a server `Tick` system reads
  them on the tick they arrived; unreliable ones arrive under no loss; `ToClient` reaches only its
  client and a multicast only clients holding the entity (not one despawned that tick, an unknown
  one, or a client that has not spawned it yet); ten protocol-error cases and the four server
  kinds each disconnect the attacker while the honest client's RPCs still arrive; a flood and a
  validator refusal never disconnect; the client limiter; buckets freed on disconnect; send
  refusals; a bad server RPC disconnects the client; the message bytes. `tests/registry.rs`:
  registration refusals, sort order, the hash moving with an RPC but not with a validator, and the
  golden schema. `tests/alloc.rs`: 20,000 seeded random messages into each of the server's and
  the client's RPC decoders (`euc_replication::fuzz`, the fuzzers' entry points) with no panic
  and no allocation over 64 KB. Compile checks for the function form.

**Done (interest management, REPL-06, done).** No wire change, on the plan the Decision Maker
ruled on in `reviews/repl06-plan-review.md`:
- **Modes.** `ReplicationConfig::relevancy` (`with_relevancy`, not a setting) or
  `ReplicationServer::set_relevancy_mode` picks `RelevancyMode::Spatial`, the default, or
  `Everyone`, which keeps the pre-REPL-06 behaviour of every entity to every client and is what
  tests and tools that want it now set. Spatial fails closed: an entity is relevant to a client
  only for a reason below.
- **Always relevant.** An entity whose class is global (`NetClassDesc::with_global`, not hashed,
  for game-mode state and the like), one the client owns when its class is
  `always_relevant_to_owner`, and one forced with `force_relevant(entity, client, until_tick)`
  (on `ReplicationCommandsExt`, for World and Commands) until that tick. These skip policies and
  never leave on distance.
- **Spatial.** An entity is placed by `NetOrigin(WorldPos)`, a mutable component the game keeps
  where the entity is. A client's view is `set_view(connection, Option<ViewPoint>)` (position and
  direction), or, under `ReplicationPlugin`, the world resource `NetViews`, which overwrites it
  each send (`apply_views`). A 2D grid of 128 m columns (`CELL_SIZE_M`, on X and Z, sorted
  columns and no hashing, behind a crate-private seam shaped like world-partition's
  `cell_membership`) answers one batched query per send at the largest stay radius. An entity
  enters at its class radius and stays to `repl.relevancy_hysteresis` times it, compared as
  squared distances. Beyond that it stays relevant, and is still sent, for `repl.despawn_grace_s`
  in ticks, then leaves. Both settings are now live. An unplaced entity whose class is not global
  is withheld and counted (`withheld_unplaced`). A client with no view gets no placed entities,
  counts `no_view`, and warns once after a second.
- **Policies.** `add_policy(impl RelevancyPolicy)` registers policies in order. Each sees the
  client's `ClientView` (connection, `view_position() -> Option<WorldPos>`,
  `view_direction() -> Option<Vec3>`, `team() -> Option<NetTeam>`, `is_relevant`), the world and
  the spatial candidates, and returns `Keep`, `Drop` or `Scale(f32)` per candidate (`Scale` is
  kept for REPL-07). A new candidate is judged by every policy on the tick it enters; the rest on
  the policy's cadence, offset by connection. A `Drop` takes the entity out at once, with no grace.
- **Leaving and re-entry.** A client's relevant set is diffed each send into entered and left
  lists. Entered entities are spawned and left ones despawned on the reliable path, both checking
  relevance, so a pending `Spawn` for an entity that has left is not sent and a pending `Despawn`
  for one that came back is not either. `NetDespawned` now means the entity left this client's
  view. Re-entry is a fresh spawn with full state. An owned entity whose class is owner-always
  never leaves its owner. Every send path, snapshot full states and deltas, `EventState`s,
  `Ownership` and multicast, sends only about an entity that is spawned **and** relevant to the
  client (grace included): while a `Despawn` is held back (a client can hold it by withholding
  acks) nothing more about the entity goes, and one that comes back before it goes is sent in
  full again. A multicast RPC (REPL-05) still goes to the clients holding the
  entity after that send's `Spawn`s and `Despawn`s, which now follows relevance: a policy's drop
  is excluded and an entity in grace included.
- **Teams.** `NetTeam(u16)` (immutable component) is an entity's team; `set_team(connection,
  Option<NetTeam>)` or `NetViews` sets a client's. `TeamOnly` now passes when both match; `None`
  matches nothing. Facts per record are now owner and same-team (`FACTS_VALUES` 4), so a team
  change on either side re-sends what it changes. The host no longer warns about `TeamOnly`.
- **Dormancy.** An entity unchanged for its class's dormancy delay is dormant (`is_dormant`,
  counted in `dormant`) until it changes or `wake(entity)` is called. State and stats only: no
  relevancy recheck is skipped. `repl.dormancy_s` stays not live; the class value is used.
- **The oracle.** `view()` lists only entities relevant to the client, with the client's facts.
- **Retries fixed on the way.** An `EventState` or `Ownership` message transport fails on is
  retried; before, it was lost until the entity changed again.
- **Testing hook.** The `test-faults` feature (dev only) injects transport refusals per
  connection and message kind, so held-back spawns and despawns are tested.
- **Counts.** `SendReport` gains `relevancy_enters`, `relevancy_leaves`, `relevant`,
  `relevancy_visits`, `relevancy_dropped`, `no_view`, `withheld_unplaced` and `dormant`.
- **Tests.** `tests/relevancy.rs`, 15 tests: the radius, hysteresis and grace walk; churn at the
  edge; global, owned, forced and unplaced entities; no view; teams; a policy's verdict on entry
  and its drop; forcing past policies; dormancy; re-entry; held-back spawns and despawns; the
  oracle seeing a lost spawn; retried sends; convergence under loss; and a pinned hash of every
  client's relevant set on a seeded walk. Three of them were checked against a mutant that each
  catches. `tests/alloc.rs`: a spatial send with moving views allocates nothing.
- **Measurements.** `bench_repl_relevancy_16x60` (16 clients moving over 1 km², 1,800 props at
  150 m and 200 moving pawns at 1,000 m): 1.0 ms a tick median, 357 relevant per client;
  reported, not gated. `measure_relevancy_64x10k` (the pass alone, 64 clients, 10,000 entities on
  11 km × 11 km): 7.1 µs per client per tick, 0.46 ms a tick. `bench_repl_16x60` is unchanged at 0.6 ms.
- **Not done here.** No game writes `NetOrigin`, `NetTeam` or `NetViews` yet (GNET-14). Scale
  verdicts reach priorities with REPL-07; the visibility policy is REPL-14.

**Done (rejection totals for anti-cheat, ACHT-04, done).** `RpcRejections::totals()` counts
every refusal of each connected client since it connected, as `RpcRejectionTotals { protocol,
rate_limited, invalid }`, including the ones past the 16 listed, and an entry goes once the client
has left and the RPCs have been delivered. Anti-cheat diffs these for rates.
`RpcRejections::record` lists and counts a refusal for a host that refuses an RPC some other way,
or a test. `tests/rpc.rs` checks the totals after a flood and their pruning after a disconnect.

**Done (the visibility policy hook, REPL-14, done).** No wire change, on the plan ruled in
`reviews/repl14-plan-review.md`. `RelevancyPolicy` has a typed `ClientState` passed to `filter`;
replication keeps it behind an erased wrapper, so a policy never sees `Any`. A slot per (client,
policy) is made on the client's first pass, a fresh one for a new connection that reuses an id,
and freed with the client; an id that is not connected never gets one. A plugin without the
server's handle queues a policy with `ReplicationCommandsExt::add_relevancy_policy` (on `World` or
`Commands`): the server takes it at its next send, after the policies it already has, in the order
queued; on a client it does nothing and warns once. `ReplicationServer::policies()` lists the
names in order. A policy added either way judges every candidate at its first send, not only on
its cadence, so an entity already relevant that it drops leaves at that send. Policies run in the
relevancy pass, before the send is built and before any priority (REPL-07). Tests in
`tests/relevancy.rs`: a seeded property test (two random-drop policies at cadence 1 and 4, two
clients over a 10%-loss link, both send modes, with and without the clients' `Despawn`s held
back) checks that no snapshot value, event state, ownership change or multicast reaches a client
about an entity a policy dropped for it; a policy added mid-session, through the queue or the
handle, drops a relevant entity at the next send; queued order; and state per client and per
policy, freed on disconnect.

**Done (priorities and the bandwidth budget, REPL-07, done).** No wire change, on the plan
ruled in `reviews/repl07-plan-review.md` (R1 to R8 and its appendix):
- **Budget: not met at P3b; carried to REPL-12, and open in REPL-49.** `bench_repl_16x60` 0.59 to 0.64 ms a tick
  (after option A, measured) against the 0.4 ms hard limit and 0.2 ms target, at the default
  64/128 KB/s and saturated (1,618 deferred a tick). Unbudgeted 0.64 ms: the budget's CPU per
  KB/s is about 0. Profile: `reviews/repl07-gate-profile.md`.
- **Priority.** REPL-04's accumulator evaluated lazily: age since the client's copy (`covered`,
  falling back to the acked baseline on loss) times a `u8` log-quantised weight, boosted by
  `repl.change_boost` when the newest change is this tick. The weight is class × component
  priority × `clamp(1 − d/r, 0.05, 1)²` × 2 in view × the policy scale, computed in the relevancy
  pass and cached per held record against a relevancy epoch (2 bytes per record).
- **Selection.** Owned entities first (written in debt, counted); entities whose age reached
  `tick_rate / min_hz` next, most ticks past its deadline first (earliest deadline first); then
  the top `k` by priority. The first entry that
  does not fit ends the walk. `max_hz` holds an entity in the queue.
- **Backlog.** What the budget holds back stays in a per-client backlog in `(base tick,
  NetEntity)` order. A send judges only its head: every due entry, then entries until the largest
  weight × age cannot beat the `k`-th best. Held ties go oldest first.
- **Budget.** A per-client bucket refilled at the lower of `repl.budget_kbps_avg` and transport's
  `available_bandwidth()`, holding one send's worth of `repl.budget_kbps_peak`. Reliable
  replication bytes (despawns, spawns, ownership, event states, RPCs) are charged and never
  deferred, into debt floored at a second of the peak.
- **Reliable steps.** Merged instead of re-sorted, and a snapshot-only change whose bounded body
  fits the client's limit skips the oversize check (`reliable_skipped`).
- **Owned turns.** Under REPL-24's cap of 8 owned entries a send, an unchanged owned entity that
  missed the last send still goes when changed ones fill the cap: each of I unchanged ones is
  resent within 2·I ticks, at most one past the cap a send.
- **Deviation.** `ent_prio` runs per changed entity each tick (about 6 µs), since it carries the
  oversize skip's body bound.
- **Stats.** `SendReport` gains `budget_bytes`, `budget_deferred`, `deadline_misses`,
  `max_age_ticks`, `owned_in_debt` and `reliable_skipped`; `ClientReplicationStats` fills
  `mean_staleness_ms`, `budget_saturation`, `bytes_per_s` and `sent_entities_per_s`.
- **Settings.** `repl.budget_kbps_avg`, `repl.budget_kbps_peak` and `repl.change_boost` are live.
- **Dormancy.** An unchanged entity is never a candidate, so it costs no send. `is_dormant` is
  still only a stat; dormancy at scale is REPL-13.
- **Memory.** Records are 23.4 bytes per entity at the P6 shape (28.1 MB).
- **Tests.** `no_entity_starves_over_100k_schedules` (no entity lacks a change past its deadline
  and one tick over 100,000 seeded schedules); `bandwidth_golden` (8 clients, 1,000 entities,
  saturated, bytes pinned, run twice; far props p99 58 ticks, which misses the 500 ms p99 target
  and meets the 1 s hard limit; pawns within 100 m max 2 ticks); a held entity that leaves is
  never written; a saturated budgeted send allocates nothing. Every payload pin is unchanged.
- **Benches.** `bench_repl_16x60_unbudgeted` 0.64 ms; `bench_repl_churn_16x60` 1.2 ms;
  `bench_repl_relevancy_16x60` 1.3 ms (+8% against `main`); `measure_relevancy_64x10k` 8.7 to
  9.1 µs per client (+10 to 16%, the weight now computed in the pass).

**Done (tooling and the agent surface, REPL-11, done).** No wire or behaviour change:
- **Bandwidth by class and component.** The snapshot writers record each component's bits as
  they write a body, and every body transport accepts adds its bits to the client's totals by
  class and by component. `client_stats` now fills `bytes_by_class` and `bytes_by_component`:
  bytes a second averaged over the client's sends, largest first. Only snapshot bodies count;
  events, RPCs and headers do not.
- **Explaining relevancy.** `ReplicationServer::explain_relevancy(connection, net)` gives a
  `RelevancyExplanation` (`#[non_exhaustive]`): relevant or not, the mode, the class, global,
  owner and owned by this client, forced, origin, view and distance, the class radius and stay
  radius, the grace end, the priority weight and the policies' names. A policy's verdict is not
  kept per entity, so an entity in range and not relevant names the policies that may have
  dropped it. `covered_tick`, `last_send_tick`, `registry` and `ClientView::relevant` are new
  read-only accessors.
- **`ReplSurface`** behind the new `tools` feature, registered by `euc_engine_mcp` with no server
  attached; a host attaches one with `with_server(name, plugin.server())`. Its tools are listed
  under Agent surface.
- **Outliers.** `bandwidth_outliers(baseline, current, rise)` names each component or class
  whose bytes rose past its baseline by more than `rise`, or that the baseline lacks;
  `GOLDEN_RISE` is the spec's 10%. `per_component_bandwidth_golden_names_outliers` runs
  `bandwidth_golden`'s scene and checks its bytes by component and class against
  `tests/golden/bandwidth_components.txt`; a rise past 10% fails, naming the component, until
  `EUC_BLESS=1` approves it.
- **Not built.** `force_relevant`, `desync_report`, `encode_preview` and the replay commands
  (REPL-09 built the recorder and the reader, not the commands). `by_entity_top20` and the last
  policy verdict per client and entity are built (REPL-37, below).

**Done (hiding with the parent, REPL-26, done).** `NetRelevancyParent(Entity)` on a server entity makes it relevant to a client exactly when its root is (the parent, followed up to `MAX_PARENT_DEPTH`, 4, levels), under every policy. A parented entity is never a candidate, spatial or in grace, so no policy judges it; after the next set is built each root's children join it with the root's weight, so they enter, take grace and leave with it in the same send. The owned and forced paths still add a child, so an owner always holds its own carried weapon. A parent beats a global class: a game that wants a carried objective seen by everyone does not parent it, or replicates a global marker. The server resolves roots when entities, origins or parents change, or a parent is pending, and stores them on the placement, so the pass never walks a chain. A parent that is alive and replicated but has no NetEntity yet is pending: the child reaches only its owner and forced clients, for at most the despawn grace, then counts as missing. A missing parent, a cycle or a chain past depth 4 falls back to the ordinary rules and warns once. A chain whose parent is live but an ancestor further up is gone stops at the last live entity found, which becomes its root. `RelevancyExplanation` gains `root` and `parent_pending`. `euc_gameplay_net` sets the component on each replicated weapon at `make_networked_weapon` and keeps it on `Weapon::owner` in `publish_interest`, so it goes in the tick the weapon changes hands. Tests: 7 in `tests/relevancy.rs` and `euc_gameplay_net`'s `tests/relevancy_parent.rs`.

**Done (policy inputs for visibility, ACHT-03, done).** A `RelevancyCandidate` carries its server `source` entity and its `origin` as well as its class, distance and view test, so a policy can read the world about it; the type is `#[non_exhaustive]` and built with `RelevancyCandidate::new`, and `ClientView::new` and `RelevancyVerdicts::new` let a plugin's tests drive a policy directly. Anti-cheat's `VisibilityPolicy` is the first policy outside this crate.

**Done (replay log, REPL-09, done).** The server records the replicated stream to a `.mreplay` file and a reader plays it into a `ReplicationClient` through the functions that apply a live server's messages (REPL-D9). Ruled in `reviews/repl09-plan-review.md` (C1 to C14).
- **What is recorded.** `ReplicationServer::start_replay(desc, out)` starts a recording; every `send` in `SendMode::Delta` then appends the tick (`record_tick`) and `finish_replay` returns a `ReplayManifest`. The log is the message stream of a viewer that owns nothing, has no team and sees every entity, in wire version 4: `Spawn`, `Despawn`, `EventState`, snapshot chunks (full or delta) and multicast RPCs. It never holds `OwnerOnly` or `TeamOnly` state, owner slots, `Ownership` messages, client inputs, a `ToServer` RPC, a `ToClient` RPC to one connection, connection ids or addresses. Recording changes no byte any client is sent, and the file does not depend on the clients or the network.
- **Keyframes and deltas.** A chunk is 10 s of ticks (`ReplayDesc::chunk_ticks`, at most `MAX_CHUNK_TICKS`, 2,400) and starts with a keyframe: a `Spawn` and a full body for every entity. Between keyframes a changed entity is a delta against its last recorded tick, taken from the server's state history while the ring holds it, else a full body. No delta refers to a tick before its chunk's keyframe or outside the ring.
- **Privacy, deny by default.** `start_replay` refuses (`ReplayPrivacy(names)`) while any public component or multicast RPC has a name that reads as personal data (`PERSONAL_WORDS`, which starts with telemetry's `PII_NAMES`), until the game lists it in `ReplayDesc::exclude` (left out of the log, by name) or `ReplayDesc::public` (recorded on purpose). An `exclude` entry that names nothing registered is `ReplayExclude`. `replay_id` is the host's and opaque.
- **The tick never waits.** The tick thread only encodes, into recycled buffers, and allocates nothing once warm while each tick's record fits a pool buffer (two blocks, 64 KB); a larger tick, such as a big world's keyframe, grows the one buffer it is written into, since the pool's buffers come back at two blocks (REPL-43); a writer thread cuts 32 KB blocks, compresses them (zstd level 3, through `euc_compress`) and writes each chunk whole. When the writer fails or falls behind (`WhenBehind::Stop`, the default), the recording stops, `ReplayStatus` says why once, and `finish_replay` returns the error; `WhenBehind::Wait` is for headless runs faster than real time: its tick thread parks for a returned buffer, unparked by the writer as it returns each one (a 1 ms timeout bounds a missed wake), allocating nothing, and `ReplayStatus::waits` counts the hand-overs that waited (REPL-40, done; `tests/replay_alloc.rs` `a_send_waiting_on_a_slow_writer_allocates_nothing`, behind a writer that sleeps 10 ms a write with every other core spinning).
- **The stall a recording survives.** In `Stop` mode the writer holds `repl.replay.headroom_s` seconds of the stream in memory (default 5 s, 1 to 60; `ReplayDesc::headroom_s` per recording): after the first second it sizes its buffer pool at the measured raw rate, up to 1,024 buffers of 64 KB, and makes the buffers on its own thread. A sink that stalls for less than the headroom loses nothing; one that stalls longer stops the recording once, saying it held the writer past the headroom. During the first second the pool is 8 buffers, about 1 s of the spec model's stream. `ReplayStatus` reports `headroom_s`, `headroom_ms`, `pool_buffers` and `pool_high_water` (REPL-36, done) The writer sizes the pool from the bytes it has been handed and the tick count each buffer carries, so the pool's size depends only on the stream (REPL-44, done). **The pool's bytes (REPL-43, done).** Every buffer goes into the pool at two blocks (64 KB): the writer shrinks a returned buffer to that, on its own thread, and makes new ones at that size, so the buffers waiting in the pool hold at most 1,024 × 64 KB = 64 MB, whatever the largest tick. Before, every buffer came back at the largest tick's size, so one 4 MiB keyframe made a 5 s pool hold gigabytes; a server whose clients can grow keyframes could be pushed there. The bytes beyond that are the stream's own: the buffer the tick thread is filling and those the writer has not written, at most the headroom's worth in Stop mode. `ReplayStatus::pool_bytes` reports the waiting buffers' bytes. The rate the pool is sized by is the last window's (the headroom, and at least a chunk of ticks, so a keyframe always counts), not the recording's highest: once a large keyframe is a window old the writer lowers the pool's target, and the tick thread drops the idle buffers above it at its next hand-over, freeing and never allocating (REPL-41's carry of the REPL-43 review).
- **The file.** Format version 1: see Data formats. Every count and length has a named cap (`MAX_BLOCK_BYTES`, `MAX_REPLAY_MESSAGE_BYTES`, `MAX_TICK_MESSAGES`, `MAX_CHUNK_TICKS`, `MAX_BUILD_ID_BYTES`) checked before anything is allocated. A file with no index (a crash) or a damaged one is opened by scanning its chunks: every complete chunk plays and `ReplayReader::recovered` is true.
- **Playback.** `ReplayReader::open(source, &registry)` refuses another format version (`ReplayVersion`), wire version, registry schema or class table (`ReplaySchema`); there is no migration yet. `step_into(client, world, ticks)` applies ticks through the client's own apply path and `seek(client, world, tick)` resets what the client spawned and replays from the keyframe at or before the tick. A delta whose baseline the client does not hold is refused, never applied. Since REPL-27 the plugin runs `NetRole::ReplayPlayback`: a `ReplayPlayer` behind `ReplicationPlugin::player()` plays a file one recorded tick per kernel tick, with seek and pause, and needs no transport; a host may still drive the reader itself.
- **The plugin and the setting.** `repl.replay.enabled` is live (read when the plugin is built, so a change needs a restart). The server plugin records only when it is on and the host has inserted a `ReplayRequest` resource (a description and an output); with the setting on and no sink it logs once and records nothing.
- **Measured.** `bench_replay_append` at 150-player scale (150 pawns whose position, facing and velocity change every tick, 200 other entities with 100 changes a tick, keyframe every 10 s): mean 0.075 to 0.097 ms a tick on the build machine (target 0.1: met there with little margin) and 0.107 to 0.135 ms on a second 4-core cloud machine, before and after a follow-up that trimmed about 6% (target missed there by the plain mean; 0.088 ms with each tick at its least of three runs; figures by commit in the build spec's REPL-09 note; TRAN-22 is the fix for margin; after it, 0.054 to 0.062 ms on the build machine and 0.078 to 0.114 ms on the second, where one of three runs failed REPL-09's own 0.1 ms gate at 0.1144 ms, so TRAN-23 follows; the second machine is a cloud container that changed hosts: those runs were on a 4-core Xeon @ 2.10 GHz host, and on the 2.30 GHz host it moved to the mean was 0.046 ms after TRAN-22 at `c1e858fb` and 0.066 to 0.073 ms before it, so the target is missed on a 2.10 GHz host and met on a 2.30 GHz host; TRAN-23's measurement ruling found that failure was contention on a shared host, and at main `01a1485b` the mean is 0.055 to 0.060 ms and 0.066 to 0.076 ms on two different 2.10 GHz cloud hosts, three passes each under its Resolution, figures in the transport build spec's TRAN-23 note), no tick over 0.16 ms on either machine taking each tick's least over three runs of the same session, recorded in the live mode in which the tick cannot wait for the writer (hard limit 0.3; the bench prints each run's own worst tick), keyframe ticks 0.06 to 0.08 ms, so the keyframe is not spread over ticks. The fixture's pawn changes about what the engine's real `NetPawn` does (17 to 22 bytes a tick), and the cost scales with the bytes that change. The writer thread spends about 1 ms compressing per second of session. The file is 66 KB a player-minute (80 KB before compression): 290 MB for 30 minutes at 150 players, inside the 150 to 300 MB this spec assumes but at its top. The 16-client soak scene (2,000 entities, 200 random position changes a tick) gives 318 KB a player-minute, at 12.5 random changes a player a tick, 5.4 times this spec's model, so it predicts nothing about a 150-player match; real churn is measured at P6 (REPL-13).
- **Tests.** `tests/replay.rs` (18): two seeded runs give the same file and the golden (`tests/golden/replay.txt`: header bytes, the hash of the decompressed records, the state hash at each keyframe; compressed bytes are compared across runs, not pinned); the file is the same with no clients, three, or lossy ones; playback equals a live spectator at every tick; seeks; chunk and ring bounds of every delta; nothing private in the log; the privacy refusals; every cap, every truncation and a sweep of damaged files. `tests/replay_alloc.rs`: a recorded send allocates nothing once warm. `tests/alloc.rs`: a damaged file makes the reader allocate no more than a block and a message. `fuzz::replay_file` is the entry a fuzz target calls (REPL-28: the nightly target).
- **Not built.** Client-side recording of a received stream (item 16's second half), inputs referenced from netcode's log, schema migration on playback, level 19 archival re-compression, upload, and the `repl_replay_*` agent tools.

**Done (the replay finished at shutdown, REPL-30, done).** A `ReplicationServer` dropped with a recording running (the session ends, or its app shuts down) finishes it, so the file keeps its last chunk and its index. The wait for the writer is bounded by `REPLAY_SHUTDOWN_WAIT` (2 s); `finish_replay_within` gives the same bound to a host, and a writer that failed or does not finish in time is reported, not waited on.

**Done (convergence under loss, REPL-32, done).** No wire change. The send path keeps one invariant: never count an entity covered without a send while a state newer than `acked` may be in flight. A per-entity `UNSETTLED` bit (the old `RESENT` bit, now kept across sends) is set by a send to the owner and by a loss, which is transport's guess, and cleared by a send to a non-owner; an unsettled entity is a candidate and its empty delta goes. A snapshot flight of an entity the server despawns for a client makes no baseline when acked, and the client's `Despawn` at tick D keeps the states held from after D for the next `Spawn`, so a stay that overtook its `Despawn` and `Spawn` is not lost. `SendReport::unsettled_candidates` and `unsettled_records` count what it adds: 3 to 14 records in about 5,000 over 400 ticks of the pinned churn at 0% to 30% loss. Before it, 7 of 640 seeds at 30% loss ended with a client holding a removed or owner-only component for good.

**Done (a snapshot counts once its `Spawn` is delivered, REPL-33, done).** No wire change. A snapshot sent while its entity's `Spawn` is undelivered (transport's `Connection::delivered_below`: every message on `events` below the oldest unacked unit is delivered, read from the channel, not the ring of message states) makes no baseline; the entity then gets one record after delivery, about one record a spawn. An `events` message undelivered for 10 s ends the connection with `Timeout`; the probe re-arms from the last message sent, so the oldest undelivered one ends it within 20 s.

**Done (paced mass enter, REPL-31, done).** Wire version 7. After the join, a send whose enters' `Spawn`s exceed `MASS_ENTER_SHARE` (half of the client's available budget, a constant per the 2026-12-15 ruling) sends the client's own and `EnterPromptly` entities on `events`, then the others by weight while they fit the share, the first always. The rest go through the catch-up path as `SpawnBatch`es on `blob`: into the join's queue while it is sending, or in a new catch-up round once every batch of the last is acked, and until then held to the next send. The client accepts a round after the join's last, its `seq` going on from there with a `remaining` of its own. `catching_up` covers the first round only. Netcode's keyed spawns carry `EnterPromptly`. Steady enters that fit the share pace nothing. Tests: `tests/mass_enter.rs`.

**Done (join in progress, REPL-10, done).** Wire version 5. Ruled in `reviews/repl10-plan-review.md` (C1 to C13).
- **The catch-up set.** A client's first walk (its first send once its `Hello` is verified) is its catch-up set. Its entities go to a per-client queue instead of `Spawn`s on `events`: owned entities first, at every send (an entity that becomes owned by the joiner moves to the front), then REPL-07's weight, then `NetEntity`, ordered once at the first walk. Anything that enters after the first walk is a steady-state enter on `events`, so an entity born during the join reaches the client with no ack round trip.
- **`SpawnBatch`** is kind 9 on `blob`: `{tick u64, seq u32, remaining u32, count u16}`, then `count` entries, each a length in bits (varuint) and a `Spawn`'s body, written by the same function. A batch is cut to one datagram (`max_unreliable_bytes()`); several go in one send up to the share.
- **Spawned on ack.** No batch goes before the server's `Hello` to the client is acked. A batch's entities enter `spawned` when transport acks it (on `blob`, unordered, the ack is the delivery): with the batch's event-stream values, a full first snapshot queued, ownership recomputed from the current owner, and a `Despawn` in the same send for any that left meanwhile. Until then the server sends nothing about them, so the client still refuses any message about an entity it does not hold. Each entity is in exactly one of queued, in flight, spawned or none; an in-flight entity's index is not freed.
- **The budget.** In `SendMode::Delta` the join spends at most `JOIN_SHARE` (3/4) of the bits available after the refill and never takes the budget below zero, except one entry larger than the share, sent alone when the budget is not in debt (`join_overdrafts`). At most `JOIN_IN_FLIGHT_BYTES` (32 KB, half transport's unacked cap) of batches are unacked. In `SendMode::FullState` the join is paced by the in-flight cap and the datagram only: the oracle has no budget (see Data formats).
- **An ack that never comes.** `Unknown` is never taken as acked. A batch `Unknown`, or unacked after `JOIN_ACK_TIMEOUT_S` (10 s), disconnects the client with `Timeout` and counts `join_timeouts`; it is a separate rule from REPL-33's `events` stall, with its own stat.
- **Parked entities.** An entity whose entry fits no message is parked: counted (`SendReport::parked`, `JoinStatus::parked`), logged once, not encoded again until its state or facts change, and left out of the join's completion.
- **The client.** Each `receive` takes the `Hello`, then every `blob` message, then the rest of `events`, then `rpc_unreliable` and `snapshot`. A batch is validated whole before anything is applied (no entity it holds, none repeated, nothing allocated from `count` or `remaining` beyond the message's bytes), and each entry is applied as a `Spawn`, sinks included. `catching_up()` is `Some(remaining)` until batches `0..=k` have all arrived, where batch `k` has `remaining` 0; reordered batches do not end it early. A `SpawnBatch` before the `Hello` or on another channel, and any other kind on `blob`, disconnect; a client's message on `blob` is counted in `dropped_client_messages` and disconnects with `ProtocolError`.
- **Stats.** `SendReport` gains `join_batches`, `join_entries`, `join_bytes`, `join_overdrafts`, `join_timeouts` and `parked`; `ReplicationServer::join_status(connection)` gives a `JoinStatus` and `join_timeouts()` the total.
- **Measured.** At 16 clients, 2,000 entities and 200 changes a tick, the 16th client's join takes 64 ticks (1.07 s) against a stated bound of 121, in 45 batches of 2,005 entries and 39,944 bytes, with its worst second at 65,606 bytes against a 131,072-byte peak; the other 15 receive byte-identical messages. The full-state join of 700 entities stays under 32 KB unacked (2,104 B a tick). `bench_repl_16x60_join`: the server's mean tick during the join 0.778 ms against 0.613 ms without it (figures in the build spec's Built note).
- **Not built.** A generic `blob` catch-up for other modules' state (DEST-09), the paced mass enter (REPL-31), splitting one entity across messages, a spawn baseline (REPL-19), and the 150-player join (REPL-13).

**Done (replay privacy by field, REPL-29, done).** The replay privacy check reads component and multicast RPC fields by name, type and variant, to depth 16, and refuses a recording naming each personal field as `Type.field`. A multicast RPC's field types are walked as a component's nested types are; the check fails closed, refusing an RPC whose fields `#[rpc]` did not describe, a field whose type is neither reflected nor plain, and a type nested past depth 16, until the RPC or component is listed.

**Done (client arenas, change events and the allocation gate, REPL-23, done).** The client history is per-tick arenas, as above (`src/client/history.rs`), and a steady client receive allocates nothing in total, the world and event queues included: 4 clients, 200 entities, 20 value changes a tick (15 in the world, 5 routed to a sink), 1,000 receives to warm and 200 counted, schedule runs included (`tests/alloc.rs`; it was 145 a receive before). An entity's index of held states costs 24 bytes an entry: it starts at 8, grows to 32, then doubles, never past the ring plus two (192 bytes for a quiet entity; at most 3.1 KB at the default ring of 128 and 12.3 KB at a 512-tick ring, for one that changed nearly every tick). A spawn and a despawn a tick, and change events, are reported, not gated (about 38 and 18 a receive: the ECS boxes each event). `ReplicationClient::notify::<T>()`, before the first `receive`, turns on `NetReplicated<T> { entity, net, tick }` and `NetRemoved` for `T`; they are sent after the whole message that carried them applies, when a value differs from the one held (a `Spawn`'s values count; a sink's value counts when it changes), and never with none turned on. `NetReplicated` is the spec's `Replicated<T>` (item 14): the derive trait holds that name. A `Spawn` older than a buffered state the prune dropped asks for full state in that receive's `SnapshotNack` (`pruned_heals`; REPL-33's N5), and a replaced pending owner change leaves the owner queue (REPL-08 review, N1). Sink records stay per entity and component with their bytes reused in place, which allocates nothing steady.

**Done (fuzz targets, REPL-28, done; REPL-34, done).** `engine/fuzz` has a `cargo fuzz` target for every replication decoder a peer's bytes reach: `replay_file` (opens a file and plays it to its end), `server_rpc`, `client_rpc` and `client_batch`, each calling its `euc_replication::fuzz` entry with the test registry (`tests/common`, shared by path), in a fresh world for each input. An RPC input is a flags byte (bit 0: the message came on `events`) and the message. The replay target sets each input's two registry hashes to its own registry's, since the names carry their crate's module path, so mutations reach the chunks, blocks and records. Seeds are checked in under `engine/fuzz/seeds/`: the replay reader's short recording and a structure-aware chunk and index entry near `u64::MAX` (`tests/replay.rs`), each client-to-server RPC on its channel and one a validator refuses, each server-to-client RPC, and three `SpawnBatch`es, one with a count its entries do not fill (`tests/fuzz_seeds.rs`). The tests check each seed against its entry and fail when a file is stale (`EUC_FUZZ_BLESS=1` rewrites them). 10,000 runs of each target pass with no crash with `-malloc_limit_mb=64` passed, and the replay target runs 15 minutes under a 5 s limit an input with its memory level. The targets link only default features. The nightly hour is not scheduled yet; CI's deterministic sweeps still cover the same entries.

**Done (recorder-local net ids and mapped references, REPL-38, done).** The recorder writes ids of its own, not the server's, and maps every reference inside what it records to them (ruling: `reviews/repl38-plan-ruling.md`). Every wire type implements `euc_transport::EntityRefs`, which has no defaults and is a supertrait of `Replicated` and `Rpc`: `#[derive(NetCodec)]` writes it from the sent fields, `#[net_entity_ref]` marks `NetEntity`, and a hand-written codec says so itself (`no_entity_refs!`). The registry flags each component and RPC that can hold a reference (not part of the schema hash) and refuses one that says it holds none while its reflected fields reach a `NetEntity` (`RegistryError::HiddenEntityRef`; blind inside `Option`, arrays and `Opaque` types). The server keeps the order it created each send's entities, and the recorder gives each one an id in that order at creation, before any payload is mapped: the lowest free index below 2^21 at its next generation, freed at the entity's `Despawn` for the next send, retired when its generation reaches 1023, so no id is issued twice. Entities held before the recording started get one at its first keyframe, by `Entity` bits. A flagged value is always decoded, mapped and encoded again (never copied when the mapping is the identity): `Spawn` state, `EventState` values, snapshot bodies with their delta base kept as recorded, and multicast RPC arguments. A reference the recorder does not hold becomes `NetEntity::UNMAPPED` (`u32::MAX`), counted in `ReplayStatus::unmapped_refs`; a reference to an entity that despawned stays its old id, whose generation then matches no entity, as on the live wire, and becomes the sentinel at the next keyframe. With no clients the ids follow the server's rule but are not claimed equal to its ids; at 2^21 live entities the server parks entities until clients ack, so its create order could then depend on them (a limit older than this WP). Tests: `tests/replay.rs` (references resolve on playback with diverging ids, byte-identical files across no, blocked and lossy clients, a despawned referent, the create order in a resync's `assign_full`), `record.rs` (retirement), `euc_transport` `tests/entity_refs.rs`, `compile_checks.rs`, `tests/replay_alloc.rs` with a reference changing every tick, `registry/tests.rs`, and `euc_gameplay_net` `tests/projectile.rs` (a replayed duel's weapons and projectiles).

**Done (server gather cost, REPL-39, done).** The server's state history keeps a 64-bit hash of each component's newest encoding, and `StateHistory::set` compares it before walking to the newest record, so a changed value costs no walk: the delta gather on `bench_repl_16x60` went from about 92 to 55 µs a tick (encoding into the history from about 67 to 29), with the wire unchanged. Under `test-faults` the gather times its parts (changes, assign, encode, the rest) for the bench (`faults::take_gather_ns`). Reading the ECS's changes, about 24 µs, is unchanged.

**Done (replay playback role, REPL-27, done).** `NetRole::ReplayPlayback` runs a connectionless client that plays a replay file one recorded tick per kernel tick, with open, seek, pause and resume behind `ReplicationPlugin::player()`, and needs no transport.

**Done (a recorder without a network, GAME-79, review).** `ReplicationRecorder` is a `ReplicationServer` with an endpoint that nobody polls: it gathers and records, for a world with no server of its own. `RecorderPlugin` runs it in `FramePhase::Tick`, before and after every other callback, so a frame of several ticks records each, needs no transport plugin, and finishes the file when the app exits. While a tick is recorded the world's `Recording` resource holds its number, by which a crate above knows to write its mirrors; a file started in the middle of a tick begins with the next. In a file's first tick everything with a `NetReplicate` has its `NetId` before the game's part of the tick, so that what the game writes can refer to it. `start` is an error in a browser, which has no thread to write with. `finish` waits for the writer: 0.7 ms at `bench_session_record`'s scale, with the file in memory.

**Done (replication tooling follow-ups, REPL-37, done).** `client_stats` and `repl_bandwidth` report the top 20 entities by snapshot bytes, and under `tools` `repl_last_verdict` returns the last relevancy policy verdict per client and entity. `bench_repl_16x60` shows no measurable cost from the always-on accounting (REPL-11's N1).

**Done (keyframe hooks, REPL-41, done).** A crate above replication can write its own state into each replay keyframe and read it back on a seek, without replication knowing its type (ruling: `reviews/p4m-repl41-plan-ruling.md`, R1 to R9).
- **Sources and sinks.** `ReplicationServer::add_keyframe_source(name, fn(&World, u64, &mut KeyframeOut))` and `ReplicationClient::add_keyframe_sink(name, fn(&mut World, u64, &[u8]) -> Result<(), String>)` (also `ReplayPlayer::add_keyframe_sink`). Both are plain `fn`s. A hook's id is the 64-bit FNV-1a of its name, which follows the `module::Name` rule of `Rpc::NAME` and is 1 to 255 bytes. Registration refuses a second hook with the same id, naming both, and closes when recording starts (server) or when the client first receives or plays (`KeyframeHooksClosed`). A `fn` pointer into a plugin library dangles once the library is unloaded, so unloading or swapping out a plugin that registered a hook is refused while that server or client lives (R4): each hook pins its code (`euc_kernel::code_pin`) until its holder drops, and the plugin host checks the pins before it unmaps a library (SCRIPT-31, done).
- **Recording.** In each keyframe tick, after the spawns and snapshots, the sources run in ascending id order, each into a `KeyframeOut` capped at `repl.replay.keyframe_ext_max_bytes` (default 4 MiB, 64 KiB to 16 MiB). A record is at most `MAX_KEYFRAME_RECORD_BYTES`. A record over the cap is refused and counted, and a later, smaller one may still fit, so a source that writes whole units checks `remaining()` and calls `leave_out()` for a unit that does not fit. Each record is one message on the `keyframe_ext` channel, tagged for a reader starting at the keyframe: the source id (`u64` LE), then the bytes. `ReplayStatus::keyframe_sources` reports each source's bytes in the last and largest keyframe, its refusals, and its wall time per keyframe (R8). `ReplayDesc::exclude` and `public` apply to source names as to RPCs, and a source name that reads as personal refuses the recording at `start_replay` (R9).
- **Format.** A recording with any source is format version 2, with the source table in its header; one with none is version 1, byte for byte as before, so `tests/golden/replay.txt` is unchanged (R1). A version 1 reader refuses a version 2 file at `open`. The header holds a file's source names to the hook name rule, which also refuses a control character, so a name that reaches a log or an error prints as itself (VOX-16, done).
- **Playback.** A seek hands each sink its source's records from the keyframe it starts at; sequential play never does. A sink's `Err` refuses the file (`ReplayFormat`, naming the source). A record with no sink is skipped and counted per id in `ReplayReader::seek_report()`, and the first seek warns once for each source the file holds and the client has no sink for (R2). A sink whose name differs from the name the file gives its id refuses the seek ("keyframe source id collision", R6). These two checks run at the first seek, not at `open`, because the sinks live on the client, which `open` does not take. `playback_start` clears every RPC inbox, so a seek leaves no RPC from before it (R5).
- **Voxel.** `euc_voxel_net` writes each edited region's chunk edits and seq through the source `voxel_net::Regions`; a seek loads them as a finished catch-up would, before the batches after the keyframe (the voxel spec's Implementation status).
- **Tests.** `tests/keyframe_hooks.rs` (7): a seek hands the sink its keyframe's records and play does not; a record with no sink is skipped, counted and named; a sink error refuses the file; hooks close and ids are unique; the privacy rule; the cap; a seek clears the RPC inboxes. `container.rs`: a hooked header is version 2 and a version 1 reader refuses it. `euc_voxel_net` `tests/edits_net.rs`: a seek forward, back and forward, either side of and in a keyframe tick with an edit, and after the last keyframe, shows the field byte-equal to the server's at that tick and to sequential play (R7); a hooked recording is the same bytes twice.
- **Across processes and builds (REPL-45, done).** The determinism step's cross-build comparison runs `hooked_replay_trace` (`tests/keyframe_hooks.rs`, ignored unless `EUC_DETERMINISM_TRACE` is set): the hooked session recorded for `verify.cross_build_ticks` ticks, played back a tick at a time (a line per tick, the client's replicated state hashed), sought to each keyframe (the state and what the sink was handed), and the finished version 2 file's length and hash. The pre-merge step runs build A twice, in two processes, and the two must match; the nightly `xtask determinism-net` also builds B (with `tools`, `codegen-units=1`), which must match A, and a change to `replay/` or `server/record.rs` runs `determinism-net` before it merges. The hashes are std's `DefaultHasher` over the bytes alone, so the comparison holds within one toolchain and target and is not yet evidence across platforms. The bytes written so far are not traced per tick, since the writer thread decides when they land.

**Built (snapshot digests, REPL-47, done).** `tools` only, no wire change, off unless set. `ReplicationServer::set_digest_sampler(Some(DigestSampler { every_ticks }))` and `ReplicationClient::set_digest_sampler` turn it on; `snapshot_digests(conn)` and `snapshot_digests()` read the last `DIGEST_RING` (256) `SnapshotDigest { tick, piece, connection, digest, entities }`, oldest first.
- **What is hashed.** FNV-1a 64 (`src/digest.rs`) over each `SnapshotMsg` sent or received at a sampled tick: for each entity in the message's wire order, its `NetEntity` bits, exact flag, component count, then each component's net id, bit length and absolute encoded value at the tick (never the delta). A removed component is absent, so the count and ids differ. The server hashes the state it sends that connection (`filtered` from the history with the connection's conditions, or the source for the oracle's full states); the client hashes the decoded message's absolute state (`Decoded::state`) as `apply_snapshot` starts.
- **Pieces.** A tick's snapshot can be split over several messages, so the key is (tick, piece), and `piece` is the first listed entity's bits (`u64::MAX` for an empty message): both sides know it without counting messages, so loss and reordering cannot shift it. Entities are hashed in wire order, not re-sorted by id: both sides see the same order for a piece.
- **What a digest attests, and how two compare** (#1041 review C4). A digest is of the decoded message, and so of the client's snapshot history, not of the world after apply: a divergence that starts at apply (a sink, an insert or remove, the stale-message rule) is out of its sight, and the in-process `ReplicatedState` oracle and VER-34's convergence row cover it. It is never a canonical world hash. Two digests compare only by (tick, piece, connection), and a test holds that key to one message on each side. A client digest whose `entities` is below the server's is **incomplete**, not a mismatch: its delta baseline was gone, so it counts as neither a match nor a divergence, counts against coverage, and is reported with the client's `missing_baseline`. Empty pieces (`piece` `u64::MAX`, 0 entities) are left out of coverage. A hash blind to component values would still agree on both sides, so the `test-faults` flip test and both goldens are what guard against a false match, and stay required.
- **Cost.** The rings are allocated when the sampler is set (the server's for connections then present, and for a later one at its first sample); with it off nothing is computed.
- **Tests.** `tests/digest.rs`: two clients at 5% loss for 600 ticks, every client digest equals the server's for the same (tick, piece, connection) (over 100 compared); a `test-faults` flip (`faults::set_digest_flip_tick`) changes only that tick's client digest; a golden digest of a fixed snapshot. `src/digest.rs`: FNV-1a's test vector and a pinned entity. `tests/alloc.rs`: the steady send with the sampler on allocates nothing.

**Built (settings in the `Hello`, NETC-59, done).** Wire version 8. The `Hello` ends with up to 16 settings by name and value, which come from the world's `AgreedSettings`. An end that has one otherwise refuses the other with `ReplicationError::SettingMismatch`, which names it, and `ReplicationClient::setting_mismatch` keeps it for the game. A crate or a game adds its own with `AgreedSettings::add_to`; a setting that only one end tells of is not compared. A replay has none. Recordings of wire version 7 are refused.

**Built (sends over the job pool, REPL-12, in review).** `ReplicationServer::set_jobs`, which `ReplicationPlugin` calls with the app's pool: the relevancy pass and each client's send run in bands of at least eight clients, one job each. Every client gets the same bytes at any worker count (`tests/parallel_send.rs`); only `SendReport::cache_hits` changes, since bands do not share encodes. A server with a `RelevancyPolicy` still runs the pass on one thread (REPL-49). With two workers, 100 players in one place take a server's frame from 10.95 to 8.50 ms.

**Still to do.** Everything else in this module: templates as baselines (REPL-19), the event-path rewrite (REPL-20), finishing the replay on shutdown (REPL-30), the paced mass enter (REPL-31), the P6 and P7 work, custom conditions (REPL-17), and stable ids for level-placed entities (REPL-18).

## Purpose and scope

Replication keeps every client's view of the world consistent with the authoritative server
while spending as few bytes as possible. Gameplay code marks components as replicated with an
attribute; replication then decides, per client and per tick, **which** entities matter
(interest management), **what** changed since that client last acknowledged a state (delta
compression against baselines), **how** to encode it (quantisation from `euc_reflect`
attributes), and **when** to send it within the client's bandwidth budget (priority
accumulation). It also carries RPCs and reliable events, manages authority and ownership,
records the server's state stream for replays, and (from P7) splits one persistent world across
many servers with entity handoff.

It is designed for two extremes from one codebase: 150 participants and ~60k replicated entities
in one session on the 11 km × 11 km world frame within 64 KB/s per client (README §2.4), and a
persistent 200+ km² online world sharded across dozens of servers. Tick rates follow the
[roadmap](../../archive/roadmap/README.md): 16 clients at 60 Hz in P3; in P6, 150 participants at 60 Hz
(≤ 12 ms server CPU per tick) with 128 Hz only for sessions of 48 or fewer (≤ 6 ms);
150 participants at 128 Hz (densest pockets, ≤ 6 ms) from P7.

**In scope**

- Replicated component declaration (`#[replicated]`) and the `ReplicationRegistry` built from `euc_reflect`.
- Network entity identity (`NetEntity`), spawn/despawn, templates, stable IDs for level-placed entities.
- Interest management: per-client cell selection (this module owns it, built on world-partition's batched `SpatialQuery::cell_membership`), always-relevant sets, owner/team conditions, pluggable `RelevancyPolicy` (anti-cheat implements line-of-sight filtering).
- Priority accumulators and per-client bandwidth budgeting.
- Snapshot ring, per-client acked baselines, field-level delta compression, serialise-once caching.
- Snapshot (`Sequenced`) and event (`Reliable`) streams; RPCs in both directions.
- Authority and ownership model, authority transfer, dormancy.
- Server meshing: the `ShardMap` (which shard owns which cells), shard regions, ghost proxies across shard borders, `ShardHandoff`, replication gateway.
- Replay recording (`ReplayLog`), the one player-facing recording format: kill-cams, spectators and race replays (viewed in [gameplay-framework](../gameplay/gameplay-framework.md)'s replay viewer), anti-cheat review, tests and bug repro.
- Client-side application of received state into the client world.

**Out of scope (owned elsewhere)**

- Sockets, encryption, channels, bit packing primitives: [transport](transport.md).
- Prediction, reconciliation, interpolation buffers, lag compensation, clock sync, input transport: [prediction-lag-compensation](prediction-lag-compensation.md). Replication hands received state to netcode; netcode decides how it is presented.
- Cheat detection and validation logic: [anti-cheat](anti-cheat.md) (it supplies a `RelevancyPolicy` and consumes `ReplayLog`).
- Server allocation and session lifecycle: [online-services](online-services.md).
- Spatial partition data structures and cell streaming: [world-partition](../world/world-partition.md); replication only queries them and hands it the shard's cells.
- The replay viewer, spectator cameras and photo mode: [gameplay-framework](../gameplay/gameplay-framework.md). Test and repro input recordings: [input](../gameplay/input.md) `InputRecorder`.
- Gameplay meaning of replicated data (abilities, weapons): [gameplay-framework](../gameplay/gameplay-framework.md).
- Domain-specific net states (`VehicleNetState`, `AnimNetState`, `DestructionLog`, the weather's `NetWeatherRegions`): owned by their modules; replication transports them as replicated components or event streams.

## What to build

1. **`#[replicated]` attribute and registry**: attribute on components (channel, condition, priority, update rate cap, quantisation profile) feeding `ReplicationRegistry`; field-level `#[net(...)]` attributes are read through `euc_reflect` and codecs come from transport's `NetCodec` derive. Registry hash exchanged at connect to reject mismatched builds.

   > **Resolution (delegated review, 2026-11-02).** The `#[replicated]` key that picks the stream is
   > `stream` (`snapshot` or `event`), matching `ReplicatedDesc::stream`. `channel` is refused and
   > kept free for a later transport-channel override. `derive(Replicated)` requires exactly one
   > `#[replicated]`. Custom conditions are refused until REPL-17. `ConditionId` is opaque until then,
   > and `Custom(..)` call syntax is outside the attribute value grammar.

   `Replicated::NAME` is the type's reflected path, `TypeInfo::path` (ECS-22): `module_path!()::Type`,
   or the type's `#[reflect(path = "...")]` pin, from the one constant `derive(Reflect)` emits. The
   registry refuses a `NAME` that is not `TypeInfo::path`. Unpinned names are computed as before,
   so the wire, the hashes and `repl_schema.json` do not change; pinning a replicated type changes
   its `NAME` and so the schema hash, like any rename, which both peers of one build share.

2. **`NetEntity` identity**: 32-bit network id (22-bit index + 10-bit generation) assigned by the server; stable precomputed ids for level-placed entities (an index range per `LevelInstance` reserved at cook time, plus the local id; a hash would collide in 22 bits) so they need no spawn message; per-client `NetEntity ↔ Entity` maps.

   > **Resolution (delegated review, 2026-10-29).** `EntityGuid` is not sent per tick. For level-placed entities, `local` in `NetEntity::stable(level, local)` is the entity's index in the level's cooked, sorted guid table. Server and client compute the same `NetEntity`, and the client finds its entity with `World::guid_entity`. This is what REPL-03 needs from ECS-09.

   > **Resolution (delegated review, 2026-11-02).** `NetEntity::stable` and `LevelInstanceId` are
   > built by REPL-18, after level instances (WPART-11); the 2026-10-29 note's guid-table rule is
   > REPL-18's. Until then every replicated entity is spawned by message, and dynamic indices stay
   > below 2^21 so stable ranges can sit above them without moving a dynamic id or a recorded one.
3. **Replication templates**: spawn messages reference a template (`AssetId` of an entity template/prefab) plus a delta of component values against the template defaults; clients spawn from local templates.
4. **Change gathering**: per tick, a parallel system collects changed replicated components using ECS `Changed<T>` ticks into a compact per-tick change list; no full-world scan.
5. **Snapshot ring and state cache**: ring of per-entity encoded component states for the last 128 ticks (1 s at 128 Hz), stored once per change and shared by all clients (not per client).
6. **Baselines and acks**: per client, per entity, the last tick whose update the client acked (via transport `is_acked`); delta encode against that tick's state, or against the template if never acked.
7. **Delta encoder**: field-level changed-bit masks per component; per component "changed" bit; per entity component presence mask; integer delta coding for slowly changing fields; serialise-once cache keyed by `(entity, baseline_tick, target_tick)`.

   Resolution (delegated review, 2026-10-29): `net.delta` is reserved for this item's integer delta coding of slowly changing fields. `derive(NetCodec)` refuses it until REPL-04 gives it a meaning in transport's key table. A derived `NetCodec`'s `encode_delta` already writes the per-field changed mask that "Delta encoding" describes (none for one-field components) and compares quantised fields by wire code. Size buffers with `NetCodec::MAX_DELTA_BITS`. REPL-01's `replicated` key table is expected to follow transport's pattern: a dependency-free `euc_replication_attrs` at replication's layer, with peer edges from `euc_replication` and `euc_replication_macros`. REPL-01 chooses the name and rows (REFL-04 decision).
8. **Interest management**: per-client cell selection, owned here, from world-partition's batched `SpatialQuery::cell_membership` (one call per tick for every client's view position); per-class relevancy radii; always-relevant sets (own pawn, squad, game mode state); hysteresis to avoid flapping; dormancy for unchanged entities; `RelevancyPolicy` trait chain (spatial → gameplay conditions → anti-cheat visibility).
9. **Priority accumulator**: per client per relevant entity, accumulate `base_priority × distance_factor × view_factor × staleness`; sort partially (top-K selection) each send; reset on send; guarantees eventual update of every relevant entity.
10. **Bandwidth budgeter**: per client byte budget per send from cvars and transport `available_bandwidth`; reserves for events/RPCs; fills snapshot packet with highest-priority deltas until full.
11. **Event stream**: reliable ordered channel for spawn/despawn, authority changes, reliable RPCs and gameplay events; ordering relative to snapshots guaranteed by tick stamps. Per-cell event streams, relevant by `CellId`, carry state that has no entity (destruction logs, `LayerStateMsg`).
12. **RPCs**: `#[rpc(server|client|multicast, reliable|unreliable)]` on systems/functions generating typed message structs; client→server RPCs pass through validation hooks (`RpcValidator`) before execution; rate limits per RPC type.

    > **Resolution (delegated review, 2026-11-02).** The spelling is the API sketch's:
    > `#[rpc(to_server | to_client | multicast, reliable | unreliable, max_per_second = n)]`;
    > `max_per_second` is required for `to_server`. REPL-01 builds it on structs and enums; the
    > function form is REPL-05's.

13. **Authority and ownership**: `Authority` component (`Server`, `Shard(id)`), `Owner(ConnectionId)` for client-controlled entities (input source, owner-only fields), authority transfer protocol for vehicles and pickups.
14. **Client apply system**: decodes snapshots and events in `PreTick`, spawns/despawns proxies, writes server state into components or hands it to netcode buffers (`ReplicationSink` registered by netcode), fires `NetReplicated<T>` change events.
15. **Large-world encoding**: `WorldPos` sent as cell id + cell-local quantised offset (1 mm default), with per-class precision profiles; velocity and rotation quantisation profiles.
16. **Replay log**: server writes a `ReplayLog` (keyframes every 10 s + per-tick deltas of all replicated state + events + inputs metadata) to disk or object storage; clients can record locally received streams for kill-cams and race replays.
17. **Replay playback**: a playback driver that feeds a `ReplayLog` into a client world as if it were a server (spectator, kill-cam, anti-cheat review, test repro), with seek via keyframes. Gameplay-framework's replay viewer drives it through `ReplayReader`.
18. **Server meshing** (`euc_replication_mesh`, P7): the `ShardMap` over world-partition cells, owned here and handed to world-partition through `set_shard_cells`, shard links over transport, ghost proxies for entities within the border margin, `ShardHandoff` two-phase protocol, replication gateway process that merges shard streams per client.
19. **Debugging and tooling**: per-client bandwidth breakdown by component/entity class, relevancy visualiser (debug draw of relevant sets per client), replication graph inspector in editor, packet-level diff of server vs client state ("desync detector").
20. **Agent surface**: inspect registry, per-client relevancy and bandwidth, force relevancy, record/play replays, desync reports (see Agent surface).
21. **Benchmarks and fixtures**: 150-participant synthetic session (150 bot clients, 60k entities, the world frame), P3 mission session (16 clients), persistent-world shard test (8 shards, 2,000 players).

## How it works

### Server tick pipeline

```mermaid
flowchart LR
    subgraph PreTick
        RX[transport.poll] --> RPCIN[decode client RPCs<br/>RpcValidator] --> INQ[inputs to netcode]
    end
    subgraph Tick
        SIM[gameplay, physics, AI<br/>authoritative]
    end
    subgraph PostTick_Replication [PostTick: replication]
        CG[1. gather changes<br/>Changed&lt;T&gt; on replicated comps] --> SC[2. encode into state cache<br/>per entity, parallel]
        SC --> REL[3. relevancy update<br/>spatial grid, policies]
        REL --> PRI[4. priority accumulate<br/>top-K per client]
        PRI --> ENC[5. per-client packet build<br/>delta vs baseline, budget]
        ENC --> TX[6. transport.flush]
        SC --> LOG[ReplayLog append]
    end
    PreTick --> Tick --> PostTick_Replication
```

Each step is a set of ECS systems in the `PostTick` schedule, scheduled as kernel jobs:

1. **Gather** (parallel per archetype): for every archetype containing replicated components,
   iterate rows with `Changed<T>` since the last replication tick and append
   `(NetEntity, ComponentNetId)` to per-job change lists, then merge. Cost is proportional to
   changes, not to entities.
2. **Encode state** (parallel per entity chunk): for each changed entity, encode the full
   quantised state of each changed component into the **state cache** (a per-tick arena). Full
   states are needed because different clients hold different baselines.
3. **Relevancy** (parallel per client, staggered): recompute each client's relevant set. Near
   entities are re-evaluated every tick, mid-range every 4 ticks, far every 16 ticks (staggered by
   client id so cost is flat).
4. **Priority** (parallel per client): add to each relevant entity's accumulator; select the top
   K candidates that could fit in the budget (`select_nth_unstable` on a reused buffer).
5. **Packet build** (parallel per client): for each candidate in priority order, look up or
   produce the delta `(entity, baseline_tick → current_tick)` (serialise-once cache), append to
   the client's snapshot message until the byte budget is reached; append due events/RPCs.
6. **Flush**: hand messages to transport; record which entity updates each `MessageId` carried so
   acks advance baselines.

On the client the mirror runs in `PreTick`: decode events in order, then the newest snapshot,
apply into the client world (spawn/despawn, write components or push to netcode sinks), and ack
implicitly through transport acks.

> **Resolution (delegated review, 2026-11-02).** REPL-03 runs client apply in the kernel's
> `NetReceive` phase (order 10, after `transport.poll`) and the server send in `NetSend`
> (order −10, before `transport.flush`), from sans-plugin cores a host can also drive directly.
> The game's setup finishes the registry, then builds a `ReplicationHost` and adds the
> plugins. REPL-04 may move gather and encode into `PostTick` systems. The oracle is exempt
> from invariant 7 (zero allocation per tick); invariant 6 holds. `Replicated<T>` change events
> (item 14) are REPL-08's.

### Data model on the server

```text
ReplicationRegistry (one per world, built identically on every peer, from euc_reflect)
  ComponentNetId 0: Transform      codec: pos cell+offset 1 mm, rot smallest-3 10 b   cond: All
  ComponentNetId 1: Health         codec: u8 range 0..=200                            cond: All
  ComponentNetId 2: Ammo           codec: u8                                           cond: OwnerOnly
  ComponentNetId 3: VehicleNetState  (owned by euc_vehicles)                           cond: All
  ...

NetEntity table (dense by NetEntity index)
  [ entity: Entity, class: NetClass, template: AssetId, authority, owner, dormant, last_change_tick ]

State cache ring (128 ticks; one arena per tick, freed when the tick leaves the ring)
  tick 9001: { e17: [Transform bits, Health bits], e204: [Transform bits], ... }
  tick 9002: { e17: [Transform bits], ... }

Per client (ClientView)
  relevant: bitset over NetEntity index + list for iteration
  per relevant entity: { baseline_tick, accumulator f32, last_sent_tick, flags }
  in-flight: [(MessageId, tick, [(NetEntity, full, facts)])] in send order
             (freed on ack, loss, nack or leaving the ring)
```

- **Baseline resolution**: to encode entity `e` for a client whose baseline is tick `b`, the
  encoder needs `e`'s state at `b`. States are stored only on change, so the ring keeps for each
  entity a short list of `(tick, offset)` of its recent states; lookup is "latest state at or
  before `b`". If `b` has left the ring (client lagging more than `ring_ticks`), the entity is sent
  as full state (REPL-19 adds templates). Records that leave the ring become the entity's floor, so
  a lookup inside the ring is always exact.
- **Memory**: at 150-participant scale, 60k entities with most dormant; ~3k changes per tick × ~24 B ≈ 72 KB
  per tick × 128 ticks ≈ 9 MB state cache, plus per-client views ≈ 150 × 8k relevant × about
  21 B (a 16-byte hot record plus its index slot, REPL-21) ≈ 25 MB. Total replication server memory budget: 64 MB.

### Delta encoding

Per entity update inside a snapshot message:

```text
[NetEntity index (varint delta from previous entity in packet)]
[baseline marker: 0 = vs acked baseline tick (implicit from message header), 1 = vs template]
[component presence/changed mask: 1 bit per component the class has (class has ≤ 32)]
for each changed component:
    [field changed mask (1 bit per field; omitted for single-field components)]
    for each changed field: field codec (quantised; delta-coded ints for counters/ammo)
```

- The message header carries `server_tick` and a small table of **baseline groups**. Entities
  whose baselines share a tick are written in the same group, so the baseline tick is sent once
  per group rather than once per entity; typical packets have 1–3 groups.
- **Quantisation profiles** per class trade precision for bits: player pawns send position with
  1 mm precision near the viewer (relevancy distance < 50 m) and 1 cm beyond; vehicles 2 mm; props
  only on change with 1 cm. The profile is chosen per client per entity from relevancy
  distance, so the same entity can encode differently for two clients (cache key includes profile).
- Positions are encoded relative to the entity's **cell** (world-partition 128 m cells): cell id
  delta from the previous entity's cell (usually 0) + x and z as 17-bit offsets at 1 mm (±65 m
  around the cell centre covers a 128 m cell with margin) + y (vertical, math is Y-up) as a 22-bit
  offset at ≈1 mm (±2,048 m, matching math's `QuantizedWorldPos`), because cells are 2D columns except in districts with 64 m vertical slabs. This keeps `f64`
  world precision (D11) without sending 64-bit floats.

Bandwidth estimate for a 150-participant session: a relevant player pawn update averages ≈ 70 bits
(position delta, rotation, velocity hint, animation state ref, flags). With ~40 visible players
at 30 Hz effective average plus ~200 other changing entities, a client receives ≈ 40–55 KB/s,
under the 64 KB/s average budget, with peaks in dense crowds capped at 128 KB/s by the budgeter.

### Interest management

```mermaid
flowchart TB
    A[All replicated NetEntities] --> B[Always relevant<br/>own pawn, squad, GameMode state, owned items]
    A --> C[Spatial grid query<br/>world-partition cells around client's view position]
    C --> D[Class radius filter<br/>pawn 1,000 m, vehicle 1,500 m, prop 150 m, ...]
    D --> E[Gameplay conditions<br/>OwnerOnly, TeamOnly, custom]
    E --> F[RelevancyPolicy chain<br/>e.g. anti-cheat visibility]
    B --> G[Relevant set + hysteresis]
    F --> G
    G --> H[Priority accumulator]
```

- Replication owns per-client cell selection. Once per tick it calls world-partition's
  `SpatialQuery::cell_membership` with every client's **view position** (camera, not pawn, so
  spectators and drones work; for a client with a pawn, a view point the server derives from the
  pawn's aim rig, since the client sends no camera position); world-partition returns the cells in range and the entities in
  each, keyed by `CellId` at 128 m resolution. Each client's candidate set is the union of cells
  within its largest class radius. World-partition publishes no per-client interest sets.
- **Class radii** are data (per `NetClass`), with scopes: weapons fire VFX events have their own
  audibility radius (gunshots relevant to 1,500 m as events even if the shooter is not replicated).
- **Hysteresis**: entities enter at radius r and leave at 1.1 r, and must be irrelevant for 2 s
  before a despawn is sent, to avoid spawn/despawn churn at the boundary.
- **Dormancy**: an entity whose replicated components have not changed for 2 s is dormant: it is
  excluded from priority accumulation until it changes. Most props are dormant; this is
  what keeps 60k entities affordable.
- **Relevant, not merely spawned, on every path**: whatever a client gets about an entity
  (state, events, ownership, multicast RPCs) requires the entity to be relevant to it, not only
  spawned there, so a held-back `Despawn` leaks nothing (REPL-06 review).
- **`RelevancyPolicy` chain**: policies are trait objects registered at startup in order. Each
  sees candidate entities and can veto or scale priority. Anti-cheat registers a visibility policy
  (potentially visible set + line-of-sight checks against coarse occluders) so wall-hack clients
  never receive enemies they cannot see (with a safety margin for latency and peeking).
- **Hiding with the parent** (REPL-26): an entity with a `NetRelevancyParent` (a carried
  weapon, an attachment, a passenger) is never a candidate and no policy judges it; it is
  relevant exactly when its root is, and its owner and forced clients still hold it. Without
  it, a policy that hides a pawn leaks the pawn through its weapon.

### Priority accumulation

Based on the priority accumulator approach (Fiedler, "State Synchronization") and Unreal's
replication-graph priorities:

```text
every send opportunity, for each relevant non-dormant entity e for client c:
    acc[c][e] += base_priority(class) * distance_factor(d) * view_factor(angle) * dt_since_last_send
    if e changed since last_sent: acc[c][e] *= change_boost (default 1.5)
select top-K by acc; encode in order until budget exhausted;
for each sent e: acc[c][e] = 0
```

- `distance_factor` = `clamp(1 - d / radius, 0.05, 1)^2`; `view_factor` boosts entities in the
  client's view frustum (sent by the client as part of input) by up to 2×.
- Update-rate caps per class (e.g. props ≤ 2 Hz, distant pawns ≤ 20 Hz) prevent waste; minimum
  rates guarantee that every relevant entity is updated at least every 1 s (staleness term).
- Owned and squad pawns bypass the accumulator (sent every send tick) since prediction and
  teammate awareness depend on them.

### Events, RPCs and ordering

- **Snapshot stream** (`Sequenced` channel): one snapshot message per send tick per client; newest
  wins; losing one costs nothing because the next is delta-encoded against acked baselines, not
  against the lost packet.
- **Event stream** (`Reliable { ordered: true }`): spawns, despawns, authority changes, reliable
  RPCs and gameplay events (kill feed, objective state). Each event carries the server tick; the
  client applies events with tick ≤ the snapshot tick being applied, preserving causality
  ("entity exists before its state arrives").
- **Spawn without event round trip**: if an entity's first state arrives in a snapshot before its
  spawn event (possible since channels are independent), the client buffers that state for up to
  1 s keyed by `NetEntity` and applies it once the spawn arrives.
- **RPCs**: generated typed structs with codecs. Client→server RPCs are always validated: rate
  limit per RPC type per connection, argument range checks from attributes, then `RpcValidator`
  hooks (gameplay and anti-cheat). Rejected RPCs raise `RpcRejected` events consumed by
  anti-cheat. Multicast RPCs are sent only to clients for which the target entity is relevant.

### Authority and ownership

- `Authority::Server` is the default: only the server simulation writes replicated state.
  Clients never have authority over competitive state; they own **inputs** and may predict.
- `Owner(ConnectionId)` marks the controlling client: it receives owner-only fields (ammo,
  inventory details) and its inputs drive the entity. Netcode uses ownership to decide what to
  predict.
- Ownership transfer (player enters vehicle, picks up item) is a reliable event stamped with a
  tick; both sides switch at that tick, so prediction of the vehicle starts on the exact tick the
  server begins applying that client's inputs to it.
- `Authority::Shard(ShardId)` is used only with server meshing (below).

### Server meshing (P7, `euc_replication_mesh`)

```text
      ┌──────────── persistent world (200+ km²) split into shard regions on cell boundaries ─────────┐
      │  Shard A (server proc)   │  Shard B          │  Shard C                                     │
      │   authority over cells   │                   │                                               │
      │   ┌───── border margin (2 cells) ─────┐      │   ghosts of B's entities near the A|B border  │
      └──────────┬───────────────┴───────┬───────────┴───────────────┬──────────────────────────────┘
                 │ shard links (transport, reliable+sequenced lanes, < 1 ms intra-region)
                 ▼                        ▼                           ▼
      ┌─────────────────── replication gateways (per region, horizontally scaled) ──────────────────┐
      │ merge streams from the shards a client can see; per-client relevancy, priority, delta, send │
      └───────────────────────────────────────┬──────────────────────────────────────────────────────┘
                                              ▼
                                           clients (one connection each)
```

- **Shard map**: `ShardMap`, a function `CellId → ShardId` (rectangles of cells, rebalanced by load
  between sessions and, in v3, live by splitting/merging regions). Owned by `euc_replication_mesh`,
  built from the region config online-services supplies as data. Each shard hands world-partition
  its cells through `set_shard_cells`; world-partition never reads `ShardMap`.
- **Ghosts**: each shard replicates entities within a 2-cell border margin to its neighbours as
  read-only ghosts so physics, AI perception and hit tests near the border see the other side.
- **`ShardHandoff`**: when an authoritative entity crosses into a neighbour's region (with 16 m
  hysteresis), the owning shard sends `Prepare{entity, full state, handoff_tick}`; the receiver
  instantiates it as a pending authority; at `handoff_tick` (≥ 2 ticks ahead) the sender demotes
  to ghost and the receiver promotes to authority (`Commit`). If `Commit` is not acked within 8 ticks the
  sender keeps authority (`Abort`). Inputs for player-owned entities are routed by the gateway to
  the current authority; around the handoff tick both shards receive them and the ownership tick
  decides which applies them.
- **Gateways** decouple client count from shard count: a client keeps one connection to a gateway;
  gateways subscribe to shard streams for the cells around the client and run the same relevancy
  → priority → delta pipeline. Shards then pay per-gateway cost, not per-client cost. This is the
  same pipeline as the single-server case with the state cache fed from shard links.
- Cross-shard interactions (a shot from A hitting an entity in B's region) are resolved by the
  shooter's shard using ghosts and lag compensation, then sent as a reliable damage event to B,
  which applies it authoritatively (B may reject on validation).

### Replay log

- The server appends to `ReplayLog` after state encoding: per tick, all changed entity states
  (full-precision profile), events and RPC summaries; keyframes (full state of all replicated
  entities) every 10 s. Inputs are referenced, not duplicated, from netcode's input log when
  needed for anti-cheat review.
- Changed by REPL-09's ruling (`reviews/repl09-plan-review.md`): the recorder is inside
  `ReplicationServer` and writes the live wire format, the messages a viewer that owns nothing,
  has no team and sees every entity would be sent. There is no separate `ReplayLog` type and no
  second decoder.
- A 30-minute 150-participant session ≈ 150–300 MB compressed with zstd; uploaded to object storage by
  online-services for review, kill-cams and gameplay-framework's replay viewer.
- Playback feeds the log through the same client apply path, so replay correctness is tested by
  the same code that runs live.
- The file names entities by the recorder's own ids (REPL-38): every entity the server creates
  gets one at creation, in the order the server created them, the lowest free index below 2^21
  at its next generation, freed at its `Despawn` for the next send, and an index that reaches
  generation 1023 is retired. Every `NetEntity` inside a recorded component or multicast RPC
  argument is mapped to those ids (`EntityRefs`), and a reference the recorder does not hold is
  written as `NetEntity::UNMAPPED`. So the file is self-consistent, depends on the server's world
  alone, and playback maps nothing.

**A server log is a full-information record.** The recorder sees every replicated entity,
regardless of relevancy, of anti-cheat's `VisibilityPolicy` and of distance. On the server's disk
that is fine. The rule (REPL-09's ruling, C2):

1. **No server log to a live match's players.** No part of a server replay log, and nothing
   derived from it, may be sent to any client of a match while that match is running. This
   includes kill-cams, "watch your death" views and spectator feeds sent to participants.
   "Running" means until the match ends, not the round.
2. **Kill-cams during a match.** They are built from what that client was itself sent: its own
   received stream, recorded client-side (What to build, item 16). If they are served from the
   server, they must come from a per-viewer stream that applies the same relevancy and
   visibility policies, for that viewer, as live. The GAME kill-cam WPs must state which they
   use.
3. **Live spectators (Open).** They are a separate connection type. Showing full information to
   a spectator who could relay it to a participant needs a broadcast delay. That delay is a
   policy and product decision and stays Open; REPL-09 does not build or decide it.
4. **After a match (Open).** Whether a full-information replay is offered to its players, and
   when, is a product and policy decision and stays Open. The engine imposes no rule beyond (1).

A log holds public replicated state, multicast RPCs and its header. It never holds addresses or
connection ids, owner slots, client inputs, `ToServer` RPCs, `ToClient` RPCs to one connection,
`Ownership` messages, or `OwnerOnly` and `TeamOnly` components. State a game replicates publicly
is in the file, which outlives the session, so recording is refused while a public component or
multicast RPC has a name that reads as personal data, until the game excludes it or lists it as
public on purpose. Retention stays a person's policy call.

A teamless log cannot show what one player was able to see; anti-cheat review of that needs the
per-client sent-entity logs, which are not built (noted, undecided, in the anti-cheat build
spec).

## Public API sketch

Signatures only. `Replicated`, `ReplicationRegistry`, `NetEntity`, `RelevancyPolicy`,
`Snapshot`, `Baseline`, `Rpc`, `Authority`, `ShardHandoff` and `ReplayLog` are canonical.

```rust
// ---------- Declaring replicated state ----------
/// Attribute macro (from euc_replication_macros) that implements `Replicated`.
///
/// #[derive(Component, Reflect, NetCodec)]
/// #[replicated(stream = snapshot, condition = All, priority = 1.0, max_hz = 60,
///              profile = "pawn")]
/// pub struct Health {
///     #[net(range = 0..=200)] pub value: u16,
/// }
pub trait Replicated: Component + Reflect + NetCodec {
    /// `concat!(module_path!(), "::", "<Type>")`, as `Rpc::NAME`: the registry's sort key and the
    /// name the schema hash, `export_schema` and tools use.
    const NAME: &'static str;
    const DESC: ReplicatedDesc;
}

#[derive(Clone, Copy, Debug)]
pub struct ReplicatedDesc {
    pub stream: StreamKind,          // Snapshot (state) or Event (reliable, every change)
    pub condition: ReplicationCondition,
    pub priority: f32,               // multiplies class base priority
    pub max_hz: Option<u16>,
    pub profile: Option<&'static str>, // quantisation profile name, per-distance precision
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum ReplicationCondition { All, OwnerOnly, SkipOwner, TeamOnly, Custom(ConditionId) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind { Snapshot, Event }

#[derive(Default)]
pub struct ReplicationRegistryBuilder { /* pending components and classes */ }

impl ReplicationRegistryBuilder {
    pub fn new() -> Self;
    /// Checks T and records it. Registering the same type again does nothing.
    pub fn register<T: Replicated>(&mut self) -> Result<(), RegistryError>;
    pub fn register_class(&mut self, class: NetClassDesc) -> Result<(), RegistryError>;
    /// Sorts components by `Replicated::NAME` and classes by name (byte order), assigns ids,
    /// registers each component in `world` and computes both hashes.
    pub fn finish(self, world: &mut World) -> Result<ReplicationRegistry, RegistryError>;
}

/// Immutable. One per world; the same registrations give the same ids and hashes in every
/// world and on every peer, while `ComponentId`s may differ.
pub struct ReplicationRegistry { /* entries by net id, ComponentId map, classes, hashes */ }

impl ReplicationRegistry {
    pub fn builder() -> ReplicationRegistryBuilder;
    pub fn net_id<T: Replicated>(&self) -> Option<ComponentNetId>;
    pub fn net_id_of(&self, id: ComponentId) -> Option<ComponentNetId>;
    pub fn component(&self, id: ComponentNetId) -> Option<&RegisteredComponent>;
    pub fn components(&self) -> impl ExactSizeIterator<Item = &RegisteredComponent> + '_; // net id order
    pub fn class(&self, name: &str) -> Option<NetClass>;
    pub fn class_desc(&self, class: NetClass) -> Option<&NetClassDesc>;
    pub fn classes(&self) -> impl ExactSizeIterator<Item = (NetClass, &NetClassDesc)> + '_; // NetClass order
    /// Exchanged at connect; mismatch disconnects with a clear error.
    pub fn schema_hash(&self) -> u64;
    pub fn class_table_hash(&self) -> u64;
    /// `SchemaMismatch` or `ClassTableMismatch`, each with both values.
    pub fn check_remote(&self, schema_hash: u64, class_table_hash: u64)
        -> Result<(), ReplicationError>;
    pub fn export_schema(&self) -> serde_json::Value;
    /// The world `finish` bound the components in; replication refuses any other (REPL-03).
    pub fn world_id(&self) -> WorldId;
}

#[derive(Clone, Debug)] #[non_exhaustive]
pub struct RegisteredComponent {
    pub net_id: ComponentNetId,
    pub component: ComponentId,
    pub name: &'static str,                  // Replicated::NAME
    pub type_info: &'static TypeInfo,
    pub desc: ReplicatedDesc,
    pub max_bits: u32,
    pub max_delta_bits: u32,
    // crate-private, monomorphised per T: encode(&World, Entity, &mut BitWriter) -> Result<bool, _>
    // (false when the entity has none) and decode_insert(&mut World, Entity, &mut BitReader)
    // -> Result<(), ReplicationError>. They use World::get and World::insert only.
}

#[derive(thiserror::Error, Debug, Clone, PartialEq)] #[non_exhaustive]
pub enum RegistryError {
    NotReplicated { name: &'static str },              // no `replicated` marker first in TypeInfo::attrs
    BadName { name: &'static str },                    // NAME is not TypeInfo::path (ECS-22)
    CustomCondition { name: &'static str },            // REPL-17
    Attr { name: &'static str, error: AttrError },     // the runtime parse refused the stored attrs
    DescMismatch { name: &'static str, field: &'static str }, // T::DESC != the parse
    Codec { name: &'static str, error: CodecError },   // check_net_plan, a hand-written NetCodec included
    Duplicate { name: &'static str },                  // two types with one NAME
    DuplicateClass { name: String },
    BadClass { name: String, reason: &'static str },
    TooMany,                                           // more than 65,536 components, or classes
}

/// Per entity class: which components, radii, rates, base priority.
#[derive(Clone, Debug, Reflect)]
#[non_exhaustive]
pub struct NetClassDesc {
    pub name: String,                // "pawn", "vehicle", "prop", "projectile"
    pub relevancy_radius_m: f32,
    pub base_priority: f32,
    pub min_hz: f32,                 // staleness guarantee
    pub max_hz: f32,
    pub dormancy_after_s: f32,
    pub always_relevant_to_owner: bool,
}

impl NetClassDesc {
    /// base_priority 1.0, min_hz 1.0, max_hz 60.0, dormancy_after_s 2.0, always relevant to owner.
    pub fn new(name: impl Into<String>, relevancy_radius_m: f32) -> Self;
    pub fn with_base_priority(self, v: f32) -> Self;
    pub fn with_rates(self, min_hz: f32, max_hz: f32) -> Self;
    pub fn with_dormancy_after_s(self, v: f32) -> Self;
    pub fn with_always_relevant_to_owner(self, v: bool) -> Self;
}

// ---------- Network identity ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect, NetCodec)]
pub struct NetEntity(u32); // 22-bit index + 10-bit generation

impl NetEntity {
    pub fn index(self) -> u32;
    pub fn generation(self) -> u16;
    /// Deterministic id for level-placed entities: the level's cook-time range base + `local`
    /// (no spawn message needed).
    pub fn stable(level: LevelInstanceId, local: u32) -> NetEntity;
}

/// Added to an entity to replicate it. Server-side.
#[derive(Component, Reflect, Clone, Debug)]
pub struct NetReplicate {
    pub class: NetClass,
    pub template: Option<AssetId>,
}

/// Present on both sides after replication assigns an id.
#[derive(Component, Reflect, Clone, Copy, Debug)]
pub struct NetId(pub NetEntity);

// ---------- Authority and ownership ----------
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authority { Server, Shard(ShardId) }

#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(pub ConnectionId);

/// Commands for authority/ownership changes; applied at a stamped tick on both sides.
pub trait ReplicationCommandsExt {
    fn set_owner(&mut self, e: Entity, owner: Option<ConnectionId>, at_tick: Option<u64>);
    fn force_relevant(&mut self, e: Entity, client: ConnectionId, until_tick: u64);
    fn wake(&mut self, e: Entity); // leave dormancy immediately
}

// ---------- Relevancy ----------
pub struct RelevancyCandidate {
    pub entity: NetEntity,
    pub class: NetClass,
    pub distance_m: f32,
    pub in_view: bool,
}

/// Registered in order; each may veto candidates or scale their priority.
/// Implemented by gameplay modes and by anti-cheat (visibility / fog of war).
/// REPL-14: each policy keeps typed state per client (its own hysteresis), which replication
/// makes on the client's first pass, resets for a new connection, and frees with the client.
pub trait RelevancyPolicy: Send + Sync + 'static {
    type ClientState: Default + Send + 'static;
    fn name(&self) -> &'static str;
    /// Called per client on its relevancy cadence. Must be pure w.r.t. world state reads.
    fn filter(&self, client: &ClientView, world: &World, candidates: &mut [RelevancyCandidate],
              out: &mut RelevancyVerdicts, state: &mut Self::ClientState);
    /// Re-evaluation interval in ticks for this policy (cost control).
    fn cadence_ticks(&self) -> u32 { 4 }
}

pub struct RelevancyVerdicts { /* per candidate: Keep, Drop, Scale(f32) */ }

/// Read-only view of one client's replication state (for policies, tools and agents).
/// REPL-06: the view is `None` until the server sets one, and the team is replication's own
/// `NetTeam(u16)`, since gameplay's `TeamId` is at L4; the game maps one to the other.
pub struct ClientView<'a> { /* connection, view position, view dir, team, relevant set */ }

impl ClientView<'_> {
    pub fn connection(&self) -> ConnectionId;
    pub fn view_position(&self) -> Option<WorldPos>;
    pub fn view_direction(&self) -> Option<Vec3>;
    pub fn team(&self) -> Option<NetTeam>;
    pub fn is_relevant(&self, e: NetEntity) -> bool;
}

// ---------- Snapshots and baselines ----------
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

/// The state a client has acknowledged for one entity; deltas are encoded against it.
#[derive(Clone, Copy, Debug)]
pub struct Baseline { pub entity: NetEntity, pub tick: u64 }

/// Client side: where decoded state goes. Netcode registers sinks for predicted and
/// interpolated components; default sink writes the component directly.
pub trait ReplicationSink: Send + Sync + 'static {
    fn accepts(&self, component: ComponentNetId) -> bool;
    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64,
               component: ComponentNetId, value: &dyn Reflect);
}

// ---------- RPCs ----------
/// Generated by #[rpc(...)] on a fn or struct. Codecs from NetCodec.
pub trait Rpc: NetCodec + Send + Sync + 'static {
    const NAME: &'static str;
    const DIRECTION: RpcDirection;   // ToServer, ToClient, Multicast
    const RELIABLE: bool;
    const MAX_PER_SECOND: u16;       // enforced per connection on receipt
}

pub trait RpcValidator<R: Rpc>: Send + Sync + 'static {
    fn validate(&self, from: ConnectionId, rpc: &R, world: &World) -> Result<(), RpcRejectReason>;
}

pub trait RpcSender {
    fn send_to_server<R: Rpc>(&mut self, rpc: R) -> Result<(), ReplicationError>;
    fn send_to_client<R: Rpc>(&mut self, client: ConnectionId, rpc: R) -> Result<(), ReplicationError>;
    /// Sent to every client for which `about` is relevant.
    fn multicast<R: Rpc>(&mut self, about: NetEntity, rpc: R) -> Result<(), ReplicationError>;
}

/// ECS events produced by replication.
pub struct RpcReceived<R: Rpc> { pub from: ConnectionId, pub rpc: R, pub tick: u64 }
pub struct RpcRejected { pub from: ConnectionId, pub rpc: &'static str, pub reason: RpcRejectReason }
pub struct NetSpawned { pub entity: Entity, pub net: NetEntity }
pub struct NetDespawned { pub net: NetEntity }

// ---------- Server meshing ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ShardId(pub u32);

/// Two-phase authority transfer between shards.
#[derive(Clone, Debug, Reflect)]
pub enum ShardHandoff {
    Prepare { entity: NetEntity, handoff_tick: u64, state: Vec<u8>, owner: Option<ClientId> },
    Commit { entity: NetEntity, handoff_tick: u64 },
    Abort { entity: NetEntity, reason: HandoffAbort },
}

pub trait ShardMap: Send + Sync + 'static {
    fn shard_of(&self, cell: CellId) -> ShardId;
    fn neighbours(&self, shard: ShardId) -> &[ShardId];
    fn version(&self) -> u64;
}

// ---------- Replay ----------
// Changed by REPL-09's ruling (reviews/repl09-plan-review.md): `ReplayLog::create`,
// `append_tick` and `finish` became `ReplicationServer::start_replay`, `record_tick` (private,
// run by `send`) and `finish_replay`; `step_into` and `seek` take the `ReplicationClient`.
pub struct ReplayDesc {
    /// Opaque. Never derived from an account id, a session id or an address.
    pub replay_id: u128,
    pub map: Option<AssetId>,
    pub build_id: String,               // at most 64 bytes
    pub chunk_ticks: Option<u32>,       // None: 10 s of ticks
    pub exclude: Vec<String>,           // component and RPC names left out
    pub public: Vec<String>,            // names that read as personal, recorded on purpose
    pub when_behind: WhenBehind,        // Stop (default) or Wait
}
pub type ReplayOut = Box<dyn std::io::Write + Send>;
/// The world resource a host inserts for the plugin to record with.
pub struct ReplayRequest { /* a ReplayDesc and a ReplayOut, taken once */ }
pub struct ReplayManifest { pub replay_id: u128, pub start_tick: u64, pub duration_ticks: u64,
    pub ticks: u64, pub chunks: u32, pub bytes: u64, pub raw_bytes: u64,
    pub keyframe_raw_bytes: u64 }
pub struct ReplayStatus { pub recording: bool, pub error: Option<String>,
    pub dropped_messages: u64, pub pending: u64 }

impl ReplicationServer {
    /// Refused in `SendMode::FullState`, while one runs, for a bad `chunk_ticks` or build id
    /// (`ReplayStart`), an unknown `exclude` name (`ReplayExclude`), or a public name that reads
    /// as personal data and is not listed (`ReplayPrivacy`).
    pub fn start_replay(&mut self, desc: ReplayDesc, out: ReplayOut)
        -> Result<(), ReplicationError>;
    pub fn replay_status(&self) -> Option<ReplayStatus>;
    pub fn finish_replay(&mut self) -> Option<Result<ReplayManifest, ReplicationError>>;
}

pub enum ReplaySource { Bytes(Arc<[u8]>) }
pub struct ReplayReader { /* ... */ }

impl ReplayReader {
    /// Refuses another format or wire version (`ReplayVersion`) and another registry schema or
    /// class table (`ReplaySchema`).
    pub fn open(source: ReplaySource, registry: &ReplicationRegistry)
        -> Result<ReplayReader, ReplicationError>;
    pub fn header(&self) -> &ReplayHeader;
    /// The index was missing or damaged and the chunks were found by scanning.
    pub fn recovered(&self) -> bool;
    pub fn duration_ticks(&self) -> u64;
    pub fn keyframes(&self) -> impl Iterator<Item = u64> + '_;
    /// Resets what the client spawned and replays from the keyframe at or before `tick`.
    pub fn seek(&mut self, client: &mut ReplicationClient, world: &mut World, tick: u64)
        -> Result<u64, ReplicationError>;
    /// Feeds the client world through the normal apply path. Returns the ticks applied.
    pub fn step_into(&mut self, client: &mut ReplicationClient, world: &mut World, ticks: u32)
        -> Result<u32, ReplicationError>;
}

// ---------- Hosting, the oracle and the plugin (REPL-03) ----------
/// What replication runs on. Checked when built.
pub struct ReplicationHost { /* private: world, endpoint, events, registry, channels */ }
impl ReplicationHost {
    /// `WrongWorld` if `registry` was finished in another world; `Layout` if the endpoint's
    /// layout fails `ReplicationChannels::from_layout`. `events` is the Arc `TransportPlugin`
    /// polls into.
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
    pub fn from_layout(layout: &ChannelLayout) -> Result<Self, ReplicationError>;
}

/// Replication's wire version, sent first in `Hello` and compared for equality.
pub const WIRE_VERSION: u16 = 1;

/// The sans-plugin cores. Tests and MCP-10 drive them directly.
pub struct ReplicationServer { /* NetEntity table, free list, per-client views */ }
impl ReplicationServer {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self;
    pub fn receive(&mut self, world: &mut World, endpoint: &mut Endpoint,
                   events: &TransportEvents, tick: u64) -> Result<(), ReplicationError>;
    pub fn send(&mut self, world: &mut World, endpoint: &mut Endpoint, tick: u64)
        -> Result<SendReport, ReplicationError>;
    pub fn net_entity(&self, entity: Entity) -> Option<NetEntity>;
    /// What `connection` should hold now: its spawned entities and their filtered components.
    pub fn view(&self, world: &World, connection: ConnectionId) -> Option<ReplicatedState>;
    /// Whether a `multicast` about `net` queued now would go to `connection`: the entity is
    /// spawned there and relevant to it, the rule `multicast` itself uses. Read-only (VOX-08d).
    pub fn multicast_reaches(&self, connection: ConnectionId, net: NetEntity) -> bool;
    /// Every entity a `multicast` queued now would reach on `connection`, in ascending
    /// `NetEntity` order: the nets `multicast_reaches` is true for. `None` for a connection
    /// that is not a client. Read-only (VOX-12). It must stay allocation-free and in sorted
    /// order: `euc_voxel_net`'s sync pass merge-walks it and relies on both.
    pub fn multicast_reached(&self, connection: ConnectionId)
        -> Option<impl Iterator<Item = NetEntity> + '_>;
    /// The RPCs queued for `connection` and not yet written to the transport; `None` for a
    /// connection that is not a client. Read-only (VOX-08d).
    pub fn queued_rpcs(&self, connection: ConnectionId) -> Option<usize>;
    /// The connections whose `Hello` passed, in ascending `ConnectionId` order. It must stay in
    /// sorted order: `euc_voxel_net`'s connection prune merge-walks it against its own maps and
    /// relies on that (VOX-13), and an unordered walk would drop live clients' rows.
    pub fn clients(&self) -> impl Iterator<Item = ConnectionId> + '_;
}

pub struct ReplicationClient { /* NetEntityMap with per-entity state ticks, handshake state */ }
impl ReplicationClient {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self;
    pub fn receive(&mut self, world: &mut World, endpoint: &mut Endpoint,
                   events: &TransportEvents) -> Result<ApplyReport, ReplicationError>;
    pub fn map(&self) -> &NetEntityMap;
    pub fn server_tick(&self) -> Option<u64>;
    pub fn state(&self, world: &World) -> ReplicatedState;
}

/// A replicated view as encoded bytes per NetEntity and ComponentNetId. Equal states mean equal
/// quantised values: the oracle comparison.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplicatedState { /* BTreeMap<NetEntity, Vec<(ComponentNetId, Vec<u8>)>> */ }
impl ReplicatedState {
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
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

// ---------- Plugin, configuration and stats ----------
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
impl EnginePlugin for ReplicationPlugin { /* NetReceive and NetSend callbacks */ }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetRole { DedicatedServer, ListenServer, Client, Gateway, Shard, ReplayPlayback }

#[derive(Clone, Debug, Default, Reflect)]
#[non_exhaustive]
pub struct ClientReplicationStats {
    pub relevant_entities: u32,
    pub sent_entities_per_s: f32,
    pub bytes_per_s: u32,
    pub bytes_by_class: Vec<ByteCount>,
    pub bytes_by_component: Vec<ByteCount>,
    pub mean_staleness_ms: f32,
    pub budget_saturation: f32,      // fraction of sends that hit the byte budget
}

/// Bytes sent for one class or component, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
pub struct ByteCount { pub name: String, pub bytes: u32 }

#[derive(thiserror::Error, Debug)]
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
    // REPL-09: `ReplayFormat(String)`, `ReplayVersion { what, local, found }`,
    // `ReplaySchema { what, local, found }`, `ReplayStart(&'static str)`,
    // `ReplayExclude(Vec<String>)`, `ReplayPrivacy(Vec<String>)` and `ReplaySeek { tick }`.
    /// The world refused a decoded component, such as an insert on a dead entity (REPL-02).
    #[error("world: {0}")]
    World(#[from] EcsError),
    // REPL-03:
    #[error("replication channel layout: {detail}")]
    Layout { detail: String },
    #[error("replication protocol error: {detail}")]
    Protocol { detail: &'static str },
    #[error("replication wire version mismatch (local {local}, remote {remote})")]
    ProtocolVersion { local: u16, remote: u16 },
    #[error("the replication registry was finished in another world")]
    WrongWorld,
    #[error("replication does not run as {0:?} yet")]
    UnsupportedRole(NetRole),
}
```

> **Resolution (delegated review, 2026-11-02).** As built by REPL-01: `NetEntity` derives
> `NetCodec` (its 32 bits), so an RPC can carry one; REPL-03 may give snapshots their own entity
> encoding. `ClientReplicationStats` lists bytes as `Vec<ByteCount>`, because reflection has no
> tuple impl and named fields read better in tool output. `AssetId` reflects as its UUID text, the
> form the reflection spec's item 15 allows for opaque handles, implemented in `euc_asset_db`;
> reflection does not gain a `u128`. `ConditionId`'s reflection refuses to build one until REPL-17.

> **Resolution (delegated review, 2026-11-02).** The registry is built in two steps.
> `ReplicationRegistryBuilder::register::<T>()` and `register_class` check and record.
> `finish(world)` sorts components by `Replicated::NAME` and classes by name, in byte order;
> assigns `ComponentNetId`s and `NetClass`es; binds each component to that world's
> `ComponentId`; computes `schema_hash` and `class_table_hash`; and returns the immutable
> `ReplicationRegistry`. Nothing registers after `finish`: a new plugin, mod or hot-reloaded
> replicated type needs a new registry and a new session. Each world has its own registry, built
> from the same registrations, so ids and hashes match on every peer. `Replicated` gains
> `const NAME: &'static str`, written by `derive(Replicated)` as
> `concat!(module_path!(), "::", "<Type>")`, the rule `Rpc::NAME` follows.
> `std::any::type_name` is never used for ids or hashes, because its output is not stable
> across compilers. Both hashes are the first 8 bytes, little-endian, of blake3
> (`euc_asset_db::ContentHash`) over a versioned encoding with its own domain string (REPL-02),
> and neither includes the channel layout, which transport's `layout_hash` checks. A replicated
> component's own `NetCodec` must be derived. `ComponentNetId` and `NetClass` are valid only
> under the hashes they came from: `NetClass` reflects as its index for inspection and
> in-session snapshots, and authored data names a class by `NetClassDesc::name`, resolved with
> `ReplicationRegistry::class`.

> **Resolution (delegated review, 2026-11-06, REPL-22).** `euc_reflect::Reflect` is not object
> safe, so the sink takes a `SinkValue<'_>`: a typed `downcast_ref::<T>()`, the component's
> `RegisteredComponent`, its full encoding, `changed()` and `owned()`, with no allocation.
> `accepts(&RegisteredComponent, owned)` builds an owned and an unowned route per component.
> `remove(.., SinkRemoval)` covers the server's removal, despawn and an ownership reroute.
> Every applied state is handed over. Replication keeps routed components present in the world;
> the sink owns their value. `SinkValue` gains a `&dyn Reflect` view when REFL-11 lands.

Example: declaring a replicated component and an RPC in gameplay code.

```rust
#[derive(Component, Reflect, NetCodec, Clone)]
#[replicated(condition = OwnerOnly, profile = "inventory")]
pub struct Ammo { #[net(range = 0..=999)] pub rounds: u16 }

#[rpc(to_server, reliable, max_per_second = 4)]
pub struct RequestReload { pub weapon: NetEntity }
```

## Data formats and schemas

- **Channel layout** declared by replication on the transport endpoint: `snapshot`
  (`Sequenced`, priority 2), `events` (`Reliable { ordered: true }`, priority 3), `rpc_unreliable`
  (`Unreliable`, priority 1), `blob` (`Reliable { ordered: false }`, priority 0; large initial
  state such as destruction logs on join). Netcode adds its own `input` channel.
- **Connect handshake payload** (first `events` message both ways): `{registry_schema_hash u64,
  class_table_hash u64, tick_rate u16, server_tick u64, map AssetId, shard_map_version u64?,
  module_hashes [(name, ContentHash)] (client → server: scripting's loaded-module list, for
  anti-cheat's mod allow-list)}`.

  **Note (INPUT-09 review, 2026-11-06):** the input schema hash is checked in the transport
  handshake, as the `euc.input` schema of the channel layout, before `Connected`. It does not
  join `Hello`.
- **Snapshot message**:

```text
SnapshotMsg {
  server_tick: u64 (varint delta vs last snapshot tick sent to this client),
  owner_slot: bytes (opaque; netcode's ServerTimingReport for this client),
  groups: [ { baseline_tick: u64 (delta vs server_tick, or TEMPLATE marker),
              entities: [EntityUpdate] } ],   // see "Delta encoding"
  despawn_hints: [NetEntity]                 // unreliable fast-path; authoritative despawn is an event
}
```

- **Event message**: `{tick u64, kind u8 (Spawn, Despawn, OwnerChange, Rpc, GameplayEvent,
  ShardHandoffNotice), payload}`. Spawn = `{NetEntity, NetClass, template AssetId, initial state
  as delta vs template}`.

> **Resolution (delegated review, 2026-11-02).** REPL-03 (the oracle) sends wire version 1, a
> full-state subset of the formats above. The first `events` message both ways is `Hello
> {kind 0, version u16, schema_hash u64, class_table_hash u64, tick_rate u16, server_tick u64}`,
> compared for equality with no negotiation, as in MNP; the other handshake fields join with a
> version bump when their owners exist. Every message starts with its kind, then the tick.
> Snapshot chunks on `snapshot` carry each listed entity's whole condition-filtered snapshot
> state; `Spawn` carries full state, not a delta against the template; `Despawn` and
> `EventState` (with a presence bit) travel on `events`. `SnapshotMsg` with groups, baselines,
> the owner slot and despawn hints arrives with REPL-04 under a new kind. A snapshot that
> arrives before its spawn is dropped in REPL-03; the 1 s buffer is REPL-04's.

> **Resolution (delegated review, 2026-11-06, REPL-04).** Wire version 2.
> - `snapshot` is `Unreliable`, not `Sequenced`: transport acks a packet whose `Sequenced` message
>   the receiver dropped as stale, so a baseline could be a message the client never saw.
>   Replication orders snapshot state by tick itself.
> - `SnapshotMsg` is kind 5. Its groups are ordered oldest baseline first, and offset 0 means full
>   state. Each entity is coded as an index delta, a 10-bit generation and its body's length in
>   bits, so a client that lacks the baseline skips exactly that entity.
> - A delta body is a changed mask over the components present in the baseline state, then
>   presence and `encode_delta` for each changed component, then additions. This replaces "1 bit
>   per component the class has", since classes do not declare components (deviation).
> - `SnapshotNack` (kind 6, client to server on `snapshot`) asks for full state of named entities.
> - `Hello` gains `ring_ticks` (31 bytes).
> - Kind 1 is retired and never reused.
> - A baseline records the client's condition facts. When they change, the update is full state.
> - Templates are REPL-19's: until then, "against the template" is full state.

> **Resolution (delegated review, 2026-11-06, REPL-08).** Wire version 3.
> - `Spawn` gains `owned: bool` after the template: the receiving client's facts at the spawn's
>   tick.
> - `Ownership` is `events` kind 7, server to client: `{tick u64, NetEntity 32, owned bool,
>   at_tick u64}`, with `at_tick ≥ tick` (else malformed). The newest by `tick` wins on the
>   client.
> - The `SnapshotMsg` owner slot carries up to 64 bytes from `set_owner_slot`; the client reads
>   it through `take_owner_slot`. Despawn hints stay empty.
> - `Hello` stays 31 bytes; a v2 `Hello` is refused as `ProtocolVersion { local: 3, remote: 2 }`.
>
> **Resolution (delegated review, 2026-11-13, REPL-10).** Wire version 5.
> - `SpawnBatch` is kind 9 on `blob`, server to client: `{kind 9, tick u64, seq u32, remaining
>   u32, count u16, entries}`. `seq` counts this client's batches from 0 and `remaining` is the
>   entities still to come after this batch. Each entry is a length in bits (varuint), then the
>   body of a `Spawn` written by the same function. Kinds 10 to 255 stay reserved; kind 1 stays
>   retired.
> - No other kind goes on `blob`, and a client sends nothing on it. A `SpawnBatch` before the
>   `Hello`, or on another channel, is a protocol error.
> - `Hello` is unchanged but for its version: 31 bytes, and a v4 `Hello` is refused as
>   `ProtocolVersion { local: 5, remote: 4 }`. There is no negotiation.
> - **Spawned on ack.** A batch's entities count as spawned on the client only when transport acks
>   the batch, and the server sends nothing about them before that. The client keeps refusing any
>   message about an entity it does not hold.
> - **Multicasts.** A multicast RPC goes only to a view that has spawned its entity, so a reliable
>   multicast about an entity still in flight to a joiner is never delivered to it, the same rule
>   as for an entity not yet relevant.
> - **Full-state mode.** C6's 3/4 share and no-debt rule apply to `SendMode::Delta` only.
>   `SendMode::FullState` is the oracle every optimisation is tested against and has no budget,
>   so its join is paced by the 32 KB in-flight cap and the datagram size alone.
> - The replay log never records a `SpawnBatch`; a replay record of kind 9 is refused. A
>   `.mreplay` file's header carries `wire_version` 5, so files recorded at version 4 are refused.
- **ReplayLog file** (`.mreplay`): header `{magic "MRPL", version u16, registry_schema_hash u64,
  tick_rate u16, map AssetId, start_tick u64, build_id}`, then chunks of 10 s: `{keyframe: full
  Snapshot, ticks: [delta Snapshot + events], index}` each zstd-compressed (level 3 live, level 19
  on archival re-compress). A trailing index maps tick → chunk offset for seeking. Schema hash
  mismatch on playback triggers `euc_reflect` migration or refusal.

> **`.mreplay` format version 1 (REPL-09), changed by REPL-09's ruling
> (`reviews/repl09-plan-review.md`).** The header gains `wire_version`, `class_table_hash`,
> `ring_ticks`, `chunk_ticks` and `replay_id`, and the chunks are self-delimiting, so a file cut
> by a crash still plays its complete chunks. All integers are little-endian.
> - Header: `"MRPL", version u16 (1), wire_version u16, registry_schema_hash u64,
>   class_table_hash u64, tick_rate u16, ring_ticks u16, chunk_ticks u32, map u128,
>   start_tick u64, replay_id u128, build_len u8, build_id` (at most 64 bytes).
> - Chunk: `"MRCK", first_tick u64, tick_count u32, byte_len u32`, then blocks:
>   `raw_len u32, comp_len u32, zstd frame`. A block holds at most 64 KB of records
>   (the writer cuts at 32 KB) and its frame must state exactly `raw_len`.
> - The records of a chunk, once decompressed, are tick records: `tick u64, count u32`, then
>   `count` messages `tag u8, len u32, bytes`. A message is a live wire message; the tag gives
>   its channel (`events`, `snapshot` or `rpc_unreliable`) and, in a keyframe's tick, whether a
>   reader applies it when seeking to the keyframe, when continuing from the tick before, or
>   both.
> - A chunk's first tick is its keyframe: a `Spawn` and a full body for every entity. No delta
>   refers to a tick before it.
> - Index: `"MRIX", count u32, (first_tick u64, offset u64)*, index_offset u64, "MRND"`. A
>   reader that finds no index, or one that does not match the chunks, scans for chunks.
> - Refused on open: another format version, wire version, registry schema hash or class table
>   hash. Migration is not built. Level 19 archival re-compression is not built.
> - **Format version 2 (REPL-41).** A recording with a keyframe source writes version 2. Its
>   header adds, after `build_id`, `source_count u16` (at least 1) and per source, ascending by
>   id, `id u64, name_len u8, name` (1 to 255 bytes); a reader refuses an id that is not the
>   FNV-1a 64 of its name, an unsorted table or a cut one. A keyframe's records from a source
>   are messages on channel `keyframe_ext` (tag channel 3), tagged keyframe-only: `id u64`, then
>   the source's bytes. A version 1 file never holds that channel. A version 1 reader refuses a
>   version 2 file.
- **Class and profile data**: `NetClassDesc` and quantisation profiles as RON assets
  (`net_classes.ron`), validated against the registry at cook time.

```ron
NetClassDesc(
    name: "pawn", relevancy_radius_m: 1000.0, base_priority: 1.0,
    min_hz: 1.0, max_hz: 60.0, dormancy_after_s: 2.0, always_relevant_to_owner: true,
)
```

- **Server meshing messages** (shard links): `ShardHandoff` variants, `GhostUpdate` (same
  encoding as snapshots), `DamageEvent` forwarding, `ShardMapUpdate {version, regions}`.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `repl.send_hz` | = tick rate (max 64 on 128 Hz servers for non-owned entities) | Snapshot send rate per client |
| `repl.budget_kbps_avg` | 64 | Average downstream budget per client (KB/s) |
| `repl.budget_kbps_peak` | 128 | Peak budget per client |
| `repl.budget_upstream_kbps` | 16 | Client upstream cap (RPCs + inputs share with netcode) |
| `repl.ring_ticks` | 128 | State cache ring length |
| `repl.dormancy_s` | 2.0 | Default dormancy delay (overridden per class) |
| `repl.relevancy_hysteresis` | 1.1 | Leave radius multiplier |
| `repl.despawn_grace_s` | 2.0 | Irrelevant time before despawn is sent |
| `repl.change_boost` | 1.5 | Accumulator boost for changed entities |
| `repl.replay.enabled` | server: true | Record `ReplayLog` |
| `repl.desync_check` | dev: true | Periodic server/client state hash comparison |
| `repl.mesh.border_cells` | 2 | Ghost margin in cells |
| `repl.mesh.handoff_hysteresis_m` | 16 | Distance past border before handoff starts |

## Integration points

| Module | Replication consumes | Replication provides |
|---|---|---|
| [transport](transport.md) | `Endpoint`, `Connection`, `Channel`, `BitWriter`/`BitReader`, `NetCodec`, `is_acked`, `set_send_budget`, `available_bandwidth`, `TransportStats` | Channel layout; send budgets per connection |
| [ecs](../core/ecs.md) | `World`, `Query`, `Changed<T>`, `Commands`, `Events<T>`, `Schedule` (`PreTick`, `PostTick`), `WorldSnapshot` (join-in-progress) | `NetId`, `Owner`, `Authority` components; `NetSpawned`/`NetDespawned`/`RpcReceived` events |
| [reflection](../core/reflection.md) | `Reflect`, `TypeRegistry`, `FieldAttr` (replication hints), `Migration` (replays) | Registry schema export |
| [world-partition](../world/world-partition.md) | `CellId`, `SpatialQuery` (batched `cell_membership` on servers, portal graph), `OriginShift` (client-side), `LayerStateMsg` as a per-cell event | Streaming hints: client view positions as `StreamingSource` on the server (so cells near players are active); per-client cell selection stays here; on meshed servers (v3) the shard's cells from `ShardMap`, through `set_shard_cells` |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `Scope`, `TickClock` | — |
| [prediction-lag-compensation](prediction-lag-compensation.md) | `ReplicationSink` implementations (trait defined here), `#[predicted]` marks read from reflection attributes; no crate edge to netcode | Decoded server state with ticks, ownership, `NetEntity` maps, `Rpc` plumbing, the `SnapshotMsg` owner slot netcode fills with `ServerTimingReport` |
| [anti-cheat](anti-cheat.md) | `RelevancyPolicy` (visibility), `RpcValidator` impls | `ClientView`, `RpcRejected` events, `ReplayLog` for review, handshake `module_hashes`, per-client sent-entity logs |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `#[replicated]` components, `#[rpc]` messages, `GameMode` relevancy conditions; population's components and signal phase vector registered by gameplay, with a tier-aware `RelevancyPolicy` | Replication API, conditions, `Owner`; `ReplayReader` for the replay viewer and spectators |
| [vehicles](../simulation/vehicles.md), [animation](../simulation/animation.md) | `VehicleNetState`, `AnimNetState` as replicated components with profiles, registered by gameplay; their hints are reflection attributes (no crate edge) | Transport of their net states |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) | `MissionJournal` and the active line id, marked `#[replicated]` (narrative depends on `euc_replication_macros`) | Journal deltas to co-op clients and late joiners |
| [destruction](../simulation/destruction.md) | `DestructionLog` entries, registered by a gameplay adapter (no crate edge), plus `blob` catch-up on join | Per-cell reliable event streams, relevant by `CellId`, stamped with ticks |
| [time-weather](../world/time-weather.md) | `NetWeatherClock`, `NetWeatherAuthored` and `NetWeatherRegions` on entities of one global class (`euc_gameplay_net`, WTHR-06); later `LightningStrike` events | Global classes |
| [online-services](online-services.md) | Session id, the shard region config (P7) and the replay upload destination, as config defined here (no crate edge to L5) | `ReplayManifest`, per-session bandwidth stats, replicated positions for the voice SFU; `ShardMap` stays in `euc_replication_mesh` |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — (L5 reads diagnostics metrics) | Per-client bandwidth, staleness, budget saturation aggregates as `Metrics` |
| editor-shell (studio) | — | Multi-client PIE over loopback; replication inspector panel data |
| [verification](../ai-tooling/verification.md) | — (bots connect through transport) | Desync detector, interest and bandwidth counters, 150-participant fixtures, bandwidth gates |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `repl_*` commands (`ReplSurface`, `tools` feature) |

**Interface requests**

- **world-partition**: answered by `SpatialQuery::cell_membership` (cell-bucketed entity lists for
  many query origins in one pass) and `set_shard_cells` for meshed servers. Replication owns
  per-client cell selection.
- **ecs**: per-component-type change iteration across archetypes without a typed query (dynamic
  `Changed` by `ComponentId`), since the replication gatherer works from registry ids. Removals
  (component removed or entity despawned) come from removal records by `ComponentId` (ECS-19).
- **reflection**: none. `#[net(...)]` hints stay opaque in `FieldAttr::extra` (REFL-D5); replication
  parses them and exports them through `ReplicationRegistry::export_schema`.

## Performance budgets

Server measured on the dedicated-server reference VM; client on console baseline. Fixtures from
"What to build" item 21.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| P3: server replication CPU per 60 Hz tick, P3 mission (16 clients, 2k entities) | ≤ 0.2 ms | 0.4 ms | `bench_repl_16x60` (roadmap P3 server tick ≤ 3 ms) |
| P3: downstream per client, P3 mission | ≤ 24 KB/s avg | 48 KB/s peak | 16-client bot soak (roadmap P3) |
| P4: downstream per client, 8-client soak on the streamed roads (30 Hz vehicle replication) | ≤ 24 KB/s | 32 KB/s | 8-client soak (roadmap P4). With 32 cars about (VEH-17): 25.0 KB/s with `repl.budget_kbps_avg` at 24; **35.4 KB/s, over the limit, at its default of 64** |
| P6: server replication CPU per 60 Hz tick, 150-participant session (150 clients, 60k entities, ~3k changes/tick), critical path with 14 workers | ≤ 2.5 ms | 3.5 ms | `bench_repl_150x60` (roadmap P6 server tick ≤ 12 ms; ≤ 8 ms at P6 M1) |
| P6: same, total CPU summed across workers | ≤ 16 ms | 24 ms | same |
| P6: server replication CPU per 128 Hz tick, sessions of ≤ 48 (48 clients, 20k entities) | ≤ 0.8 ms | 1.2 ms | `bench_repl_48x128` (roadmap P6 sessions of ≤ 48, ≤ 6 ms) |
| P7: server replication CPU per 128 Hz tick, densest pockets (150 clients) | ≤ 1.5 ms | 2.5 ms | `bench_repl_150x128` (roadmap P7 / README §2.4 ≤ 6 ms) |
| P7: same, total CPU summed across workers | ≤ 10 ms | 16 ms | same |
| Downstream per client, average over a session (P6, P7) | ≤ 48 KB/s | 64 KB/s | Bot session telemetry |
| Downstream per client, peak (1 s window) | ≤ 96 KB/s | 128 KB/s | same |
| Upstream per client (replication share: RPCs, acks overhead) | ≤ 4 KB/s | 5 KB/s | same (netcode inputs use the other 11 of 16 KB/s, README §2.4) |
| Relevant-entity staleness, pawns within 100 m | ≤ 1 send interval | 2 intervals | Staleness histogram |
| Relevant-entity staleness, any relevant entity | ≤ 500 ms p99 | 1 s | same |
| Client apply CPU per snapshot (60 relevant players, 300 entities changed) | ≤ 0.25 ms | 0.5 ms | Client profile |
| Server memory (state cache + client views) at 150-participant scale | ≤ 48 MB | 64 MB | `net.repl.memory` |
| Spawn-to-visible on client for a newly relevant entity | ≤ 1 RTT + 1 send interval | 2 RTT | Integration test |
| Join-in-progress (150-participant session) full state | ≤ 2 s on 10 Mbit/s | 4 s | Integration test |
| Replay log write cost on server | ≤ 0.1 ms per tick | 0.3 ms | `bench_replay_append` |
| Replay log write cost on server, worst tick of the session (each tick's least of three runs) | ≤ 0.3 ms per tick | 0.3 ms | `bench_replay_append_worst` |
| Server meshing handoff (P7): added latency seen by the owning client during an authority switch | ≤ 1 tick | 1 tick | Mesh test (roadmap P7) |
| Server meshing handoff (P7): protocol completion (`Prepare` to `Commit` acked) | ≤ 3 ticks | 8 ticks (else `Abort`) | Mesh test |
| Server meshing: gateway CPU per client | ≤ 30 µs per send | 60 µs | `bench_gateway` |

Not met at P3b (0.59 to 0.64 ms, REPL-07); gate carried to REPL-12, and open in REPL-49.

Any relevant entity ≤ 500 ms p99: not met at P3b for far props (58 ticks at p99 in
`bandwidth_golden`, class `min_hz` 1, saturated); 1 s hard met.

Allocation rule: zero heap allocation per tick after warm-up (arenas and reused buffers).

## Open-source starting points

Verify current versions and licences at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `lightyear` | latest stable (0.x) | 1 (reference + P3 bootstrap candidate) | Bevy-oriented replication with prediction, interpolation, rooms/interest, input handling; useful to bootstrap P3 behind our API | Coupled to Bevy types and schedules; per-client encode work (no serialise-once cache); interest management not designed for 60k entities; no server meshing | Mine for design and tests; if used, wrap behind `euc_replication` in P3 only. In-house v2 by P6 for serialise-once delta encoding, priority accumulators and 150-participant budgets |
| `bevy_replicon` | latest stable | Reference | Simple, well-tested server-authoritative replication patterns (visibility, ack-based deltas) | Bevy-coupled; whole-component deltas | Design reference for API ergonomics; test ideas |
| `naia` | latest stable | Reference | Entity replication with scopes and delta-compressed properties | Smaller community; own ECS abstraction | Reference for property-level change tracking |
| Unreal Engine Replication Graph and Iris (docs/talks) | UE5 | Reference only (proprietary) | Design reference: spatial grid nodes, dormancy, always-relevant lists, serialise-once (Iris) | Licence forbids code reuse | Concepts only |
| Quake 3 / Overwatch / Halo Reach GDC networking talks | — | Reference | Snapshot + acked-baseline delta model, priority systems | — | Concepts only |
| SpatialOS / Improbable and Star Citizen server-meshing talks | — | Reference | Spatial sharding, gateway/replication layer, handoff | Commercial platforms | Concepts only for `euc_replication_mesh` |
| `zstd` | latest stable | 0 | Replay chunk compression | — | Keep; consider trained dictionaries for snapshot chunks in v2 (20–30% smaller) |
| `roaring` | latest stable | 0 | Large relevant-set bitmaps on gateways and replay indexes | — | Keep or replace with fixed bitsets where sets are dense |

No open-source library meets the 150-participant budgets with server meshing; the core of v2 is in-house.
Bootstrap crates must never leak into public types (`xtask check-deps` enforces).

## Everything needed to be fully operational

- **Transport v1** with channels and ack notifications; loopback for PIE.
- **ECS hooks**: dynamic change iteration (Interface request; met by `World::changed_since` and
  `World::component_id`, ECS-11, and removals by `World::removals_since` and `World::track_removals`, ECS-19, whose overflow REPL-04 recovers from with a full presence resync), `WorldSnapshot` for
  join-in-progress catch-up of large state.
- **World-partition server mode** and `SpatialQuery::cell_membership`.
- **Macros**: `#[replicated]` and `#[rpc]` with compile errors that name the offending field and
  the missing attribute (agents read them).
- **Data**: `net_classes.ron` and quantisation profiles for every game in the roadmap from P3;
  cook-time validation.
- **Editor tooling** (consumes agent surface): replication inspector (per-client relevant set,
  priorities, bytes by component), relevancy debug draw in viewports, bandwidth timeline, desync
  diff viewer. The player-facing replay viewer (scrub, free camera) is gameplay-framework's.
- **Bot clients** from verification that connect over real or loopback transport and drive inputs,
  for 150-client matches in CI.
- **Replay storage**: object storage bucket and upload path via online-services; replays with an
  anti-cheat case kept for its review window (14 days at P6; longer only by policy with legal).
- **Docs**: rustdoc, `AGENT.md` with invariants, a "how to make a component replicated" guide with
  examples for designers using the editor (checkbox in inspector maps to the attribute via
  reflection for data-only components).

### Definition of done (v1, P3)

- [ ] Items 1–14 (7 without the serialise-once cache, which is v2), 16, 17, 19–21 (P3 mission fixture) exist behind the API in this doc; 15 for P4; 3 from P4 (REPL-19).
- [ ] P3b mission: 16 clients at 60 Hz, `cross_continent` profile, 1-hour soak with zero desyncs reported by the desync detector.
- [ ] Downstream ≤ 24 KB/s average and ≤ 48 KB/s peak per client in the P3 mission; server tick ≤ 3 ms at 60 Hz (roadmap P3).
- [ ] Replays of a full P3 mission session play back with state hashes matching the live server at every keyframe.
- [ ] Client→server RPCs validated and rate-limited; fuzzed decoders.
- [ ] Agent surface registered with contract tests; replication inspector usable in PIE.

v2 (P6) adds: serialise-once cache, priority accumulators and dormancy at 150-participant scale, P6 budgets
at hard-limit level (150 clients at 60 Hz, 48 clients at 128 Hz), anti-cheat visibility policy,
join-in-progress for 150 players.
v3 (P7) adds: 150 clients at 128 Hz in the densest pockets within budget, `euc_replication_mesh` with
gateways and handoff, persistent world shard test
(8 shards, 2,000 players, 2 hours) with zero lost or duplicated entities.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | NetEntity alloc/generation, baseline lookup in ring, delta masks, class radius filter, hysteresis, dormancy transitions, ownership tick switch | 100% of listed behaviours; ≥ 90% line coverage on encoder and relevancy |
| Property | Random world mutations + random conditioner; after the conditioner is disabled and 1 s of convergence, every relevant replicated component on every client equals the server value after quantisation | 10k cases per CI run, 1M nightly; zero divergences |
| Property | Delta round-trip: `apply(base, delta(base, target)) == quantise(target)` for every registered component and every baseline in the ring | Zero mismatches |
| Property | Priority fairness: every relevant non-dormant entity is sent at least at its class `min_hz` under a saturated budget | Zero violations over 100k randomised schedules |
| Fuzz | Snapshot, event, RPC and replay decoders on the client and RPC decoders on the server | Zero crashes; no allocation > 64 KB per input; 1 CPU-hour per target nightly |
| Integration | Loopback and real UDP, 16 clients, each conditioner profile; join/leave mid-match; ownership transfer into vehicles | Zero desyncs; spawn-to-visible within budget |
| Desync detector | Every 1 s in dev builds, server sends hash of each relevant entity's quantised state; client compares | Zero mismatches in the soak suites |
| Golden | Bandwidth per component class for the standard P3 mission and 150-participant bot sessions (stored baseline) | > 10% increase blocks merge unless approved |
| Golden | Replay of a recorded P3 mission session: state hashes at each keyframe | Match approved golden |
| Perf | Budget table | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Scale soak | P6: 150 bot clients, 60k entities, 60 Hz, 30-minute session on the world frame, plus a 48-client 128 Hz session; P7: 150 clients at 128 Hz in the densest pockets. `good_wifi` and `cross_continent` mixed | All budgets for the phase at hard-limit level; p99 staleness within limits; no memory growth > 1% |
| Security | Malicious client sends unknown RPC ids, oversize payloads, out-of-range arguments, RPC floods | All rejected, counted, `RpcRejected` emitted; server tick time unaffected (< 2% change) |
| Mesh (P7) | Entities crossing shard borders back and forth at high speed (aircraft at 500 km/h), shard kill during handoff | Zero lost/duplicated entities; authority always exactly one shard |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** and macros stubs; compile-only. Context: API sketch, transport API, ECS API.
2. **Registry and `#[replicated]` macro**: registry from reflection; schema hash; codec binding. Gate: unit tests, schema golden.
3. **Naive full-state replication** (v0): every relevant entity full state every tick, no deltas; client apply path; NetEntity maps; spawn/despawn events. Gate: integration test, 4 clients loopback. This is the correctness oracle for later steps.
4. **Baselines and delta encoding** with the state cache ring. Gate: delta round-trip property test; convergence property test vs v0.
5. **RPCs and validators**. Gate: security tests, fuzzers.
6. **Interest management (spatial grid, classes, hysteresis, dormancy)**. Gate: relevancy unit tests; P3 mission budgets.
7. **Priority accumulator and budgeter**. Gate: fairness property test; bandwidth goldens.
8. **Ownership/authority and netcode sinks** (with the netcode lead agent). Gate: vehicle-entry integration test.
9. **Replay log and playback**. Gate: replay golden.
10. **Serialise-once cache and parallel packet build** (v2). Gate: `bench_repl_150x60` and `bench_repl_48x128` (P6); `bench_repl_150x128` (P7).
11. **Join-in-progress** and blob catch-up. Gate: JIP budget test.
12. **Tooling and agent surface**. Gate: contract tests.
13. **Server meshing** (P7), split into: shard map + ghosts, handoff protocol (model-checked), gateway pipeline, cross-shard damage events. One agent each, lead agent integrates.

### Context to give agents

- This doc; transport and ECS API sections; world-partition `SpatialQuery`/`CellId`; the netcode
  doc's sink and predicted-component sections for tasks 8+; bandwidth goldens and bench baselines.
- For the encoder: "Data model on the server" and "Delta encoding" verbatim.
- For meshing: the handoff protocol description and its TLA+/`stateright` model.

### Invariants to put in every prompt

1. The server is the only writer of replicated competitive state; client writes to replicated components are overwritten or rejected.
2. A delta is only ever encoded against a state the client has acknowledged (or the template).
3. Events for an entity are applied in tick order and never before the entity's spawn.
4. Every relevant non-dormant entity is updated at least at its class `min_hz`.
5. Per-client bytes per send never exceed the budget computed for that send.
6. Decoding untrusted input never panics and never allocates unboundedly.
7. Zero heap allocation per tick after warm-up; per-tick data lives in arenas.
8. Information the client should not have (fog of war, owner-only fields) is never encoded for that client, even if the client would discard it.
9. With meshing, exactly one shard has authority over an entity at any tick.

### Known traps for agents

- Encoding deltas against the last *sent* state instead of the last *acked* state (works on LAN, desyncs under loss).
- Per-client re-encoding of the same entity state (blows the CPU budget at 150 clients).
- Using `HashMap` iteration order for packet contents (non-deterministic packets, flaky goldens).
- Sending owner-only or hidden data and filtering on the client.
- Tuning budgets by raising cvars instead of fixing class priorities and quantisation.
- Making the desync detector quieter (larger tolerance) instead of fixing quantisation mismatch.
- Writing `#[replicated]` on large or high-churn components (e.g. full animation poses) instead of compact net states.

### Human review required

- Wire format changes, RPC validation defaults, relevancy policies affecting information hiding,
  budget changes, meshing handoff protocol, replay retention policy.

## Agent surface

Registered under `repl` (tool names are `<namespace>_<verb>`) by `euc_engine_mcp`, from
`euc_replication`'s `tools` feature. The built commands read a replication server a host
attaches and need `world.read`. Of the rest, `force_relevant` will need `net.simulate`,
`replay_start` / `replay_stop` `capture`, and `replay_play` `session.manage`. All calls are
audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `repl_registry` (built) | `{server?}` | `ReplicationRegistry::export_schema()`: `{schema_hash, class_table_hash, encoding, components: [{net_id, name, type, stream, condition, priority, max_hz, profile, max_bits, max_delta_bits, fields}], classes: [{net_class, name, relevancy_radius_m, base_priority, min_hz, max_hz, dormancy_after_s, always_relevant_to_owner}], rpcs}`, plus `server` | None |
| `repl_clients` (built) | `{server?}` | `{mode, last_send_tick, clients: [{connection, relevant, bytes_per_s, sent_entities_per_s, saturation, staleness_ms}]}` | None |
| `repl_client_view` (built) | `{server?, connection, limit?}` | `{view, team, relevant_total, relevant: [{net_entity, class, distance_m, weight, forced, grace_until_tick, baseline_tick}]}`, nearest first | None |
| `repl_bandwidth` (built) | `{server?, connection?}` | `{bytes_per_s, by_class, by_component, by_entity_top20: [{net_entity, bytes_per_s}]}`, snapshot bytes a second, largest first; every client summed when `connection` is left out (by entity, from each client's top 20) | None |
| `repl_explain_relevancy` (built) | `{server?, connection, net_entity}` | `{relevant, mode, class, global, owner, owned_by_client, forced, origin, view, distance_m, enter_radius_m, stay_radius_m, grace_until_tick, weight, policies, reasons}` | None |
| `repl_last_verdict` (built, REPL-37) | `{server?, connection, net_entity}` | `{policy, verdict: keep \| drop \| scale, scale, tick}`, the last verdict a relevancy policy gave the pair; not found for a pair no policy judged | None |
| `repl_force_relevant` | `{world, connection, net_entity, seconds}` | `{ok}` | Overrides relevancy temporarily (dev only) |
| `repl_desync_report` | `{world, connection?}` | `[{net_entity, component, server_value, client_value, tick}]` | None |
| `repl_encode_preview` | `{world, net_entity, connection}` | `{bits_by_component, profile, baseline_tick}` | None |
| `repl_replay_start` / `replay_stop` | `{world, path?}` | `{replay_id}` / `{manifest}` | Records `ReplayLog` |
| `repl_replay_play` | `{replay_id or path, world, from_tick?, speed}` | `{session}` | Plays back into a client world |
| `repl_mesh_status` (P7) | — | `{shards: [{id, cells, entities, load}], pending_handoffs}` | None |

Invariants exposed via `surface.invariants {namespace: "repl"}`: the nine invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3 | Registry, macros, baselines and deltas, events/RPCs, spatial relevancy with classes, simple priorities, ownership, replay log, PIE support, P3 mission budgets | P6 150-participant fixture (150 × 60 Hz) or 48 × 128 Hz fixture misses CPU or bandwidth hard limits |
| v2 | P4–P6 | Serialise-once cache, priority accumulators with fairness guarantees, dormancy, visibility policy hook for anti-cheat, distance-based quantisation profiles, JIP at 150 players, trained-dictionary replay compression | P7 needs 150 × 128 Hz in the densest pockets, or a persistent world with more players than one server can hold (> 150–300) |
| v3 | P7 | Server meshing with gateways and live region rebalancing, cross-shard interactions, persistent entity storage hand-off to online-services persistence, ML-tuned priorities from telemetry (learned per-class importance) | — (10-year target) |

10-year notes: agents will add hundreds of replicated components; the registry must flag
bandwidth outliers automatically (per-component bandwidth goldens) and suggest quantisation
profiles. Expect higher player counts (500–1,000 per shared space); gateways scale with clients,
shards with simulation load, which is why they are separate processes.

## Risks and open questions

- **Bandwidth in dense crowds** (many players close together). Mitigation: per-distance
  quantisation profiles, update-rate caps, animation net state compaction; measure with bot
  clusters in P6.
- **Visibility-based relevancy causes pop-in** around corners (peeker's advantage worsens).
  Mitigation: conservative PVS with a margin of RTT × max speed, plus send-ahead when a line of
  sight is predicted to open within 150 ms. Tune with anti-cheat.
- **Server meshing complexity.** Handoff races and cross-shard physics are hard. Mitigation:
  model-check the protocol, keep border margins generous, cap per-shard density; ship meshing only
  in P7 after the single-server path is mature.
- **Determinism of replay playback** across builds. Mitigation: schema hash + `euc_reflect`
  migrations; replays older than two major versions are re-simulated to video for archival.
- **Join-in-progress cost** for large destruction logs. Mitigation: periodic destruction
  keyframes owned by destruction module, sent on the `blob` channel.
- **Open: the join against the per-client budget (REPL-10).** A join is paced under the joiner's
  steady budget (3/4 of it at most), so at the 64 KB/s default about 2.5 MB of state takes about
  40 to 50 s, against the P6 row's 2 s on 10 Mbit/s. Meeting the row needs a join rate above the
  steady budget, capped by congestion control. REPL-13 decides it.
- **Agents misuse `#[replicated]`.** Mitigation: per-component bandwidth goldens and a lint for
  components > 64 bytes encoded without a profile.
- **Proposed**: a dedicated `networking/server-meshing` module could own `euc_replication_mesh`
  once it grows (gateway service, shard map service, rebalancing). For now it lives here as a
  sub-crate; revisit at P7 kickoff.
- **Open question**: should gateways also run lag compensation for cross-shard hits? Current lean:
  no, shooter's shard resolves with ghosts; revisit with P7 latency measurements.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| REPL-D1 | Snapshot + acked-baseline delta model, sequenced channel | Loss-tolerant; no resend of stale state; bandwidth proportional to change | Reliable property updates (head-of-line blocking, stale resends); full snapshots (bandwidth) |
| REPL-D2 | Shared state cache with serialise-once per `(entity, baseline, profile)` | CPU scales with distinct baselines, not clients × entities | Per-client encoding |
| REPL-D3 | Interest via world-partition cell grid + class radii + policy chain | Reuses the engine's spatial structure; cheap incremental updates; extensible (anti-cheat) | Per-client distance checks over all entities; proprietary graph |
| REPL-D4 | Priority accumulators with min-rate guarantees | Fair, smooth bandwidth use under saturation | Fixed per-class rates (wastes bandwidth or starves) |
| REPL-D5 | Dormancy by default for unchanged entities | Most of 60k session entities are static props | Always-active replication |
| REPL-D6 | Positions as cell id + cell-local quantised offsets | Keeps `f64` world precision at ~56 bits per position | Raw `f64` (192 bits); `f32` (precision loss far from origin) |
| REPL-D7 | Separate event (reliable) and snapshot (sequenced) streams with tick stamps | Causality for spawns/RPCs without blocking state | Single reliable stream |
| REPL-D8 | Server meshing through gateways, not direct client-to-many-shard connections | Client count decoupled from shard count; single connection per client; simpler client | Clients connect to every nearby shard (connection churn, NAT cost) |
| REPL-D9 | Replays reuse the client apply path | One code path, tested live | Separate replay format and player |
