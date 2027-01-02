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
  challenge cookies, ChaCha20-Poly1305 (ring since TRAN-11), replay window, keep-alives, bans, 16 channels,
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
- Batched server IO: `ServerUdpIo` receives on network IO threads (`net.io_threads`), in a
  `SO_REUSEPORT` group on Linux and Android, and sends batched on the tick thread; server sockets
  get `net.socket_buffer_kb` and `net.dscp`; `net.io_backend` gains `batched`, the server default
  (TRAN-02, done).
- A connected flooder is shed before decryption: a per-connection receive budget
  (`net.recv_datagrams_per_s`) after the id, address, replay and ahead checks, and a per-source
  budget on each IO thread at twice the rate (TRAN-17, done).
- **Missing:** the QUIC control plane, relays and NAT traversal. Settings: 20 keys, 16 live.
- Packets are sealed and opened with ring's ChaCha20-Poly1305 through `euc_tls`'s `aead`
  feature, the wire unchanged; `bench_seal_send` and `bench_recv_open` exist, and a P3 row
  proposal waits on a reference-VM run (TRAN-11, review). The send and receive hot path
  allocates nothing after warm-up, through free lists of datagrams, bodies and payloads
  (TRAN-12, done). The used-token cache refuses new connections with `ServerFull` when it is
  full of unexpired ids and never evicts one (TRAN-13, done). The handshake limiter keys an
  IPv6 source by its /64 and an IPv4-mapped address as its IPv4 address (TRAN-14, done).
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
| P3b | M | REFL-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A3, with the architect's and qa-lead's approvals in `reviews/tran01-design-decision.md` (§2.5, §7.2) confirmed; record `reviews/done-sweep/TRAN-01.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### TRAN-02 Batched server IO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PLAT-06 | done |

**Goal.** Servers send and receive through platform's batched UDP on IO threads (`net.io_threads`),
with socket buffer sizes and DSCP where the platform allows.

**Read first.** The module spec's "Server socket scaling and threading", "Memory" and "Performance
budgets"; README §8.2; the platform build spec, PLAT-06; `reviews/tran02-expansion-review.md`.

**Change.** `euc_platform/src/net.rs`, `euc_platform/Cargo.toml` (the `windows-sys` feature
`Win32_Networking_WinSock`), `euc_transport/src/{io.rs, server_io.rs, endpoint.rs, config.rs,
metrics.rs}`, `euc_online/src/beacon.rs` (one line), the tests, `transport.settings.ron` and the
docs.

**API.**

```rust
// euc_platform
pub struct UdpOptions { /* existing */ pub reuse_port: bool }
pub fn reuse_port_balances() -> bool;
impl PlatformUdp {
    pub fn wait_readable(&self, timeout: std::time::Duration) -> std::io::Result<bool>;
    pub fn buffer_sizes(&self) -> std::io::Result<(usize, usize)>;
}
// euc_transport
pub enum IoBackend { Auto, Portable, Batched, IoUring, Rio }
pub struct ServerUdpIo { /* private */ }
impl ServerUdpIo {
    pub fn bind(addr: SocketAddr, config: &TransportConfig) -> Result<Self, TransportError>;
    pub fn threads(&self) -> usize;
}
impl UdpIo { pub fn bind_with(addr: SocketAddr, options: UdpOptions) -> Result<Self, TransportError>; }
pub struct SocketInfo {
    pub backend: IoBackend, pub threads: usize, pub threads_alive: usize,
    pub send_buffer: usize, pub recv_buffer: usize, pub dscp: bool,
    pub io_dropped: u64, pub io_truncated: u64, pub io_errors: u64, pub send_dropped: u64,
}
pub trait DatagramIo { /* existing */ fn socket_info(&self) -> Option<SocketInfo> { None } }
impl Endpoint { pub fn socket_info(&self) -> Option<SocketInfo>; }
```

**Steps.**

1. Platform: `reuse_port` sets `SO_REUSEPORT` before bind on Linux and Android and is `Unsupported`
   elsewhere; `reuse_port_balances()`; `wait_readable` (`poll(2)`, `WSAPoll`; the timeout rounded
   up to whole milliseconds; `POLLIN`, `POLLERR` or `POLLHUP` is readable; timeout or `EINTR` is
   `false`); `buffer_sizes`.
2. The group: `reuse_port` only for two or more sockets, behind an exclusive probe bind on an
   explicit port; the count is fixed at bind.
3. Sends: one batch of 64 preallocated slots, submitted on the first live socket at `pump`, when
   full and when `recv` returns `None`; a short write drops the rest (`send_dropped`).
4. Inboxes: 1,024 preallocated slots per thread in all; `poll_datagrams` fills them directly;
   truncated datagrams dropped (`io_truncated`), a full inbox drops the newest (`io_dropped`); the
   endpoint takes each inbox's batch under one lock at most once between two pumps; nothing
   allocates after bind.
5. IO threads: `std::thread::Builder`, `euc-net-io-{i}`, a 50 ms wait and a stop flag; errors are
   counted and waited out; a thread that ends anyway is noticed at the next `pump`, which lowers
   `threads_alive` and closes its socket.
6. `resolve_io_threads(setting, max_connections, cores, balances)`.
7. Server sockets only get `net.socket_buffer_kb` and `net.dscp`, with a warning when the OS
   refuses the mark or caps the buffers; clients bind `UdpIo` with OS defaults.

**Tests.** `tests/batched_io.rs`: `server_batched_round_trip`, `sends_from_a_group_reach_every_peer_in_order`,
`handshake_replies_leave_in_the_same_poll`, `exclusive_bind_refuses_a_taken_port`,
`socket_info_reports_buffers_and_dscp`, `client_sockets_keep_os_defaults` (Linux),
`portable_stays_selectable_on_a_server`, `foreign_datagrams_reach_the_classifier`; crate-internal
`an_inbox_drops_past_its_slots_and_keeps_the_oldest`, `full_inbox_drops_and_counts`,
`io_threads_stop_on_drop`, `reuse_port_group_keeps_each_peer_on_one_thread` and
`a_stopped_io_thread_degrades_not_blackholes` (both Linux and Android),
`auto_threads_follow_max_connections`; `tests/batched_io_alloc.rs`:
`batched_io_hot_path_does_not_allocate`; platform: `wait_readable_wakes_for_a_datagram_and_times_out_without_one`,
`reuse_port_lets_a_group_share_one_port`, `buffer_sizes_report_what_the_os_kept`. No assertion reads
a clock. `bench_load_16x60` in `tests/bench.rs` (ignored, release).

**Settings.** `net.io_threads`, `net.socket_buffer_kb`, `net.dscp` live and still `restart`;
`net.io_backend` gains `batched`; help texts as in the review (R9).

**Done when.** `cargo test -p euc_platform -p euc_transport -p euc_online`;
`cargo test -p euc_transport --features tools`;
`cargo test --release -p euc_transport -- --ignored bench_load_16x60` (number in the PR, not
committed); `cargo run -p xtask -- budgets-sync --check`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** The sans-IO core is unchanged; only the IO layer moves. Nothing below the endpoint
parses MNP: datagrams reach the endpoint's first-byte classifier (TRAN-10) unchanged, so a second
protocol can share the socket later (TRAN-05). Every reuse-port group is guarded by the exclusive
probe bind. The IO threads never parse, filter or drop a datagram except when an inbox is full or a
datagram is truncated. `io_dropped` never reaches a connection, a ban or anti-cheat.

Amendments to that rule. **First (TRAN-17):** each IO thread budgets every exact source address
(`io_source_drops`), with no MNP parsing. **Second (TRAN-18,
`reviews/tran18-plan-review.md`):** the endpoint publishes the addresses of its `Connected` and
`Disconnecting` connections to the IO threads, which admit them ahead of every other source and
hold the rest to a quarter of the inbox and a budget per IP (`io_unconfirmed_drops`,
`io_unconfirmed_cap_drops`). Addresses only, flowing one way; the IO threads still parse no MNP,
decrypt nothing and never call into the endpoint, and the endpoint never waits on an IO thread
(it publishes with `try_lock` and retries at the next pump). None of these drops reaches a
connection, a ban or anti-cheat.

Resolution (delegated review, 2026-11-02): reviews/tran02-expansion-review.md. Reuse-port load
balancing on Linux and Android only, behind an exclusive probe bind; one IO thread elsewhere.
Sends are submitted on the endpoint thread until a platform waker or GSO moves them (before
TRAN-08). Client sockets keep OS defaults; buffers and DSCP apply to server sockets only.

**Built.** `ServerUdpIo` in `server_io.rs` as the steps say: N sockets, one `euc-net-io-{i}`
thread each, slots swapped between each thread and its inbox so the only copy on receive is slot
to endpoint buffer, and the slots returned to the thread once the endpoint has read its batch.
`TransportConfig` reads the three settings, `IoBackend::resolve` takes the role, and
`Endpoint::bind_udp` binds `ServerUdpIo` for a batched server and `UdpIo` otherwise.
`euc.net.transport.io_dropped` and `io_threads_alive` register with the other metrics.
`BeaconResponder::poll` ends with a pump. `DatagramIo::queued_datagrams` and
`Endpoint::queued_datagrams` (hidden) let the bench wait for a tick's datagrams.

Still open:
- `bench_load_16x60` on a 4-vCPU cloud VM over loopback: about 0.24 ms per tick, over the 0.05 ms
  target and the 0.1 ms hard limit. The IO layer is not the cost: batched IO beats portable on
  the same machine. TRAN-11 owns the row, which does not change here.
- Person check (Ollie ran it on a Surface Pro, i7-1185G7, Win 11 25H2, zip of main; Decision Maker ruled, 2026-11-22):
  `cargo test -p euc_platform -p euc_transport` on Windows (one IO thread, WSAPoll, the ICMP reset
  path); every TRAN-02 test passed (`ci-logs/tran02-windows-surface-r1.log` and `-r2.log`). `net_codec_alloc` (TRAN-01's) failed only in that
  combined build; TRAN-30 owns it.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): TRAN-02: run `cargo test -p euc_platform -p euc_transport` on macOS (one IO thread, `poll(2)`).
- Carried to TRAN-11 (delegated review, Decision Maker, 2026-11-20): run bench_load_16x60 on the dedicated-server reference VM and record it against the budget row.

**Amended by TRAN-17** (`reviews/tran17-plan-review.md`, required change 2). Each IO thread
also drops a datagram whose exact source address (IP and port, no prefix) has sent past its
budget: a token bucket at twice `net.recv_datagrams_per_s`, holding twice its burst but never
more than an eighth of the inbox (120 datagrams at the defaults), so no single source can fill
most of the inbox it shares with every other peer on its thread
(`reviews/tran17-pr384-review.md`, R1). The thread still parses no MNP. The drops count in `SocketInfo::io_source_drops`, which, like `io_dropped`,
never reaches a connection, a ban or anti-cheat. The table holds 4,096 sources, probes 8 slots,
expires a source idle for 2 s, and when a source's 8 slots all hold active sources, gives the
one seen least recently to the new source, so no source is ever admitted without a budget
(batch 14 done sweep, PR #550 A-P2; it failed open until then, and one address could fill the
table from its own ports).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): the Decision Maker's ruling on Ollie's Windows run (`ci-logs/tran02-windows-surface-r1.log` and `-r2.log`: Microsoft Surface Pro, i7-1185G7, Windows 11 Home 25H2, from a zip of main), in which every TRAN-02 test passed (`euc_platform` 80, including the `net::` `WSAPoll` and batch tests; `euc_transport` 100 with `server_io`, `batched_io` 8, `batched_io_alloc`, `hot_path_alloc`, `late_acks` 8, `loopback_demo` 2 over real UDP, `transport` 33, `packet_log` 5). The one failure, TRAN-01's `net_codec_alloc` (1 allocation, only when built with `-p euc_platform`), is a test-harness gap off Linux, not TRAN-02's IO path; TRAN-30 owns it. The macOS half is carried to VER-20 (`reviews/done-sweep/batch23-ruling-a.md` Part 2, as it allowed); record `reviews/done-sweep/TRAN-02.md`; Linux is covered by `ci-logs/done-sweep/main-ci-24a8b6ca.log` ("ci ok", no skips). Every dependency is `done`.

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
| P6 | L | — | blocked: no consumer |

**Ruling (2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Not at P4: moved to P6 and blocked, since nothing consumes it
(REPL-10's blobs ride MNP's `blob` channel, and online services are HTTPS). TRAN-07 no longer
depends on it. If it is ever built, it is sans-IO `quinn-proto` driven by transport's own loop on
the MNP socket, with no async runtime.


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
| P4 | L | — | todo |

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

**Note (delegated review, 2026-11-02).** TRAN-02 submits sends on the tick thread. Before
`load_150x60`, sends move to the IO threads behind a platform waker, or GSO cuts their syscalls;
the TRAN-08 expansion says which. `bench_seal_send`, `bench_recv_open` and the IO-thread CPU row
are measured there.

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

### TRAN-11 Packet AEAD cost, per-datagram benches and the P3 load row

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-02 | done |

**Goal.** The per-datagram rows (`bench_seal_send`, `bench_recv_open`) have benches. Packets are
sealed and opened through ring's ChaCha20-Poly1305 behind `euc_tls`, with the wire unchanged.
`bench_load_16x60` holds the P3 row, or the PR proposes a row for a person.

**Read first.** reviews/tran11-expansion-review.md (the ruling, with the profile); the transport
spec's "Performance budgets", "Memory" and "Definition of done"; `crypto.rs`, `connection.rs`
(`seal`, `open`, `flush`), `endpoint.rs` (`poll`); `tests/bench.rs`; `euc_tls`'s manifest;
reviews/p3b-crates-tran04-decision.md; reviews/tran02-pr301-review.md.

**Change.** `euc_tls` (a new `aead` feature and `PacketAead`), `euc_transport`'s `crypto.rs` and
manifest, `tests/bench.rs` and a test IO in `tests/common/`, the workspace manifest,
`deny.toml`, the transport spec's **Implementation status** and Risks, `progress.md`.

**API.** `euc_tls::PacketAead` (feature `aead`): `new(&[u8; 32])`, `seal(nonce, aad, body) ->
Option<[u8; 16]>` and `open(nonce, aad, body, &tag) -> bool`, in place, with a 12-byte nonce the
caller builds and no allocation. `PacketKey`'s public API and nonce are unchanged.

**Steps.**
1. Add `ring = { version = "0.17.14", default-features = false }` to the workspace, used only
   through `euc_tls`. `deny.toml` wraps `ring` to `euc_tls` and ring's existing direct
   dependents (`rcgen`, `rustls`, `rustls-webpki`, as `cargo tree -i ring -e normal` shows them).
   No `layers.ron` change: `euc_tls` is L0, transport L2.
2. `euc_tls` gains the `aead` feature with `PacketAead` over ring's `LessSafeKey`; `rustls` becomes
   optional so `aead` alone links neither rustls nor the platform verifier. `euc_transport`
   depends on `euc_tls` with `aead` only.
3. `PacketKey` seals and opens through `PacketAead`. The nonce is the sequence, packet type and
   direction, and nothing from any buffer. Connect tokens and challenge cookies stay on RustCrypto
   XChaCha20-Poly1305 (ring has none; they run once per handshake).
4. Add `bench_seal_send` and `bench_recv_open` (R3, R4 of the ruling) over an in-memory IO that
   allocates nothing per datagram, and print, unrecorded, `PacketKey` alone at 64, 1,000 and
   1,200 B against RustCrypto, and `bench_load_16x60`'s workload with no syscalls.
5. If `bench_load_16x60` misses the row, write reviews/tran11-row-proposal.md in the ruling's
   form (R7). The budget table, `verify/baselines` and `budgets-sync` change only with a person's
   approval.

**Tests.**
- `rfc8439_vector` (`euc_tls`): RFC 8439 §2.8.2 seals and opens.
- `cross_implementation_aead_agrees`: 10,000 random cases (bodies empty to 1,452 bytes, the
  packet path's associated data, random sequences, both directions); ring's seal opens with
  RustCrypto's and the reverse, ciphertext and tags are identical, and one flipped bit fails both.
- `bench_seal_send`, `bench_recv_open` (recorded), `bench_packet_key_alone` and
  `bench_load_16x60_sans_io` (printed). `bench_recv_open` opens fresh datagrams in batches of
  1,024, 102,400 in all, and asserts every one is delivered with no malformed or replayed packet.
- The wire golden, packet-log golden and determinism tests pass unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_tls --features aead`; `cargo test -p euc_transport`, then with
`--features tools`; `cargo test --release -p euc_transport -- --ignored bench_` (numbers in the
PR); `cargo run -p xtask -- budgets-sync --check`; `check-deps`; `check-server`; `cargo deny check`
if installed; `cargo run -p xtask -- ci`.

**Review.** A crypto implementation change (module rule 3): a person reviews it, or delegates the
review. The wire is byte-for-byte unchanged: same algorithm, same nonce, same associated data,
same goldens. Connect tokens and challenge cookies stay on RustCrypto XChaCha20-Poly1305. Neither
ring nor the previous RustCrypto build zeroises keys on drop; that is unchanged here. Resolution
(delegated review, 2026-11-05): reviews/tran11-expansion-review.md. Crypto review signed off by the delegated reviewer under
Ollie's delegation: reviews/tran11-pr304-review.md.

**Built.** As the steps say. On the 4-vCPU container (Xeon @ 2.10 GHz, AVX2 and AVX-512):
`PacketKey` seal at 1,200 B went from 2.79 µs to 0.77 µs; `bench_seal_send` 1.33 µs and
`bench_recv_open` 1.20 µs a datagram; `bench_load_16x60`'s workload with no syscalls 0.081 ms a
tick (`poll` 0.032, `flush` 0.050; real UDP 0.11 ms). The real-UDP tick still misses the row, so
reviews/tran11-row-proposal.md proposes one for a person, after a reference-VM run.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20 with T23's run and the row decision, reviews/done-sweep/batch27-ruling-C.md P13. On the dedicated-server reference VM, run `cargo test --release -p euc_transport -- --ignored bench_` and record the medians in reviews/tran11-row-proposal.md before the row is decided.
- From TRAN-23's ruling (T23): the same reference-VM run also runs `cargo test --release -p euc_replication --test bench -- --ignored bench_replay_append --exact --nocapture`, the first reference sample for `verify/baselines/reference/euc_replication.json` (its `samples` are `[]`).
- The row decision (a person, after that run; reviews/tran11-pr304-review.md recommends ≤ 0.1 ms, hard limit 0.2 ms, under the conditions it states).
- AES-GCM, which would cut seal and open by a further 3× on CPUs with AES instructions, but is a wire and crypto change for a person.
- An upstream report of RustCrypto `poly1305`'s slow autodetected AVX2 path.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, approved in `reviews/tran11-pr304-review.md`, with every Done-when command passing (`ci-logs/done-sweep/extra-b27.log`, `extra-b27-benches.log`); carry: the reference-VM run and then the row decision to VER-20 (P13); record `reviews/done-sweep/TRAN-11.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### TRAN-12 Zero allocations on the send and receive hot path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-11 | done |

**Goal.** After warm-up, a server or client `Connection::send`, `Endpoint::poll` and
`Endpoint::flush` allocate nothing (the module spec's "Allocations on send/receive hot path: 0"
row), with no public API change. A fragmented reliable message still costs one allocation when it is reassembled, since buffers past `MAX_DATAGRAM` are freed, not pooled. Rules and tests: reviews/tran11-expansion-review.md, R5 and R6;
reviews/tran12-expansion-review.md.

