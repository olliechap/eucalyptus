# Telemetry and live ops (`euc_telemetry`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | build-ops |
| Layer | L5 Product and services |
| Crate(s) | `euc_telemetry` (client and server SDK), `euc_telemetry_svc` (ingest, config, experiments) |
| Depends on | [diagnostics](../core/diagnostics.md), [transport](../networking/transport.md) (`euc_tls` for HTTPS), [online-services](../networking/online-services.md), [world-partition](../world/world-partition.md) (`CellId`), [player-settings](../gameplay/player-settings.md) (consumes its `SettingsApplied` event); downward extra: [anti-cheat](../networking/anti-cheat.md) for case export |
| Used by | Game client, dedicated server, [agent-orchestration](../ai-tooling/agent-orchestration.md) (regression task requests over HTTP; no crate edge), live-ops staff |
| Phase first needed | P1 (stub: reads local crash reports); v1 at P3; v2 at P6; v3 at P7 |
| Status | Design |

## Implementation status

**Done.** `LocalReport` is gone; diagnostics owns the local report and `find_reports` reads diagnostics' `CrashReport`s (`euc_diagnostics::find_crash_reports`), and the build id and session come from each report; telemetry has no crash type or parser of its own. An event registry with typed schemas (`EventRegistry`, the engine's events in `ENGINE_EVENTS`, games add theirs in the same RON format): each event declares its props and types, its class, its sampling and whether it may carry an account id. The schema lint refuses prop names that read as personal data, and every string value is checked for email addresses, raw IPs and tokens when an event is built and again at ingest. `settings.applied` has exactly its seven props (`SettingsApplied`). `TelemetrySink` with `BatchingSink` (consent and sampling checked in `emit`, a ring of 4,096 events allocated once that drops performance events first and never drops crash or economy events, crashes drained first), `NullSink` and `MemorySink`. Consent levels (`Consent`: none, crashes, full) from `telemetry.consent`; `telemetry.upload` off sends nothing whatever the consent. `Uploader` drains the sink in batches of about 32 KB every `telemetry.batch_s` (sooner when the ring is half full) over a `Transport` trait; a batch that cannot be sent goes to a local disk `Spool` and is sent first next time, crash uploads retry for 24 hours, and any change of consent, including the kill switch, deletes at once what the new level does not cover: from the ring, from events held across a region change, from the spool (half-written files included), and from any request not yet sent (TELE-15). Diagnostics' local crash reports stay on the player's machine and are uploaded only under the consent in force when they are sent. `HttpTransport` is plain HTTP/1.1 that only talks to loopback. `IngestServer` is a local ingest service on std's `TcpListener`: it checks every event against the registry and drops unknown names and bad props, symbolicates crash uploads and serves the signed config. `CrashUpload` carries the build id, GPU name, message, frames and the last 50 span names; `SymbolIndex` is the symbol-server stub (per build id, a table of function addresses resolving `0x...` frames to `name+offset`). `CrashFree` gives the crash-free session figure from returned reports (sessions with a `session.start`, crashes from uploads or a crashed `session.end`) or from a playtest's session count and returned local reports. Remote config: `SignedConfig` (an ed25519 signature over the RON document), `ConfigCache` (bad signature or older generation ignored, `LOCKED_CVARS` and values that fail their setting refused and reported, rollout by `rollout_bucket(account, cvar)`, region and minimum build, last good envelope cached on disk and checked again on load), fetched every `telemetry.config_poll_s`; a `telemetry.upload = false` entry is the kill switch. `PerfSampler` records `perf.frame` at `telemetry.perf_hz` and `perf.hitch` for every frame over twice its budget. `TelemetryClient` puts these together. Tests run the whole path on localhost, including zero requests on the wire with consent off.

**Done (settings events and the cooked registry, TELE-02).** `EventRegistry::from_cooked` loads the engine's events and then a game's from its content's `telemetry/events.ron` (`EVENTS_ASSET`), so a game adds events without code; an engine event the file repeats must equal the engine's declaration, so `settings.applied` keeps its seven props and every engine id. The game client (`euc_client`) opens a `TelemetryClient` with that registry on the player's `telemetry.*` settings, and each frame forwards a settings commit (`PlayerSettings::take_applied`) as `settings.applied` (`forward_settings`), so no game maps it. Player settings publishes the commit from its store, not as an ECS event; the client forwards it from there. Nothing uploads until a game sets an uploader.

**Done (HTTPS upload, TELE-03, done).** `HttpsTransport` sends the same HTTP/1.1 requests over TLS through `euc_tls` (rustls with the ring provider), one connection per request, checking the ingest endpoint's certificate against the OS trust store (`TlsRoots::Platform`) or a studio's PEM roots before any request byte is written. It is behind the `https` feature, on by default, so a lean client can leave TLS out. A host name is resolved on each send, and `Host` carries the port unless it is 443. Both transports read a response only to the end of its `Content-Length` body and refuse one that ends early (a TLS peer closing without close_notify included), has no `Content-Length`, uses `Transfer-Encoding`, passes the batch cap plus 64 KB or takes more than 30 s in all (`REQUEST_DEADLINE`). Plain HTTP stays loopback only, consent is still checked before anything is sent, and both transports block, so they run on the upload job. Tests (`tests/tls.rs`), against a local TLS ingest whose certificate the test makes: `upload_over_tls`, `bad_certificate_refused` (an untrusted certificate, another name and the OS store each fail in the handshake, nothing is forwarded and the batches are spooled), and consent off opening no TLS connection.

**Done (compressed batches, TELE-09, done).** Event batches go to ingest as one zstd frame of the batch JSON (`application/eucalyptus-telemetry+zstd`, level 3, content size stated) through `euc_compress`; plain JSON (`application/eucalyptus-telemetry+json`) stays accepted. The spool keeps JSON and compresses a spooled batch as it sends it. Ingest reads the frame's stated size first (`euc_compress::zstd_frame_content_size`) and answers 413 above `MAX_BATCH_BYTES` without allocating, 400 for a bad frame and 415 for any other content type; a 415 to a compressed batch makes the uploader resend it as JSON and send JSON for an hour of flush time before it tries zstd again (`UploadReport::json_fallback`). A batch whose `Content-Length` is over the cap is 413 before its body is read. Crash uploads stay JSON. Tests: `tests/compression.rs` (round trip, a 256 KiB batch, the 415 fallback and its retry, the spool, bad frames, an oversize `Content-Length`).

