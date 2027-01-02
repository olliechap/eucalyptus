# Online services (`euc_online`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | networking |
| Layer | L5 Product and services |
| Crate(s) | `euc_online` (client SDK, shared proto types), `euc_online_svc` (axum/tonic services: matchmaker, fleet, accounts, voice signal, persistence), `euc_direct_join` (joining through a store with no services), `euc_voice` (voice in a match) |
| Depends on | [transport](transport.md), [replication](replication.md), [gameplay-framework](../gameplay/gameplay-framework.md) (data contracts only, no `euc_gameplay` crate edge), [diagnostics](../core/diagnostics.md); downward extras: [platform](../core/platform.md) (`PlatformServices`, client SDK), [anti-cheat](anti-cheat.md), [audio-engine](../audio/audio-engine.md) (`push_voice`, client SDK); as data: [packaging-deployment](../build-ops/packaging-deployment.md) (server image digest) |
| Used by | Game client and dedicated server, [telemetry-liveops](../build-ops/telemetry-liveops.md); as data: [packaging-deployment](../build-ops/packaging-deployment.md) (entitlement ids) |
| Phase first needed | P3 (v1); co-op sessions at P4; v2 at P6; v3 at P7 |
| Status | Design |

## Implementation status

**Done.** `euc_online` (L5, shared), the client SDK (ONLN-01, done). The wire contract is `proto/online/{account,party,social,match,voice,ledger}.proto` (package `euc.online.v1`, services `Accounts`, `Parties`, `Social`, `Matchmaker`, `Voice` and `Ledger`). `cargo run -p xtask -- proto` compiles them with `protox` and writes the Rust with `prost-build` (no `protoc`, no build script) to `src/wire/online.rs`, checked in and `#[doc(hidden)]`, with a path constant per service method; `xtask ci` runs `proto --check`. `proto/online/fields.lock` lists every message field and enum value by number, and the check fails when a locked number is removed without `reserved` or names something else. The spec's types (`MatchRequest`, `MatchTicket`, `ServerAllocation` with transport's `ConnectToken`, `Session`, `PlayerProfile`, `PartyId`, `VoiceChannel`, `MatchConfig`, `MatchResult`, `LedgerEntry`, the ids) are the API and convert to and from the wire; reading checks every id length, enum, address and required field. Every id (account, session, party, ticket) is 128-bit, 16 little-endian bytes on the wire; an account id is opaque and random and is not the transport `ClientId`. `OnlineClient` has `login`, `create_party`, `queue` and `accept`: each returns a `Call` handle at once, polled until ready or past its deadline (then cancelled, `OnlineError::Timeout`), over an `OnlineTransport` trait that queues encoded requests with their deadline and never blocks: a call with no reply by its deadline is forgotten (the client reports `Timeout`), and a reply that arrived in time is kept for `REPLY_LINGER` past it, so a late poll still gets it and a dropped `Call` holds nothing for long. No async runtime: `xtask check-server` refuses `tokio`, `async-std`, `smol` and `async-executor` in the normal closure of every shared, server and client crate, skipping edges only WebAssembly targets ask for: `target_arch` wasm32/wasm64, `target_family = "wasm"` or `target_os = "emscripten"`, alone or as a direct term of `all`. `FakeOnline` is the services in process, with no sockets or threads: dev login, parties, a queue the test proposes by hand, and allocations whose connect tokens a loopback `euc_transport` server accepts. Tests: the contract test (`tests/contract.rs`): queue, accept and join end to end; the refusals a service makes; polling, timeouts and cancelling, and a reply that arrived in time surviving a late poll; every type through the wire; truncated and flipped replies are errors, never panics.

**Done (region ping beacons, ONLN-06, done).** `euc_online::beacon`: a ping and a pong are 16 bytes (the magic `0x0E 'E' 'U' 'C'`, whose first byte is clear of MNP, QUIC, STUN and DTLS, version 1, kind 0 ping or 1 pong, two zero bytes, a little-endian `u64` nonce). `beacon_reply` answers an exact, valid ping with the pong of its nonce, the same size, and nothing else (a pong, any other length, magic, version, kind or reserved byte). `BeaconResponder` does that over transport's `DatagramIo` (`UdpIo` for a real socket), at most `max` datagrams per `poll`, with no state per sender (ONLN-15 added a fixed table of rate buckets), and drops a ping from a source port below 1024. `RegionPinger` sends 5 pings to each region's beacon, a round every 50 ms, through a `DatagramIo`, with nonces from the caller's seed and a `NetInstant` passed in, so it reads no clock. A pong counts only from the beacon it was sent to (IPv4-mapped addresses compared as IPv4), with the nonce of a ping still waiting, within 1 s. The `PingVector` gives each region's median round trip in microseconds (the lower middle of an even count), or none when fewer than 3 pings came back. A pong's round trip is taken when `poll` sees it, so it includes up to one poll period: the owner polls every few milliseconds from an IO job while a measurement runs (about 1.2 s), not once a frame. `pick(max_rtt_ms, preferred)` takes the first preferred region at or under the limit, or none, or with no preference the lowest round trip at or under it, ties to the lower region id, and `under` lists the regions at or under it. That is the rule `online.max_rtt_ms` and `online.region` describe; both stay not live until the WP that reads them (ONLN-05 or ONLN-08). ONLN-05 runs the beacon process, publishes each region's endpoint and adds the per-source reply cap before any beacon is reachable outside a local cluster; ONLN-08 sends the vector with the ticket. Tests (`tests/beacon.rs`): `beacon_answers_only_pings`, `beacon_first_byte_is_not_mnp_quic_or_stun`, `beacon_drops_low_source_ports`, `pinger_takes_the_median_of_five_and_counts_losses`, `late_pongs_and_failed_sends_are_lost`, `pinger_matches_ipv4_mapped_beacon_addresses`, `ties_go_to_the_lower_region_id`, `ties_and_the_cap_are_in_microseconds` and `a_real_beacon_on_loopback`.