**Read first.** Both reviews above; the transport spec's "Memory"; `connection.rs` (`send`,
`send_with`, `flush`, `send_probe`, `seal`, `deliver`, reassembly), `endpoint.rs` (`poll`,
`flush`, `TransportEvents`); `tests/net_codec_alloc.rs`, `tests/batched_io_alloc.rs`;
`tests/common/mem.rs` (TRAN-11's non-allocating IO).

**Change.** `connection.rs`, `endpoint.rs`, a new `pool.rs`, a new test binary, the spec's
"Memory" and **Implementation status**, and `progress.md`.

**API.** None. `Connection::send(&mut self, channel, msg: &[u8])` and `ReceivedMessage` keep their
shape. If a public change proves unavoidable, stop and ask.

**Steps.**
1. Outgoing datagrams: `MAX_PACKETS_PER_FLUSH + 1` reused `MAX_DATAGRAM` buffers on the
   endpoint, used one connection at a time. Message bodies: a free list per connection of
   `net.mtu_floor`-capacity buffers, at most 32 spare, used by `send`, `send_with` and
   fragmenting. Scratch vectors (`expired`, `closed`, the disconnect copies, reassembly's
   `ready`) kept on their owners.
2. `Endpoint::poll` takes back the `payload` buffers of the messages already in the
   `TransportEvents` it is given, before it clears them, and reuses them for delivery. A caller
   that keeps its messages only costs allocations.
3. Padding is written as zeros, explicitly, never left from a slab's previous contents: the PMTU
   probe padding and the 1,200-byte handshake padding. The nonce comes only from the send
   sequence; a datagram that fails to send is dropped, never re-sealed under its sequence. Every
   free list hands out buffers through one function that clears them; no code path uses
   `set_len`, sends a buffer's capacity, or resizes a buffer it did not clear first.
4. Received payloads come from one endpoint free list, at most 1,024 spare `MAX_DATAGRAM`
   buffers; larger buffers are freed, not pooled. The PR states every bound in bytes.

**Tests.**
- `tests/hot_path_alloc.rs` holds exactly one `#[test]`, under `euc_memory::CountingAllocator`:
  16 clients over `MemNet` in the `load_16x60` shape, the server's packet log on, the clock
  stepped by hand, unreliable, sequenced and ordered reliable messages both ways; 240 ticks of warm-up, then 600 counted ticks on both sides with zero
  allocations; then live bytes after dropping both endpoints are back at the level before bind.
- `send_refuses_a_connection_that_is_not_connected`: a client still connecting and a server
  connection after `disconnect` get `NotConnected` from `send` and `send_with`.
- `free_lists_stay_bounded`: after a flood filling 8,192 datagrams in one poll and a 256 KB
  reliable message, each list is at or under its cap, and no pooled buffer is past its size.
- `probe_padding_is_zero_after_a_pooled_buffer_held_data`: full-MTU `0xAA` payloads first, then
  a probe opened with the peer's keys; every byte after the ack header is zero.
- `send_with_on_a_recycled_body_writes_no_old_bits`: bodies of `0xFF`, `send_with` writing 3 bits
  within `max_bits = 64`; the peer receives exactly one byte, those 3 bits then zeros.
- The goldens, the determinism double run and the loopback demo stay unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_transport`, then with `--features tools`;
`cargo test --release -p euc_transport -- --ignored bench_`; `cargo run -p xtask -- ci`.

**Review.** Not a crypto or wire change.
Person check (delegated, Decision Maker, 2026-12-02: met on main, closed by delegated review, reviews/done-sweep/batch35-ruling-security.md TRAN-12 (a)): the padding and nonce rules (R6 of reviews/tran11-expansion-review.md) against `probe_padding_is_zero_after_a_pooled_buffer_held_data` and `seal`, or a delegated review.

**Built.** As the steps say, with three additions the count found: the sent ring's per-packet
lists circulate through 64 spares per connection instead of being made on the ring's first lap;
the message-state ring is made at its full 16,384 entries (128 KiB per connection, where it grew
by doubling to 256 KiB before); a connected client no longer makes a handshake buffer every
flush. One reading of R3: a new payload buffer is made at its message's size and a reused one
grows exactly to fit, capped at `MAX_DATAGRAM`, so a flood of 1-byte messages costs bytes, not
1.5 KB each.

**Fix (2026-11-06).** `net_codec_alloc` failed one full CI run on TRAN-14's head
(ci-logs/tran14-f999cbb-run1.log: 4 allocations counted) and passed the rerun. `CountingAllocator`
counts every thread, and libtest's main thread does its own bookkeeping after it spawns the test
thread, which under load can fall inside the counted window. The three counting binaries now
run with `harness = false` and a plain `main` (`tests/common/alone.rs`), and each checks on
Linux, before and after counting, that the process holds only the threads the test made: one, or
two with the batched IO thread. Tracy's profiler threads are left out of that count; they allocate
through Tracy's own allocator. They start before `main` and name themselves only once they run,
so the check before the window waits up to about 5 s for the count; the check after it is strict
(reviews/allocfix-pr313-review.md, B1).

**Still open.**
- Person check (carried to VER-20, reviews/done-sweep/batch35-ruling-security.md): rerun `cargo test --release -p euc_transport -- --ignored bench_` on the reference VM with TRAN-11's row proposal.
- A count through `TransportPlugin` and `UdpIo` on a client.
- Reporting pooled bytes under `MemTag::Network` ("Buffer usage reports" in Dependencies).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK WITH CARRY): the padding and nonce rules (R6) checked by delegated review; the `bench_` run passes at 370b9143 (`extra-b35.log` L48 to L66, exit L131); carry: the reference-VM bench to VER-20; record `reviews/done-sweep/TRAN-12.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### TRAN-13 Used-token cache fails closed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** A server never readmits a token whose id it still remembers: when the used-token
cache is full of unexpired ids, new connections are refused with `ServerFull`, counted, and
nothing is evicted. Rules and tests: reviews/tran13-expansion-review.md.

**Read first.** That review; reviews/tran11-pr304-review.md (B1); the transport spec's
handshake section; `endpoint.rs` (`on_request`, `on_response`, `publish_metrics`) and `used_tokens.rs`.

**Change.** `endpoint.rs` (or a new `used_tokens.rs`), `metrics.rs`, the spec's handshake
section, Risks, **Implementation status**, and `progress.md`.

**API.** One new public field, `EndpointCounters::token_cache_full`, and the metric
`euc.net.transport.token_cache_full`. Nothing else public changes.

**Steps.**
1. `UsedTokens`: a `BTreeMap` from token id to expiry and address, and a `BTreeSet` of
   (expiry, id) for the prune; insert refuses when full and never evicts; the cap is
   `USED_TOKENS` (65,536) outside tests.
2. `on_request` and `on_response` use it. In `on_response`, after the existing-connection check:
   prune, refuse a remembered id, then refuse with `Denied(ServerFull)` when full (counting
   `handshakes_denied` and `token_cache_full`), then the slot check, then insert.
3. `Denied` is sent only after a cookie has verified the address, never in answer to a request.
4. `USED_TOKENS` carries its sizing arithmetic in its doc comment; the PR states the memory
   bound (about 6.3 MiB).

**Tests.** As R4 of reviews/tran13-expansion-review.md.

**Settings.** None.

**Done when.** `cargo test -p euc_transport`, then with `--features tools`;
`cargo run -p xtask -- ci`.

**Review.** A handshake change (module rule 3).
Person check (delegated, Decision Maker, 2026-11-20): the handshake change against R1 and the R4 tests, or a delegated review: met, "Handshake review (module rule 3): SIGNED OFF" in `reviews/tran13-pr307-review.md`, which stands at the recheck (143acdd) (`reviews/done-sweep/layer0-ruling.md` S5).

**Built.** `used_tokens.rs` holds `UsedTokens` and `USED_TOKENS` with the R3 doc comment. The
`pop_front` eviction is gone; `on_response` checks in R1's order and refuses a full cache with
`Denied(ServerFull)`. The five R4 tests are unit tests in `used_tokens.rs` and `endpoint.rs`,
which lower the cap through a `#[cfg(test)]` setter. The wire, goldens and existing handshake
tests are unchanged.

**Still open.**
- Per-connection packet keys, so a token used on two servers or across a restart never repeats a key and nonce (spec, Risks; a wire and crypto change for a person).
- The handshake limiter now keys IPv6 by /64 (TRAN-14, done); bans still match the exact address.
- Online services' per-account and per-server token mint limits (ONLN-04).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-13 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-14 Handshake limiter keys IPv6 by /64

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** The per-address handshake limiter and its keyed hash key an IPv6 source by its /64
prefix, not the full 128-bit address, so one host cannot spread its handshakes over all 256
buckets; IPv4 stays keyed by the full address. Found in reviews/tran13-expansion-review.md
("Can an attacker fill the cache").

**Read first.** That review; `endpoint.rs` (`rate_ok`, the limiter constants); ONLN-05's beacon
cap, which keys the same way.

**Tests.** Two IPv6 sources in one /64 share a bucket and are limited together; sources in two
/64s are limited apart; IPv4 is unchanged.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** A handshake change (module rule 3): a person reviews it, or delegates the review.

**Built.** `endpoint.rs`'s `limiter_source` gives `rate_ok` a family byte and the bytes it keys:
the whole IPv4 address, or an IPv6 address's first 8 bytes. An IPv4-mapped IPv6 address
(`::ffff:a.b.c.d`, which a dual-stack socket reports for IPv4 peers) is keyed as its IPv4 address;
keyed by /64 it would have put every such client in the one `::/64` bucket. The family byte keeps
an IPv6 /64 apart from an IPv4 address with the same leading bytes. Bucket count, rate and burst
are unchanged (256, 20/s, 40), and bans still match the exact address. Unit
tests in `endpoint.rs`: `ipv6_sources_in_one_64_share_a_bucket` (200 interface ids in one /64 get
one burst of 40), `ipv6_sources_in_two_64s_are_limited_apart` and
`ipv4_is_keyed_by_the_whole_address` (mapped addresses included, burst then refill).

**Still open.**
- Bans keyed like the limiter (IPv4-mapped as IPv4, IPv6 by /64), so a banned IPv6 host cannot step aside by changing its interface id; it changes who a ban hits, so it is a handshake change for a person.
- Servers behind an IPv6-only translator (SIIT-DC, NAT46) see every IPv4 client inside `64:ff9b::/96` or an operator prefix; key those by their last 4 bytes when the fleet runs that way (ONLN-05).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-14 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-15 Each datagram stamped with its own receive time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** A connected peer's datagram carries the time it was received, not the poll's `now`, in
`Packet.received_at`, the RTT sample, jitter and the ack delay. Today `Endpoint::poll(now, …)`
gives every datagram the same `now`, so with one `NetReceive` poll per server tick netcode's
arrival margin comes in whole ticks (16.7 ms at 60 Hz) instead of the unrounded value NETC-01
ruled, and the client's RTT includes the server's wait for its poll. Found in
reviews/netc02-expansion-review.md (F4); design in reviews/tran15-expansion.md as ruled by
reviews/tran15-expansion-review.md.

**Read first.** Both reviews; `endpoint.rs` (`poll`, `handle`, `on_connection_packet`,
`on_response`, `rate_ok`); `connection.rs` (`on_payload`, `track_received`, `update_jitter`,
`on_ack`, `ack_header`); `io.rs` (`DatagramIo`, `ConditionedIo`); `server_io.rs` (`Inbox`,
`io_thread`, `recv_from_inbox`); `sim.rs` (`LinkSim::pop_due`); `time.rs`; `plugin.rs`
(`NetClock`); TRAN-13's and TRAN-14's Built notes.

**Change.**
- `DatagramIo` gains `recv_stamped(now, buf) -> Result<Option<(usize, SocketAddr, NetInstant)>, _>`.
  The default calls `recv` and stamps `now`, so no backend breaks. The contract: the stamp is on
  the clock of the `now` passed in, and a backend with its own clock converts by age (its
  clock now, minus its stamp, subtracted from `now`, saturating). `Box<T>` and `ConditionedIo`
  forward it; `poll` calls only `recv_stamped`.
- `ServerUdpIo`: each IO thread reads `std::time::Instant::now()` once after a
  `poll_datagrams` call that returns datagrams, and `Inbox::deliver` pushes it to
  `Queues.stamps` exactly when it pushes a slot to `filled`. `take` swaps the stamp vectors with
  the slot vectors. `Queues.stamps` and each endpoint-side `taken_stamps[i]` are preallocated to
  `IO_SLOTS`; nothing allocates after bind. At the take the endpoint side reads `Instant::now()`
  once and returns each datagram at `now − (taken_at − read_at)`. Datagrams in one batch share a
  stamp.
- `ConditionedIo`: `LinkSim::pop_due` also returns `deliver_at`, which is the stamp. Datagrams
  from the inner IO enter the downstream link at the inner stamp (at most `now`), so over
  `LoopbackIo` every seeded trace is unchanged. A conditioner stamps only the arrivals of the
  endpoint it wraps: a server-side margin test conditions the server's IO.
- `UdpIo` and `LoopbackIo` keep the default: they read during the poll, so a clock read there
  measures nothing.
- `poll` keeps `floor`: the previous poll's `now`, `now` on the first poll, and `min(previous,
  now)` if the clock went back. A stamp outside `[floor, now]` is replaced by `now`, never
  clamped to the floor.
- `handle` keeps the poll's `now` for bans, the limiter, requests, challenge responses, cookies,
  the used-token cache and every client handshake packet. Only `on_connection_packet` gets the
  stamp, and `on_payload` uses it for exactly: `last_recv` and `recv_highest_at` (each a
  running max), the jitter sample, the RTT sample's `since(sent_at)`, and `Packet.received_at`.
  `recv_rate`, `cc.on_rtt`'s time key, `pmtu.on_ack`, stats, timeouts, `pump` and `flush` stay
  on the poll's `now`. An RTT sample whose stamp is earlier than the acked packet's `sent_at` is
  dropped.
- The ack delay is still `flush now − recv_highest_at`, so it now includes the wait before the
  poll and the peer's RTT leaves it out.

**Tests.**
- `simulated_arrivals_are_stamped_between_polls` (`tests/transport.rs`): the server's IO is a
  `ConditionedIo` (30 ms latency, 5 ms jitter), steps of 16 ms. Some server `received_at` values
  fall strictly between two poll times. Each lies within `[previous poll, this poll]`, and per
  connection they never decrease. Two runs with one seed give the same values.
- `the_same_seed_gives_the_same_trace` still passes.
- `batched_stamps_are_per_batch_and_increase` (`tests/batched_io.rs`, one IO thread): send A,
  wait until `queued_datagrams() == 1`, sleep 2 ms, send B, wait for 2. Then read `now` and call
  `recv_stamped` twice. B's stamp is at least 2 ms after A's. Both lie within `[t0 − 1 ms,
  now]`, where t0 is the wall time read before sending A.
- `stamps_outside_the_poll_fall_back_to_now` (`endpoint.rs` unit test, a test IO): a stamp past
  `now`, a stamp below the previous poll, any stamp on the first poll, and any stamp after the
  clock went back each give `received_at == now`. A stamp in range is kept.
- `handshake_timing_stays_on_the_poll` (unit test): a test IO returns a challenge response
  stamped one second before its token's `expires` second, while the poll's `now` is at that
  second. It is refused as expired (`tokens_refused`), and the limiter's `last` equals `now`.
- `rtt_leaves_out_the_poll_wait` (`tests/transport.rs`): each side's IO is a `ConditionedIo`,
  downstream 20 ms, upstream 0, no jitter or loss. Steps of 16 ms, each in the order client
  `flush`, server `poll`, server `flush`, client `poll`. Both sides send one unreliable message
  every step. Each server flush at T acks the client packet sent at T − 32, stamped T − 12, so
  the ack delay is 12 ms. After 2 s the client's `srtt_ms` is
  40 ± 0.25. The same run with both sides' IO wrapped so that only `recv` is forwarded (the
  default stamp) gives 64 ± 0.25. Both are printed.
- `hot_path_alloc` still counts 0. `batched_io_alloc` calls `recv_stamped` and still counts 0.
- The packet-log golden and every seeded trace are unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** Timing reaches clock sync and lag compensation; no wire change. Handshake timing is
unchanged (the poll's `now`), so this is not a handshake change under module rule 3. A client's
RTT no longer includes a batched server's poll wait. A server's RTT still includes the client's
poll wait, which matters to lag compensation. Person check: none beyond marking it done.

**Still open.**
- Kernel receive timestamps (`SO_TIMESTAMPNS` on Linux and Android, `SO_TIMESTAMP` on macOS,
  `SIO_TIMESTAMPING` on Windows, the console APIs) for `UdpIo` and per datagram in a batch,
  through the same age conversion. Listen servers and hosts on `UdpIo` keep whole-tick margins
  until then.
- A way for a backend to say whether its stamps are real arrivals, so NETC-03 can tell
  quantised margins from measured ones.

**Built (review).** As above. `ConditionedIo`'s `LinkSim` gains `pop_due_at`, which returns the
delivery time with the datagram; `pop_due` is unchanged. The stamp is a tuple, not the
`Received` struct the review recommended. `rtt_leaves_out_the_poll_wait` reads 40.000 ms with
stamps and 64.000 ms with the poll's `now`. A fourth test, `an_endpoint_keeps_stamps_in_range_and_replaces_the_rest`,
runs the fallback through a whole endpoint. No golden moved, and `hot_path_alloc` and
`batched_io_alloc` (now through `recv_stamped`) count 0.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-15 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-16 The real-UDP loopback demo keeps every input under load

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** `two_clients_and_a_server_over_real_udp` passes on a loaded machine as well as an idle
one, with its exact input count kept unless the cause is shown to be loss the netcode's
redundancy is meant to cover. In the full CI run for KERN-20 (ci-logs/kern20-9783f54.log) it
failed once with "client 0 lost inputs 489 != 585", about 17% lost; it passed three times alone
and on the re-run. With GitHub Actions off, this CI is the only gate, so a test that fails under
load is a defect, not noise.

**Read first.** `tests/loopback_demo.rs` (`udp`, `run`, `check`); `io.rs` (`UdpIo`, the
`buffers` sizes); `server_io.rs` (`ServerUdpIo`, `Inbox`, `IO_SLOTS`); TRAN-15's Built note.

**Steps.**
1. Reproduce under load: run the test while `cargo test` runs the rest of the workspace, or with
   `stress`-style CPU load, and count where datagrams go missing (socket drops from
   `/proc/net/udp` or `SO_RXQ_OVFL`, the IO thread's slots, the client conditioner).
2. The likely cause is the localhost receive buffers overflowing while the simulated clock sends
   faster than the descheduled side drains. Fix the cause, not the assertion: a larger
   `SO_RCVBUF` in the demo's `udp()` endpoints, or draining each endpoint every tick before the
   next send, whichever the measurement points at.
3. Assert on the inputs acked instead of an exact count only if the cause is loss the demo's
   three-frame redundancy is meant to cover, and say so in the test.

**Tests.** The test stays in the suite: it is not ignored, skipped or quarantined. Add a note to
the test naming the cause found.

**Settings.** None.

**Done when.** The test passes 20 runs in a row alongside a loaded `cargo test --workspace`;
`cargo run -p xtask -- ci`.

**Review.** The fix changes the demo or the IO buffers, never the assertion alone; no wire change.

**Built (review).**
- Cause, measured: under load the run ended before the server read the last inputs. A copy of
  the test that printed each client's missing ticks failed 2 of 24 runs while three replication
  test binaries and four busy loops ran beside it. Both clients were missing the same tail
  (ticks 568 to 599). The counters showed no other loss: `io_dropped` 0, `send_dropped` 0, input
  channel `dropped` 0, and conditioner loss within its 2%. The simulated clock never waits for
  the OS. The server's three IO threads were descheduled while the loop ran its last 60 ticks in
  a few milliseconds, so those datagrams were still in the socket when the run counted them.
  The other failure in that loop was "connected late": the handshake's replies arrived ticks
  late for the same reason, so it took 40 challenges. The KERN-20 failure lost 96 of client 0's
  inputs, consistent with the same stall.
- Fix, in the demo: `wait_for_server_io` runs before each server poll over real UDP. It waits
  until the server's IO threads hold every datagram the clients' links handed to their sockets
  (`LinkStats::delivered` minus `send_dropped`, against `datagrams_received` plus
  `queued_datagrams`). If five seconds of wall time pass without them, the OS lost a datagram on
  localhost and the test fails saying so. The `yield_now` before the server poll is gone. Server
  replies on localhost reach the client socket inside the send call, so only the server side
  waits.
- The exact input count stays. This was not loss the redundancy is meant to cover.
- No transport change, no wire change, no buffer change: the server's sockets already keep 4 MB.
- Checked: 200 runs of both demo tests in a row under the load above, and 292 runs in a row
  while `cargo test --workspace` ran beside them (exit 0). No run failed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-16 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-17 Shed a connected flooder before decrypt

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-04 | done |

**Goal.** A connected client flooding the server costs the tick little. ACHT-04's release bench
`bench_server_tick_150` measured one flooder at the per-poll cap (8192 datagrams a tick) adding
3.04 ms to a 150-player tick, 25% of the 12 ms P6 budget, almost all of it in the server
endpoint's poll (decryption and dispatch). Apply a per-connection datagram budget per tick from
the cleartext header and the source address, before any AEAD work: excess datagrams are dropped
and counted in a counter anti-cheat can read. A datagram that names a connection id from an
address other than that connection's never spends that connection's budget.

**Tests.** ACHT-04's flood bench in release: flooded minus clean within 240 us (2% of 12 ms) at
150 players, with every honest client's inputs unaffected. A spoofed id from another address
does not spend the victim's budget.

**Done when.** `cargo test -p euc_transport`; ACHT-04's flood bench on the batched UDP path in
release, reported in the Built note; `cargo run -p xtask -- ci`. (Changed from
`-p euc_transport -p euc_anticheat` by the plan ruling: wiring the counters into anti-cheat's
validators is ACHT-10's, now built.)

**Review.** Ruled in `reviews/acht04-pr382-review.md` (Resolution, delegated review,
2026-11-09). Planned in `expansions/tran17-plan.md` and ruled in `reviews/tran17-plan-review.md`.

**Built (review).**
- **The tick thread's order** for a datagram on a connected peer's id: the id, the address,
  the state, the replay window, the ahead bound (at most 2^15 past the newest sequence), then
  the budget, then AEAD. A datagram that fails a check before the budget is malformed and
  spends nothing, so a spoofed id from another address, a replay from the peer's own address and
  a random sequence never spend the victim's budget.
- **The budget** is a token bucket per connection on the server, `net.recv_datagrams_per_s`
  (default 2,000, range 1,000 to 100,000, `restart`) with a burst of a quarter of it. It
  refills by each datagram's arrival stamp (TRAN-15), capped at the poll's `now`, from the
  later of the last refill and the stamp, so it never refills backwards or past now. Clients do
  not budget. Over budget, the datagram is dropped unopened and counted in the connection's
  `TransportStats::rate_limited_drops` and the endpoint's `EndpointCounters::flood_drops`.
  Both are unauthenticated evidence: never toward a ban, and `Info`-only in anti-cheat (ACHT-10
  reads them).
- **The IO threads** got the per-source budget recorded under TRAN-02 above, so a flooder cannot
  fill the inbox it shares with honest peers on its thread before the tick thread sees it. Its
  burst is capped at an eighth of the inbox: at twice the connection burst (1,000) one source's
  first burst filled the 960-slot inbox and 8 honest inputs of 4,000 were lost (PR review R1).
  Tests and benches whose simulated clock outruns the wall clock lift the receive budget in
  their config, because the IO thread's budget refills by the wall clock. Measured with the
  budget on:
  - the real-UDP demo sends 6,100 to 7,400 datagrams a second per client in wall time (60 Hz
    simulated, run about 100 times faster than real time). That is above the 4,000 a second
    per-source rate, and above the most an honest client can send at the help's bound (4 a
    frame at 1,000 fps, 4,000 a second). It lost 1 datagram to the IO-thread budget in each
    of 3 runs. At its simulated rate (about 60 a second) it is far inside the bound.
  - `bench_load_16x60` runs ticks back to back: 6,250 datagrams a second per client. With the
    budget on, the source budget sheds and the tick waits forever for its datagrams.
  - `batched_io_alloc` sends three rounds of 64 back to back from one peer.
  None of them is an honest client's wall-clock rate, so the lift does not loosen what they
  test: none of them tests the budget.
- **Tests** (`endpoint.rs`, `server_io.rs`, `config.rs`, `hot_path_alloc.rs`): a connection past
  its budget is shed unopened and refills by time; a spoofed id spends nothing; replays and
  random sequences from the peer's own address spend nothing; out-of-order and future stamps
  never refill backwards or past now; an honest client at 240 fps, and at 1,000 fps with a
  256 KB transfer, over `cross_continent` with outages and 250 ms stalls, is never shed at the
  defaults; a source past its IO-thread budget is dropped while other sources still deliver;
  an honest source at the help's bound (1,000 fps, 4 datagrams a frame, in IO batches of up to
  64 stamped together) is never dropped by the IO thread;
  the setting reads into the config; and a flood tick with the budget in force allocates
  nothing (over 100 datagrams shed a tick).
- **The gate**, `bench_server_tick_150_udp` in `euc_anticheat/tests/bench.rs` (release,
  ignored, reported, not asserted): 150 clients, 8 of them real over batched UDP on one IO
  thread with the rest synthetic, plus a live flooder at transport's per-poll cap, with clean,
  flooded and port-rotating ticks interleaved. On this machine:
  - clean tick 0.109 ms, flooded 0.246 ms: **the flood adds 0.138 ms, 1.15% of the 12 ms P6
    tick, within the 0.240 ms gate**;
  - honest inputs on time: 4,000 of 4,000 in flooded ticks, and 4,000 of 4,000 clean;
  - the IO thread: 1,415 ns of CPU a datagram (8.2 million datagrams, 3.98 million source
    drops);
  - loopback, the second line (`bench_server_tick_150`): the flood adds 0.554 ms (was 3.04 ms
    before TRAN-17), 0.528 ms of it transport's poll. `LoopbackIo` has no IO thread, so all
    8,192 flood datagrams a tick reach the endpoint's screen; on UDP the IO thread sheds most;
  - a port-rotating flooder (256 source ports), the third line: it adds 0.117 ms to the tick,
    but every source gets a fresh bucket, the inbox fills (3.62 million inbox drops) and **the
    honest peers on that thread are starved: 0 of 4,000 inputs on time** in those ticks. The
    weakness exists on main without TRAN-17; TRAN-18 owns it.
- **Not done here.** Wiring the counters into anti-cheat's validators was ACHT-10's (done):
  `Info` once per `anticheat.event_interval_s`, no threshold.
- **Fixed in the done sweep** (`reviews/done-sweep/batch14-ruling-a.md` A5.1 and A5.2):
  - `SourceBudget` hashed a source with unkeyed FNV-1a, so a connected client could compute 8
    local ports that fill its own address's probe window and send its flood through the
    fail-open path. It now takes the source's key under the IO thread's hasher, random at bind
    (`source_key`, the key the confirmed set already used), computed once a datagram by
    `Admission::source`. The probe uses `wrapping_add`, so a key near `u64::MAX` no longer
    overflows it (a panic of the IO thread in a debug build).
  - The peer-driven `u32` counters `malformed_packets` and `replays_rejected` count with
    `saturating_add` on the connected path (`endpoint.rs` after `screen`, after `open` and in
    the body's two checks; `connection.rs` in `screen`), like `rate_limited_drops`.
  - A full probe window no longer fails open (PR #550 review, `batch14-ruling-a.md` addendum
    A-P2): one address could fill the table from its own ports ahead of TRAN-18's per-IP
    budget and then send unbudgeted from one more. The window's least recently seen entry now
    gives way to the new source. A flooder refreshes its entry with every datagram, so it stays
    the freshest in its window and keeps its budget; an evicted source returns with its burst
    less one, which `source_rate` caps at an eighth of the inbox.
  - Tests: `a_sources_slots_come_from_a_keyed_hash` (two binds place one address apart),
    `a_key_at_the_top_of_the_range_probes_across_the_wrap`, `peer_driven_counters_saturate`
    (both counters at `u32::MAX`, then a replay and a forged tag),
    `a_full_table_still_budgets_a_new_source` and
    `a_flooding_source_keeps_its_budget_while_the_table_churns`.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): TRAN-17: run bench_server_tick_150_udp in release on the dedicated-server reference VM; record the flood's added ms against 0.240 ms and honest inputs on time, late and lost per kind of tick. A late or lost honest input in flooded ticks above the clean ticks' rate files a WP.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-a.md` A5 and its addenda for PR #550 (A-P1 to A-P7, and the recheck of f2f29426 that clears A-P2), with the security sign-off (delegated) on the per-source budget; the fixes merged in #550 (a9241469). TRAN-02 is still at `review`, held for its Windows and macOS check: that check (`cargo test -p euc_transport` on Windows and macOS) also runs TRAN-17's `server_io` and `endpoint` tests, and a failure there reopens TRAN-17. The reference-machine gate run is carried to VER-20; record `reviews/done-sweep/TRAN-17.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the fixes were read at f2f29426, merged as a9241469). Every dependency is `done`.

