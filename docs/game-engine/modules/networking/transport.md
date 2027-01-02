# Transport (`euc_transport`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-12-11 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | networking |
| Layer | L2 Engine services |
| Crate(s) | `euc_transport` (the protocol, IO, and in v1 the network conditioner; first, since the budget table's benches are its own), `euc_webtransport_gw` (L5, `service`: the WebTransport gateway beside a dedicated server, TRAN-35), `euc_transport_macros` (`#[derive(NetCodec)]`, re-exported by `euc_transport`), `euc_transport_attrs` (the `net` key table, value parser and codec plan, shared by the derive and the runtime parser), `euc_tls` (L0: TLS for every module, rustls with the ring provider, the platform verifier, PEM roots, blocking client streams, server configs and self-signed certificates; TELE-03), `euc_transport_quic` (QUIC control streams, feature-gated, planned), `euc_net_sim` (load generator and soak harness, `tools`/dev only, planned) |
| Depends on | [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [platform](../core/platform.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md) |
| Used by | [replication](replication.md), [prediction-lag-compensation](prediction-lag-compensation.md), [online-services](online-services.md), [telemetry-liveops](../build-ops/telemetry-liveops.md), [anti-cheat](anti-cheat.md) (packet counters), editor-shell (studio) (PIE loopback), [verification](../ai-tooling/verification.md) (soak bots) |
| Phase first needed | P3 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_transport` v1 (L2), an in-house sans-IO stack with no bootstrap crate. `Endpoint` (client or server) owns a `DatagramIo` and a connection table indexed by the low bits of the 24-bit connection id. The MNP v1 packet format: an 8-byte plaintext header, a 10-byte encrypted ack header (ack, 32-bit ack field, send time and ack delay in quarter milliseconds) and a 16-byte tag, 34 bytes in all; 64-bit sequences travel as their low 32 bits and are rebuilt by the receiver. Handshake as specified: netcode.io-style `ConnectToken`s (`TokenMinter` mints them; the private part is sealed with XChaCha20-Poly1305 under the server-shared key and bound to the protocol id and expiry), requests padded to 1,200 bytes, a stateless challenge cookie sealed under a per-process key and bound to the client address, a challenge response carrying the channel `layout_hash`, then `Connected` with the server's opaque `server_info`; `Denied` says `ServerFull` or `ProtocolError` (and, since INPUT-09, `LayoutMismatch`, below). Tokens are refused when expired, unopenable, longer-lived than `net.token_expiry_s`, minted for another server address, or already used from another address (a single-use cache). Packets are sealed with ChaCha20-Poly1305 (ring's since TRAN-11, below); the nonce is the 64-bit sequence plus packet type and direction, and a 1,024-entry replay window rejects duplicates before decryption. Keep-alives after `net.keepalive_ms` idle, timeouts after the token's or `net.timeout_s`, graceful disconnects sent three times with a `DisconnectReason`, and short IP bans. Channels: up to 16 `Unreliable`, `Sequenced` and `Reliable { ordered }` channels in a `ChannelLayout` with priorities. Reliability per message on packet acks: resends after `srtt + 4·rttvar` (RFC 6298, at least 33 ms), duplicate suppression, a 1,024-fragment ordered window per channel, fragmentation and reassembly of reliable messages up to 256 KB, `WouldBlock` past `net.reliable_unacked_cap_kb` or `net.reliable_arena_kb`, unreliable messages over one packet refused with `TooLarge`. `is_acked(MessageId)` plus `acked` and `lost` lists in `TransportEvents` for replication's baselines. The scheduler fills up to four MTU-sized (`net.mtu_floor`) packets per connection per flush from resends, then reliable, then sequenced and unreliable messages, by channel priority with equal priorities taking turns, inside a token-bucket send budget (`set_send_budget`); stale unreliable messages are dropped after one flush. `TransportStats`: smoothed RTT, variance, 10 s minimum RTT, RFC 3550 jitter, loss over 5 s, byte rates, per-channel counters, malformed and replayed packets, IP/UDP overhead counted apart. Delay-based congestion control (`net.cc.enabled`, `net.cc.queue_delay_ms`): three samples of queuing delay over the threshold cut the ceiling by 15%, under 5 ms it grows 5% a second to the budget, random loss alone never lowers it, with a 16 KB/s floor; `available_bandwidth` reports it. IO: `UdpIo` over the platform's new portable non-blocking sockets (`euc_platform::open_udp`), `LoopbackNet` in memory, `loopback_pair`, and `ConditionedIo` around either. `NetConditioner` with per-direction latency, normal or Pareto jitter, random or Gilbert-Elliott loss, duplication, reordering, bandwidth caps with a drop-tail queue, scripted outages, the five named profiles and a seeded stream; `TransportConfig` reads a `net.conditioner` profile name. Bit packing re-exports `euc_math`'s `BitWriter`/`BitReader` and adds the `NetCodec` trait with a delta default. `#[derive(NetCodec)]` (TRAN-01, done) in `euc_transport_macros` writes structs, tuple structs and enums field by field in declaration order, quantising fields with `net.range`, `net.bits` and `net.precision` keys, skipping `#[reflect(skip)]` fields, and writing a per-field changed mask in `encode_delta`; keys are checked at compile time with spans. `euc_transport_attrs` holds the key table, the canonical-text parser and the codec plan, shared with the runtime parser `net_field_codec`/`net_plan` over `FieldInfo::attrs`, and `check_net_plan` shows a derived type and its `TypeInfo` agree. `NetCodec` gains `MAX_DELTA_BITS`, and `i8`/`i16` get full-width impls. Tests: the wire golden, round trips per shape, 10,000 random values per quantised codec, deltas, random and truncated input, no allocation in encode or decode, the agreement check, `compile_fail` doctests for each key error, and `bench_bitpack`. Per-address rate limits on handshake packets (an IPv6 source keyed by its /64 since TRAN-14, below). `TransportConfig` reads the live `net.*` settings; `net.io_backend` accepts automatic and portable. The `euc.net.transport.*` metrics register with diagnostics' `MetricRegistry` (`Endpoint::register_metrics`, `publish_metrics`). `TransportPlugin` polls in the kernel's `NetReceive` phase and flushes in `NetSend`. Insecure dev tokens exist only with the `tools` feature, as a parameter of the server endpoint (`CryptoConfig::insecure_dev`), never read from settings; `net.allow_insecure` is a `Session` setting that `EndpointDesc::apply_session` maps from a session's own values, in a `tools` build only (TRAN-29, done); it is not `live` until a tools session's server endpoint calls `apply_session`, since nothing outside the crate's tests does yet, so `session_open` refuses it (TRAN-37, done); wiring the caller is TRAN-38; the other ten `net.*` settings the crate reads are live. Tests: handshake in two round trips, exactly-once delivery on both reliable channels under 20% loss with reordering, sequenced and unreliable guarantees under duplication, a 256 KB message, timeouts and keep-alives, token expiry, replay and foreign tokens, RTT convergence, random and tampered datagrams with no panic, server full, layout mismatch, ack and loss reports, budget and congestion behaviour, identical traces for one seed, real UDP, and a per-packet cost check. A loopback demo runs a server and two clients at 60 Hz for ten seconds with input frames (three per packet) and a toy state over a 40 ms, 2%-loss conditioned loopback and over real UDP: every input tick arrives, snapshots never go backwards, reliable events arrive in order, about 3.9 KB/s up and 3.3 KB/s down per client, and the same seed gives the same run.

**Done (packet log, dissector and agent surface, TRAN-06, done).** Each connection keeps a `PacketLog` ring of its last 2 s of packets when `net.packet_log` says its endpoint should (`server`, the default, or `all`; `off`), capped at 4,096 entries (about 480 KiB). Only packets sealed with the connection's traffic keys are logged, right after they are sealed or opened: `Connected`, payloads, keep-alives and disconnects. Handshake packets, which carry connect tokens and cookies, never reach it, and no key does. An entry holds the time, direction, full sequence, datagram size, type, flags, the ack header's ack and ack bits, a message count per channel and, for payloads only, the first 64 plaintext bytes of the message blocks. `Connection::packet_log` and `packet_log_dump` read it; `Endpoint::packet_log(id, window)` reads a live connection's or, after it closes, the dump kept for each of the last 8 closed connections (`closed_packet_logs`). `PacketLogDump::to_bytes` writes the binary `MNPL` dump (magic, version 1, connection id, layout hash, then the entries little-endian) and `from_bytes` reads it, refusing truncated, trailing, newer or inconsistent bytes without panicking. `dissect` prints a dump packet by packet with channel names from the layout, and each message whose header falls in the kept bytes (channel, id, fragment, length, how much was kept). The `net_*` agent surface (`NetSurface`, behind `tools`, registered by `euc_engine_mcp`) has `net_list_connections`, `net_stats`, `net_channel_layout`, `net_list_profiles` (`world.read`) and `net_packet_log` (`capture`; headers by default, payload bytes on request) over the endpoints a host attaches. `net.packet_log` is live. Tests: a dissector golden for a recorded loopback session (`tests/golden/packet_log.txt`), both ends' dumps agreeing packet for packet and reading back, the setting choosing which ends log, the 2 s window on a live connection, a scan of every dump, its dissector text and the tools' output (raw and as hex) for the token's keys, its sealed private part and its `user_data` join token, the dump reader under truncation and byte flips, and the surface's contract and call tests.

**Done (`euc_tls`, TELE-03, done).** `euc_tls` (L0, shared, no `euc_*` dependency) is TLS for every module: `rustls` 0.23 (0.23.49 since TRAN-40, done: ring's provider is deprecated there for lacking post-quantum key exchange, and its one call is allowed) with the `ring` provider passed explicitly (never a process default; `aws-lc-rs` is banned), TLS 1.3 and 1.2. Since TRAN-48 (done by delegated agent review, read by no person; reviews/tran48-ruling.md) every config, client and server alike (`TlsClient`, `TlsServer`, `AsyncTlsServer`/`AsyncTlsClient`, `QuicServerTls`/`QuicClientTls`), offers the hybrid post-quantum key exchange X25519MLKEM768 (RFC 10024) first, then X25519, P-384 and P-256: a private `kx.rs` group of ring's X25519 and ML-KEM-768 from RustCrypto `ml-kem` 0.3 (features `zeroize` and `hazmat` only, used nowhere else), TLS 1.3 only, with the server's FIPS 203 encapsulation key check, ring's `SystemRandom` for its randomness, and its seeds and secrets wiped on a best-effort basis (copies inside `ml-kem` and from moves are not). Browser builds link neither TLS nor `ml-kem` (`xtask check-server`); the gateway's `QuicServerTls` offers the hybrid to browsers. The `aead` feature does not link `ml-kem`. Under `client` (default), `TlsRoots::{Platform, Pem}` and `TlsClient::connect(server_name, TcpStream)`, which finishes the handshake before it returns, so a refused certificate fails there; `Platform` is `rustls-platform-verifier` (the OS trust store). Under `server`, `TlsServer::from_pem` and `self_signed(names)` through `rcgen`. `TlsStream` is `Read + Write` and blocks as its `TcpStream` does, so it runs only on IO threads and jobs. No rustls type is in its API. Telemetry's HTTPS upload is its first user; TRAN-05 adds `TlsRoots::Pinned` and the client half of the `quic` feature, whose server half (`QuicServerTls`, the WebTransport development certificate) TRAN-35 added. Tests: a PEM root connects and carries bytes; an untrusted certificate, another name and the OS store each refuse a test certificate at connect; bad PEM is a config error and no key is printed. Under `tokio` (ONLN-18; only `euc_online_svc` may turn it on, and `xtask check-server` refuses a server or client crate that asks for it), `AsyncTlsServer` (`from_pem`, `accept`, `info`, and `replace`, which swaps the pair only after the new key matches the new leaf) and `AsyncTlsClient` (PEM roots only, an IP literal checked against the IP SAN) over `tokio-rustls` with default features off and no early data; a client stream's `peer_cert_info` gives the server certificate's fingerprint and notAfter; still no rustls type in the API. Under `server`, `LocalCa` (a CA limited to path length 0 that issues server leaves, valid about 90 days for the CA and 30 for a leaf, from five minutes back, and `from_pem`, which checks a stored pair by issuing and verifying a probe leaf) is for local clusters and tests (ONLN-18).

**Done (path MTU discovery, TRAN-03, done).** Each connection probes for a larger datagram in each direction, DPLPMTUD-style (RFC 8899): a probe is a keep-alive padded to the size under test and flagged `FLAG_PROBE`, so the receiver skips the padding. Each search probes `net.mtu_max` first, so a clean path takes one probe; if that is ruled out, it binary-searches between the largest size acked and the smallest not yet ruled out, from `net.mtu_floor` up. One probe is in flight at a time, and a probe goes out only when the whole probe fits in the send budget's spare bytes, so a saturated connection's search waits. A size is ruled out after three lost probes, but a probe loss counts only when a packet sent after the probe was acked first; a probe lost while nothing got through (an outage) is inconclusive and the size is probed again. The search stops within 8 bytes and starts again after 600 s in case the path grew. No probe goes out before the connection's first data round-trip sample, for at most 1 s after it became connected (TRAN-31, done): a probe is acked without a sample, so one in the first flush could be the newest packet the peer's first ack names. A probe is not a keep-alive for idle timing, since the path may drop it. Lost probes are not packet loss: they do not count in `packets_lost` or the loss ratio and do not cut congestion control. Three lost packets above the floor, with none as large acked in between, drop the connection back to the floor at once; the floor is then confirmed, and the search restarts a second after a packet sent after the fallback is acked. Fragments and unreliable messages stay sized for the floor, so a path that shrinks never strands a queued message; only how much fits in one datagram grows. A large reliable message gains nothing from a larger path yet: its floor-sized fragments still go one per datagram, and only small messages coalescing beside a fragment benefit (see the note under Risks and open questions). `mtu` is this endpoint's send direction; the peer searches its own path and may differ. Probes count in `bytes_sent` but not `packets_sent`. `Connection::mtu` and `TransportStats::mtu` give the size in use, with `pmtu_probes_sent`, `pmtu_probes_lost` and `pmtu_fallbacks`. `LinkModel::max_datagram` drops datagrams above a path size (counted as `LinkStats::too_big`), and `Endpoint::set_conditioner` switches a conditioner at run time. `net.mtu_max` is live. Tests: `path_mtu_discovery_reaches_the_ceiling_on_a_clean_path` (1452 with one probe), `path_mtu_never_exceeds_a_capped_path` (1,300-byte path with 2% loss: no data datagram is ever cut), `path_mtu_falls_back_when_the_path_shrinks` (both ends), `an_outage_does_not_pin_the_path_mtu_low` (3 s and 5 s outages, both ends back at 1452), `a_saturated_sender_never_probes_and_an_idle_one_does`, `a_path_probe_is_a_flagged_keep_alive_padded_to_its_size` (pins the wire encoding), and the search's unit tests.

**Done (MNP first byte and wire revision, TRAN-10, done).** The header's first byte is `0b10`, a 4-bit packet type and two flags (`FLAG_ACK_VALID`, `FLAG_PROBE`), so every MNP datagram starts with a byte in `0x80`–`0xBF`; the header stays 8 bytes and types 8 to 15 are free for Noise IK and relay packets. `wire::is_mnp_first_byte` classifies every received datagram before bans, rate limits or parsing: anything else, an empty datagram included, raises `EndpointCounters::foreign_datagrams` and is dropped, never counted as malformed and never given a connection slot. There is no hook for a foreign protocol yet (TRAN-05). `wire::WIRE_REVISION` (1) joins the protocol id in the associated data of connect tokens, challenge cookies, handshake packets and every connection packet, so builds on different wire revisions fail at the token open or the first packet. Tests: every type and flag combination encodes into the range, QUIC long and short headers, a STUN binding request and an empty datagram are counted as foreign without touching the malformed counter, rate limits, bans or slots, and a client, server or token minter on another revision never connects.

**Done (`ConnectionId` reflected, REPL-01, done).** `ConnectionId` derives `Reflect`, so replication's `Owner` component can.

**Done (batched server IO, TRAN-02, done).** `ServerUdpIo`, a `DatagramIo` for servers, opens one UDP socket per network IO thread on one address. With more than one, on Linux and Android only, they form a `SO_REUSEPORT` load-balancing group behind an exclusive probe bind, so a port another process holds still fails to bind; Linux pins each peer to one socket while the group is unchanged, and MNP does not depend on that order. Each `euc-net-io-{i}` thread waits in `PlatformUdp::wait_readable` (50 ms, so a stop is seen within 50 ms), receives up to 64 datagrams per `poll_datagrams` straight into preallocated slots and swaps them into its inbox: 1,024 `MAX_DATAGRAM` slots per thread in all (6 MB at four), one copy on receive (slot to the endpoint's buffer), nothing allocated after bind. A full inbox drops the newest datagram (`io_dropped`), a truncated one is dropped (`io_truncated`); the threads never parse or filter otherwise, and those counts never reach a connection, a ban or anti-cheat. Once between two pumps `recv` takes each inbox's batch under one lock and returns them one inbox at a time in turn, so a poll always ends. Sends go into one batch of 64 slots, submitted on the first live socket at `pump`, when full and when `recv` returns `None`, so handshake replies leave inside `poll`; a short write drops the rest (`send_dropped`). An IO thread counts socket errors (`io_errors`) and waits again; one that ends anyway is noticed at the next `pump`, which lowers `threads_alive` and closes its socket so its peers move to the others. `net.io_threads` (0 sizes it from `net.max_connections`, one per 64, at most 4 and below the CPU count; one where the kernel does not balance) is fixed at bind. `net.socket_buffer_kb` and `net.dscp` (EF, 46) apply to server sockets, with a warning when the OS caps the buffers or refuses the mark. `net.io_backend` gains `batched`, a server's `auto`; clients always bind one `UdpIo` with OS defaults. `Endpoint::socket_info` reports the backend, threads, the buffer sizes the OS kept, DSCP and the drop counts, and `euc.net.transport.io_dropped` and `io_threads_alive` are published. This differs from "Server socket scaling and threading": sends are submitted on the tick thread, decrypt and ack processing stay on the tick thread, the threads are `std::thread` and unpinned (platform has no `spawn_thread`), more than one thread runs only on Linux and Android, and client sockets keep OS defaults. `bench_load_16x60` measured about 0.24 ms per tick on a 4-vCPU cloud VM over loopback, over the row's limits; the reference-VM run is a person's.

**Done (packet AEAD and per-datagram benches, TRAN-11, done).** Packets are sealed and opened with ring 0.17's ChaCha20-Poly1305 (RFC 8439) through `euc_tls::PacketAead`, behind `euc_tls`'s new `aead` feature, which links neither rustls nor the platform verifier; `deny.toml` wraps `ring` to `euc_tls` and rustls' own users. `PacketKey`'s API, nonce (sequence, packet type, direction) and associated data are unchanged, so the wire, the goldens and seeded traces are too; `cross_implementation_aead_agrees` holds ring to RustCrypto's bytes over 10,000 random cases. Connect tokens and challenge cookies stay on RustCrypto XChaCha20-Poly1305, once per handshake. Neither backend zeroises keys on drop. `bench_seal_send` (send and flush on a connected server, two unreliable messages a 1,200-byte datagram, handed to an IO that copies into preallocated slots; no syscall) and `bench_recv_open` (the server's whole receive path over fresh datagrams in batches of 1,024, every one delivered) are recorded; `bench_packet_key_alone` and `bench_load_16x60_sans_io` print the AEAD alone and the load tick with no syscalls. On a 4-vCPU Xeon @ 2.10 GHz container: `PacketKey` seal at 1,200 B 2.79 µs before, 0.77 µs after; `bench_seal_send` 1.33 µs, `bench_recv_open` 1.20 µs; the load tick with no syscalls 0.081 ms (`poll` 0.032, `flush` 0.050; real UDP 0.11 ms). The real-UDP tick still misses the P3 row; reviews/tran11-row-proposal.md proposes one, and the row and `verify/baselines` change only when a person decides it after a reference-VM run.

**Done (zero allocations on the hot path, TRAN-12, done).** After warm-up, `Connection::send` and `send_with`, `Endpoint::poll` and `Endpoint::flush` allocate nothing, on servers and clients, with no public API change. A fragmented reliable message still costs one allocation when it is reassembled, since buffers past `MAX_DATAGRAM` are freed, not pooled. Outgoing datagrams use 5 reused `MAX_DATAGRAM` buffers per endpoint (7,500 B), since connections flush one at a time. Message bodies and reliable fragments come from a free list per connection (at most 32 spare `net.mtu_floor` buffers, 37.5 KiB, 5.5 MiB at 150 connections); `send_with` takes one, clears it and zero-fills it before encoding, and queues it without a second copy. Received payloads and reassembly units come from one free list per endpoint (at most 1,024 spare buffers of up to `MAX_DATAGRAM`, 1.5 MB), refilled by `poll` from the messages already in the `TransportEvents` it is given; a new payload buffer is made at the message's size and a reused one grows exactly to fit, so a flood of tiny messages costs their bytes, not a datagram each. A reassembled fragmented message is one allocation, sized up front, and it and any buffer past a list's size are freed, not pooled. `send` and `send_with` still refuse a connection that is not connected. The sent ring's per-packet lists circulate through 64 spares per connection, the message-state ring is made at its full 16,384 entries (128 KiB) instead of growing, and a connected client skips the handshake buffer. Every free list clears a buffer when it hands it out, and probe padding is written as zeros. `tests/hot_path_alloc.rs` (one test, `euc_memory::CountingAllocator`) counts zero allocations over 600 `load_16x60`-shaped ticks after a 240-tick warm-up, on 16 clients and the server over `MemNet`, and live bytes return to the level before bind once both sides are dropped. The counted tick also sends sequenced and ordered reliable messages both ways. Unit tests: `send_refuses_a_connection_that_is_not_connected`, `free_lists_stay_bounded` (8,192 datagrams in one poll, a 256 KB reliable message), `probe_padding_is_zero_after_a_pooled_buffer_held_data`, `send_with_on_a_recycled_body_writes_no_old_bits`. The three counting tests (`hot_path_alloc`, `net_codec_alloc`, `batched_io_alloc`) run with `harness = false` since 2026-11-06, since libtest's main thread once allocated inside `net_codec_alloc`'s window under CI load. `hot_path_alloc` and `net_codec_alloc` count only the measuring thread's allocations (`CountingAllocator::measure`, TRAN-30), which holds on every OS. `batched_io_alloc` counts the server's IO thread too, so it reads the process-wide count and checks on Linux, before and after its window, that the process holds only the threads it made (Tracy's threads aside, which never use the Rust allocator); before the window it waits up to about 5 s for that, since Tracy's threads name themselves only once they run.

**Done (the used-token cache fails closed, TRAN-13, done).** A server remembers each used token id, with the address that used it, until the token expires, in `UsedTokens`: a `BTreeMap` by id and a `BTreeSet` by expiry, so a lookup, an insert and the prune are O(log n) on the injected clock with nothing depending on a hasher. An id disappears exactly when its token stops being accepted (`expires <= now`). The cache holds at most 65,536 ids (about 6.3 MiB, measured) and never evicts an unexpired one: when it is still full after a prune, a valid challenge response gets `Denied(ServerFull)`, counted in `handshakes_denied` and in `EndpointCounters::token_cache_full`, published as `euc.net.transport.token_cache_full`, and no slot is taken. The refusal comes after the cookie has verified the address, never in answer to a request, and a connected client's repeated response still gets `Connected`. The client disconnects with `ServerFull`, as for a server with no free slot; the game decides whether to retry. The wire is unchanged. Tests: `a_full_token_cache_refuses_and_never_readmits_an_earlier_token`, `a_full_token_cache_still_answers_a_connected_clients_repeated_response`, `a_used_token_is_remembered_until_the_second_it_expires`, `used_tokens_prune_in_expiry_order`, `the_token_cache_cap_is_65536`.

**Done (the handshake limiter keys IPv6 by /64, TRAN-14, done).** The per-address handshake limiter's keyed hash takes a family byte and the source's address bytes: the whole address for IPv4, the /64 prefix for IPv6, so one host cannot spread its handshakes over all 256 buckets by changing its interface id. An IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) is keyed as the IPv4 address it carries. The rate, burst and bucket count are unchanged, and bans still match the exact address. Tests: `ipv6_sources_in_one_64_share_a_bucket`, `ipv6_sources_in_two_64s_are_limited_apart`, `ipv4_is_keyed_by_the_whole_address`. The limiter is `SourceLimiter` in `limiter.rs` since ONLN-15, public so `euc_online`'s ping beacon uses the same keyed table; `Endpoint`'s 256 buckets, 20 a second and burst of 40 are unchanged and pinned by a test.

**Built (inboxes for a slower server, TRAN-54, review).** `TransportConfig::server_tick_hz` (60) says how often the endpoint takes what its IO threads received, and sizes their inboxes: a server at 30 Hz gets twice the room for connected peers, 3,654 slots on each of three threads at the defaults. It is no setting: the host gives it the kernel's rate, and netcode's server plugin refuses inboxes sized for a faster one.

**Built (joins from one address, TRAN-53, review).** `net.handshakes_per_s` (20) and `net.handshake_burst` (40) set the limiter's budget for each address. Requests and challenge answers have a budget each, so people still asking do not hold back those who have been answered: a hundred clients of one address are in within about 3 s at the defaults, where one budget for both took over 8.

**Built (one admission for every way in, ONLN-34, review).** `Admission` holds which connection is which player, and replaces an older connection of the same one. `PlayerIdentity` is an account, a Steam id or a local id. Online services' `JoinGate` and `euc_direct_join`'s desk both use it.

**Done (named schemas in the layout hash, INPUT-09, done).** `ChannelLayoutBuilder::schema(name, hash)` names another schema both ends must agree on, such as `euc.input` (`euc_input::INPUT_SCHEMA_NAME`) with the input schema's hash. Schemas are a set sorted by name, so builder order never changes the hash; names are 1 to 64 bytes of `[a-z][a-z0-9_.]*`, unique, at most `MAX_SCHEMAS` (16). A layout with none hashes exactly as before (`euc.transport.layout.v1`); one with schemas hashes under `euc.transport.layout.v2`, with channel and schema counts. Only the combined 8 bytes travel. A mismatch is refused in `on_response`, after the cookie and the response open, with `Denied([7])`: `DisconnectReason::LayoutMismatch` (code 7; the enum is `#[non_exhaustive]`), counted in `handshakes_denied` and `layout_mismatch` (`euc.net.transport.layout_mismatch`) and logged at debug with both hashes. A client whose `Connected` echoes another hash also ends `LayoutMismatch`. `net_channel_layout` lists the schemas, which is how a person finds the one that differs. `WIRE_REVISION` and every packet size are unchanged.

**Done (per-datagram receive time, TRAN-15, done).** A connected peer's datagram carries the time it was received, not the poll's `now`. `DatagramIo::recv_stamped` returns each datagram with a stamp on the clock of the `now` passed in, never later than it; the default stamps `now`, so every backend works unchanged. `ServerUdpIo`'s IO threads read the monotonic `Instant` once per `poll_datagrams` batch and keep it beside each slot in preallocated stamp vectors; at the take the endpoint side reads `Instant` once more and returns each datagram at `now` minus its age, so the stamp is on the endpoint's clock (wall or simulated) and wall-clock steps cancel out. Datagrams in one batch share a stamp. `ConditionedIo` stamps with the simulated link's delivery time and feeds the inner IO's stamp into its downstream link, so a conditioner stamps only the arrivals of the endpoint it wraps and every seeded trace over `LoopbackIo` is unchanged. `UdpIo` and `LoopbackIo` read during the poll and keep the default. `poll` takes a stamp only inside `[previous poll's now, now]` (the floor is `now` on the first poll or when the clock went back), and replaces any other with `now`. Bans, the limiter, the handshake, cookies and the used-token cache stay on the poll's `now`, so this is not a handshake change; only a connected peer's packet takes the stamp, for exactly `last_recv` and `recv_highest_at` (each a running max), the jitter sample, the RTT sample's `since(sent_at)` (dropped if the stamp is before `sent_at`) and `Packet.received_at`. The ack delay is still `flush now − recv_highest_at`, so it now includes the wait before the poll, and a client's RTT leaves out a batched server's poll wait: `rtt_leaves_out_the_poll_wait` reads 40 ms exactly with stamps and 64 ms with the poll's `now`, on a 20 ms each-way link polled every 16 ms. No wire change; the packet-log golden and the hot-path allocation tests are unchanged.

**Done (the real-UDP demo waits for the OS, TRAN-16, done).** `two_clients_and_a_server_over_real_udp` keeps its exact input count on a loaded machine. Before each server poll it waits until the server's IO threads hold every datagram the clients' links handed to their sockets, and it fails if five seconds pass without them. The cause it fixes: the simulated clock ran on while descheduled IO threads still held the last ticks' inputs. No transport or wire change.

**Done (a connected flooder is shed before decryption, TRAN-17, done).** On the server, a datagram for a connected peer is checked in order: its id, its source address, the connection's state, the replay window and an ahead bound (at most 2^15 past the newest sequence); only then does it spend the connection's receive budget, a token bucket at `net.recv_datagrams_per_s` (default 2,000, burst a quarter of it) refilled by the arrival stamp capped at the poll's `now`; only then is it opened. Over budget it is dropped unopened and counted in `TransportStats::rate_limited_drops` and `EndpointCounters::flood_drops`, unauthenticated evidence that never leads to a ban and is `Info`-only in anti-cheat. Each IO thread also budgets every exact source address at twice that rate, with a burst of at most an eighth of its inbox, without parsing MNP, counted in `SocketInfo::io_source_drops`. ACHT-04's flood bench on the batched UDP path in release: a flooder at the per-poll cap adds 0.138 ms to a 150-player tick, 1.15% of the 12 ms P6 budget (the gate is 2%), and in the flooded line every honest input arrives on time (4,000 of 4,000). A flooder rotating its source port gets a fresh budget on every port and still fills the IO thread's inbox: the honest peers on that thread are starved, 0 of 4,000 inputs on time (TRAN-18). No wire change.

**Done (confirmed sources first on the IO threads, TRAN-18, done).** A server endpoint publishes the addresses of its `Connected` and `Disconnecting` connections to its IO threads (`DatagramIo::set_confirmed`) whenever that set changes, in the same tick, and never waits on them: the table is swapped in with `try_lock` and retried at the next pump. The IO threads keep it as a sorted array of hashes keyed at bind and admit those sources ahead of all others. Any other source may hold at most a quarter of an inbox between two takes (`SocketInfo::io_unconfirmed_cap_drops`) and needs a token from its IP's bucket, IPv6 by /64, at `net.io_unconfirmed_ip_per_s` (1,000) with a burst of `net.io_unconfirmed_ip_burst` (60) (`io_unconfirmed_drops`). Addresses only, one way; no MNP is parsed and no drop reaches a connection, a ban or anti-cheat. On ACHT-04's batched UDP bench, a host flooding from 256 rotating ports and a flood from 255 IPs each add 0.044 ms to a 150-player tick, and the honest peers on that thread keep their inputs (it was 0 of 4,000 on time): counted by the tick each was sent in, four runs lost none and had at most 2 of 4,000 a kind one tick late, as many as in clean ticks, but one run on a busier machine lost 16 of 4,000 in rotating ticks and 8 in distributed ones, which is not yet explained. The IO thread spends about 1,400 ns a datagram. No wire change.

**Done (kernel receive-buffer drops counted, TRAN-27, done).** Rules: reviews/tran27-plan-review.md. `SocketInfo::os_dropped` is the kernel's drop count for the server's sockets since bind (`SO_MEMINFO`, through `euc_platform`), summed, and `None` where the OS has no per-socket count or any socket lacks one; `Endpoint::os_dropped_per_thread` gives each IO thread's, and each IO thread reads its count once a second so the kernel's 32-bit wrap is never missed; a read that another reader overtook is ignored, so the count never goes back or jumps. The portable backend's single socket has no sampler and is read only when asked, so a wrap could be missed there after 2^31 drops with no read between. It is endpoint-wide and unauthenticated (any peer can raise it), never toward a connection, a ban or anti-cheat, never a reason to tune on its own, and not in `TransportStats`. `SocketInfo` also reports the buffers the OS granted, comparable with `net.socket_buffer_kb`, and bind warns when either is short, naming `net.core.rmem_max` and `wmem_max` as host settings; before, the check compared Linux's doubled report and missed a halved buffer. `net_socket_info` (`WorldRead`) reports all of it, with per-thread counts, null where unavailable, and `"sockets": null` on loopback. ACHT-04's batched UDP bench counts per socket. Measured on a 4-core 2.10 GHz host: the kernel charges 832 bytes for a small datagram, so a granted 2 MB receive buffer holds 5,041 and 4 MB 10,082. With one IO thread and 150 honest clients, every honest input lost in a flooded tick was a kernel drop (the per-socket count matched the machine's `RcvbufErrors` in every run): at the former 2 MB default and the bench's 8,192-datagram bursts, up to 16 of 4,000 in a kind of flood in 4 of 5 runs; at 4 MB, or forced 8 and 16 MB, or 2 or 3 IO threads at 2 MB, 0 kernel drops and 0 lost in every run. In a sweep of 2 runs a cell, bursts of 2,048 or fewer lost nothing at 1 MB. The default is now 4096 KB (the Resolution under Performance budgets). The buffer size does not change the tick cost (the flood adds 0.17 to 0.19 ms of the 0.240 ms gate in every row).

