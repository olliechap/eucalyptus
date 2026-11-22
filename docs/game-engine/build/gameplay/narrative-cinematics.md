# Narrative and cinematics build spec (`euc_narrative`)

| | |
|---|---|
| Module spec | [gameplay/narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) |
| Crates | `euc_narrative` (L4) |
| Level now | S: camera sequences and text-box dialogue |
| Next level | dialogue choices (M1), missions, journal and the sequencer for the 3D slice (P3a), replication hints (P3b), races (P4), v2 (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- Camera `Sequence` (shots, blends, cuts, checkpoints) and `Sequencer`; `CameraBeat`.
- `dialogue`: `Dialogue` lines with breaks and ends, `{PLAYER}`-style fills, `TextBox` that types,
  scrolls and pages, and `End::Choice` with `TextBox::choice` and `answer` (NARR-01, done).
- `conversation`: `DialogueGraph` lines, choices and events, `DialogueRunner` with subtitles, voice
  ids and barks with cooldowns (NARR-04, done).
- `quest`: `QuestSource` RON cooked to `QuestGraph` with a cycle check and the `.mqst` file;
  `MissionJournal` with a dirty queue, gates, branches, checkpoints and closed-enum effects
  (NARR-02, done).
- `quest` checkpoint snapshots and `MissionJournal::restore`; the versioned journal save blob,
  keyed by authored ids so it loads into a patched mission, and `save::JournalSaves`,
  gameplay's `SaveParticipant`, which finds each save's mission graph (NARR-03, done).
- `tracks`: animation, sound, music, subtitle and gameplay-effect tracks, spline camera rails,
  and skips that land on the played-through state (NARR-05, done).
- `runner::MissionRunner` and the `narrative_*` agent surface behind `tools` (NARR-06, done).
- `mission`: missions in the world, fail rules and retry (GAME-11, review; the WP is in the
  gameplay framework's build spec).
- `net`: the journal's wire form `NetJournal` on one replicated entity of a global class, the
  server's `narrative.replicate_journal` system, and a client's `narrative.follow_journal` system
  and read-only `ReplicatedJournal` (NARR-07, review).
- **Missing:** game-defined tracks. Settings: 9 keys, 2 live.

## Work packages

### NARR-01 Dialogue that ends in a choice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A `Dialogue` can end in a question: a yes/no or a short list of options, with a default and
a cancel answer; the text box holds open, a menu cursor picks, and the answer comes back to the
caller.

**Read first.** `src/dialogue.rs`; `euc_ui::MenuCursor`.

**API.** `End::Choice { options: Vec<ChoiceText>, default: usize, cancel: Option<usize> }`;
`TextBox::choice(&self) -> Option<ChoiceView>`; `TextBox::answer(&mut self, input) -> Option<usize>`.
Option text comes from the caller (a game reads it from its pack by label); the engine has no
literal words.

**Steps.** 1. The type and state machine. 2. Rendering data for the options (rows and cursor), which
games draw.

**Tests.** `choice_returns_selected_index`, `cancel_returns_cancel_option`, `default_selected_first`,
and a headless test that a yes/no answers through the new path.

**Done when.** `cargo test -p euc_narrative -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** No game text in the engine; tests use generated lines.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A9; record `reviews/done-sweep/NARR-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NARR-02 Missions, objectives and the journal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REFL-02 | done |

**Goal.** `Mission`, `Objective` and `QuestGraph` assets with a cook and cycle check; a journal with a
dirty queue that evaluates gates and emits effects as events.

**Tests.** Cook unit tests; the journal property test against a naive model.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** No dependency on `euc_script` or `euc_audio` (module spec rule).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A9; record `reviews/done-sweep/NARR-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NARR-03 Journal saves and checkpoints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | done |

**Goal.** The journal saves through gameplay's `SaveParticipant` and restores at checkpoints.

**Tests.** The restore golden.

**Done when.** `cargo test -p euc_narrative -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Save format versioned.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A4; record `reviews/done-sweep/NARR-03.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### NARR-04 Dialogue runner, barks and subtitles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-01 | done |

**Goal.** Spoken lines with speakers, barks with cooldowns, and `SubtitleLine` events the UI shows,
with sound events posted through ids (no mixer dependency).

**Tests.** The integration mission; bark cooldown tests.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Uses `euc_audio_types` ids only.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A6; record `reviews/done-sweep/NARR-04.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### NARR-05 Sequencer tracks and spline cameras

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MATH-04 | done |

**Goal.** Animation, audio, subtitle and event tracks beside camera shots, spline cameras, skip, for
the slice's ending beat.

**Tests.** `bench_sequence`; skip lands on the same state as playing through.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Sequences are deterministic on the tick.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6; record `reviews/done-sweep/NARR-05.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### NARR-06 Mission runner and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | done |

**Goal.** `narrative.*` tools (read the journal, set flags, skip to a checkpoint) and a mission runner
that plays a sample mission headless with bots.

**Tests.** Contract tests; one full sample mission.

**Done when.** `cargo test -p euc_narrative -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Setting flags is a debug-only tool.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B3 (sample, passed); record `reviews/done-sweep/NARR-06.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### NARR-07 Replication hints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NARR-02, REPL-04, REPL-06, REPL-10 | review |

**Goal.** The journal replicates objective state to clients with late-join catch-up.

**Tests.** The late-join test.

**Done when.** `cargo test -p euc_narrative -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Servers own mission state.

**Built.** `euc_narrative::net`, with `euc_narrative` now depending down on `euc_replication` and
`euc_transport` (L4 on L3 and L2; no `layers.ron` change).
- The journal is a resource that evaluates the graph, so it is not itself the replicated
  component. `NetJournal` is its progress on the wire: the mission id, the cooked graph's content
  hash, the mission state, the last checkpoint, the sequence tick, and `NetObjectives`, each
  objective's state (2 bits) and count (16 bits) in the graph's objective order behind a 7-bit
  length. The codec has no collections, so the list is fixed at `MAX_NET_OBJECTIVES` (64) with a
  hand-written codec on the field type; the component's own codec is derived, as the registry
  requires. A full journal is at most 1,755 bits (220 bytes).
- `#[replicated(stream = event, condition = All)]`, on one entity of the global class
  `mission_journal` (`register_replication` registers both): every client gets the latest
  journal on the reliable stream wherever it stands, and a late joiner gets it with the entity's
  spawn. The event stream sends the whole value when anything changed, so `sequence_tick` must
  stay a value that changes rarely (a start tick); nothing in the engine advances it yet, and a
  WP that makes it a running counter must move it off this component.
- Server: `add_journal_replication` adds `narrative.replicate_journal`, which spawns the entity
  while a `MissionJournal` resource exists, rewrites `NetJournal` only when progress changed, and
  despawns it when the mission goes. A mission with more than 64 objectives is not sent at all:
  `JournalReplication::error` says why, `refused` counts it, and one `tracing::warn!` names the
  mission and its objective count. The cap is checked once per mission and graph, not every tick.
- Neither system allocates on a tick with nothing to do (module invariant 7): they borrow their
  resources, and the client's system keeps its query. `tests/journal_net_alloc.rs` counts 600
  idle ticks against the schedule's own allocations, on the server (no mission, an unchanged
  mission, after a change, a refused mission) and on a client (no journal, a resolved one, an
  unresolved one).
- On the wire: one change sends the whole value once, 55 bytes for the three-objective test
  mission and at most 220 bytes, plus replication's message header. At most one such message
  goes out a tick, so a counted objective that changed every tick would cost about 230 B × 60 Hz
  ≈ 13.8 KB/s against P3's average of 24 KB/s a client; objective changes are event-driven and
  rare, well under 1 KB/s.
- Client: `add_journal_follow` adds `narrative.follow_journal`, which resolves the proxy against
  the client's own cooked graph into the `ReplicatedJournal` resource (state, objectives with
  the graph's ids, text and needs, checkpoint, sequence tick). A client whose graph hash differs
  or that has no graph gets `JournalSync::GraphMismatch` or `UnknownMission` and no view, and is
  resolved again every tick until its copy of the mission is the server's. Clients
  hold no `MissionJournal`, never evaluate the graph, and send nothing to the server here.
- Tests: `tests/journal_net.rs` runs a server and clients on a loopback network through the
  replication cores in spatial relevancy: the late-join test (a client joins after two objectives
  and a checkpoint and holds exactly the server's journal, then both follow the mission to its
  end); the same over 20% loss with 80 ms latency and jitter on eight seeds, with progress made
  while the joiner connects; a retry, the mission ending and a new one starting; a patched and a
  missing client graph; a graph that loads after the journal arrived; a second
  `add_journal_replication`; and the cap at exactly 64, with the refusal's count and warning. The late joiner joins a journal entity
  that has been dormant for five seconds. Unit tests cover the list codec at every
  length, refused lengths, and 10,000 seeded byte strings. Hand mutations of `net.rs`
  (24) were each caught.
- Not built: branch answers (`choices`), the active dialogue line id, and the mission system
  adding replication by itself (the game's server setup calls `add_journal_replication` after
  `add_mission_system`).
- Provisional on: REPL-06 (the global relevancy class `mission_journal` uses) and REPL-10 (join in
  progress, which delivers the journal to a late joiner), both at review
  (`reviews/done-sweep/batch15-ruling-c.md` C8).

### NARR-08 Race and challenge definitions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NARR-02, WPART-04 | todo |

**Scope.** Race and challenge assets; sequences as streaming sources so cinematics prefetch.

**Spec.** Evolution path S (P4); task slicing step 5.

### NARR-09 Branching dialogue, overrides and VO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NARR-04, WPART-10 | todo |

**Scope.** Full graphs, VO, population and data-layer overrides that pop on skip and fail.

**Spec.** Task slicing step 6; Evolution path v2.

### NARR-10 Phone and pager messages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09 | todo |

**Scope.** Message threads delivered by missions, shown by UI widgets.

**Spec.** Evolution path v2.

### NARR-11 Dynamic slots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09, BEH-15 | todo |

**Scope.** Lines filled through behaviour's gated intent layer with fallbacks and journalled line ids.
Gate: the safety set.

**Spec.** Task slicing step 7.

### NARR-12 Live-delivered boards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | NARR-10, TELE-05 | todo |

**Scope.** Weekly boards and pager events delivered live as extra assets.

**Spec.** Evolution path v2 (P6).

### NARR-13 v3: per-player journals and resumable cinematics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | NARR-12 | todo |

**Scope.** Per-player journals, interruption and resume of cinematics, mission packs on a persistent
world.

**Spec.** Evolution path v3.

### NARR-14 Journal replication follow-ups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NARR-07 | todo |

**Scope.** The non-blocking notes from the delegated review of NARR-07 (PR #436):
- A test that a client which writes its proxy `NetJournal`, or sends a raw `EventState` for the
  journal entity, leaves the server's journal unchanged and is refused (N1).
- A high class priority for `mission_journal`, so a late joiner in a large join has the journal
  early in its catch-up queue (N2).
- `narrative_validate` warns when a mission has more than `MAX_NET_OBJECTIVES` objectives, so the
  bound shows at authoring time (N3).
- If `euc_replication` re-exports `NetCodec`, `BitReader` and `BitWriter`, use the re-export and
  drop `euc_narrative`'s direct `euc_transport` edge (N5).
- `NetObjectives::get` and `encode` treat a `len` above `MAX_NET_OBJECTIVES` as invalid rather than
  indexing past the arrays (a reflected value can carry one; `reviews/done-sweep/batch15-ruling-c.md` C8).

**Spec.** Data formats and schemas, the NARR-07 Resolution.

### NARR-15 Neutral text in the token-fill test

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Scope.** The test `names_in_braces_are_filled_and_unknown_ones_stay`
(`euc_narrative/src/dialogue.rs`:553 to 557) fills `{PLAYER}` with a game's default player name
and copies that game's opening text, which module rule 1 and AGENTS.md keep out of the engine,
tests included. Replace the fixture with neutral generated text (for example `"{PLAYER} waits by
{NOBODY}'s {"` filled with `"Player 1"`), keeping the test's assertion of filled and unfilled
tokens. The text predates NARR-01 (it came with an earlier side game's import). Off the gate.
Filed by the NARR-01 done ruling (`reviews/done-sweep/batch2-ruling-a.md` A9).

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (dialogue).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Built (review).** The token-fill test uses neutral text: `"{PLAYER} waits by {NOBODY}'s {"` filled with `"Player 1"`, with the same filled and unfilled assertions.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B2 (sample, passed; built in 96af1d93), with the Done when line added; record `reviews/done-sweep/NARR-15.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

## Module rules for implementers

1. Game words come from the game (its pack or its own assets), never from engine code.
2. No dependency on `euc_audio` or `euc_script`.
3. Servers own mission state; clients show it.
