# Telemetry and live ops build spec (`euc_telemetry`)

| | |
|---|---|
| Module spec | [build-ops/telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) |
| Crates | `euc_telemetry` (L5); `euc_telemetry_svc` is specified, not built |
| Level now | S, with parts of v1: event registry, consent, batching, spool, loopback ingest, signed remote config |
| Next level | one crash report format and settings events (M1), real uploads, symbols and net events (P3b), alerts, experiments and live content (P6) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 4,543 lines, 59 tests and a doctest. `event.rs` (`EventRegistry`, `ENGINE_EVENTS`, schema lint against personal
  data), `sink.rs` (`BatchingSink` ring of 4,096, crash and economy events never dropped),
  `consent.rs`, `upload.rs` (`Uploader`, disk `Spool`, `HttpTransport` loopback only), `ingest.rs`
  (`IngestServer` on `TcpListener`), `crash.rs` (`find_reports` parsing diagnostics' text crash
  files, `CrashUpload`, `SymbolIndex` stub, `CrashFree`), `config.rs` (`SignedConfig`, `ConfigCache`,
  `LOCKED_CVARS`, rollout buckets), `policy.rs` (`RegionPolicies`, TELE-10). `EventRegistry::from_cooked` reads a game's `telemetry/events.ron`;
  the game client opens telemetry and forwards each settings commit as `settings.applied`.
- HTTPS upload: `HttpsTransport` over `euc_tls` behind the `https` feature, checking certificates
  against the OS trust store or PEM roots (TELE-03, done).
- Consent and region checks at ingest: declared in request headers, events beyond the consent
  dropped, a region not served refused with 421, data kept per residency region and expired by
  each region's signed policy (TELE-10, done).
- Network and session events: seven `net.*` and `online.*` events with closed value lists, a
  client reporter at `telemetry.perf_hz` and a server aggregate at 1 Hz, in `net.rs` (TELE-04,
  review).
- **Missing:** zstd batches
  (TELE-09, through `euc_compress`), platform minidumps, the symbol server and publish step,
  `telemetry.trace_export`, experiments, heatmaps, alerts, regression
  tasks, the agent surface, `euc_telemetry_svc`. Settings: 8 keys, 5 live.

## Work packages

### TELE-01 Read diagnostics' `CrashReport`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | DIAG-02 | done |

**Goal.** Telemetry reads crash reports through `euc_diagnostics::CrashReport` and `by_session`,
and its own `CrashReport` type and text parser go away.

**Read first.** DIAG-02's API; `crash.rs` (`find_reports`, `CrashReport`, `CrashUpload`).

**Change.** `crash.rs` maps `euc_diagnostics::CrashReport` to `CrashUpload`; build id and session come
from the report (DIAG-02 writes them), not from the reading build. Remove the text parser.

**Tests.** `fixture_report_found_with_build_id` (written with DIAG-02's writer), `crash_free_counts_sessions`
unchanged.

**Done when.** `cargo test -p euc_telemetry -p euc_diagnostics`; `cargo run -p xtask -- ci`.

**Review.** One crash format in the workspace; nothing else parses crash files.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7; record `reviews/done-sweep/TELE-01.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### TELE-02 Settings events and the cooked registry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Player settings' `SettingsApplied` ECS event reaches the sink without each game mapping it,
and the event registry loads from a cooked `telemetry/events.ron` so games add events without code.

**Read first.** `event.rs` (`SettingsApplied`, the RON format); player settings' event; the game
client's current mapping.

**Tests.** `settings_applied_forwarded_once`, `registry_from_cooked_asset_equals_builtin`.

**Done when.** `cargo test -p euc_telemetry -p euc_settings -p euc_client`; `cargo run -p xtask -- ci`.

**Review.** The seven props stay exactly as they are.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A3, with the architect sign-off (delegated) for its `engine/xtask/src/layers.rs` row (data only, now `layers.ron`); record `reviews/done-sweep/TELE-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### TELE-03 TLS transport

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** `HttpsTransport` uploads to a real ingest endpoint over TLS with certificate checks, so a
playtest build can report from outside the studio.

**Read first.** `upload.rs` (`Transport`); `engine/deny.toml`.

**Steps.** Propose a TLS crate (`rustls` with `webpki-roots` is the likely choice; licences Apache-2.0,
MIT, ISC) in the PR; a person approves the dependency before merge. Keep plain HTTP for loopback only.

**Tests.** Against a local TLS ingest with a certificate generated by the test: `upload_over_tls`,
`bad_certificate_refused`.

**Done when.** `cargo test -p euc_telemetry`; `cargo deny check licenses` if installed;
`cargo run -p xtask -- ci`.

**Review.** No certificate or key committed; consent still checked before anything is sent.

**Built.** The delegated review approved rustls with ring, rustls-platform-verifier and rcgen
through a new L0 crate `euc_tls` (reviews/p3b-crates-tran04-decision.md, TELE-03), which this WP
creates: `TlsRoots::{Platform, Pem}`, a blocking `TlsClient::connect` that finishes the handshake,
and under `server` `TlsServer::from_pem` and `self_signed`. `HttpsTransport` (feature `https`, on
by default) is the existing HTTP/1.1 code over `euc_tls::TlsStream`. The two tests are in
`tests/tls.rs`, with a third: consent off opens no TLS connection.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### TELE-04 Network and session events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-01, ONLN-02 | done |

**Goal.** A playtest shows how its links, prediction and online calls behaved: a client reports
its own connection under the player's consent, a dedicated server reports all its links together
once a second, and neither can put an address, a port, a connection, client, session or account
id, or a service's message into an event. Plan and ruling: reviews/tele04-plan-review.md (R1 to
R13).

**Read first.** `event.rs` (`ENGINE_EVENTS`, the value lint, `from_json`), `sink.rs`, `lib.rs`
(`TelemetryClient::emit`, `consent`); transport's `TransportStats`, `DisconnectReason` and
`ConnectionId::is_local_seat`; netcode's `PredictionStats`, `InterpolationClock` and `LocalSeats`;
the online SDK's `Method`, `OnlineError` and `StatusCode`; `xtask/src/server.rs` (`LEAN`).

**Scope.**

- Registry: `net.stats` gains `jitter_ms`, `resends`, `mtu` and `window_ms` after its four
  props; new events `net.connect`, `net.disconnect`, `net.prediction`, `net.server`,
  `online.session` and `online.error`, appended after `settings.applied`. None may carry an
  account. A `Str` prop may declare a closed list of values (`EventSchema::values`), checked
  when an event is built and at ingest; every code-like prop here declares one.
- The value lint also refuses `ipv4:port`, `[ipv6]`, `[ipv6]:port`, zoned and IPv4-mapped
  addresses.
- `euc_telemetry::net`, always built and linking no networking crate: `NetReporter` (client)
  and `ServerNetReporter` (server), fed plain numbers and telemetry's own enums. The client
  samples at `telemetry.perf_hz`; the server emits only `net.server`, at 1 Hz, with bots counted
  apart. No `repl_saturation_pct` or `relevant_mean`: replication has no allocation-free server
  aggregate yet (interface request).
- A `net` feature, off by default and turned on by no workspace crate, with the adapters from
  `euc_transport` and `euc_netcode` types. `LEAN` rows keep telemetry and the lean client free
  of networking crates; two pre-merge steps lint and test the feature.
- `euc_client` (`online`): `online_call`, `online_failure` and `report_online_error` map the
  SDK's `Method` and `OnlineError` to codes without reading a message.

**Tests.** `tests/net_events.rs`: the registry golden (`tests/golden/engine_events.json`,
`EUC_BLESS=1`) and an append-only guard that blessing cannot change; the closed lists equal the
enums; addresses refused at build and at ingest; cadence at `perf_hz` 1 and 4; deltas, a
reconnect; nothing kept at `unasked`, `none`, `crashes` or with upload off, and a window never
covering time without consent; percentiles, bots, the server's cadence; an upload to the local
ingest with no free text. `tests/net_adapters.rs` (`net`): a server, five clients and twelve
seats on `LoopbackNet` through to ingest, searched for the address, ports and client ids.
`euc_client`: every `Method` maps to its own call and service; a message never reaches an event.

**Done when.** `cargo test -p euc_telemetry`; `cargo test -p euc_telemetry --features net`;
`cargo test -p euc_client --lib online_events`; `cargo run -p xtask -- ci`.

**Review.** The six events and their columns are privacy annotations and new warehouse columns
(module spec, Human review required). Nothing the server emits is about one connection.