**Done (IO-thread capacity scales with connections, TRAN-19, done).** A server's IO threads no longer share one fixed 960-slot inbox size. `io_slots` sizes each thread's slots at bind from its even share of `net.max_connections`: one 60 Hz drain at `net.recv_datagrams_per_s` from each connection (34 at the defaults), plus TRAN-18's unconfirmed share of 240, plus the receive batch of 64, never fewer than 1,024 nor more than `MAX_IO_SLOTS` (8,192, 12.3 MB). At the defaults that is 5,404 slots on one thread (8.1 MB) and 2,004 on each of three (3.0 MB, 9.0 MB in all); `SocketInfo::io_slots` reports it. The added room is for confirmed peers only: TRAN-17's per-source burst (120) and TRAN-18's unconfirmed share (240) and per-IP burst clamp stay fractions of the 960-slot inbox, so a flood costs the endpoint no more than before. 150 clients sending once a frame at 1,000 fps fill no inbox on one thread, on a thread of three holding twice its even share, or with a distributed flood filling the unconfirmed share every drain; ACHT-04's batched UDP bench now reports its drops by stage (the OS receive buffer included) and kind of tick and the settles that ran out. Over 10 quiet release runs it had 0 inbox drops; TRAN-18's lost inputs reproduced in 5 runs (8 of 4,000, one rotating or distributed tick each), and each loss the OS counter saw came with the OS receive buffer overflowing under the bench's flood burst, not with an IO-thread drop; TRAN-27 counts and mitigates that. `bind` warns when `MAX_IO_SLOTS` cuts a thread's inbox (the drain's rate is `TransportConfig::server_tick_hz` since TRAN-54).

