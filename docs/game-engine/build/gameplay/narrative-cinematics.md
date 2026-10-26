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
  scrolls and pages, and `End::Choice` with `TextBox::choice` and `answer` (NARR-01, review).
- `conversation`: `DialogueGraph` lines, choices and events, `DialogueRunner` with subtitles, voice
  ids and barks with cooldowns (NARR-04, review).
- `quest`: `QuestSource` RON cooked to `QuestGraph` with a cycle check and the `.mqst` file;
  `MissionJournal` with a dirty queue, gates, branches, checkpoints and closed-enum effects
  (NARR-02, review).
- `quest` checkpoint snapshots and `MissionJournal::restore`; the versioned journal save blob,
  keyed by authored ids so it loads into a patched mission, and `save::JournalSaves`,
  gameplay's `SaveParticipant`, which finds each save's mission graph (NARR-03, review).
- `tracks`: animation, sound, music, subtitle and gameplay-effect tracks, spline camera rails,
  and skips that land on the played-through state (NARR-05, review).
- `runner::MissionRunner` and the `narrative_*` agent surface behind `tools` (NARR-06, review).
- `mission`: missions in the world, fail rules and retry (GAME-11, review; the WP is in the
  gameplay framework's build spec).
- **Missing:** game-defined tracks. Settings: 9 keys, 2 live.

## Work packages

### NARR-01 Dialogue that ends in a choice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### NARR-02 Missions, objectives and the journal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REFL-02 | review |

**Goal.** `Mission`, `Objective` and `QuestGraph` assets with a cook and cycle check; a journal with a
dirty queue that evaluates gates and emits effects as events.

**Tests.** Cook unit tests; the journal property test against a naive model.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** No dependency on `euc_script` or `euc_audio` (module spec rule).

### NARR-03 Journal saves and checkpoints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | review |

**Goal.** The journal saves through gameplay's `SaveParticipant` and restores at checkpoints.

**Tests.** The restore golden.

**Done when.** `cargo test -p euc_narrative -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Save format versioned.

### NARR-04 Dialogue runner, barks and subtitles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-01 | review |

**Goal.** Spoken lines with speakers, barks with cooldowns, and `SubtitleLine` events the UI shows,
with sound events posted through ids (no mixer dependency).

**Tests.** The integration mission; bark cooldown tests.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Uses `euc_audio_types` ids only.

### NARR-05 Sequencer tracks and spline cameras

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MATH-04 | review |

**Goal.** Animation, audio, subtitle and event tracks beside camera shots, spline cameras, skip, for
the slice's ending beat.

**Tests.** `bench_sequence`; skip lands on the same state as playing through.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Sequences are deterministic on the tick.

### NARR-06 Mission runner and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | review |

**Goal.** `narrative.*` tools (read the journal, set flags, skip to a checkpoint) and a mission runner
that plays a sample mission headless with bots.

**Tests.** Contract tests; one full sample mission.

**Done when.** `cargo test -p euc_narrative -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Setting flags is a debug-only tool.

### NARR-07 Replication hints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NARR-02, REPL-04 | todo |

**Goal.** The journal replicates objective state to clients with late-join catch-up.

**Tests.** The late-join test.

**Done when.** `cargo test -p euc_narrative -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Servers own mission state.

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

## Module rules for implementers

1. Game words come from the game (its pack or its own assets), never from engine code.
2. No dependency on `euc_audio` or `euc_script`.
3. Servers own mission state; clients show it.