**Done (gRPC-Web transport, ONLN-11, done).** `grpc_web(endpoint)` returns three handles over one call table (an `Arc<Mutex<_>>` held only for bookkeeping, never across IO): the front `GrpcWebTransport`, the `OnlineTransport` an `OnlineClient` owns, whose `start`, `poll` and `cancel` never block and which holds no socket type; `GrpcWebDriver`, whose `drive(now)` does only non-blocking IO (expiry, the connections of cancelled or expired calls closed, a liveness read before an idle connection takes a call, writes that never offer taken bytes again, reads in 16 KiB pieces, `IDLE_CLOSE` 30 s); and `GrpcWebConnector`, whose `connect(now)` does the only blocking steps (name lookup, `connect_timeout`, the `euc_tls` handshake, each bounded by what is left of the call's deadline, then `set_nonblocking`). The owner runs the driver while `wants_drive()` holds and the connector while `wants_connect()` holds, each as its own `Background` kernel job, one of each at a time; `euc_online` spawns no thread. Plain HTTP goes only to a loopback IP literal or `localhost` (127.0.0.1, then ::1), with no lookup; `new` never resolves a name. The connector's address cache looks up again after `DNS_REFRESH` (5 min) or when every address failed, keeps the old addresses on a failed lookup and backs off `LOOKUP_RETRY` (5 s), fails waiting calls at once with no addresses, tries at most `MAX_ADDRESSES` (4) with the last good one first, and splits the remaining deadline evenly across them; the resolver is injectable for tests. Limits: `MAX_CONNECTIONS` 4, `MAX_QUEUED_CALLS` 64, `MAX_MESSAGE_BYTES` and `MAX_AUTH_BYTES` checked at `start`. An open is bounded by the latest deadline among the calls still live and waiting when it begins (an earlier call still reports `Timeout` at its own deadline); a failed open fails those calls, if still waiting, with `Transport` naming the step (`tls: ` and `euc_tls`'s text for TLS), and a call queued during the open waits for the next one. The platform trust store is read by the connector on its first TLS open, never in `grpc_web()`; a failure to build the TLS client fails the waiting calls and is not kept, so a later open tries again. The socket side is not built for WebAssembly, so a web build links no rustls. Tests (`tests/grpc_web.rs`, scripted servers on loopback, and unit tests over a scripted in-memory stream): `a_reply_in_one_frame_split_across_reads_and_chunks`, `keep_alive_reuses_one_connection_and_close_ends_it`, `stale_idle_connection_is_replaced`, `cancel_in_flight_closes_the_connection`, `queued_call_past_its_deadline_is_never_sent`, `a_reply_that_arrived_in_time_survives_a_late_poll`, `http_status_without_grpc_status_maps`, `limits_at_start`, `the_token_never_appears_in_a_debug_or_an_error`, `large_request_over_tls`, `truncation_without_close_notify_is_an_error`, `a_certificate_for_another_name_fails_in_the_connector`, `deadline_during_handshake`, `front_never_waits_for_a_blocked_connector`, `slow_lookup_does_not_fail_later_calls`, `drives_on_background_jobs`, and in the crate `partial_writes_are_never_offered_again`, `deadline_during_write`, `deadline_during_read`, `grpc_timeout_counts_queue_time`, `dropping_the_front_closes_every_connection`, `idle_connections_close_after_idle_close`, `dns_cache_rules`, `connector_budget_splits_the_deadline`, `plain_accepts_only_loopback_literals_and_localhost` and `bad_host_refused_at_new`. The sans-IO layers build for every target. `http1` is a self-contained HTTP/1.1 reader and request-head writer (std and core only, its own error enum with fixed texts): fed bytes in any split, it yields the head, the de-chunked body bytes and the end, one at a time in byte order, so a caller that stops at its first error stops at the same place whatever the split. It reads `Content-Length`, chunked and close-delimited bodies (the last only on a clean close), skips up to `MAX_INFORMATIONAL` (4) 1xx heads and refuses `101`, and refuses bare CR or LF, obs-fold, whitespace before a colon, a repeated `content-type`, differing `Content-Length`s, `Transfer-Encoding` with `Content-Length` or on HTTP/1.0 or other than `chunked`, and every length past `MAX_HEAD_BYTES` (16 KiB), `MAX_HEADERS` (64) and `MAX_CHUNK_LINE` (1 KiB). `grpc_web` writes a unary request (`grpc-timeout` rounded up to at most 8 digits, `authorization: Bearer <lowercase hex>`, the `host` header with `:port` unless 443 and IPv6 in brackets, after a host syntax check) and reads the reply: a data frame at most once, then one trailer frame, each declared length checked on its 5-byte prefix against `MAX_MESSAGE_BYTES` (4 MiB) or `MAX_TRAILER_FRAME_BYTES` (16 KiB) before buffering, the body capped at `MAX_REPLY_BYTES`; compressed and unknown flags refused; a zero-length data frame is an empty message; a trailers-only reply must have an empty body; `grpc-message` percent-decoded, control characters replaced and cut to 512 bytes; gRPC's HTTP-to-gRPC mapping when there is no `grpc-status`. A reply's own error is always a gRPC status; every transport fault (a malformed or repeated `grpc-status`, a bad trailer frame) is a reader error that is repeated on every later call and closes the connection. Errors never quote the bytes received. Work is linear in the bytes: a read cursor and a scan cursor mean a head trickled a byte at a time or a body of tiny chunks is never rescanned or shifted per event. The fuzz target `grpc_web_reply` (`engine/fuzz`, `euc_online::fuzzing::read_reply`) checks the outcome at two splits against the whole and that a reply re-encodes and reads back; its seeds are in `fuzz/seeds/grpc_web_reply/`. Tests: the unit tests in `http1.rs` and `grpc_web.rs`, including `every_split_reads_the_same`, `fuzz_seeds_are_current` and `the_fuzz_entry_survives_its_seeds_mutated`. A 10-minute local `cargo fuzz` run of `grpc_web_reply` found nothing (5,427,195 runs in 601 s, nightly-2026-10-01, cargo-fuzz 0.13.2).

**Done (accounts and dev auth, ONLN-02, done).** `euc_online_svc` (L5, `side = "service"`, `ships = false`): the accounts service on tonic with gRPC-Web (`accept_http1` and `GrpcWebLayer`) on one port and axum's `/healthz` on another, on tokio, with the binary `online-accounts`. Its server stubs come from `xtask proto` and reuse `euc_online::wire`. `AccountStore` is in memory (`MemoryStore`): random 128-bit account ids, never 0; platform identities verified through `PlatformAuth`, one per platform; a telemetry id (`fixed64`, random, never 0, unique among live accounts, never logged); auth tokens of 32 random bytes kept only as their BLAKE3 hash, living `AUTH_TOKEN_LIFE_S` (1 h) on an injected clock, at most `MAX_TOKENS_PER_ACCOUNT` (16) per account with the oldest revoked first, and revoked on deletion; operations under the store's one lock, so a put after a delete is `Unauthenticated` and brings nothing back. One `Authenticator` wraps each generated server (`RequireAuth`) and fails closed: every path but `Login` needs a live bearer token, or it is answered `Unauthenticated` before its body is decoded; it puts the caller in the request's extensions and always removes the `authorization` header. The generated servers use `euc_online_svc::codec::Codec`, prost's codec with a request message that does not decode mapped to `InvalidArgument` ("request does not decode") instead of tonic-prost's `Internal` (framing faults tonic finds first are still `Internal`). Profile bytes are one opaque blob of at most `PROFILE_BYTES_MAX` (64 KiB) with a server revision and stamp: a stale revision is `Aborted`, an oversized blob `ResourceExhausted`, and tonic decodes at most 128 KiB. Export returns `AccountExport` (profile, profile bytes, telemetry id); deletion needs the caller's own id in `confirm_account`, removes the profile, bytes, platform links and telemetry id, revokes every token and leaves a tombstone with the id and time; audit lines go to the target `euc_online_svc::audit` with the account id only. Every sign-in refusal is `Unauthenticated` with one message. Dev sign-in exists only with the `tools` feature of both crates, `--dev-auth`, and binds that are all loopback; `euc_online::dev` mints token v1 (version, name, expiry, keyed BLAKE3 tag under a derived key, checked in constant time, at most `DEV_TOKEN_MAX_LIFE_S` ahead) with a key generated per user in the user's config directory (`KnownDir::Config`, since `euc_platform` has no local state directory yet; the key moves there when it has one) (`create_new`, mode `0o600` on Unix; a symlink or a file others can read is refused). `OnlineClient` gains `get_profile`, `profile_bytes`, `put_profile_bytes`, `export_account`, `delete_account` and `telemetry_id()` (an `Unauthenticated` reply or a deletion logs out only the session its call was started under, by a login generation), and `FakeOnline` serves the same calls. The accounts contract (`euc_online::contract`) runs against `FakeOnline` and, in `euc_online_svc/tests/login_integration.rs`, against the real service through the SDK and `GrpcWebTransport` on loopback; there, raw calls show every served method without a live token is `Unauthenticated`, an undecodable body is `InvalidArgument`, and each method in `contract::NOT_YET_SERVED` is `Unimplemented`. The xtask side rules for `service` and `euc_build`'s refusal of a service crate in any shipping build are in; the CI steps "clippy online dev auth" and "test online dev auth" build and test the `tools` code.

**Done (parties and presence, ONLN-03, done).** `party.proto`'s `Parties` gains `GetParty`, `InviteToParty`, `ListInvites`, `AcceptInvite`, `DeclineInvite`, `LeaveParty` and `KickMember`; the new `social.proto` holds the `Social` service (`SetPresence`, `GetPresence`, `Block`, `Unblock`, `ListBlocked`), and `AccountExport` gains `SocialExport social`. The rules are plain data with no clock in `euc_online::social`, run by `FakeOnline` and, under its one lock, by the service's `MemoryStore` through `SocialStore` (a supertrait of `AccountStore`), so the fake and the service follow one set of rules. An account is in at most one party; only the leader invites and kicks; a leader who leaves, is deleted or goes idle hands over to the earliest member by join sequence; a member with no `Parties` or `Social` call for `PARTY_IDLE_S` (120 s) is removed; `Party.revision` counts member and leader changes; `GetParty` reads only the caller's own party. Invites live `INVITE_LIFE_S` (300 s), at most `MAX_PENDING_INVITES` (32) per invitee with the oldest dropped, one per inviter and invitee, and at most `MAX_PARTY_INVITES` (16) per party; every invite is charged to a per-account bucket (`INVITE_BURST` 10, one more every `INVITE_REFILL_S` 6 s) whatever its outcome. An invite a block stops, or one to an unknown or deleted id, answers `OK` and is recorded on the party's side exactly like a delivered one; a decline leaves the invitee's list, changes nothing the inviter sees and quiets that inviter until the invite's expiry; a later block never changes the other side's view; accept re-checks every rule with one message. Every block check goes through `Social::blocked_between`. Presence is only what the client set, lives `PRESENCE_TTL_S` (60 s), is visible only inside the caller's party (where a block hides nothing), and every other case is the one `OFFLINE` reply; the SDK reads an unknown state as offline. Reads treat expired records as absent; `sweep` deletes them and the binary runs it every `SWEEP_S` (30 s). The party cap is read by key through `PartiesConfig::from_settings` (`online.party_cap`, not live until ONLN-05; `--party-cap` for dev runs). Both services sit behind the same `Authenticator` with no open path and a 16 KiB decode limit; nothing in them logs, traces or emits telemetry. Export holds the block list with times, party membership, live presence and live invites sent and received, with other players as ids; deletion cascades in the same critical section; entries naming a deleted account stay in other players' block lists, and invites sent to it stay on the inviter's side until they expire, so the inviter's view never shows the deletion. The SDK gains `party`, `invite`, `invites`, `accept_invite`, `decline_invite`, `leave_party`, `kick`, `set_presence`, `presence`, `block`, `unblock` and `blocked`, and the poll interval constants. Tests: 22 contract checks run against the fake and the service, store tests for concurrent accepts, writes racing a deletion and the sweep, rule unit tests, and `debug_redacts_names`.

**Done (the telemetry residency region at login, ONLN-13, done).** `LoginResponse` field 4 and `AccountExport` field 5 carry the account's data residency region, a telemetry region id that online services keeps on the account record: set once when the account is made from the store's configured value (`MemoryStore::with_residency_region`, the dev binary's `--residency-region`, empty by default), changed by no RPC, never a fleet region, and removed by deletion, so a new account for the same identity gets the configured default. `OnlineClient::residency_region()` is `None` without a session and `Some("")` for an account with none, returned exactly as received; its doc gives the call the game makes after every login, logout and deletion, passing the telemetry id, never the account id. `euc_online::valid_residency_region` mirrors `euc_telemetry::valid_region`, and `residency_region_rule_matches_telemetry` compares the two. Debug output and audit lines never carry the region. Tests: four contract checks against the fake and the service, the SDK passing an invalid wire value on unchanged, queueing never changing the region (fake), the store's per-account region and refusals, the rule cross-check, and `the_login_region_reaches_telemetry_uploads`.

**Done (private sessions and join tokens, ONLN-04, done).** The new `session.proto` holds the `Sessions` service (`CreatePrivateSession`, `JoinSession`, which returns a `ServerAllocation`, `GetSession` with no id, and `EndSession`), and `AccountExport` gains field 6, a `SessionRecord` (id, mode, region, players as ids). `euc_online::join` is the join token (rules: reviews/onln04-expansion-review.md): 64 bytes at the start of the connect token's `user_data` (version 1, key id, six zero bytes, session id, account id, expiry equal to the connect token's `expires`, then the first 16 bytes of `blake3::keyed_hash(session_key, bytes 0..48 ‖ client_id_le)`), with bytes 64 to 255 zero; `session_key = blake3::derive_key("eucalyptus online join v1", master ‖ key_id ‖ session_id_le)`. `JoinKey` (the master) and `SessionJoinKey` hold their bytes privately and print as `JoinKey(..)` and `SessionJoinKey(..)`; `JoinToken::open` refuses a wrong version, key id, padding, tag, session or expiry (`now_s >= expires`, transport's boundary) and compares the tag in constant time (an OR of XORs through `black_box`, compared to zero once). `JoinGate::admit_events` runs on a whole poll's `TransportEvents`: it disconnects (`Closed`) and removes every refused connection, removes every message, ack and loss of a connection it has not admitted, keeps only an account's newest connection (the older is disconnected and its disconnect passed on), and passes on disconnects only for connections the game saw; `AdmitReport` holds counts only, and nothing logs an account id. `euc_online::session` holds the rules as plain data inside `Social`, which the fake and the service share: the party is the access list, the leader creates the party's one session (`player_cap` the party cap, tick 60 Hz, `players` empty) and ends it, a current member joins it, a party's session ends in the same step as the party, `players` lists the party members given a join token, once each, and deletion removes the account from it; every join the caller may not make is `NotFound` "no such session". A token minted before a member leaves or before `EndSession` stays valid until it expires; the services cannot recall it. Every mint goes through `MintLimits::mint` (the fake's `Accept` too): it checks the account bucket (`online.mint_per_account`, 6 a minute, burst 6) and the server bucket (`online.mint_per_server_s`, 200 a second, burst 400) and charges both or neither, then mints a connect token naming the session's server with a fresh `ClientId` and the join token; a refusal is `ResourceExhausted` naming the bucket. The account map holds at most 65,536 buckets and evicts only the least recently touched one when it has been untouched for a full refill, otherwise refusing. `MintConfig::check` refuses a per-server rate where rate × `net.token_expiry_s` + burst exceeds 32,768 (half of `USED_TOKENS`); the binary runs it at startup. In `euc_online_svc`, `MemoryStore::with_sessions` holds the `SessionHost` (the connect-token key, the master join key, the server, its region, the token lifetime and timeout) and the buckets under the store's one lock, so a join's membership check, both buckets, the mint and the `players` update are atomic with `EndSession`, party changes and deletion. The binary reads the keys from `--token-key-file` and `--join-key-file` by the dev key file rules (32 bytes, no symlink, mode 0600, shared with `DevKey` through `euc_online::join::read_key_file`); a `tools` build listening only on loopback reads or creates dev key files beside the dev sign-in key and prints their paths, and a build without `tools` refuses to start without both files. `--session-server`, `--session-region`, `--protocol-id`, `--token-expiry-s`, `--mint-per-account` and `--mint-per-server-s` feed `SessionConfig`; the two mint settings are not live until ONLN-05. The SDK gains `create_private_session`, `join_session`, `get_session` and `end_session`. Tests: nine contract checks against the fake and the service; join token unit tests (R1's layout byte for byte, every bit of `user_data` flipped, another key, key id, session, connection or expiry, the keys never printing, key files' mode, symlink and length); `tests/join_gate.rs` on a loopback transport server (a refused connection's messages never reach the game, the newest connection per account, the expiry second); mint bucket tests (both limits, refill, the bounded map that never resets a live bucket, the startup bound); `ending_and_joining_are_atomic` across threads; and in `euc_online_svc` a dedicated server admitting a good join token end to end and rejecting another session's, an expired, a copied and a foreign-key one, `the_master_join_key_never_leaves_the_service` (replies, the audit log, `Debug` and the binary's output), the refused cache-filling limit, and the dev keys' `tools` and loopback rules.