**Done (local seats, BEH-10).** `ConnectionId::local_seat(n, generation)`, `is_local_seat`, `seat` and `LOCAL_SEAT_BASE` (`0xFFFF_0000`) reserve the ids above every 24-bit transport id for players a server runs itself (fill bots), keyed like a connection in input and ownership. A const assertion keeps the largest transport id (generation 1023 above the last slot) below the base, and `Endpoint::connection` and `connection_mut` return `None` for a seat, so no send, kick or packet log ever reaches a slot through one. Seats sort after every connection.

**Done (bitwise deltas, TRAN-22, done).** `#[derive(NetCodec)]` also writes `encode_delta_bits(base, target, w)`, the type's `encode_delta` computed from two encodings without decoding them, and sets the hidden `NetCodec::DELTA_BITS` when every sent field qualifies: a keyed integer (`range`, `bits`), a keyed float within the bound below, or an unkeyed field whose type is one fixed-width word (the hidden `NetCodec::WORD`: `bool`, `u8` to `u64`, `i8`, `i16` and derived fieldless enums; never `f32`, the varint `i32` and `i64`, `Vec3`, a nested struct or a hand-written impl). A struct with one unkeyed field takes that field's own bitwise delta, as its `encode_delta` takes the field's. The method reads every field of the base, then every field of the target, with the checks `decode` makes (a ranged integer within its span, an enum index below its variant count), and writes nothing before both pass; for every pair of bit strings it writes the bits the value path writes (`decode`, `decode`, `encode_delta`) or fails with the same error, and it does no float work. A ranged float qualifies when `max(M, 2^-126) × steps <= 2^21 × range`, with `M = max(|min|, |max|)` and `steps = 2^bits − 1` (`euc_transport_attrs::float_delta_bits`, computed by the derive in `f64` from the same `f32` ends it emits): `dequantize_f32`'s one rounding to `f32` moves a value by at most half an ulp, which the bound keeps to an eighth of a step, so `quantize(dequantize(q)) == q` for every `q` and "bits differ, copy bits" is the value path's test and write. The floor covers subnormal ranges, whose ulp no longer shrinks with the value. The bound admits at most 22 bits. A type that does not qualify keeps the value path silently; `euc_transport::assert_delta_bits!(T, ..)` makes that a compile error naming the first field that prevents it (`NetCodec::DELTA_BITS_WHY`). Nothing on the wire, in `NET_PLAN`, in `check_net_plan` or in a schema hash changes. Replication's registry dispatches on the constant in `delta_encode::<T>` and records it as `RegisteredComponent::delta_bits`.

**Done (delivered, not only acked, REPL-33, done).** `Connection::delivered_below(channel)`: on a reliable ordered channel, the oldest message on it not yet delivered, read from the channel's unit queue (acked units leave its front at once, and reliable messages are split into units when queued), so every message sent on it below that id is acked along with every earlier one, as the peer applies them. `Connection::is_delivered(channel, id)`: on such a channel `Acked` below that id and `Pending` at or above it, for any message ever sent on it, whether or not its state is still in the 16,384-message ring; elsewhere the same as `is_acked`; `Unknown` for an id never sent, an id the ring places on another channel, or an unordered message whose state left the ring. Each message's state records its channel; no wire, handshake or ack-format change.

**Done (late acks and the supported round trip, TRAN-21, done).** A packet declared lost stays live with its units until its ack or the ring's reuse, so a late ack settles them, gives a round-trip sample, and is counted in `TransportStats::spurious_losses` and taken back from the loss window's bucket that counted it (Channels and reliability, Resolution). The estimate now follows a link whose round trip is past the first loss limit (266 ms) from the first packet, and a step up from 40 ms to 300 ms within 0.5 s; before, every packet on such a link read as lost for good and nothing was acked. A round trip above `MAX_SUPPORTED_RTT_US` (800 ms) for `net.timeout_s` ends the connection with `Timeout`. The `test-faults` feature's `faults::set_late_ack_off` restores the old verdict on one thread, for pin proofs. Known gaps, filed as WPs: the estimate is not seeded from the handshake, so the first round trip's packets on a long route are declared lost and taken back (TRAN-24), congestion control reads a step up as queuing and cuts the ceiling (TRAN-25), and the unit RTO has no allowance for the peer's ack delay (TRAN-26).

**Done (handshake seed, TRAN-24, done).** The handshake seeds the round trip: exactly after a single send, as an interval [L, U] after a resend (estimator only, RTO capped at max(3 L, 200 ms) until the first data sample, which replaces it), with the server's loss verdicts held for at most 1 s while `Connected`'s round trip is open; `TransportStats::handshake_holds_expired` counts, once a connection, a hold that ends on that cap rather than by the round trip closing (TRAN-32, done). `TransportStats::rto_ms` is a reliable unit's resend timeout in use, in milliseconds: `srtt + 4·rttvar` with the peer's ack delay (TRAN-26), capped at 1 s, or the handshake seed's cap until the first data sample; 0 before any round-trip sample. Netcode sizes a predicted spawn's wait from it (NETC-48, done). Since TRAN-31 (done) the server's seed is exact up to the supported round trip: the client's first packet acks the `Connected` it answers, and the server times that copy from a ring of its last 16 `Connected` sends (only the newest ack, never the bits); `Connected` is client-paced, one copy per response received. Since TRAN-33 (done) the client's seed is exact too: the server acks the `ChallengeResponse` it accepts (and a repeated one, replay-checked, before any data), and a client that sent several responses keeps them in the same ring, holds its round trip open after `Connected` for at most 1 s, and seeds from the response the server's first packet names, or the bound (first response to `Connected`) when none is named or the sample is longer than that bound. `TransportStats::handshake_seed_exact` says which. Until a data packet is acked, `TransportStats::rtt_handshake_only` is set, and clock sync does not use the seed: sized from a resend's upper bound, two of the 16-client soak's clients predicted 19 ticks ahead with a 16-tick history and snapped on every state, and an exact seed started prediction a full lead past the newest server state, which owned entities entering prediction had not run (one correction on a clean link, and seven netcode plugin tests off).