**Done (consent and region checks at ingest, TELE-10, done).** Every upload declares the consent the client was under (`Euc-Telemetry-Consent: none | crashes | full`) and the account's residency region (`Euc-Telemetry-Region`), as request headers, so the batch body and its two content types stay as TELE-09 defined them. The residency region is online services' account record, never the fleet region of a match, and is absent before login; its format is telemetry's own (`valid_region`: 1 to 16 of `[a-z0-9-]`, starting with a letter or digit). `TelemetryClient::set_account` refuses an invalid region (`TelemetryError::BadRegion`) and pauses uploads until a valid or empty one is set, so a bad region never falls back to the home region; `exchange` refuses a header that cannot be written as it is (a byte outside `0x20..=0x7E`, or `:` in a name) rather than dropping it. `IngestServer` judges, in order, the path, the region and both headers (400 for an invalid region or either header twice, 421 for a region it does not serve), the batch cap (413), then reads the body before answering any other refusal, so the client receives the 421 rather than a reset; nothing refused is decoded, parsed or stored. Each served region's events and crashes are kept apart (`IngestStore::regions`), stamped with their arrival time and whether the region was defaulted; a request with no region is stored in the home region and counted (`RegionStore::defaulted`). Events whose class, from ingest's own registry, the declared consent does not cover are dropped and counted (`refused_consent`), and the reply stays 200 with the count, which the client reports (`UploadReport::refused`, always 0 from a correct client). A crash upload needs crash consent (403, which the client takes as final: `TelemetryError::NoConsent`, not spooled, the local report kept). `RegionPolicies` reads a game's signed policy document (RON, `deny_unknown_fields`; the format is under Region policy) and refuses an empty game, an invalid or repeated region, a retention of zero days, and any entry without `approved_by`, a real `approved_on` date or `document`; `IngestServer::start_with` takes the game, the regions it serves and its home region (`IngestConfig`) and refuses another game's document, a served region with no entry and a home it does not serve. `IngestServer::expire` removes what is as old as its region's retention. Spool files of both kinds keep their region in their names (`{seq}-{region}-{kind}.json`, `Spool::region_of`) and are sent under it; a name whose region is not a region id is removed, and older names without one still send. When the region changes, the events still in the ring are held in memory under the old region (`Uploader::set_region`, `Uploader::hold`, up to 1 MB, oldest dropped and counted in `UploadReport::held_dropped`) and sent first at the next flush, or spooled under their region if that fails; lowering consent drops held events the new level does not cover, and at crash consent spooled event batches keep their crash events instead of being deleted. The engine ships the format and the checks, no policy: `IngestServer::start` runs the loopback ingest under `RegionPolicies::loopback_test()`, for tests only. Tests: `tests/ingest_policy.rs` (18: consent drops, routing, defaulted counts, 421 for large bodies, no JSON fallback on 421, bad headers, crash consent, the declared headers, an invalid region pausing, spooled batches and crashes keeping their region, legacy spool names, a region change losing nothing, held events surviving a failed flush without a spool, interrupted spool writes cleaned up, a correct client never refused, retention, crash-free across regions, document refusals).

**Done (the spool is purged on consent withdrawal, TELE-15, done).** One spool rule, in methods (`allows`, `allows_crashes`, `allows_every_class`, `allows_no_class`), runs at once whenever the consent in force changes, in either direction: through `apply_settings`, through the kill switch (which now goes through the same `set_consent`), and when an uploader is attached, so a spool left by an earlier run is purged before anything is sent. An unchanged level does no spool I/O. A crash file needs crash consent; an event file is kept whole when every class is allowed, removed unread when none is, and otherwise rewritten to its allowed events; every `*.tmp` file is removed. The uploader reads the sink's consent again before every request and every spool write (`Uploader::attach`), so after `set_consent` returns only the request already on the wire can complete, and a failed body is spooled only if the consent read then still covers it. A crash upload that was neither sent nor spooled returns `NoConsent` or `Io`, and `upload_crash_reports` keeps the local report. A JSON resend after a 415 reads consent again first. Tests: `tests/consent_purge.rs` (11).

**Done (crash reports before the player chooses, TELE-14, done).** `Consent::Unasked`, ordered below `None`, is the level before the player chooses. `telemetry.consent` keeps `none` as its default and gains the option `unasked` (`offered: false`) with `first_launch: "unasked"`. `euc_settings` writes it into the profile only on a true first launch, never after a file was set aside, and without a roaming stamp. A reset, a lost or set-aside profile, a roaming copy and a backup all read as `none`. The menu shows the option only while it is in force. `SettingsStore::set`, `settings_set` and the settings check refuse it from a player, a tool or a game file. `TelemetryClient::consent_prompt_needed` is true while it lasts. Every gate goes through methods: `allows_unasked_crash` is true only at `Unasked`, and `keeps_unasked_crashes` is true at `Unasked`, `Crashes` and `Full`. At `Unasked` no event class and no ordinary crash report is allowed. The wire carries only two things: a config fetch while a crash report waits and the account has a residency region, and a minimal crash (`CrashUpload::minimal`: build id, GPU, frames and recent span names, with no message, no session and no personal-looking string). That crash goes only while `unasked_crash_allowed` holds: the region is in the signed config's `crashes_without_consent` (`RemoteConfig`, each entry a region id or the whole document is refused, `ConfigCache::crashes_without_consent`), upload is on, the kill switch is off and uploads are not paused. One that cannot be sent is spooled as `{seq}-{region}-unasked.json` (`SpoolKind::UnaskedCrash`, always with a region, ignored by older builds) only if consent read again still keeps it. TELE-15's spool rule removes it at `none` (choosing Nothing, upload off or the kill switch), keeps it at `unasked`, and sends it under the chosen level's header at `crashes` or `full`. Ingest stores a crash declared `unasked` only from a named, served region whose signed `RegionPolicy` has `crashes_without_consent` on, and only in the minimal form (`CrashUpload::is_minimal`, otherwise 400). It marks the crash `StoredCrash::unasked` and counts it in `RegionStore::unasked_crashes`. Otherwise it answers 403. `none` is always 403, and a batch declared `unasked` keeps nothing. Tests: `tests/unasked_crash.rs` (15) and `euc_settings` `tests/consent_first_launch.rs` (3), plus the `settings_set` refusal.

**Done (telemetry account id, TELE-13, done).** `euc_telemetry::AccountId` is renamed `TelemetryAccount(u64)` (the old name stays as a deprecated alias): telemetry's pseudonym for an account, set only from the account service's telemetry id (`LoginResponse::telemetry_id`, which ONLN-02's protos and the services already issue at login and destroy with the account; `OnlineClient::telemetry_id`), never from `euc_online::AccountId`. Events, rollout buckets and experiment variants key on it, so buckets stay stable for the account's life. The "Ingest and privacy" text says so.

**Done (network and session events, TELE-04, done).** Seven events: `net.stats` (four props appended), `net.connect`, `net.disconnect`, `net.prediction`, `net.server`, `online.session` and `online.error`; "Network and session events" defines each prop. A `Str` prop can declare a closed list of values (`EventSchema::values`), checked when an event is built and at ingest, and every code-like prop of these events has one; the value lint also refuses an address with a port, in brackets, with a zone or IPv4-mapped. `NetReporter` reports a client's one link and its prediction once per `1 / telemetry.perf_hz` seconds with the window each count covers, under the player's consent; `ServerNetReporter` reports every link of a dedicated server together once a second, bots counted apart, and has no call that emits an event about one connection. Both take plain numbers and telemetry's own enums, so no address or id can reach an event, and telemetry links no networking crate; the `net` feature, off by default, adds the adapters from transport's and netcode's types. The game client maps the online SDK's calls and errors to codes (`report_online_error`) and never reads a message. The registry has a golden file and an append-only guard. Not built: the game client calling the reporters itself, engine prefixes reserved against game events, and automated clients marked apart.

**Done (symbol store and the publish step, TELE-06, done).** A crash from a Linux client or dedicated server reads as function names. The store is a folder of static files in the debuginfod layout, keyed by the binary's own GNU build-id: `buildid/<id>/symbols` (the function table, one zstd frame), `buildid/<id>/debuginfo` (the unstripped file, only with `--debuginfo`) and `builds/<release id>.json` (a release's binaries). `euc_package` publishes into it and only then strips the binary (packaging spec). The table format, the store paths and the lookup are `euc_diagnostics::symbols`, with no ELF code, so ingest reads tables without linking a reader of executables. `CrashUpload` gains typed `modules` (id and size) and its frames are rebased on the device to `m<index>+0x<offset>`; the address a module was loaded at, its file name and any absolute address inside it never leave the device. `minimal()` keeps the ids and the rebased frames, and `is_minimal` accepts them. Ingest refuses an id that is not hex of 8 to 64 bytes and a frame that names a module the upload does not list (400). `SymbolIndex::from_store` reads the store per upload; `add_table` adds one by hand. An upload with no modules (an older build, Windows, macOS) parses and is passed through with `symbolicated: false`. A frame is a return address, so it is looked up at `offset - 1` and resolves only inside a function's own range; a fault at a function's first byte (a stack overflow in its prologue) therefore reads as unnamed or as the function before it. Not built: minidumps (TELE-18), Windows and macOS symbols (TELE-19; a Windows report has no frames at all until PLAT-15), file and line (TELE-20), store retention (TELE-11). The production ingest's reply to a crash upload carries no symbol names; symbolicated frames stay server side (TELE-11). The loopback ingest returns them today, which is harmless on loopback.

