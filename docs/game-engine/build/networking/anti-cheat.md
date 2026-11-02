# Anti-cheat build spec (`euc_anticheat`)

| | |
|---|---|
| Module spec | [networking/anti-cheat.md](../../modules/networking/anti-cheat.md) |
| Crates | `euc_anticheat` (event and case types; the build manifest, attestation and heartbeat bytes, and `IntegrityMonitor`); `euc_anticheat_integrity` (client: `IntegrityProvider`, `DevNull`, `SignedBuild`) |
| Level now | started (ACHT-01, done; ACHT-06, review) |
| Next level | v1 server validation (P3b), v2 models and review (P6), v3 (P7) |
| Checked against | `main` at `0cc707a5` |

## Where the code stands

- `euc_anticheat`: violation events, review cases and their state machine in a `CaseBook`,
  enforcement requests, RON case files, the settings read by key and `anticheat.*` gauges
  (ACHT-01, done).
- `euc_anticheat::integrity`: `BuildDigest`, the versioned `BuildManifest` with its manifest id,
  the 98-byte `Attestation` and 5-byte `Heartbeat`, and the server's clock-free
  `IntegrityMonitor` over a set of `AcceptedManifests`, with `accept_dev` only in `tools` builds
  (ACHT-06, review).
- `euc_anticheat_integrity` (client): `IntegrityProvider`, `DevNull` and `SignedBuild` (ACHT-06,
  review).
- **Missing:** validators, the visibility policy, line of sight, integrity on the wire (ACHT-10),
  detection, the agent surface. Settings: 7 keys, none live.

## Work packages

### ACHT-01 Event and case types

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** `euc_anticheat` (L4) with violation events, the case state machine, metrics and settings.

**Tests.** Case state machine unit tests.

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Server-only code builds without client features.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### ACHT-02 Movement and fire-rate validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, GAME-14 | todo |

**Goal.** Validators check movement speed per mode and fire rate against gameplay's published limits.

**Tests.** Injected-fault integration tests (speed hack, rapid fire) are caught; clean bots are not.

**Done when.** `cargo test -p euc_anticheat -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** No false positives in a 10-minute bot soak.

### ACHT-03 Visibility policy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, REPL-14 | todo |

**Goal.** A `RelevancyPolicy` that withholds entities a client cannot see or hear (with margins), to
blunt wallhacks.

**Tests.** A client never receives an entity the policy drops.

**Done when.** `cargo test -p euc_anticheat -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Margins prevent pop-in at corners.

### ACHT-04 Input and RPC validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, REPL-05 | todo |

**Goal.** Rate and shape checks on input frames and RPCs.

**Tests.** A flood does not move the server tick by more than 2%.

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** Validators are cheap enough for every packet.

### ACHT-05 Line-of-sight sampler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, PHYS-08 | todo |

**Goal.** Sampled line-of-sight checks on rewound views for hits and aim.

**Tests.** The destroyed-cover fixture.

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** Sampling rate within the tick budget.

### ACHT-06 Signed build attestation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01 | review |

**Goal.** An optional signed-build digest and heartbeat (`SignedBuild`). Vendor plugins come later
with a person's review.

**Tests.** Integrity tests.

**Done when.** `cargo test -p euc_anticheat -p euc_anticheat_integrity`;
`cargo test -p euc_anticheat --features tools`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No vendor SDK added; off in dedicated-server builds.

**Built.** Expanded and ruled in `reviews/acht06-expansion.md` and
`reviews/acht06-expansion-review.md` (delegated review, 2026-11-02, with the architect sign-off on
the `layers.ron` row and peer edge and the security sign-off on `euc_anticheat*`). The shared side
is `euc_anticheat::integrity` (no file IO); the client side is the new `euc_anticheat_integrity`
(L4, `side = "client"`). No vendor SDK, no `VendorPlugin`, no key and no new third-party crate;
neither setting goes live (ACHT-10). Tests: `euc_anticheat/tests/integrity.rs` (26, plus 2 with
`tools`) and `euc_anticheat_integrity/tests/signed_build.rs` (11). `xtask check-deps` passes the
layer and side checks, and `xtask check-server` passes, so no shared or server closure reaches the
client crate. Still to do: carrying the bytes (ACHT-10); packaging writing `integrity.ron` from
`PackageManifest` and PKG-03 placing the accepted manifests in the server image, which the
packaging build spec does not list yet.

### ACHT-07 Feature rows and the model walker

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ACHT-05 | todo |

**Scope.** Feature extraction and a model walker scoring cases. Gate: score bench and the labelled set.

**Spec.** Task slicing step 7.

### ACHT-08 Review, reports and enforcement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | ACHT-07 | todo |

**Scope.** Review cases, player reports, `anticheat.*` tools, enforcement events for online services. `SubjectId::Account` widens to `u128`, the online services' opaque random `AccountId`, with a `CASE_FILE_VERSION` bump; only reviewed builds exist, so no migration is needed. Do it earlier if ACHT-01 is reopened (`reviews/onln01-pr282-review.md`, follow-up F2).
`EnforcementAction` gains a lift request that carries the sanction's globally unique case
reference, so a person can overturn any restriction or ban (`reviews/acht01-pr276-review.md`,
C2) and online services can purge sanction holds for it (ONLN-12).

**Spec.** Task slicing steps 8 and 9.

### ACHT-09 v3: mesh-wide cases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | ACHT-08, REPL-16 | todo |

**Scope.** Checks inside the 6 ms 128 Hz tick at 150 players; case identity and sanctions across shards.

**Spec.** Evolution path v3.

### ACHT-10 Integrity on the wire

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-06, REPL-03 | todo |

**Scope.** Send the attestation and heartbeats as anti-cheat messages on a reliable channel
after replication's `Hello` passes. The server calls `connect` there, runs the monitor in its
loop, acts on `disconnect`, and tells the client why before disconnecting, so the player can be
told to repair the install. Carry the server's `heartbeat_s` to the client. The game client
runs `SignedBuild::from_files` on a background job. Make `anticheat.integrity_required` and
`anticheat.heartbeat_s` live. Tests: the spec's integrity row end to end on loopback (tampered
manifest, missing heartbeat: disconnect in competitive; no disconnect in PIE).

**Spec.** How it works, Integrity; task slicing step 6.

## Module rules for implementers

1. The server validates; the client is never trusted.
2. Bots are held to the same checks as players.
3. Detection and enforcement changes get a person's review.