**Done (entity references, REPL-38, done).** `EntityRefs` says whether a wire type holds entity references and visits them (`ENTITY_REFS`, `map_entity_refs`), with no defaults. `#[derive(NetCodec)]` implements it from the sent fields; `#[net_entity_ref]` marks the one-`u32` newtype that is a reference (replication's `NetEntity`); `no_entity_refs!` covers transport's primitives and `Vec3`. It changes no encoding: only replication's replay recorder reads it.

**Done (ack-delay allowance, TRAN-26, done).** The unit RTO and the loss limit allow for the peer's ack delay, clamped to 100 ms and kept over a 10 s window.

**Done (route steps, TRAN-25, done).** Congestion control rules a flat, loss-free step a route change (base raised, one cut undone, at most once per 10 s), spaces cuts a round trip apart, and path MTU discovery takes back losses a late ack proves spurious.

**Done (duplicates not malformed, TRAN-20, done).** A duplicated datagram counts as a replay, not as malformed, so an honest connection's malformed count stays 0.

**Still to do.** Sends on the IO threads behind a platform waker, or GSO (before TRAN-08), GRO, `io_uring` and RIO (`net.io_backend` P6 choices), client DSCP marking behind a player setting, the QUIC control plane, Noise IK for listen servers, NAT traversal and relays (`RelayProvider`), header obfuscation, `xtask net-dump` (packet log to pcapng) and the Wireshark Lua dissector, dumping the packet log on a desync (replication's call), the stats overlay, conditioner profiles as RON assets, fuzz targets and the model check, release-build benchmarks against the budget table, the load tests, and the rest of the agent surface. `set_conditioner` and `disconnect` need a `net.simulate` grant, which `euc_agent_surface` does not have yet; `load_test` needs that grant and `session.manage`, and the load-test harness (TRAN-08). `encode_preview` and `invariants` are reads under `world.read`: `encode_preview` waits on a way to look up a `NetCodec` type by name, and `invariants` on checks that report the eight invariants at run time. Endpoints are attached to `NetSurface` by the host; `eucalyptus-mcp` attaches none yet, so its headless sessions answer only `net_list_profiles`. Weighted round-robin among equal priorities is a plain rotation for now. `DatagramIo::recv_stamped` returns a `(len, from, received_at)` tuple; when a second field arrives (a kernel timestamp's source, say), it becomes a `#[non_exhaustive]` struct. When the server health metrics are built (telemetry-liveops), every `SocketInfo` drop stage, `os_dropped` included, goes in them as one group (TRAN-27).

**Done (WebTransport client, TRAN-34, done).** On wasm32 the transport's socket is a WebTransport session. `WebTransportIo::open(url, certificate_hashes, server)` starts a session to a gateway (TRAN-35) by URL, with any SHA-256 certificate hashes passed as `serverCertificateHashes` for development gateways; the page's `WebTransport` is reached through `js_sys` by name, so a page without it is refused (`web_transport_available`) and no `web-sys` feature or `wasm-bindgen-futures` is linked (that crate's lock entry names tokio, which `xtask check-server` refuses). `WebSessionState` is `Opening`, `Open` or `Closed`, read by polling: the session's promises settle through callbacks kept in a thread-local table. Up to `WEB_OPENING_DATAGRAMS` (64) sends wait while the session opens; received datagrams wait in an inbox of `WEB_INBOX_DATAGRAMS`, dropping the oldest when full; every one comes from the `server` address passed to `open`, so the gateway is the only peer. A refused, failed or ended session is `Closed`, and dropping the IO closes the session. `Endpoint::web_transport(desc, io)` needs an `Open` session and applies `web_transport_config`, which caps the MTU at the session's `maxDatagramSize` (at most `wire::MAX_DATAGRAM`), sets `net.mtu_max` to it, so path MTU discovery never probes, and refuses a session under `MIN_WEB_DATAGRAM` (1,000 bytes). Channels, reliability, encryption and congestion are the transport's own, unchanged. `UdpIo`, `ServerUdpIo` and `bind_udp` are native only. The packet AEAD builds for wasm32 through `ring`'s `wasm32_unknown_unknown_js` feature (in `euc_tls`), which needs clang with the wasm target (`CONTRIBUTING.md`), and getrandom 0.4 uses `wasm_js`. Tests (wasm32, `xtask wasm-test`, required): `a_page_without_web_transport_refuses_the_session`, `datagrams_travel_through_the_session` (certificate hashes, the opening queue, both directions, and an endpoint's MTU at the session's 1,180) and `a_refused_or_ended_session_is_closed`; natively, `a_web_transport_session_caps_the_mtu_and_turns_discovery_off`. The pre-merge pipeline runs clippy on `euc_client --no-default-features --features world,online,net` for wasm32. The build spec named `web-sys`; `js_sys` by name was used instead, for the reason above.

**Done (WebTransport gateway and relay framing, TRAN-35, done).** Browsers reach a dedicated server through `euc_webtransport_gw` (layer 5, `service`, its own process `euc-webtransport-gw`), which terminates WebTransport with `wtransport` 0.7 and relays each session's datagrams to the game port over loopback UDP, framed with the player's address; see "Relay framing" and "WebTransport gateway" under How it works (reviews/tran35-crate-ruling.md, reviews/tran35-relay-framing-ruling.md). In `euc_transport`: `relay` (the frame and the loopback-only trusted list), `EndpointDesc::trusted_gateways` (refused at start unless every entry is loopback), `Connection::peer_addr` (bans, the handshake limiter and the used-token record key on it, and a relayed cookie binds it), a changed peer dropped before any decryption, `relay_frames`, `relay_untrusted`, `relay_malformed` and `relay_peer_changed` with metrics, and `ServerUdpIo::bind_with_gateways`, whose IO threads give each trusted source its own TRAN-18 budget. `net.trusted_gateways` (Session, restart, in telemetry's `LOCKED_CVARS`) became live with TRAN-41, and the gateway's `net.gateway.*` limits are not live until the gateway reads the game's saved values (it takes them as flags with the same defaults). In `euc_tls`, the `quic` feature: `QuicServerTls`, `webtransport_dev_certificate` and a PEM-roots `QuicClientTls` for tests. Tests: frame goldens and refusals, the trusted list, `tests/relay.rs` (12), a flooding gateway session beside another's join on the batched backend, a relayed hot-path section with no allocation, the gateway's limits (with a churning address that fills only its own ports while others join, the global port cap, and the open-file check) and its end-to-end loopback test (a wtransport client through the gateway to a server endpoint, which sees the client's own address), and `xtask`'s check that the dedicated server cannot link the gateway. Since TRAN-42 (done) the gateway reads saved settings.

**Done (the gateway's image and cluster sidecar, TRAN-43, done).** The gateway raises its own open-file soft limit to `net.gateway.max_ports` plus 64 within the hard limit (`rustix`, on every unix; `raise_open_files`, a pure `check_open_files`), logs before, after, hard and need, and refuses below need. On the local kind cluster it is packed as the services are (`euc-package`, FROM scratch, by digest) and runs as a second container, `gateway`, of `local-a`'s fixture servers: an Agones port named `gateway`, relaying from `127.0.0.13` (`fleet_fixture --gateway`), its P-256 leaf (13 days, `euc-local-certs webtransport`) in its own Secret, copied by the init step into a volume only it mounts, and no connect-token key or service-account token. `euc_online::agones` and the cluster test read the port named `game`. `xtask web-net --cluster` joins through the online services over WebTransport and opens the allocation's `web_gateway` in headless Chromium (`#fleet-token=`, the `web_net` page's fleet mode), and checks the relay, the open-file line, the stats, the image and that no log holds a secret.

**Built (a server trusts the gateways its session lists, TRAN-41, done).** `EndpointDesc::apply_session` now returns `Result<(), TransportError>` and, on a server and in every build, reads the session's `net.trusted_gateways` (`relay::TRUSTED_GATEWAYS_KEY`) through `relay::parse_trusted_gateways` into `EndpointDesc::trusted_gateways`: a value that does not parse, or names an address that is not loopback, is an error naming the setting, so the server refuses to start; an empty or absent value leaves what the game set; a client endpoint ignores the value. `euc_server::bind_server_endpoint(desc, addr, session)` applies the session and binds with `Endpoint::bind_udp`, which gives the list to `ServerUdpIo::bind_with_gateways`; `DedicatedServerHost`'s docs say a game's server binds its endpoint through it. `net.trusted_gateways` is `live: true` (still Session, restart, in `LOCKED_CVARS`). Tests: `a_server_session_sets_its_trusted_gateways_and_refuses_a_bad_list` (euc_transport: the list, a bad value and a non-loopback entry refused by name, empty and absent kept, a client ignoring even a bad value, and a direct client from an unlisted address still connecting), and `euc_server/tests/gateways.rs` (a server bound through `bind_server_endpoint` counts a relay frame from the listed 127.0.0.13 in `relay_frames` and one from 127.0.0.14 in `relay_untrusted`, over real UDP; a bad list refuses to start).

**Built (the browser client's edge, KERN-45, done).** Two transport changes the browser net smoke needed:
- **The wall clock on wasm32.** `NetInstant::now` reads `web_time::SystemTime` on `wasm32-unknown-unknown`, where std's `SystemTime::now` panics; native is unchanged. Tested on wasm32 in node (`web_tests::the_wall_clock_reads_the_pages_time`, in `xtask wasm-test`'s required list).
- **No path MTU probes for a relayed browser.** A connection whose player address differs from its source (a player a trusted gateway relays) is held at `net.mtu_floor`: its WebTransport session carries datagrams of its `maxDatagramSize` at most (1,211 bytes in headless Chromium on loopback), and the gateway counts a larger one as dropped. Before this, the server sent 1,428 to 1,452-byte probes the gateway dropped (`xtask web-net`'s first runs). `tests/relay.rs::the_server_never_probes_past_the_floor_for_a_relayed_player`: no probe, the MTU stays at the floor and no datagram to the player is larger.
- **The gateway's counters.** `euc-webtransport-gw` prints `StatsSnapshot::line()` (every counter as `name=value`) when SIGINT or SIGTERM stops it.

**Deterministic link conditioner (TRAN-36, done).** The conditioner's Pareto jitter calls `euc_math::det::pow_f64`: in strict mode a seeded soak's link is the same on every platform; with it off the delays are unchanged.

**Done (the gateway's saved values and floor, and its key file, TRAN-42 and TRAN-44, done).** `euc-webtransport-gw --settings <the game's config/transport.ron>` takes its limits from the game's saved `net.gateway.*` values, checked against their declarations, with flags overriding (`GatewayConfig::from_saved`); those settings are live. It reads the server's `net.mtu_floor` too: a session whose largest datagram toward the browser is below it is refused at open, counted (`refused_datagram_size`) and logged naming both sizes, and the gateway's QUIC starts its path MTU at the floor plus 64 bytes so a session can carry floor-sized datagrams from its first packet. The key and certificate files are read into a capped buffer that never moves and is wiped on drop (`PemFile`), and `QuicServerTls::from_pem` parses the key through `euc_tls`'s own wiped `KeyDer`.

## Purpose and scope

Transport moves bytes between game processes with the lowest possible latency and a predictable
cost. It turns UDP datagrams into authenticated, encrypted **connections** carrying multiplexed
**channels** with different delivery guarantees, and gives the layers above a bit-level
serialiser, link statistics (RTT, jitter, loss, available bandwidth) and a network conditioner
for tests. It knows nothing about entities, ticks or gameplay; replication and netcode decide
*what* to send and *when*, transport decides *how*.

**In scope**

- Custom game protocol over UDP (Eucalyptus Net Protocol, MNP) for all per-tick traffic: unreliable, sequenced and reliable channels on one connection.
- QUIC (TLS 1.3) for control and bulk reliable streams that are not latency-critical: session handoff, large blobs (map seeds, replay chunks).
- Connect-token authentication, AEAD packet encryption, replay protection, DDoS-resistant handshake.
- Packet fragmentation and reassembly, path MTU discovery.
- Congestion and bandwidth control tuned for real-time games (send-rate ceiling per connection, delay-based backoff).
- `BitWriter` / `BitReader` with range-bounded integers, quantised floats and varints; codec generation from `euc_reflect` attributes.
- Network conditioner (latency, jitter, loss, burst loss, duplication, reordering, bandwidth caps) for tests, PIE and bots.
- NAT traversal (ICE-lite hole punching) and relay support for listen servers, co-op and platform relays.
- Server socket scaling: thousands of connections per process with batched datagrams through platform `NetSubmit` (platform implements `recvmmsg`/`sendmmsg`, UDP GSO/GRO, `io_uring` and `SO_REUSEPORT` per backend).
- Loopback transport for PIE and in-process client/server tests.
- Link statistics (`TransportStats`) and per-connection metrics.

**Out of scope (owned elsewhere)**

- What state to send, relevancy, deltas, RPC semantics: [replication](replication.md).
- Clock synchronisation, tick alignment, input redundancy policy: [prediction-lag-compensation](prediction-lag-compensation.md) (`ClockSync`). Transport only provides timestamps and RTT samples.
- Issuing connect tokens, matchmaking, server allocation, voice codec: [online-services](online-services.md).
- Cheat detection on payloads: [anti-cheat](anti-cheat.md). Transport only guarantees authenticity and integrity of packets.
- HTTPS calls to backend services (accounts, telemetry upload): [online-services](online-services.md) and [telemetry-liveops](../build-ops/telemetry-liveops.md) use their own HTTP clients; transport is not a general web client.
- Worker threads and job scheduling: [runtime-kernel](../core/runtime-kernel.md). The server network IO threads are transport's own (README §8.2).

## What to build

1. **Socket layer** (`net::socket`): non-blocking UDP sockets over `euc_platform` primitives, dual-stack IPv4/IPv6, `SO_REUSEPORT` sharding, DSCP marking (EF for game traffic where allowed), configurable buffer sizes.
2. **Batched datagrams over platform `NetSubmit`**: transport builds batches and calls `submit_datagrams` / `poll_datagrams`; the OS backends (Linux `io_uring` + `recvmmsg`/`sendmmsg` + UDP GSO/GRO, Windows RIO with IOCP fallback, macOS and console batching) live in [platform](../core/platform.md), selected there by capability probe.
3. **Packet codec**: MNP header (protocol id, connection id, packet sequence, ack + 32-bit ack field, flags), AEAD seal/open, optional header obfuscation, buffer pool of 1500-byte slabs from `euc_memory`.
4. **Connection state machine**: `Disconnected → Connecting(token) → ChallengeResponse → Connected → Disconnecting → Disconnected`, with timeouts, keep-alives (every 250 ms idle) and graceful close.
5. **Connect-token handshake**: netcode.io-style tokens (issued by online-services, signed and encrypted with a key shared with game servers) carrying client id, server addresses, expiry, and per-connection AEAD keys. Stateless challenge cookie before any per-client allocation.
6. **Channels**: `Unreliable` (fire and forget), `Sequenced` (unreliable, drops anything older than the newest received), `Reliable` with ordered and unordered variants; per-channel priority and weight in the packet scheduler.
7. **Reliability engine**: message-level reliability on top of packet acks (Fiedler-style sequence + ack bitfield), per-message resend on loss with RTO from smoothed RTT, duplicate suppression, ordered delivery buffer with a bounded window.
8. **Packet scheduler**: each send tick, fills packets up to the MTU from channel queues by priority/weight, coalesces small messages, respects the connection's byte budget, and piggybacks acks.
9. **Fragmentation**: messages up to 256 KB split into fragments of MTU size on reliable channels; unreliable messages larger than one MTU are rejected in debug builds and counted in release (replication must never produce them).
10. **Path MTU discovery**: DPLPMTUD-style probing (RFC 8899) from a 1200-byte safe floor up to 1452 bytes; per-connection MTU.
11. **Congestion and rate control**: per-connection send-rate ceiling set by replication (`set_send_budget`), token bucket pacing at the tick boundary, delay-gradient congestion detection (LEDBAT/BBR-inspired) that lowers the ceiling when queuing delay rises, loss-tolerant (game traffic must not collapse on random loss).
12. **Link statistics**: smoothed RTT, RTT variance (RFC 6298 estimator), one-way jitter, packet loss (sliding window), bytes in/out per channel, estimated available bandwidth; the handshake's `rtt_handshake_only`, `handshake_seed_exact` (TRAN-31), `handshake_loss_holds` and `handshake_holds_expired`; exported as `TransportStats` and metrics.
13. **Bit packing**: `BitWriter`/`BitReader` (64-bit scratch word, little-endian), bounded ints, signed zig-zag varints, quantised floats (`f32` in a range with N bits), unit vectors and quaternions via `euc_math` `QuantizedQuat`, bit-exact round-trip guarantee. `#[derive(NetCodec)]` reading `euc_reflect` field attributes (`#[net(bits = 10)]`, `#[net(range = -1.0..=1.0, precision = 0.001)]`).

    **Resolution (delegated review, 2026-10-29):** `#[derive(NetCodec)]` lives in `euc_transport_macros` and is re-exported by `euc_transport`. The `net` keys are `bits`, `range` and `precision`. Their table, the parser for the reflection spec's canonical value text and the codec plan types live in `euc_transport_attrs`. That crate depends on nothing and is used both by the derive (compile time, errors spanned on the key or value) and by `euc_transport::net_field_codec` (runtime, over `FieldInfo::attrs`), so the two cannot disagree. A field that carries keys must have its type written as a primitive (`u8`..`u64`, `i8`..`i64`, `f32`), because `FieldInfo::type_name` records the type as written. Keys on an alias, a path, `bool` or a nested type are an error. `delta` is reserved and refused (see Bit packing). Collections (`max_len`) are not supported yet, and no `NetCodec` impl exists for `Vec`, `String` or maps.
14. **QUIC control plane** (`euc_transport_quic`): QUIC connection to the same server for reliable bulk streams (blobs, replay chunks, admin); never used for per-tick gameplay traffic. Backend control is online-services' gRPC.

    **Resolution (delegated review, 2026-11-01):** item 14 is built in P4 with its first consumer
    (TRAN-05), not in v1/P3. MNP keeps its first byte in `0x80`–`0xBF` (TRAN-10), so QUIC can share
    the MNP socket. Ruling: reviews/tran05-phase-decision.md.

15. **Loopback transport**: in-process `Endpoint` pair with the same API and the conditioner in the path; used by PIE, listen servers and tests.
16. **Network conditioner** (`NetConditioner`, crate `euc_net_sim`): configurable latency, jitter (normal or Pareto), random and Gilbert-Elliott burst loss, duplication, reordering, bandwidth cap, link outages, scripted timelines; named profiles (`lan`, `good_wifi`, `cross_continent`, `mobile_hotspot`, `terrible`).
17. **NAT traversal and relays**: ICE-lite candidate exchange via online-services signalling, UDP hole punching for listen-server/co-op sessions, Eucalyptus relay server (stateless forwarding by connection id), and a `RelayProvider` plugin interface for platform relays (Steam Datagram Relay-class, console relays).
18. **DoS protection**: stateless challenge before allocation, per-IP token-bucket rate limiting, anti-amplification (responses to unvalidated peers ≤ request size), connection caps, malformed-packet counters that anti-cheat reads, and short IP bans that transport owns and applies.
19. **Endpoint and threading integration**: `Endpoint` (one per process role) polled by kernel jobs on the client; on the server, transport's own network IO threads (README §8.2, created with platform `spawn_thread`) run the receive/send loops and hand off batches to the tick.
20. **Diagnostics and tooling**: per-connection packet log ring (last 2 s) dumped on desync or disconnect, Wireshark dissector (Lua) for MNP with dev keys, `TransportStats` overlay, metrics.
21. **Agent surface**: list connections and stats, apply conditioner profiles, capture packet logs, run synthetic load (see Agent surface).
22. **Benchmarks and fixtures**: 1,000-connection server load generator, bit-packer microbenches, encryption throughput bench, fuzz corpora for the packet parser.

## How it works

### Layering inside the crate

```mermaid
flowchart TB
    R[replication / netcode<br/>messages per channel] --> CH[Channels<br/>Unreliable, Sequenced, Reliable]
    CH --> SCH[Packet scheduler<br/>priority, budget, coalescing]
    SCH --> REL[Reliability<br/>seq + ack bitfield, resend]
    REL --> FR[Fragmentation / MTU]
    FR --> CR[AEAD seal / open<br/>replay window]
    CR --> COND{Conditioner?<br/>dev and tests only}
    COND --> IO[Batched datagrams<br/>platform NetSubmit]
    IO --> NET((UDP))
    Q[QUIC control streams] --> NET
```

The stack is **sans-IO** in the middle: channels, scheduler, reliability, fragmentation and
crypto are pure state machines that take `(now, bytes)` in and produce `(bytes, timers)` out.
Only the socket layer touches the OS. This makes the protocol deterministic under test, lets the
conditioner and loopback slot in without special cases, and lets agents fuzz and model-check the
protocol without sockets.

### Packet format (MNP v1)

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|1 0|type(4)|f(2)|          connection id (24 bits)             |   plaintext, AEAD associated data
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|            packet sequence (u64, sent as low 32 bits)           |   nonce = (seq, direction)
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
| ack seq (u16 delta) |            ack bitfield (32 bits)  ...    |   encrypted from here
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
| send timestamp (u16, 0.25 ms units) | ack delay (u16, 0.25 ms) |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
| message blocks: [channel(4) | len(varint) | msg seq? | payload] |
|  ...                                                            |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                  AEAD tag (16 bytes)                            |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

- The first byte is `0b10`, a 4-bit type and two flags (`ACK_VALID`, `PROBE`), so every MNP
  datagram starts with a byte in `0x80`–`0xBF`, which QUIC (fixed bit set) and STUN (two zero
  bits) never use (RFC 9443). The endpoint classifies the first byte before anything else and
  drops a foreign datagram uncounted by bans and rate limits (TRAN-10). Types 8 to 15 are free.
  The online services' region beacon (ONLN-06) starts with `0x0E`, outside every range above.
- The associated data of tokens, challenge cookies and packets carries the game's protocol id and
  the engine's MNP wire revision (`WIRE_REVISION`, 1), so builds on different revisions fail
  authentication instead of misparsing each other (TRAN-10).
- Fixed overhead: 8 bytes plaintext header + 10 bytes encrypted header + 16-byte tag = 34 bytes,
  plus 2–4 bytes per message block. Datagram sizes are UDP payload; IP and UDP headers (28 B on
  IPv4, 48 B on IPv6) are extra. A 1,200-byte datagram carries ≥ 1,160 bytes in one message block.
- The 64-bit packet sequence never wraps in practice; only its low 32 bits travel and the
  receiver reconstructs the full value from the highest seen (window ±2^31).
- AEAD: ChaCha20-Poly1305 by default (fast without AES-NI, constant-time), AES-256-GCM where
  hardware support exists; chosen per connection at handshake. Nonce = sequence + direction bit,
  so keys are never reused with the same nonce. A 1,024-entry sliding replay window rejects
  duplicates and old packets before decryption cost is spent on payload parsing.
- The send timestamp and ack delay give RTT samples on every acked packet without dedicated
  ping messages. The ack delay runs from the datagram's own receive time (TRAN-15), so it covers
  the receiver's wait for its poll and the peer's RTT leaves that out.

### Relay framing

A browser cannot send UDP, so its datagrams reach the server through the WebTransport gateway
(TRAN-35, below), one loopback port per session. On that loopback leg only, the gateway puts a
frame in front of each datagram it relays, naming the player's address as it saw it
(`euc_transport::relay`; reviews/tran35-relay-framing-ruling.md):

```text
byte 0   0x0D                  RELAY_TAG: outside MNP, QUIC, STUN, ZRTP, DTLS, TURN and 0x0E
byte 1   1                     RELAY_VERSION, raised on any change to the frame
byte 2   4 or 6                the player's address family
         4 or 16 bytes         the address (an IPv4-mapped address is written as IPv4)
         u16 big-endian        the port
         the MNP datagram      unchanged; the gateway never reads it
```

- Only a gateway ever sends `0x0D`, and only on loopback. No endpoint sends it: every byte an
  endpoint sends is still in `0x80`–`0xBF`. The browser never writes or sees a frame, and the
  server's replies go back unframed to the session's port. `WIRE_REVISION` is unchanged.
- A server reads frames only from `net.trusted_gateways` (`EndpointDesc::trusted_gateways`),
  which holds loopback addresses only; any other entry refuses to start the endpoint. Entries and
  sources are matched in canonical form (`::ffff:127.0.0.13` is `127.0.0.13`). From a trusted
  source every datagram must be a frame around an MNP datagram, or it is dropped as
  `relay_malformed`: another version or family, too few bytes, a peer that is unspecified,
  multicast, broadcast or on port 0, an empty or non-MNP inner datagram, or a frame inside a
  frame. So a direct client on a trusted address cannot connect. With the list empty the path is
  exactly as before: a `0x0D` datagram is foreign.
- **Two addresses per connection.** `Connection::remote_addr` is the session's loopback port:
  sends, the cookie's address, TRAN-17's checks and budgets and TRAN-18's confirmed set key on
  it. `Connection::peer_addr` is the player's address the frame named (equal to `remote_addr` for
  a direct client): bans (`Endpoint::ban`, which takes `peer_addr().ip()`; a ban on the gateway's
  own address reaches no relayed player), the TRAN-14 handshake limiter and the TRAN-13
  used-token record key on it. A relayed handshake's cookie also binds the player's address, so a
  response naming another player fails the cookie.
- **A session keeps its player.** A frame for a connection that names another player is dropped
  before the replay window, the budget and the AEAD, and counted only as `relay_peer_changed`,
  never as the player's malformed packet. The gateway pins the first address for the session's
  life and does not re-key on a QUIC migration, so a migrated player keeps their first address
  for bans and limits.
- On the batched backend each trusted gateway source (one session) takes its own TRAN-18
  unconfirmed budget, so one browser player cannot stall the others' joins; the IO threads still
  parse nothing.
- The `relay_*` counts are `EndpointCounters` fields and `euc.net.transport.relay_*` metrics.
  Like `foreign_datagrams`, they never reach a connection's counters, a ban or anti-cheat.
- `peer_addr` is a player's IP: it is handled as `remote_addr` is, never in telemetry.

### Handshake and connect tokens

```mermaid
sequenceDiagram
    participant C as Client
    participant B as Backend (online-services)
    participant S as Game server
    C->>B: HTTPS/QUIC: request session (auth ticket)
    B->>B: allocate server, mint ConnectToken<br/>(client id, server addrs, expiry, c2s/s2c keys,<br/>user data) sealed with server-shared key
    B-->>C: ConnectToken (public part + private sealed part)
    C->>S: ConnectionRequest(private token, padded to 1200 B)
    S->>S: open token, check expiry and address, no allocation yet
    S-->>C: Challenge(cookie = MAC(server secret, client addr, token id, time))
    C->>S: ChallengeResponse(cookie)
    S->>S: verify cookie, allocate connection slot
    S-->>C: Connected(connection id, server tick rate, MTU floor)
```

- Modelled on netcode.io: the server never allocates state until a valid cookie returns, so
  spoofed floods cost one AEAD open and one MAC each. Requests are padded to 1,200 bytes so the
  challenge (smaller) cannot amplify.
- Tokens expire in 30 s (cvar), are bound to a client id and the allowed server address list,
  and carry per-connection traffic keys so no key exchange round trip is needed. Tokens are
  single-use per server: a server remembers each used token id until the token expires, and when
  that cache (65,536 ids) is full of unexpired ids it refuses new connections with `ServerFull`
  rather than forget one (TRAN-13).
- For listen servers and LAN play without a backend, a **Noise IK** handshake (static key of the
  host advertised via online-services or LAN discovery) replaces tokens. Same packet format after
  the handshake.
- Dev builds accept `insecure` dev tokens (fixed key) only when the build has the `tools` feature
  and the code that builds the server endpoint passes `CryptoConfig::insecure_dev`; shipping builds
  compile that path out. Transport never reads it from resolved settings: the session builder
  maps the `net.allow_insecure` session setting to it with `EndpointDesc::apply_session`, which
  reads only the session's own `SessionValues` (TRAN-29, done).

### Channels and reliability

Each connection has up to 16 channels, declared at endpoint creation by the layers above (for
example replication declares `snapshot` (Sequenced), `events` (Reliable ordered), `rpc_unreliable`
(Unreliable); netcode declares `input` (Unreliable with redundancy done by netcode)).

| Channel kind | Delivery | Ordering | Typical use |
|---|---|---|---|
| `Unreliable` | At most once | None | Inputs (netcode adds redundancy), cosmetic RPCs, voice frames |
| `Sequenced` | At most once, stale dropped | Newest wins | Snapshot deltas, state that supersedes itself |
| `Reliable { ordered: true }` | Exactly once | In order | Gameplay events, chat, entity create/destroy, RPCs |
| `Reliable { ordered: false }` | Exactly once | Arrival order | Asset/blob chunks, telemetry from server to client |

- Reliability is per **message**, not per packet: each packet records which reliable message ids
  it carried; when a packet is acked those messages are released, when a packet is presumed lost
  (not acked after `RTO = srtt + 4·rttvar`, min 2 ticks) its reliable messages re-enter the queue
  at elevated priority. Unacked bytes per connection are capped (default 64 KB); beyond that
  `send` returns `WouldBlock` and replication must back off.
- Ordered reliable channels hold out-of-order messages in a 256-entry receive window; head-of-line
  blocking is limited to one channel, never to other channels or to unreliable traffic. This is
  the main reason the per-tick path is our own protocol rather than QUIC streams: QUIC datagrams
  plus streams would work, but we want one congestion model, one sequence space and one ack field
  shared across all channels with tick-aligned flushing.
- **Resolution (delegated review, 2026-11-14, TRAN-21):** a packet's loss verdict (not acked
  within `rto + 2 × net.min_rto_ms`) is a guess, not the end of the packet. The record stays live
  with its reliable units, so a late ack still settles them (each unit once, whether through the
  original or a resend) and gives a round-trip sample when it is the packet's newest ack and no
  older than the connection's timeout. The verdict is then counted as a spurious loss and taken
  back from the loss window's bucket that counted it, if that bucket is still in the window.
  Unreliable messages keep the verdict they were given (`Lost`), path MTU probes are ended at
  the verdict, and a record the ring or a path MTU probe reuses before its late ack ends
  silently. Transport
  supports a round trip of up to 800 ms (`MAX_SUPPORTED_RTT_US`): a connection whose least
  round trip over congestion control's 10 s window stays above it for its timeout ends with
  `Timeout`. This is a Resolution, not a Decided item.

### Packet scheduler and bandwidth

Every send opportunity (client: once per tick after the input is produced; server: once per
client per network send tick, default = tick rate) the scheduler:

1. Computes the byte allowance from the token bucket (`send_budget_bytes_per_sec` from
   replication, clamped by the congestion controller's ceiling).
2. Writes acks (always, even with zero allowance).
3. Pulls messages from channels in priority order (resends first, then reliable, sequenced,
   unreliable), weighted round-robin among equal priorities, until the packet is full or the
   allowance is spent. Messages that do not fit remain queued (reliable) or are dropped with a
   counter (unreliable/sequenced older than one send interval).
4. Seals and enqueues the datagram to the IO batch. Up to 4 datagrams per connection per send
   opportunity; more indicates replication overshooting its budget and is reported. A path MTU
   probe may go out as a fifth datagram after them, only when the whole probe fits in what the
   token bucket has left.

**Congestion control** is delay-based: the controller tracks min RTT over a 10 s window and the
current queuing delay (`rtt_sample - min_rtt`). If queuing delay exceeds 25 ms for 3 consecutive
samples, the ceiling is multiplied by 0.85; when it stays under 5 ms, the ceiling grows by 5% per
second up to the replication-requested budget. Random loss alone does not reduce the ceiling
(Wi-Fi and mobile drop packets without congestion); loss correlated with rising delay does. The
controller exposes `available_bandwidth` so replication can lower update rates for distant
entities instead of letting packets queue.

### WebTransport gateway

`euc_webtransport_gw` (TRAN-35; reviews/tran35-crate-ruling.md) is a `service` crate and its own
process (`euc-webtransport-gw`), run beside a dedicated server in its network namespace. It
terminates browsers' WebTransport sessions (HTTP/3 over QUIC, `wtransport` with ring) and relays
each session's datagrams to the server's game port, framed as above; the server never speaks
WebTransport and links no async runtime. It holds no connect-token key and no packet key and
never reads an MNP packet.

- **TLS** only from `euc_tls` (`quic`): a PEM pair in a deployment, or for development an ECDSA
  P-256 certificate valid under 14 days whose SHA-256 a browser pins (`serverCertificateHashes`).
  TLS 1.3, ALPN `h3`, no 0-RTT. The certificate can be swapped for new sessions while it runs.
- **Before the handshake:** an address that has not proved it receives is retried; attempts are
  held to `net.gateway.attempts_per_s` (burst `net.gateway.attempt_burst`) per address and
  `net.gateway.global_attempts_per_s` in all, and refused past `net.gateway.sessions_per_address`
  per address or `net.gateway.max_sessions` in all. An IPv6 address is keyed by its /64.
- **After it:** one deadline (`net.gateway.handshake_timeout_ms`) for the handshake and the
  CONNECT request; another path gets 404 (`net.gateway.path`); an Origin not in
  `net.gateway.origins`, or none, gets 403. QUIC limits (idle timeout, stream counts and windows,
  datagram buffers) are set explicitly.
- **Relaying:** each session binds a socket on the gateway's trusted loopback address (never the
  wildcard), connected to the server's game address, so only the server's datagrams go back to
  the browser. Datagrams from one address, across its sessions, are held to
  `net.gateway.datagrams_per_s`; a browser datagram longer than `MAX_DATAGRAM` less the largest
  frame (21 bytes) is dropped. A closed session's port stays bound, reads discarded, for
  `net.gateway.port_quarantine_s` before another session may get it, so the server's packets for
  an old connection never reach a new player.
- **Ports:** a session's port is charged from admission until its quarantine ends, against
  `net.gateway.max_ports` in all and `net.gateway.ports_per_address` per address, so an address
  that opens and closes sessions quickly fills only its own share and others still join. Each held
  port is an open file. Kubernetes has no pod field for the open-file limit and common runtimes
  give containers a soft limit of 1,024, so on every unix the gateway raises its own soft limit to
  `max_ports` and 64 more (`FD_MARGIN`) within the hard limit at start, never lowering it and
  never touching the hard limit, logs the soft limit before and after, the hard limit and the
  need, and refuses to start when the soft limit still cannot hold them (TRAN-43,
  `reviews/tran43-design-ruling.md`). The runtime's hard limit must allow it; common runtimes
  allow 524,288 or more. Windows has no such limit for sockets. It also refuses port caps below
  the session caps.

### Server socket scaling and threading

```text
              SO_REUSEPORT group (one UDP port)
   ┌────────────┬────────────┬────────────┬────────────┐
   │ net IO 0   │ net IO 1   │ net IO 2   │ net IO 3   │  transport-owned threads, pinned
   │ NetSubmit  │ NetSubmit  │ NetSubmit  │ NetSubmit  │  (one per 64 connections, max 4)
   └─────┬──────┴─────┬──────┴─────┬──────┴─────┬──────┘
         │ decrypt, ack processing, reassembly (per connection, lock-free SPSC)
         ▼
   per-connection inbound queues ──► PreTick drain (replication/netcode) ──► Tick
   per-connection outbound queues ◄── PostTick send (replication) ◄──────────┘
         │ seal, batch, submit_datagrams (GSO segments of one connection's datagrams)
```

- Transport creates the network IO threads at startup with platform `spawn_thread`. They are the
  README §8.2 network IO exception that the kernel's `xtask check-threads` lint allows; all other
  transport work runs as kernel jobs.
- Connection id → slot lookup is a flat array indexed by the low bits of the 24-bit id (ids are
  allocated from a free list), so no hashing on the hot path.
- Decryption and ack processing run on the IO threads so the tick only sees plaintext messages.
  Outbound sealing runs as kernel jobs in `PostTick` (parallel per connection), and the IO threads
  submit the batch with one platform `submit_datagrams` call per thread per tick.
- Clients do not get a dedicated thread: a `Critical` priority kernel job polls the socket in
  `PreTick`, and a second poll runs just before input sampling to pick up the freshest snapshot.

### Memory

- Outgoing datagrams are written into `MAX_PACKETS_PER_FLUSH + 1` reused `MAX_DATAGRAM`
  buffers per endpoint, sent one connection at a time (7.5 KB); received datagrams land in one
  reused buffer, or the batched IO's preallocated slots. No allocation per packet after
  warm-up (TRAN-12).
- Queued message bodies are reused `net.mtu_floor`-byte buffers from a free list per
  connection (at most 32 spare); reliable bodies stay until acked, bounded by
  `net.reliable_arena_kb`. Received payloads come from one free list per endpoint (at most
  1,024 spare buffers of up to `MAX_DATAGRAM` bytes, each made at its message's size), which
  `poll` refills from the `TransportEvents` it is given. The crate forbids `unsafe`, so these are free lists rather than a contiguous ring
  arena. A buffer is cleared when taken; only bytes written since are sealed or delivered.
  Each connection's message-state ring is made at its full 16,384 entries (128 KiB) when it
  connects.
- The packet log ring is 2 s of headers + first 64 payload bytes per packet, ≈ 400 KB per
  connection, enabled by default on servers, opt-in on clients.

### Bit packing

`BitWriter` accumulates bits into a 64-bit scratch word and flushes 32-bit words to the buffer;
`BitReader` mirrors it and returns `Err(BitError::Overrun)` instead of panicking on truncated
input. Codecs are generated by `#[derive(NetCodec)]` from `euc_reflect` metadata:

- integers: `#[net(range = 0..=150)]` → 8 bits; unbounded → zig-zag varint (7-bit groups);
- floats: `#[net(range = -512.0..=512.0, precision = 0.01)]` → `ceil(log2(range/precision))` bits;
- positions: `WorldPos` is sent relative to a per-packet or per-cell origin with configurable
  precision (replication chooses the origin);
- rotations: `QuantizedQuat` smallest-three (2 + 3×N bits, default N = 10).

Round-trip is bit-exact by construction; property tests check `decode(encode(x)) == quantise(x)`.

**Resolution (delegated review, 2026-10-29):** Integers with `range = a..=b` are sent as `v − a` in `bits_for(b − a)` bits, for every integer width. Only `..=` with both ends is accepted, with `a < b`, and values outside the range are `OutOfRange` on encode and decode. `bits = n` applies to unsigned integers, up to the type's width. Integers without keys use the type's own impl: unsigned and `i8`/`i16` full width, `i32`/`i64` zig-zag varint. This replaces "unbounded → zig-zag varint" for unsigned types. Floats need `range` with `precision` or with `bits`. `precision = p` takes the smallest n with `(2^n − 1)·p ≥ b − a`, so the step is at most `p` and the error at most `p/2`, up to 32 bits. It is computed with basic IEEE operations only, so the derive (host) and the runtime parser (target) agree. This replaces `ceil(log2(range/precision))`, which can leave the step above `p`. Fields go in declaration order. An enum sends its variant index in declaration order in `bits_for(n − 1)` bits, then the variant's fields. `#[reflect(skip)]` fields are not sent and decode to `Default`. A derived struct's `encode_delta` writes one changed bit per sent field and then each changed field in full. A struct with one field delegates to it. Quantised fields compare wire codes; other fields use `PartialEq`. An enum writes a "same variant" bit, then the variant's per-field delta or the full value. `NetCodec::MAX_DELTA_BITS` (default `MAX_BITS + 1`) bounds a delta.

### Conditioner

The conditioner sits between the sans-IO stack and the socket (or loopback). Each direction has
an independent model: base latency + jitter distribution, Gilbert-Elliott two-state loss
(good/bad state transition probabilities), duplication, reorder probability, bandwidth cap with a
drop-tail queue, and scheduled outages. It runs on a deterministic `Rng` stream so a failing soak
can be replayed exactly. Profiles are RON assets; the editor PIE toolbar and the agent surface
switch them at runtime.

## Public API sketch

Signatures only. `Connection`, `Channel`, `Packet`, `BitWriter`, `BitReader`, `NetConditioner`
and `TransportStats` are the canonical names other crates use.

```rust
// ---------- Endpoint (one per process role) ----------
pub struct Endpoint { /* sockets or loopback, connection table, channel layout */ }

pub struct EndpointDesc {
    pub role: EndpointRole,               // Client, Server, Relay
    pub bind: Option<std::net::SocketAddr>,
    pub channels: ChannelLayout,          // declared once; identical on both sides
    pub max_connections: u32,             // server: 1..=10_000
    pub io_backend: IoBackend,            // Auto, IoUring, Rio, Portable, Loopback
    pub crypto: CryptoConfig,             // server-shared token key, Noise static key, insecure_dev
    pub conditioner: Option<NetConditioner>,
}

impl Endpoint {
    pub fn new(desc: EndpointDesc, kernel: &JobSystem) -> Result<Endpoint, TransportError>;
    /// Client: start connecting with a token from online-services.
    pub fn connect(&mut self, token: ConnectToken) -> Result<ConnectionId, TransportError>;
    /// Drain received messages and connection events; call in PreTick.
    pub fn poll(&mut self, now: NetInstant, out: &mut TransportEvents);
    /// Seal and submit queued messages; call in PostTick (server) or after input (client).
    pub fn flush(&mut self, now: NetInstant);
    pub fn connection(&self, id: ConnectionId) -> Option<&Connection>;
    pub fn connection_mut(&mut self, id: ConnectionId) -> Option<&mut Connection>;
    pub fn connections(&self) -> impl Iterator<Item = &Connection>;
    pub fn disconnect(&mut self, id: ConnectionId, reason: DisconnectReason);
    pub fn local_addr(&self) -> Option<std::net::SocketAddr>;
}

/// In-process pair for PIE and tests; same behaviour as sockets including the conditioner.
pub fn loopback_pair(client: EndpointDesc, server: EndpointDesc) -> (Endpoint, Endpoint);

// ---------- Connections ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ConnectionId(u32); // 24 significant bits on the wire

pub struct Connection { /* state, channels, reliability, stats */ }

impl Connection {
    pub fn id(&self) -> ConnectionId;
    pub fn state(&self) -> ConnectionState;
    pub fn client_id(&self) -> ClientId;            // from the connect token
    pub fn user_data(&self) -> &[u8; 256];          // opaque, from token (online-services' 64-byte join token)
    pub fn send(&mut self, channel: ChannelId, msg: &[u8]) -> Result<MessageId, SendError>;
    /// Encode directly into the outgoing queue without an intermediate buffer.
    pub fn send_with(&mut self, channel: ChannelId, max_bits: u32,
                     f: impl FnOnce(&mut BitWriter<'_>) -> Result<(), BitError>)
                     -> Result<MessageId, SendError>;
    /// Bytes per second the layers above should target (replication sets, congestion clamps).
    pub fn set_send_budget(&mut self, bytes_per_sec: u32);
    pub fn available_bandwidth(&self) -> u32;
    pub fn stats(&self) -> &TransportStats;
    pub fn mtu(&self) -> u16;
    /// Fires when every packet carrying `id` has been acked (reliable or not). Used for baselines.
    pub fn is_acked(&self, id: MessageId) -> AckState;
}

pub enum ConnectionState { Connecting, Challenged, Connected, Disconnecting, Disconnected(DisconnectReason) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
#[non_exhaustive]
pub enum DisconnectReason { Timeout, Closed, Kicked, TokenExpired, ProtocolError, ServerFull, Banned, LayoutMismatch }

// ---------- Channels ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum Channel {
    Unreliable,
    Sequenced,
    Reliable { ordered: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChannelId(u8); // 0..16

pub struct ChannelLayout { /* up to 16 (name, Channel, priority, weight, max_message_bytes) */ }

impl ChannelLayout {
    pub fn builder() -> ChannelLayoutBuilder;
    pub fn id(&self, name: &str) -> Option<ChannelId>;
    /// Named schemas both ends must agree on (`ChannelLayoutBuilder::schema`), sorted by name.
    pub fn schemas(&self) -> &[(String, u64)];
    /// Hash both sides compare at handshake; mismatch => LayoutMismatch.
    pub fn layout_hash(&self) -> u64;
}

// ---------- Received data ----------
pub struct TransportEvents {
    pub connected: Vec<ConnectionId>,
    pub disconnected: Vec<(ConnectionId, DisconnectReason)>,
    pub messages: Vec<ReceivedMessage>,  // reused buffers; cleared by poll
}

pub struct ReceivedMessage {
    pub connection: ConnectionId,
    pub channel: ChannelId,
    pub packet: Packet,                  // metadata of the carrying packet
    pub payload: PacketSlice,            // borrowed from the pool until next poll
}

/// Metadata of one received datagram; replication and netcode use timestamps and sequence.
#[derive(Clone, Copy, Debug)]
pub struct Packet {
    pub sequence: u64,
    /// When it was received: the IO thread's batch read or the simulated link's delivery; the
    /// poll's `now` on the portable and loopback backends (TRAN-15).
    pub received_at: NetInstant,
    pub remote_send_time: u16,           // 0.25 ms units, sender clock, for ClockSync
    pub size_bytes: u16,
}

// ---------- Bit packing ----------
pub struct BitWriter<'a> { /* buffer, scratch u64, bit count */ }

impl<'a> BitWriter<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self;
    pub fn write_bits(&mut self, value: u64, bits: u32) -> Result<(), BitError>;
    pub fn write_bool(&mut self, v: bool) -> Result<(), BitError>;
    pub fn write_ranged_u32(&mut self, v: u32, min: u32, max: u32) -> Result<(), BitError>;
    pub fn write_varint(&mut self, v: i64) -> Result<(), BitError>;
    pub fn write_quantized_f32(&mut self, v: f32, min: f32, max: f32, bits: u32) -> Result<(), BitError>;
    pub fn write_quat(&mut self, q: QuantizedQuat) -> Result<(), BitError>;
    pub fn align_to_byte(&mut self);
    pub fn bits_written(&self) -> u32;
    pub fn finish(self) -> usize;        // bytes used
}

pub struct BitReader<'a> { /* ... */ }

impl<'a> BitReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self;
    pub fn read_bits(&mut self, bits: u32) -> Result<u64, BitError>;
    pub fn read_bool(&mut self) -> Result<bool, BitError>;
    pub fn read_ranged_u32(&mut self, min: u32, max: u32) -> Result<u32, BitError>;
    pub fn read_varint(&mut self) -> Result<i64, BitError>;
    pub fn read_quantized_f32(&mut self, min: f32, max: f32, bits: u32) -> Result<f32, BitError>;
    pub fn read_quat(&mut self) -> Result<QuantizedQuat, BitError>;
    pub fn bits_remaining(&self) -> u32;
}

/// Generated by `#[derive(NetCodec)]` from euc_reflect attributes.
pub trait NetCodec: Sized {
    const MAX_BITS: u32;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError>;
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError>;
    /// Delta against a baseline; default falls back to full encode with a 1-bit "changed" flag.
    fn encode_delta(&self, base: &Self, w: &mut BitWriter<'_>) -> Result<(), BitError>;
    fn decode_delta(base: &Self, r: &mut BitReader<'_>) -> Result<Self, BitError>;
}

// ---------- Stats ----------
#[derive(Clone, Debug, Default, Reflect)]
pub struct TransportStats {
    pub srtt_ms: f32,
    pub rttvar_ms: f32,
    pub min_rtt_ms: f32,
    pub jitter_ms: f32,
    pub loss_ratio: f32,                 // sliding 5 s window
    pub send_bps: u32,
    pub recv_bps: u32,
    pub per_channel: [ChannelStats; 16],
    pub available_bandwidth_bps: u32,
    pub unacked_reliable_bytes: u32,
    pub mtu: u16,
    pub malformed_packets: u32,          // read by anti-cheat
    pub rate_limited_drops: u32,         // read by anti-cheat
}

// ---------- Conditioner ----------
#[derive(Clone, Debug, Reflect)]
pub struct NetConditioner {
    pub upstream: LinkModel,
    pub downstream: LinkModel,
    pub seed: u64,
}

#[derive(Clone, Debug, Reflect)]
pub struct LinkModel {
    pub latency_ms: f32,
    pub jitter: JitterModel,             // None, Normal { sigma_ms }, Pareto { scale_ms, shape }
    pub loss: LossModel,                 // Random { p }, GilbertElliott { p_gb, p_bg, loss_good, loss_bad }
    pub duplicate_p: f32,
    pub reorder_p: f32,
    pub bandwidth_bps: Option<u32>,
    pub outages: Vec<Outage>,            // scripted (start_s, duration_s)
}

impl NetConditioner {
    pub fn profile(name: &str) -> Option<NetConditioner>; // "lan", "good_wifi", "cross_continent", ...
}

// ---------- Tokens and relays ----------
/// Issued by online-services; opaque to clients except the public header.
pub struct ConnectToken { pub public: ConnectTokenPublic, pub private_sealed: [u8; 1024] }

pub trait RelayProvider: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn open(&self, ticket: &[u8]) -> Result<Box<dyn DatagramPath>, TransportError>;
}

pub trait DatagramPath: Send {
    fn send_batch(&mut self, datagrams: &[PacketSlice]) -> Result<usize, TransportError>;
    fn recv_batch(&mut self, out: &mut Vec<PacketBuf>) -> Result<usize, TransportError>;
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum TransportError {
    #[error("socket error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connect token invalid or expired")]
    InvalidToken,
    #[error("channel layout mismatch (local {local:#x}, remote {remote:#x})")]
    LayoutMismatch { local: u64, remote: u64 },
    #[error("server full")]
    ServerFull,
    #[error("io backend {0:?} unavailable on this platform")]
    BackendUnavailable(IoBackend),
}

#[derive(thiserror::Error, Debug)]
pub enum SendError {
    #[error("message of {size} bytes exceeds channel limit {limit}")]
    TooLarge { size: usize, limit: usize },
    #[error("unacked reliable bytes over cap; back off")]
    WouldBlock,
    #[error("connection not connected")]
    NotConnected,
}

#[derive(thiserror::Error, Debug, PartialEq, Eq)]
pub enum BitError {
    #[error("buffer overrun")]
    Overrun,
    #[error("value out of declared range")]
    OutOfRange,
}
```

Example: replication sending a snapshot delta.

```rust
fn send_snapshot(conn: &mut Connection, ch: ChannelId, delta: &SnapshotDelta) -> Result<(), SendError> {
    conn.send_with(ch, delta.max_bits(), |w| delta.encode(w)).map(|_| ())
}
```

## Data formats and schemas

- **MNP datagram**: as in "Packet format". The associated data of tokens, cookies and packets
  binds the game's protocol id and the engine's `WIRE_REVISION` (`wire::binding`), so mismatched
  builds fail authentication rather than misparse. The engine bumps `WIRE_REVISION` on any change
  to the MNP wire; the game changes its protocol id for incompatibilities of its own (channel
  layout mismatches are already caught by `layout_hash`). An endpoint speaks one revision, so a
  rolling deploy runs a server pool per revision, and online services mint each token for the
  revision of the server it allocates. A client on an unsupported revision learns that from online
  services ("update required"), never from MNP: MNP has no version negotiation and no
  unauthenticated reject. Every MNP first byte is in `0x80`–`0xBF`, which RFC 7983 and RFC 9443
  give to RTP/RTCP; MNP carries voice as Opus in its own channels, so RTP/SRTP never shares the
  MNP socket (TRAN-10).
- **Control packet types** (4-bit `type`): `ConnectionRequest`, `Challenge`, `ChallengeResponse`,
  `Connected`, `Denied`, `Payload`, `KeepAlive`, `Disconnect`, `RelayWrap`. A path MTU probe
  is not a type of its own: it is a `KeepAlive` with header flag `FLAG_PROBE` (2), its body
  after the ack header zero padding up to the size under test. Receivers act on its acks and
  ignore the padding; `FLAG_PROBE` on any other type makes the packet malformed. Flag 1 is
  `FLAG_ACK_VALID` (the ack header carries an ack). (TRAN-03 review R3: this replaces the
  `PathProbe` type; types 8 to 15 stay free.)
- **ConnectToken** (sealed part, 1,024 bytes, XChaCha20-Poly1305 with the server-shared key,
  bound in its associated data to the protocol id, `WIRE_REVISION` and expiry):
  `{protocol_id u64, created u64, expires u64, client_id u64, timeout_s u16, server_addrs [≤ 32],
  c2s_key [32], s2c_key [32], user_data [256]}`. Public part: `{protocol_id, created, expires,
  server_addrs, nonce}`. Format owned here; minted by [online-services](online-services.md).
- **Channel layout**: declared in code; its `layout_hash` (blake3 of names, kinds and limits,
  plus any named schemas) is exchanged in the challenge response, echoed in `Connected` and
  checked.
- **Disconnect reasons** (one byte, in `Denied` and `Disconnect`): 0 `Timeout`, 1 `Closed`,
  2 `Kicked`, 3 `TokenExpired`, 4 `ProtocolError`, 5 `ServerFull`, 6 `Banned`, 7
  `LayoutMismatch` (INPUT-09). Codes are append-only and never reused. A new code is not a wire
  format change and does not bump `WIRE_REVISION`. A receiver reads an unknown code in `Denied`
  as `ProtocolError` and in `Disconnect` as `Closed`.
- **Conditioner profiles**: RON assets, e.g.

```ron
NetConditioner(
    seed: 7,
    upstream:   (latency_ms: 40.0, jitter: Normal(sigma_ms: 6.0),
                 loss: GilbertElliott(p_gb: 0.01, p_bg: 0.3, loss_good: 0.002, loss_bad: 0.25),
                 duplicate_p: 0.001, reorder_p: 0.005, bandwidth_bps: Some(2_000_000), outages: []),
    downstream: (latency_ms: 40.0, jitter: Normal(sigma_ms: 6.0),
                 loss: Random(p: 0.01), duplicate_p: 0.0, reorder_p: 0.005,
                 bandwidth_bps: Some(20_000_000), outages: [(start_s: 120.0, duration_s: 1.5)]),
)
```

- **Packet log dump**: binary ring dump `{magic "MNPL", version, connection id, entries: [{t_us,
  dir, seq, size, type, acks, channels[], first_64_bytes}]}`, convertible to pcapng (with dev keys
  decrypted) by `xtask net-dump`.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `net.mtu_floor` | 1200 | Initial and minimum datagram size |
| `net.mtu_max` | 1452 | PMTU probing ceiling |
| `net.timeout_s` | 10 | Disconnect after this long without packets |
| `net.keepalive_ms` | 250 | Idle keep-alive interval |
| `net.reliable_unacked_cap_kb` | 64 | Per-connection unacked reliable bytes before `WouldBlock` |
| `net.cc.enabled` | true | Delay-based congestion control |
| `net.cc.queue_delay_ms` | 25 | Queuing delay that triggers backoff |
| `net.token_expiry_s` | 30 | Connect token lifetime (enforced server side too). Equals online's `online.token_ttl_s` |
| `net.io_threads` | auto (1 per 64 conns, ≤ 4) | Server network IO threads |
| `net.allow_insecure` | false | Accept dev tokens (only compiled with `tools`) |
| `net.packet_log` | server: true, client: false | Keep the 2 s packet log ring |
| `net.conditioner` | none | Active conditioner profile name (dev/test builds only) |

## Integration points

| Module | Transport consumes | Transport provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority::Critical` for client poll, `FramePhase` hooks, server-mode loop with tick-deadline sleep | — |
| [memory](../core/memory.md) | `Pool<T>`, `Arena`, `MemTag::Network`, `MemoryBudget` | Buffer usage reports |
| [math](../core/math.md) | `QuantizedQuat`, `WorldPos`, `Rng` (conditioner) | Bit-level codecs for math types |
| [platform](../core/platform.md) | `NetSubmit`: `open_udp` with `UdpOptions`, `submit_datagrams`, `poll_datagrams`, the GSO/GRO segment size; `spawn_thread` for the server IO threads; monotonic high-resolution clock | — |
| [reflection](../core/reflection.md) | `Reflect`, `FieldInfo::attrs` (`net.bits`, `net.range`, `net.precision` as canonical text, REFL-04), `CVar<T>` | `#[derive(NetCodec)]` reading reflection attributes |
| [diagnostics](../core/diagnostics.md) | `tracing`, `Metrics`, `BudgetMonitor` | `euc.net.transport.*` spans and metrics |
| [replication](replication.md) | — | `Endpoint`, `Connection`, `Channel`, `BitWriter`/`BitReader`, `NetCodec`, `set_send_budget`, `available_bandwidth`, ack notifications (`is_acked`) for baselines |
| [prediction-lag-compensation](prediction-lag-compensation.md) | — | `Packet` timestamps (`remote_send_time`, `received_at`), `TransportStats` (RTT, jitter, loss) for `ClockSync` and buffer sizing; `Unreliable` input channel |
| [online-services](online-services.md) | Server-shared token key distribution | `ConnectToken` format and validation; `RelayProvider` |
| [anti-cheat](anti-cheat.md) | — | Malformed-packet and rate-limit counters per connection on `TransportStats`; transport owns and applies its short IP bans |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | `TransportStats` aggregates for network telemetry |
| editor-shell (studio) | — | `loopback_pair` for PIE; conditioner switching in the PIE toolbar |
| [verification](../ai-tooling/verification.md) | — | Conditioner profiles, load generator, fuzz targets |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` trait | `net.transport.*` commands |

**Interface requests**

- **platform**: answered. `NetSubmit` (`open_udp` with `UdpOptions` for dual-stack, `SO_REUSEPORT`,
  DSCP and buffer sizes; `submit_datagrams`; `poll_datagrams`; the GSO/GRO segment size) is in the
  platform spec, so transport never calls OS APIs.
- **online-services**: adopt the `ConnectToken` format defined here (transport owns the wire
  format; online-services owns minting and key rotation). `ConnectToken` is not in README §7.1's
  owned list for either module; proposed as transport-owned.

## Performance budgets

Measured on the dedicated-server reference VM (README §2.1, 16–32 vCPU) and the console-baseline
client unless stated. Benches in `euc_transport/benches`; load tests in `euc_net_sim`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Fixed per-datagram overhead (headers + tag, excluding IP/UDP) | 34 B | 40 B | Codec unit test |
| Seal + send one 1,200 B datagram (ChaCha20-Poly1305, batched) | ≤ 1.2 µs | 2.5 µs | `bench_seal_send` |
| Receive + open + ack-process one datagram | ≤ 1.5 µs | 3 µs | `bench_recv_open` |
| P3: server transport CPU per 60 Hz tick, 16 clients | ≤ 0.05 ms | 0.1 ms | `bench_load_16x60` (roadmap P3 server tick ≤ 3 ms) |
| P6: server transport CPU per 60 Hz tick, 150-participant session (150 clients, 2 datagrams each way per client) | ≤ 0.5 ms (main tick share) | 1.0 ms | `load_150x60` (roadmap P6 server tick ≤ 12 ms) |
| P6: server transport CPU per 128 Hz tick, session of ≤ 48 (48 clients) | ≤ 0.2 ms | 0.4 ms | `load_48x128` (roadmap P6 sessions of ≤ 48, ≤ 6 ms) |
| P7: server transport CPU per 128 Hz tick, 150-participant session (150 clients, densest pockets) | ≤ 0.4 ms | 0.8 ms | `load_150x128` (roadmap P7 / README §2.4 ≤ 6 ms) |
| Network IO threads CPU, heaviest load of the current phase | ≤ 30% of one core | 60% | Same load tests |
| Max connections per server process (relay/lobby role) | 10,000 at 20 Hz | — | `load_10k_relay` |
| Packets per second per process (receive) | ≥ 1M pps with GRO/io_uring on 4 threads | 500k pps | `load_pps` |
| Allocations on send/receive hot path | 0 | 0 | Counting allocator in benches |
| Added latency from transport (enqueue to wire, wire to message) | ≤ 0.2 ms | 0.5 ms | Loopback timestamp bench |
| Handshake to `Connected` with token | 1 RTT + 1 RTT (request/challenge) | 3 RTT | Integration test |
| Reliable message delivery under 5% random loss, 100 ms RTT | p99 ≤ RTT + 2·RTO | — | Conditioned integration test |
| Bit packer: write 1M ranged 10-bit values | ≤ 1.5 ms | 3 ms | `bench_bitpack` |
| Memory per connection (server, excluding packet log) | ≤ 300 KB | 512 KB | `net.memory` metric |
| Client transport CPU per tick | ≤ 0.05 ms | 0.1 ms | Client profile capture |

Resolution (delegated review, 2026-10-29): benches are ignored tests named `bench_*` in `euc_transport/tests/` that record through `euc_verify_harness::bench`, the convention every module follows, not `benches/` targets. Their baselines are generated from this table by `cargo run -p xtask -- budgets-sync --write`. `bench_bitpack` encodes 1,000,000 `range = 0..=1023` values through a derived type into a preallocated buffer.

Per-phase targets follow the [roadmap](../../archive/roadmap/README.md): P3 runs 16 players at 60 Hz;
P6 runs 150-participant sessions at 60 Hz (12 ms server CPU per tick) and 128 Hz only in
sessions of 48 or fewer (6 ms per tick); 150 participants at 128 Hz (README §2.4) is first
required in P7, in the densest pockets. Transport aims to use ≤ 10% of the server tick in each case.

**Resolution (delegated review, 2026-11-15): socket buffers and burst capacity (TRAN-27, D2).** A host that runs a server sets `net.core.rmem_max` and `net.core.wmem_max` to at least `net.socket_buffer_kb` × 1024 bytes, which is 4 MiB at the default; the limit is per socket. `net.socket_buffer_kb` defaults to 4096 and `net.io_threads` to 1. A server on a host below that runs, warns once at bind, and counts what it loses in `SocketInfo::os_dropped`. Measured on one host (4 cores of a 2.10 GHz Xeon virtual machine, Linux 6.18, loopback, release build, `ci-logs/tran27-bench/`): the kernel charged 832 bytes for each small datagram, so a 4 MiB grant held 10,082. With one IO thread, bursts of 8,192 datagrams lost no honest input in 5 of 5 runs at 4 MiB. At 2 MiB they lost up to 16 inputs in a kind in 4 of 5 runs. Under the bench's flood the IO thread spent 1.55 to 1.62 µs of CPU a datagram, about 620,000 datagrams a second. That figure is derived from bursts, not measured as a sustained rate. A network card's driver usually charges more per datagram than loopback does, so on other hosts a buffer holds fewer datagrams than these figures. A flood that lasts longer than the IO threads can drain is lost in the kernel whatever the buffer, and is counted in `os_dropped`. A measurement on reference hardware with a real network card is still open.

Ties to README §2.4: downstream ≤ 64 KB/s average per client (P6 onward; P3 ≤ 24 KB/s) is replication's budget, measured
as UDP payload. Transport overhead inside that payload at one datagram per 128 Hz tick is
34 B × 128 ≈ 4.3 KB/s (≈ 7%); at 60 Hz ≈ 2 KB/s (≈ 3%). IP/UDP headers add another 28 B per
datagram on the wire (≈ 3.6 KB/s at 128 Hz) and are reported separately in `TransportStats`.
Replication may send at 64 Hz during 128 Hz ticks for distant-only updates to reduce this.

## Open-source starting points

Verify current versions and licences at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `quinn-proto` (sans-IO core of `quinn`) | latest stable (0.11 line) | 0 | QUIC control/bulk streams (`euc_transport_quic`) over platform datagrams | QUIC streams have per-stream ordering and their own congestion model; not suited to per-tick game traffic; userspace TLS cost per connection | Keep for the control plane, driven by transport's own loop: the `quinn` front end needs an async runtime (`tokio` is excluded from runtime crates, KERNEL-D8) and opens its own sockets. Why: QUIC is the right tool for reliable bulk, wrong for 128 Hz state |
| `rustls` (with `aws-lc-rs` or `ring` provider) | latest stable | 0 | TLS 1.3 for QUIC | — | Keep; X25519MLKEM768 offered since TRAN-48 |
| `ml-kem` (RustCrypto, Apache-2.0 OR MIT) | 0.3 (0.3.8) | 0 | The ML-KEM-768 half of X25519MLKEM768 in `euc_tls` (TRAN-48; reviews/tran48-ruling.md) | Never independently audited; the hybrid keeps a connection as strong as X25519 if it is weak | Only inside `euc_tls`'s hybrid; a change to its locked version is a crypto change for a person's review. Drop it when ring or `rustls-ring` gains ML-KEM |
| `chacha20poly1305`, `aes-gcm` (RustCrypto) or `aws-lc-rs` AEAD | latest stable | 0 | Per-packet AEAD | RustCrypto is portable but slower than assembly-optimised `aws-lc-rs`; check console availability | Start with `aws-lc-rs` where available, RustCrypto elsewhere, behind our `PacketCrypto` trait. Bench both; pick per platform |
| `snow` | latest stable | 0 | Noise IK handshake for listen servers/LAN | — | Keep; small, audited, Apache/MIT |
| `renet` / `renetcode` (netcode.io in Rust) | latest stable (1.x line) | 1 (reference + selective reuse) | Bootstrap P3: connect tokens, channels, reliability, conditioner ideas | Single-threaded socket loop, no batched IO, allocation per message, limited congestion control, no PMTU | Use as a P3 bootstrap behind our API if it saves time, then replace with the in-house sans-IO stack by P6. Why: 150 clients at 60 Hz (P6) and 128 Hz (P7) need zero-alloc batched IO and tick-aligned scheduling |
| `netcode.io` / `reliable.io` (C reference by Glenn Fiedler) | 1.x | Reference | Protocol design reference and interop test vectors for tokens | C, no Rust | Use spec and test vectors only |
| GameNetworkingSockets (Valve, BSD-3) | latest | Reference | Design reference: relays, lanes, message fragmentation, SDR | C++; FFI not wanted | Study only; informs relay and lane design |
| `str0m` | latest stable | 1 (later) | ICE/STUN for NAT traversal; WebRTC datachannels if we ever ship browser clients | WebRTC stack is heavier than we need for native | Use ICE/STUN parts only in v2; native hole punching stays in-house |
| `io-uring` (crate) | latest stable | 1 | Linux `io_uring` submission in the platform backend | Raw; safe wrapper ours | Wrap inside `euc_platform` (unsafe allowed there), not in transport |
| `socket2` | latest stable | 0 | Socket options (`SO_REUSEPORT`, buffer sizes, DSCP) | — | Keep, inside `euc_platform` |
| `bitvec` / `bitstream-io` | latest stable | Reference | Bit-packing reference and test oracle | Generic, slower than a specialised 64-bit scratch writer | In-house `BitWriter`; use these only as property-test oracles |
| Wireshark (GPL tool, not linked) | latest | Tooling | Packet inspection via our Lua dissector | GPL applies to the tool only; our dissector script is separate | Ship dissector as a dev tool outside runtime crates |

Nothing open-source today gives the combination we need (sans-IO, zero-alloc, tick-aligned
scheduler, batched server IO, delay-based game congestion control, built-in conditioner), so the
v2 core is in-house. The crates above remove risk from crypto, QUIC and TLS, which we should not
write ourselves.

## Everything needed to be fully operational

- **Platform backends**: `NetSubmit` batched UDP in `euc_platform` for Linux (`io_uring`, GSO/GRO), Windows
  (RIO/IOCP), macOS, and console private backends (platform SDK socket APIs, which require
  first-party developer accounts and NDAs).
- **Kernel** `Critical` client poll jobs and the server-mode loop; platform `spawn_thread` for the
  server IO threads.
- **Key management**: server-shared token key rotation (online-services secret store, 24 h
  rotation, two keys valid during overlap); keys never in source or logs.
- **Relay infrastructure**: Eucalyptus relay deployable in `services/relay` (container), regional
  deployment via online-services fleet tooling; platform relay plugins where required.
- **Loopback + conditioner** wired into PIE (editor toolbar dropdown of profiles, live stats
  graph).
- **Tooling**: `xtask net-dump` (packet log to pcapng), Wireshark Lua dissector, `euc_net_sim`
  load generator CLI (`--clients 150 --tick 128 --profile cross_continent`).
- **Fuzzing infrastructure**: `cargo fuzz` targets for the packet parser, token opener, reassembly,
  bit reader; corpora stored in-repo.
- **Docs**: rustdoc with examples, `AGENT.md` with invariants, protocol spec page (this doc's
  packet format) kept in sync by a golden test on header layout.
- **Security review**: external audit of handshake, token and replay-window code before P6 public
  launch.

### Definition of done (v1, P3)

- [ ] All "What to build" items 1–9, 11–13, 15, 16, 18–22 exist behind the API in this doc (10, PMTU discovery, is v2; 14, the QUIC control plane, is built with its first consumer, moved to P6 by the 2026-12-15 ruling (TRAN-05); 17, NAT traversal, may be relay-only in v1).
- [ ] 16 clients at 60 Hz in the P3b mission over real UDP with encryption on, across regions with the `cross_continent` profile, no disconnects in a 1-hour soak.
- [ ] Loopback PIE behaves identically to sockets for replication tests (same message order under the same conditioner seed).
- [ ] Zero allocations on the hot path (counting allocator test).
- [ ] Fuzzers run 1 CPU-hour per target per night with zero crashes for 14 consecutive nights.
- [ ] Insecure dev path absent from shipping builds (`cargo build --release --no-default-features --features client` contains no `insecure` symbols; checked in CI).
- [ ] Agent surface registered and covered by contract tests.

v2 (P6) adds: in-house sans-IO stack (no bootstrap crate), batched IO on all server platforms,
150 clients at 60 Hz and 48 clients at 128 Hz within budget, PMTU discovery, delay-based
congestion control tuned on telemetry, platform relays. v3 (P7) adds: 150 clients at 128 Hz
within budget, 10k-connection relay/lobby processes, multi-path
(Wi-Fi + cellular) failover, shard-to-shard server links for server meshing.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Header encode/decode, sequence reconstruction across wrap, replay window, ack bitfield, RTO estimator, token seal/open, channel ordering | 100% of listed behaviours; line coverage ≥ 90% for reliability and crypto glue |
| Property | Random message streams per channel through the sans-IO stack with a random conditioner: reliable channels deliver exactly once (ordered where declared); sequenced never deliver older-than-newest; unreliable never duplicate | 10k cases per CI run, 1M nightly, zero violations |
| Property | Bit packing: `decode(encode(x)) == quantise(x)` for every codec primitive and every derived `NetCodec` in the workspace | Zero mismatches; no panics on random input to `decode` |
| Model check | Connection state machine and reliability window modelled with `stateright` (or TLA+ spec kept in-repo) | No reachable invalid state; liveness under fair loss |
| Fuzz | Packet parser, token opener, fragment reassembly, `BitReader`, `NetCodec` decoders | Zero crashes, zero hangs > 10 ms per input, zero allocations > 64 KB per input |
| Security | Spoofed-source flood (1M pps of `ConnectionRequest`): server allocates zero connection state; amplification factor ≤ 1.0 for unvalidated peers; replayed packets rejected | All pass |
| Integration | Client/server over real UDP with each conditioner profile; reconnect after outage; PMTU discovery reaches 1452 on a clean path and settles at the largest size the path carries, at or below 1300, on a path dropping > 1300 B (TRAN-03 review correction) | All pass |
| Determinism | Same seed + same inputs through loopback + conditioner produce identical delivery traces | Bit-identical traces across 3 runs and worker counts 1/4/14 |
| Perf | Bench table above | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Load / soak | Phase load test for 1 hour (P3 `load_16x60`; P6 `load_150x60` and `load_48x128`; P7 adds `load_150x128` and `load_10k_relay`) | Budgets held; no memory growth > 1% after warm-up; zero disconnects not caused by the profile |
| Interop | MNP token vectors from the reference netcode.io spec (where formats align) and between builds N and N-1 during rolling deploy | Pass |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: public types from this doc as stubs; compile-only. Context: API sketch, workspace conventions.
2. **Bit packing + `NetCodec` derive**: `BitWriter`/`BitReader`, primitives, derive macro reading `euc_reflect` attributes. Gate: property round-trip tests, fuzz `BitReader`, `bench_bitpack`.
3. **Sans-IO core**: header codec, sequence/ack, reliability, channels, scheduler, fragmentation, all as pure state machines with an injected clock. Gate: property tests per channel kind, state-machine model check.
4. **Crypto and handshake**: `PacketCrypto` trait, AEAD providers, connect token open, challenge cookie, replay window, Noise IK path. Gate: security tests, fuzzers, human review.
5. **Conditioner and loopback**: `euc_net_sim`, profiles, deterministic traces. Gate: determinism test.
6. **Portable socket backend** (non-batched) and client poll job integration. Gate: integration tests over real UDP.
7. **Bootstrap path (optional)**: if task 3 lags behind P3 needs, adapt the Tier 1 bootstrap crate behind the same API; replace later.
8. **Batched server IO**: transport IO-thread loops over platform `NetSubmit` (backends in `euc_platform`). Gate: `load_150x60`, `load_48x128`, `load_pps` (P6); `load_150x128` (P7).
9. **Congestion control and PMTU**. Gate: conditioned integration tests, bandwidth tracking accuracy within ±10% on capped links.
10. **QUIC control plane** (`euc_transport_quic`). Gate: blob transfer and control RPC integration tests.
11. **Relays and NAT traversal**. Gate: hole punching across the NAT emulator in CI (network namespaces with `iptables` NAT types: full cone, restricted, symmetric).
12. **Diagnostics, packet log, dissector, agent surface**. Gate: agent surface contract tests.

### Context to give agents

- This doc, the `euc_platform` socket API, the reflection attribute spec (`FieldAttr`), the
  kernel `JobSystem` API, and for crypto tasks the netcode.io token spec and RFC 8439 (ChaCha20-Poly1305).
- For the sans-IO core: the "Packet format", "Channels and reliability" and "Packet scheduler"
  subsections verbatim, plus the property-test oracle definitions.

### Invariants to put in every prompt

1. No per-connection state is allocated before a valid challenge cookie is returned.
2. A nonce (sequence, direction) is never reused with the same key.
3. Parsing untrusted bytes never panics, never allocates unboundedly, and never reads out of bounds; every length is checked against remaining bytes first.
4. Reliable messages are delivered exactly once; ordered channels in order; sequenced channels never deliver an older message after a newer one.
5. The sans-IO core never reads the wall clock or touches sockets; time comes in as `NetInstant`.
6. Zero heap allocation on the send/receive hot path.
7. Insecure/dev code paths compile only with the `tools` feature.
8. No OS socket call outside `euc_platform`; the only threads transport creates are the server network IO threads (README §8.2), via platform `spawn_thread`.

### Known traps for agents

- Using `unwrap()` or slice indexing on received data; reviewers and fuzzers must catch it.
- Treating loss as congestion (halving rate on random Wi-Fi loss) because that is what TCP-style references do.
- Incrementing nonces per message instead of per packet, or reusing a sequence after reconnect with the same keys.
- Making tests pass by increasing timeouts or disabling the conditioner.
- Adding a `HashMap<SocketAddr, Connection>` lookup on the hot path instead of the connection-id slot table.
- Letting unreliable messages exceed one MTU and silently fragmenting them.
- Copying third-party crate APIs into our public API (keep them behind traits).

### Human review required

- All crypto, handshake, token and replay-window code; any wire format change; DoS limits;
  congestion control constants; dependency additions; anything under `unsafe` in the platform
  backends.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `net` (tool names use underscores, EMCP-D9). Reads need
`world.read`. `set_conditioner` and `disconnect` need `net.simulate`, `packet_log` needs `capture`,
and `load_test` needs `net.simulate` and `session.manage`, plus `perf.measure` for its budgets.
Mutating commands are disabled on shipping servers; all calls are audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `net_list_connections` | `{endpoint?}` | `[{id, client_id, state, srtt_ms, loss, send_bps, recv_bps, mtu}]` | None |
| `net_stats` | `{connection}` | `TransportStats` JSON | None |
| `net_channel_layout` | `{endpoint?}` | `[{id, name, kind, priority, max_bytes}]`, `schemas` (`[{name, hash}]`), `layout_hash` | None |
| `net_set_conditioner` | `{endpoint, profile_name? , custom?: NetConditioner}` | `{ok}` | Changes simulated link (dev/test builds only) |
| `net_list_profiles` | — | `[{name, summary}]` | None |
| `net_packet_log` | `{connection, seconds ≤ 2}` | `{dump_id, entries}` (headers only by default) | Stores dump in session |
| `net_disconnect` | `{connection, reason}` | `{ok}` | Disconnects client |
| `net_load_test` | `{clients, tick_hz, duration_s, profile, payload_bytes}` | `{report: {cpu_ms_p50/p99, pps, drops, budgets_ok}}` | Spawns synthetic clients in a headless session |
| `net_encode_preview` | `{type, value_json}` | `{bits, bytes_hex, quantised_value_json}` | None; shows quantisation error for a `NetCodec` type |

Invariants exposed via `net.transport.invariants`: the eight invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3 | Sans-IO core (or wrapped bootstrap behind our API), portable sockets, tokens, channels, conditioner, loopback, relay-only NAT story | P6 load tests: 150 × 60 Hz exceeds 1.0 ms per tick or 48 × 128 Hz exceeds 0.4 ms; allocation on the hot path; congestion behaviour poor in telemetry |
| v2 | P4–P6 | In-house everything except crypto/QUIC; QUIC control plane (P6, TRAN-05, when it has a consumer); batched IO on all server platforms; PMTU; delay-based CC tuned with telemetry; platform relays; hole punching | P7 needs: 150 × 128 Hz in the densest pockets, server-to-server links for meshing, 10k-connection processes, multi-path |
| v3 | P7 | Shard-to-shard links (low-latency reliable lanes between servers in one region), multi-path failover (Wi-Fi + 5G), kernel-bypass option (AF_XDP) for relay hosts, post-quantum hybrid handshake, hardware crypto offload where NICs support it | — (10-year target) |

10-year notes: expect ubiquitous low-latency 5G/6G and edge compute; the transport should allow
game servers at metro edges with relay fallbacks, and treat multi-path as normal rather than
exceptional.

## Risks and open questions

- **Console socket constraints.** Platform SDKs may restrict raw UDP, require platform relays or
  mandate their encryption. Mitigation: `RelayProvider`/`DatagramPath` abstraction from v1; keep
  MNP encryption optional only where the platform layer already guarantees it (human decision).
- **The relay's trust boundary** (TRAN-35, reviews/tran35-relay-framing-ruling.md). A trusted
  gateway may claim any player address, and trust is by source address, so it is safe only on
  loopback, inside the server's network namespace: any process there can claim an address (it
  could already flood the game port). Linux's `net.ipv4.conf.*.route_localnet` must stay 0, or
  loopback sources could arrive from the wire. No byte-transparent UDP forwarder (a socat tunnel,
  a dev relay, a sidecar proxy) may send to the game port from a trusted address, since it would
  carry internet-made frames inside the boundary. An off-host gateway, or a public relay reusing
  the frame (TRAN-07), needs an authenticated frame (a MAC under a deployment key never kept in
  settings) and a ruling of its own. A compromised gateway can make bans and limits hit innocent
  addresses or dodge them; it cannot read or forge MNP packets.
- **Middlebox interference** (UDP blocked on some corporate/campus networks). Mitigation: QUIC
  over UDP 443 first; last-resort TCP/WebSocket relay tunnel (higher latency, flagged in UI).
- **DoS at scale.** Volumetric attacks exceed what in-process filtering can absorb. Mitigation:
  cloud scrubbing at the fleet edge (online-services), relays hide server IPs, token gating.
- **Delay-based CC on shared links.** Can starve against loss-based TCP flows on the same link.
  Mitigation: floor at the replication minimum budget (16 KB/s); tune with telemetry in P6.
- **Bootstrap crate drift.** If we adopt a Tier 1 bootstrap in P3 its semantics may leak.
  Mitigation: property tests are written against our API, not the crate.
- **Note (delegated review, 2026-10-29):** two follow-ups the `NetCodec` derive leaves open. (1) If reflection records each field's resolved scalar kind, the rule that keyed fields are spelled as primitives can be lifted in the derive and the runtime parser together. (2) An editor range (`#[reflect(hint(range(..)))]`) wider than a field's `net.range` lets the inspector set a value the wire refuses (integers) or clamps (floats). A lint could compare the two. `net.delta` is reserved for replication's integer delta coding and is refused until it has a meaning.
- **Note (TRAN-03 review, 2026-11-01), before any external build:** the engine has no MNP wire revision of its own; the protocol id comes from the game. A wire change such as the TRAN-03 path probe would make builds with different engines misparse each other instead of failing authentication. A follow-up should fold an engine-owned MNP wire revision into the associated data next to the game's protocol id. A second follow-up: back off the fallback restart (1, 2, 4 … 60 s) so a flapping path or a peer withholding acks cannot keep a connection re-searching, which would also trim the roughly 25 probes sent from spare budget during a 5 s outage in mid-search. Filed as TRAN-10, together with the first-byte reservation.
- **Note (TRAN-03 review, 2026-11-01):** a larger path MTU does not speed up large reliable messages yet. Fragments are sized for `net.mtu_floor` (1,158 bytes of payload), so a 1,452-byte datagram still carries one fragment; only small messages coalescing beside it benefit. A follow-up could size fragments so that k fit a floor datagram and k + 1 a 1,452-byte one, or size them at send time and re-split on a fallback.
- **Note (TRAN-02 review, 2026-11-02):** later per-connection work on the IO threads needs steering by connection id (a reuse-port BPF program), because a 4-tuple moves when a client's NAT rebinds or a QUIC connection migrates.
- **Note (TRAN-11 review, 2026-11-05):** the per-packet AEAD runs on ring's ChaCha20-Poly1305 because RustCrypto's autodetected AVX2 Poly1305 cost about 1.2 µs per message; revisit if upstream fixes it. AES-GCM would cut seal and open by a further 3× on CPUs with AES instructions, but is a wire and crypto change for a person.
- **Note (TRAN-14 review, 2026-11-06):** the handshake limiter keys IPv6 by /64, so a holder of a /56 or /48 can still spread over 256 or 65,536 prefixes; the 256 buckets cap the total either way. Teredo clients of one Teredo server and link-local peers each share one /64. Wider keying would starve shared prefixes, so /64 stays.
- **Note (TRAN-17 review, 2026-11-09): spoofing against the receive budgets.** The IO threads' per-source budget is keyed by source address alone, because they do not parse MNP. Off-path, an attacker who knows a player's IP and port, on a network that allows source spoofing, can spend that player's per-source budget and drop their datagrams. Without the budget the same spoofed flood would fill the shared inbox and starve every peer on that IO thread, so the budget shrinks the blast radius to the victim but does not remove it. An on-path attacker can always drop or delay a player's datagrams; that is inherent. The long-term fix is per-connection work on the IO threads, steered by connection id with a reuse-port BPF program (the TRAN-02 note above), where the sequence check can run before the budget is spent. A host rotating its source port escaped the per-source budget and filled the inbox, starving the honest peers on that IO thread (0 of 4,000 inputs on time in TRAN-17's bench); TRAN-18 bounds it: confirmed peers go first, and unconfirmed sources share a quarter of the inbox with a budget per IP (inputs kept, with 0 to 16 of 4,000 lost across bench runs). A second edge: the IO thread stamps a batch when it reads it, so an IO thread descheduled for T seconds reads its backlog stamped together, and a source whose backlog exceeds the burst plus the refill, 120 + 4,000 × T datagrams at the defaults, loses the excess. At an honest client's rate that needs a long stall (a 240 fps client sends about 96 in 100 ms), but it is real under heavy load. Refilling from kernel receive timestamps (`SO_TIMESTAMPNS`) instead of read time would close it.
- **Note (TRAN-18 review, 2026-11-09): what the confirmed priority leaves open.**
  - **Spoofed confirmed addresses.** An off-path attacker who spoofs a connected player's IP and port gets confirmed priority. Each address is still held by TRAN-17's per-source budget (twice the rate, a burst of 120). But the exposure grows with how many player addresses the attacker knows: with every player's address, and a network that allows spoofing, the inbox can be filled under confirmed priority. The long-term fix is per-connection checks on the IO threads, steered by connection id.
  - **A flooder behind a shared address (accepted).** The per-IP bucket is shared by everyone behind one carrier-grade NAT address. Players already connected there are confirmed and unaffected, but new joins from that address are delayed while the flood lasts, by chance: in the rotating-flood test a join from the flooder's IP took from 3 steps to longer than the 400-step flood. Once the flood stops it joins (the test bounds it).
  - **Join waves behind one address (CGNAT).** A join wave behind one IPv4 address is paced by TRAN-14's handshake limiter, which this WP leaves unchanged. The IO bucket could not bind first then. Since TRAN-53 it can: two bursts are 80 against its 60, and past about 100 waiting clients their resends pass 1,000 a second. What is shed is sent again, so a wave is slowed and nothing breaks; raise `net.io_unconfirmed_ip_per_s` for a larger one. Computed, not measured: 64 joins need at least 128 limiter tokens (a request and a response each) against a burst of 40 and then 20 a second, so the last joins at least about 4.4 s after the first, and later in practice, because every waiting client resends every 100 ms and spends tokens too. Since TRAN-53 the responses have a budget of their own and both are settings: measured, a hundred joins behind one address take about 3 s at the defaults.
  - **A distributed flood.** A flood from many IPs fills the unconfirmed quarter. New joins then stall until it ends, and confirmed peers are unaffected.
  - **Capacity per IO thread (TRAN-19).** Each thread's inbox is sized at bind from its even share of `net.max_connections`: one 60 Hz drain at `net.recv_datagrams_per_s` (34 datagrams at the defaults) from each, plus the 240-slot unconfirmed share. At the defaults that is 5,340 on one thread (8.1 MB) and 1,940 on each of three (3.0 MB). An honest client at the help's 1,000 fps bound sends half that rate, so a thread holds twice its even share; Linux's `SO_REUSEPORT` hash is not even, and a thread given more than twice its share at that bound can still drop. Past 8,192 slots a thread (12.3 MB, 464 clients at 1,000 fps or 232 at the full rate) the cap binds: `bind` logs a warning naming how many fit, and datagrams past a full inbox are dropped and counted (`io_dropped`). The drain is one tick at `TransportConfig::server_tick_hz` (60): at 30 Hz a thread has room for 67 datagrams from each (TRAN-54), and netcode refuses a server whose inboxes were sized for a faster tick than it runs at.
  - **A stalled tick (TRAN-19 review F4, accepted).** A game thread that stalls takes several drains' worth at once: a 100 ms stall is six. 150 clients sending inputs at 60 Hz (900 datagrams) still fit; at the help's 1,000 fps bound (about 15,000) they do not, and the inbox drops the newest datagrams, the freshest inputs, counted in `io_dropped`. The inbox is not sized for stalls, which would multiply its memory; inputs carry redundancy.
  - **The endpoint's work a tick (TRAN-19 review F6).** The old 960-slot inbox bounded what the endpoint opened a tick whatever the configuration; now connected peers can deliver up to about 5,100 datagrams a tick at the defaults, each opened by AEAD. That is the configured budget made reachable, not a new surface: only token holders are confirmed, and the endpoint sheds past `net.recv_datagrams_per_s` before decryption. Measured (`bench_full_inbox_150_udp`, one IO thread, 150 connected clients at 33 datagrams a 60 Hz tick, 4,950 opened a tick): the server's poll and flush take a median of 2.7 ms and a p99 of 4.8 ms against the 12 ms P6 tick. If a game's tick has no room for that, the knob is `net.recv_datagrams_per_s`.
- **Packet keys come from the token, so they repeat whenever a token is used twice.** A server
  never readmits a token it remembers (TRAN-13), but a token listing several servers can open a
  connection on each, and a token reused after a server restart opens a second one on the same
  server; each starts its sequences at 0 under the same keys. Netcode.io accepts the same.
  Deriving per-connection keys from the token's keys and a server-chosen salt carried in the
  challenge would end it, but that is a wire and crypto change for a person. Online services
  should also rate-limit token minting per account and per server: filling one server's cache
  takes at least 65,536 / `net.token_expiry_s` tokens a second for it.
- **Decided (Ollie, 2026-12-01, project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S, item 1 "Yes"): browser clients.** This was the Open question "do we need browser
  clients (WebTransport) for spectating or cloud streaming front-ends?", whose lean was no.
  Browser game clients connect over WebTransport: unreliable datagrams carry the same packets as
  UDP, with the transport's own channels, reliability and encryption, and the MTU capped at the
  session's datagram size (TRAN-34). A separate gateway `service` relays each session to the
  dedicated server over loopback UDP, so the server links no async runtime (TRAN-35). The design is
  in [web-play.md](../../web-play.md) ("Online"). The gateway's crates are decided when they are
  added.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| TRANSPORT-D1 | Custom UDP protocol (MNP) for per-tick traffic, QUIC only for control and bulk | One sequence/ack space and congestion model across channels, tick-aligned flushing, minimal overhead | QUIC datagrams + streams for everything (two congestion paths, more overhead); TCP (head-of-line blocking) |
| TRANSPORT-D2 | Sans-IO protocol core | Deterministic tests, fuzzing, loopback and conditioner with no special cases | Socket-coupled state machines |
| TRANSPORT-D3 | netcode.io-style connect tokens with embedded traffic keys | Zero extra key-exchange round trips; no state before cookie; backend controls admission | DTLS handshake per connection (more round trips, more state); unauthenticated UDP |
| TRANSPORT-D4 | Noise IK for listen servers and LAN | Works without a backend; small audited library | Self-signed TLS |
| TRANSPORT-D5 | ChaCha20-Poly1305 default, AES-GCM when hardware supports it | Constant-time everywhere, fast on all CPUs | AES-only (slow without AES-NI); no encryption (cheating, privacy) |
| TRANSPORT-D6 | Delay-based congestion control that ignores uncorrelated loss | Wireless loss is not congestion; games need stable rates | TCP-style loss-based AIMD |
| TRANSPORT-D7 | 1,200-byte MTU floor with PMTU probing up to 1,452 | Safe across tunnels/VPNs; larger when the path allows | Fixed 1,400 (fragmentation on tunnels) |
| TRANSPORT-D8 | Transport-owned network IO threads on servers, created with platform `spawn_thread` | README §8.2 lists them as the transport exception to kernel-only threads; dedicated, pinned IO | A kernel service-thread API (the kernel has none); IO only in tick jobs (latency and batching suffer) |
| TRANSPORT-D9 | Codecs generated from `euc_reflect` attributes | One definition drives editor, schema and wire format | Hand-written serialisers per type |