### TRAN-18 Bound a port-rotating flooder on the IO threads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-17 | done |

**Goal.** One host rotating its source port gets a fresh per-source bucket on every port, so it
fills an IO thread's inbox and starves the honest peers on that thread. TRAN-17's port-rotating
line measured it: 0 of 4,000 honest inputs on time in those ticks. The weakness exists without
TRAN-17. **It must be done before any public or external playtest server runs on the batched
backend** (`reviews/tran17-pr384-review.md`). In this order:
1. A reserve, or priority, for confirmed sources when an inbox is full: the tick thread publishes
   its set of confirmed addresses to the IO threads, which still parse no MNP.
2. An aggregate budget per IP for unconfirmed sources (IPv6 by /64, like TRAN-14), sized so that
   many honest players behind one carrier-grade NAT address are never shed. (It was also taken
   to bound the case where TRAN-17's source table failed open; it does not, since it runs after
   the source table and never applies to a confirmed source. PR #550 A-P2 removed that
   fail-open: a full window now evicts its least recently seen source.)
3. Consider a budget for a connection in `Challenged`, which goes through the screen and AEAD
   with no budget until its first good packet.

**Plan ruling.** Items 1 and 2 cross the TRAN-02 boundary (the IO threads consult endpoint
state), so the plan gets its own ruling on that boundary before any code.

**Tests.** `bench_server_tick_150_udp`'s port-rotating line: 4,000 of 4,000 honest inputs on
time, and the tick delta within 240 us. Honest peers behind one IP (CGNAT) are never shed at
the defaults.

**Settings.** Any new budget is a row in `transport.settings.ron`.

**Done when.** `cargo test -p euc_transport`; the release bench reported in the Built note;
`cargo run -p xtask -- ci`.

**Review.** The IO threads still parse no MNP unless a person rules otherwise; the drops never
reach a ban or anti-cheat.

**Built (review).** On the plan ruled in `reviews/tran18-plan-review.md` (approved with eight
changes, all made).
- **The confirmed set.** At the end of every poll and flush, a server endpoint notices a change in
  its `Connected` and `Disconnecting` connections (a count and an order-free sum over their ids,
  O(connections)) and passes their addresses to `DatagramIo::set_confirmed`, a defaulted method
  that the boxed and conditioned IOs forward. So a connect, timeout, kick, ban or close is
  published in the tick it happens.
  - `ServerUdpIo` keeps them as a sorted array of 64-bit hashes keyed at bind (`RandomState`), so
    a lookup never misses an inserted address, and a collision only grants priority and cannot be
    aimed.
  - It swaps the array in with `try_lock`. If an IO thread is copying, the set stays unpublished
    until the next pump, so the endpoint never waits.
  - An IO thread compares the generation before each batch and copies the array only when it
    moved. Nothing allocates after bind: the arrays hold `net.max_connections`.
- **Admission on an IO thread**, per datagram:
  1. the per-source budget (TRAN-17);
  2. a confirmed source goes straight to the inbox;
  3. any other source may hold at most a quarter of the inbox (`U`, 240 of 960 slots) between two
     takes, counted apart and reset at the take (`io_unconfirmed_cap_drops`);
  4. it then needs a token from its IP's bucket, IPv4 exact and IPv6 by /64, keyed like the set,
     at `net.io_unconfirmed_ip_per_s` (1,000) with a burst of `net.io_unconfirmed_ip_burst` (60),
     clamped to `U / 4` (`io_unconfirmed_drops`).
  - So confirmed peers always have at least 720 slots a drain.
  - A table full of active IPs fails open, as TRAN-17's does, and `U` still bounds it. That
    closes TRAN-17's N3: more than 4,096 ports from one host within 2 s now meet one per-IP
    bucket.
  - A `Challenged` connection is unconfirmed, so its datagrams go through its IP's bucket. That
    bounds the screen and AEAD work from one host to about 1,000 a second plus the burst, under
    0.4 ms a second, which closes TRAN-17's N2 with no endpoint budget.
- **Settings.** `net.io_unconfirmed_ip_per_s` (100 to 100,000) and `net.io_unconfirmed_ip_burst`
  (40 to 120, the floor being TRAN-14's handshake burst) are live, read at start.
  `net.io_threads`'s help states a thread's honest capacity, until TRAN-19.
- **Tests.**
  - Unit (`server_io.rs`):
    - IPv6 keys group by /64 and are keyed per bind;
    - the set finds all of 10,000 attacker-chosen addresses;
    - with `U` full of one IP's 1,024 rotating ports and 512 other IPs, a confirmed source on the
      same IP delivers 64 of 64 (the IP's burst admits 60, the share 180 more), and a take resets
      the share;
    - 64 players behind one address at TRAN-14's burst and rate are never shed;
    - a publish while the table is locked returns at once and lands at the next pump;
    - the conditioner forwards the set.
  - `tests/batched_io.rs`:
    - eight clients that connect together and send from their first tick, before and after the
      set holds them, are never shed;
    - over real sockets, a flood from 256 rotating ports on four connected clients' IP:
      - all 400 of their reliable messages arrive while the flood is still running, and the
        inbox never overflows;
      - a client from 127.0.0.3 joins in 3 steps, every run;
      - one from the flooder's IP shares that IP's bucket, so its join is delayed by chance
        while the flood lasts. Over 14 runs (7 by the PR review, 7 here) it joined in 3, 3, 3, 51,
        93, 131, 158, 190, 223, 295, 355 and 373 steps, and twice not within the 400 steps of
        the flood. That is the ruled risk, reported and not asserted; once the flood stops it
        must join within 3,000 steps (it took 26), so it is a stall, not a lockout;
      - about 204,000 datagrams were shed by the IP budget.
  - `tests/batched_io_alloc.rs`: a publish of 100 addresses and its copy on the IO thread
    allocate nothing.
- **The bench**, `bench_server_tick_150_udp` (release, this container), 2,000 ticks with clean,
  flooded, port-rotating and distributed (255 loopback IPs) ticks interleaved. Each honest input
  carries the tick it was sent in and is credited to that tick's kind (R1 of the PR review; the
  first count credited arrivals to the tick they arrived in, which hid lateness).
  - Over four runs, honest inputs (4,000 a kind) were never lost. A few arrived one tick late,
    never more: late counts of 0 to 2 a kind in each run, clean ticks included, so it is
    scheduling jitter in the bench's 50 ms settle, not the flood. By clean, flooded, rotating
    and distributed: [1, 2, 2, 1], [0, 1, 0, 0], [2, 2, 2, 2] and [1, 1, 0, 0]. In the first run a
    flood kind had one late input more than the clean line.
  - **Not always lossless.** One run after the merge, on another session's machine at 11886e24,
    lost 16 of 4,000 inputs sent in port-rotating ticks and 8 in distributed ones. Clean and
    flooded ticks lost none, and every tick cost was within the gate. The loss is not yet
    explained: it may be the bench's 50 ms settle under a loaded machine, or an IO-thread
    shortfall. Repeated runs on quiet hardware should settle it before ACHT-04's playtest leans on
    the rotating line. Explained as the OS receive buffer overflowing under the burst, not an
    IO-thread drop (module spec :59; TRAN-27). At e8dd633d: 4,000 of 4,000 on time in every kind,
    0 lost, kernel drops 0 (`ci-logs/done-sweep/extra-b17.log`:8).
  - The flood adds 0.136 to 0.145 ms (1.13% to 1.21% of the 12 ms tick; it was 0.138 ms), the
    rotating flooder 0.057 ms (0.47%) and the distributed one 0.056 ms (0.46%), all within the
    240 µs gate. The clean tick is 0.105 to 0.109 ms (it was 0.109 ms). An earlier run measured
    0.129, 0.044 and 0.044 ms.
  - Datagrams the endpoint read per drain, by kind: 9, 267, 79 and 248.
  - The IO thread spent 1,404 ns of CPU a datagram, with the lookup and hashes included (it was
    1,415 ns), over 12.3 million datagrams:
    - 3.97 million source drops;
    - 4.06 million IP drops;
    - 3.98 million share drops;
    - 0 inbox drops.
- **Not done here.** IO-thread capacity at the help's bound (150 clients at 1,000 fps overflow
  one thread even unflooded) is TRAN-19's. Migration, when built, publishes the new address with
  the move.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A4, with the network-lead sign-off (delegated) for `euc_anticheat/tests/bench.rs`; its release bench is `ci-logs/done-sweep/extra-b17.log`:4 to :13 (the flood adds 1.57% of the tick against the 2% gate; 4,000 of 4,000 honest inputs on time, 0 lost); record `reviews/done-sweep/TRAN-18.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### TRAN-19 IO-thread capacity scales with connections

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-18 | done |

**Goal.** One IO thread cannot hold 150 clients sending once a frame at the help's 1,000 fps
bound: about 2,500 datagrams a 60 Hz drain against 960 inbox slots, even with no flood. Filed by
the TRAN-18 plan review (N1, person check delegated, 2026-11-09). Choose one of these, so that no
honest load at the help's bound overflows a drain:
- inbox slots per thread sized from the expected peak per drain (connections per thread × the
  per-connection burst cap, bounded);
- a default IO-thread count derived from `net.max_connections`.

**Tests.** 150 clients at the help's bound with no flood give 0 inbox drops on the default
configuration; the memory per thread is reported.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** Until it lands, the transport help and Risks state a thread's honest capacity at the
defaults.

**From the TRAN-18 bench (PR #387 review).** One release run after TRAN-18 lost 16 of 4,000
honest inputs in port-rotating ticks and 8 in distributed ones; four earlier runs lost none.
Before any external playtest relies on the batched backend or ACHT-04's rotating line:
- run at least 5 release runs of each line (rotating and distributed) on quiet hardware and
  record them on the dashboard;
- add per-stage drop counters to the report (inbox full, per-source burst, per-IP bucket, AEAD
  reject) to tell the bench's 50 ms settle from an IO-thread shortfall.

**Resolution.** Open. If the loss reproduces on quiet hardware, it blocks TRAN-19.

**Resolution (delegated review, 2026-11-15).** The loss reproduced on quiet hardware (5 of 10
release runs, 8 of 4,000 each) and is the kernel receive buffer overrunning under the bench's
flood burst, not the IO thread's inbox: 0 inbox drops in all 14 logs, main's included. It does
not block TRAN-19 and moves to TRAN-27. Source: `reviews/tran19-pr434-review.md` (F7 and its
ruling).

**Built (2026-11-14).**
- **Choice: inbox slots sized per thread from the connections it serves** (the first option).
  The thread count is unchanged: `resolve_io_threads` already gives Linux one thread per 64
  connections, and every other platform runs one thread, which no thread count can help.
- **Sizing.** `io_slots(config, threads)` (`server_io.rs`, public): a thread's even share of
  `net.max_connections` (`div_ceil`) times one 60 Hz drain at `net.recv_datagrams_per_s`
  (`div_ceil(60)`, 34 at the defaults), plus TRAN-18's unconfirmed share of 240, plus the
  receive batch of 64, clamped to 1,024 to `MAX_IO_SLOTS` (8,192). Each slot is `MAX_DATAGRAM`
  (1,500 bytes). Memory per thread at the default 150 connections:

  | IO threads | Slots a thread | MB a thread | MB in all |
  |---|---|---|---|
  | 1 | 5,404 | 8.1 | 8.1 |
  | 2 | 2,854 | 4.3 | 8.6 |
  | 3 | 2,004 | 3.0 | 9.0 |
  | 4 | 1,596 | 2.4 | 9.6 |

  About 54 KB a connection; at the cap a thread holds 12.3 MB, 49 MB at four.
  `SocketInfo::io_slots` reports a server's slots a thread (0 for portable IO).
- **Why the per-connection figure is `net.recv_datagrams_per_s`, not the 1,000 fps bound.** It is
  what the endpoint would open from a connection, and it is twice the help's bound at the
  default 2,000, which covers Linux's uneven `SO_REUSEPORT` hash: a thread holds twice its even
  share of clients at 1,000 fps. A thread given more than that can still drop; the Risks say so.
- **Flood budgets unchanged.** The added room is for confirmed peers only. TRAN-17's per-source
  burst (an eighth, 120), TRAN-18's unconfirmed share (a quarter, 240) and its per-IP burst
  clamp (60) stay fractions of the 960-slot inbox (`BASE_INBOX`), not of the larger one, so a
  flood reaches the endpoint no faster than before. This keeps TRAN-18's step 3 at 240 slots
  rather than a quarter of the new inbox; a reviewer may prefer the quarter.
- **The drain rate is checked (review F3).** The sizing assumes the endpoint drains each inbox
  once a tick, at least `IO_DRAIN_HZ` (60, public) times a second. Transport cannot read a
  netcode setting, so `euc_netcode`'s
  `every_tick_rate_choice_drains_the_io_inboxes_often_enough` fails if any `netcode.tick_hz`
  choice is below it (today 60 and 128). Since TRAN-54 the rate is `TransportConfig::server_tick_hz` and
  `IO_DRAIN_HZ` and that test are gone.
- **The cap warns (review F2).** When `MAX_IO_SLOTS` cuts a thread's inbox, `bind` logs one
  warning naming the connections a thread was asked to hold and how many fit: 232 at the default
  `net.recv_datagrams_per_s`, 464 sending once a frame at 1,000 fps.
- **Tests.**
  - Unit (`server_io.rs`):
    - `io_slots_scale_with_the_connections_a_thread_serves`: the values above, the floor, the
      cap, and that the flood budgets are the 960-slot inbox's; prints the memory per thread.
    - `a_hundred_and_fifty_clients_at_the_bound_never_fill_an_inbox`: 120 drains on the default
      configuration with 0 inbox and 0 source drops for 150 clients at 1,000 a second on one
      thread, 100 (twice an even share) on a thread of three, 150 at 2,000 a second on one
      thread, 50 at 2,000 on a thread of three, and 150 at 1,000 behind a distributed flood
      that fills the unconfirmed share each drain; the old 960-slot inbox drops 1,590 of one
      such drain.
    - `a_default_server_queues_a_drain_from_150_clients_at_the_bound`: real loopback sockets,
      `ServerUdpIo::bind` with the default configuration (3 threads of 2,004 slots on the
      4-core test host), 150 confirmed clients send 17 datagrams each, one round at a time:
      2,550 queued, 0 drops at every stage.
  - ACHT-04's batched UDP bench (`euc_anticheat/tests/bench.rs`, `bench_server_tick_150_udp`)
    reports, per kind of tick, the drops at each stage (the OS receive buffer, per-source
    burst, unconfirmed-IP bucket, unconfirmed share, inbox full, AEAD or parse reject), the
    settles that ran out at 50 ms, the IO slots a thread and the receive buffer the OS kept.
  - `euc_netcode` (`tests/plugins.rs`): `every_tick_rate_choice_drains_the_io_inboxes_often_enough`.
  - `bench_full_inbox_150_udp` (`euc_transport/tests/bench.rs`, review F6): the endpoint's
    poll and flush a tick with one IO thread and 150 connected clients each sending 33 input
    datagrams a 60 Hz tick (4,950 opened a tick). Three release runs on the quiet host
    (headers in `ci-logs/tran19-bench/f5/full-*.log`): median 2.73 to 2.77 ms, p99 4.37 to
    4.81 ms, worst 5.53 to 6.22 ms, against the 12 ms P6 server tick; every datagram reached
    the endpoint, with 0 drops at every stage. It does not gate TRAN-19; if a game's tick has no
    room for it, the knob is `net.recv_datagrams_per_s` (a separate ruling).
  - Mutations (review F1), each caught by the named test (`ci-logs/tran19-mutations-*.log`,
    on the head tree, restored clean):
    - `limits` from the full inbox, so the flood budgets scale;
    - `io_slots` without the unconfirmed share;
    - the connections not divided by the thread count;
    - the upper clamp removed;
    - the lower clamp removed;
    - `IO_DRAIN_HZ` at 120;
    - the cap's warning one connection early;

    all caught by `io_slots_scale_with_the_connections_a_thread_serves`;
    - `bind` with `IO_SLOTS` instead of `io_slots`;
    - `SocketInfo::io_slots` reported as 0;

    both caught by `a_default_server_queues_a_drain_from_150_clients_at_the_bound`;
    - a 30 Hz `netcode.tick_hz` choice, caught by
      `every_tick_rate_choice_drains_the_io_inboxes_often_enough`.
- **Bench (TRAN-18 review item).** 10 release runs of `bench_server_tick_150_udp` on a quiet
  4-core host (the other threads held their runs), one IO thread of 5,404 slots; each run has
  500 ticks of each kind, so each line has 10 runs. Logs: `ci-logs/tran19-bench/` in the
  project files. `b1` to `b5` and the two `cmp-mine` runs also count the OS receive buffer's
  drops: Linux's UDP `RcvbufErrors` from `/proc/net/snmp`, which is machine-wide and so valid
  only on a quiet host. Those 14 logs have no host header; the facts below were recorded after
  the fact, on the session's container after it restarted, so they describe the machine as it
  was then, not proven for the runs: Intel Xeon @ 2.10 GHz, 4 cores, kernel 6.18.44,
  `net.core.rmem_max` 4,194,304. The reruns for review F5 carry a header (below).
  - **The IO thread never dropped an honest datagram.** 0 inbox drops in every run; the
    per-source, per-IP and share drops all fell on flood kinds only.
  - **Cost.** The flood adds 0.155 to 0.177 ms a tick (1.29 to 1.47% of the 12 ms tick, gate
    2%), the rotating flooder 0.060 to 0.074 ms, the distributed one 0.066 to 0.083 ms. Run back
    to back with main's build on the same host, main measured the same (0.165 to 0.168, 0.069 to
    0.072, 0.074 to 0.076 ms), so TRAN-18's 0.044 ms was the other host, not this change.
  - **The loss reproduces, and it is the OS buffer.** 5 of 10 runs (`run2`, `run4`, `b2`, `b3`,
    `b5`) lost one tick's inputs from all 8 honest clients (8 of 4,000) in one rotating or
    distributed tick; clean and flooded ticks never lost one. Each loss in the runs with the OS
    counter came with OS receive-buffer drops in that kind of tick (`b2` distributed 1,528, `b3`
    rotating 286, `b5` rotating 2,751) and a settle that ran out at 50 ms; kinds with no OS
    drops lost nothing, and one kind had OS drops and no loss (`b3` distributed, 101). `run2`
    and `run4` had no counter, so their attribution is by analogy. The bench sends its 8,192-datagram flood from 255 or 256
    sockets faster than one IO thread reads (about 1.5 µs a datagram), the kernel buffer fills,
    and the honest datagrams behind it go with it. It is not an IO-thread shortfall, so the
    inbox sizing cannot fix it; main's build lost the same way in the comparison (16 and 8 in
    one run). See the Resolution (delegated review) above and TRAN-27.
  - **Reruns with host headers (review F5).** 5 more release runs on the quiet host, each log
    headed with commit and tree, CPU (Intel Xeon @ 2.10 GHz, 4 cores), rustc 1.99.0, kernel
    6.18.44, `rmem_max` 4,194,304 and `rmem_default` 212,992, and the load; the bench prints the
    receive buffer the OS kept, 4,096 KB (`ci-logs/tran19-bench/f5/acht-*.log`). The code is
    the head's; only docs changed after. 0 inbox drops in all 5. The flood adds 0.140 to 0.160
    ms (1.16 to 1.33%), the rotating flooder 0.051 to 0.069 ms, the distributed one 0.054 to
    0.073 ms. 4 of 5 runs lost honest inputs, 8 a tick, in 6 ticks: rotating in `acht-2` to
    `acht-5` (16 in `acht-5`) and distributed in `acht-4`. Every kind that lost had OS
    receive-buffer drops in it (53 to 3,585) and a settle that ran out; `acht-1`'s flooded
    ticks had 426 OS drops and no loss.
- **Settings.** `net.io_threads`'s help states the new sizing, and `net.max_connections`'s says
  it sizes the IO threads' memory at bind; no setting is added.
- **Done when.** Its commands pass on the head (`cargo test -p euc_transport`, `xtask ci`). The
  WP's Resolution said a loss reproduced on quiet hardware blocks TRAN-19; it reproduced, and the
  delegated review's Resolution above moves it to TRAN-27. The Open Resolution stays as written;
  TRAN-19 stays at `review` until a person marks it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A4, with the security sign-off (delegated) for `euc_anticheat/tests/bench.rs` (report-only, an ignored bench); record `reviews/done-sweep/TRAN-19.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### TRAN-20 Find the malformed packet every honest connection counts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** An investigation. In the `cross_continent` soaks (`euc_gameplay_net`'s
`tests/anticheat.rs`, 8 bots), every honest connection's `malformed_packets` counter grows by
one at about server tick 488, eight seconds in, and never again. Anti-cheat files it as an
`Info` event, code 9 (ACHT-10, M5): `ci-logs/acht10-two-minute.log` and
`ci-logs/netc22-soaks.log` show it. Find which datagram it is and why an honest client's
connection counts it: the conditioner, a stale handshake datagram, a keep-alive or probe, or a
fault in the endpoint's accounting.

**Scope.**
- Name the datagram and the branch in `endpoint.rs` that counts it.
- If it is a fault, fix it here when the fix is small, or file the fix. If it is expected, say
  what an honest connection can count and how often.
- No change to the handshake, AEAD, keys, replay window or packet formats without a plan and a
  person's review (module rule 3).

**Tests.** A test that reproduces the count on one loopback connection with the soak's link,
and asserts the cause.

**Done when.** The result is written here and in ACHT-10's Built note, and ACHT-07 has it
before code 9 (`MALFORMED_PACKETS`) is used as evidence. `cargo test -p euc_transport`;
`cargo run -p xtask -- ci`.

**Review.** Filed by the ACHT-10 PR review (N1, 2026-11-13).

