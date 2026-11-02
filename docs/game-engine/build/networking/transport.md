# Transport build spec (`euc_transport`)

| | |
|---|---|
| Module spec | [networking/transport.md](../../modules/networking/transport.md) |
| Crates | `euc_transport` (L2); `euc_transport_quic` and `euc_net_sim` are specified, not built |
| Level now | v1: sans-IO core, tokens, encryption, channels, conditioner, loopback, portable UDP |
| Next level | server build fix (M0), derive, batched IO, PMTU, wire revision and tooling for multiplayer (P3b), QUIC control plane and relays (P4), load gates (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,752 lines, 35 tests and a loopback demo: `Endpoint`, MNP v1 packets, netcode.io-style tokens,
  challenge cookies, ChaCha20-Poly1305, replay window, keep-alives, bans, 16 channels,
  reliability and fragmentation to 256 KB, a priority scheduler under a send budget,
  `TransportStats`, delay-based congestion control, `UdpIo`, `LoopbackNet`, `NetConditioner`,
  `NetCodec` trait, metrics, `TransportPlugin`.
- `euc_transport` depends on `euc_platform` with default features, so it builds winit and gilrs
  (RFC-002; PLAT-01 fixes it).
- Path MTU discovery from `net.mtu_floor` to `net.mtu_max` per connection, with fallback to the
  floor when larger packets are lost (TRAN-03, done).
- A 2 s packet log ring per connection behind `net.packet_log`, the `MNPL` dump, a dissector
  checked by a golden, and the `net_*` agent surface for connections, stats, the channel layout,
  profiles and packet logs (TRAN-06, done).
- **Missing:** batched server IO and IO threads, socket buffers and DSCP, the QUIC
  control plane, relays and NAT traversal. Settings: 19 keys, 12 live.
- Every MNP datagram starts with a byte in `0x80`–`0xBF`; anything else is counted as foreign and
  dropped before parsing. An engine wire revision sits next to the protocol id in all associated
  data (TRAN-10, done).
- Insecure dev tokens are a `tools`-only parameter of the server endpoint
  (`CryptoConfig::insecure_dev`), never read from settings; `net.allow_insecure` stays a `Session`
  setting with `restart` and without `live` until session values exist (REFL-10, MCP-22)
  (TRAN-04, done).
- **Deferred from TRAN-06, no WP owns them yet** (a person or a plan change files them):
  - `xtask net-dump` (the packet log as pcapng) and the Wireshark Lua dissector.
  - Dumping the packet log out of the process on a desync or disconnect (replication's call);
    closed connections' logs stay in memory, the last 8 per endpoint.
  - `net_set_conditioner` and `net_disconnect`, which need a `net.simulate` permission in
    `euc_agent_surface` (an MCP change).
  - `net_load_test`, which needs `net.simulate`, `session.manage` and the TRAN-08 harness.
  - `net_encode_preview` (a read; waits on looking up a `NetCodec` type by name) and
    `net_invariants` (a read; waits on run-time checks of the eight invariants).
  - Attaching endpoints to `NetSurface` from headless sessions; `eucalyptus-mcp` attaches none.

## Work packages

### TRAN-01 `NetCodec` derive

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REFL-04 | review |

**Goal.** `#[derive(NetCodec)]` writes and reads structs and enums with field quantisation from
reflection attributes, with a delta form against a baseline.

**Read first.** Module spec bit packing section; REFL-04's `#[net(..)]` storage and the reflection
spec's attribute value grammar; `derive(NetCodec)` declares `net` as a helper and owns the `net`
key set (REFL-04 decision, TRAN-01 decision `reviews/tran01-design-decision.md`); `euc_math`
`BitWriter`.

**Tests.** The list in section 9 of the TRAN-01 decision: key table and errors, canonical text,
the wire golden, round trips per shape, quantisation, deltas, hostile input, no allocation, the
runtime parser and agreement check, `compile_fail` doctests for each key error, and
`bench_bitpack`.

**Done when.** `cargo test -p euc_transport -p euc_transport_macros -p euc_transport_attrs -p euc_math`;
`cargo test --release -p euc_transport -- --ignored bench_bitpack` (median reported in the PR, not
committed); `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- budgets-sync --check` (no
problem line names `euc_transport`); `cargo run -p xtask -- ci`.

**Review.** Decode never panics or allocates without a bound. The keys table is the only place a
key's meaning lives (the derive and the runtime both call it). The wire golden test pins the
layout. A person reviews the wire layout (transport spec, Human review required).

Resolution (delegated review, 2026-10-29): crates, layers, key semantics and the baseline as in
`reviews/tran01-design-decision.md`.

**Built.** `#[derive(NetCodec)]` in `euc_transport_macros`, the `net` key table, canonical-text
parser and codec plan in `euc_transport_attrs`, and the runtime parser and `check_net_plan` in
`euc_transport`, as `reviews/tran01-design-decision.md` sets out; wire goldens pin the full and
delta layouts. Provisional on: REFL-04 (review), REFL-02 (review).

**Wire-format review.** Delegated review approved (`reviews/tran01-pr236-review.md`, the wire-format
verdict, APPROVED at the recheck, with the full and delta goldens pinned); Ollie accepted the
delegated review as the person review, 2026-10-30. A later wire change needs its own review.

### TRAN-02 Batched server IO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PLAT-06 | doing |

**Goal.** Servers send and receive through platform's batched UDP on IO threads (`net.io_threads`),
with socket buffer sizes and DSCP where the platform allows.

**Tests.** Real-UDP integration tests on the batched path; a 16-client load row.

**Settings.** `net.io_threads`, `net.socket_buffer_kb`, `net.dscp` live where honoured.

**Done when.** `cargo test -p euc_transport -p euc_platform`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** The sans-IO core is unchanged; only the IO layer moves. Nothing below the endpoint
parses MNP: datagrams reach the endpoint's first-byte classifier (TRAN-10) unchanged, so a second
protocol can share the socket later (TRAN-05).

### TRAN-03 Path MTU discovery

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** Probe for a larger MTU above `net.mtu_floor` and fall back on loss.

**Tests.** Conditioned tests with a capped MTU; never exceeds the found size.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** Probes use spare budget only.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### TRAN-04 Insecure dev tokens as a tools-only endpoint parameter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** Accepting insecure dev tokens becomes a parameter that the code building a server
endpoint passes (`CryptoConfig::insecure_dev`, which exists only with the `tools` feature), and
`TransportConfig::from_settings` stops reading `net.allow_insecure`, so no saved value, remote
config, player or agent can turn it on. `net.allow_insecure` stays a `Session` setting with
`restart: true` and stays without `live` until session values exist (REFL-10, MCP-22); the session
builder then maps it to the parameter. The client keeps `TokenMinter::insecure_dev` (tools only); it
is not a setting. Ruling: reviews/p3b-crates-tran04-decision.md.

**Tests.** `insecure_dev_token_refused_without_tools` (default features: a token sealed with the dev
key is refused), `insecure_dev_token_needs_the_parameter` (`tools`: refused unless the endpoint was
built with it), `settings_cannot_enable_insecure_tokens` (resolved values holding
`net.allow_insecure = true` change nothing).

**Done when.** `cargo test -p euc_transport`; `cargo test -p euc_transport --features tools`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Shipping builds cannot enable insecure tokens: the field and the dev key do not exist
without `tools`, and no settings path reaches them. `net.allow_insecure` is in telemetry's
`LOCKED_CVARS`.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### TRAN-05 QUIC control plane

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | — | todo |

**Goal.** `euc_transport_quic` (feature-gated) carries control RPCs and blob transfers between client
and server, beside the game datagrams; online services are reached over HTTPS (ONLN).

**Tests.** Blob transfer and control RPC integration tests.

**Done when.** `cargo test -p euc_transport_quic`; `cargo run -p xtask -- check-deps`; `cargo deny check licenses` if installed; `cargo run -p xtask -- ci`.

**Review.** Licence of the QUIC crate checked and recorded.

Resolution (delegated review, 2026-11-01): moved from P3b to P4, because nothing in P3b sends
anything over QUIC that MNP's reliable channels cannot carry (REPL-10 uses the `blob` channel). The
`quinn-proto` approval and its conditions in `reviews/p3b-crates-tran04-decision.md` stand. The
crate, its `deny.toml` rules, the `layers.ron` row, the `euc_tls` `quic` feature and the AGENTS.md
QUIC sentence land with this WP, not earlier. Condition 3's choice of socket is now made: share the
MNP socket, demultiplexed by first byte (TRAN-10), and use a second platform socket only with a
reason in the PR. Disable QUIC-bit greasing on both endpoint configs (`grease_quic_bit(false)`), so
that QUIC packets always keep the fixed bit. A QUIC Version Negotiation packet can land in MNP's
range; both ends run the same `quinn-proto` line, so treat that case as a lost packet and say so in
the PR. Ruling: reviews/tran05-phase-decision.md. The QUIC branch of the first-byte classifier drops
banned addresses too, and relies on quinn's own address validation (Retry) for cost, because the
endpoint's handshake rate limiter does not cover it (TRAN-10 review R3).

### TRAN-06 Packet log, dissector and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** An optional packet log, a dissector that prints packets by channel and message, and
`net.*` tools for stats and the log.

**Tests.** Contract tests; dissector golden for a recorded session.

**Done when.** `cargo test -p euc_transport -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Logs never contain keys or token contents.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### TRAN-07 Relays and NAT traversal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TRAN-05 | todo |

**Scope.** Relays for co-op sessions and hole punching, tested against an emulated NAT in network
namespaces.

**Spec.** Task slicing step 11.

**Note (delegated review, 2026-11-01).** The expansion says what TRAN-07 sends over QUIC. If the
answer is nothing, drop TRAN-05 from Depends on and move TRAN-05 to the milestone of its first real
consumer (reviews/tran05-phase-decision.md).

### TRAN-08 Load gates for 150 and 128 Hz

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | TRAN-02 | todo |

**Scope.** `euc_net_sim` load generator; `load_150x60`, `load_48x128` and `load_pps` within budgets.

**Spec.** Task slicing steps 5 and 8.

### TRAN-09 v3: shard links and multi-path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | TRAN-08 | todo |

**Scope.** Shard-to-shard links, multi-path failover, kernel-bypass relays, a post-quantum hybrid
handshake.

**Spec.** Evolution path v3.

### TRAN-10 MNP wire revision and a first byte QUIC and STUN never use

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** Every MNP datagram starts with a byte in `0x80`–`0xBF`, a range that QUIC (fixed bit set)
and STUN never use (RFC 9443). The receive path classifies the first byte before any MNP parsing, so
a later protocol can share the socket. An engine-owned MNP wire revision joins the game's protocol
id in the associated data, so builds on different wire revisions fail authentication instead of
misparsing each other. This lands before any build leaves the team (the M4 closed playtest).
Ruling: reviews/tran05-phase-decision.md.

**Read first.** Transport spec "Packet format", "Connection handshake" and What-to-build items 3, 14,
17 and 18; the TRAN-03 review note on a wire revision; `wire.rs`, `crypto.rs`, `endpoint.rs`,
`packet_log.rs`.

**Change.** `wire.rs` (the header layout and the classifier), `crypto.rs` (the associated data),
`endpoint.rs` (classify on receive), `stats.rs`, the wire goldens, and the spec's packet diagram and
**Implementation status**.

**Steps.**
1. Lay out the first byte as `0b10` followed by six bits. The layout is the implementer's choice,
   under these constraints:
   - at least 16 packet types fit, leaving room for Noise IK (TRANSPORT-D4) and relay packets;
   - `FLAG_ACK_VALID` and `FLAG_PROBE` keep their meaning, and any flag that no longer fits moves
     into the encrypted ack header;
   - the plaintext header stays 8 bytes, or the PR says why not.
2. Add `pub fn is_mnp_first_byte(b: u8) -> bool` and classify every received datagram with it before
   anything else.
3. Datagrams outside the range are counted in a new `TransportStats` counter, `foreign_datagrams`,
   and dropped. They are not malformed. They never count toward rate limits, bans or anti-cheat's
   malformed counter.
4. Add no hook for a foreign protocol. TRAN-05 adds it.
5. Add an engine wire revision constant, starting at 1, to the AEAD associated data next to the
   protocol id, for tokens, the challenge and packets.

**Tests.**
- `mnp_first_byte_in_reserved_range`: every packet type with every flag combination encodes to
  `0x80`–`0xBF`.
- `quic_and_stun_shaped_datagrams_are_foreign`: inputs `0xC3…`, `0x41…` and `0x00 0x01…` raise
  `foreign_datagrams`, leave the malformed counter and bans unchanged, and allocate no connection.
- `wire_revision_mismatch_fails_authentication`: two endpoints whose wire revisions differ fail at
  the token open or the first packet, without panicking.
- The wire and packet-log goldens are regenerated, and the PR says why.

**Settings.** None.

**Done when.** `cargo test -p euc_transport`; `cargo test -p euc_transport --features tools`;
`cargo run -p xtask -- ci`.

**Review.** A wire and handshake change (module rule 3): a person reviews the layout, or delegates
the review. No byte outside `0x80`–`0xBF` is ever sent. Foreign datagrams never reach parsing,
counters that lead to a ban, or a connection slot.

**Built.** First byte `0b10 | type(4) | flags(2)`: 16 types, the two flags in place, header still
8 bytes. `is_mnp_first_byte` runs first in `Endpoint::handle`, before the ban check; an empty
datagram counts as foreign too. The counter is `EndpointCounters::foreign_datagrams`, not a
`TransportStats` field: `TransportStats` is per connection, and a foreign datagram never reaches
one. `WIRE_REVISION: u16 = 1` follows the protocol id (`wire::binding`) in the token, cookie,
handshake and packet associated data. The packet-log golden did not change: the log records the
type and flags as fields, not the header byte, and its payload bytes start after the header.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

## Module rules for implementers

1. The core stays sans-IO with an injected clock; tests are deterministic.
2. Every decode path rejects hostile bytes without panic.
3. Crypto changes and handshake changes get a person's review.
4. Servers build without window or input device code.