**Built.** Provisional on: TRAN-01, ONLN-02 (both at `review`). As scoped, with these notes.
`net.stats`'s `loss_pct` is transport's own 5 s figure, not a per-window delta, and byte counts
are UDP payload bytes (path MTU probes included), not wire bytes. `net.server` reports its
percentiles as 0 below five connections (`MIN_PERCENTILE_CONNECTIONS`, the ruling's O1), by
nearest rank. Kicked and banned are one code, `removed`; a reason this build does not know is
`other`. `online.session`'s `region` is the one string a caller supplies: it must pass
`valid_region` and the value lint. Nothing in the engine calls the reporters yet: a game wires
them where it owns its endpoint and online client (the ruling's O5 is not built, nor O2 or O3).
`EventRegistry::event` allocates the event's props, as it did before this WP; the reporters
check consent and the cadence first, so a frame between samples builds nothing. The two R10
pre-merge steps were approved in reviews/tele04-plan-review.md (2026-11-12); the R11 golden is
signed in reviews/tele04-pr414-review.md: Person check (delegated, Decision Maker, 2026-11-13).
The append-only guard lists all thirteen events with their class, account flag and value lists,
and the golden is rewritten only when `EUC_BLESS` is exactly `1`.
Mutations that fail a test: the `ipv4:port` lint off, declared values unchecked, the open window
kept across a consent withdrawal, totals in place of deltas, a saturating reconnect delta,
`net.connect` emitted by the server, a connecting slot counted as a link, bots added to
connections, `kicked` reported, the five-connection floor removed, a floor-rank percentile, the
wait reported for every action, the region unchecked, `perf_hz` ignored, the server's cadence
removed, timeouts counted wrongly, the handshake not measured, and a `kind` off its list.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B7 and B11 (full read), with the qa-lead's sign-off (delegated) for its two pre-merge steps; record `reviews/done-sweep/TELE-04.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### TELE-05 Live content delivery

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | PKG-09, TELE-03 | todo |

**Scope.** Signed content bundles (narrative and event data, tuning tables) delivered through the
remote config channel and mounted by io-streaming, with rollout buckets, minimum build checks and
rollback; locked cvars stay locked.

**Spec.** Module spec Remote config; [Evolution path](../../modules/build-ops/telemetry-liveops.md#evolution-path) v2.

### TELE-06 Symbol server and the publish step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PKG-01, PLAT-02, PKG-03 | done |

**Goal.** A crash from a shipped Linux client or dedicated server reads as function names. The
packer publishes each binary's symbol table to a static store keyed by the binary's own GNU
build-id, strips the binary after that, and ingest and a command line turn a report's frames into
names. Plan and ruling: reviews/tele06-plan.md and reviews/tele06-plan-review.md (R1 to R13).

**Read first.** `euc_platform/src/crash.rs` (the head built at install, what the handler may
call) and `tests/crash.rs`; `euc_diagnostics/src/crash.rs` (`CrashReport`); `euc_telemetry`'s
`crash.rs` (`CrashUpload`, `minimal`, `is_minimal`, `SymbolIndex`) and `ingest.rs`;
`euc_package`'s `pack.rs`, `manifest.rs` and `server_image.rs` (`elf_info`);
`engine/ci/profiles.ron` and `euc_build/src/profile.rs`; the module spec's "Data formats" and
known traps.

**Scope.**

- **Report format (diagnostics, platform).** `CrashReport` gains `modules` (`serde(default)`):
  for the executable, its file name (never a path), its GNU build-id read from the loaded
  image's `PT_NOTE`, its load bias (`dlpi_addr`) and the range of its executable `PT_LOAD`
  segments. `euc_platform` gathers this at install and builds it into the report head, so the
  signal handler gains no work. macOS and Windows write `modules: []`.
- **Table format and lookup (`euc_diagnostics::symbols`).** The versioned symbol table (magic,
  version, the module id it belongs to), the store paths, the lookup and the rebasing of a
  report's or an upload's frames. No ELF code and no compression: a store file is one zstd frame
  that the writer and the reader apply through `euc_compress`. A return address is looked up at
  `addr - 1` and resolves only inside a row's `[offset, offset + size)`.
- **Upload (telemetry).** `CrashUpload` gains typed `modules` (id as validated hex of 8 to 64
  bytes, size) and frames rebased on the device to a module index and an offset; a frame outside
  every module stays as it is today. The load base never leaves the device. `minimal()` keeps
  the ids and offsets, `is_minimal` and ingest's `unasked` check accept them, and ingest refuses
  a malformed module. Old-format reports and uploads still parse and pass through
  unsymbolicated. `SymbolIndex` becomes a store-backed wrapper over the shared lookup.
- **ELF reader (`euc_package::elf`, under `tools`).** `elf_info` moves here and grows section
  headers, `.symtab` and `.strtab`, and the build-id note; `server_image.rs` uses it. Every
  offset and count is checked; no panic on any input.
- **Publish and strip (`euc_package`, under `tools`).** `publish_symbols` writes
  `buildid/<gnu id>/symbols` (function rows sorted by offset, demangled with `rustc-demangle`,
  aliases resolved to the lexically smallest name) and `builds/<package build id>.json`; with
  `--debuginfo` it also stores the unstripped file. It is idempotent and refuses different bytes
  for an id. `pack` and `build_server_image` then: read the id from the unstripped output,
  publish, strip with `llvm-objcopy --strip-all` from the toolchain's `llvm-tools`, check the
  stripped file has the same id and no `.symtab` or `.debug_*`, and only then hash and sign. A
  shipping pack of an ELF target is refused without a store unless `--no-symbols`, which the
  manifest records. The manifest's executable entry and the `package_*` tools carry the GNU id.
  `euc-package symbolicate` is a thin command over the lookup.
- **Profiles.** `client-ship` and `server-ship` change to `strip: false` (protected file; the
  ruling's R2 approves exactly this), and a shipping profile that strips is refused.
- **Not in this WP.** Minidumps (TELE-18), Windows stack capture (PLAT-15), macOS modules
  (PLAT-16), PDB and dSYM (TELE-19), shared libraries (PLAT-17), file and line (TELE-20), store
  retention (TELE-11) and one run-time release id (PKG-14).

**Tests.** End to end on Linux in `euc_package`: the test binary re-runs itself as a crashing
child (a null write in an `#[inline(never)]` fixture, and a panic in a `-> !` function),
publishes its own symbols to a temp store and asserts the first frame inside the module names
the fixture, from the report, after `llvm-objcopy --strip-all` of a copy (same id, same names),
and through `CrashUpload` and loopback ingest; two runs symbolicate the same. A binary stripped
at link time gets a different id and is refused. Privacy: the module name has no `/` under a
folder named like a user, no upload holds a load base or an absolute in-module address, the id
survives `minimal()`, and TELE-14's tests pass. A seeded property test of at least 10,000
mutations, truncations and header overwrites on the ELF reader and on the table decoder: no
panic. Goldens (new, `EUC_BLESS=1`): the table of a synthetic ELF built byte by byte, as bytes
and a text dump, and the `builds/<id>.json` of a fixture pack. Mutations that must each fail a
test: the bias subtraction dropped, the store keyed by the package id, an off-by-one in the
search, the `- 1` dropped, the size check dropped, strip at link time, the stripped-binary check
dropped. The PKG-03 tests pass unchanged.

**Done when.** `cargo run -p xtask -- ci` ends `ci ok`; `check-server` and the `LEAN` rows show
no client or server crate links ELF parsing or `rustc-demangle`; `cargo deny check licenses`
reads `rustc-demangle`'s `MIT/Apache-2.0` as MIT OR Apache-2.0.

**Review.** The handler's signal path is unchanged; nothing personal is added to a report or an
upload (a file name, an id every player of a build shares, a size, offsets); every pinned number
the profile change moves is listed; the licence line for `rustc-demangle` (`=0.1.28`, only
`euc_package` under `tools`) and `llvm-tools` (a build tool, never linked or shipped).

**Spec.** Task slicing step 10; "Data formats" (the symbol index).

**Built.** Provisional on: PKG-03 (at `review`; this WP changes it, and PLAT-02, now done). As scoped, with these points a reviewer should know:

- **The signal case in the end-to-end test is `abort()`, not a null write.** `euc_package`
  forbids `unsafe`. Its test (`tests/symbols.rs`) crashes a copy of itself by SIGABRT and by a
  panic in a `-> !` function called last by its caller, and reads both by name from the report,
  from a copy stripped with `llvm-objcopy` (same id, same names) and through `CrashUpload` and
  the loopback ingest. The null write is in `euc_platform/tests/crash.rs`, which checks that the
  faulting frame minus the module's base is the fixture function's offset in the file.
- **`-1` is proved by unit tests, not by the panic case.** In an unoptimised test build the
  compiler puts an instruction after a call that never returns, so the return address stays
  inside the caller. `symbols::tests::a_return_address_resolves_to_the_caller` has the case
  where it does not.
- **No `--build-id` linker flag in the profiles** (the ruling's optional part of R1): a profile
  has no target, and the flag is GNU ld's. A binary without the note is refused with a message
  that names the flag.
- **The packer finds `llvm-objcopy` under rustc's sysroot** and falls back to the `rust-objcopy`
  rustc itself ships (the same program). `EUC_OBJCOPY`, when set, is checked first and
  overrides both. `llvm-tools` is in
  `engine/rust-toolchain.toml` and in the project root's copy, which `euc_agents` keeps equal.
- **The server image's step is in the command,** not in `build_server_image`, which still takes
  bytes and builds a layout; `euc-package package --target linux-server` publishes, strips and
  then builds, and needs `--symbols` or `--no-symbols`. The PKG-03 tests are unchanged.
- **The manifest records the id at manifest level** (`symbols: Published { id }`), not on the
  file entry; a package has one executable. The field is absent from a dev pack, so no existing
  manifest's bytes change.
- **`builds/<id>.json` is merged, not written once:** one release id covers every target CI
  packs under it.
- **Reading a store file is in two places** (`euc_telemetry::SymbolIndex` and
  `euc_package::symbols::read_table`): the two crates are peers at one layer and cannot share
  it without a `layers.ron` edge. Each is a zstd decode around diagnostics' one decoder.
- **Property tests:** 10,000 seeded mutations of a synthetic ELF and 10,000 of an encoded
  table; the real executable gets 200 truncations and 300 header overwrites, not 10,000 (each
  pass over its symbol table is slow). The truncations all fall within its first 64 KiB, and
  the overwrites touch only the ELF header and do not read the symbol table, so on the real
  file only the header and section-table checks are exercised; the symbol table's bounds are
  covered by the synthetic ELF's 10,000.
- **Pinned numbers that moved:** the two golden cargo argument strings for `client-ship` and
  `server-ship` in `euc_build` (`strip=true` to `strip=false`). No binary size or bench baseline
  is pinned for a shipping profile. New goldens: `euc_package/tests/golden/`
  (`synthetic.symbols.txt`, `synthetic.symbols.hex`, `release.json`).
- **A Windows crash report still has no frames** (PLAT-15), and macOS reports have no modules
  (PLAT-16), so only Linux crashes are named.
- **Only Linux binaries are published and stripped by the packer (review F1).** A shipping
  profile still strips at link time for every other target (`BuildProfile::strips_at_link`:
  the profile's target, or the host when it has none), so a macOS or Windows shipping binary
  carries no symbol table, as on main. `profiles.ron` is unchanged from the approved change.
  `Unsupported` in a manifest means "not published": the binary was stripped by the linker.
  Test: `a_shipping_build_for_another_target_strips_at_link_time`; with the plan back to
  `self.strip`, it fails.
- **A store pack is shipping for the symbols rule (review F2).** A Linux pack for any store but
  `Sideload` needs `--symbols` or `--no-symbols`, marked `--shipping` or not; dev and sideload
  packs stay as built. Test: `a_store_pack_needs_a_symbols_choice_without_shipping`; with the
  rule back to `req.shipping`, it fails.
- **The `LEAN` rows** for `euc_client` and `euc_telemetry` name `rustc-demangle` (review F4).
  The claim is about the Cargo graph: std carries its own demangler.
- **`.debug_gdb_scripts`** (follow-up, found by the dashboard run of plain `cargo test`): with
  debug info on, rustc emits it as an allocated section, which `--strip-all` keeps, so the
  stripped-binary check refused a debug build. The strip also passes
  `--remove-section=.debug_gdb_scripts`; `tests/symbols.rs` passes under the default test
  profile (debug info on) and with it off.
- **The strip's temp folder** is made fresh by each call (never reused) with mode 0700, so
  another local user cannot swap the stripped file before it is read back and signed (review
  N11). The review's other notes went to TELE-11 (no names in the crash reply, the table cache),
  PLAT-17 (shared libraries) and VER-13.

Mutations that each fail a test: the bias subtraction dropped, the store written under another
key, `<=` to `<` in the search, the `- 1` dropped, the size check dropped, `strip: true` in a
shipping profile, the stripped-binary check dropped.

Still open:

- Person check (delegated, Decision Maker, 2026-11-22): `engine/ci/profiles.ron` (protected) changes `strip` for the two shipping
  profiles: met, `reviews/done-sweep/batch7-ruling-a.md` sign-off table (R2 of reviews/tele06-plan-review.md).
- Person check (delegated, Decision Maker, 2026-11-22): the new goldens and the `rustc-demangle` and `llvm-tools` licence lines
  (R10 and R11): met, `reviews/done-sweep/batch7-ruling-a.md` sign-off table.
- The PR review's sign-offs (both toolchain files, `profiles.ron` and `profile.rs` with F1,
  `rustc-demangle`, the goldens) are recorded in reviews/tele06-pr427-review.md.
- Carried from PLAT-02 (provisional dependency), now owned by PLAT-21 (`reviews/done-sweep/batch23-ruling-a.md` Part 2): its two Person checks, the Windows run of
  `cargo test -p euc_platform --test crash`, and the review of the signal path in
  `euc_platform/src/crash.rs`. This WP adds nothing between the handler's entry and the
  re-raise: the modules are gathered at install. (PLAT-21 is done: the Windows run met 2026-12-03 and the exception-path review met, batch38-ruling-b R8.)

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch7-ruling-a.md` A2, cleared by `reviews/done-sweep/batch23-ruling-a.md` Part 2 (PLAT-02 and PKG-03 are done; its files are unchanged since the A2 read), with its two Person checks met (delegated) and PLAT-02's carried checks pointed at PLAT-21; record `reviews/done-sweep/TELE-06.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### TELE-07 Alerts and regression tasks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | TELE-04, TELE-11 | todo |

**Scope.** Alert rules over crash-free rate, perf and net metrics; one `RegressionTask` per open
breach, filed on the task board through agent orchestration's data contract.

**Spec.** Task slicing step 9.

### TELE-08 Experiments and heatmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | TELE-11 | todo |

**Scope.** Experiments on the rollout hash (property test on bucket stability), heatmap aggregation
with raw positions deleted after the window.

**Spec.** Task slicing steps 7 and 8.

### TELE-09 Compressed batches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | TELE-03, IO-05 | done |

**Goal.** Event batches reach ingest as zstd-compressed JSON through `euc_compress`, as the
module spec's upload format says ("Batch body: zstd-compressed"); plain JSON stays the fallback.
Crash uploads are unchanged.

**Scope.**
1. Wire: a compressed batch is one zstd frame of exactly the JSON body `encode_batch` makes, posted
   to `EVENTS_PATH` as `application/eucalyptus-telemetry+zstd`; a plain batch stays
   `application/eucalyptus-telemetry+json`. The frame states its content size; no checksum, no
   dictionary. The level is `BATCH_ZSTD_LEVEL = 3`, the sender's choice (ingest decodes any level),
   not a setting.
2. `euc_compress::zstd_frame_content_size(src)`: the size one frame's header states, so ingest
   refuses an oversize body before allocating. No zstd type crosses the API.
3. `Uploader` compresses each batch as it sends it; the spool keeps JSON and a spooled batch is
   compressed on send. A 415 to a compressed batch resends that batch as JSON at once and keeps
   that uploader on JSON (`UploadReport::json_fallback`) for `JSON_FALLBACK_RETRY_S` (an hour of
   flush time), then tries zstd again. `bytes_sent` counts the bytes on the
   wire.
4. `IngestServer` accepts both types on `EVENTS_PATH`: a batch whose `Content-Length` is over
   `MAX_BATCH_BYTES` is 413 before its body is read; a zstd body stating more than
   `MAX_BATCH_BYTES` is 413 from its header, a malformed frame, trailing bytes or a wrong stated
   size is 400, and any other content type is 415.
5. `euc_compress` is a plain dependency, with no feature: every client already links it through
   `euc_io`, and a target that cannot build libzstd is handled inside `euc_compress` (IO-05). New
   edge `euc_telemetry` (L5) to `euc_compress` (L0), downward; no new third-party crate.

Not here: trained dictionaries (they need a dictionary id in the protocol), compressing crash
uploads (with minidumps), `Content-Encoding` negotiation (the content type carries the encoding).

**Tests.** `compressed_batch_round_trip`, `the_largest_batch_round_trips` (a 256 KiB batch),
`uploader_falls_back_to_json_on_415` (and the retry after `JSON_FALLBACK_RETRY_S`),
`spooled_batches_stay_json_and_are_compressed_on_send`, `ingest_refuses_bad_frames` (oversize
stated size 413; truncated, trailing, flipped bytes and JSON labelled zstd 400; an unknown type
415), `ingest_refuses_an_oversized_batch_before_its_body` (an oversize `Content-Length` 413
unread), and `frame_content_size_reads_the_header` in `euc_compress` (skippable and unsized
frames refused).

**Done when.** `cargo test -p euc_telemetry`;
`cargo test -p euc_compress`; `cargo run -p xtask -- ci`.

**Review.** Ingest never allocates more than `MAX_BATCH_BYTES` for a compressed body; JSON is
still accepted.

**Built.** As scoped. `compress_zstd` pledges the source size, so libzstd sizes the window to the
input and writes a single-segment frame for any batch up to the 256 KiB cap at every allowed level.
Such a frame decodes into its stated size and names no window, so `euc_compress`'s 128 KiB window
limit, which applies only to frames that name a window, never forces a batch to JSON: the draft's
128 KiB cut-off was dropped. `frame_content_size_reads_the_header` pins this at 300,000 bytes. 300 session starts (about 33 KB of JSON) go as roughly a
tenth of that.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TELE-09 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TELE-10 Consent and region checks at ingest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TELE-03, TELE-09 | done |

**Goal.** Ingest stores nothing above the consent a request declares and keeps each residency
region's data in that region, under a per-region policy document a person writes and signs.

**Read first.** The module spec's "Ingest and privacy", "Region policy" and batch body bullet;
`reviews/tele10-expansion.md` with `reviews/tele10-expansion-review.md` (R1 to R13), which amends
it; `ingest.rs`, `upload.rs`, `sink.rs`.

**Scope.**
1. Wire: `Euc-Telemetry-Consent` (the level in force) and `Euc-Telemetry-Region` (the account's
   residency region, never a match's fleet region, absent before login) on batches and crash
   uploads. A missing or unknown consent is `none`; a missing region is the home region; an
   invalid region or a repeated header is 400; an unserved region is 421. A header that cannot be
   written as it is fails the request.
2. Ingest: path, region and headers, batch cap, then the body is read before any other refusal;
   events above the declared consent dropped and counted (200); a crash without crash consent
   403; data kept per region, defaulted requests counted; `expire` by each region's retention.
3. `RegionPolicies`: game, and per region the two retentions, `approved_by`, `approved_on` and
   `document`, all required; `IngestConfig` names the game, the regions served and the home
   region. No policy values ship; `RegionPolicies::loopback_test()` is for the loopback ingest.
4. Client: `set_account` refuses an invalid region and pauses uploads; spool files of both kinds
   keep their region; on a region change the ring is held in memory under the old region and sent
   first; `UploadReport::refused` from ingest's reply.

Not here: crash reports without consent (TELE-14); the account's consent and region checked by
the service (TELE-11, TELE-13); the residency region from online services.

**Tests.** `tests/ingest_policy.rs`: `ingest_drops_events_beyond_the_declared_consent`,
`ingest_routes_by_region_and_refuses_unserved_regions`,
`a_large_upload_to_an_unserved_region_receives_the_421`,
`unserved_region_does_not_trigger_the_json_fallback`, `bad_headers_are_refused`,
`crash_needs_crash_consent`, `requests_declare_consent_and_region`,
`invalid_region_pauses_uploads`, `a_spooled_batch_keeps_its_region`,
`a_spooled_crash_keeps_its_region`, `legacy_spool_names_still_send`,
`region_change_without_a_spool_loses_nothing`,
`held_events_survive_a_failed_flush_without_a_spool`, `an_interrupted_spool_write_is_cleaned_up`,
`a_correct_client_is_never_refused`,
`expire_keeps_each_region_to_its_retention`, `crash_free_counts_every_region`,
`policy_document_refusals`; the end-to-end tests assert nothing is refused.

**Done when.** `cargo test -p euc_telemetry`; `cargo run -p xtask -- ci`.

**Review.** Nothing above the declared consent is stored; no event crosses regions; no shipped
default holds policy values.

**Built.** As scoped. Ingest reads a body within its cap before
answering 421 or 403, so a large upload to an unserved region gets the 421 rather than a reset;
past the cap the region is still answered first. At crash consent, spooled event batches keep
their crash events (rewritten in place) instead of being deleted, so a region change or an outage
at that level loses no crash event. Expansion and reviews: `reviews/tele10-expansion.md`,
`reviews/tele10-expansion-review.md`, `reviews/tele10-pr300-review.md`.

Still open:
- Carried to TELE-11 (delegated review, Decision Maker, 2026-11-20): the Region policy section and the `RegionPolicies` fields are enough for the
  policies the person will sign (module spec, Human review required: "region crash policy").
- The account's residency region from online services (an interface request in the module spec):
  filed as ONLN-13.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B4, with the Region policy Person check carried to TELE-11; record `reviews/done-sweep/TELE-10.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TELE-11 Ingest service

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XL | TELE-10 | todo |

**Scope.** `euc_telemetry_svc`: the ingest service with regional residency, monitoring 60 Hz at 150
players and 128 Hz for small modes. It applies the ceiling rule in Ingest and privacy; partitions
the store by game and then region; runs `expire` on a schedule; gives clients an endpoint per
residency region; moves the local ingest out of shipping builds. The reply to a crash upload
carries no symbol names; symbolicated frames stay server side, so the service is not an oracle
for a stripped build's function names (TELE-06 PR review, F5). It caches decoded symbol
tables, so an upload that names one build id many times decodes its table once (N1). From the
same review: an `unasked` minimal upload with modules and rebased frames is accepted over HTTP,
and one with an unlisted module index gets 400, each with a test (N3); a return address equal to
a module's `start + size` is rebased too, so no in-module absolute address leaves the device
(N6); and the 400 for more than 64 modules says so (N7). It also prunes the symbol store (TELE-06 keeps every published build; the spec's 90 days is this WP's prune). When ingest knows an account's residency region (from online services, through TELE-13), a request from that account with no region is answered 421 like one that names another region, so a client that never set the region, or an accounts service too old to send it, cannot store post-login data in the home region (reviews/onln13-expansion-review.md). From the TELE-09 review (`reviews/tele09-expansion-review.md`, non-blocking notes 3 and 5 and the recheck): cap the request head's size, keep one zstd decoder per worker, and keep matching `Content-Type` exactly.

**Spec.** [Evolution path](../../modules/build-ops/telemetry-liveops.md#evolution-path) v2.

Still open:
- Person check: TELE-10: the Region policy section and the `RegionPolicies` fields are enough for the policies the person will sign (module spec, Human review required: "region crash policy").

### TELE-12 v3 at flagship scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | TELE-11 | todo |

**Scope.** The same pipeline at flagship concurrency, season-long heatmap retention.

**Spec.** [Evolution path](../../modules/build-ops/telemetry-liveops.md#evolution-path) v3.

### TELE-13 Telemetry account id

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ONLN-02 | done |

**Scope.** Telemetry stops keying on an account id. The account service issues a random
per-account telemetry id at login (a new `LoginResponse` field in ONLN-02's protos) and destroys
it when the account is deleted, so deletion cuts telemetry off from the ledger and anti-cheat
cases. `euc_telemetry::AccountId` is renamed to say what it is (for example
`TelemetryAccount(u64)`) and is set only from that id, never from `euc_online::AccountId`.
Rollout and experiment buckets stay stable, since the id lives as long as the account. Ingest maps
it to consent on the service side. Amend the module spec's "Ingest and privacy" sentence "Account
id is the join key to online services" to match.

**Spec.** `reviews/onln01-pr282-review.md` (ruling 2, follow-up F1) on the project mount; the
online services spec's Resolution note on `AccountId`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_telemetry -p euc_online`; `cargo run -p xtask -- ci`.

**Built.** The `LoginResponse::telemetry_id` field and the services' issue and destroy were
already in (ONLN-02, ONLN-13); `OnlineClient::telemetry_id` exposes it. `euc_telemetry::AccountId`
is renamed `TelemetryAccount(u64)`, documented as set only from that id; `AccountId` stays as a
deprecated alias so a game's code keeps building. Events, `rollout_bucket` and experiment variants
key on it. The spec's "Ingest and privacy" sentence now says events carry the telemetry id, not
the online account id. Ingest's consent lookup by it is TELE-11's.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A5, with the Done when line added; record `reviews/done-sweep/TELE-13.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### TELE-14 Crash reports without consent where a region allows it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | TELE-10, TELE-15 | done |

**Goal.** A minimal crash report may go before the player chooses, only where the game's signed
region policy and its signed config both allow it, and never after the player chose Nothing.
Rules and tests: reviews/tele14-expansion-review.md.

**Read first.** That review; the player-settings spec; `docs/game-engine/settings.md`;
`euc_settings` `document.rs` and `store.rs`; `config.rs`; TELE-15.

**Scope.** A per-region switch in the region policy, `crashes_without_consent`, off unless an entry
signed by a person turns it on, under which ingest accepts a crash upload declared `unasked` (the
player has not chosen yet), and the client half that uses it. The client gets the policy signed
(through remote config or the same signing key), tells "not asked" from "chose Nothing", never
sends anything after the player chose Nothing (an objection), and shows the consent copy the
person writes. Batches stay under declared consent; the switch covers crash uploads only. The
person decides the legal basis, the regions and the copy; the engine names no legal basis in code.
In `euc_settings` (RC1): `telemetry.consent` keeps the default `none` and gains the option
`unasked` with `offered: false` and the setting field `first_launch: "unasked"`; the first-launch
write, the menu showing the option only while it is current, and `PlayerSettings::set`,
`settings_set` and the game-value loader refusing an `offered: false` value; `xtask
check-settings` checks both fields.

**Tests.** `euc_telemetry` `tests/unasked_crash.rs`:
`an_unasked_crash_is_stored_only_where_the_region_allows_it`,
`a_crash_declared_none_is_refused_even_where_the_region_allows_unasked`,
`a_tele10_ingest_refuses_unasked_with_403`, `unasked_allows_no_events`,
`a_policy_document_without_the_switch_reads_as_off`, `an_unasked_crash_is_minimal`,
`an_unasked_client_sends_crashes_only_with_a_signed_region_list`,
`unasked_without_the_switch_puts_nothing_on_the_wire`,
`before_login_an_unasked_client_sends_nothing`,
`objection_purges_unasked_crashes_and_in_flight_failures`,
`choosing_nothing_deletes_unasked_crash_files_and_sends_nothing_after`,
`a_spooled_unasked_crash_goes_with_the_consent_chosen_later`,
`a_document_with_an_invalid_region_in_the_list_is_refused`,
`garbled_consent_reads_as_an_objection`, `an_unasked_spool_file_always_names_a_region`.
`euc_settings` `tests/consent_first_launch.rs`: `first_launch_writes_unasked_once`,
`a_lost_or_reset_consent_reads_as_none`, `unasked_is_never_offered`; and
`settings_set_refuses_a_value_that_is_not_offered` (with `tools`); `euc_reflect`
`a_saved_value_that_is_not_offered_is_not_loaded`. Every TELE-10 and TELE-15 test
is unchanged except the policy refusal that named this field, which now names another unknown one.

**Done when.** `cargo test -p euc_telemetry -p euc_settings -p euc_client`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Nothing is sent at `none`, ever; a lost, reset, legacy or roamed value reads as `none`;
an unasked crash holds only build, GPU, frames and spans; ingest refuses without a named region and
a signed switch.

**Spec.** What to build 3; invariant 2; Region policy; reviews/tele10-expansion-review.md (R6).

**Built.** `Consent::Unasked` is the first variant, and every gate uses `Consent`'s methods
(`allows_unasked_crash` and `keeps_unasked_crashes` are new; `allows_crashes` no longer compares
levels). `euc_reflect`'s settings format gains `Setting::first_launch`, `Choice::offered` and
`Setting::settable`, with the catalogue and saved-value checks; `euc_settings` writes the
first-launch value, lists an option that is not offered only while it is current, and refuses or
drops it on every write, import and export path; `files::load_values`, the game-value loader,
reports it and leaves it out. `RemoteConfig::crashes_without_consent` (a
document with an invalid region in it is refused whole) and `ConfigCache::crashes_without_consent`
carry the signed list; `TelemetryClient::unasked_crash_allowed` and `consent_prompt_needed` are
new. At `unasked`, `tick` fetches config only while a crash waits and a region is known, and
`flush` sends only spooled unasked crashes and only while allowed. `upload_crash_reports` sends
`CrashUpload::minimal` through `Uploader::upload_unasked_crash`, which spools a failure as
`SpoolKind::UnaskedCrash` only if consent read again still keeps it. TELE-15's rule removes those
files at `none` and sends them under the chosen header later. `RegionPolicy::crashes_without_consent`,
`StoredCrash::unasked` and `RegionStore::unasked_crashes` are the ingest side, with
`CrashUpload::is_minimal` checked again there. The `telemetry.consent` and `telemetry.upload` help
text is the review's RC7 wording.

Still open:
- Each game: its region policy entries, the legal basis for any switch it turns on, and its consent screen and privacy notice, signed in its own repository (not an engine check). The engine's person-only checks for this WP were ruled under Ollie's delegation in reviews/tele14-expansion-review.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A6; record `reviews/done-sweep/TELE-14.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### TELE-15 Purge the spool on consent withdrawal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | TELE-10 | done |

**Goal.** Lowering consent removes at once what the spool holds that the new level does not cover,
so nothing spooled before a withdrawal is sent after the player consents again. Rules and tests:
reviews/tele15-expansion-review.md.

**Read first.** That review; `upload.rs` (`forget`, `Uploader::set_consent`,
`flush`, `spool_body`, `upload_crash`); `lib.rs` (`set_consent`, `set_uploader`, `tick`,
`upload_crash_reports`); reviews/tele14-expansion-review.md RC2 and RC5.

**Scope.** Today `Spool::forget` runs only inside `Uploader::flush`, and `TelemetryClient::tick`
skips the flush at consent `none`, so a file spooled before the withdrawal survives it and is sent
after re-consent. `TelemetryClient::set_consent` (and the remote kill switch) also applies the
uploader's spool rule at once: crash files need crash consent, event files are kept whole at
`full`, filtered to their crash events at `crashes`, removed at `none`. The module spec's "lowering
consent deletes what the new level does not cover" then holds for the spool too. Pre-existing,
found in the TELE-10 review (`reviews/tele10-pr300-review.md`, note 3).

**Tests.** `tests/consent_purge.rs`: `withdrawing_consent_purges_the_spool_at_once` (and ingest's
region store is empty after re-consent), `lowering_to_crashes_keeps_only_crash_events_in_the_spool`,
`the_kill_switch_purges_the_spool`, `a_failure_after_withdrawal_is_not_spooled`,
`attaching_an_uploader_purges_an_old_spool`, `a_quick_full_crashes_full_sends_no_old_perf_events`,
`unchanged_consent_does_not_touch_the_spool`, `withdrawing_removes_tmp_files`,
`a_flush_stops_when_consent_drops_mid_flush`,
`a_crash_not_kept_after_withdrawal_keeps_its_local_report`,
`no_json_resend_after_a_withdrawal_during_a_415`.

**Done when.** `cargo test -p euc_telemetry`; `cargo run -p xtask -- ci`.

**Review.** Nothing in the ring, held events or spool from before a withdrawal is sent after
re-consent; nothing is sent after `set_consent` returns beyond the one request already on the wire.

**Built.** `TelemetryClient` keeps the consent it last applied and runs the purge only when the
level changes, and on `set_uploader`; the kill switch calls `set_consent`. The rule lives in one
function in `upload.rs`, written with `Consent`'s methods (`allows_every_class`,
`allows_no_class` and `allows_nothing` are new), and removes `*.tmp` files on every run and on
`Spool::open`. `Uploader::attach` gives the uploader the client's sink, whose consent `flush`,
`spool_body` and `upload_crash` read again before each request and write. `upload_crash` returns
`NoConsent` when consent dropped before it could spool, and `Io` when the spool write failed, so
`upload_crash_reports` removes a local report only after a send or a confirmed spool write. A JSON resend after a 415 reads consent again first. `Spool::forget`, a coarser second copy of the rule that nothing called, is removed.

Still open: none for the engine. The person-only review of this consent change was ruled under
Ollie's delegation in reviews/tele15-expansion-review.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B4 (sample, passed); record `reviews/done-sweep/TELE-15.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### TELE-16 Event schema evolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | TELE-04 | todo |

**Scope.** A rule for changing an event after it has shipped. Ingest refuses an event whose prop
count differs from its own registry, so a client built before an append and one built after cannot
share an ingest. Either versioned names (`net.stats.v2`) or ingest tolerance for known trailing
props, with rules for data already stored. Until this is done no `net.*` or `online.*` event
changes again (reviews/tele04-plan-review.md, R13).

**Spec.** Module spec, "Network and session events". A person reviews the stored-data rules.

### TELE-17 Wire the network reporters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TELE-04 | done |

**Scope.** TELE-04 built the reporters and nothing in the engine calls them. Wire them in:

- **`euc_client` online errors.** `euc_client` already holds a `TelemetryClient`, and `roaming.rs`
  sees every `OnlineError` of its calls. Route those through `report_online_error`.
- **A networked client and server.** The `euc_gameplay_net` host, or whichever engine crate first
  runs a networked client loop or a dedicated server with telemetry, calls `NetReporter` and
  `ServerNetReporter`. Include the test TELE-04's R4 left for this WP: the server's
  `TelemetryClient` session id is random per process run and is never the online session id.
- **Docs.** `docs/games.md` gets a short "what a game wires" note for a game that owns its
  endpoint.
- **Two points left from TELE-04's review** (reviews/tele04-pr414-review.md, optional items):
  the reporters read consent through `Consent`'s methods, not a comparison of levels; and
  `net.server` below five connections either zeroes its loss and byte figures as it does its
  round-trip percentiles, or the spec says why it does not.

No new event and no change to a shipped one (TELE-16). The async-runtime and layering rules hold:
`euc_telemetry`'s `net` feature stays off by default.

**Spec.** Module spec, "Network and session events" (reviews/tele04-pr414-review.md, C4).

**Built (review).** `ProfileRoaming` remembers the last online call it made, and `step_reported` (or `report_error` after `step`) sends a failed call as `online.error` through the client's `TelemetryClient` (`report_online_error`); a refused write after a conflict reports as `PutProfileBytes` with `Aborted`, and roaming off or a settings error sends nothing. A dedicated server's telemetry session is `SessionId::for_this_run()`: random per process run, made once, and never taken from the online session. The reporters gate on `Consent::allows(EventClass::Session | Perf)`, not a level comparison, and `net.server` below five connections zeroes `loss_pct` and its byte sums as it does its percentiles (module spec updated). The networked client and server host is not wired in the engine: no engine crate runs a networked client loop or a dedicated server with telemetry, and `euc_gameplay_net` (L4) cannot depend on `euc_telemetry` (L5), so the host that owns both, a game today, calls `NetReporter` and `ServerNetReporter`; `docs/games.md` ("Network telemetry") says what it wires. The `net` feature stays off by default and no async runtime is added. Tests: `tests/net_events.rs::a_servers_session_is_its_runs_and_never_the_online_session` and the floor and bots tests extended for loss and bytes; `euc_client` `tests/roaming.rs::reported::a_failed_write_is_reported_as_online_error` and `a_start_that_fails_is_reported_and_roaming_off_is_not`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #13, with #700 retro-reviewed (`reviews/done-sweep/retro-700.md`, clear); record `reviews/done-sweep/TELE-17.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### TELE-18 Platform minidumps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TELE-06, PLAT-15 | todo |

**Scope.** `CrashUpload` carries a platform minidump where the platform crash handler makes one,
and ingest reads it. PLAT-02's handler makes none today, so this starts with the handler
(reviews/tele06-plan-review.md, question 6).

**Spec.** Task slicing step 10. A person reviews what a minidump may contain before it leaves a
device.

### TELE-19 Symbols for Windows and macOS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TELE-06, PLAT-15, PLAT-16 | todo |

**Scope.** The publish step reads PE with PDB and Mach-O with dSYM, and a shipping pack for those
targets is refused without symbols as an ELF one is. Until then their manifests record that
symbols are not supported for the target. The expected reader is `object`, pinned with minimal
features, replacing the one shared ELF module; a person records the licence check.

Notes from the TELE-06 PR review (reviews/tele06-pr427-review.md) for whoever extends the ELF
reader or the store readers here:
- N2: add about 100 real-executable mutations that overwrite section-header and `.symtab` words
  and call `functions()`; today the real file's property test touches only the ELF header.
- N4: test `symbols_policy` and the server-image command's publish step: neither flag is
  refused, and `--debuginfo` without `--symbols` is refused.
- N5: one stored-table size cap in `euc_diagnostics::symbols`, used by both store readers.

**Spec.** Task slicing step 10.

### TELE-20 File and line in symbolicated crashes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TELE-06 | done |

**Goal.** A symbolicated frame names a file and a line as well as a function:
`name+0x1a at crates/game/src/combat.rs:212`. The shipping profiles keep line tables, the
packer's stored `debuginfo` file holds them, and ingest and the library read them from there.
The shipped binary is unchanged: the packer still strips every `.debug_*` section, and every
source path a binary or its debug info holds is one of the fixed names PKG-15 remaps the
build machine's folders to, so no build machine's folder reaches a device or a report.

**Read first.** This spec's TELE-06 (Scope, Built) and the module spec's TELE-06 paragraph;
`euc_diagnostics/src/symbols.rs` (`SymbolTable::resolve`, `symbolicate`, the store paths);
`euc_telemetry/src/crash.rs` (`SymbolIndex`); `euc_package/src/symbols.rs` (`publish_symbols`
with `debuginfo`, `prepare_executable`, `symbolicate_report`); `engine/ci/profiles.ron` and
`euc_build/src/profile.rs` (`BuildProfile::plan`, `BuildPaths`, PKG-15's remap); the packaging
build spec's PKG-15; `xtask/src/server.rs` (`LEAN`); `engine/deny.toml`; `docs/games.md`.

**Change.**
- `engine/ci/profiles.ron`: `client-ship` and `server-ship` take `debug: LineTables`
  (`-C debuginfo=line-tables-only`). Not `Full`: line tables are what a file and a line need,
  and full debug info would add types and variables to a store that keeps every build.
- `euc_diagnostics`: a new module `debuginfo.rs` behind a new feature `debuginfo` (off by
  default; it adds `gimli` with only its `read` feature, which has no dependencies): an ELF
  section reader just large enough to find the build-id note and the `.debug_line`,
  `.debug_line_str` and `.debug_str` sections, and a line lookup over every DWARF line program
  in `.debug_line` (versions 2 to 5). `symbols.rs` (always built, no new dependency):
  `SourceLocation`, the path shortening for display, and `symbolicate_located`, which
  `symbolicate` now calls with no locations.
- `euc_telemetry`: a feature `debuginfo` (off by default) that turns on diagnostics' and makes
  `SymbolIndex` read `buildid/<id>/debuginfo` from its store beside the table.
- `engine/Cargo.toml`: `gimli = { version = "0.34", default-features = false, features =
  ["read"] }` in `[workspace.dependencies]` (MIT OR Apache-2.0).
- `xtask/src/server.rs`: `gimli` joins the `euc_client` and `euc_telemetry` `LEAN` rows.
- `engine/ci/pre-merge.ron`: clippy and test steps for `euc_telemetry --features debuginfo`,
  since no workspace crate turns it on.
- `docs/games.md`: what a game's shipping build needs (the profile, the remap, `--debuginfo`).
- `euc_package`: nothing. Its hooks are listed under Still open.

**API.**

```rust
// euc_diagnostics::symbols (always built)
/// Where a frame's code came from: a source file and a 1-based line.
pub struct SourceLocation { pub file: String, pub line: u32 }
impl fmt::Display for SourceLocation {} // "<display_source_path(file)>:<line>"
/// A remapped path as a report shows it: the workspace's `/build/` and a Cargo source's
/// `/cargo/registry/src/<index>/` or `/cargo/git/checkouts/<repo>/<rev>/` are dropped, so a
/// workspace file reads `crates/x/src/lib.rs` and a dependency's `serde-1.0.219/src/de.rs`.
/// Every other path (`/rustc/<commit>/library/...`, a relative path) is shown as it is.
pub fn display_source_path(path: &str) -> &str;
/// `symbolicate`, with `location_of(module, offset)` giving a return address's source
/// location: a named frame becomes `name+0x<distance> at <file>:<line>`. A frame with a
/// location and no name stays as it was: a line without its function is not shown.
pub fn symbolicate_located<'t>(
    frames: &[String],
    table_of: impl Fn(usize) -> Option<&'t SymbolTable>,
    location_of: impl Fn(usize, u64) -> Option<SourceLocation>,
) -> (Vec<String>, usize);

// euc_diagnostics::debuginfo (feature "debuginfo")
pub enum DebugInfoError { NotElf(&'static str), NoBuildId, WrongModule, NoLineTables,
    Compressed, BadDwarf(String) }
/// A binary's line tables, read from an unstripped ELF file (the store's `debuginfo`).
pub struct LineTables<'a> { /* the sections, borrowed */ }
impl<'a> LineTables<'a> {
    /// Checks the file's GNU build-id is `module`; refuses compressed debug sections.
    pub fn parse(elf: &'a [u8], module: &ModuleId) -> Result<Self, DebugInfoError>;
    /// The location of the code at each `offset` (from the link base, as a symbol table's),
    /// in one pass over every line program; `None` where no sequence covers it.
    pub fn locate(&self, offsets: &[u64]) -> Result<Vec<Option<SourceLocation>>, DebugInfoError>;
    /// A return address's location: the code at `offset - 1`.
    pub fn locate_return_addresses(&self, offsets: &[u64])
        -> Result<Vec<Option<SourceLocation>>, DebugInfoError>;
}
```

**Steps.**
1. The profile change, and the size and build-time cost of it measured on this machine for
   `client-ship` (`euc_client`) and `server-ship` (`euc_gameplay`): clean build time, the
   unstripped and the `llvm-objcopy --strip-all` sizes, with and without line tables. The
   numbers go in the Built paragraph. Check the stripped binary is the same size, and that
   PKG-15's path check passes on the unstripped binary with line tables (C code's debug info
   included).
2. `display_source_path`, `SourceLocation` and `symbolicate_located` in `symbols.rs`;
   `symbolicate` calls it with no locations, so every caller is unchanged.
3. `debuginfo.rs`: the ELF reader (ELF64 and ELF32, either byte order; every offset and size
   checked, no panic on any bytes), the build-id check, the walk over the line programs one
   header after the next (no `.debug_info` needed: a file whose directory is entry 0, or
   relative, is relative to the compilation directory, which a remapped build makes the
   workspace, so it is shown as relative), and the row search: inside a sequence, the row
   with the greatest address not above the offset, with the end of the sequence excluded.
4. `SymbolIndex` under `euc_telemetry/debuginfo`: for a module whose store has a
   `debuginfo` file (at most `MAX_DEBUGINFO_BYTES`, 2 GiB), the frames of that module are
   located in one pass; a file that is missing, too large, of another module or malformed
   gives names without lines, as today.
5. `LEAN` rows, deny, pre-merge steps, docs, the module spec and `progress.md`.

**Tests.**
- `euc_diagnostics/src/symbols.rs` unit tests: `display_source_path` for the workspace,
  registry, git, std and relative forms and a path that only starts like one
  (`/buildings/x.rs`); `symbolicate_located` writes ` at <file>:<line>` after a name, leaves an
  unnamed frame alone and counts as before.
- `euc_diagnostics/tests/debuginfo.rs` (feature `debuginfo`): a fixture program compiled at test
  time by the toolchain's `rustc` (`-C opt-level=2 -C debuginfo=line-tables-only`, the
  remap PKG-15's plan gives, a build-id) prints the offset of an `#[inline(never)]` function
  and of a return address inside it; the lookup names `src/fixture.rs` and the lines of that
  function, the same twice; the debug sections hold no part of the temp folder's path; a
  copy stripped with `llvm-objcopy --strip-all` has no line tables (`NoLineTables`); a
  different module id is `WrongModule`; a compressed copy
  (`llvm-objcopy --compress-debug-sections`) is `Compressed`. A seeded property test of
  10,000 truncations, byte flips and header overwrites of the fixture and of a minimal
  synthetic ELF: never a panic. A synthetic ELF built byte by byte with a DWARF 4 and a
  DWARF 5 line program reads back its rows exactly (the end of a sequence excluded, an offset
  before the first row and after the last `None`).
- `euc_telemetry/tests/debuginfo.rs` (feature `debuginfo`): a store holding the fixture's
  table and `debuginfo` symbolicates an upload to `name+0x.. at src/fixture.rs:<line>`
  through `SymbolIndex::from_store` and through the loopback ingest; the same store without
  `debuginfo`, with a truncated one, or with one of another id, gives names without lines.
- `euc_build`: the plan goldens of `client-ship` and `server-ship` read
  `debug="line-tables-only"`.
- Mutations that must each fail a test: the `- 1` dropped, the sequence end included, the
  build-id check dropped, the directory join dropped, `/build/` not stripped.

**Settings.** None. Whether lines are read is the presence of the stored `debuginfo` file,
and the size cap is a constant like the table's.

**Done when.** `cargo test -p euc_diagnostics --features debuginfo`, `cargo test -p
euc_telemetry --features debuginfo`, `cargo test -p euc_build`, `cargo run -p xtask --
check-server` and `cargo run -p xtask -- ci` pass; `cargo deny check licenses` accepts
`gimli`.

**Review.** No shipping build links `gimli` (the `LEAN` rows; neither feature is default and no
workspace crate turns them on). The shipped, stripped binary gains nothing: no `.debug_*`
section survives the packer, which TELE-06 already checks. A path in a report is one of
PKG-15's fixed names or relative, never a folder of the build machine; the display only
shortens those names. Reading a store file never panics and never allocates more than the file.
A line shown always comes with its function's name, so a wrong file (another build) cannot
put a plausible line on a frame: the build-id is checked first.

**Spec.** Task slicing step 10; [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md)
(symbols); the build system's shipping profiles.

**Built.** As above. Provisional on: nothing (TELE-06 is done). The paths in the line
tables rely on PKG-15's remap, which is merged at `review` in P4m; it is not a dependency,
since a P4 package may not depend on a P4m one, and without it the paths would still be
refused by PKG-15's pack check rather than shipped.

Choices, each made here:
- **`line-tables-only`, not full debug info.** File and line need only `.debug_line`; full
  debug info would add types and variables to a store that keeps every build, for a debugger
  nobody attaches to a player's crash. Measured on this 4-core container with stand-in game
  binaries outside the workspace (a `main` calling `euc_client::run` with the empty scene, and
  one installing `GameplayPlugin` and stepping a kernel `App`), each a clean build with the
  profile's flags and PKG-15's remap:

  | Binary | Debug | Clean build | Unstripped | Stripped (`--strip-all`) |
  |---|---|---|---|---|
  | client (`client-ship`) | none | 281 s | 25.9 MB | 19.58 MB |
  | client (`client-ship`) | line tables | 320 s (+14%) | 99.2 MB | 18.99 MB (−3%) |
  | server (`server-ship`) | none | 98 s | 7.9 MB | 4.423 MB |
  | server (`server-ship`) | line tables | 136 s (+39%) | 23.5 MB | 4.420 MB (−0.1%) |

  Single runs on a shared container, so read the build times as ±10%. The unstripped file,
  which is what the store keeps with `--debuginfo`, is three to four times larger; the shipped binary is not larger (its code is not byte-identical to a build without
  debug info: `.text` came out 585 KB smaller, which LLVM does not promise either way). A
  build without line tables already carried std's, from the precompiled standard library.
  No build-machine folder is in any of the four unstripped binaries. The lookup, run on the
  stand-in client's 99 MB unstripped file, named functions' files under the remap's fixed
  names (`winit-0.30.13/src/platform_impl/linux/x11/event_processor.rs:367`, std's
  `/rustc/<commit>/library/std/src/sync/once_lock.rs:562`) in 77 ms in a release build.
- **The lookup reads the stored debuginfo file at ingest, not a line table the packer writes.**
  The packer is unchanged and the store layout is TELE-06's; the cost is reading the file per
  crash (one pass over `.debug_line`, 10.6 MB in the stand-in client). A compact line table
  published beside the symbol table is the cheaper production form; it is a packer change and
  is listed below.
- **`gimli` (`read` only), behind features.** The DWARF line program (versions 2 to 5, forms,
  `.debug_line_str`) is the part a hand-written reader gets wrong; `gimli` is the reader
  std's own backtraces use, MIT OR Apache-2.0, and its `read` feature has no dependencies. The
  ELF part is twelve fields and a note, written here with every offset checked, as TELE-06's
  reader is. Neither `euc_diagnostics/debuginfo` nor `euc_telemetry/debuginfo` is default or
  turned on by a workspace crate, so no game links either; `gimli` is in the client's and
  telemetry's `LEAN` rows.
- **No `.debug_info`.** Each line program is read on its own, one header after the next. A
  file whose directory is entry 0, or relative, is given relative: with PKG-15's remap the
  compilation directory is the workspace, so that is the workspace-relative path a panic
  shows. Nothing is joined to a folder the table does not name.
- **The remap is PKG-15's, unchanged.** Cargo's `trim-paths` is still unstable on 1.99
  (checked), and PKG-15 already remaps the home, rustup, Cargo, workspace and target folders
  for rustc and for C build scripts, which covers debug info as well as panic strings. What a
  report shows is shortened at display time instead (`display_source_path`, the forms
  `trim-paths` gives), so the binary keeps absolute fixed names a debugger can map. Games set
  the same remap: `docs/games.md` ("Shipping builds") says what their build needs, since Cargo
  profiles are not inherited from a dependency.
- **A line is shown only after a name.** A location without its function is dropped, so a
  frame never reads as a plausible line with nothing to check it against; the build-id is
  checked before any line is read.
- **The innermost source.** A line table names the code's own source, so code inlined from
  another function (std's included) reads as that function's file and line. Expanding
  inlined frames needs `.debug_info` and is listed below.

Tests: `euc_diagnostics/src/symbols.rs` (`source_paths_are_shown_as_cargo_trims_them`,
`a_location_follows_a_name_and_never_stands_alone`); `euc_diagnostics/tests/debuginfo.rs`
(`a_shipping_build_names_the_file_and_line_of_its_frames`,
`a_file_of_another_build_a_stripped_one_and_a_compressed_one_give_no_lines`,
`rows_read_back_exactly_on_dwarf_4_and_5_in_every_class_and_byte_order`,
`damaged_files_never_panic_the_reader`: 10,000 rounds on two synthetic files and 300 on the
fixture, whose every round walks its whole line table); `euc_telemetry/tests/debuginfo.rs`
(`ingest_names_file_and_line_when_the_store_has_the_debuginfo`, through `SymbolIndex` and the
loopback ingest, and `without_a_usable_debuginfo_file_a_frame_keeps_its_name_alone`); the
`euc_build` plan goldens and pre-merge step names.

Still open:
- Packer hooks, all three built by PKG-30 (review). Packer hook (`euc_package`, owned elsewhere): `euc-package symbolicate` turns on
  `euc_diagnostics/debuginfo` and calls `symbols::symbolicate_located` with
  `LineTables::locate_return_addresses` over the store's `debuginfo`, so the command line shows
  lines as ingest does.
- Packer hook: a shipping pack of an ELF target stores `debuginfo` by default (today only with
  `--debuginfo`), or publishes a compact line table beside the symbol table so ingest need not
  read the whole file.
- Packer hook: `euc-package`'s own `build_release` (a pack without `--binary`) runs `cargo build
  --release` without the shipping profile or PKG-15's remap; building through
  `euc_build::BuildProfile::plan` would give it the line tables and keep its pack check from
  refusing it.
- Inlined frames expanded into their callers (`DW_TAG_inlined_subroutine` from `.debug_info`,
  which line-tables-only keeps).
- Compressed debug sections (`SHF_COMPRESSED`, zlib or zstd) are refused, not read; the
  toolchain does not compress them today.
- Windows PDB and macOS dSYM: TELE-19.
- A cache of parsed line tables in a long-running ingest (TELE-11's production ingest).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-a.md` TELE-20; record `reviews/done-sweep/TELE-20.md`. Filed PKG-30 (the packer's three line-table hooks). `pre-merge.ron` and `profiles.ron` edits approved (qa-lead, delegated); `gimli` accepted.

### TELE-21 A batch refused with 400 or 413 is dropped, not spooled

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Scope.** Today a 400 or 413 to an uploaded batch is spooled and resent like a transient
failure, so a batch that can never succeed blocks the spool until `trim` drops it. Drop a batch
that gets a 400 or 413, count it in the uploader's stats, and keep spooling for 5xx and transport
errors. Test both paths against the local ingest. Off the P3b → P4 gate. Filed from non-blocking
note 2 of `reviews/tele09-expansion-review.md` by the done ruling
(`reviews/done-sweep/layer0-ruling.md` S4).

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (upload, the
spool), TELE-09.

**Built (review).** A batch the ingest refuses with 400 or 413 is dropped and counted in `UploadReport::rejected`, never held or spooled; send of held and spooled batches does the same, and a refused spool file is removed. Other failures are kept as before. Test: `tests/telemetry.rs::a_batch_ingest_refuses_is_dropped_not_spooled`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, clear in `reviews/p4m-b2-pr589-review.md` (S5 filed as TELE-22); record `reviews/done-sweep/TELE-21.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### TELE-22 A wrong 400 does not drain the spool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TELE-21 | done |

**Scope.** Since TELE-21 every batch an ingest refuses with 400 is deleted, the spool included.
A proxy or an ingest in the middle of a deploy that wrongly answers 400 would then drain the whole
spool for good. Stop sending spooled batches after the first refusal in a flush (the rest wait
for the next one), or cap how many refusals one flush acts on, and say which in the module spec.
Filed by the review of #589 (`reviews/p4m-b2-pr589-review.md` S5).

**Tests.** An ingest that answers 400 to every request removes at most the bound from a spool of
many batches in one flush; the rest are sent once it accepts again.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (upload, the
spool), TELE-21.

**Built.** Batch 7. One refusal a flush: when ingest refuses a batch (400 or 413), that
batch is dropped and counted as before (TELE-21), and nothing more is sent in that flush. Held
events, the rest of the spool and what the sink holds wait for the next flush (spooled, as after
a failure; kept in memory without a spool). The bound is one dropped batch a flush, whether the
refused batch was held, spooled or new. Test: `tests/telemetry.rs::a_wrong_400_does_not_drain_the_spool`:
a transport that answers 400 to everything, ten spooled batches and a new one; three flushes
each drop one, and once it accepts again the remaining eight go in one flush. TELE-21's test now
expects the good batch after a refusal to wait for the next flush. After the review of #714,
`tests/ingest_policy.rs` covers the other two paths: `a_wrong_400_drops_one_held_batch_a_flush`
(events held across a region change: one batch dropped a flush, the rest sent under their region
once ingest accepts) and `a_wrong_400_drops_one_sink_batch_a_flush` (an empty spool and three
batches in the sink: one dropped, two spooled, or kept in the ring without a spool). Each fails if
its branch goes on sending after the refusal. A refused held batch also comes off the held byte
count, so the held cap does not drop events early afterwards.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row TELE-22; record `reviews/done-sweep/TELE-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TELE-23 The engine's networked host calls the network reporters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TELE-17 | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` S4). TELE-17 wired the online-error reporter and gave the network reporters consent checks and a per-run session id, but no engine code calls `NetReporter` or `ServerNetReporter`: `euc_gameplay_net` (L4) cannot depend on `euc_telemetry` (L5), and no engine crate runs a networked client loop or a dedicated server with telemetry. When the engine's networked client loop or dedicated server host is built, it calls both reporters; until then a game's host does (`docs/games.md`, "Network telemetry").

**Tests.** A headless networked client and server run for N ticks with telemetry on and send `net.client` and `net.server` events with the expected fields; with consent off they send none.

**Spec.** Module spec, "Network and session events".

**Built (review).** No engine crate runs a networked client loop or a dedicated server yet, so
TELE-23 builds the piece every such host needs and files the host itself (ruling
`reviews/p4m-b14-plan-ruling.md`, Q1 and T1). With the `net` feature, `euc_telemetry::net` has
`ClientNetTelemetry` and `ServerNetTelemetry`, each stepped once a tick after the host's
`Endpoint::poll`: the client's follows its one connection and calls `NetReporter::connecting`,
`connected`, `sample` (at `telemetry.perf_hz`, with netcode's prediction counters when given) and
`disconnected` (through `From<DisconnectReason> for DisconnectCode`); the server's counts remote
connects and disconnects and calls `ServerNetReporter::report` with `server_links` and
`server_bots` every `SERVER_REPORT_S`. They emit only what the reporters emit, never a connection
id, an address or a token, and consent stays in the reporters. No setting, dependency or async
runtime is added. Tests (`tests/net_host.rs`, over transport's in-memory loopback, no
`euc_gameplay_net`): `a_headless_client_and_server_report_their_links`,
`without_consent_nothing_is_kept`, `with_upload_off_nothing_is_kept`. The host call is KERN-35's:
the engine's dedicated-server host on KERN-10's server loop and the client's networked loop, whose
acceptance includes owning both drivers. Review follow-up (`reviews/p4m-b14b-pr836-review.md` N3,
in TELE-23's scope while it is at `review`; `reviews/p4m-b15-plan-ruling.md`): a followed
connection that vanishes from the endpoint without a `disconnected` event is let go when
`endpoint.connection(id)` is `None`, so the next connection is found as a new life; that life
sends no `net.disconnect`, having no reason to give. No change to `euc_transport` or
`DisconnectReason`. Test `a_link_that_vanishes_without_an_event_is_let_go` (`tests/net_host.rs`,
over the loopback: the host drops the poll's events on the tick the server's kick arrives, and the
reconnect is reported as a second `net.connect`; it fails without the change).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 12, reviewed in `reviews/p4m-b14b-pr836-review.md` (APPROVE; N3 fixed in #839); C3: `cargo test -p euc_telemetry --features net --test net_host` passes 4 of 4 at 370b9143 (`ci-logs/sweep2/tele23-net-host-370b9143.log`); filing: BUILD-37 (F1); record `reviews/done-sweep/TELE-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### TELE-24 Consent by purpose

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | — | todo |

**Goal.** Filed by the KERN-40 ruling (`reviews/kern40-consent-ruling.md`, condition 6; Decision
Maker, delegated under Ollie's standing instruction). A design WP that **needs a person's decision**
("Human review required" in the module spec): it builds nothing until a person rules, and the
ruling must come before the first public build that collects telemetry (P6 at the latest).
`Consent` is a ladder (`Unasked`, `None`, `Crashes`, `Full`), and `Full` bundles three purposes:
operational performance (Perf, which carries no account), product and session analytics (Session,
including `session.start` and `session.end` with the account's telemetry pseudonym,
`settings.applied` and `online.*`), and each game's own Gameplay and Economy events. GDPR-style
consent must be specific and granular, and a game cannot split purposes without forking
`euc_telemetry`, so the question is the engine's. The likely split is the opposite of "Session
allowed, Perf not": Session is the account-linked class, and Perf the anonymous one.

**Scope.** A design, for a person to rule on:
- whether `Consent` stays a ladder or becomes a set of purposes, and which event classes go with
  which purpose;
- how the `Euc-Telemetry-Consent` header, ingest's "lower of the two" ceiling and TELE-15's purge
  rule extend to a set;
- migration that widens nothing: an existing `full` keeps exactly the purposes it covered, and any
  purpose added later starts off;
- how games' Gameplay and Economy events take part;
- age and parental consent;
- which platform disclosures (Apple's privacy labels, Google Play's Data safety, console rules,
  which the platform-port WPs check) each purpose maps to;
- the ruling's F2: `NetReporter::connected` and `disconnected` record `connecting_s` and
  `connected_s` before the consent check, so a player who raises consent from `Crashes` to `Full`
  during a connection gets a `net.disconnect` whose `seconds` (and a `handshake_ms`) spans time
  before consent, with no `net.connect` before it. Perf windows never cover time before consent;
  Session events do not follow that rule. A person decides whether they should.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (consent, "Risks
and open questions"); KERN-40.

### TELE-25 The `full` consent option names everything it allows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Filed by the KERN-40 ruling (`reviews/kern40-consent-ruling.md` F1, condition 7). The
`full` option of `telemetry.consent` is named "Crash reports and performance"
(`telemetry-liveops.settings.ron`), but it also allows Session (account-linked), Gameplay and
Economy events, and its help (RC7 in `reviews/tele14-expansion-review.md`) says "performance and
session data" and leaves out the game's own events. Consent has to be informed, so the name and
help must say everything `Full` allows before any public build. It supersedes RC7's text and
changes no behaviour; it is the engine's default text, and each game's own consent screen still
needs its own sign-off.

**Read first.** `reviews/kern40-consent-ruling.md` F1; `telemetry-liveops.settings.ron` (`telemetry.consent`); `docs/game-engine/settings.md`.

**Change.** `docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron` only.

**API.** None.

**Steps.** A person approves the wording. Suggested name: "Crash reports, performance and usage".
Suggested help: "What the game may send: nothing, crash reports only, or crash reports with
performance, session and gameplay data. Choosing Nothing stops everything, crash reports
included. The game's privacy notice says what, if anything, is sent before you choose."
`cargo run -p xtask -- check-settings` passes.

**Tests.** None new: `cargo run -p xtask -- check-settings` reads the file.

**Settings.** None.

**Done when.** `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`; a person approves the wording.

**Review.** The name and help say everything `full` allows; no value, default or behaviour changes.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md);
`telemetry-liveops.settings.ron`.

**Built (review).** The suggested wording is in `telemetry-liveops.settings.ron`: the `full` option is named "Crash reports, performance and usage", and the help says "crash reports with performance, session, gameplay and in-game economy data, which may be linked to your account". `Consent::Full`'s doc comment lists economy events, and the spec says a game gives the three options equal prominence and pre-selects none. No behaviour changes. The engine's wording was approved by delegated review (project files, reviews/p4-other-ai-prs-ruling.md, section 8a); each game's own consent screen and privacy notice still need their own sign-off.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 20: MARK; built in #1078 (`29934cdd2`). `reviews/p4-other-ai-prs-ruling.md` §8a approved the engine's wording, the person approval Done when asks for; its conditions 1 and 3 are met on main (the approved help text word for word, `Consent::Full`'s doc comment naming economy events, the equal-prominence sentence in the spec's consent paragraph). Main's settings check passes. Each game's own consent screen and privacy notice still need their own sign-off. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### TELE-26 Release ids have no order: remote config's `build_min`, and the server's id

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PKG-14 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-a1-ruling.md` row 11 (PKG-14), from its Built
notes "for the telemetry owner". A release id is packaging's content-derived 128-bit `build_id`,
which has no order, but remote config compares `build.0 >= u128::from(build_min)`
(`euc_telemetry/src/config.rs`), which is true for almost every id, so an entry meant for "this
release and later" reaches older builds too. And the dedicated server host still takes its
`BuildId` from its caller, not from its installed manifest.

**Read first.** PKG-14's Built paragraph and `reviews/done-sweep/sweep-all-a1-ruling.md` row 11; `euc_telemetry/src/config.rs` (`ConfigEntry`, `ConfigCache::apply`, `values`); `euc_telemetry/src/event.rs` (`BuildId`); `euc_server/src/lib.rs` (`ServerTelemetryDesc`, the host's `TelemetryClient`); `euc_package/src/server_image.rs` (the image config) and `verify.rs` (`installed_release`); `euc_client/src/client.rs` (`running_release`).

**Change.** `euc_telemetry/src/config.rs`, `event.rs`, `lib.rs` and the tests that build entries; `euc_server/src/lib.rs` and its test; `euc_package/src/server_image.rs` and its `server_image` and `integrity` tests; `euc_client/tests/net_hosts.rs`; the `web_net_server` fixture.

**API.** `ConfigEntry::builds: Vec<String>` (release ids; `build_min` kept readable but retired) and `MAX_ENTRY_BUILDS`; `euc_telemetry::RELEASE_ENV` and `BuildId::from_release_env`; `euc_server::running_release()`; `ServerTelemetryDesc::build` becomes `Option<BuildId>`; `euc_package::server_image::RELEASE_ENV`.

**Steps.** Propose how a config entry names the builds it applies to (for example a release
sequence number recorded in the manifest, or a list of release ids from the publish record), with
its migration for documents that carry `build_min`; a person decides, then build it with a test
that an older release is not matched. The server host reads its release id with
`euc_package::installed_release` as the client does, and a dev server reports `dev`.

**Tests.** `euc_telemetry` `an_entry_for_a_later_release_does_not_reach_an_earlier_one` (a later release with a numerically smaller id is matched and the earlier one is not; a dev build never; `build_min` and a malformed id ignored with reasons) and `the_release_env_reads_a_release_id`; `euc_package` `the_image_carries_its_release_id_for_the_server`, with `integrity`'s empty-set case now holding only the release id.

**Settings.** None.

**Done when.** The decision recorded; `cargo test -p euc_telemetry -p euc_package`; a test that
an entry for a later release does not apply to an earlier one; `cargo run -p xtask -- ci`.

**Review.** The choice between a release list and an ordered sequence is recorded in the Built paragraph; old builds refuse a document with `builds` (deny_unknown_fields), as with TELE-14's field; no setting changes.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (remote config);
[packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (the manifest); PKG-14.

**Built (review).** Decision (taken under Ollie's standing instruction for this batch to go with the recommended option; a person confirms in review): an entry names its releases in `builds`, a list of release ids, not an ordered sequence. Release ids are content-derived and nothing assigns releases an order today (no channel or publish counter exists), so a list is exact and needs no manifest change; the config tool expands "this release and later" from the publish records. Migration: `build_min` stays readable and an entry carrying it is ignored with a reason naming `builds`; builds before TELE-26 refuse a document with `builds`. Deviation: a server image has no installed manifest, so the server cannot use `installed_release`; the image config's `Env` sets `EUC_RELEASE` to its `build_id` and `euc_server::running_release` reads it, 0 (`dev`) without it. `cargo test -p euc_telemetry -p euc_server` and `euc_package --features tools` (`server_image`, `integrity`) pass. Not done: the server does not yet stamp its crash reports' release (`euc_diagnostics`), which the client does.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 12: MARK WITH FILING (TELE-27, TELE-28, TELE-29); built in #1071 (`35b42a676`). `reviews/p4-other-ai-prs-ruling.md` §2: CONFIRM WITH CONDITIONS (release lists in `builds`, not an order). Its follow-ups are filed: remote config that ignores an unknown field entry by entry, before the first public build (TELE-27); "this release and later" from the publish records (TELE-28); the server's crash reports stamped with its release id (TELE-29). `an_entry_for_a_later_release_does_not_reach_an_earlier_one`, `the_release_env_reads_a_release_id` and `the_image_carries_its_release_id_for_the_server` pass. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### TELE-27 Remote config ignores an unknown field entry by entry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TELE-26 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §2 (TELE-26, condition 1), at done sweep 8
(`reviews/done-sweep/sweep8-ruling.md`). `ConfigEntry` is `deny_unknown_fields`, so a build
refuses the whole signed remote config document once any entry carries a field it does not know:
every build before TELE-26 refuses a document with `builds`, and with it the `telemetry.upload`
kill switch and every other entry. That is acceptable only while no public build is live. It must
land before the first public build, so that the kill switch reaches every older build.

**Scope.**
- An entry with a field this build does not know is ignored with a reason naming the field; the
  rest of the document still applies. An unknown top-level field keeps the document and is
  reported.
- The signature check is unchanged and still covers the whole document, so the tolerance adds no
  attack surface.
- Optional (the ruling's condition 4): parse each `builds` id to `u128` once in `accept`, not on
  every `values` call.

**Tests.** A signed document whose one entry has an unknown field still applies
`telemetry.upload = false` from another entry and reports the unknown one; an unknown top-level
field keeps the document and is reported; a document altered after signing is still refused.

**Done when.** The tests above; `cargo test -p euc_telemetry`; `cargo run -p xtask -- ci`.

**Review.** Security: the signature covers every byte of the document, and an entry a build does
not understand changes no cvar.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (remote config);
TELE-26.

### TELE-28 "This release and later" from the publish records

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TELE-26 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §2 (TELE-26, condition 2), at done sweep 8.
Since TELE-26 a remote config entry names its releases in `builds`, a list of release ids, and the
telemetry spec says the config tool expands "this release and later" from the publish records. No
such tool exists, so whoever writes a config document writes the list by hand, and an entry meant
for later releases misses every release published after it was written.

**Scope.**
- The config authoring tool (telemetry, with packaging's publish records,
  `builds/<release id>.json`) takes an entry marked "this release and later" and writes its
  `builds` from the records, in publish order within the entry's channel.
- When a release is published, the publish step adds its id to every entry marked "and later" for
  its channel and signs the document again.
- "Later" is publish order within a channel, so branches and hotfix lines are their own channels.

**Tests.** Three releases published in order on one channel: an entry marked from the second gets
the second and third; publishing a fourth adds it and the new signature verifies; a release on
another channel is not added.

**Done when.** The tests above; `cargo test -p euc_telemetry -p euc_package`;
`cargo run -p xtask -- ci`.

**Review.** Packaging and telemetry: the tool signs with the same key and format as today; no
manifest field changes.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (remote config);
[packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (publishing); TELE-26.

### TELE-29 The dedicated server stamps its crash reports with its release id

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TELE-26 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §2 (TELE-26, condition 3), from TELE-26's
Built paragraph ("Not done"), at done sweep 8. The client stamps its crash reports with its
release id. The dedicated server reads its id from `EUC_RELEASE` (TELE-26), but its crash reports
(`euc_diagnostics`) do not carry it, so a server crash is not matched to its release.

**Scope.** The server host passes `euc_server::running_release()` to the crash handler as the
client passes its installed release; a development server's reports say 0 (`dev`).

**Tests.** A server crash report written with `EUC_RELEASE` set carries that id; without it, 0.

**Done when.** The test above; `cargo test -p euc_server -p euc_diagnostics`;
`cargo run -p xtask -- ci`.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (crash reports);
TELE-26.

## Module rules for implementers

1. Nothing is sent without consent, and `telemetry.upload` off sends nothing at all.
2. No personal data in event names or values; the lint and ingest both check.
3. Crash and economy events are never dropped by the ring.
4. Remote config is signed; a bad signature, older generation or locked cvar is refused.
5. No TLS or compression dependency is added without a person's licence decision.