**Built.** The malformed packet every honest connection counted on `cross_continent` at about tick 488 was an upstream duplicate: the profile duplicates 0.1% of upstream datagrams, the copy fails the replay window in `Endpoint::on_connection_packet`'s `screen` branch, and that branch counted it as malformed as well as replayed. A sequence the window has already seen now counts in `replays_rejected` only. An honest connection can count replays (about one per 16 s on `cross_continent` at 60 datagrams a second) and no malformed packet. Test: `tests/transport.rs` `a_duplicated_datagram_is_a_replay_and_not_malformed`, on one loopback connection with the soak's link, and with upstream duplication off there is no replay. ACHT-07 can use code 9 (`MALFORMED_PACKETS`) as evidence once this lands.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row TRAN-20; MARK WITH FILING; the security person check (#626 K2) given in the ruling; F1, the result recorded in ACHT-10's Built note, made in the same change; record `reviews/done-sweep/TRAN-20.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TRAN-21 The round trip recovers after a step up in latency

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** Found by MCP-10's networked sessions (2026-11-13). A connection whose round trip
rises in one step past the loss limit (`rto + 2 × net.min_rto_ms`, about 170 ms on a 70 ms
link) never recovers its estimate: every packet is declared lost before its ack arrives, a late
ack of a packet already declared lost gives no RTT sample (`Connection::on_ack` returns on
`!rec.live`), so `srtt` and the limit stay where they were. From then on `loss_ratio` reads
100%, every reliable message is sent again although it arrived, and the congestion and
bandwidth estimates run on a false signal, for as long as the connection lives. A route change
mid-match does this. Repro: `netsim_open` with `{"clients": 2, "link": {"latency_ms": 20,
"jitter_ms": 0}}`, step 240, `netsim_link_set` client 1 to `{"latency_ms": 150}`, step 600:
`netsim_stats` shows `rtt_ms` still 70 and `loss_pct` 100 for client 1.

Take the sample from a late ack (the packet was not lost, so the loss verdict was spurious:
count it as such and undo what it can), or back the limit off while consecutive packets time
out, as an RTO does, so one ack gets through and the estimate follows.

**Tests.** The repro above at the transport level: after a step from 40 ms to 300 ms round trip
the estimate reaches the new round trip within a bounded time, reported loss returns under the
link's own, and no reliable message is re-sent after its ack arrived; a step down still
converges; a real 100% loss still times the connection out.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** The P3b to P4 gate depends on this WP (delegated review, 2026-11-13): a link that
steps up reads as 100% loss for good, and the false round trip also feeds lag compensation and
the visibility margins.

**Found while building REPL-10 (2026-11-14).** The same bug holds from the first packet: before
any sample `rto` is 200 ms, so the loss limit is 266 ms, and on a link whose round trip is above
it (about 115 to 133 ms each way with the peer's ack delay) no ack is ever taken. Replication's
`Hello` is then never acked, and the client gets no snapshots. NETC-27's test at 160 ms each way
passed only because of it (below). Plan and ruling: `reviews/tran21-plan.md`,
`reviews/tran21-plan-review.md` (GO with conditions C1 to C14).

**Built.** R1 and R2 of the ruling in `connection.rs` and `stats.rs`, as the spec's Channels and
reliability Resolution says:

- `scan_losses` marks a non-probe record `lost` with its loss-window bucket (`Window::bucket`)
  and keeps it live with its units; unreliable messages get `Lost` then, as before. A probe is
  ended at the verdict (C2). A lost record is skipped by later scans (C1).
- `on_ack` of a `lost` record settles its units (each unit once: `u.acked` is checked, so an
  original acked late and its resend settle it once), counts `TransportStats::spurious_losses`,
  and takes the verdict back with `Window::take_back(now, bucket, 1)`, which subtracts only from
  that bucket and only while it is in the window (C5). Path MTU discovery keeps the verdict: a
  late non-probe ack does not call `pmtu.on_ack`. A sample is taken only from a packet's newest
  ack and only if `at - sent_at <= timeout_us` (C3).
- The ring's reuse of a `lost` record ends it silently (C1); its late ack is then ignored. So
  does a path MTU probe due in its slot: `send_probe` holds back only for a live record that is
  neither acked nor lost (review F1; main held back for any live unacked record, and under R1 a
  lost record stays live).
- `MAX_SUPPORTED_RTT_US` = 800 ms (C6). `Endpoint::run_timeouts` ends a connection with
  `Timeout` when congestion control's least round trip has stayed above it for `timeout_us`
  (C7). **Deviation from C7's wording:** the bound is judged on the least round trip, not on
  `srtt`. At exactly 400 ms each way `srtt` reads 804 to 808 ms (the 4 ms polls and the peer's
  tick), so an `srtt` rule ended the connection C8 says must hold; `min_rtt` reads 800. The review
  accepted it (deviation 1), with the tests moved off the bound (F2).
- `test-faults` feature: `faults::set_late_ack_off(bool)`, thread-local, restores the old
  verdict (a lost record is ended and its units cleared) for pin proofs. Replication's tests
  enable it as a dev-dependency feature; no build a game ships has it.

Tests (`tests/late_acks.rs`, and six unit tests in `endpoint.rs`):

| Test | Result |
|---|---|
| `a_long_route_from_the_start_is_acked` (150 ms each way) | srtt 304 ms; 4 spurious, loss 0; each event delivered exactly once; resends after warm-up at most 10% of events sent |
| `before_tran_21_a_long_route_is_never_acked` (switch on) | 0 packets acked, as on main |
| `the_round_trip_follows_a_step_up` (20 → 150 ms each way, 5% loss) | within 10% of 300 ms after 416 ms; loss window 0.040 |
| `the_round_trip_follows_a_step_down` (150 → 20 ms) | within 10% of 40 ms after 432 ms |
| `total_loss_still_times_out` | `Timeout` 10.0 to 10.5 s after the loss starts |
| `past_the_supported_round_trip_the_connection_times_out` (600 ms each way) | `Timeout` 10,864 ms after connecting |
| `within_the_supported_round_trip_the_connection_holds` (390 ms each way, no jitter) | up for 20 s; no spurious loss after warm-up; srtt 782 ms; `min_rtt` 782 |
| `just_past_the_supported_round_trip_the_connection_times_out` (420 ms each way, no jitter) | `Timeout` 10,656 ms after connecting |
| unit: the supported round trip is judged on the least round trip (samples by hand: 790 ms every fifth, 900 ms otherwise, `srtt` above 800, holds for 25 s; 900 ms always, ends 10 s after the handshake's sample leaves the 10 s window); a probe takes the slot of a lost record; a probe declared lost is ended and its late ack ignored; late ack settles units, not messages; unit acked late and through its resend settles once; a late ack only in the ack bits gives no sample; an ack older than the timeout gives no sample; a spurious loss is taken back only from its own bucket; a lost record ends silently when the ring wraps | pass |
| `euc_replication` `tests/long_route.rs` (150 ms each way, σ 8 ms, 2% loss, 200 entities, both modes) | first snapshot 53 (delta) and 37 (full state) ticks after connecting; srtt 313 and 312 ms; 0 spurious after a 3 s warm-up |

**Deviations to rule on.**

- *Resends before the ack.* At 300 ms a few units are resent before their ack arrives (15 in 5 s
  in the first run). The RTO (`srtt + 4 × rttvar`) has no allowance for the peer's ack delay (up to
  one tick); this is main's behaviour at any round trip. The test bounds it at 10% of sends and
  checks every event is delivered once.
- *Spurious losses in the first round trip.* On a long route the first round trip's packets
  are declared lost before the first sample and taken back (2 to 4 a connection). C8 and C11 ask
  for 0 after warm-up, which holds; the count over the whole run is not 0. Seeding the estimate
  from the handshake (TRAN-24) would remove them.
- *Session churn.* `long_route.rs` changes ten entities a tick: a quiet delta session sends about
  94 packets in 10 s, where one spurious loss from two consecutive lost acks at 2% is over 0.1%.

**C11, NETC-27's fixture.** `a_shot_at_a_long_round_trip_is_confirmed_not_expired` (`euc_netcode`
`tests/prediction.rs`) now derives its link: one way is `(ring + 3 − LEAD) × tick`, 216.7 ms with
the default 16-tick window and the test's 6-tick lead. It asserts a lead of at least `ring + 2`
(19 measured), the server's `srtt` within 10% of the round trip (440 and 445 ms on 433), and no
spurious loss after a 100-tick warm-up (2 each in warm-up). At its old 160 ms the lead was 16,
equal to the window, once the estimate was right; the test held only because the estimate never
followed the route. The stale doc comment ("320 ms", "21-tick") is gone.

**C10, the pins.** Class A did not move: the bandwidth goldens, the full-state digest
(`0x5698_1fa0_6e7b_8098`), the replay golden, every clean-link pin, the determinism run. Class B
moved, each with `spurious_losses` > 0 in the run:

| Pin | Before | After | Spurious losses |
|---|---|---|---|
| `deltas.rs` `PINNED[0]` (delta, seed 21) | `0xee00_edb5_49a3_6834` | `0x5841_ff42_7f62_819d` | 18 |
| `deltas.rs` `PINNED[2]` (delta, seed 7) | `0x5d32_f2bc_a724_82bb` | `0x3944_e9a6_be87_9a21` | 20 |
| `deltas.rs` `RULE_OFF[2]` (REPL-33 rule off, seed 7) | `0x3d26_6de6_a175_ecb6` | `0xdc74_7dd7_db5e_5ee6` | 18 |
| `deltas_by_value_send_the_pinned_payloads_too` | `PINNED[0]`, `PINNED[2]` | the new `PINNED[0]`, `PINNED[2]` | as above |

`RULE_OFF[0]` (seed 21 with the rule off) did not move. Proof:
`with_late_acks_ignored_the_payloads_are_as_before_tran_21` turns the switch on and reproduces
every old value: `BEFORE_TRAN_21` (the old `PINNED`), `BEFORE_REPL_33` with REPL-33's rule off,
and the by-value runs. REPL-33's R5 and R6 mutations were rerun on the new pins: each is caught by `every_payload_sent_is_pinned`, `deltas_by_value_send_the_pinned_payloads_too` and the new proof (`ci-logs/tran21-repl33-r5r6.log`).
The digests move through the reliable units on `events` that late acks settle (REPL-33's
delivered point, fewer `events` resends) and through the new round-trip samples (the resend
timeout and the available bandwidth). Snapshots are unreliable and keep `Lost`, so REPL-32's
unsettled path runs as before: unsettled records 106 → 107 (seed 21) and 101 → 100 (seed 7).
`unsettled_records_are_a_small_share` still holds; its runs now report 24 to 46 spurious losses
a session, at 0% loss as well, from the link's reordering (5%) and jitter (σ 8 ms) past the
packet threshold. Log: `ci-logs/tran21-pins.log`.

**C12, re-runs.** `deltas.rs` `late_loss_notice_converges` (150 ms each way, 15% loss), the
server's two connections at the end: before, 110 and 111 packets acked, 212 declared lost each,
loss 0.656 and 0.654; after, 226 and 225 acked, 45 and 35 declared lost (14 and 9 spurious), loss
0.120 and 0.103. `euc_engine_mcp` `tests/netsim.rs` (its busy session steps a client to 120 ms
each way at 8% loss) passes unchanged, its replay hashes equal on every side. MCP-10's figures
through the engine tools (`netsim_stats` after 600 ticks; the tools' `rtt_ms` reads about 30 ms
over the path at any latency, 70 on a 20 ms link): the filing's repro, 20 → 150 ms each way,
client 1 `rtt_ms` 334 and `loss_pct` 0 (was 70 and 100); 40 → 120 ms, 271 and 0; 150 ms from
the start, both clients 335 and 0.

**C9, mutations** (`ci-logs/tran21-mutations.log`, each applied alone):

| Mutation | Caught by |
|---|---|
| P1 a verdict ends the record, as before (R1 off) | 15 tests, among them `a_long_route_from_the_start_is_acked`, the long-route session in both modes, NETC-27's test and the pins |
| P2 a late ack gives no sample | `a_long_route_from_the_start_is_acked`, the step-up and supported-round-trip tests, the long-route sessions, NETC-27's test, a unit test |
| P3 a late ack does not settle its units | four unit tests |
| P4 the verdict is not taken back (R2 off) | `a_late_ack_settles_its_units_and_not_its_messages` |
| P5 spurious losses are not counted | `a_long_route_from_the_start_is_acked` and three unit tests |
| C1 ring wrap: the guard off | `a_lost_record_ends_silently_when_the_ring_wraps_and_its_late_ack_is_ignored` |
| C1 scan guard: a lost record scanned again | survives, equivalent: `scan_from` only grows and passes a record in the step that marks it lost, so no later scan reaches it. The guard stays as a defence. |
| C2 a lost probe stays live | `a_probe_declared_lost_is_ended_and_its_late_ack_ignored` (added after it survived the first run) |
| C3 no age bound on a sample | `an_ack_older_than_the_timeout_settles_and_gives_no_sample` |
| a unit acked through its resend settles again (`u.acked` skip off) | `a_unit_acked_late_and_through_its_resend_settles_once` |
| C5 taken back from the current bucket | `a_spurious_loss_is_taken_back_only_from_its_own_bucket` |
| C5 taken back from a bucket out of the window | the same |
| C7 the bound never ends a connection | `past_the_supported_round_trip_the_connection_times_out` |
| C7 the bound judged on `srtt` | `the_supported_round_trip_is_judged_on_the_least_round_trip` |
| F1 a lost record holds back a probe in its slot | `a_probe_takes_the_slot_of_a_lost_record` |

**NETC-25.** Its soak figures stand provisionally until one re-run of the soak on `main` after
this merge (plan ruling, addendum).

**C14, NETC-27.** TRAN-21 explains the failure of NETC-27's test on REPL-10's branch (no sample,
so `Hello` is never acked and the join never starts: `compared: 0`, every counter 0) and why the
test's lead assertion held on main (the lead was inflated by a 100% loss reading). It does not
explain the build-dependent result on main: the scene is deterministic, so a threshold cannot
make one binary fail and another pass. The stale-artefact hypothesis now fits better, and
NETC-27 stays open under the ruling's conditions (its build spec).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-21 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-22 Bitwise deltas from two encodings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** `#[derive(NetCodec)]` gains a delta that works on two encodings directly: it compares
and copies bit ranges, with no decode and no second quantisation. Replication's registry uses it
when a type's sent fields are all fixed-width and every ranged float passes a compile-time bound
that proves `quantize(dequantize(q)) == q`; every other type keeps today's path. It is on the
P3b → P4 gate. Filed by the REPL-09 bench ruling (2026-11-13): the replay recorder's mean meets
its 0.1 ms target on the build machine and is marginal on a second one, and this is the fix for
margin.

**The profile** (`bench_replay_append` at `866c521c`, callgrind and section timers). About 70% of
the recorder's tick is `write_delta_body`, and inside it the registry's `delta_encode`, which
decodes the base and the target from their encodings and then `encode_delta` quantises both
again: for a pawn's eight ranged floats, 16 `dequantize_f32` and 16 to 24 `quantize_f32` calls,
each an `f64` divide, per pawn per tick. The two history walks are about 20% and the sort and
the message writes 15%. The live send path pays the same codec cost for every delta it writes.
REPL-09's follow-up took what could be had without a codec change (one quantisation per changed
field, one merge walk, no library call to round), about 6%.

**Scope.**
- A derived method on `NetCodec`, or a trait beside it, and a constant that says whether the
  type has it. The derive refuses nothing new: a type that does not qualify keeps the value path.
- The bound for a ranged float, checked at compile time from `min`, `max` and `bits`, with its
  proof in the doc comment.
- `euc_replication`'s registry picks the bitwise path per component.
- No wire change, no codec plan or schema hash change, no golden change.

**Tests.** A property test that the bitwise path and the value path give identical bytes for
every derived type in the workspace's test registries and for generated types at the bound's
edge; a ranged float just past the bound keeps the value path; replication's delta round-trip
property and both replay goldens unchanged.

**Done when.** `cargo test -p euc_transport -p euc_replication`; `cargo run -p xtask -- ci`;
`bench_replay_append`'s mean at or under 0.06 ms on the build machine and on the dashboard
thread's machine; the live send path's cost before and after (`bench_repl_16x60`) reported.

**Review.** A plan ruling before code, as a transport change. Both paths give identical bytes
for every type that takes the bitwise one.

**Built (review; Done when not met).** On the plan ruled in `reviews/tran22-plan-review.md`
(GO with C1 to C11).

- **The derive.** `#[derive(NetCodec)]` writes `encode_delta_bits(base, target, w)` and sets the
  hidden `NetCodec::DELTA_BITS` when every sent field qualifies: a keyed integer, a keyed float
  within the bound, or an unkeyed field whose type is one fixed-width word (the hidden
  `NetCodec::WORD`: `bool`, `u8` to `u64`, `i8`, `i16` and derived fieldless enums; never `f32`,
  the varint `i32` and `i64`, `Vec3`, a nested struct or a hand-written impl). It reads every
  field of the base, then every field of the target, with `decode`'s checks, and writes nothing
  before both pass. For every pair of bit strings it writes what the value path writes or fails
  with the same error, and it does no float work. `DELTA_BITS_WHY` names the first field that
  prevents it; `euc_transport::assert_delta_bits!(T, ..)` makes that a compile error.
- **The bound.** A ranged float qualifies when `max(M, 2^-126) × steps <= 2^21 × range`
  (`euc_transport_attrs::float_delta_bits`, with its proof in the doc comment). It admits at
  most 22 bits.
- **Replication.** `delta_encode::<T>` dispatches on the constant; `RegisteredComponent` records
  it as `delta_bits`. With feature `test-faults`, `value_deltas::force(true)` sends every delta
  by value, for the whole-send-path comparison.
- **Which take it** (`euc_gameplay_net/tests/delta_bits.rs`, a tested list): `NetPawn`,
  `NetAimStance`, `NetLoadout`, `NetProjectile` and `SpawnKey` do; `NetPawnMotion`,
  `NetPawnRig`, `NetMovementParams`, `NetWeaponBinding`, `NetWeaponSeed`, `NetWeapon` (its
  `fired: i64`), `NetProjectileSpec` and `NetSightBlocker` do not. `NetPawn`, `NetAimStance` and
  `NetProjectile` assert it.
- **No wire, `NET_PLAN`, schema hash, pin or golden change.** Every payload digest, bandwidth
  golden and replay golden passes unchanged, and they pass again with every delta forced by
  value (`deltas_by_value_send_the_pinned_payloads_too`, `deltas_by_value_record_the_same_file`,
  `bench_replay_fixture_is_the_same_by_value`).

**Tests.** `euc_transport/tests/delta_bits.rs`: both paths write the same bits or fail alike over
random bit strings for every derived test type and generated types at the bound's edge; an
encoding `decode` refuses is refused before any write; the bound decides each edge; a type that
does not qualify says which field and why. `euc_transport_attrs`: the bound's margin and floor.
`euc_gameplay_net/tests/delta_bits.rs`: the same comparison on `NetPawn`, `NetAimStance`,
`NetProjectile`, `NetLoadout` and `SpawnKey`. C6's random history harness in `gather.rs` writes
no deltas, so whole sends stand in for it: two pinned live sessions with loss, spawns,
despawns, ownership and oversize entities, the recorder's seeded session and the bench fixture,
whose digests and `replay.txt` predate TRAN-22 and pass unchanged on the bitwise path and again
with every delta forced by value. Mutations, each caught by a named test:
`ci-logs/tran22-mutations.log` (M1 to M12, M4b, M10b). The tests ran on both machines
(`ci-logs/tran22-tests-second-machine.log` for the second).

**The build measured.** The benches, the profile and the mutations ran on the change applied to
`6a280e64` (tree `3c287cf1`, `patches/tran22-on-6a280e6.patch`), then rebased unchanged onto
`91566f02`; the CI log is at the PR head.

**Measured: the Done when is not met.** `bench_replay_append`, mean ms a tick, three runs before
(main `6a280e64`) and three after (tree `3c287cf1`), each with the mean taking each tick at its least of three
runs in brackets:

| Machine | Before | After |
|---|---|---|
| Build machine (4 cores) | 0.079 (0.071), stopped at "the writer fell behind", 0.079 (0.062) | 0.054 (0.049), 0.057 (0.051), 0.062 (0.051) |
| Dashboard thread's machine (4 cores, shared VM) | 0.098 (0.088), 0.093 (0.088), stopped at "the writer fell behind" | 0.097 (0.061), 0.114 (0.060), 0.078 (0.062) |

0.06 ms is reached in two of three runs on the build machine and in none on the second, whose
plain mean is dominated by noise (single-run worst ticks up to 1.9 ms); the least-of-three mean
fell from about 0.088 to 0.061 there. On the second machine after-run 2 failed REPL-09's own
gate (`the mean append is 0.1144 ms`, `bench.rs:737`); no before-run failed it there (one stopped
at "the writer fell behind", the other two passed at 0.098 and 0.093). The least-of-three mean is
report-only and is not a gate.

**The hosts (found after merge, 2026-11-14).** The dashboard thread's machine is a cloud
container whose host can change at a restart, so it is not one machine. The runs above were on
a 4-core Intel Xeon @ 2.10 GHz host (model line read at 15:39 UTC, 2026-11-13). Rerun back to
back on the 4-core Intel Xeon @ 2.30 GHz host it later moved to: before (`6a280e64`) 0.0662,
0.0660, 0.0731 ms (least of three 0.063); after (merged `c1e858fb`) 0.0463, 0.0464, 0.0460 ms
(least of three 0.044). So REPL-09's 0.1 ms mean was missed on a 2.10 GHz host (0.1144 ms,
after-run 2, tree `3c287cf1`) and met on a 2.30 GHz host (`c1e858fb`); the cut is about 30% on
both. The Done when stays not met until TRAN-23's ruling says how a host's figure is judged.
Raw: `dashboard/capture/raw-p3b/TRAN-22/bench.txt`. The live send path did not move measurably:
`bench_repl_16x60` server mean 0.81, 0.78, 0.81 ms before and 0.77, 0.82, 0.83 after on the build
machine; unbudgeted 0.80, 0.79, 0.83 and 0.78, 0.86, 0.79. Logs:
`ci-logs/tran22-bench-build-machine.log`, `ci-logs/tran22-bench-second-machine.log`.