**Done (file and line, TELE-20).** A symbolicated frame names its file and line: `name+0x1a at crates/game/src/combat.rs:212`. `client-ship` and `server-ship` build with line tables (`debug: LineTables`); the packer's `--strip-all` removes them with the symbols, and `--debuginfo` keeps the unstripped file in the store (the default for a shipping pack since PKG-30, which also gives `euc-package symbolicate` file and line). `euc_diagnostics::debuginfo`, behind a `debuginfo` feature, reads that file: a small ELF section reader (either class and byte order, every offset checked) finds the build-id note, which must be the module's, and `.debug_line`, and every DWARF line program (versions 2 to 5, through `gimli`'s `read` feature, which has no dependencies) is walked one header after the next, with no `.debug_info`. A return address is looked up at `offset - 1`, inside a sequence and never at its end; a sequence the linker dropped (address 0 or a tombstone) and line 0 give no line. A file named relative to the compilation directory stays relative, which with PKG-15's remap is the workspace. `symbols::symbolicate_located` writes ` at <file>:<line>` after a name, never in place of one, and `display_source_path` shortens the remap's fixed names as Cargo's `trim-paths` would (`/build/` and a Cargo source folder dropped; `/rustc/<commit>/` kept). Telemetry's `debuginfo` feature makes `SymbolIndex` read `buildid/<id>/debuginfo` (at most 2 GiB) beside the table, once per module per upload; a missing, oversized, malformed or other build's file gives names without lines. Neither feature is default or turned on by a workspace crate, and `gimli` is in the client's and telemetry's `LEAN` rows. A line table names the innermost source, so code inlined from another function reads as that function's file and line. Not built: inlined frames expanded into their callers, compressed debug sections, `euc-package symbolicate` with lines (a packer hook), PDB and dSYM (TELE-19).

**Resolution (delegated review, 2026-11-13).** The minimal crash upload sent before the player chooses (TELE-14) may carry the module ids and the rebased frames. They are another way of writing the frames it already carried, and every player of a build has the same ids (reviews/tele06-plan-review.md, R4).

**Resolution (delegated review, 2026-11-13).** A build has two ids with a fixed mapping, because no single id can do both jobs. Code identity is the binary's GNU build-id: symbols are keyed by it and by nothing else, and a crash report names it for each module. Release identity is packaging's `BuildId(u128)`: the manifest records its binary's GNU id, and the symbol store's `builds/<release id>.json` lists a release's binaries. `EUC_BUILD_ID` and telemetry's `BuildId(u64)` stay as they are, and symbolication does not depend on them. PKG-14 brings the run-time id to the release id (reviews/tele06-plan-review.md, R12). A person may revisit this.

**Done (refused batches are dropped, TELE-21, done).** A batch the ingest refuses (400, 413) is dropped and counted, not retried forever from the spool.

**Built (one refusal a flush, TELE-22, done).** After ingest refuses a batch, nothing more is sent in that flush: what is held, spooled or still in the sink waits for the next flush (spooled, or kept in memory without a spool). So an ingest or proxy that wrongly answers 400 to everything drops at most one batch a flush, and the spool drains only as fast as flushes come, not in one go.

**Done (network reporters wired, TELE-17, done).** The game client's profile roaming reports a failed online call as `online.error` (`ProfileRoaming::step_reported`). A dedicated server's telemetry session is `SessionId::for_this_run()`, random per run and never the online session. The reporters read consent through `Consent::allows`. `NetReporter` and `ServerNetReporter` are called by the host that owns the network endpoint and the `TelemetryClient`; no engine crate is that host yet, and `euc_gameplay_net` sits below telemetry, so a game calls them (`docs/games.md`, "Network telemetry").

**Built (host drivers, TELE-23, done).** With the `net` feature, `ClientNetTelemetry` and `ServerNetTelemetry` step the two reporters from a host's endpoint once a tick, after its `Endpoint::poll`, with what that poll produced. `ClientNetTelemetry::step` finds the client's one connection and emits `net.connect` when it comes up (the handshake measured from the first step that saw it connecting), `net.stats` and, given the client's `PredictionStats` and `InterpolationClock`, `net.prediction` once per `1 / telemetry.perf_hz` seconds, and `net.disconnect` with transport's reason through the existing `From<DisconnectReason> for DisconnectCode`. `ServerNetTelemetry::step` counts remote connects and disconnects (never a local seat) and emits `net.server` once every `SERVER_REPORT_S` over `server_links` and `server_bots`. They emit only what the reporters emit, under the reporters' consent checks: the connection id is a local handle that never reaches an event, and no address or token does. No setting and no dependency is added. Tested over transport's in-memory loopback (`tests/net_host.rs`): a headless client and server send the expected events and props; with consent off, or `telemetry.upload` off, neither keeps any. The engine's hosts own them (KERN-35, done): `euc_client::NetClientLoop` keeps a `ClientNetTelemetry` beside its connection, and `euc_server::DedicatedServerHost` (its own `server` crate since KERN-38, done, a peer L5 edge into this one; this crate has no `server_host` feature and its `net` is transport and netcode only), opens the server's `TelemetryClient` under the operator's configuration with `SessionId::for_this_run()` and keeps a `ServerNetTelemetry`; a game that runs its own endpoint still steps them itself. Since the TELE-23 review's N3 follow-up, a followed connection that vanishes from the endpoint without a `disconnected` event is let go (`endpoint.connection(id)` is `None`), so the next connection is reported as a new life; that life sends no `net.disconnect` (test `a_link_that_vanishes_without_an_event_is_let_go`).

**Done (redacted crash messages, PLAT-30, done).** `CrashUpload::from_report` reduces the message to its shape before it cuts it to `MAX_MESSAGE` (the device's home folder as `~`, IP and email addresses as `<redacted>`, through diagnostics' `redact_text`), so a cut never leaves part of an address, and redacts frames that are not module offsets; `from_report_with_home` takes the home folder, and `from_report_full_message` is the opt-in full message. Hang reports upload the same way, and `minimal` is unchanged.

**Built (the release id, PKG-14, done).** `BuildId` is packaging's 128-bit release id, written as 32 hex digits; ingest reads 1 to 32 digits, so events and crashes from builds that sent the old 64-bit id read as the same number while those builds are live. The game client passes the installed manifest's id to `TelemetryClient`; a development run sends 0. Since TELE-26 (done) a remote config entry names the releases it is for in `builds` (release ids, 32 hex digits, from the publish records; "this release and later" is the list the config tool keeps as releases ship; that tool is TELE-28, and until it lands the list is written by hand), a development build (0) is never named, and an entry that still carries `build_min` is ignored with a reason naming `builds`; builds before TELE-26 refuse a document with `builds`, so a game names releases only once none is live, and TELE-27 makes an unknown field cost only its own entry before the first public build. The dedicated server host reads its release id from `EUC_RELEASE` (`euc_telemetry::RELEASE_ENV`), which the server image's config sets to its `build_id` (a server image has no installed manifest), and reports 0 (`dev`) without it; `ServerTelemetryDesc::build` is `None` for that and `Some` only for tests and tools. The server's crash reports do not carry the id yet (TELE-29).

**Still to do.** platform minidumps in `CrashUpload` (TELE-18; diagnostics' text report is read instead), symbols for Windows and macOS builds (TELE-19), each game's region policy document (written and signed off by a person; see Region policy), the account's consent and residency region checked by the service (TELE-11; the telemetry id it maps from is TELE-13) and the residency region from online services (ONLN-13, review; the game passes it to `set_account`), a rule for changing a shipped event (TELE-16), `telemetry.trace_export`, experiments, heatmaps, alerts, regression tasks, the agent surface and the ingest service as `euc_telemetry_svc`. Interface request to diagnostics: write the build id and session id into the local crash report (and the GPU and recent span names), so telemetry does not have to supply them.

## Purpose and scope

`euc_telemetry` carries operational data off the machine and pushes live configuration back.
Diagnostics records spans and metrics and writes the local `CrashReport`; platform writes the
dump. This module uploads what policy allows, stores it, serves dashboards and alerts, and distributes signed remote config
and experiments. It is also the path that turns a budget regression into a task for the agent
loop, with a human gate on anything that changes gameplay.

Diagnostics writes the local `CrashReport`; this module uploads it. At P1 and P2 it only reads
local reports. P3 uploads crashes, frame time, network and session events for
the P3b mission and its 16-client session. P6 runs live ops for the 150-participant service: remote cvars, experiments, heatmaps
and regression tasks. P7 keeps the same pipeline at flagship concurrency.

**In scope**

- `TelemetryEvent` and a `TelemetrySink` implementations use to enqueue events.
- Batched upload, consent, and a schema that rejects personal data.
- `CrashUpload` with a symbol server.
- Performance events: frame time, hitch location, sim tick time, network counters.
- Gameplay analytics events the game explicitly emits.
- `RemoteConfig`: signed, typed overrides of registered cvars.
- `Experiment`: deterministic assignment and exposure logs.
- `Heatmap`: aggregated spatial counts, not raw trails in the query path.
- Alerts and a feedback record that agent-orchestration can turn into a `Task`.

**Out of scope (owned elsewhere)**

- In-process metrics, Tracy, and the debug overlay: [diagnostics](../core/diagnostics.md). This module reads `Metrics` and `CrashReport`.
- Detection models and review decisions: [anti-cheat](../networking/anti-cheat.md). This module stores the events they emit.
- Account login and the economy ledger: [online-services](../networking/online-services.md). Events may carry an account id and a session id.
- The planner, the worktree and the merge: [agent-orchestration](../ai-tooling/agent-orchestration.md). This module posts orchestration's JSON task request (`source = "telemetry"`) to its HTTP API, with no crate edge.
- Building the dedicated server: [packaging-deployment](../build-ops/packaging-deployment.md). Symbol bundles are an artifact that pipeline publishes.

## What to build

1. **`TelemetryEvent`**: `{name, time_s, session, account?, build_id, props}`. `props` is a typed map (bool, i64, f64, short string). Names are a registry, not free strings, so a typo fails at startup.
2. **`TelemetrySink` trait**: `emit` copies into a ring buffer. The default sink is `BatchingSink`. A `NullSink` is the default when consent is off. Tests use `MemorySink`.
3. **Consent and privacy gate**: no upload until the account's consent bit is set, except crash uploads in regions whose signed region policy turns `crashes_without_consent` on, for players who have not yet chosen (off unless signed). A schema lint rejects property names and string values that look like email, raw IP, or platform tokens. A game that shows the consent choice gives its three options equal prominence and pre-selects none of them.
4. **Uploader**: a job (not the sim tick) posts batches over HTTPS. Target size 32 KB, interval 30 s, sooner if the ring is half full. Lossy drop of `perf.*` when the ring overflows; never drop `crash` or `economy` (economy events are counts, not the ledger).
5. **`CrashUpload`**: minidump plus build id, GPU name and the last 50 `euc.*` span names. Upload retries for 24 h. The symbol server (debuginfod-compatible or a simple index of the build's symbols) symbolicates in the ingest service.
6. **Performance stream**: frame time, hitch flag, camera cell id, sim tick microseconds, downstream bytes. Sampled: 1 Hz steady, every hitch. This is what heatmaps aggregate.
7. **Gameplay events**: session start and end, death, weapon used. The game registers them. The SDK does not scrape ECS.
8. **Ingest service**: validate schema, drop unknown names, write to a column store partitioned by day and region. p99 durable under 200 ms.
9. **`RemoteConfig`**: a document of `{cvar, value, rollout_percent, region, builds}` (`builds`: the releases an entry is for, by release id; `build_min` retired by TELE-26). Signed. Clients poll every 60 s and on session start. A value that fails the cvar's type or range is ignored and reported. Last good document is cached.
10. **`Experiment`**: id, variants, metric name, assignment salt. Assignment is `hash(account_id, experiment_id) % 100`. Exposure is an event the first time the client applies the variant. Analysis is offline; this crate does not pick a winner.
11. **`Heatmap`**: ingest bins performance and death events into cell-sized buckets (the world-partition cell, 128 m). Queries return counts. Raw positions older than 24 h are deleted; the buckets stay for the season.
12. **Alerts**: budget breaches (tick p99, crash-free session rate, queue time) page the on-call channel. A breach that repeats for 3 nights files a telemetry task.
13. **Agent feedback**: `RegressionTask` payload `{metric, baseline, observed, build_id, cell?}`. Agent-orchestration creates the `Task`. Balance and cvar changes that ship still need the human approval that live ops already requires.
14. **Dashboards**: Grafana or equivalent, fed by the column store. The dashboard definitions live in the repo next to the service. This crate does not embed a UI toolkit.
15. **Kill switch**: a remote-config flag `telemetry.upload` that forces `NullSink` without a client patch.

## How it works

```mermaid
flowchart LR
  SIM[Sim and frame] -->|emit, non-blocking| RING[Ring buffer]
  DIAG[Metrics / CrashReport] --> RING
  RING --> JOB[Upload job]
  JOB -->|HTTPS batch| IN[Ingest]
  IN --> STORE[Column store]
  IN --> SYM[Symbol server]
  STORE --> DASH[Dashboards and alerts]
  DASH -->|3 nights over budget| TASK[RegressionTask]
  CFG[Signed RemoteConfig] -->|poll 60 s| SIM
  EXP[Experiment assignment] --> SIM
```

### On the machine

`emit` reserves a slot in a fixed ring (4,096 events or 1 MB, whichever fills first) and returns.
It does not allocate and does not take a lock across the upload. The upload job runs on the
kernel pool at `TaskPriority::Background`. Crashes bypass the ring: platform writes the dump and
diagnostics writes the local `CrashReport` beside it. This module writes no crash file. When
consent and network allow (from P3), it queues that report first.

Sampling keeps the competitive frame cheap. Steady perf is 1 Hz. A hitch (frame > 2× budget,
the README §2.3 definition) records one event with the current `CellId` if the world is loaded.
The dedicated server records tick microseconds every tick into a histogram and emits the
histogram once a second, not 60 or 128 events a second. That histogram is how live ops sees
the 12 ms (150 participants, 60 Hz) and 6 ms (≤ 48 participants, 128 Hz) ceilings. A 150-participant 128 Hz
tick is not expected in P6 telemetry; if it appears, the alert fires as a misconfiguration.

### Ingest and privacy

The service checks the registry, the consent bit on the account, and the region of the session.
Events for an account with consent withdrawn are dropped, not stored. IP addresses on the HTTP
connection are used for abuse control and then discarded; they are not a column. Events carry
no online-services account id: they carry the account's telemetry id (`TelemetryAccount`), a
random per-account pseudonym the account service issues at login and destroys when the account is
deleted, so deletion cuts telemetry off from the ledger and anti-cheat cases. Ingest maps it to
the account's consent on the service side. It is omitted from events that do not need it (crash
rate by build can be anonymous).

**Resolution (delegated review, 2026-11-02).** A request's `Euc-Telemetry-Consent` is a ceiling, never a grant: ingest stores nothing above it, judging each event's class from its own registry. When ingest also knows an account's consent (TELE-11, TELE-13), it applies the lower of the two, so a withdrawal through any channel stops storage at once. When it knows an account's residency region and the request names another, the answer is 421. A reply can only lower what a client sends, never raise it (reviews/tele10-expansion-review.md).

### Network and session events

A client reports its own link under the player's consent. A dedicated server reports all its
links together, under the operator's configuration: it cannot know a player's consent, and an
event about one connection, joined to the services' session records, would name the player. So
a server emits `net.server` and nothing about one connection. A server's telemetry session id is
random per process run and is never the online session id, which is anti-cheat's match id.

No event below may carry an account. Counts are deltas over `window_ms`; gauges are the value at
the sample. Bytes are UDP payload bytes (datagrams without IP and UDP headers, path MTU probes
included).

| Event | Owner | Who emits, when | Props |
|---|---|---|---|
| `net.stats` | transport | client, once per `1 / telemetry.perf_hz` s | `rtt_ms` smoothed round trip (gauge, ms); `loss_pct` transport's lost share over its last 5 s (gauge, %); `down_bytes`, `up_bytes`; `jitter_ms` (gauge, ms); `resends` reliable fragments sent again; `mtu` largest datagram sent now (bytes); `window_ms` |
| `net.connect` | transport | client, when its connection is up | `handshake_ms` from the connect call to connected; `mtu` |
| `net.disconnect` | transport | client, when its connection ends | `reason`: `timeout`, `closed`, `removed` (kicked or banned: a sanction is anti-cheat's record), `token_expired`, `protocol_error`, `server_full`, `layout_mismatch`, `other`; `seconds` connected |
| `net.prediction` | prediction-lag-compensation | client that predicts, with `net.stats` | `rollbacks`; `resimulated` ticks; `resyncs`; `too_old` server states older than the history; `interp_starved_pct` share of interpolated frames that ran past the newest server tick (%); `interp_delay_ms` (gauge); `window_ms` |
| `net.server` | transport | dedicated server, 1 Hz | `connections` connected remote clients (no connecting slot, no local seat); `bots` live local seats, in no other figure; `rtt_p50_ms`, `rtt_p95_ms` nearest rank; `loss_pct` mean over links; `up_bytes`, `down_bytes` the links' rates over about the last second, summed; below five connections the percentiles, `loss_pct` and the byte sums are 0, so one player's figure is never a row; `connects`, `disconnects`, `timeouts` since the last report |
| `online.session` | online-services | client, after a session call succeeds | `action`: `create`, `join`, `matched`, `leave`, `end`; `mode_id`; `region` the match's fleet region id, never the residency region; `players`; `wait_ms` queue to match, 0 unless `matched` |
| `online.error` | online-services | client, after a call fails | `service`: `accounts`, `parties`, `social`, `matchmaker`, `sessions`, `regions`; `call` the SDK method, snake case; `kind`: `status`, `timeout`, `transport`, `bad_reply`, `not_logged_in`, `cancelled`; `status` the gRPC status in snake case, `none` when the failure was not a status |

Every `Str` prop above except `region` has a closed list of values in the registry. An event
built or received with any other value is refused, so none can carry an id or a message; `region`
must be a region id. No ticket, session, party or allocation id is a prop.

**Resolution (delegated review, 2026-11-12).** These seven events, their props and their value
lists were ruled in reviews/tele04-plan-review.md under the delegated review, as the privacy
annotations and new warehouse columns that "Human review required" names. The schema is frozen
from here: ingest refuses an event whose prop count differs from its registry, so no `net.*` or
`online.*` event changes again before the registry has an evolution rule (TELE-16).

`settings.applied` is registered with exactly these props: `preset`, `width`, `height`,
`upscaler`, `frame_cap`, `hdr`, `device_kind`. Bindings, centimetres per turn, and DPI are not
props. The schema lint rejects a build that adds them. [Player settings](../gameplay/player-settings.md)
publishes a `SettingsApplied` ECS event and does not call this module; `euc_telemetry` consumes
that event and emits `settings.applied`. Dashboards may chart it from P6.

Heatmap aggregation runs nightly: group by `CellId`, write counts, delete raw positions past
24 h. Staff queries read the counts.

### Region policy

Each game that runs ingest has one region policy document, signed off by a person, naming its game and an entry for every residency region any of its ingests serves. The engine reads it as `RegionPolicies` (TELE-10), RON with no unknown fields:

```rust
pub struct RegionPolicies {
    pub game: String,              // the game the document is for; an ingest for another game refuses it
    pub regions: Vec<RegionPolicy>,
}

pub struct RegionPolicy {
    pub region: String,            // the residency region: 1 to 16 of [a-z0-9-], starting with a letter or digit
    pub crash_retention_days: u32, // days a crash report is kept, at least 1
    pub event_retention_days: u32, // days every other event is kept, at least 1
    pub approved_by: String,       // who signed this entry off; required
    pub approved_on: String,       // when, as YYYY-MM-DD; required
    pub document: String,          // where the signed policy this entry implements is kept; required
    pub crashes_without_consent: bool, // store a minimal crash from a player who has not chosen yet; off when missing (TELE-14)
}
```

The switch is off unless the entry, signed like every entry, turns it on; the engine never turns it on.

An ingest is started for a game, the regions it serves and a home region; each served region needs an entry, and the home region must be served. Entries for regions an ingest does not serve are allowed, so one document covers every regional ingest of a game. Retention is applied by `IngestServer::expire`: an item is removed once it is as old as its region's retention.

**Resolution (delegated review, 2026-11-02).** A request with no region is stored in the home region of the ingest it reached. Where pre-login data is stored is decided by the endpoint a game points clients at, so a game with residency regions points clients at a regional endpoint (by geography or per build), never at one endpoint outside a region it serves. Ingest counts the requests it stored under the home region by default (reviews/tele10-expansion-review.md, C3).

**Resolution (delegated review, 2026-11-06; reviews/onln13-expansion-review.md).** Online services returns the account's residency region at login and in the export; it is fixed when the account is made, no call changes it, and deletion removes it. The client passes it to `set_account` unchanged, so an invalid value pauses uploads. When ingest knows an account's region, a request from that account with no region is refused like a disagreeing one.

**Open (for a person).** Each game's region policy: which regions it serves, how long each keeps events and crash reports, and who signs it. The engine ships the format and its checks, no policy and no retention values.

### Remote config and experiments

The client fetches a signed document. Verification uses the same build key as anti-cheat
manifests. Application order: cached document, then network document, then local cvar overrides
in dev. Rollout percent uses the same hash as experiments so a player stays in or out.

**Resolution (delegated review, 2026-11-06).** The kill switch is a withdrawal: a signed `telemetry.upload = false` deletes every queued event and crash on each client it reaches, exactly as the player's own `none` does, and turning it off again restores nothing. It is a tool for a privacy or ingest incident, not for shedding load (reviews/tele15-expansion-review.md).

**Resolution (delegated review, 2026-11-05).** The regions where crashes may be sent before the player chooses travel as `crashes_without_consent` in the signed config document. An empty or missing list, a bad signature or no cached document means no region. Ingest checks its own signed region policy, so a stale list costs at most a refused upload. `RemoteConfig` refuses unknown fields, so a document carrying the list is unreadable to builds before TELE-14: a game puts a region in the list only once no live build predates TELE-14, and only after that region's policy entry is signed with the switch on (reviews/tele14-expansion-review.md).

An experiment does not change a cvar the competitive rules lock (`netcode.max_rewind_ms`,
weapon damage). The registry marks those cvars `live_ops: locked`. The service rejects a
document that sets them. Economy amounts are locked the same way; the ledger is not a cvar.

### Turnover and dashboards

A game with weekly live content (P6's weekly board, three headlines every Monday at half
four) turns it over on a schedule, `telemetry.turnover`, set per game. Each turnover is a live
change like any other: staged, approved by a named person, made live region by region, and rolled
back on a metric regression. The dashboards and alert rules stay outside the engine (TEL-D7);
`telemetry.dashboard_url` is the base address tools link to, such as the studio's Live page and a
regression task's dashboard link. It is an address, never a token.

### From alert to task

A budget alert (for example dedicated-server tick p99 above 12 ms at 150 players and 60 Hz for
3 nights) writes a `RegressionTask`. Agent-orchestration opens a `Task` with
`TaskOrigin::Telemetry`. The task carries the metric, the build and the dashboard link. It does
not carry a suggested code change. A human still approves any patch, as P6 live ops requires.

## Public API sketch

Signatures only. Canonical names: `TelemetryEvent`, `TelemetrySink`, `CrashUpload`,
`RemoteConfig`, `Experiment`, `Heatmap`.

```rust
/// One record. `name` must be in the registry compiled into the build.
#[derive(Clone, Debug)]
pub struct TelemetryEvent {
    pub name: EventName,             // registry id, e.g. "perf.frame"
    pub time_s: f64,
    pub session: SessionId,
    pub account: Option<TelemetryAccount>,
    pub build_id: BuildId,
    pub props: PropList,             // small, typed, capped at 32 props
}

pub trait TelemetrySink: Send + Sync + 'static {
    /// Non-blocking. Returns false if the event was dropped (ring full, or consent off).
    fn emit(&self, event: TelemetryEvent) -> bool;
}

#[derive(Clone, Debug)]
pub struct CrashUpload {
    pub build_id: BuildId,
    pub dump: CrashBlob,             // minidump bytes, zstd
    pub gpu: GpuId,
    pub recent_spans: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub struct RemoteConfig {
    pub generation: u64,
    pub entries: Vec<ConfigEntry>,   // cvar name, value, rollout, region, builds
    pub signature: Signature,
}

#[derive(Clone, Debug)]
pub struct Experiment {
    pub id: ExperimentId,
    pub variants: Vec<Variant>,      // name, weight
    pub metric: EventName,
    pub salt: u64,
}

/// Query result, not a stored trail.
#[derive(Clone, Debug)]
pub struct Heatmap {
    pub metric: EventName,
    pub cell_counts: Vec<(CellId, u64)>,
    pub since_s: u64,
}

pub struct TelemetryClient { /* sink, consent, config cache */ }

impl TelemetryClient {
    pub fn sink(&self) -> &dyn TelemetrySink;
    pub fn upload_crash(&self, crash: CrashUpload) -> Result<(), TelemetryError>;
    pub fn config(&self) -> &RemoteConfig;
    /// Stable for the lifetime of the account and the experiment.
    pub fn variant(&self, exp: &Experiment, account: TelemetryAccount) -> VariantId;
}
```

## Data formats and schemas

- **Event registry** (`telemetry/events.toml`): name, owner module, props with types, `pii: deny` (the only allowed value), sampling, whether the event may include `account`. Compiled in. Unknown names are a startup error in dev and a drop in shipping.
- **Batch body**: a JSON object `{"events": [...]}` of registry-checked events, at most `MAX_BATCH_BYTES` (256 KiB). It is sent as `application/eucalyptus-telemetry+zstd`: exactly one zstd frame of that JSON, its content size stated, no dictionary id, which ingest decodes through `euc_compress` into at most 256 KiB (TELE-09). Plain `application/eucalyptus-telemetry+json` stays accepted; any other type is 415, and a client that gets a 415 to a compressed batch resends it as JSON. Batches and crash uploads carry `Euc-Telemetry-Consent: none | crashes | full`, the level in force when the request is sent, and `Euc-Telemetry-Region: <region>`, the account's residency region (1 to 16 characters from `[a-z0-9-]`), sent only once the client has one (TELE-10). Header names are matched without regard to case, and values exactly. A missing or unknown consent value is `none`. A missing region is the endpoint's home region. An invalid region, or either header given twice, is 400. A region the endpoint does not serve is 421; nothing is decoded, parsed or stored. A later payload format gets its own pair of names (`<name>` and `<name>+zstd`) and a dictionary a `dict` parameter; neither changes what these two mean. Crash dumps are a separate multipart upload, max 8 MB compressed.
- **Config document**: RON or JSON, signed, generation counter. Clients ignore a generation older than the cached one.
- **Experiment assignment**: not stored server-side as a row per player. It is recomputed. Exposure events are the record.
- **Heatmap buckets**: `(metric, cell_id, day) → count`. Raw `WorldPos` is not a warehouse column.
- **Symbol index**: `{build_id → symbol blob url}`. Retained for the support window (90 days at P6).

  **Resolution (delegated review, 2026-11-13).** The build id in this line is the binary's GNU build-id, and the index is the store's own layout: `buildid/<id>/symbols`. `builds/<release id>.json` maps packaging's build id to its binaries. The 90 days are TELE-11's prune; until then a store keeps everything published to it. When the first non-ELF format arrives (TELE-19) the expected reader is the `object` crate, pinned with minimal features, in place of the packer's one ELF module.
- **CVars owned**: `telemetry.upload` (true when consented), `telemetry.perf_hz` (1), `telemetry.batch_s` (30), `telemetry.config_poll_s` (60). Locked cvars are listed in the registry, not overridden here.

**Resolution (delegated review, 2026-11-02).** Batches say they are compressed through the content type, not `Content-Encoding`. `+zstd` names this engine's frame profile, which is narrower than HTTP's general `zstd` coding. The content type keeps proxies and framework middleware from decoding a batch outside ingest's bounds, and leaves room for a `dict` parameter. No batch is split, or sent as JSON, because of its size: `euc_compress` writes any batch up to the cap as a single-segment frame, which decodes into its stated size, so the 128 KiB window limit applies only to frames that name a window (reviews/tele09-expansion-review.md).



## Integration points

| Module | Telemetry consumes | Telemetry provides |
|---|---|---|
| [diagnostics](../core/diagnostics.md) | `Metrics`, the local `CrashReport` it writes, `BudgetMonitor` alerts | Upload of those signals (crash upload from P3). In-process overlay and the local report stay in diagnostics |
| [player-settings](../gameplay/player-settings.md) | `SettingsApplied` ECS event (allow-listed props only) | The `settings.applied` telemetry event; nothing flows back |
| [online-services](../networking/online-services.md) | Account id, session id, consent bit, region | Remote config for `online.*` cvars that are not locked |
| [transport](../networking/transport.md) | Optional: diagnostics already exports `TransportStats` | HTTPS is the upload path; UDP is not used for telemetry |
| [anti-cheat](../networking/anti-cheat.md) | `ViolationEvent` summaries (kind, severity, session). No feature rows with view angles in the public warehouse | Storage and the review dashboard feed |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | Tick histograms, prediction-error and hit-agreement aggregates the sim already emits as metrics | The 12 ms / 6 ms alerts |
| [world-partition](../world/world-partition.md) | `CellId` on hitch and death events | `Heatmap` buckets at cell size |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | — | `RegressionTask` as a JSON task request (`source = "telemetry"`) over HTTP; no crate edge |
| [verification](../ai-tooling/verification.md) | Budget names and limits, read from the baseline JSON files (no crate edge to L6) | Live comparison against the same budget names |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `telemetry.*` commands |
| [runtime-kernel](../core/runtime-kernel.md) (`euc_server`, `euc_client`) | — | Peer L5 edges into telemetry: the dedicated-server host (`euc_server` → `euc_telemetry`, KERN-38) opens the server's `TelemetryClient` and steps `ServerNetTelemetry`; the game client steps `ClientNetTelemetry`. Telemetry never depends on either host |

**Interface requests**

- **diagnostics**: `CrashReport` should include build id, GPU id and the recent span-name ring so `CrashUpload` does not scrape process memory itself.
- **online-services**: a consent bit on `PlayerProfile`, and the account's residency region (a telemetry region id, 1 to 16 characters from `[a-z0-9-]`) returned at login beside the telemetry id. It is not the fleet region of a match. Telemetry will not store a second profile.
- **replication**: an allocation-free server aggregate each second (budget saturation and the mean relevant entities per connection), so `net.server` can carry them; `euc_replication::ClientReplicationStats` (from `ServerReplication::client_stats`) today is per connection and costs an allocation to gather (TELE-04).
- **prediction-lag-compensation**: a correction-distance histogram on the client, so a `net.correction` event can carry it at the `net.prediction` cadence (TELE-04).
- **agent-orchestration**: accept a `RegressionTask` as a JSON task request with `source = "telemetry"` and no code suggestion, over its HTTP API (no crate edge).

## Performance budgets

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `emit` on the sim or frame thread | ≤ 200 ns | 1 µs | `bench_emit` |
| Client CPU for telemetry per frame | ≤ 0.02 ms | 0.05 ms | frame profile |
| Upload bandwidth, steady | ≤ 4 KB/s | 8 KB/s | soak |
| Crash upload size, compressed | ≤ 256 KB typical | 8 MB | crash fixture |
| Ring drops of `perf.*` under hitch storms | ≤ 1% | 5% | soak; `crash` drops = 0 |
| Ingest durable, p99 | ≤ 200 ms | 500 ms | ingest bench |
| Config reaches 95% of online clients | ≤ 60 s | 180 s | rollout test |
| Symbolication available after a build | ≤ 15 min | 60 min | pipeline check |
| Heatmap query, one metric, one day | ≤ 1 s | 3 s | dashboard query |
| Dedicated server histogram emit | 1 Hz | 1 Hz | not per tick |

The server tick ceilings (P6: ≤ 12 ms at 150 players and 60 Hz; ≤ 6 ms at 128 Hz only for ≤ 48 players; P7: ≤ 6 ms at 128 Hz with 150 players) are monitored here. They are not spent here.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `rustls` with `ring`, `rustls-platform-verifier`, `rcgen` (MIT OR Apache-2.0; ring Apache-2.0 AND ISC) through `euc_tls` | 0.23, 0.7, 0.14 | 0 | HTTPS upload (TELE-03) | None for batch upload | Keep; post-quantum key exchange (X25519MLKEM768) is offered since TRAN-48; the provider is one line in `euc_tls` if FIPS is ever needed |
| `tracing-opentelemetry` export (MIT / Apache-2.0) | latest stable; verify at implementation time | 1 | Optional trace export from diagnostics into the same ingest | Volume at 150-participant scale if unsampled | Sample. Default path is our event batches, not full traces |
| ClickHouse or DuckDB (Apache-2.0 / MIT) | current stable | 0 | Column store for events and heatmap buckets | Ops burden | Use one. Do not build a database. ClickHouse if we already run it; DuckDB is enough for P3 |
| Grafana (AGPL-3.0) | current | 0, flag the licence | Dashboards | AGPL: do not link it into the game; run it as a separate service | Allowed as an external tool. Do not vendor the code into a game crate |
| `reqwest` or `hyper` (MIT / Apache-2.0) | latest stable | 0 | HTTPS upload | None | Keep |
| `zstd` (BSD-3) | latest stable | 0 | Batch compression | BSD-3; flag in `cargo-deny` | Keep |
| `minidump` / `symbolic` (MIT; checked on crates.io 2026-10-16, minidump 0.27, symbolic 14.x) | latest stable | 1 | Symbolication in the ingest service | Large dependency trees | Use as a sidecar in the ingest service, not linked into the `euc_telemetry` client. A delegated ruling is still needed when they are added (BUILD-D6) |
| Remote-config SaaS | — | Rejected for v1 | — | Data residency and lock-in | In-house signed documents over our ingest |

> **Resolution (delegated review, 2026-11-01).** TLS is `rustls` 0.23 with the `ring` provider,
> `rustls-platform-verifier` 0.7 for certificate checks and `rcgen` 0.14 for self-signed server
> and test certificates, all through a new L0 crate `euc_tls` owned by the transport spec, which
> telemetry, the QUIC control plane (TRAN-05) and the online client (ONLN-02) share. `aws-lc-rs`
> is banned; switching provider is a reviewed one-line change in `euc_tls`. The platform verifier
> uses the OS trust store rather than a baked-in snapshot (reviews/p3b-crates-tran04-decision.md).

## Everything needed to be fully operational

- **Registry** checked in, with an owner per event.
- **Consent copy** and the per-region crash policy, signed by legal before upload is enabled in that region.
- **Ingest** in each residency region. Events do not leave the region.
- **Symbol publish** step in the packaging pipeline for every shipped build.
- **Dashboard pack** and alert rules for tick p99, crash-free rate, and queue time.
- **Signing key** for config, distinct from the join-token key, rotated on a published schedule.
- **Task sink** in agent-orchestration for `RegressionTask`.
- **Dev default**: `NullSink`, so a developer build does not upload. Local crash reports are diagnostics' files.

### Definition of done

- [ ] P1: reads the local `CrashReport` that diagnostics wrote, with build id. No network required.
- [ ] P3: consented clients upload perf and session events and the local crash reports; crashes symbolicate; remote config flips a test cvar within 60 s.
- [ ] P6: heatmaps, experiments, alerts, and a regression task filed from a sustained tick-budget breach. 150-participant sessions report the 60 Hz histogram. 128 Hz alerts apply only to modes with cap ≤ 48.
- [ ] Schema lint rejects an event that adds an email or IP property.
- [ ] Consent `none` produces zero bytes on the wire. Before the player chooses (`unasked`), the only bytes are a config fetch while a crash report waits and a logged-in client has a residency region, and the minimal crash upload where the signed config and the region's signed policy both allow it.
- [ ] Locked cvars cannot be set by a config document.
- [ ] Agent surface contract tests green.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Ring drop policy, assignment hash stability, signature reject, locked cvar | All branches |
| Property | Same account and experiment id always yield the same variant | 10k ids, zero flips |
| Privacy | Fixture events with forbidden props | Lint fails the build; ingest drops them if they arrive anyway |
| Integration | Emit → batch → ingest → query | Event visible within 5 s in the test store |
| Crash | Minidump from a fixture process | Symbolicated top frame matches the fixture |
| Config | Rollout at 10% | 10% ± 1% of a 10k-account sample |
| Load | 10k clients emitting at 1 Hz | Ingest p99 within budget; no crash drops |
| Alert | Tick histogram p99 over 12 ms for the test window | One `RegressionTask`, no second task until the first closes |

## Implementing with AI

### Task slicing (in order)

1. **Registry, `TelemetryEvent`, `MemorySink`**. Gate: unit tests.
2. **Ring and `BatchingSink`**. Gate: drop-policy test and `bench_emit`.
3. **Read local crash reports (P1)**: find diagnostics' `CrashReport` directories and count them for playtest builds. Gate: a fixture report is found with its build id.
4. **HTTPS uploader and ingest validation**. Gate: integration test.
5. **Consent gate and schema lint**. Gate: privacy tests. Human review on the lint rules.
6. **Remote config signature and apply**. Gate: bad signature ignored; locked cvar rejected.
7. **Experiments**. Gate: property test on the hash.
8. **Heatmap aggregation**. Gate: raw position deleted after the window in the test store.
9. **Alerts and `RegressionTask`**. Gate: one task per open breach.
10. **Symbolication sidecar**. Gate: fixture crash. Human records the vet audit for the new dependencies.

### Invariants

1. `emit` does not allocate and does not block on the network.
2. Consent off means no upload, except a region crash policy that is an explicit document.
3. No raw IP, email, or platform token in stored events.
4. Raw positions live at most 24 h. Queries use cell counts.
5. Locked cvars and economy amounts are not remote-configurable.
6. A breach files one open task, not one per sample.
7. P6 dashboards do not treat 150 players at 128 Hz as healthy.

### Known traps

- Emitting per tick instead of a histogram.
- Putting the account id on every perf event by default.
- Letting a config document set `netcode.max_rewind_ms` or weapon damage.
- Linking the symbolication crates into the game client instead of the ingest sidecar.
- Filing a task that includes a proposed patch. The task is a measurement.

### Human review required

The event registry's privacy annotations, region crash policy, config signing, experiment metrics that touch matchmaking or combat, any new warehouse column, and whether consent is split by purpose (TELE-24).

## Agent surface

Registered under `telemetry.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). Reads need `catalogue.read`. `telemetry.config_publish` is live config, so it needs a human principal and an audit entry (README §4.3); agents prepare documents with `telemetry.config_preview`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `telemetry.query` | `{name, from_s, to_s, region}` | Counts and percentiles | None |
| `telemetry.heatmap` | `{metric, day}` | `Heatmap` | None |
| `telemetry.config_preview` | `{document}` | Validation errors | None |
| `telemetry.config_publish` | `{document}` | `{generation}` | Stores a signed document |
| `telemetry.experiments` | — | Active experiments | None |
| `telemetry.tasks` | `{since}` | Open `RegressionTask` ids | None |

`telemetry.config_publish` refuses locked cvars. It does not apply the document to a live session in progress beyond the normal 60 s poll.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| S | P1–P2 | Reads diagnostics' local crash reports | The P3 mission needs uploads |
| v1 | P3–P5 | Upload (including crash reports), perf, session events, remote config, symbolication | A live 150-participant service |
| v2 | P6 | Experiments, heatmaps, alerts, regression tasks, regional residency. Monitors 60 Hz at 150 players and 128 Hz only for small modes | Flagship concurrency and persistent-world seasons |
| v3 | P7 | The same pipeline at flagship CCU, including the 128 Hz / 150-participant tick in the densest pockets as a monitored budget, and season-long heatmap retention | — |

## Risks and open questions

- **Volume.** Unsampled traces will drown ingest. Mitigation: histograms and 1 Hz perf. Full traces stay a sampled opt-in.
- **AGPL dashboard.** Mitigation: Grafana runs beside the service, not in the game binary. If policy forbids AGPL in the org, swap the dashboard tool without changing events.
- **Consent and crash usefulness.** A region with crashes off will have a blind spot. Mitigation: the local dump still exists on the player's machine for support they opt into.
- **Heatmaps feeling like surveillance.** Mitigation: 128 m cells, 24 h raw retention, no account id on the position event.
- **Consent by purpose (open, for a person).** `Consent` is a ladder and `full` bundles performance, account-linked session analytics and games' own events; GDPR-style consent may need them as separate choices. Whether consent becomes a set of purposes is open (TELE-24, `reviews/kern40-consent-ruling.md`).
- **Proposed:** no new module. Ingest stays `euc_telemetry_svc`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| TEL-D1 | Ring buffer, upload on a background job | The frame and the tick stay inside their budgets | Uploading on the thread that emits |
| TEL-D2 | Registry of event names | Stops agents and gameplay from inventing PII fields | Free-form JSON |
| TEL-D3 | Assignment is a pure hash | A player does not flip variants across sessions | Server-side sticky rows |
| TEL-D4 | Heatmaps are cell counts | Spatial debugging without storing trails | Raw position warehouse |
| TEL-D5 | Locked cvars | Live ops must not retune hit registration or damage by config | Every cvar remotely writable |
| TEL-D6 | One task per open breach | Avoids flooding the agent loop | A task per sample |
| TEL-D7 | Grafana is external | AGPL stays out of the game crate | Embedding a dashboard toolkit |

