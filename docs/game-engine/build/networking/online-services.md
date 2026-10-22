# Online services build spec (`euc_online`)

| | |
|---|---|
| Module spec | [networking/online-services.md](../../modules/networking/online-services.md) |
| Crates | `euc_online` (client SDK and protos), `euc_online_svc` (services); not built |
| Level now | not started |
| Next level | v1 accounts, parties, private sessions and allocation (P3b), co-op (P4), v2 at scale (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. These are services that run outside the game; the engine side is a client SDK.
Running them anywhere public is an outward-facing step a person approves. Settings: 14 keys, none
live.

## Work packages

### ONLN-01 Protos and client stubs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | todo |

**Goal.** Shared proto types and an `OnlineClient` with stubs and a fake in-process server for tests.

**Tests.** The contract test.

**Done when.** `cargo test -p euc_online`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Client SDK has no service dependencies.

### ONLN-02 Accounts and dev auth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ONLN-01 | todo |

**Goal.** Accounts with dev platform auth, profile bytes, data export and deletion.

**Tests.** Login integration; export and delete round trip.

**Done when.** `cargo test -p euc_online -p euc_online_svc`; `cargo run -p xtask -- ci`.

**Review.** No secrets in the repository; dev keys generated locally.

### ONLN-03 Parties and presence

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ONLN-02 | todo |

**Goal.** Parties, invites, presence and block lists.

**Tests.** Invite and block-list tests.

**Done when.** `cargo test -p euc_online_svc`; `cargo run -p xtask -- ci`.

**Review.** Blocked players cannot invite.

### ONLN-04 Private sessions and join tokens

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ONLN-03 | todo |

**Goal.** Private sessions a party creates and joins; join tokens minted for the transport's
`ConnectToken`, so a dedicated server rejects a bad token.

**Tests.** The bad-token rejection test end to end on loopback.

**Done when.** `cargo test -p euc_online_svc -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** Token keys never leave the services.

### ONLN-05 Fleet allocation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | ONLN-04, PKG-03 | todo |

**Goal.** Dedicated servers allocated on a local Agones cluster (`Ready` to `Allocated`) from the
server container image, in two regions for the closed playtest.

**Tests.** Allocation integration on a local cluster.

**Done when.** `cargo test -p euc_online_svc`; the local cluster script runs; `cargo run -p xtask -- ci`.

**Review.** Deploying outside a local cluster is a person's step.

### ONLN-06 Region ping beacons

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ONLN-01 | todo |

**Goal.** Beacons per region that clients ping to pick the best region.

**Tests.** Beacon protocol test.

**Done when.** `cargo test -p euc_online`; `cargo run -p xtask -- ci`.

**Review.** Beacons answer only pings.

### ONLN-07 Co-op sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ONLN-05, TRAN-07 | todo |

**Scope.** Co-op sessions with relays.

**Spec.** Evolution path v1 (P4).

### ONLN-08 Matchmaking, autoscale and cross-play

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ONLN-05 | todo |

**Scope.** Matchmaker with party atomicity, fleet autoscale, 150-participant fill, cross-play.

**Spec.** Task slicing step 4; Evolution path v2.

### ONLN-09 Voice, ledger and enforcement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ONLN-08, ACHT-08, AUD-09 | todo |

**Scope.** Voice SFU and PCM handoff, ledger and match results (idempotent), enforcement consumer,
load tests, agent surface.

**Spec.** Task slicing steps 7 to 10.

### ONLN-10 v3: persistence at flagship scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | ONLN-09 | todo |

**Scope.** Profile, inventory and ledger at scale, the UGC catalogue, platform achievements, sessions
across a server mesh.

**Spec.** Evolution path v3.

## Module rules for implementers

1. No secrets, tokens or keys in the repository.
2. Anything that runs publicly is deployed by a person.
3. Player data export and deletion work from the first version.