**The profile, reconciled** (callgrind at trees `6a280e64` and `3c287cf1`; inclusive listings
`ci-logs/tran22-callgrind-before-inclusive.txt` and `-after-inclusive.txt`, beside the top 60 by
self cost in `ci-logs/tran22-callgrind-before.txt` and `-after.txt`; the raw outputs are
`ci-logs/tran22-callgrind-before.out.gz` and `-after.out.gz`).
The bench times only the recorder's append, `Recorder::tick`. Its inclusive cost fell from 81.7M
to 66.3M instructions (19%): `write_delta_body` 53.4M to 38.0M (65% of the tick before, close to
the filing's "about 70%") and `delta_encode::<Motion>` 32.0M to 19.5M. Time fell more than
instructions, about 28% on the build machine, because the removed work was `f64` divides, one
instruction each at many cycles. A first report of this WP quoted the whole binary instead
(2,196M to 2,181M): that was the wrong measure for this bench. Most of the binary is
`ReplicationServer::send` (60%), and gather's encode of world values (43% of the binary) is in
it; the bench does not time either. What remains in the timed tick: `Motion::encode_delta_bits`
18.8M over 12,750 calls (about 1,480 instructions a call, field-by-field bit reads and writes;
a first report divided by `write_delta_body`'s 19,442 calls instead),
`write_snapshot` 6.5M, history `value_at` 6.4M, the plan sort 4.5M. TRAN-23 takes it.

**Correction (TRAN-23's ruling, 2026-11-19).** Under valgrind the bench stops at "the writer
fell behind": `Recorder::tick` ran 1,920 times, but `Motion::encode_delta_bits` only 12,750
(150 pawns × 85 delta ticks). So these profiles cover about 86 working ticks, all inside the
bench's untimed 120-tick warm-up, and the other calls returned early. The shares inside a
working tick hold. The totals compare between the two trees only because both stopped at the
same tick, and they are not the timed ticks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TRAN-22 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TRAN-23 The recorder's append within its mean on both machines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-22 | done |

**Goal.** `bench_replay_append`'s mean at or under REPL-09's 0.1 ms on the build machine and on
the dashboard thread's machine. Filed by TRAN-22's review: TRAN-22 took the recorder's tick from
81.7M to 66.3M instructions and its mean to 0.054 to 0.062 ms on the build machine, but 0.078 to
0.114 ms on the second. On the P3b → P4 gate.

**Found after TRAN-22 merged: the second machine changed hosts.** The dashboard thread's runs
were on a 4-core Intel Xeon @ 2.10 GHz host, where after-run 2 failed the gate at 0.1144 ms
(tree `3c287cf1`). Its container later moved to a 4-core Intel Xeon @ 2.30 GHz host, where
before (`6a280e64`) measured 0.0662, 0.0660, 0.0731 ms and after (`c1e858fb`) 0.0463, 0.0464,
0.0460 ms: the mean is met there before and after. REPL-09's figures on that machine
(`866c521c`, `fa5b9cfd`) were on the 2.10 GHz host. The build machine's TRAN-22 runs recorded no
model line; it read Intel Xeon @ 2.10 GHz, 4 cores, on 2026-11-14. Raw:
`dashboard/capture/raw-p3b/TRAN-22/bench.txt` and `REPL-09/bench.txt`, `bench-after.txt`.

**Scope.** The timed tick's remaining cost (TRAN-22's Built note): `encode_delta_bits` at about
1,480 instructions a call, field by field. Copy unchanged bit runs a word at a time, and cut the
per-call overhead around it (the erased call, the reader and writer set-up). Keep TRAN-22's total
equivalence and its property test. The callgrind output is in
`ci-logs/tran22-callgrind-after-inclusive.txt`.

**Re-scoped by the plan ruling** (`reviews/tran23-plan-review.md`, delegated review,
2026-11-19, section 8 and T25). The failure that opened this WP was contention on a shared host,
not code speed: main meets the 0.1 ms mean on a quiet 2.10 GHz host with no code change. So
TRAN-23 closes on the measurement criterion alone. The word-at-a-time delta encoder (step 2) is
approved as a design and moves to TRAN-28, at P4 and off the P3b → P4 gate. The recorder's
remaining shared costs, `history.value_at` and `order_plan` (step 3), are on the live send path
and move to REPL-35. No TRAN-23 change touches engine code.

**The measurement question, for a ruling with data.** Run a fixed pure-CPU calibration loop
beside the bench on both machines and report its spread, so the ruling knows how much of the
second machine's 0.078 to 0.114 ms is the machine. The ruling decides which runs and machines
are valid; it does not choose the statistic. Every bench log that backs a budget claim records in
its header the CPU model line, the core count and the calibration loop's result, run just before
the bench (`euc_verify_harness::bench::host_header`, added in REPL-33); a figure without that
header is not evidence for a budget. Before the ruling, the plan brings what the specs already
say about reference hardware for CPU budgets (the performance and verification module specs,
the perf gate's baselines, TRAN-11's reference-VM run) with the calibration data from both
hosts; the ruling sets how a cloud host's figure is judged against it (by scaling with the
calibration loop, or by margin). Until then the gate statistic and the 0.1 ms target stand. The gate statistic is the plain mean; the
least-of-three mean is report-only and is not a gate.

**Done when.** `cargo test -p euc_transport -p euc_replication`; `cargo run -p xtask -- ci`;
`bench_replay_append`'s mean at or under REPL-09's 0.1 ms on the build machine and on the
dashboard thread's machine, on runs the measurement ruling accepts.

**From REPL-33 (N6).** Replication now ends a connection whose reliable sends make no progress
for 10 s (`DisconnectReason::Timeout`, REPL-33's stall rule, armed per message in
`euc_replication`). A generic reliable-stall disconnect in transport itself, so every reliable
user gets it, is a candidate for this module; it is not in TRAN-23's Done when.

**Review.** A plan ruling before code, as a transport change. Ruling:
`reviews/tran23-plan-review.md` (delegated review, 2026-11-19), approved with conditions T1 to T26.

**Resolution (delegated review, 2026-11-19): how a cloud host's figure is judged** (T5, confirmed
by the ruling's section 8). Until the dedicated-server reference VM has samples, a cloud host's
figure is judged by margin, never by scaling:
- **A pass.** A run with the host header passes when its plain mean is at most 0.1 ms and the
  bench's hard-limit assert holds. Noise only adds time, so a noisy pass still counts.
- **A valid run** has all three of: the calibration median at most 1.05 times its fastest; steal
  at most 1% over the run, where it can be read; and the plain mean at most 1.25 times the
  least-of-three mean.
- **A fail.** A valid run over 0.1 ms fails. A run over 0.1 ms that is not valid is inconclusive:
  never a pass, and rerun later.
- **The count.** A machine meets the Done when with the first three runs of one session that are
  not inconclusive, all passing. Every run made is reported. A valid fail anywhere in that
  session fails it. A host that gives only inconclusive runs over three sessions is reported for
  a measurement ruling; it neither satisfies nor blocks.
- **Scaling by the calibration loop is rejected:** the loop has no memory traffic, so its ratio
  does not carry across microarchitectures, and it runs before the bench, so it misses
  contention during it. Instruction counts track code changes and regressions; they are not a
  budget.
- **The two machines** (ruling 3). "The build machine and the dashboard thread's machine" is
  read as two different cloud containers of at least 4 cores, each with three runs judged as
  above and each run's host fields (CPU family, model and stepping, load average, steal, commit
  and tree, plain and least-of-three mean). Neither is reference hardware. The reference-VM
  measurement stays a person check in TRAN-11 and the perf gate's runner class, outside this WP.
- **Single-run outliers** (ruling 4) are reported, not judged. The hard limit is judged, as
  REPL-09 decided, on each tick's least over three runs: a least-of-three worst over 0.3 ms
  fails.
- **The bar does not change** (T4): REPL-09's 0.1 ms target and 0.3 ms hard limit, the plain
  mean as the gate statistic, the bench's asserts, `verify/gates` and `verify/baselines`.

**Built (measurement only, no code change).** `bench_replay_append` at main `01a1485b` (tree
`90732404`, clean, `--release`, rustc 1.99.0), three runs each with its host header, load
average and steal, run by `tools/tran23/tran23-runs.sh` in the shared folder. Plain mean ms a
tick, with the least-of-three mean, the ratio, steal and the least-of-three worst tick:

| Host | Run 1 | Run 2 | Run 3 | Verdict |
|---|---|---|---|---|
| A: build machine, boot id `b0291887`, Xeon @ 2.10 GHz family 6 model 207 stepping 2, 4 cores | 0.0549 (0.0508, 1.08, 0.35%, 0.070) | 0.0550 (0.0511, 1.08, 0.51%, 0.072) | 0.0598 (0.0514, 1.16, 0.34%, 0.071) | three valid passes |
| B: the physics thread's container, boot id `222b468e`, Xeon @ 2.10 GHz family 6 model 207 stepping 2, 4 cores | 0.0667 (0.0609, 1.10, 0.15%, 0.125) | 0.0657 (0.0601, 1.09, 0.46%, 0.095) | 0.0755 (0.0600, 1.26, 0.15%, 0.088) | three passes; runs 1 and 2 valid, run 3 a noisy pass (ratio over 1.25) |

- **Two machines.** The hosts are different containers (boot ids `b0291887` and `222b468e`, both
  hostname `vm`) with the same CPU line, family, model and stepping; host B's calibration loop is
  about 13% slower (fastest 43.5 against 38.5 ms). Each host's three runs are its first session's
  runs, none inconclusive, all passing: the Done when is met on both, under the Resolution above.
  The load average before each run (2.5 to 2.8) is the lag of the release build just before; it
  was under 1 when each script started.
- **Host B's calibration.** Ten idle calls: the median at most 1.026 times the fastest in each;
  over all 50 runs fastest 43.5 ms, median 43.9 ms, slowest 49.5 ms. Single-run worst ticks
  reached 1.599 ms, 0 to 3 a run over 0.3 ms (reported, T26).
- **Host A's calibration.** Ten idle calls of the loop: the median at most 1.023 times the
  fastest in each; over all 50 runs fastest 38.5 ms, median 39.2 ms, slowest 42.5 ms. Single-run
  worst ticks reached 0.506 ms, 0 to 2 a run over 0.3 ms (reported, T26). An earlier session on
  the same host (`ci-logs/tran23-step1-01a1485b.log`, without steal or the CPU fields) gave
  0.0726, 0.0558 and 0.0550 ms.
- **The profile** (`ci-logs/tran23-callgrind-main-inclusive.txt`) covers about 86 working ticks
  inside the bench's untimed warm-up, as TRAN-22's did (see its Built note). Inside a working
  tick, `Motion::encode_delta_bits` is 18.8M of `Recorder::tick`'s 66.4M instructions (28%),
  1,477 a call. TRAN-28 measures past the warm-up.
- **Logs:** `ci-logs/tran23-runs-hostA-b0291887.log`, `ci-logs/tran23-runs-hostB-222b468e.log`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A7; record `reviews/done-sweep/TRAN-23.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### TRAN-24 Seed the round trip from the handshake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TRAN-21 | done |

**Goal.** Filed by TRAN-21's ruling (N1). A connection's first sample comes from its first
acked data packet, so on a route whose round trip is above the first loss limit (266 ms), the
first round trip's packets are declared lost and taken back (2 to 4 a connection in TRAN-21's
tests), and their reliable units are resent. RFC 6298 and QUIC (RFC 9002) both take the first
sample from the handshake: the client from challenge to `Connected`, the server from challenge
to the first packet under the new keys. Seed `srtt` from it. A handshake change: wire, handshake
and token code need a person's review, and this changes no wire byte.

**Tests.** TRAN-21's `a_long_route_from_the_start_is_acked` with `spurious_losses` 0 for the
whole run and no resend in the first round trip; a handshake whose challenge was resent seeds no
sample (Karn).

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** A plan ruling before code, as a handshake change.

**Built (review).** The handshake seeds the round trip (ruling J1 to J7, J9, J10 and J13 in the batch 3 plan). The client times its first `ChallengeResponse` to `Connected`, the server `Connected` to the first packet it authenticates under the traffic keys, by arrival. A message sent once gives an exact sample, which seeds the estimator and congestion control's min window. After a resend the round trip lies in [L, U], timed from the last and the first send: the estimator takes `srtt = U` and `rttvar = max((U - L) / 2, min_rto / 4)`, never the min window or `rtt_over_since`; until the first data sample the unit RTO is at most `max(3 L, 200 ms)`, and that sample replaces the seed. The client resends its response every 100 ms (`net.handshake_resend_ms`), and the server answers each response it receives with a copy of `Connected`, so `Connected` is client-paced, through the handshake rate limiter, not timer-paced. Since TRAN-31 the server's seed is exact up to the supported round trip (the client's first ack names the `Connected` copy it answers, from a ring of the last 16 sends); the client's is still a bound on routes over about 100 ms (TRAN-33). The server holds loss verdicts and unit resends while `Connected`'s round trip is open, for at most 1 s (`HANDSHAKE_HOLD_US`), counted in `handshake_loss_holds`. No wire byte changes. Fault switches (`test-faults`): `set_handshake_seed_off`, `set_seed_doubt_off`, `set_seed_cap_off`; the replication pin proofs reproduce each earlier set of digests. Tests: `tests/late_acks.rs` (both ends seeded on an 80 ms round trip; a resent handshake seeds a bound and not the min window; the seed off gives no sample; the 300 ms route acked from the start with no spurious loss after warm-up, its first round trip judged since TRAN-31: 0 resends and 0 spurious losses, where TRAN-24 left 7 and 3), `endpoint::tests::a_seed_in_doubt_is_an_interval_and_caps_the_rto_until_data` and `the_handshake_hold_ends_after_a_second`; `relevancy`'s heavy_loss connects within 200 ticks at 30% loss each way.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #4, with the handshake sign-off in `reviews/p4m-b3a-pr626-review.md` K1; record `reviews/done-sweep/TRAN-24.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### TRAN-25 Tell a route change from queuing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TRAN-21 | done |

**Goal.** Filed by TRAN-21's ruling (N2). With TRAN-21, late samples reach `Congestion::on_rtt`.
After a step from 40 ms to 300 ms round trip, the 10 s min-RTT window reads the step as 260 ms
of queuing: the ceiling is cut by 15% every three samples down to the floor and grows back at 5%
a second. Main does this already for steps below the loss limit; TRAN-21 makes it reachable
above it. A connection that starts on a long route has a correct base and no cuts. Tell a route
change (the least round trip of recent samples steps and holds, with no loss) from queuing, and
reset the base on a route change. A route step also feeds path MTU discovery's black-hole
detection with false losses that it does not take back: three are declared about 200 ms after a
step to 300 ms, before the first late ack (main does the same); take them back, or hold the
verdict, on a route change.

**Tests.** A step from 20 to 150 ms each way at 0% loss: at most one cut, and the ceiling back
within 10% of its value before the step within 3 s; a real queue (a bottleneck below the send
rate) still cuts as today.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** A plan ruling before code.

**Built.** Congestion control tells a route change from queuing (rulings J5, J8, J11). A run of samples over the queuing threshold whose last four are flat (spread at most half the threshold or a tenth of their least), with no real loss since the run began, is a route step: the base rises to their least sample and the ceiling returns to its value when the run began, undoing one cut at most, at most once per 10 s, counted in `route_changes`. Cuts are a round trip apart, by the longer of `srtt` and the newest sample, at most 800 ms; a cut held back counts in `congestion_cuts_held`. The supported-round-trip verdict reads the least measured round trip, which a step does not raise. Path MTU discovery takes back a black-hole loss that a late ack proves spurious, within the count it was in. `set_route_rule_off` restores the old rule. Tests: `tests/late_acks.rs` `a_route_step_is_not_read_as_queuing` (20 to 150 ms each way: one cut, the ceiling back within 10% in 3 s; with the rule off 124 cuts), `stats::tests::alternating_steps_lift_no_ceiling` and `a_run_with_a_loss_is_not_a_route_step`, `pmtu::tests::a_loss_acked_late_stops_counting` and `a_take_back_from_a_restarted_count_undoes_nothing`, and the bottleneck test rebaselined to where the ceiling, the queue and the losses settle.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row TRAN-25; record `reviews/done-sweep/TRAN-25.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TRAN-26 The unit RTO allows for the peer's ack delay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TRAN-21 | done |

**Goal.** Filed by TRAN-21's review (F5, deviation 2). A reliable unit is resent after
`srtt + 4 × rttvar`, with no allowance for the peer's ack delay (up to one tick), so a few units
are resent before their ack arrives: 15 in 5 s at a 300 ms round trip in TRAN-21's
`a_long_route_from_the_start_is_acked`. QUIC (RFC 9002) adds `max_ack_delay` to its probe
timeout. Add the peer's ack delay, as claimed in its ack headers and bounded, to the unit RTO.

**Tests.** TRAN-21's long-route test with no resend after warm-up at 0% loss; a real loss is
still resent within one RTO plus the allowance.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** A plan ruling before code.

**Built.** The peer's claimed ack delay is clamped to `MAX_ACK_DELAY_ALLOWANCE_US` (100 ms) where it is subtracted from a sample, and kept in a 10 s max window: the unit resend timeout is `rto` plus that window's largest delay, under the 1 s cap, and the loss limit is that timeout plus twice the minimum RTO, so a unit is never resent or declared lost before an ack the peer is allowed to delay (RFC 9002's `max_ack_delay`). `set_ack_delay_allowance_off` restores the old rule for the pin proofs. Tests: `endpoint::tests::a_hostile_ack_delay_is_clamped`, `a_unit_is_resent_after_its_rto_and_the_peer_ack_delay`; the 300 ms route sends no unit twice after warm-up.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row TRAN-26; record `reviews/done-sweep/TRAN-26.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TRAN-27 Count and mitigate kernel receive-buffer overruns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-19 | done |

**Goal.** Filed by TRAN-19's review (F8, `reviews/tran19-pr434-review.md`), on the P3b → P4
gate. In 5 of 10 runs of ACHT-04's batched UDP bench, one tick's honest inputs were lost behind
a flood in the OS receive queue: the kernel buffer overran before the one IO thread read it, and
nothing in the server counted the loss per socket. Count those drops per socket, attribute them,
and decide the mitigation:
1. A per-socket kernel drop count: `SO_MEMINFO`'s drop count (`reviews/tran27-plan-review.md`,
   C1, in place of `SO_RXQ_OVFL`, which only reports drops on a later datagram), in
   `SocketInfo` and the `net_*` agent tools, and used by the bench in place of the machine-wide
   `RcvbufErrors`.
2. A warning at bind when the OS kept less receive buffer than `net.socket_buffer_kb` asked for
   (the buffer is already requested from it; `net.core.rmem_max` caps it), and the `sysctl`
   named in the server deployment docs.
3. The mitigations weighed with measurements: a raised `rmem_max` as a deployment requirement,
   `SO_RCVBUFFORCE` where the process has the capability, a faster IO-thread drop path, and more
   sockets on Linux. XDP or eBPF filtering is a P6 note, not this WP.

**Tests.** The bench's per-kind loss attributed per socket on quiet hardware; a unit test for
the ancillary count on Linux; the bind warning with a small `rmem_max` where the test can set
it.

**Done when.** `cargo test -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** A plan ruling before code. MCP-23's real-UDP run needs this attribution.

**Built (2026-11-15).** Rules: `reviews/tran27-plan-review.md`, C1 to C14 and D1 to D3.
- **The count (C1 to C4).** `euc_platform`'s `PlatformUdp::os_dropped()` reads
  `getsockopt(SO_MEMINFO)`'s drop count, widened past its 32-bit wrap; each IO thread reads it
  once a second (`OS_SAMPLE_EVERY`) so no wrap is missed. `SocketInfo::os_dropped` is the sum
  over the IO threads' sockets, `None` if any socket has none (`sum_counts`), and a socket
  whose thread stopped keeps the count it had. `Endpoint::os_dropped_per_thread(&mut [Option<u64>])`
  gives each thread's, with no allocation. The portable backend reports its one socket. The
  docs say it is endpoint-wide and unauthenticated, never toward a connection, a ban or
  anti-cheat, and never a reason to tune anything on its own (C2); it is not in
  `TransportStats` (C11).
- **Granted buffers and the bind warning (C5).** `PlatformUdp::granted_buffer_sizes()` halves
  Linux's and Android's doubled report; `SocketInfo` gains `send_buffer_granted` and
  `recv_buffer_granted`. `ServerUdpIo::open` warns once when either granted size is below
  `net.socket_buffer_kb` (`short_buffers`, a pure function), naming `net.core.wmem_max` and
  `net.core.rmem_max` with the bytes each needs, as host settings, and `os_dropped`. Before,
  it compared the doubled report and missed a buffer capped at half the request.
- **The deployment line (C6).** packaging-deployment's "Server images and certification" names
  the node requirement (at least `net.socket_buffer_kb` × 1024 bytes for both) and
  online-services' fleet section points at it. No setting text changed.
- **The tool (C7).** `net_socket_info` (`WorldRead`, version 1): backend, threads, buffers kept
  and granted, slots, `os_dropped` and `os_dropped_per_thread` (null where unavailable, never
  0), and every IO-thread drop stage. A loopback endpoint answers `"sockets": null` with a
  reason. The catalogue is regenerated; MCP-24's Goal says socket counters are not session
  state.
- **Forced buffers in tests only (C8, D1).** `euc_platform`'s `test-net` feature
  (`force_recv_buffer`, `SO_RCVBUFFORCE`) and `euc_transport`'s, which forwards it to
  `Endpoint::force_recv_buffer`, are enabled only from dev-dependencies: on the head, `cargo tree -e normal,build,features` names `test-net` 0 times inverted on `euc_platform` and `euc_transport` across the workspace, for every profile's package (`euc_engine_mcp` with `eucalyptus-session` and `eucalyptus-mcp`, `euc_client`, server-ship's `euc_gameplay`), and for `euc_online`, `euc_netcode`, `euc_replication`, `euc_anticheat` and `euc_transport`; only with dev edges does it appear (ci-logs/tran27-feature-tree-head.log, F2 of the PR review).
- **Tests.**
  - `euc_platform`: `kernel_drops_are_counted_per_socket_before_any_read`,
    `the_drop_count_widens_across_a_wrap`,
    `meminfo_is_read_only_when_the_kernel_filled_the_drop_count`,
    `granted_buffer_sizes_are_comparable_with_the_request`,
    `a_forced_buffer_is_granted_or_refused`.
  - `euc_transport`: `kernel_drops_are_reported_per_thread_and_summed` (IO threads stopped,
    the flood left in the kernel), `os_drop_counts_sum_only_when_every_socket_has_one`,
    `the_bind_warning_compares_granted_buffers_with_the_request`,
    `socket_info_on_loopback_has_no_sockets`,
    `socket_info_reports_a_batched_servers_drop_stages`,
    `a_reaped_threads_kernel_drops_are_kept`, `an_unavailable_kernel_count_is_null_never_0`.
  - Mutations: 14 of 14 caught on a clean tree (ci-logs/tran27-mutations-1f71fc39.log): the count
    never read, the wrong `SO_MEMINFO` index, no widening, a short read accepted, the doubling
    ignored, send not compared, a sum over one socket, None as 0 in the sum, a reaped socket's
    count forgotten, kept buffers reported as granted, per-thread counts never filled, and the
    tool omitting the per-thread array or giving null as 0, summed or per thread. The doubling
    applied off Linux cannot be mutated on this host; `granted` is a `cfg!` on the target.
- **Measurements (C9).** A host otherwise idle (another thread's work paused; the load average
  was 0.00 before the first run, and 1.8 to 2.3 during the runs is the bench's own threads on 4
  cores), 4 cores at 2.10 GHz, kernel 6.18, `rmem_max` and `wmem_max` 4 MiB, release binaries at eb8c1718, each log with its host
  header (ci-logs/tran27-bench/, summary in tran27-bench-summary.txt).
  - Datagrams a buffer holds (`bench_datagrams_per_buffer`): 832 bytes a datagram at 48 and 100
    bytes; 1/2/4/8/16 MB granted hold 2,520/5,041/10,082/20,164/40,329.
  - `bench_server_tick_150_udp`, 5 runs a row, one IO thread unless stated, bursts of 8,192;
    honest inputs lost per kind (clean, flooded, port-rotating, distributed) out of 4,000:
    - 1 MB: lost in 5 of 5 runs, at most 22 in a kind; kernel drops 2,666 to 9,258 a run.
    - 2 MB (the default then): lost in 4 of 5, at most 16; kernel drops 0 to 4,221.
    - 4 MB, forced 8 MB, forced 16 MB: 0 lost and 0 kernel drops in every run.
    - 2 IO threads and 3 IO threads at 2 MB, 3 at forced 8 MB: 0 lost and 0 kernel drops.
    - In every run the per-socket count equals the machine's `RcvbufErrors`, so every kernel drop
      the bench saw is the server socket's, and every honest loss comes with kernel drops.
    - The flood adds a median 0.167 to 0.188 ms to a tick in every row (gate 0.240 ms); the
      port-rotating and distributed floods add more with 2 or 3 threads (at most 0.206 ms).
  - Burst sweep, 2 runs a cell (1/2/4 MB and forced 8/16 MB by 1,024/2,048/4,096/8,192): only
    1 MB at 4,096 and 1 MB or 2 MB at 8,192 drop in the kernel or lose an input.
  - IO-thread CPU under the bench's flood: 1.55 to 1.62 µs a datagram on one thread, whatever
    the buffer (about 620,000 datagrams a second a thread on this host, derived from CPU time in
    bursts, not measured as a sustained rate); 2.3 to 2.4 µs with 2
    threads and 2.8 to 2.9 µs with 3, where the 4 cores are shared with the flooders.
  - Drop path alone (`bench_io_thread_drop_path`): receive 274 ns, deliver 66 to 69 ns (per-source
    13, confirmed lookup 12 to 13, per-IP 32 to 36), 340 ns in all. The per-IP budget reaches
    10.5% of the path in the port-rotating flood, but receive is 80% of it and no cut meets D3's
    other conditions (small, no setting, budgets unchanged), so no budget step is cut (D3).
- **D2.** Ruled at PR review (reviews/tran27-pr435-review.md); the Resolution is in the module
  spec under Performance budgets. `net.socket_buffer_kb` and `TransportConfig::default()` move
  from 2048 to 4096 KB, `net.io_threads` stays 1, and packaging-deployment's node requirement
  reads 4 MiB at the default.
- **Review fixes (PR #435).** F1: `widen` treats a step of 2^31 or more as a stale read and keeps
  the count (`concurrent_readers_never_corrupt_the_drop_count`); F5: a forced bench row on a
  host without `CAP_NET_ADMIN` prints that it is skipped and returns. Mutations on cfd9c95d: 16 of 16 caught, the guard's
  removal by both the unit test and the two-thread test (ci-logs/tran27-mutations-cfd9c95d.log).
  The default row at cfd9c95d, 5 runs with no `EUC_BENCH_*` overrides, during a pause of the
  other thread's work (load 1.6 to 2.0 from the build just before and the bench itself; headers
  now carry `wmem_max`): 4096 KB granted, 0 lost, 0 kernel drops, the flood adding a median
  0.164 ms (0.154 to 0.168), against the old 4 MB row's 0.178 (ci-logs/tran27-bench-default/).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A3, with the security sign-off for `euc_anticheat` confirmed (delegated; `reviews/tran27-pr435-review.md`:7, cleared at :216); record `reviews/done-sweep/TRAN-27.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### TRAN-28 A word-at-a-time delta encoder from a field table

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TRAN-22, TRAN-23 | todo |