**Done (key files read once, ONLN-22, done).** `join::read_key_file` opens a key file once and checks the open file: on Unix it must be the file the first look saw (device and inode), at mode 0600, and a regular file; it reads at most 33 bytes.

**Done (beacon cap, region list and live settings, ONLN-15, done).** A region's beacon caps its replies: `BeaconResponder::with_limits` keeps `euc_transport::SourceLimiter` (transport's handshake limiter, moved into its own module with `Endpoint`'s 256 buckets, 20 a second and burst of 40 unchanged) with 4,096 buckets keyed by a random per-process key, one source being an IPv4 address or an IPv6 /64, plus one global bucket; a capped source takes nothing from the global budget. The `online-beacon` process is a single-threaded UDP loop with the caps always on. `Regions.ListRegions` (`region.proto`, behind the authenticator) returns each region's id and beacon `ip:port`; `CreatePrivateSession` takes a region the services list (empty: the first; unknown: one fixed `InvalidArgument`), and a join's allocation names the session's region. On the client, `RegionChoice` reads `online.region` and `online.max_rtt_ms`, pings the listed beacons and picks by ONLN-06's rule; `euc_client`'s `Client::region_choice()` builds it from the client's resolved settings. A region id is 1 to 16 bytes of `[a-z0-9-]` starting with a letter or digit, so telemetry can report a session in any region. Until ONLN-05 every region's session is served by the one session server. The services and the beacon read the game's saved values (`config/online-services.ron`, `--settings`) by key, with a flag over the file. Live now: `online.party_cap`, `online.mint_per_account`, `online.mint_per_server_s`, `online.region`, `online.fleet_regions` (the `--region` ids are checked against it when it is not empty), and the three new `online.beacon_*` caps. Not live: every other `online.*` setting, among them `online.token_ttl_s` (the services take `net.token_expiry_s` from a flag) and `online.environments`. `online.max_rtt_ms` turned live with SET-11 (done), which gives the client the game's saved values. Resolution (delegated review, 2026-11-13; reviews/onln05-expansion-review.md): the fleet work is three WPs, ONLN-15, ONLN-05 and ONLN-16.

**Done (read limits and connection limits, ONLN-16, done).** Each account has one read bucket (30 reads, one a second back) charged under the store's lock, with the read, before `GetParty`, `ListInvites`, `GetPresence`, `ListBlocked`, `GetSession` and `ListRegions`; an empty one is `ResourceExhausted`, "too many reads", and another account is served. A closed list in the tests classes every RPC: those six reads are charged, `Login` is open, the `Accounts` reads and the writes waited for ONLN-17 (since built), and `Queue` and `Accept` are not served yet. The gRPC server takes at most `online.max_connections` connections (1,024, enough for 256 clients on the SDK's 4 connections; one over is closed as it is accepted), cancels a call after `online.call_timeout_s` (10 s), shuts a connection down gracefully at `online.connection_age_s` (30 minutes) and cuts it 60 s later whatever its peer is doing, and closes a connection idle for `online.idle_timeout_s` (60 s) or whose write has waited that long for the peer. Those four are live `Project` settings read at start; the read bucket, the 32 calls per connection and the 60 s grace are constants tied by tests to the SDK's polling and the longest call timeout. Accept errors back off for 50 ms, the over-limit warning is logged at most once a minute, and the service refuses to start when the descriptor limit cannot hold the connection limit. Per-client connection limits belong at the ingress, which a person checks before any exposure beyond the local cluster.

**Done (fleet allocation, ONLN-05, done).** Rules: reviews/onln05-expansion-review.md, R1 to R5 and R9 to R11. In `euc_online_svc::fleet`, `trait Fleet { allocate, release, is_static }` has two backends: `StaticFleet` (the one `--session-server`, as before) and, in `tools` builds only, `AgonesFleet`, which posts a `GameServerAllocation` to the Kubernetes API through `kubectl proxy` over `euc_online`'s `http1` on plain HTTP to a loopback address only (`loopback_base`; no flag loosens it). Its selector matches `Ready` game servers only, labelled `eucalyptus.dev/fleet` with `--fleet-name` and `eucalyptus.dev/region` with the session's region (one Agones `Fleet` per region), and the allocation carries three annotations: `eucalyptus.dev/session` (32 lowercase hex), `eucalyptus.dev/join-key-id` (decimal) and `eucalyptus.dev/join-key` (the session's 64-hex join key, never the master key); `Contention` is retried, `UnAllocated` is "no server", each allocation is bounded by `online.allocation_timeout_s` (live, `Project`, 5 to 120, default 30), and a release is a `DELETE` of the game server, retried with a growing wait. `FleetServer` and `AllocationRequest` print redacted, and `FleetError`'s texts never quote a reply. In the store, `Placements` tracks each session's `Allocating { ticket }` or `Allocated(server)`; the first join charges the caller's allocation bucket (`ALLOCATION_BURST` 4, one more every 30 s; `ResourceExhausted` "too many allocations") and starts the allocation outside the store's lock; joins wait up to `JOIN_WAIT` (5 s) and then answer `Unavailable` "starting", and a failed allocation answers "no server" once, so the next join tries again. Every end path (end, the party's end, deletion, the sweep, an allocation that finishes after its session ended) releases the server exactly once, outside the lock, through `release_loop`; each allocated server has its own mint bucket, removed with it. On the server, `euc_online::agones` is the SDK sidecar's REST client on `http1` (`127.0.0.1` and `AGONES_SDK_HTTP_PORT` only) and `FleetAgent`, whose `poll(now_ms)` never blocks: the calls run in `AgentDriver::drive` on a `Background` job, each bounded by `CALL_DEADLINE` (1 s). The agent refuses `Ready` when a service-account token is readable, says `Ready` once, keeps the server healthy every 2 s, watches every 500 ms until `Allocated`, then reads the three annotations strictly into a `SessionJoinKey` (any fault gives no key and the server stops) and the address clients reach it on (`status.address` and the first port, `public_addr()`), and never says `Ready` again; it asks for `Shutdown` when the session ends or when nobody was admitted within the allocation timeout plus the token expiry. `online-accounts` gains `--fleet agones --fleet-api --fleet-namespace --fleet-name --fleet-image`, tools-only and loopback-only. The local cluster is `euc_online_svc/cluster/`: `up.sh` (kind v0.29.0, Kubernetes v1.33.1, helm v3.17.3, Agones 1.53.0 and its images, each pinned and checked by sha256 or digest), `down.sh`, `run.sh`, two regions' Fleets and beacons, and least-privilege RBAC. The fixture server (`euc_online/examples/fleet_fixture.rs`) and `online-beacon` are built static and packed by `euc-package --target linux-server` unmodified; the Fleet names the fixture by its manifest digest, and its connect-token key reaches it as a 0600 file owned by 65532 in a memory `emptyDir`, so `read_key_file`'s rules hold. Tests: the fake Kubernetes API (`tests/fleet.rs`: allocated, `UnAllocated`, contention, malformed, timeout, every end path, the allocation bucket, the selector and annotations), the fake sidecar (`euc_online/tests/agones.rs`, driven inline: call order, health continuing, a refused connection, a poll that never waits for a call the sidecar holds, a malformed game server, the token check), `the_master_join_key_never_leaves_the_service` with every request the fake API received, and the ignored cluster tests (`tests/cluster.rs`): a first join in each region allocates a fixture server from the pinned image, its player is admitted, the server shuts itself down when the player leaves and the services release it on `EndSession`, no session key is in any log, and each region's beacon caps one source.