**Goal.** Cut `Motion::encode_delta_bits`' cost (about 1,480 instructions a call, 28% of the
replay recorder's working tick) on every host. Filed by TRAN-23's plan ruling
(`reviews/tran23-plan-review.md`, delegated review, 2026-11-19, section 8, ruling 2): this was
TRAN-23's step 2. The 0.1 ms append target is already met on a quiet 2.10 GHz host with no code
change, so this is not on the P3b → P4 gate; it is worth doing for margin, because the append's
cost scales with the bytes that change (`bench_replay_append_heavy` is at 0.14 ms, reported).

**Scope.** That ruling is this WP's plan ruling: T6 to T17, with T14 as amended. A change of
design needs a new ruling. In short:
- **A table and one helper** (T6). For each `many` shape the derive emits a hidden `const` table
  of `NetWord { bits, limit }` in sent-field order, and one hand-written, unit-tested `__derive`
  helper computes the delta from two slices and the table. The derive gains no second per-field
  generator.
- **The trait keeps its reader method** (T7). A new hidden slice method is added, with a default
  that wraps the readers; replication's `delta_encode` calls it.
- **Loads** (T8). A field wider than fits a `u64` window at its bit offset is read from a 16-byte
  `u128::from_le_bytes` window or by two loads; every window is bounded at the slice end by a
  zero-filled copy; a 64-bit width is masked without `1 << 64`; no `unsafe`.
- **Errors stay identical** (T9): short input takes the reader path.
- **Flags** (T10): mask bit i is field i, least significant bit first, in chunks of up to 64.
- **What qualifies does not change** (T11), and fieldless enums, `[]`, a single `Inner` field
  and primitive words keep their current code (T12). Span coalescing is deferred (T13).

**Tests.** T15's helper tests over random tables (every width 1 to 64 at every bit offset,
field counts 1, 2, 16, 63, 64, 65 and 130, cut-short and padded slices), the slice method
against the value path over the derived types listed there, and TRAN-22's tests unedited. T16's
eleven mutations, each caught by a named test, logged.

**Done when.** `cargo test -p euc_transport -p euc_transport_macros -p euc_replication -p
euc_gameplay_net`; `cargo run -p xtask -- ci`; `Recorder::tick`'s instructions per delta tick
cut by at least 10%, measured before and after past the bench's warm-up (T14 as amended: a
profiling-only fixture whose sink keeps up, or collection from tick 120, with
`encode_delta_bits`' call count shown to be 150 times the delta ticks profiled); every Class A
pin in T17 unchanged; interleaved before-and-after bench runs judged under TRAN-23's Resolution
(T18). If the floor is missed, stop and report.

**Review.** Plan ruled (TRAN-23's ruling). A codec change: networking code gets a person's
review.

### TRAN-29 The session builder maps `net.allow_insecure`, the first live `Session` setting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MCP-22, TRAN-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the MCP-22 done ruling (`reviews/done-sweep/batch14-ruling-c.md` C1). No crate reads a
session value yet, and none of the `Session` settings is `live`, so `session_open` refuses every
key. TRAN-04's Goal and the transport module spec say the session builder maps
`net.allow_insecure` "once session values exist"; MCP-22's Built calls it the transport follow-up.
Map it, and mark the setting `live: true`.

**Tests.** A `tools` build's session opened with `net.allow_insecure` accepts an insecure dev
token; any other build, a saved value or a remote config cannot turn it on.

**Review.** It weakens security, so it needs a security read: only a `tools` build's session
builder can turn it on, and no saved value, remote config or player can.

**Spec.** [transport.md](../../modules/networking/transport.md) (insecure dev tokens).

**Built (review).** `EndpointDesc::apply_session(&SessionValues)` is the session builder's step:
on a server in a build with the `tools` feature, `net.allow_insecure = true` sets
`CryptoConfig::insecure_dev`. Any other build compiles the read out and ignores the value, and a
client endpoint is left as it was. It takes only a `SessionValues`, which Play, `session_open`, a
test or a server's launch arguments make, each checked against the catalogue;
`TransportConfig::from_settings` still never reads the key, so a saved value, a project, remote
config or a player cannot reach it. `net.allow_insecure` is now `live: true`, so `session_open`
accepts it. (TRAN-37 took `live` off again until a caller reads it: on main `session_open` refuses the
key.) `TRANSPORT_SETTINGS` holds the transport's settings file for catalogue checks. Tests in
`tests/transport.rs`: `a_tools_session_with_allow_insecure_accepts_a_dev_token` (connects with
`tools`, refused without it, refused when off or absent, a client untouched) and
`resolved_values_never_reach_allow_insecure`; `settings_cannot_enable_insecure_tokens` still
passes. Still open:
- Security read on record (`reviews/p4-pr927-postmerge-review.md` L1); networking read made (delegated, 2026-12-08).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK); record `reviews/done-sweep/TRAN-29.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693). Every dependency is `done`.

### TRAN-30 Allocation-counting tests count only the measuring thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | TRAN-01 | done |

**Goal.** Filed by the TRAN-02 done ruling (Decision Maker, 2026-11-22). On Ollie's Windows run (`ci-logs/tran02-windows-surface-r1.log`
and `-r2.log`) `net_codec_alloc` passed on its own and failed with 1 allocation when built with
`-p euc_platform`, whose features (window, gamepads, test-net, test-crash-gate) then unify into the
transport test build. `CountingAllocator` counts every thread, and the tests' guard
(`tests/common/alone.rs`) reads `/proc/self/task`, so it does nothing off Linux. Make the counting
tests count only the measuring thread: a thread-local "counting" flag set inside the window, which
works on every OS. Do not count threads per platform (such as Toolhelp32).

**Change.** The counting path the tests use (`euc_memory`'s `CountingAllocator` or a test-side
wrapper), `euc_transport/tests/common/alone.rs` and the tests that use it, and the copies in
`euc_kernel/tests/common/alone.rs` and `euc_anticheat/tests/bench.rs` (about :649): each copy
changed moves onto the same pattern.

**Done when.** `cargo test -p euc_platform -p euc_transport` on Linux passes `net_codec_alloc`
(the shared-feature build); `cargo run -p xtask -- ci`. A later Windows run is welcome but is not a
gate. No person check.

**Spec.** [transport.md](../../modules/networking/transport.md) (the TRAN-12 paragraph on the
counting tests).

**Built.** `CountingAllocator::measure(f)` in `euc_memory` returns `f`'s result with the
allocations the calling thread made while it ran: a const thread-local flag, set for the window
and restored on unwind, and a const thread-local count, so reading either never allocates. The
process-wide `report` is unchanged. `net_codec_alloc`, both windows of `hot_path_alloc` and
`euc_kernel`'s `server_alloc` count through it, and `euc_kernel/tests/common/alone.rs` keeps only
`run`. Deviations: `batched_io_alloc` keeps the process-wide count and its Linux thread check,
since it counts the server's IO thread on purpose, and a measuring-thread count would drop that
thread's hot path; `euc_anticheat/tests/bench.rs` :649 is not a counting copy (it sums the IO
threads' CPU time from `/proc`), so it is unchanged. `euc_anticheat/tests/alloc.rs` counts
process-wide with no thread check and is left for its owner (security). Tests:
`the_measure_window_counts_only_the_calling_thread` (a scoped thread's allocation inside the window is not
counted, nesting, a panic restores the flag); with a thread allocating 200,000 times during
`net_codec_alloc`'s window the test still passed, and an allocation in the codec loop fails it.
`cargo test -p euc_platform -p euc_transport` passes on Linux.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): `euc_memory` signed at `reviews/pr580-handover-tran30-review.md` :77; since then `global.rs` changed by one test rename (9400cddd); record `reviews/done-sweep/TRAN-30.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### TRAN-31 `Connected` names the response it answers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TRAN-24 | done |

**Goal.** Filed by the batch 3 ruling J13 (`plans/p4m-b3-transport-plan.md`). Responses and
`Connected` are resent every 100 ms, so on any route over about 100 ms the handshake seed is a
bound, not a sample (TRAN-24, J9, J10): the 300 ms route resends 7 units and declares 3 packets
lost in its first round trip, all taken back. Make every handshake seed exact. Start with a server
half that changes no handshake byte: the client acks `Connected`'s sequence in its first data
packet, and the server keeps a small fixed array of `Connected` send times and samples from the
one acked. The client half changes the `Connected` body, the AEAD input and the wire revision so
`Connected` names the response it answers.

**Tests.** `a_long_route_from_the_start_is_acked` judges the first round trip again: 0 resends and
0 spurious losses; heavy_loss still connects within 200 ticks.

**Review.** A plan ruling before code; the client half is a handshake and wire change and needs a
person (module rule 3).

**Spec.** [transport.md](../../modules/networking/transport.md) (handshake).

**Built (review).** The server half, under the plan ruling (`reviews/tran31-plan-ruling.md`, R1 to
R17 and Addendum A); no handshake byte changes, and the client half is TRAN-33.
- **S1.** The client's first packet acks the `Connected` it answers: on `Connected`'s arrival,
  after every check, its receive tracking starts at that sequence (`recv_highest`, no jitter, no
  extra datagram), so the ack bits gain sequence 0.
- **S2.** The server keeps a ring of its last 16 `Connected` sends (`CONNECTED_SENDS`, written after
  `seal`, 256 bytes, no allocation; a `const` assertion holds it at twice the supported round trip
  at the default 100 ms response resend). Its handshake round trip is an explicit state (unsent,
  open with the first and last send and the count, closed). When the first well-formed packet's
  newest ack, rebuilt against `next_seq - 1`, is a ring entry, that send is timed exactly through
  the same sample helper as a data ack (raw interval, the clamped ack delay subtracted once, the
  50 µs floor); anything else closes the round trip with TRAN-24's bound, as before. The ack bits
  never seed (R4).
- **The probe gate (Addendum A).** Each end's first flush sent a keep-alive and a path MTU probe
  together, and a probe is acked without a sample, so the peer's first newest ack named the probe
  and starved the first data sample. Neither end now sends a probe until its first data sample, at
  most 1 s (`HANDSHAKE_HOLD_US`) after it became connected (the server on `Connected`'s first
  send, the client on its arrival). One predicate, one-shot; later searches are never gated. The
  path MTU search starts about one round trip later.
- `TransportStats::handshake_seed_exact` is true on the server for a seed named from the ring or a
  single send, on the client for a single response. Fault switches (`test-faults`):
  `set_connected_ack_off` (S1 and S2) and `set_probe_gate_off`; with both, the long route and
  replication's digests are main's.
- **Measured.** On the 300 ms route the server's first round trip is 0 resends and 0 spurious
  losses (7 and 3 before; the gate alone moves it, since on a clean link the client's first ack
  names the server's first keep-alive, which samples exactly as data). The client's row, which
  TRAN-33 carries: 0 resends, 3 spurious losses. Under 20% loss, 12 of 20 seeds take an exact
  server seed on the 300 ms route (1 with the switch) and 4 of 20 at 780 ms (0). heavy_loss
  connects within 145 ticks at most over its 288 connections (167 on main; J13's figure 185),
  median 52 (48). No path MTU test moved.
- **Deviation.** T5 asks for `handshake_seed_exact` on the 780 ms route; on a clean link the first
  ack names the first keep-alive, so the server's first sample is an exact data sample and the
  stat stays false. The test asserts that sample (782 ms, 0 resends, 0 spurious losses) and the
  ring's exact seed under 20% loss, where a lost keep-alive leaves a `Connected` copy newest.
- **Golden.** `tests/golden/packet_log.txt` moved twice, one commit each: S1 adds the bit for
  sequence 0 to the client's ack bits (26 lines), and the gate moves each end's probe from its
  first flush to its first flush after its first data sample, with the one-step sequence shift
  that follows (10 lines); packet counts are unchanged.
- Tests: `tests/late_acks.rs` (`a_long_route_from_the_start_is_acked` judges the first round trip,
  `with_tran31_off_the_long_route_resends_as_before`,
  `a_lossy_handshake_seeds_exactly_from_the_copy_named`,
  `the_seed_is_exact_at_the_supported_round_trip`,
  `neither_end_probes_before_its_first_data_sample` from both ends' packet logs at 30% loss);
  `endpoint::tests` `a_named_connected_seeds_exactly_and_a_hostile_claim_is_clamped`,
  `only_a_newest_ack_in_the_ring_is_exact`,
  `three_hundred_copies_neither_close_the_round_trip_nor_grow`,
  `a_malformed_first_packet_closes_with_the_bound`,
  `a_hostile_first_packet_leaves_another_connection_alone` (T1's second connection),
  `a_first_packet_seeds_only_within_the_timeout` (T2), `connected_starts_the_ack_state_once` and
  `a_connected_for_another_layout_starts_no_ack_state` (T6),
  `a_forged_or_flood_dropped_first_packet_neither_samples_nor_closes` (T8), and `late_acks`'
  `acking_connected_adds_no_datagram`; replication's
  `with_tran31_off_the_payloads_are_as_before_tran_31`.
- **Hello gate (review F1).** Replication's `Session::step` checks at every send, in every scene,
  that no connection is sent a snapshot or a join batch while the server's `Hello` to it is unacked
  (through a read-only, doc-hidden `ReplicationServer::hello_acked`). `no_snapshot_before_the_hello_is_acked`
  no longer uses a fault switch: the link lets the client in on a `Connected` copy alone, holds
  the server's `Hello` unacked for a second with the entity moving, then delivers the resent
  `Hello` while the client's acks are lost. Removing the join gate fails the scene and 24 others
  at the check; removing the snapshot gate fails 17 scenes at the check
  (`ci-logs/p4m/tran31-hello-mutations.log`).
- **Netcode's duel capture** (`euc_netcode` `tests/golden/duel.mnetcap.txt`) is re-blessed: the
  gate alone moves it (the client's first data sample, and so its clock sync and lead, come
  earlier). Only `lead`, `est` and `dil` move; the inputs, server states and predicted states are
  the same. With both switches main's golden reproduces byte for byte
  (`ci-logs/p4m/tran31-duel-repro.log`, a temporary patch: netcode's tests cannot reach
  `test-faults`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #5; the Review line's person item is the client half, TRAN-33's; record `reviews/done-sweep/TRAN-31.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### TRAN-33 The client's handshake seed is exact too

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TRAN-31 | done |

**Goal.** Filed by the TRAN-31 plan ruling (Q3). TRAN-31 made the server's handshake seed exact;
the client's is still a bound on routes over about 100 ms, because the client resends its
`ChallengeResponse` and cannot tell which one `Connected` answers. Make it exact. The plan weighs
first a mirror of TRAN-31 that changes no handshake byte: the server tracks the accepted
response's sequence, and each repeated one, in its ack state, so its first packet after `Connected`
acks it; the client keeps a ring of its response sends and samples from that ack, with the
server's ack delay clamped. That sits beside `replay.mark` in `on_response`, so it needs a person
too, but avoids a wire revision. If a `Connected` body change is chosen instead, it rides the next
wire-revision bump.

**Tests.** The client's first-round-trip row on the 300 ms route, TRAN-31's baseline: 0 resends
and 3 spurious losses. If the plan finds it small enough under loss, it may propose closing this
WP; a person decides.

**Review.** A plan ruling before code; a handshake change needs a person (module rule 3).

**Built.** The mirror of TRAN-31, no handshake byte changed (plan `plans/tran33-plan.md`, ruling `reviews/tran33-plan-ruling.md`).
- **Server.** `on_response` records the accepted `ChallengeResponse` in the ack state (`track_response`, C1), so its first keep-alive carries `ack <response seq>`. A repeated response from the connected client goes through `screen`'s sequence rule (`screen_seq`: the replay window and the `MAX_SEQ_AHEAD` bound, a refusal counted in `replays_rejected`, C3), is marked in the replay window, and enters the ack state only while no data packet has been tracked (C4). It sets no `ack_dirty`, so it adds no datagram (C5), and it still gets its `Connected` (C6). These are the two protected lines in `endpoint.rs` (C1, C2).
- **Client.** It keeps its response sends in the same 16-entry handshake ring the server keeps its `Connected` copies in (one ring, renamed in its own commit). After a single response it seeds exactly at `Connected`, as TRAN-24 did. After several it holds its round trip open past `Connected` and closes it on the server's first packet: exact when that packet's newest ack names a response in the ring and the sample is within the bound; otherwise the bound, timed from the first response to `Connected`'s arrival (D6). A named sample longer than the bound can only come from an ack delay cut by the 100 ms clamp (the naming packet came long after, its earlier ones lost), so it seeds the bound: without that, one 30%-loss `heavy_loss` seed seeded 348 ms on a 60 ms link and no longer connected in 200 ticks. The hold holds only loss verdicts and unit resends, for at most `HANDSHAKE_HOLD_US` (1 s) after `Connected`; past it the round trip closes with the bound and `handshake_holds_expired` counts it (D3). The ring is reset at the fallback to the token's next address and at the first `Challenge` (D1).
- **Switch.** `faults::set_response_ack_off` restores TRAN-31's client and server; the replay check on a repeated response stays, since it has no timing effect (C8).
- **Results.** The 300 ms route's first round trip: the client's row is 0 resends and 0 spurious losses (TRAN-31's 0 and 3), the server's unchanged at 0 and 0, in all eight on/off combinations with TRAN-31's two switches (`with_tran33_off_the_clients_long_route_is_as_before`). At 780 ms under 20% loss 20 of 20 clients seed exactly, 0 with the switch; on a clean link the client's first sample is within 1% of 780 ms. `heavy_loss` connects in at most 145 ticks, median 50.5 (51 with the switch; main 145 and 52; `connect_all` stays at 200; `ci-logs/p4m/tran33-heavy-loss-connect-7f0f622.log`). The server sends the same datagrams in its first round trip with and without the switch.
- **Goldens and pins.** `packet_log.txt` moved in its own commit, in the server's ack fields only (32 of 113 lines: the first keep-alive's `no ack` became `ack 0 bits 0x00000000`, and each later `bits` gained the response's bit). Replication's third pinned run (delta, seed 7) moved; the other two are main's. Main's digests are `BEFORE_TRAN_33`, reproduced with the switch, and all three switches off reproduce `BEFORE_TRAN_31`; REPL-33's R5 and R6 still fail the new pins (`ci-logs/p4m/tran33-pins-7f0f622.log`). The duel capture is unchanged.
- **Tests.** `endpoint.rs`: one datagram for a repeated response (T1), the ahead bound (T2), after data (T3), responses before data in the ack state, the fallback and first-`Challenge` resets (T4), the client's exact, clamped, unnamed, inflated and past-cap seeds (T5), the client's hold and timeout (T6). `late_acks.rs`: the resent response named exactly, the 780 ms seeds (T7), no server datagram added (T8), the long-route rows. Mutations (a) to (e) of the ruling each fail at least one (`ci-logs/p4m/tran33-mutations-7f0f622.log`).

**Spec.** [transport.md](../../modules/networking/transport.md) (handshake).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row TRAN-33; record `reviews/done-sweep/TRAN-33.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TRAN-32 Count the handshake holds that end on the cap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TRAN-24 | done |

**Goal.** Filed by the PR #626 review (K3, `reviews/p4m-b3a-pr626-review.md`). Ruling J7 asked for
a count of the server's handshake loss holds that end on the 1 s cap (`HANDSHAKE_HOLD_US`), not by
the round trip closing. `handshake_loss_holds` counts the scans that were held. Add
`TransportStats::handshake_holds_expired`, raised once per connection whose hold ends on the cap.

**Tests.** `the_handshake_hold_ends_after_a_second` asserts the new count is 1; a connection whose
`Connected` round trip closes in time leaves it at 0.

**Review.** Touches the handshake hold in `endpoint.rs`, so the TRAN-24 handshake sign-off (K12)
covers it only if nothing on J2's list changes; otherwise a person (module rule 3).

**Spec.** [transport.md](../../modules/networking/transport.md) (handshake).

**Built.** `TransportStats::handshake_holds_expired`: a loss scan held by the handshake
marks the connection holding; the first scan after that is not held raises the count if the
round trip is still open (no sample, no client packet after `Connected`), so it ends on the cap,
once a connection. Nothing on J2's list changes: the hold's condition is the same predicate split
in two (`handshake_unclosed`, and the time since `Connected` under `HANDSHAKE_HOLD_US`), and no
wire byte, verdict or resend changes. Tests: `the_handshake_hold_ends_after_a_second` counts 1;
`tests/late_acks.rs` `a_long_route_from_the_start_is_acked` holds (`handshake_loss_holds > 0`)
and closes in time with 0, at the first round trip and at the end.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row TRAN-32; record `reviews/done-sweep/TRAN-32.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TRAN-34 A WebTransport client transport

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | PLAT-24 | done |

**Scope.** In a browser the transport's socket is a WebTransport session (`web-sys`): unreliable
datagrams carry the same packets UDP does today, so channels, reliability, encryption and
congestion stay the transport's own. Connection setup goes to a gateway (TRAN-35) by URL, with the
certificate pinned by hash (`serverCertificateHashes`) for development servers; Chrome accepts
only ECDSA P-256 certificates valid for 14 days or less there, which shapes the `rcgen` use for
development gateways. A WebTransport datagram is at most the session's `maxDatagramSize` (about
1,200 bytes less QUIC overhead), so the transport caps its MTU there and path MTU discovery
(TRAN-03) is off on the web. The packet AEAD on wasm32 needs `ring` built for
`wasm32-unknown-unknown`, which needs clang with the wasm target: check that before the WP is
sized, and add the line to `CONTRIBUTING.md` beside cmake. This answers the Open question in
[transport.md](../../modules/networking/transport.md) ("do we need browser clients
(WebTransport)…", whose lean was no), against its lean. Ollie accepted it on 2026-12-01 (project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S), so it is
ready.

**From KERN-39.** The browser client with `world`, `online` and `net` is in `check-server`'s
`WEB_BUILDS`, but only as a resolve. On wasm32 it does not compile:
- `euc_transport` imports `euc_platform`'s UDP socket, which has no wasm32 build;
- getrandom 0.2 (through ring) needs ring's `wasm32_unknown_unknown_js` feature;
- getrandom 0.4 (through the transport) needs `wasm_js`.

This WP makes that build compile. It adds a wasm32 `cargo check` of
`euc_client --no-default-features --features world,online,net` to the pre-merge pipeline
(`ci/pre-merge.ron`, protected: qa-lead), and drops the `docs/games.md` note that browser builds
turn `online` and `net` off.

**Built.** `WebTransportIo` and `Endpoint::web_transport` on wasm32, `web_transport_config` on every
target, the AEAD through ring's `wasm32_unknown_unknown_js`, getrandom's `wasm_js`, three required
wasm tests and a native one; `ci/pre-merge.ron` gained "clippy 3d net client wasm32" (a clippy,
which also compiles, rather than a `cargo check`); `CONTRIBUTING.md` and `docs/games.md` updated.
`js_sys` by name, not `web-sys`, since `wasm-bindgen-futures` would put tokio in the lock entry
`check-server` reads. The Chrome rules for pinned certificates (ECDSA P-256, 14 days) are TRAN-35's,
where the development gateway makes its certificate. See the spec's Implementation status.

**Spec.** [transport.md](../../modules/networking/transport.md); [web-play.md](../../web-play.md) ("Online").

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 5: MARK; built in #1013 (`2fdd035b9`), #1019 (`6c1fccb0a`); module rule person review given in the ruling; qa-lead sign-off of `ci/pre-merge.ron`'s 'clippy 3d net client wasm32' given in the ruling (Q3); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### TRAN-35 A WebTransport gateway in front of the dedicated server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | TRAN-34 | done |

**Scope.** Browsers cannot send raw UDP, and no crate a dedicated server links may link an async
runtime. A separate `service` process terminates WebTransport over HTTP/3 and relays each browser
session's datagrams to the dedicated server over loopback UDP as if it were a native client, so
the server's game code does not change.
- **Crates.** WebTransport through `wtransport` 0.7 (MIT OR Apache-2.0) with the `ring` and
  `quinn` features, which needs tokio, so the gateway is a `service` crate with `deny.toml`
  wrappers for it, as `euc_online_svc` has, and none of it reaches a client or the dedicated
  server. Nothing may pull the banned `aws-lc-rs`. The rustls `ServerConfig` comes from `euc_tls`.

  **Resolution (delegated review, 2026-12-11).** `reviews/tran35-crate-ruling.md` chose
  `wtransport` over `quinn` with `h3`/`h3-quinn` and `h3-webtransport` (the comparison is
  `reviews/tran35-webtransport-crate-comparison.md`), with conditions on the crate, TLS,
  shedding, `deny.toml`, the gate and the docs. `reviews/tran35-relay-framing-ruling.md` approved
  the relay framing below with ten conditions (Decision Maker, delegated under Ollie's standing
  instruction).
- **Addresses.** Relayed, every web player would reach the server from `127.0.0.1`, which defeats
  the per-address defences: the handshake limiter (TRAN-14), the used-token cache's address
  record (TRAN-13), the source-address checks before decryption (TRAN-17) and the
  confirmed-sources fast path (TRAN-18). The gateway gives each session its own loopback source
  port, confirmed per session, and carries the player's real address to the server in the relay
  framing so those limits key on it; per-address flood shedding for browser traffic happens in
  the gateway before relaying. That framing is a protected wire change and needs a reviewer's
  approval, and the server accepts it only from gateways it is configured to trust.

**Built.** Every condition of both rulings, in three parts. **Transport:** `euc_transport::relay`
(the frame, `RELAY_TAG` 0x0D, `RELAY_VERSION` 1, golden bytes for both families, canonical
addresses, the loopback-only `trusted_gateway_list` and `parse_trusted_gateways`);
`EndpointDesc::trusted_gateways`, which refuses a non-loopback entry at start; the decode order of
ruling C2 in `Endpoint::handle`; `Connection::peer_addr` beside `remote_addr`, with bans, the
TRAN-14 limiter and the TRAN-13 record on the peer and a relayed cookie binding it; a peer change
dropped before the replay window, budget and AEAD; the four `relay_*` counters and metrics; and
`ServerUdpIo::bind_with_gateways`, whose IO threads key a trusted source's TRAN-18 unconfirmed
budget by exact source. `net.trusted_gateways` is a `Session`, `restart` text setting, not live
(no server host reads it yet), in `LOCKED_CVARS`. **TLS:** `euc_tls`'s `quic` feature:
`QuicServerTls` (TLS 1.3 only, the caller's ALPN, no 0-RTT), `webtransport_dev_certificate`
(ECDSA P-256, 13 days, with its SHA-256) and a PEM-roots `QuicClientTls` for tests, through hidden
accessors. **Gateway:** `euc_webtransport_gw` (layer 5, `service`, not shipped) and its
`euc-webtransport-gw` binary, with the limits of crate ruling C4 and relay ruling C4 and C6, and
the port caps of the PR #1013 review (R1: `net.gateway.max_ports` and
`net.gateway.ports_per_address`, charged until a port's quarantine ends, and a start-time check
that the soft open-file limit holds `max_ports` plus 64), as `net.gateway.*` settings (not live: the gateway takes them as flags, defaulting to the settings'
defaults, which a test holds equal). `deny.toml` as crate ruling C5; `cargo deny check` passes
(cargo-deny 0.20.2), and the lock holds wtransport 0.7.2, quinn 0.11.12, quinn-proto 0.11.19,
quinn-udp 0.5.16 and url 2.5.9; rustls stays 0.23.46 (TRAN-40). Tests: `relay`'s unit tests,
`tests/relay.rs` (12: trust, frames, the address split, the cookie, a peer change),
`a_flooding_gateway_session_does_not_stall_another_sessions_join` on the batched backend (a
flooding session costs another session's join nothing; with the fix removed it took 1,133 steps
against 2), a relayed `hot_path_alloc` section (no allocation), `server_io`'s unit test, the
gateway's unit tests (among them `a_churning_address_fills_only_its_own_ports` and
`port_caps_must_hold_the_session_caps_and_fit_the_open_file_limit`) and `tests/loopback.rs` (a
wtransport client through the gateway to a server endpoint: refused origins and paths, the
player's address in `peer_addr`, an echo both ways, a quarantined port not handed out again and
still charged), `euc_tls`'s `quic` tests, and
`the_dedicated_server_linking_the_gateway_fails` in `xtask`. Still open, filed as TRAN-41,
TRAN-42 and TRAN-43: the dedicated server host reading `net.trusted_gateways` (it turns live
then), the gateway reading the game's saved `net.gateway.*` values, and its image and cluster
sidecar (the gateway packs with `euc-package package --target linux-server`, like the services'
binaries). Networking, crypto and
handshake code get a person's review (module rules 3 and 4).

**Spec.** [transport.md](../../modules/networking/transport.md); [web-play.md](../../web-play.md) ("Online").

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 6: MARK (after TRAN-34); built in #1013 (`2fdd035b9`), #1016 (`e438def69`); module rule person review given in the ruling; reviewed in `reviews/p4w-pr1013-review.md`, R1 closed in its recheck; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### TRAN-36 The link conditioner calls `euc_math::det`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-41 | done |

**Goal.** Filed by VER-41. `xtask check-det-math` counts one `powf` in `euc_transport/src/sim.rs`
(the conditioner's Pareto jitter, which seeded soaks replay) as pending in
`engine/ci/det-math/allow.ron`. Use `det::pow` (in `f32`, or an `f64` form added to `det` beside
`exp_f64`), so a seeded soak's link is the same on every platform in strict mode, and remove the
entry. With strict mode off the delays are unchanged.

**Tests.** `cargo run -p xtask -- check-det-math` passes with no `euc_transport` entry;
`cargo test -p euc_transport`.

**Spec.** [transport.md](../../modules/networking/transport.md); VER-41 in
[verification](../ai-tooling/verification.md).

**Built.** `euc_math::det` gains `pow_f64` (beside `exp_f64`) and `soft::pow64`, the `f64` form of the soft `pow` with the same IEEE special cases. The conditioner's Pareto jitter calls `det::pow_f64`, so a seeded soak's link has the same delays on every platform in strict mode, and with strict mode off it is `f64::powf`, the delays unchanged. `det`'s tests check the switch gives the platform bits off and the soft bits on, the special cases against `powf`, and the Pareto range (u in [1e-9, 1), exponent -1/shape) within 1e-12 relative. `pow64_edges_follow_ieee_and_are_pinned` checks 22 edge vectors (subnormal inputs and results, (-1, 2^53 - 1) and (-1, 2^53), negative bases with odd and even powers, near overflow and underflow, the Pareto extreme) for class, sign and value against `f64::powf`, and pins `soft::pow64`'s bits over them, a Pareto sweep and two generic sweeps with an FNV golden (`GOLDEN_POW64`). `engine/ci/det-math/allow.ron` has no `euc_transport` entry; `xtask check-det-math`, `cargo test -p euc_math` and `cargo test -p euc_transport` pass.

Provisional on: VER-41 (done).

Person checks carried from VER-41: settled by VER-41's marking (its Done line: the `det math check` step, `clippy.toml` and `allow.ron` signed off, qa-lead, delegated); no determinism golden moved (batch 46 ruling A3).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-a.md` A3: MARK; record `reviews/done-sweep/TRAN-36.md`, built in #928 (`01d3b665`, commit `0eb64e0c`), merged tree = reviewed final head 31e2b4e3 (`ci-logs/p4m/batch4-31e2b4e3-ci.log`, "ci ok", with Miri), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`). Every dependency is `done`.

### TRAN-37 `net.allow_insecure` is live only once a caller reads it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TRAN-29 | done |

**Goal.** Filed by the #927 post-merge review (`reviews/p4-pr927-postmerge-review.md`, L1).
TRAN-29's `EndpointDesc::apply_session` maps `net.allow_insecure` to `crypto.insecure_dev`, and
only in a tools build, for a server, from the session's own values. Nothing calls it outside its
tests. Yet `transport.settings.ron` marks the setting `live: true`, which AGENTS.md reserves for
a setting the engine reads. `session_open` accepts the value, and it does nothing.

**Scope.** Do one of these:
- Drop `live: true` from `net.allow_insecure` until a caller exists.
- Wire the caller, where a tools session's server builds its endpoint, in the same change as:
  - an end-to-end test: `session_open` with `net.allow_insecure = true`, then the server endpoint accepts a dev token;
  - a negative test: a non-tools server binary ignores the value.

**Done when.**
- The setting is not `live` while nothing reads it. If it is live, both tests pass.
- `cargo test -p euc_transport` and `cargo run -p xtask -- ci` pass.

Person check moved to TRAN-38, which wires the caller (batch 46 ruling A5); with the setting not live no session can opt in, so TRAN-04's ruling holds.

**Review.** Owned by security (the dev-token path). Networking code gets a person's review
(module rule 4).

**Spec.** [transport.md](../../modules/networking/transport.md), TRAN-04, TRAN-29.

**Built.** In #936 (1dfb1325). The first option: `transport.settings.ron` no longer marks `net.allow_insecure` `live`, so `session_open` refuses the key, as it refuses every `Session` setting nothing reads. `EndpointDesc::apply_session` and its tests stay; wiring a caller (a tools session's server endpoint) is the step that makes the setting live again, with the two tests this WP names.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08, security and module rule 4 review): `reviews/done-sweep/batch46-ruling-a.md` A5: MARK WITH FILING (TRAN-38); record `reviews/done-sweep/TRAN-37.md` (its Built by took the filing commit #931; the building PR is #936), merged tree = #936's head 3b876462, retro-read; on the full ci at 356e91b5, which holds its files unchanged (`ci-logs/sweep2/main-356e91b5-ci.log`). Every dependency is `done`.

### TRAN-38 A tools session's server maps `net.allow_insecure`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TRAN-37 | todo |

**Goal.** Filed by the batch 46 done-sweep ruling (`reviews/done-sweep/batch46-ruling-a.md`, A5).
TRAN-37 left `net.allow_insecure` not `live` because nothing outside `euc_transport`'s tests calls
`EndpointDesc::apply_session`. A tools session that needs dev tokens has no way to ask for them
until a tools session's server endpoint calls it.

**Scope.** Call `apply_session` where a tools session's server builds its endpoint, and mark
`net.allow_insecure` `live` in `transport.settings.ron` in the same change (the `session()`
helper in `tests/transport.rs` then asserts and must drop its override).

**Tests.**
- End to end: `session_open` with `net.allow_insecure = true`, then the server endpoint accepts a dev token.
- Negative: a non-`tools` server binary ignores the value and refuses dev tokens.

**Done when.** Both tests pass, `cargo test -p euc_transport` and `cargo run -p xtask -- ci` pass.

Still open:
- Person check (moved from TRAN-37): since TRAN-29, `ALLOW_INSECURE_KEY`'s doc no longer lists an agent among those who cannot enable it. Once this is wired, an MCP agent running a tools session can ask for dev tokens. TRAN-04's ruling allowed only a person's explicit opt-in for tools sessions, so a person confirms that agents may opt in before this WP starts.

**Review.** Owned by security (the dev-token path). Networking code gets a person's review
(module rule 4).

**Spec.** [transport.md](../../modules/networking/transport.md), TRAN-04, TRAN-29, TRAN-37.

### TRAN-39 Transport's server IO thread guards its signal stack

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PLAT-20 | done |

**Goal.** Filed by the PLAT-20 done ruling (`reviews/done-sweep/batch47-ruling-a.md` A1).
`euc_transport/src/server_io.rs` starts its IO thread without `euc_platform::guard_current_thread`,
so a stack overflow there ends a dedicated server with no crash report. Start it through
`euc_platform::spawn_guarded`.

**Done when.** `cargo test -p euc_transport` and `cargo run -p xtask -- ci`. Networking code gets a
person's review (module rule 4).

**Spec.** [transport.md](../../modules/networking/transport.md); platform.md crash handling.

**Built.** `ServerUdpIo` starts each `euc-net-io-N` thread through
`euc_platform::spawn_guarded`; nothing else changes (name, error path, join on drop). Reviewed
(module rule 4): `reviews/p4-batch957-965-security.md` §3.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 8: MARK; built in #960 (`69f82922b`); module rule person review given in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### TRAN-40 Moving rustls past 0.23.47

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed by the TRAN-35 crate ruling (`reviews/tran35-crate-ruling.md`, question 4). A WP
that **needs a person's decision**: it changes nothing until a person rules. rustls 0.23.48
deprecates `rustls::crypto::ring::default_provider()` ("no support for post-quantum
algorithms"), which `euc_tls` calls in `stream.rs`, so the bump fails clippy's `-D warnings`.
TELE-03's ruling (`reviews/p3b-crates-tran04-decision.md`) says to revisit ring when post-quantum
key exchange is scheduled or when ring stops getting fixes. The person decides whether to stay
on ring (and how to build its provider without the deprecated call), move to another provider,
or pin rustls below 0.23.48 for now; then this WP makes the change in `euc_tls` and
`engine/Cargo.toml`.

**Done when.** The ruling is recorded; `cargo run -p xtask -- ci` passes with cargo-deny.

**Spec.** [transport.md](../../modules/networking/transport.md) (`euc_tls`); TELE-03.

**Built (review, on the recommended option; the ruling is still a person's).** Stay on ring:
`euc_tls::provider()` builds ring's provider under an `#[allow(deprecated)]` held to that one
call, with TELE-03's revisit conditions in its comment; rustls moves to 0.23.49 (the floor in
`engine/Cargo.toml` and `Cargo.lock`). No behaviour, cipher suite or key exchange changes: the
provider is the same struct. ring's provider cannot be built without the deprecated function
(its random and key providers are private), so the other two ways to stay on ring are a fork or
a pin below 0.23.48, which would hold back rustls' security fixes. Checks: `cargo clippy -p
euc_tls --all-features --all-targets -D warnings`, `cargo test -p euc_tls --all-features`, `cargo
deny check` (advisories, bans, licences, sources ok). **Ruling (delegated, Decision Maker, 2026-12-17).** Stay on ring: rustls 0.23.49 with the one
allowed `default_provider()` call in `euc_tls::provider()`; no pin below 0.23.48 (it would hold
back rustls' security fixes) and no other provider (aws-lc-rs is banned; ring also serves wasm32
and the packet AEAD). The deprecation is about post-quantum key exchange, which bounds TLS
(telemetry, online services), not game traffic. Only rustls moves in `Cargo.lock`. Post-quantum
key exchange is filed as TRAN-48.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 4: built in #1100. The delegated ruling of 2026-12-17 recorded: stay on ring, rustls 0.23.49. The base ci's cargo-deny step ran. Post-quantum key exchange is TRAN-48. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### TRAN-41 The dedicated server reads `net.trusted_gateways`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | TRAN-35 | done |

**Goal.** Filed by the PR #1013 review (TRAN-35); scope amended by `reviews/ver34-scope-ruling.md`
(F1). `Endpoint::bind_udp` already gives `EndpointDesc::trusted_gateways` to
`ServerUdpIo::bind_with_gateways`, and `DedicatedServerHost` takes an endpoint the game has already
bound. What is missing is anything that turns the `net.trusted_gateways` session value into that field,
so a gateway beside a server is trusted only by code that sets the field by hand.

**Scope.**
- `EndpointDesc::apply_session` reads `net.trusted_gateways` on a server, in every build (not only
  `tools`), through `relay::parse_trusted_gateways`. It now returns `Result<(), TransportError>`, so a
  value that does not parse refuses to start, naming the setting; a non-loopback entry is still refused
  where the endpoint starts. A client endpoint ignores the value. The `net.allow_insecure` mapping is
  unchanged (TRAN-38 wires its caller).
- `euc_server` gains `bind_server_endpoint(desc: EndpointDesc, addr: SocketAddr, session: &SessionValues)
  -> Result<Endpoint, TransportError>`: `apply_session`, then `Endpoint::bind_udp`. `DedicatedServerHost`'s
  docs say a game's server binds its endpoint through it.
- `net.trusted_gateways` turns `live: true`. It stays `Session`, `restart`, in `LOCKED_CVARS`.

**Tests.**
- A server bound through `bind_server_endpoint` with the setting accepts a relayed frame from the
  listed loopback address, and counts one from another loopback address in `relay_untrusted`.
- A value that does not parse, and a non-loopback entry, each refuse to start and name the setting.
- A client endpoint given the value ignores it; a direct client from an unlisted address still connects.
- `cargo test -p euc_transport`, `cargo test -p euc_server`, `cargo run -p xtask -- check-settings`,
  `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review (delegated review is enough).

**Spec.** [transport.md](../../modules/networking/transport.md) ("Relay framing"); update its
Implementation status and the transport row of `progress.md`.

**Built.** As scoped. `apply_session` reads the list into `trusted_gateways` and refuses a bad one by name; a non-loopback entry is refused there already, since `parse_trusted_gateways` checks loopback, and `Endpoint::new` still checks again. `euc_server::bind_server_endpoint` applies the session and binds; `euc_server` takes `euc_reflect` for `SessionValues`. Tests: `a_server_session_sets_its_trusted_gateways_and_refuses_a_bad_list` (euc_transport) and `euc_server/tests/gateways.rs` (2). `xtask ci` was not run whole, per the project's CI policy; the PR's gate log lists the targeted steps.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 1: MARK; built in #1041 (`957b5c311`), reviewed in `reviews/tran41-pr1041-review.md` (its conditions met); its gate `ci-logs/p4w/pr1041-gate-804ab620c.log` at the PR's head; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### TRAN-42 The WebTransport gateway reads the game's saved `net.gateway.*` values

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | TRAN-35 | done |

**Goal.** Filed by the PR #1013 review (TRAN-35). `euc-webtransport-gw` takes its limits as flags
whose defaults equal the settings' defaults. It reads the game's saved `net.gateway.*` values
instead (flags still override), and those settings turn `live: true`.

It also reads the server's `net.mtu_floor` (#1041 review C5). A relayed connection is held at
that floor (KERN-45), so a game that sets it above a session's `maxDatagramSize`, or a browser that
reports less than it (`MIN_WEB_DATAGRAM` lets one as low as 1,000 open), would lose every
full-size packet at the gateway with no error. The gateway refuses such a session at open and
counts it, with a log line naming both sizes.

**Done when.** A test starts the gateway from saved values and its limits follow them; a test
opens a session whose `maxDatagramSize` is below the floor and the gateway refuses and counts it;
`cargo run -p xtask -- ci`.

**Spec.** [transport.md](../../modules/networking/transport.md) ("WebTransport gateway").

**Built.** `GatewayConfig::from_saved` reads the game's saved transport values (its `config/transport.ron`) and applies every `net.gateway.*` key and the server's `net.mtu_floor` (`GATEWAY_KEYS`), each checked against its declaration in `transport.settings.ron`; a value the declaration refuses fails by key, and the file's other keys are the server's and are left alone. `euc-webtransport-gw --settings <file>` reads it first, whatever the flags' order, and flags override (`--origin` given at all replaces the saved list; `--mtu-floor` is new). The net.gateway settings are `live: true`. The floor: `GatewayConfig::mtu_floor`. After a session is accepted, `check_datagram_size` refuses it when its largest datagram toward the browser (`Connection::max_datagram_size`) is below the floor, or when it carries none; the refusal is counted in `refused_datagram_size` (also on the stats line) and logged naming both sizes, and the session is closed. So that a session can carry floor-sized datagrams from its first packet, the gateway's QUIC starts its path MTU at the floor plus `DATAGRAM_OVERHEAD` (64 bytes; 1264 at the default floor). A path that cannot carry that falls back through quinn's black-hole detection, and its sessions then drop the server's full-size datagrams, counted. Tests: `the_gateway_starts_from_the_games_saved_values` (every key, the QUIC config's initial MTU, defaults with nothing saved, refusals by key) and `a_session_below_the_floor_is_refused`; the loopback test (`a_browser_session_reaches_the_server_with_its_real_address`) passes with the new initial MTU. Not tested end to end: a session refused at open over QUIC, since a test client cannot make its own datagram size smaller than the gateway's view of it; `xtask web-net` (headless Chrome through the gateway) is the check that a browser session still opens at the default floor, and it runs in the next full CI.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 6: MARK WITH CARRY (VER-23: a browser session over a real network); built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `the_gateway_starts_from_the_games_saved_values` and `a_session_below_the_floor_is_refused` pass in the base, and its browser net smoke, headless Chrome through the gateway at the default floor, connected and synced in 291 ms with the page's `max_datagram=1211` over `mtu_floor=1200` and the gateway's stats line at `refused_datagram_size=0`; transport rule 3's review of the larger handshake packets is the #1057 review's; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### TRAN-43 The WebTransport gateway's image and cluster sidecar

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | TRAN-42, ONLN-31 | done |

**Goal.** Filed by the PR #1013 review, carrying crate ruling C1 (`reviews/tran35-crate-ruling.md`);
design ruled in `reviews/tran43-design-ruling.md`. The gateway ships as an image and runs as a
second container of each dedicated server pod, on the pod's loopback, with its certificate from the
cluster. Kubernetes has no pod open-file field, so the gateway raises its own soft limit to
`net.gateway.max_ports` plus 64 within the hard limit (R1), logs it, and refuses to start below it.

**Scope.**
- The gateway: on unix, `getrlimit`/`setrlimit` through `rustix` (approved in the ruling) raise the
  soft limit to `min(max_ports + 64, hard)`, never lowering it or touching the hard limit; the
  check reads `getrlimit` on every unix; one start line logs before, after, hard and need.
- The image, packed as the services' are, by digest.
- The Fleet template: a `gateway` container (same securityContext as the server, no
  service-account token) on a Dynamic UDP Agones port named `gateway`; `container: server` for
  the `game` port and the `GameServer`; the gateway's key from its own Secret, copied by
  `euc-keycopy` into its own memory emptyDir that only the gateway mounts.
- `fleet_fixture --gateway <ip>` trusts that relay source.
- The fixture's agent (`euc_online::agones`, `public_addr`) and the cluster test's
  `check_allocation` read the port named `game`; the services already do (ONLN-31).
- `euc-local-certs` issues a P-256 leaf valid 13 days for the node's address; `up.sh` writes its
  SHA-256 to `cluster.env`.
- `web_net`'s page gains a fleet mode (the fixture's protocol and layout); `xtask web-net` gains a
  cluster mode that joins through the online services with
  `join_session_over(session, PlayTransport::WebTransport)` and opens the allocation's
  `web_gateway`, pinned by hash, with the token in the URL fragment only.

**Done when.** On the local cluster, a session's join through the online services allocates a
fixture server whose pod runs the gateway image by digest; the allocation's `web_gateway` is
`https://<node address>:<gateway port>/play` and is the URL the page opened; the page joins through
the gateway and the fixture admits it relayed from the relay source with no relay fault, then the
session ends and Agones removes the server; the gateway's log shows an open-file soft limit of at
least `max_ports + 64` and its stats line shows the session with no refused or dropped datagram; no
container but Agones's sidecar holds a service-account token, the gateway holds no connect-token
key, and no log holds the token, a session key or the TLS key; a test raises a lowered soft
limit and refuses a hard limit below need; the default `xtask web-net` still passes;
`cargo run -p xtask -- ci`.

**Spec.** [transport.md](../../modules/networking/transport.md) ("WebTransport gateway": the
"Ports" bullet's limit sentence is corrected);
[web-play.md](../../web-play.md) ("Online"); `euc_online_svc/cluster/README.md`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep6-ruling.md` row 1: MARK WITH CARRY (VER-20: the open-file raise under a real container runtime; VER-23: a browser join through a cluster gateway over a real network); built in #1065 (`7e5a15650`, the squash of PR head `bd445eab1`, which is the code commit `150b5c6fe` with main merged in cleanly), design ruled in `reviews/tran43-design-ruling.md`, reviewed in `reviews/p4w-pr1065-review.md` (APPROVE WITH CONDITIONS; C1 to C7 met on main: C1 by the cluster run and the targeted gate at `150b5c6fe` with a clean tree, C2 to C6 in the code, C7 in the settings comment and the squash's message); the cluster run (`ci-logs/p4w/tran43/final/`: `up.sh`, `cluster_services` 6 of 6, `cluster` 2 of 2, and `xtask web-net --cluster`: the page opened the allocation's `web_gateway`, connected in 380 ms through the gateway image by digest, relayed from the relay source with no relay fault, the session ended and the server was released, the gateway's soft open-file limit 20,000 after (kind's runtime gives it, so not raised), and no token, session key or TLS key in seven logs, each non-empty); `a_lowered_soft_limit_is_raised_and_a_low_hard_limit_refuses`, the gateway's 12 unit tests, the seven `web_net_cluster` tests, `web_net::tests::the_arguments_parse` (`--cluster` refuses `--allow-missing`) and `agones::tests::the_game_server_reply_is_read` (ports by name, a lone `gateway` port refused) pass in the base, and its browser net smoke (the default `xtask web-net`) connected and synced; how a deployment names its gateways stays an Open question for a person (online-services spec); on main `7e5a15650`'s full ci (`ci-logs/dm/main-7e5a1565-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the "test without default features" step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0). Every dependency is `done`.

### TRAN-44 The WebTransport gateway wipes its key file

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | TRAN-35, ONLN-27 | done |

**Goal.** Filed by `reviews/p4m-pr1028-review.md` (condition 3a). The gateway reads its
deployment key PEM with `std::fs::read` (`euc_webtransport_gw/src/main.rs`, `run`) and never wipes
it, and it is the production key's path. Read the key file into a capped buffer that never moves
and is wiped on drop, as `euc_online_svc::tls` does (ONLN-20), and have `QuicServerTls::from_pem`
(`euc_tls/src/quic.rs`) parse through `euc_tls`'s `KeyDer` (ONLN-27), so its DER wipe is
`euc_tls`'s own and tested rather than a rustls internal. No change to the TLS config, the
certificate or the provider.

**Tests.** An oversized key file is refused after a bounded read; the key file's buffer and the
DER `QuicServerTls` parses are wiped (a test-only hook, as ONLN-27's).

**Spec.** [transport.md](../../modules/networking/transport.md) ("WebTransport gateway").

**Built.** `euc_webtransport_gw::PemFile` reads the key and certificate files: one buffer sized for the most it reads (`MAX_PEM_FILE_BYTES`, 64 KiB, plus one), so it never moves, a larger file refused after a bounded read, and the buffer wiped on drop through `zeroize`, as `euc_online_svc::tls` does (ONLN-20). `QuicServerTls::from_pem` parses the key through `euc_tls`'s `KeyDer` (ONLN-27; now `pub(crate)` in `stream.rs`, under `server`, which `quic` turns on): ring's signer is built from a borrow of that buffer and it is wiped when it drops, and the config is the one `with_single_cert` built (the same key check, a single certificate through `SingleCertAndKey`, the same provider, TLS 1.3 only, no early data). Tests: `the_key_file_is_read_bounded_and_wiped` (the buffer read is the buffer wiped, in full, at its one capacity; a 256 KiB file is refused after reading 64 KiB and one byte, wiped) and `the_quic_server_wipes_the_key_buffer_it_parsed` (the DER parsed is the DER wiped; a key for another certificate is refused as before and wiped).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 7: MARK; built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `the_key_file_is_read_bounded_and_wiped` and `the_quic_server_wipes_the_key_buffer_it_parsed` pass in the base, and the browser net smoke's Chrome handshake ran through `QuicServerTls::from_pem` and its `KeyDer`; transport rule 3's review of the key parsing is the #1057 review's; the review's F4 (more QUIC-path negative tests) does not hold it; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### TRAN-45 The gateway's relayed MTU and its floor checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | TRAN-42 | todo |

**Goal.** Filed by `reviews/p4w-pr1057-review.md` (F1). TRAN-42 starts each WebTransport
session at the floor plus the gateway's 64 bytes and refuses a session that cannot carry the
floor. F1's main point: pass the gateway session's datagram limit to the server in the relay
framing, and hold the relayed connection at min(floor, the session's limit), but never below
`MIN_WEB_DATAGRAM`, instead of refusing it. Then a player on a 1280-byte path plays rather than
being refused (`reviews/done-sweep/sweep4-ruling.md` row 6 relies on this case). Also left: the
gateway should refuse to start when `net.mtu_floor` plus `DATAGRAM_OVERHEAD` passes 1452 (the
largest datagram a 1500-byte path holds over IPv6), since every session would then be refused;
`--mtu-floor` should be checked against the setting's range as the saved value is; and the
defaults test should hold `GatewayConfig::default().mtu_floor` against its declaration in
`transport.settings.ron`. Sized M because the relay framing changes on both sides.

**Tests.** A session whose datagram limit is below the floor but at least `MIN_WEB_DATAGRAM`
opens, the server sends at that limit, and nothing is refused; the relayed connection's MTU
follows the session's; a session below `MIN_WEB_DATAGRAM` is still refused; a floor past the
limit stops the gateway at start with a message naming both numbers; `--mtu-floor` out of range
is refused; `GatewayConfig::default().mtu_floor` equals the setting's declared default.

**Done when.** The named tests pass, and so do `cargo run -p xtask -- web-net` and the full
`cargo run -p xtask -- ci`.

**Spec.** [transport.md](../../modules/networking/transport.md) ("WebTransport gateway").

### TRAN-46 Negative tests for the QUIC server's key

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | TRAN-44 | todo |

**Goal.** Filed by `reviews/p4w-pr1057-review.md` (F4). TRAN-44 builds `QuicServerTls::from_pem`'s
signer from a wiped key buffer and checks that the key matches the certificate. Its tests cover
a good pair and the wipe. Add the refusals: an empty key file, and a key the ring provider
refuses (a key of an unsupported kind), each refused with an error that names no key bytes and
still wiping the buffer it parsed.

**Done when.** The two tests pass, and so does `cargo test -p euc_tls --features quic`.

**Spec.** [transport.md](../../modules/networking/transport.md) ("WebTransport gateway"); TLS
(`euc_tls`).

### TRAN-48 Hybrid post-quantum key exchange in `euc_tls`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TRAN-40 | done |

**Goal.** Filed by TRAN-40's ruling (Decision Maker, 2026-12-17). `euc_tls` offers hybrid
X25519MLKEM768 first, keeping ring's provider: a `SupportedKxGroup` of ring's X25519 and a
RustCrypto `ml-kem` (MIT OR Apache-2.0) placed first in the provider's `kx_groups`, on native
and wasm32. **Needs a crate ruling** for `ml-kem` before any code. Taken sooner if rustls 0.24
drops ring.

**Ruling (2026-12-20, `reviews/tran48-ruling.md`).** Decision Maker, on Ollie's delegation: not
blocked. Add RustCrypto `ml-kem` 0.3.8 (features `zeroize` and `hazmat` only, wrapped to `euc_tls`)
and build X25519MLKEM768 (RFC 10024) in a private `kx.rs` on top of ring's provider, first in
every config's groups, TLS 1.3 only. On wasm32 a browser build links no TLS and no `ml-kem`; a
browser's own TLS is offered the hybrid by the gateway's `QuicServerTls`. The rustls 0.24 move is
TRAN-49.

**Done when.** The crate ruling is recorded; a handshake against a peer offering only
X25519MLKEM768 and one offering only X25519 both pass; browser builds link neither TLS nor
`ml-kem` (`xtask check-server`), `euc_tls --no-default-features --features aead` checks for
`wasm32-unknown-unknown` with no `ml-kem` in its tree, and the gateway offers the hybrid to
browsers; `cargo run -p xtask -- ci` passes with cargo-deny.

**Spec.** [transport.md](../../modules/networking/transport.md) (`euc_tls`); TELE-03, TRAN-40.

**Built.** As ruled. `engine/Cargo.toml` adds `ml-kem = { version = "0.3.8", default-features = false, features = ["zeroize", "hazmat"] }`; `Cargo.lock` adds `ml-kem` 0.3.8, `kem` 0.3.0, `module-lattice` 0.2.7, `keccak` 0.2.4, `sha3` 0.12.0, `shake` 0.1.0 and `sponge-cursor` 0.1.0, and bumps `cpufeatures` 0.3.1 to 0.3.2, and nothing else moves (`crypto-common` gains its optional `rand_core` edge). `deny.toml` wraps `ml-kem` to `euc_tls` and allows exactly its `zeroize` and `hazmat` features; `prefer-post-quantum` and the aws-lc-rs bans stay. `euc_tls/src/kx.rs` (private) is the group: the client's share is the ML-KEM-768 encapsulation key then X25519 (1,216 bytes), the server's the ciphertext then X25519 (1,120), the secret ML-KEM's 32 bytes then X25519's; the classical half is rustls's ring X25519 group, also exposed through `hybrid_component`; the server runs FIPS 203's encapsulation key check and `encapsulate_deterministic` on 32 bytes from ring's `SystemRandom`; every length is checked before any split; the seed, `m` and the ML-KEM key are wiped on a best-effort basis (copies inside `ml-kem` and from moves are not; `kx.rs`'s header says which). `provider()` sets `kx_groups` to X25519MLKEM768, X25519, P-384, P-256, with the one `#[allow(deprecated)]` kept until TRAN-49. `ml-kem` is in `xtask check-server`'s `NO_WEB_TLS`. `ci/code-pins/allow.ron` gains two rows for `kx.rs` (the group's static and the client's X25519 half), which its check requires. One reading: the ruling gives `client` and `server` `dep:ml-kem` (and `client` `dep:zeroize`) but not `dep:ring`, yet rules ring's `SystemRandom` for the randomness, which `euc_tls` can name only as a direct dependency; both features therefore also take `dep:ring`, which rustls's `ring` feature already links, so the tree and `Cargo.lock` do not change for it, and `aead` still links no `ml-kem`. Tests: in `kx.rs` the group's name (0x11EC) and TLS 1.3 only, the layout taken apart by hand (the client's decapsulation key opens the ciphertext to `secret[..32]`, X25519 gives `secret[32..]`), the X25519 half alone, every listed wrong length on both paths, an encapsulation key failing the modulus check (all `0xff`, and one coefficient of 3,329), a small-order X25519 half on both paths, and a seeded sweep of 10,000 shares through each path (wrong lengths refused, none panics); in `kx_acvp.rs` NIST ACVP-Server's ML-KEM-768 keyGen tcId 26 and encapDecap tcId 26 (commit `65370b8`, the commit `ml-kem` 0.3.8's own tests name), decapsulating the vector's ciphertext again, and implicit rejection (a flipped byte gives another key and no error); in `stream.rs`, in memory, both sides ours (hybrid, no retry), a hybrid-only peer both ways, an X25519-only peer both ways with no retry, P-256-only and P-384-only servers after one HelloRetryRequest, a client listing the hybrid but sending only an X25519 share retried onto the hybrid by our server, TLS 1.2-only peers both ways on a classical group, a real `ServerConnection` refusing a ClientHello whose hybrid share is one byte short, and `QuicServerTls` and `QuicClientTls` against hybrid-only peers over rustls's QUIC connections. The `#[ignore]`d `interop_cloudflare_negotiates_the_hybrid` was not run: the build container reaches the network only through a TLS-terminating proxy, so it could not reach Cloudflare's own TLS; it is still to run once. Release timings on a 4-vCPU Xeon @ 2.30 GHz (information, no budget row): client `start` 32 µs, server `start_and_complete` 63 µs, client `complete` 46 µs, ring's X25519 `start` alone 19 µs. `xtask ci` was not run whole, per the project's CI policy; the targeted steps were run. The review (module rule 3) covers all of `kx.rs`, the `provider()` change, and `ml-kem` 0.3.8's `unsafe` blocks (`src/algebra/montgomery.rs`, `montgomery/avx2.rs`, `montgomery/neon.rs`), and those of `keccak` 0.2.4 (`src/lib.rs`, `src/backends/x86.rs`, `x86/times4.rs`, `aarch64_sha3.rs`) and `sponge-cursor` 0.1.0 (`src/lib.rs`, `src/u64_le_utils.rs`), which every hybrid handshake also runs.

**Done.** Crypto and handshake review signed off by delegated agent review (Decision Maker, an AI
model, Claude Opus 5.6, 2026-12-23), on the owner's instruction that approvals go to another agent
where possible. **No person has read this code. The sign-off is the Decision Maker's, not Ollie's,
and it is not an audit; `ml-kem` has never been independently audited.** It replaces the statement
in `reviews/tran48-ruling.md` point 5 that a person's review is required before `done`. It covers
only the reviewed `kx.rs` and the locked versions listed in the ruling (point 5a). Accepted risk: a
memory-safety bug in the unaudited `unsafe` SIMD code is not contained by the hybrid. The `euc_tls`
tests also pass on aarch64 Linux under QEMU, with and without SHA-3 instructions.

**Still open (follow-ups, not blocking):** TRAN-50, and before the first public release, check again
for a published `ml-kem` audit.

### TRAN-49 rustls 0.24 and `rustls-ring`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TRAN-48 | blocked: rustls 0.24.0 not released stable |

**Scope.** Outline. Filed by TRAN-48's ruling (`reviews/tran48-ruling.md`, point 6). It starts when
rustls 0.24.0 is released stable. Move `euc_tls` to rustls 0.24 with the `rustls-ring` provider
crate, dropping `provider()`'s `#[allow(deprecated)]`; port `kx.rs` to 0.24's key exchange traits,
with the classical half from `rustls-ring`'s X25519; extend `deny.toml`'s wrappers to
`rustls-ring`.

**Review.** Crypto and handshake changes get a person's review (module rule 3).

**Spec.** [transport.md](../../modules/networking/transport.md) (`euc_tls`); TRAN-40, TRAN-48.

### TRAN-50 Follow-ups to the post-quantum review

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TRAN-48 | todo |

**Scope.** Filed by TRAN-48's delegated review (`reviews/tran48-ruling.md`, point 5a). (1) The server
half of `kx.rs`'s hostile-share sweep uses valid ML-KEM keys with random X25519 halves, so it reaches
encapsulation. (2) An xtask check fails when a locked version listed in point 5a changes without its
review recorded. (3) `cargo test -p euc_tls --all-features` runs once on an Apple silicon Mac.

**Review.** Crypto changes: module rule 3.

**Spec.** [transport.md](../../modules/networking/transport.md) (`euc_tls`); TRAN-48.

### TRAN-51 The gateway flood test's junk reaches the handshake limiter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TRAN-35 | review |

**Scope.** Filed by the daily full check of 2026-12-25 (main `1cc1f0d1f`):
`a_flooding_gateway_session_does_not_stall_another_sessions_join` failed with "the relayed client
never joined (flood true)", then passed alone. It is not load. The flood's junk (`0x80`) reads as a
`ConnectionRequest`, so it empties the flooder's bucket in TRAN-14's handshake limiter. The limiter
has 256 buckets under a key random at bind, so the joiner shares that bucket in 1 bind of 256 and
never joins. In 954 runs of the one test it happened 6 times.

**Built.** The junk is now `Payload` packets for no connection, which the IO threads budget the same
(they parse nothing) and the endpoint drops without the limiter; the test also asserts that no
datagram was dropped by the limiter. No engine code, limit or step count changed. Checked: with both
players on one IP, which forces the shared bucket, the old junk never joins and the new junk joins;
with the trusted gateway's own budget key removed from `server_io`, the test still fails.

**Spec.** [transport.md](../../modules/networking/transport.md); TRAN-14, TRAN-35.

### TRAN-52 The gateway flood test counts paced steps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TRAN-51 | todo |

**Scope.** Filed with TRAN-51. The same test allows the flooded join `quiet.max(3)` steps, each paced
by two 2 ms sleeps. On a busy machine an IO thread can miss a step, and the test fails with "4 steps, 2
alone": 7 of 954 runs beside a build on four cores. Make a step wait for what it needs (the IO thread
has taken the step's datagrams) instead of a fixed sleep, or run the program alone. Do not raise the
limit (`reviews/build51-ruling.md` item 1).

**Spec.** [transport.md](../../modules/networking/transport.md); TRAN-35.

### TRAN-53 Joins from one address are a setting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | TRAN-14 | review |


**Goal.** A hundred players behind one address (a venue, a school, a carrier's NAT) join in seconds, and a server for them
can allow more.

**Found** with the crowd scene (VER-81): the limiter's rate was a constant, 20 a second and 40 at once, and one
budget paid for connection requests and for the answers to challenges. Everybody who waits asks again every 100 ms, so the
requests of those still waiting used up what those with a challenge needed to finish.

**Change.** Two settings, and two budgets of that size for each address: one for requests, one for challenge
answers. A good answer carries a cookie that only this server can have sealed, for that address and port, in the last 10 s;
a bad one costs one failed open and keeps nothing. An address may have up to twice the handshake datagrams handled that it
could before, and an answer never costs more than a request.

**API.** `TransportConfig::handshakes_per_s`, `handshake_burst`; `HANDSHAKES_KEY`, `HANDSHAKE_BURST_KEY`.

**Tests.** `endpoint.rs`, `a_hundred_behind_one_address_all_join_at_the_handshake_rate`: a hundred clients of one address are
all in within about three seconds at the defaults; with one shared budget it takes more than eight. `answers_have_a_budget_of_their_own`: 40
and then 20 a second for answers too, and using up either leaves the other full.

**Settings.** `net.handshakes_per_s` (20, 1 to 1000), `net.handshake_burst` (40, 1 to 1000), server only, live.

**Done when.** The tests pass and the spec names both budgets.

**Built.** As above. On a slow link a join costs about two of the request budget, as the client asks again before the
answer is back.

**Review.** A handshake change: `reviews/crowd-ruling.md`.

### TRAN-54 IO inboxes sized for the server's tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | TRAN-19 | review |

**Goal.** A server at 30 Hz holds as many connections on an IO thread as one at 60.

**Found** with NETC-64. The endpoint takes each IO thread's inbox once a tick, and `io_slots` sized them for 60 ticks a
second. At 30 they would have held half the connections, and shown it only as dropped datagrams.

**Change.** `TransportConfig::server_tick_hz` (60) replaces `IO_DRAIN_HZ`. Only the room for connected peers grows; the flood
budgets stay fractions of `BASE_INBOX`. It is no `net.*` setting, because the kernel's rate decides it. Netcode's
server plugin, which knows the real rate, refuses an endpoint whose threads were sized for a faster one. At 30 Hz and the
default rate `MAX_IO_SLOTS` cuts an inbox past 117 connections a thread (232 that send once a frame at 1,000 fps), with the
warning as before.

**Tests.** `server_io.rs`, `a_slower_server_has_room_for_a_longer_tick`; `euc_netcode`,
`a_server_with_inboxes_for_a_faster_tick_is_refused`.

**Settings.** None.

**Done when.** The tests pass and the spec says what sizes an inbox.

**Built.** As above. 100 connections on one thread at 30 Hz: 7,004 slots, 10.5 MB, where 60 Hz takes 3,704.

**Review.** `reviews/tick-rate-ruling.md`.

### TRAN-55 The game's traffic through a store's relay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ONLN-34 | todo |

**Goal.** A player joins a server that has no open port, and neither sees the other's address.

**Scope.** Outline; expand before starting. Filed by `reviews/steam-joining-ruling.md`. A `DatagramIo` that carries MNP's packets
in a store's messages (Steam's relay first).
- Peers get stand-in IPv6 addresses whose first 64 bits differ for each player, so the per-source limits hold: `fd`, three fixed bytes and
  the 32-bit account number, then the full id. Real packets from that range are dropped.
- The MTU stays at its floor until someone has measured what the relay does with 1,200-byte packets.
- The store is on one thread and the endpoint may not be: bounded queues between them, pumped before the poll and after the flush.
- Direct and relayed players on one server.

**Spec.** [transport.md](../../modules/networking/transport.md), NAT traversal and relays.

## Module rules for implementers

1. The core stays sans-IO with an injected clock; tests are deterministic.
2. Every decode path rejects hostile bytes without panic.
3. Crypto changes and handshake changes get a person's review.
4. Servers build without window or input device code.

### TRAN-47 Noise IK for listen servers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TRAN-10 | todo |

**Scope.** Outline. Filed by the PR 1087 ruling (`reviews/p4-architect-questions-2026-12-15-ruling.md`). A listen server or LAN host with no
backend to mint connect tokens authenticates and keys its connections with a Noise IK handshake
(packet types 8 to 15, which TRAN-10 left free), so NETC-09's `PeerToPeer` rollback can leave
loopback and dev tokens. Until this lands, P2P stays on loopback and dev tokens,
`netcode.rollback.topology`'s `p2p` choice is not live, and the host's relay has no authority.
The expansion decides the crate (`snow` is the spec's candidate; its licence and AGENTS.md line
land with it), how the host's static key reaches the joiner (LAN discovery, invite code), the key
store and its rotation, replay and rate limits on the handshake, and the fuzz target. Networking
and crypto code: a person reviews it.

**Spec.** Transport: the Noise IK path (Security, listen servers and LAN), Task slicing step 4,
and the `snow` row of the third-party table.