**Done (in-cluster TLS and service-account sign-in, ONLN-18, done).** Rules: reviews/onln18-plan-review.md, C1 to C22 and the addendum's D1 to D8. `euc_tls` gains a `tokio` feature, which only `euc_online_svc` turns on (`xtask check-server` refuses a server or client crate that asks for it, and a test checks the workspace): `AsyncTlsServer` (from PEM, `accept`, `replace`, `info`) and `AsyncTlsClient` (PEM roots only, `connect`, an IP literal checked against the IP SAN) over `tokio-rustls` 0.26.6 with default features off, the ring provider passed explicitly, no early data, and no rustls type in the API (compile-fail doc tests). `replace` parses the chain and the key and checks that the key is the leaf's before it swaps the pair behind an `RwLock<Arc<_>>`; any failure keeps the old pair. `online-accounts --tls-cert <path> --tls-key <path>` serves gRPC and gRPC-Web over TLS 1.3 and 1.2 with ALPN `h2` and `http/1.1`; one flag without the other stops the service, and without them the gRPC port may bind only a loopback address. The key is read by `read_tls_key_file`, which follows a Secret volume's `..data` links only inside the file's own directory and refuses other bits, group write, a group that is not the process's, an owner that is neither root nor the process, a non-file and more than 64 KiB, all checked on the one no-follow open it then reads at most 64 KiB from (the descriptor must still name a file in that directory); the certificate is read the same way with only the size and kind rules. Every 60 s both files are read and compared by content (a BLAKE3 of both), and a change calls `replace`; a failed read, parse or match logs one fixed warning a minute naming which file, never its contents. Each load logs the leaf's SHA-256 fingerprint and notAfter and warns when notAfter is under 7 days away. A bad pair at start stops the service. An accepted connection takes the ONLN-16 slot, then its source's slot (`online.max_connections_per_source`, 256: an exact count per IPv4 address or IPv6 /64, an IPv4-mapped address counted as IPv4, held in a map and removed at zero), then a pending-handshake slot (`max_connections / 2`, never below the per-source cap), and only then starts the handshake on its own task under `online.tls_handshake_timeout_s` (10 s); a refusal at any step closes the connection before a TLS byte is read, and a timeout or failure returns every slot. Finished handshakes reach tonic through a bounded channel of 64, so a slow peer never stalls accept. `/healthz` stays plain on its own port and serves no other route. Leg B, the services' own sign-in to the Kubernetes API: `AgonesFleet` is no longer `tools`-only. `online-accounts --fleet agones-in-cluster` (no `--fleet-api`) builds it with `AgonesFleet::in_cluster_from_env`, the one constructor the binary and the `fleet_probe` example share: the API is `KUBERNETES_SERVICE_HOST`, which must be an IP literal, and a non-zero `KUBERNETES_SERVICE_PORT`; the connection is TLS through `euc_tls` trusting only the projected `ca.crt` (at most 256 KiB), with the API's IP checked against its certificate's IP SANs. The projected token is read again before every call (at most 16 KiB, one trailing newline trimmed, visible ASCII only) and sent only on that TLS path as `authorization: Bearer`; a missing or bad token sends nothing, and it, a 401 or a 403 is `FleetError::Unauthorized`. A failed TLS verification rereads the CA for the next call. `kubectl proxy` mode (`--fleet agones --fleet-api`) stays in `tools` builds for ONLN-05's old-mode test and sends no `authorization`. At start, before binding, the service reads the game server `euc-fleet-self-check` (D1): 200 or 404 logs `fleet API self-check: ready (HTTP 404)`; 401, 403, any other 4xx, a TLS or CA failure, or a bad token or environment stops the service with a fixed message; a refused connection, a timeout or a 5xx is retried in the background with a doubling wait, logged at most once a minute. `/healthz` adds `fleet_api: unchecked|ok|unreachable|refused`, for information only. The TLS key reader's one open is now also `O_NONBLOCK`, so a FIFO at the path is refused without stalling start-up or a reload. `online-accounts` installs one log subscriber first thing (`euc_online_svc::logging`): fmt to stderr, ANSI off, a fixed filter (info for `euc_online_svc` and its audit target, warn for every other target) that no environment variable changes; `tests/logging.rs` captures that subscriber through a TLS load, both reload warnings, a fleet 401 and a wrong CA, and checks the fixed lines are there and no token, TLS key line or join key is. `euc_tls` gains `LocalCa` (a path-length-0 CA that issues server leaves; a CA is valid about 90 days and a leaf about 30, from five minutes back) and `AsyncTlsStream::peer_cert_info`; the tools-only binary `euc-local-certs` writes the local cluster's CA and leaves with them. Tests: `tests/fleet_in_cluster.rs` against a fake API over TLS (the token sent and reread after a rotation; a missing, malformed, oversized, 401 or 403 token is `Unauthorized`, and a bad token sends nothing; a wrong CA and an IP-SAN mismatch are refused and the CA is reread; each self-check outcome), the binary's refusals without `tools`, and the kind cluster (`cluster/`, ignored, `tests/cluster_services.rs`): the services in namespace `euc-online` from the non-tools image, TLS on a NodePort from the local CA with plain HTTP refused, a rotated Secret reaching new connections by fingerprint, the NetworkPolicy refusing a namespace it does not allow after a control probe connected and admitting the ingress namespace (on Calico, pinned by digest: kindnet's enforcement needs a kernel feature not every host has), `fleet_probe` Jobs allocating and releasing as the services' account with the join key matched to a BLAKE3 commitment, and five refusals (no token, another audience, an account with no Role, the wrong CA, and the real image stopping at its self-check); ONLN-05's old-mode test still runs through `cluster/proxy.sh`.

**Done (zeroised keys and their copies, ONLN-20, done).** `JoinKey` and `SessionJoinKey` wipe their bytes on drop through `zeroize` (Apache-2.0 OR MIT, already linked through rustls; used directly by `euc_online`, `euc_online_svc` and `euc_tls`, signed off by the qa-lead (delegated)), and so do the derivation's material and the key read from a file. The annotation hex is one 64-byte allocation the services wipe once the allocation body is written; the body is written into one buffer that never grows, and the JSON value it came from is wiped. Requests are written by `http1::request_with_body` into one buffer of exactly their length (the bearer header and the body), wiped once sent; replies are read with `ResponseReader::wiping`, which wipes its buffer when it grows and on drop, into a reply buffer sized for the largest reply so it never moves, each body piece wiped once copied, and the parsed JSON's strings wiped once read, on both the services' API call and the agent's sidecar call. The bearer token's file buffer and its `Authorization` value, the TLS key file's buffer (`euc_online_svc::tls`) and the DER `euc_tls` parses from it (now signed through ring's `any_supported_type` from a borrow) are wiped too. Out of reach: the copies inside rustls, tokio and ring, and the `[u8; 32]` values passed by copy on the stack. Tests: a drop wipes a key's bytes (a test-only hook sees them after the wipe); the sidecar path wipes every buffer that held the key's hex (the same hook, watching for it); the API call's reply, request and header buffers never move.

**Fleet hosts.** A node that runs a fleet's game servers must meet the server image's node requirement for socket buffers (`net.core.rmem_max` and `wmem_max`, packaging-deployment's "Server images and certification", TRAN-27).

**Done (key and token wipes and a bounded allocation body, ONLN-27, ONLN-28 and ONLN-29, done).** `euc_tls`'s blocking `TlsServer` parses its key into a buffer it owns and wipes it once ring's signer is built (ONLN-27). rustls's `with_single_cert` already wiped that DER, so this makes the wipe `euc_tls`'s own and tested rather than closing an open copy; it removes one encoded copy from freed heap, and the key stays in memory while the server runs. Still unwiped on that path: ring's own parsed key, held for the server's life and freed unwiped; the PEM reader's base64 scratch; rustls's SEC1-to-PKCS#8 wrap buffers for an `EC PRIVATE KEY`; and the caller's PEM. The client's gRPC-Web request, whose `Bearer` header holds the player's account token, is one exactly-sized buffer wiped on drop (`grpc_web::RequestBytes`), and the header value, the framed message and the transport's queued copy of the token are wiped once the request is encoded (ONLN-28). Since ONLN-30 (done) the client's stored token (`SessionState::auth`) is a buffer wiped when a logout, a deletion, another login or the client's drop lets it go; the Login message's platform token is wiped once the call is started, the gRPC-Web transport's queued request bytes once encoded (or when the call is cancelled or forgotten while queued), and a login reply's bytes once decoded, its token moving into the wiped buffer before anything can refuse the reply. Since ONLN-32 (done) the native gRPC-Web transport wipes every reply's buffers: the HTTP reader's (as it grows and on drop), each body chunk, the frame buffer (as it grows, where a payload lay, and on drop), a message a failed reply never hands on, the driver's stack read buffer, and a reply the client never takes (cancelled, timed out or expired unpolled, or left when the transport drops). Still unwiped: the polled reply message from `poll` until the client decodes it, prost's own decode of the reply (the token is moved, not copied, out of it), rustls's plaintext and record buffers inside the native transport's TLS stream, `FakeOnline`'s and other transports' copies of the request, and in a browser build the JS strings and `Headers` the page holds; TRAN-44 owns the gateway's key file. The fleet's allocation body cannot outgrow its buffer in any build: the region must be a region id, checked before the join key is written, the fleet name is at most 63 bytes, and a write past the buffer's capacity is refused, not grown (ONLN-29).

**Done (a replaced connection in its own poll, ONLN-23, done).** A connection replaced in the poll that admitted it never reaches the game.

**Done (join key file checks, ONLN-25, done).** The join key load refuses a FIFO or other non-file without blocking, and on Windows a link swapped in after the check.

**Done (per-account call budget, ONLN-17, done).** Every authenticated call is charged at the authenticator to the caller's read, write or export bucket by its `Method::budget()`, before the body is decoded, the six social, session and region reads included (their handlers charge only a call that did not come through the authenticator); an empty bucket is `ResourceExhausted` and the other buckets and accounts are still served.

**Done (a browser client's gateway, ONLN-31, done).** `MatchRequest` and `JoinSessionRequest` carry a `PlayTransport` (UDP or WebTransport), and `ServerAllocation` carries `web_gateway`, the https URL of the server's WebTransport gateway, for a WebTransport request only, never with a certificate hash. The Agones fleet reads it from the game server's port named `gateway`, and the server's own port from the one named `game`; the static fleet names it per region (`--session-gateway`). A WebTransport join or match where the server has no gateway is `FailedPrecondition` (`NO_WEB_GATEWAY`) before anything is minted; on the Agones fleet path the session's server is allocated first, so the refusal comes after that allocation, and on the static fleet it comes at once. An unknown transport is `InvalidArgument` (`UNKNOWN_TRANSPORT`) before anything is allocated. The URL's path is the game's `net.gateway.path` (default `/play`), read from the services' `--settings`. `FakeOnline` and the contract cover it.

**Done (online services from a browser, ONLN-26, done).** `euc_online` builds for
`wasm32-unknown-unknown` with `FetchTransport`, an `OnlineTransport` over the page's `fetch`
reached through `js_sys` by name (no `web-sys`, no `wasm-bindgen-futures` in the library): one
POST per call with `grpc_web::request_headers` and `request_body`, the same bytes the socket
transport frames; the reply's head and body read through promise callbacks made once per thread
and bound to the call's key, the body a chunk at a time and refused past `MAX_REPLY_BYTES` (and
a declared `content-length` past it before reading); the outcome read by
`grpc_web::read_fetch_reply`, which shares the socket reader's frame and trailer rules. Cancel,
drop and a passed deadline (reaped at the next `start`) abort the fetch; a cancelled call's entry
goes when its promise settles. `MAX_QUEUED_CALLS` caps calls in flight. `FetchEndpoint` takes an
`https` host or a plain loopback one. Call deadlines use `web-time`'s `Instant` (std's own
natively), so `OnlineClient` runs in a browser. `euc_online_svc` gains the `cors` module: a
`CorsLayer` outside `GrpcWebLayer` that answers preflights and allows calls by
`online.web_origins` (live, read by `online-accounts`; parsed into canonical origins, no
wildcard, at most 16; a bad one stops the service), and refuses a call from an unlisted origin
before the authenticator ("Browser builds"). It adds `tower-layer` (MIT, already in the lock
under tonic) as a direct dependency, for the `Layer` trait tonic does not re-export. Tests:
`read_fetch_reply` against the socket reader and its refusals, and `FetchEndpoint`, natively;
eight browser tests in node through `xtask wasm-test` on a stand-in `fetch` (what a call posts,
statuses from the head, the HTTP status and the trailers, the reply cap and its abort, a failed
fetch, cancel and drop aborting, deadline reaping and the queue cap, and a sign-in then a profile
read through `OnlineClient` with `FakeOnline` answering behind the stand-in); `tests/web_origins.rs`
on the real stack with raw HTTP/1.1 (a listed origin's preflight and call, other origins and
`GET` refused with no CORS header, a call without `origin` unchanged, and an empty list turning
browser access off) and the origin parser's unit tests.

**Built (live voice in a match, ONLN-33, review).** Two crates outside `euc_online`, since voice in a match needs no service. `euc_voice` (L3, shared): `voice_channels` adds an unreliable channel for the packets and a reliable one for who may speak; `VoiceRelay` on the server holds rooms, either a floor (one player at a time, for a time the server gives and can take back at once) or open, and passes Opus packets on without decoding them, limited per sender in packets and bytes, with mute by listener, silence by server, blocks between players and at most `online.voice_speakers` at once; `VoiceServerPlugin` runs it in a server's frame; `VoiceClient` is the other end. `euc_voice_client` (L3, client) has the microphone, the codec and playback ([audio-engine](../audio/audio-engine.md), AUD-09). Ruling: `reviews/voice-ruling.md`. Guide: [Live voice](../../../guide/voice.md).

**Built (joining through a store with no services, ONLN-34, review).** `euc_direct_join` (L3, shared), outside `euc_online`: a server that a player runs checks the player's store ticket and makes the connect token itself. `JoinDesk` and `DirectJoinPlugin` on the server (bans, password, places, limits), `DirectJoin` on the client, over platform's `StoreMessages` and `TicketChecks`. `JoinGate` and the desk share `euc_transport::Admission`, and both know a player by `PlayerIdentity`. Ruling: `reviews/steam-joining-ruling.md`. Guide: [Find and join a game](../../../guide/joining.md).

**Built (a server that players host, ONLN-35, review).** `euc_server::hosted`: a settings file, a ban file, console commands and the store around a game's dedicated server, and `euc-package package --hosted-server` for its Windows and Linux archive. Ruling: `reviews/hosted-server-ruling.md`. Guide: [A server your players can host](../../../guide/hosted-server.md).

**Still to do.** Everything else in this module: matchmaking and the services after allocation; the first production sign-in platform, and with it the sign-in-to-play path in the cluster, which waits for it (ONLN-21); a placement that follows its game server (a server that shut itself down keeps its placement until the session ends) and refusing a server name already allocated (ONLN-19); a static key copier for the fleet's init step (PKG-16); friends (ONLN-14); a `services-ship` packaging profile (PKG-17); the ledger's `Deleted` entry on deletion (ONLN-09); export of ledger entries, inventory snapshots and voice metadata; durable audit storage; server streaming on the gRPC-Web transport (ONLN-08; ONLN-03 polls), `voice_frames`, two join keys valid at once for rotation, and the agent surface.

## Purpose and scope

`euc_online` is the control plane around matches: who plays with whom, which server they join,
who they are on a platform, and what persists after the match. The match itself is a dedicated
server running the simulation crates. This module allocates that process, fills it, and stores
the account around it.

P3 runs 16-player matches in two regions. P6 runs live 150-participant sessions (60 Hz) and
128 Hz sessions of at most 48, with parties, cross-play and proximity voice, at a closed-beta
target of 10k concurrent players. P7 adds the persistent profile, inventory and economy ledger
for the flagship online mode.

**In scope**

- Dedicated server allocation and a fleet API in the Agones style.
- Matchmaking: skill, latency, party size, mode.
- Lobbies and parties (`PartyId`).
- Accounts and platform identity (Steam, PSN, Xbox, Epic) linked to one profile.
- Friends and presence.
- Voice chat: Opus encode and decode, proximity and party channels (`VoiceChannel`). Microphone PCM comes from [audio-engine](../audio/audio-engine.md), which captures it through platform `AudioDevice`.
- Persistence: profiles, inventory snapshots, an append-only economy ledger.
- Leaderboards and store hooks (the store itself is a platform or a vendor).
- Achievement and entitlement definitions, cross-platform account linking, and the server checks. [Platform](../core/platform.md) owns the per-backend primitives (`PlatformServices`: sign-in token, achievement unlock, entitlement check, presence text).
- UGC catalogue: mod identity, versions, hashes and capabilities (P7 private servers). [Packaging](../build-ops/packaging-deployment.md) hands over the metadata; [scripting](../gameplay/scripting.md) owns the `ModManifest`.
- Account data export and deletion across profile, inventory, ledger and voice metadata.
- Region pick from ping beacons.
- Rust services on `axum` and `tonic`.

**Out of scope (owned elsewhere)**

- The simulation tick, hits and replication: the dedicated server binary, built from [replication](replication.md), [prediction-lag-compensation](prediction-lag-compensation.md) and gameplay. This module starts that binary; it does not tick it.
- UDP transport, encryption and NAT: [transport](transport.md).
- Cheat detection and review: [anti-cheat](anti-cheat.md). This module applies `EnforcementRequest`.
- Voice rendering, HRTF and microphone capture: [audio-engine](../audio/audio-engine.md). This module encodes the captured PCM and delivers decoded PCM frames and a direction.
- Store and console service primitives per backend: [platform](../core/platform.md).
- Crash and gameplay analytics pipelines: [telemetry-liveops](../build-ops/telemetry-liveops.md).
- Container build and patch bytes: [packaging-deployment](../build-ops/packaging-deployment.md).
- In-game phone fiction: [narrative-cinematics](../gameplay/narrative-cinematics.md). That phone is quest data, not this service.

## What to build

1. **Service processes**: `matchmaker`, `fleet`, `accounts`, `presence`, `voice-signal`, `persistence` (the `presence` process serves the `Social` service: presence and block lists, and friends from ONLN-14). Each is a `tonic` gRPC service plus a small `axum` health and metrics port. Shared types live in `euc_online` as the proto contract (`prost`).
2. **`MatchRequest` / `MatchTicket`**: a party asks for a mode, a region list and a skill snapshot. The ticket is the queued object. State: `Queued → Proposed → Accepted → Allocated → Failed | Cancelled`.
3. **Matchmaker loop**: once a second, group tickets by mode and region. Skill uses OpenSkill (Weng–Lin, plackett-luce for more than two teams). Latency is a hard cap (default 150 ms RTT to the region's beacon) before skill widens. Parties are atomic: a party of 4 is never split.
4. **`ServerAllocation`**: ask the fleet for a ready process in that region with the mode's resource class (P3: 2 vCPU; P6 150-participant: 16 vCPU, 32 GB, the README §2.1 reference VM; P6 ≤ 48 at 128 Hz: 4 vCPU). Return IP, port and a join token.
5. **Fleet controller**: a Kubernetes controller in the Agones shape: `Ready`, `Allocated`, `Shutdown`. Scale on queue time, not on CPU of the sim (the sim's 12 ms / 6 ms budgets are the server binary's problem). Min replicas per region stay warm for the mode.
6. **`Session`**: the running match record (id, mode, region, allocation, player list, tick rate). The id is the same `u128` anti-cheat calls `MatchId`. Tick rate is 60 Hz for 150-participant sessions. 128 Hz is stored only when the mode's max players is ≤ 48, until P7.
7. **Join path**: client sends the join token on the game UDP handshake ([transport](transport.md) `ConnectToken`). The server checks the token's MAC locally, so the handshake makes no service call. Tokens last 30 s, the `ConnectToken` expiry, and bind the account id.
8. **`PlayerProfile`**: display name, linked platform ids, region preference, skill ratings per mode, bans. Created at first login.
9. **Platform bridges**: login verifies the token from platform's `sign_in_token` (a Steam session ticket, a PSN/Xbox token or an Epic token) on the server, then links it to the profile. Cross-play is on unless the party opts out. Platform friends are imported as presence keys, not copied into our social graph wholesale.
10. **`PartyId` and lobbies**: a party has a leader, a member cap (4 at P6), a voice channel and a shared ticket. Invites are account-to-account. A lobby is a party plus a ready check.
11. **Presence and friends**: online / in-match / offline, joinable bit, current mode. Friends are mutual. Block list is checked before presence is shown.
12. **`VoiceChannel`**: party voice (everyone in the party) and proximity voice (spatial). Transport is Opus, 20 ms frames, 24 kbps, DTX on. In a match, the game server relays voice on the game's own connection (`euc_voice`, ONLN-33), since everyone in it is connected there already; it has its own budget (README §2.4), outside the game traffic budgets. A party's voice outside a match, and proximity voice at scale, run on their own SFU connection: a selective forwarding unit sends a listener at most 8 speakers, chosen by distance then by party membership. The client SDK encodes the microphone PCM audio-engine captures, decodes received frames to PCM, and hands them to audio with a position.
13. **Persistence**: profile document, inventory snapshot (opaque blob whose schema gameplay versions), economy ledger (append-only entries: grant, spend, reason, idempotency key). No silent overwrite of a balance.
14. **Leaderboards**: per mode, per season, daily and all-time. Writes are from the dedicated server at match end, signed with the server's match key, not from the client.
15. **Entitlements**: a hook trait `EntitlementSource` with a platform implementation (over `PlatformServices::check_entitlement`, confirmed by a server check) and a dev implementation. The store UI is game UI. This module answers "does this account own this id?" and owns the entitlement definitions.
16. **Ping beacons**: UDP echo in each region. The client SDK measures median RTT of 5 samples and sends the vector with the ticket.
17. **Admin and agent surface**: inspect a ticket, a session and a profile; drain a region; cancel a ticket. No command grants currency without an idempotency key and an audit entry.
18. **Achievements**: achievement definitions per game and the server check that a progress event is real. The client unlocks through platform's `unlock_achievement` only after that check.
19. **UGC catalogue**: per mod, its identity, versions, content hashes and capabilities, from the metadata packaging uploads with each `ModPackage`. Private servers (P7) list and fetch mods from it. The catalogue does not run or verify mod code; scripting's loader does.
20. **Account data export and deletion**: one request exports profile, inventory snapshots, ledger entries and voice metadata for an account, and one request deletes them. Ledger entries are not removed: they are keyed by an opaque account id, and deletion destroys the identity link to it (see Risks). Every request is audited.

## How it works

```mermaid
flowchart LR
  CL[Client SDK] -->|ticket + ping vector| MM[Matchmaker]
  CL -->|login| AC[Accounts]
  MM -->|groups| SK[OpenSkill window + latency cap]
  SK -->|need a server| FL[Fleet]
  FL -->|Allocated| GS[Dedicated server process]
  MM -->|join token| CL
  CL -->|ConnectToken| GS
  GS -->|register players| SE[Session]
  CL -->|Opus frames| SFU[Voice SFU]
  SFU -->|≤ 8 speakers| CL
  GS -->|match result, signed| LB[Leaderboards / ledger]
  ACH[euc_anticheat EnforcementRequest] --> AC
```

### Matchmaking

Tickets sit in a region queue. Every 1 s the matcher takes the oldest ticket as a seed and adds
tickets whose skill interval overlaps and whose ping to that region is ≤ `online.max_rtt_ms`
(default 150). The skill window starts at the party's rating σ and grows by 1 σ every 15 s, capped
at 4 σ. Sessions are drop-in: a party joins a running session in the region that has room for it, up
to the cap (150), or a new session is allocated. A party that does not fit is skipped, not split. Proposed groups get 10 s to accept.
Decline returns everyone else to the queue with their original queue time.

OpenSkill's Weng–Lin update runs at match end on placements the dedicated server submits. The
client does not submit placements.

### Fleet

Each region runs a warm pool per resource class. A process starts, loads the map, and reports
`Ready` only after the first idle tick. Allocation binds it to a `Session` and injects the match
config (mode, tick rate, player cap). The process exits at match end. If `Ready` never arrives
within 30 s, the allocation fails and the ticket is re-queued once. Scale-out adds nodes when
p95 queue time exceeds 60 s for 5 minutes. Scale-in never kills an `Allocated` process.

The fleet runs once per environment: a development fleet, the staging fleet that soaks and
stages a release, and the live fleet players join. Each runs in the project's regions, at least
two from P3 and the live set at P6. `online.environments` and `online.fleet_regions` name them,
in the order tools list them; the studio's Live page draws one row per environment and one column
per region. Addresses and credentials for each are deployment secrets, never settings.

Tick rate in the match config: 60 for any mode that allows more than 48 players. 128 only when
the mode cap is ≤ 48. P7 is the first version that may set 128 with a cap of 150, and only for
the densest-pocket switch the sim owns. This service records the switch; it does not perform it.

### Voice

In a match, the game server is the relay (`euc_voice`, ONLN-33): it passes packets on and decodes
nothing, which takes a few microseconds each, and it chooses speakers by who was heard first. What
follows is the SFU's, for voice outside a match and for choosing the nearest speakers (ONLN-09). It is
a sidecar in the region.
Speakers send 20 ms Opus frames. The SFU forwards a subset: party members first, then nearest
by the server's replicated positions, cap 8. Frames older than 200 ms are dropped. The client
SDK decodes on a job and passes PCM plus `WorldPos` to [audio-engine](../audio/audio-engine.md).
The SDK does not spatialise.

### Data contracts

Gameplay persistence crosses the process boundary as proto messages (`InventorySnapshot`,
`MatchResult`), versioned with `euc_reflect` schema hashes. `euc_online` does not depend on
`euc_gameplay`. The dedicated server binary depends on both and performs the translation.

### Failure domains

Account and matchmaker outages: clients keep a current match (the UDP session does not go
through the matchmaker). They cannot start a new one. Ledger writes require the persistence
service; a match result is retried with the same idempotency key for 15 minutes, then alerted.
Voice failure leaves the match up.

### Browser builds

A browser build (`wasm32-unknown-unknown`) has no sockets, so its `OnlineClient` runs over
`FetchTransport` (ONLN-26): each unary call is one `fetch` POST of the same gRPC-Web request the
socket transport sends, to a `FetchEndpoint` (`https://host[:port]`, or plain `http` to a
loopback address for a local cluster). The page's event loop runs the fetches; no driver or
connector job runs and no executor is linked. The reply is read by the same rules as
`grpc_web::ResponseReader`, through `grpc_web::read_fetch_reply`, its body a chunk at a time and
refused past `MAX_REPLY_BYTES` as it arrives. Cancelling a call, dropping the transport, and a
call past its deadline abort the fetch. No cookie or other credential is sent
(`credentials: "omit"`): the auth token travels in `authorization`. Redirects are refused.

The page is another origin than the services, so the browser sends a CORS preflight before every
new kind of call. The services answer it outside gRPC-Web, from `online.web_origins`:

- A preflight from a listed origin asking for `POST` gets `204` allowing `POST`, the headers the
  client sends (`content-type`, `x-grpc-web`, `grpc-timeout`, `authorization`, `x-user-agent`)
  and a 600 s cache. Any other preflight gets `403` and no CORS header, so the browser refuses
  the call. A preflight never reaches a service.
- A call from a listed origin is served, and its reply allows that origin and exposes
  `grpc-status` and `grpc-message`, so the page can read a trailers-only status.
- A call whose `origin` is not listed is refused with `PermissionDenied` before the authenticator
  charges anything. A call without `origin` (the native SDK, tools) is served as before.
- With the list empty, the default, browser access is off. No wildcard and no credentials are
  ever allowed.

A refused preflight, a CORS refusal and a network fault look the same to the page: the call fails
with `Transport("fetch failed")`. Behind an ingress that answers `OPTIONS` itself, the ingress
must pass preflights through, or apply the same list.

### Deployment

The local kind cluster's `cluster/services.yaml.in` and `cluster/netpol.yaml.in` are the worked
example of the rules below.

- **Namespaces.** The services run in their own namespace (`euc-online` in kind), never in the
  game servers' (`euc`): neither the master join key nor the TLS key is in a namespace a game
  server's pod runs in. The services' Role and RoleBinding live in the game servers' namespace
  and bind the services' account from theirs; the Role allows creating allocations and getting
  and deleting game servers, nothing else.
- **Secrets.** The TLS pair in one Secret, mounted as a volume (see Certificate files). The
  connect-token key and the master join key each in their own Secret in the services'
  namespace, copied by an init step into 0600 files in a memory `emptyDir` and mounted with
  `subPath`, so `read_key_file`'s rules hold. The init step runs packaging's static key copier
  (`euc-keycopy`, PKG-16), packed `FROM scratch`: no shell, new 0600 files, no link followed
  out of the Secret's folder.
- **The service account's token.** The pod and the account set
  `automountServiceAccountToken: false`. One explicit projected volume, mounted only in the
  services container at `/var/run/secrets/kubernetes.io/serviceaccount`, holds the token
  (`expirationSeconds: 3600`, the API's own audience) and `ca.crt` from the `kube-root-ca.crt`
  ConfigMap; the init step mounts an empty folder there. The service reads the token before every
  call, so kubelet's refresh needs nothing from it.
- **The log.** Everything goes to stderr, one line an event, with no ANSI: "tls certificate loaded" with each certificate's SHA-256 fingerprint and notAfter, the 7-day expiry warning, the reload warnings, the fleet warnings and the audit lines. The filter is fixed. No line holds a key, a token, a PEM line or a request or reply body.
- **The self-check.** `--fleet agones-in-cluster` checks the API at start. A stop with "fleet
  API self-check: the fleet API did not accept the services' service account" is the token,
  its audience or the RoleBinding; "the fleet API's certificate was refused" is the CA. An
  unreachable API is retried and shows as `fleet_api: unreachable` on `/healthz`, which stays
  ready: the API is reached for allocation, not for every call.
- **NetworkPolicy.** Deny all ingress to the services, then allow the gRPC port from the
  ingress's namespace only, and the health port (which serves `/healthz` and nothing else) for
  the kubelet's probes. The cluster's CNI must enforce NetworkPolicy: check it with a control
  probe before and after applying the policy, as the cluster test does. In kind, kindnet's
  enforcement needs nftables' `queue` verdict, which some kernels lack, so the local cluster runs
  Calico. `cluster/netpol.yaml.in` also admits the host's address by `ipBlock`: that rule is for
  the kind tests only. A production policy has no `ipBlock`. It admits the gRPC port only from
  the ingress, named by its namespace and by a pod selector for the ingress controller's pods (a
  namespace alone admits every pod in it), limits the health port to the kubelet's source where
  the CNI allows it, and a person checks it with a control probe before any exposure.

- **Certificate files.** `online-accounts` takes `--tls-cert <path>` and `--tls-key <path>`,
  both or neither. They are file paths, never variables or settings, and neither the files nor
  their contents are logged. Mount both from one Secret volume (not `subPath`, which never sees a
  rotation). The key file must be readable by the service's user or group only: with the Secret
  owned by root, set `defaultMode: 0440` and give the pod `runAsGroup` and `fsGroup` 65532, so
  the key is group-readable by the service and nothing else.
- **Rotation.** cert-manager or a person replaces the Secret; kubelet swaps the files in place.
  The service rereads both every 60 s and serves a new pair to new connections once it parses
  and its key matches; open connections keep the pair they started with. A bad pair keeps the old
  one and logs a warning a minute. The log shows each loaded certificate's fingerprint and
  notAfter, and a warning when notAfter is under 7 days away. Allow the check interval plus
  kubelet's sync delay (up to about two minutes) before relying on a new certificate.
- **Plain text.** Without both flags the gRPC port binds only loopback, for development. The
  health port (`/healthz` only) stays plain on any address.
- **The per-source cap against an ingress.** Behind an ingress every connection comes from the
  ingress pods, so keep each ingress pod's upstream connections to one service pod below
  `online.max_connections_per_source` (256). The source is the TCP peer address only;
  `X-Forwarded-For` and the PROXY protocol are never read for it.
- **Memory for handshakes.** Up to `online.max_connections / 2` handshakes may be under way at
  once (512 at the default 1,024), and rustls bounds each at about 208 KiB of buffers (64 KiB of
  handshake deframing, 16 KiB of received plaintext, 64 KiB each of queued TLS and plaintext), so
  pending handshakes can hold about 104 MiB at the defaults, before the kernel's socket buffers.
  The figure scales with half of `online.max_connections`: size the pod's memory limit for it,
  or lower `online.max_connections`. The pending cap never falls below
  `online.max_connections_per_source`, so setting the per-source cap equal to the total lets
  handshakes take every slot and removes the reserve for connections that finished theirs.
- **Rotation after a suspected key compromise.** Rotate the pair and restart the services: a
  restart also drops the in-memory TLS resumption cache (256 sessions). Resumption never extends
  an old certificate past its own expiry, so a plain rotation is enough otherwise.
- **The ingress check stays a person's.** Before any exposure beyond the local cluster, a person
  checks that the ingress enforces a per-client connection cap and header and idle timeouts
  (ONLN-16).
- **The image.** The local cluster packs `online-accounts` itself; a deployment beyond it waits
  for the `services-ship` profile (PKG-17).

## Public API sketch

Signatures only. Canonical names: `MatchRequest`, `MatchTicket`, `ServerAllocation`, `Session`,
`PlayerProfile`, `PartyId`, `VoiceChannel`.

```rust
use euc_transport::ConnectToken;

/// What a party asks the matchmaker for.
#[derive(Clone, Debug)]
pub struct MatchRequest {
    pub party: PartyId,
    pub mode: ModeId,
    pub regions: Vec<RegionId>,     // preference order; empty = all under the RTT cap
    pub crossplay: bool,
    pub transport: PlayTransport,   // how the client reaches the server; default Udp (ONLN-31)
}

/// UDP, or WebTransport through the server's gateway (a browser).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayTransport {
    #[default]
    Udp,
    WebTransport,
}

#[derive(Clone, Debug)]
pub struct MatchTicket {
    pub id: TicketId,
    pub request: MatchRequest,
    pub state: TicketState,         // Queued, Proposed, Accepted, Allocated, Failed, Cancelled
    pub queued_at_s: u64,
    pub rating: SkillRating,        // μ, σ per OpenSkill
}

#[derive(Clone, Debug)]
pub struct ServerAllocation {
    pub region: RegionId,
    pub endpoint: SocketAddr,
    pub token: ConnectToken,
    pub resource_class: ResourceClass,
    pub image: ImageDigest,          // the server image packaging published
    pub web_gateway: Option<String>, // https URL of the server's gateway, WebTransport only
}

#[derive(Clone, Debug)]
pub struct Session {
    pub id: SessionId,               // u128, same guid as anti-cheat MatchId
    pub mode: ModeId,
    pub region: RegionId,
    pub tick_hz: u16,                // 60, or 128 only if player_cap ≤ 48 until P7
    pub player_cap: u16,
    pub players: Vec<AccountId>,
}

#[derive(Clone, Debug)]
pub struct PlayerProfile {
    pub account: AccountId,
    pub name: String,
    pub platforms: Vec<PlatformLink>,
    pub ratings: Vec<(ModeId, SkillRating)>,
    pub sanctions: Vec<Sanction>,
    // Profile settings are opaque versioned bytes beside this struct, owned by player-settings.
    // Machine settings (display, graphics) are not stored here.
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PartyId(pub u128);

#[derive(Clone, Debug)]
pub struct VoiceChannel {
    pub id: VoiceChannelId,
    pub kind: VoiceKind,             // Party, Proximity
    pub speakers_cap: u8,            // 8
}

/// Client SDK. Calls are async and time out; they do not run on the sim tick.
pub struct OnlineClient { /* channel to services, auth token */ }

impl OnlineClient {
    pub async fn login(&self, platform: PlatformToken) -> Result<PlayerProfile, OnlineError>;
    pub async fn create_party(&self) -> Result<PartyId, OnlineError>;
    pub async fn queue(&self, request: MatchRequest) -> Result<MatchTicket, OnlineError>;
    pub async fn accept(&self, ticket: TicketId) -> Result<ServerAllocation, OnlineError>;
    pub async fn voice_frames(&self, ch: VoiceChannelId) -> Result<VoiceSubscription, OnlineError>;
}

/// Dedicated server entry the fleet injects.
pub struct MatchConfig { pub session: Session, pub tick_hz: u16, pub map: AssetId }

/// Persistence. Idempotency key required on every credit and debit.
pub trait Ledger: Send + Sync {
    fn append(&self, entry: LedgerEntry) -> Result<LedgerSeq, OnlineError>;
    fn balance(&self, account: AccountId, currency: CurrencyId) -> Result<i64, OnlineError>;
}
```

Proto files in `proto/online/*.proto` are the wire contract (`prost` / `tonic`). The Rust types
above are the in-process view of those messages.

## Data formats and schemas

- **Protos**: `match.proto`, `account.proto`, `party.proto`, `social.proto`, `voice.proto`, `ledger.proto`. Field numbers are never reused. Compatibility tests fail on a removed field.
- **Join token**: binary, 64 bytes at the start of the `ConnectToken`'s `user_data`: version,
  key id, session id, account id and expiry (the connect token's), then a 16-byte keyed BLAKE3
  MAC over those bytes and the connection's `ClientId`, under a per-session key derived from
  the services' master join key. A dedicated server holds only its own session's key.
- **Skill record**: `{mu f64, sigma f64, matches u32}` per mode. Updated only from signed `MatchResult`.
- **`MatchResult`**: `{session_id, placements: [(account, team, place)], schema_hash}`. Signed by the server key for that build.
- **Inventory snapshot**: opaque bytes plus a `euc_reflect` schema hash. This service stores and returns them; gameplay interprets them.
- **Ledger entry**: `{account, currency, delta i64, reason, idempotency_key, schema_hash}`. Stored append-only. Balance is a fold.
- **Voice frame**: Opus packet, 20 ms, plus a speaker id. No position in the packet; the listener uses replicated positions.
- **Beacon packet**: 16 bytes, magic `0x0E 'E' 'U' 'C'`, version, kind (ping or pong), two zero bytes, `u64` nonce little-endian; the pong is the ping's size.
- **UGC catalogue entry**: `{mod_id, version, content_hash, capabilities, api}`, copied from the `ModManifest` metadata packaging uploads.
- **Account export**: one archive per request with the profile document, inventory snapshots, ledger entries and voice metadata (never voice audio, which is not recorded), and the player's social record: block list, party membership, presence and live invites, with other players as ids only.
- **CVars / service config** (remote config can override the non-security ones): `online.max_rtt_ms` (150), `online.skill_widen_s` (15), `online.session_cap` (150), `online.small_mode_cap` (48), `online.voice_speakers` (8), `online.voice_bitrate` (24000), `online.token_ttl_s` (30, as transport's `net.token_expiry_s`).

## Integration points

| Module | Online consumes | Online provides |
|---|---|---|
| [transport](transport.md) | `ConnectToken` format (the join token rides in `user_data`), `RelayProvider`, `DatagramIo`/`UdpIo` for the beacons (plain datagrams, not MNP connections) and UDP for the game handshake | Join tokens, server-shared token keys and their rotation, beacon endpoints |
| [replication](replication.md) | Player positions for the proximity SFU (read on the sidecar, not inside the 12 ms tick), `ReplayManifest`, per-session bandwidth stats | `Session` id stamped into the match, replay upload destination, the P7 shard region config as data (`ShardMap` itself is replication's) |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `MatchResult` and inventory bytes produced by the server binary | Profile, entitlements, ledger. No `euc_gameplay` dependency |
| [player-settings](../gameplay/player-settings.md) | The profile document as opaque versioned bytes (from P3) | Those bytes as stored (one blob per account, at most 64 KiB, with a revision and a server stamp); the per-category stamps `import_roaming` merges by live inside the bytes; no machine settings |
| [anti-cheat](anti-cheat.md) | `EnforcementRequest`, integrity stamp | Sanctions on `PlayerProfile`; ranked refuses `integrity: dev` |
| [diagnostics](../core/diagnostics.md) | `Metrics` | Service metrics: queue time, allocations, voice drops |
| [audio-engine](../audio/audio-engine.md) | `AudioEngine::push_voice` (P6, client); microphone PCM that audio-engine captures through platform `AudioDevice` | Decoded 48 kHz PCM, speaker, and the speaker's `WorldPos` for the voice emitter |
| [platform](../core/platform.md) | `PlatformServices`: sign-in token, achievement unlock, entitlement check, presence text (client SDK) | Achievement and entitlement definitions and server checks; presence text to set |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | Remote config for the cvars above, applied as cvar values (no crate edge) | The telemetry id (never the account id), session id, consent bit and region as join keys. Telemetry does not read the ledger |
| [packaging-deployment](../build-ops/packaging-deployment.md) | Server image digest and UGC distribution metadata (mod identity, hash, capabilities), as data | `ServerAllocation.image`; the fleet runs that image and nothing else; entitlement id strings; the UGC catalogue |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `online.*` commands |

**Interface requests**

- **gameplay-framework**: keep producing `MatchResult` and inventory bytes in the server binary. This module will not take a dependency on `Inventory` or `SaveGame`.

## Performance budgets

These are control-plane budgets, not the simulation tick. The dedicated server's 12 ms (150 players, 60 Hz) and 6 ms (≤ 48 players, 128 Hz) ceilings stay in the sim crates. 150 players at 128 Hz is not a target here until P7, and even then the switch is the sim's.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| P3: queue to allocation, 16-player, two regions | p50 ≤ 20 s | p95 ≤ 60 s | matchmaker load test |
| P6: session find, per region at the target population | p50 ≤ 45 s | p95 ≤ 120 s | 10k-CCU test (roadmap P6) |
| Allocation to process `Ready` | p95 ≤ 20 s | 30 s | fleet test; one retry then fail |
| Profile read, same region | p99 ≤ 80 ms | 150 ms | API bench |
| Ledger append | p99 ≤ 100 ms | 250 ms | API bench; idempotent retry safe |
| Voice, mouth to ear, same region | ≤ 120 ms | 150 ms | timestamped loop |
| Voice speakers forwarded per listener | 8 | 8 | SFU metric |
| Voice CPU on the dedicated server's frame, 100 players, one speaker | ≤ 0.05 ms | 0.5 ms | `euc_voice` `relay_time_by_hand`; passing on only, never decoding or mixing |
| Beacon RTT samples before queue | 5 | — | client SDK |
| Closed beta concurrency (P6 M3) | 10k | — | regional load test |
| Match result lost | 0 after retries | alert at 15 min | ledger idempotency audit |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `tonic` + `prost` (MIT) | latest stable; verify at implementation time | 0 | Service RPC and proto codegen | None at 10k CCU control plane | Keep |
| `axum` (MIT) | latest stable | 0 | Health and metrics HTTP | None | Keep |
| `openskill` (MIT) or a small in-house Weng–Lin port | latest stable | 1 | Skill updates | Crate may lag the paper | Wrap `SkillRating`. Replace with an in-house port if the crate's API churns. Paper: Weng & Lin, "A Bayesian Approximation Method for Online Ranking" |
| Agones (Apache-2.0) | 1.53.0 (pinned in `euc_online_svc/cluster/up.sh`) | 1 | Fleet `Ready` / `Allocated` on Kubernetes | Go controller, ops surface | Use it. Do not write a second orchestrator. Replace only if a platform cannot run Kubernetes |
| libopus through `euc_audio_codec` (APIPE-08 decision; the `encode` feature for the microphone path) | 1.4+ | 0 | Encode and decode voice | BSD-3; flag in `cargo-deny` | Keep. BSD-3 is acceptable |
| `protox` (MIT OR Apache-2.0), `prost-build` | 0.10, 0.14 | 0 | `xtask proto`: compile the protos and write the Rust without `protoc` | None | xtask only; the generated code is checked in |
| Platform identity SDKs (Steamworks, platform kits) | current | 0 behind a trait | Session tickets | Proprietary, per platform | `PlatformAuth` trait. Dev impl for CI. No SDK in the dedicated-server sim crate |

> **Resolution (delegated review, 2026-11-01).** `prost` 0.14 is approved for the wire types,
> used only by `euc_online` and `euc_online_svc`. `tonic` is refused for `euc_online` permanently:
> its client pulls tokio, hyper, h2 and tower into every game client and dedicated server
> (KERNEL-D8). Services stay tonic gRPC and also serve gRPC-Web through `tonic-web` on the same
> port; game clients and dedicated servers call them with gRPC-Web over HTTPS/1.1 on
> `TcpStream` + `euc_tls`. The spec's `async fn` means "does not block and times out", not
> tokio. tonic, tonic-web, axum and tokio are pre-approved for `euc_online_svc` from ONLN-02
> (reviews/p3b-crates-tran04-decision.md).

> **Resolution (delegated review, 2026-11-02; reviews/onln11-expansion-review.md).** The
> gRPC-Web transport is three handles over one call table: a front that never blocks, a driver
> that does only non-blocking socket IO, and a connector that does the only blocking steps (name
> lookup, TCP connect, TLS handshake), each run by the owner as a `Background` kernel job, one of
> each at a time. The connector is the one bounded exception to the kernel's "no synchronous IO
> in a job" trap: connect and handshake are bounded by the call's deadline; a name lookup is not
> (std has no timeout), so it holds only the connector's worker. Plain HTTP goes only to loopback
> literals and `localhost`, with no name lookup. The HTTP/1.1 reader lives in `euc_online`;
> ONLN-05 owns moving it to a shared crate if a user outside `euc_online` needs it.

## Everything needed to be fully operational

- **Clusters**: at least two regions at P3, the live set at P6, with warm pools and ping beacons.
- **Identity apps**: Steam, and the console/Epic apps when those platforms ship. Dev tokens for CI.
- **Server image**: the dedicated-server container from packaging, with a health port that reports the first idle tick.
- **Keys**: match-result signing key and master join key (never leaves the services; servers receive per-session derived keys), rotated with the build; the server-shared `ConnectToken` key, rotated every 24 h with two keys valid during overlap (transport). None in the client.
- **Sanctions**: a consumer of `EnforcementRequest` that writes `PlayerProfile.sanctions`.
- **Voice sidecar** image for 150-participant sessions, same region as the sim.
- **Ledger store**: append-only table, backups, idempotency unique key.
- **Load tests**: ticket flood, 150-fill, 10k CCU, voice cap.
- **On-call metrics**: queue time, `Ready` failures, ledger retry age, SFU drop rate.

### Definition of done

- [ ] P3: two regions, 16-player matches, accounts, parties, beacons. Queue budgets met.
- [ ] P4: a co-op session can be allocated without matchmaking skill (private `Session`).
- [ ] P6: 150-participant session fill, 128 Hz only on modes with cap ≤ 48, proximity voice at 8 speakers, cross-play link, entitlements hook, 10k CCU test passed once.
- [ ] Ranked queue rejects `integrity: dev` and sanctioned accounts.
- [ ] Ledger retries do not double-grant.
- [ ] Client SDK and services share proto tests. No `euc_gameplay` dependency in `euc_online`.
- [ ] Agent surface contract tests green.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Window growth, party atomicity, token expiry, idempotent ledger | All branches |
| Contract | Proto compatibility against the previous release | No removed fields |
| Integration | Queue → allocate → join token accepted by a local server | End to end under 30 s in CI |
| Load | 150-participant session fill and 10k CCU | Budgets in the table |
| Voice | 8th speaker forwarded, 9th dropped, stale frame dropped | 100% on the fixture |
| Security | Client-submitted placement | Rejected; only the server key is accepted |
| Failure | Persistence down during match end | Retry with the same key; one ledger row |
| Soak | 24 h fleet in staging | No `Allocated` process killed by scale-in |

## Implementing with AI

### Task slicing (in order)

1. **Protos and `OnlineClient` stubs**. Gate: contract test.
2. **Accounts and dev platform auth**. Gate: login integration.
3. **Parties and presence**. Gate: invite and block-list tests.
4. **Matchmaker** with a fake fleet. Gate: party atomicity and window property tests.
5. **Fleet on Agones**, local cluster. Gate: `Ready` / `Allocated`.
6. **Join token wired to transport**. Gate: dedicated server rejects a bad token.
7. **Voice SFU and PCM handoff**. Gate: speaker cap test. Human review on the audio boundary.
8. **Ledger and match result**. Gate: idempotency test.
9. **Enforcement consumer**. Gate: a ban stops a new ticket.
10. **Load tests and agent surface**.

### Invariants

1. Parties are never split.
2. Placements and currency come from the server, with a signature or an idempotency key.
3. `euc_online` does not depend on `euc_gameplay`.
4. 128 Hz is not assigned to a mode whose cap is above 48, before P7.
5. Voice work is not on the simulation tick.
6. Scale-in does not kill `Allocated` servers.
7. Logs use account ids, not platform tokens.

### Known traps

- Trusting a client match result "for the prototype".
- Decoding or mixing voice on the sim thread. Passing packets on there is fine (ONLN-33).
- Splitting a party when the last slots of a 150-player match are fewer than the party size.
- Importing platform friend graphs into our store without a privacy review.
- Using the simulation's 12 ms budget as a matchmaker timeout.

### Human review required

Identity flows, ledger writes, sanction application, account data export and deletion, retention of voice (default: not recorded), and cross-play policy.

## Agent surface

Registered under `online.`. Every command reads or changes live services, so all need `admin`. `cancel_ticket` and `drain_region` declare `SideEffect::External`, which the engine server refuses in v1; the harness or a person does that work. All calls are audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `online.ticket` | `{id}` | Ticket JSON | None |
| `online.session` | `{id}` | Session JSON | None |
| `online.profile` | `{account}` | Profile without platform tokens | None |
| `online.cancel_ticket` | `{id}` | `{state}` | Cancels |
| `online.drain_region` | `{region}` | `{draining}` | Stops new allocations |
| `online.ledger` | `{account, currency, limit}` | Recent entries | None |

No agent command grants currency. That stays a signed server result or a human ledger tool outside this surface.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3–P5 | Two regions, 16-player and co-op sessions, accounts with data export and deletion, parties, beacons, dev entitlements | Public 150-player tests |
| v2 | P6 | Fleet autoscale, 150-participant session fill, cross-play, proximity voice, store hooks, sanctions. 128 Hz only for ≤ 48 players | Persistent online mode |
| v3 | P7 | Profile, inventory and ledger at flagship scale; the UGC catalogue for private-server mods; achievement and entitlement definitions on every certified platform; sessions that live across a server mesh; 128 Hz in the densest pockets recorded on the session when the sim switches | — |

## Risks and open questions

- **Session find versus population.** A region with few players has few sessions to join. Mitigation: drop-in joins to running sessions, and cross-region overflow when ping allows. The cap stays 150.
- **Agones lock-in.** Mitigation: the fleet trait is small (`allocate`, `ready`, `shutdown`). A second backend is a port, not a rewrite of matchmaking.
- **Voice cost at 150 players.** Mitigation: sidecar, cap 8, DTX. If mouth-to-ear exceeds 150 ms, drop bitrate before adding speakers.
- **Ledger and gameplay schema drift.** Mitigation: schema hash on the blob; refuse to load a snapshot the running gameplay cannot migrate.
- **Decided (Ollie, 2026-12-01, project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S, item 1 "Yes"): region ping from a web build follows the transport's web path.** This was an Open question (ONLN-06 review, 2026-11-02): browsers cannot send UDP, so a web client cannot reach the beacons. Ollie accepted WebTransport as the transport's web path ([web-play.md](../../web-play.md), "Online"), so the ping follows WebTransport. No WP builds it yet, and until one does, a web client queues with `online.region` or without a ping vector.
- **Open question: how a deployment names its gateways (ONLN-31).** An allocation's `web_gateway` is an https URL, and a browser checks the gateway's certificate against the web PKI, so the URL needs a host name the certificate covers; a node's IP address is not one. Per-node DNS names under a wildcard certificate is one way, a load balancer in front of the gateways another. This is a person's deployment decision (`reviews/tran43-design-ruling.md`, "Carried to ONLN-31"); until it is made the local cluster pins its gateway's certificate by hash, in tests only.
- **Open question**: whether proximity voice is recorded for review. Default is no. A yes requires a privacy decision, not a code default.
- **Decided: account deletion and the append-only ledger.** Ledger entries are keyed by an opaque account id that holds nothing personal. Deletion removes the profile, inventory snapshots and voice metadata, destroys the link from every identity to that id, and appends a `Deleted` entry. The ledger stays append-only and its anonymised fold stays for audit and fraud checks. Check retention rules for each store region before launch.
- **Open question: deletion and ban evasion.** Deleting an account destroys every identity
  link, so a sanctioned player could delete and return with the same platform account.
  Keeping a keyed hash of the platform identity for sanctioned accounts only would stop that,
  and is a privacy decision for a person. Recorded by the ONLN-02 review (2026-11-02).

  > **Resolution (delegated review, 2026-11-02; reviews/onln02-ban-evasion-decision.md).** When an
  > account with an active ban that a person decided is deleted, the accounts service keeps a
  > sanction hold: a keyed BLAKE3 tag of each linked platform identity under a server-held,
  > rotatable key that is never in the repository, with only the sanction's severity, expiry and
  > case reference. It holds no account id, telemetry id, name or platform id in clear, is never in
  > an export, and is never joined to telemetry. A hold ends at the sanction's expiry, when the
  > sanction is overturned on appeal, or at `online.sanction_hold_max_days` (default 365, at most
  > 1095; 0 turns holds off), whichever is first. Automatic restrictions never create a hold, and
  > deletion is never refused because of a sanction. A sign-in whose verified platform identity
  > matches a live ban hold is refused with the expiry and the appeal reference. Games narrow the
  > policy through a hook that cannot widen it. Built by ONLN-12. The studio's privacy notice must
  > describe the hold before a public service keeps one.

- **Open question: client certificates (mTLS) between the ingress and the services.** They would
  bind the services to their ingress beyond what a NetworkPolicy gives, at the cost of a second
  CA and a rotation path for the ingress. Recorded by the ONLN-18 plan (2026-11-15).

  > **Resolution (delegated review, 2026-11-15; reviews/onln18-plan-review.md).** Not in
  > ONLN-18, and not committed P4 work: server-authenticated TLS plus a NetworkPolicy that admits
  > only the ingress namespace. Players cannot hold client certificates, and the Kubernetes API
  > needs none from the services. mTLS stays an option for a studio whose CNI does not enforce
  > NetworkPolicy; it would be filed when a person needs it.

- **Proposed:** no new module. The SFU stays in `euc_online_svc`.

> **Resolution (delegated review, 2026-11-01; reviews/onln01-pr282-review.md).** `AccountId`
> is an opaque random 128-bit id, encoded like every other id. It never enters telemetry:
> telemetry joins on a per-account telemetry id the account service issues at login and
> destroys when the account is deleted. Game servers learn accounts from `MatchConfig` and
> the join token; the transport `ClientId` is per connection, not the account.

> **Resolution (delegated review, 2026-11-02; reviews/onln02-expansion-review.md).** The
> telemetry id is a random 64-bit value (`fixed64`, never 0, unique among live accounts) that
> the account service never logs. Profile bytes are one opaque blob per account with a
> server-assigned revision; a write with a stale revision is `Aborted`. Dev sign-in exists only
> in builds with the `tools` feature, through a `PlatformAuth` implementation; its tokens expire
> and are checked in constant time with a key generated locally per user.

> **Resolution (delegated review, 2026-11-06; reviews/onln04-expansion-review.md).** The join
> token is a keyed BLAKE3 MAC under a per-session key derived from a master join key that never
> leaves the services; it binds session, account, expiry, key id and the connection's
> `ClientId`. A dedicated server checks it locally with `euc_online::JoinGate`, which drops a
> refused connection's messages and keeps one live connection per account. The party is a
> private session's access list. Minting is limited per account and per server, and the
> per-server limit is held within half of transport's used-token cache.

> **Resolution (delegated review, 2026-11-05; reviews/onln03-expansion-review.md).** Until
> friends exist (ONLN-14), a player's presence is visible only to the members of their party.
> Presence is only what the client set, and appearing offline is honoured. A block stops invites,
> joins and presence in both directions (presence once the two no longer share a party), and the
> blocked player cannot tell a block from an unknown account by any reply, list, count, export
> or presence. An invite a block stops is answered OK and not delivered. Account export includes
> the player's block list, party membership, presence and live invites, with other players as
> ids only and never who blocked the player. Block entries naming a deleted account stay in
> other players' lists, holding only the random id. Invites, presence and idle party membership
> expire on their own, and all of it is deleted with the account, except
> that invites sent to it stay on the inviter's side until they expire, as block entries naming it
> stay (#303 review, B1). Ruled under Ollie's delegation
> of the person-only checks, and open to his override.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ON-D1 | Control plane is separate processes | The sim tick stays small | Matchmaking inside the dedicated server |
| ON-D2 | OpenSkill / Weng–Lin | Handles more than two sides and parties | Elo; TrueSkill (licence) |
| ON-D3 | Agones-style fleet | Existing, Apache-2.0, warm pools | A custom orchestrator |
| ON-D4 | Data contracts, not a gameplay dependency | L5 must not import `Inventory` | Linking `euc_gameplay` |
| ON-D5 | Voice forwarded, never mixed, with a cap of 8; by the game server in a match (ONLN-33, delegated ruling), by an SFU outside one | 150-player full mesh does not fit the tick or the bandwidth | Full mesh; server-mixed audio on the tick |
| ON-D6 | Append-only ledger | Retries must not double-pay | Mutable balance column |
| ON-D7 | 128 Hz sessions only for caps ≤ 48 until P7 | Matches README §2.4 | Advertising 150-player 128 Hz in P6 |

