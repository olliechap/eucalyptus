# Narrative and cinematics build spec (`euc_narrative`)

| | |
|---|---|
| Module spec | [gameplay/narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) |
| Crates | `euc_narrative` (L4) |
| Level now | S: camera sequences and text-box dialogue |
| Next level | dialogue choices (M1), missions, journal and the sequencer for the 3D slice (P3a), replication hints (P3b), races (P4, NARR-08 at review), v2 (P5), v3 (P7) |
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
- `challenge`: races and challenges as data (`.mchal`: gates in order or any order, laps, a
  grid, a countdown, a time limit gates extend, a leash, win conditions, tiers and reward hooks),
  `ChallengeRun` on the fixed tick, `ChallengeResult` bytes and `ChallengeRecords` in saves, and
  the `narrative.challenge` system; `stream`: sequences as streaming sources (NARR-08, review).
- **Missing:** game-defined tracks. Settings: 11 keys, 4 live.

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
| P4 | M | NARR-02, WPART-04 | done |

**Goal.** A race or challenge is a data asset, evaluated deterministically on the fixed tick: a
course of gates (crossed in order over laps, or collected in any order), a start grid, a
countdown, a time limit that gates can extend, a leash, game-defined fail rules, a win
condition, time tiers, and reward hooks that are quest effects and quest events. One asset
format serves a single time trial, a lapped race against bots and an open-world chain of events
that missions start and wait on. What a run produced is a `ChallengeResult`, a versioned,
compact blob that saves (through gameplay's `SaveParticipant`) and a later leaderboard can carry.
Beside it, a sequence becomes a streaming source, so a cinematic's cells load ahead of its cuts.

**Read first.** Module spec: Evolution path S (P4), task slicing step 5, What to build items 10
and 11, "Tick and frame split", invariants 1, 2 and 4, NAR-D1 and NAR-D2. World partition spec:
streaming sources and the planner; build spec WPART-04 and WPART-05 (`StreamingSource`,
`MotionModel::Scripted`, `future`, `SourcePriority::Cinematic`, `lookahead_samples`).
Gameplay-framework build spec GAME-15 (race rules land there as the game-mode side) and
`euc_gameplay/src/save.rs` (`SaveParticipant`). `euc_narrative/src/quest.rs` (`QuestKey`,
`QuestEffect`, `QuestEvent`), `mission.rs` (how a system feeds the journal), `save.rs`
(`JournalSaves`), `lib.rs` (`Sequence::camera_on`, `Sequencer`), `tracks.rs` (`CameraRail`).
`euc_math/src/det.rs` (`soft::sin64`, `soft::cos64`). `euc_world/src/planner.rs`.

**Change.** `euc_narrative`: new `src/challenge.rs` (the asset and its cook),
`src/challenge/run.rs` (the evaluator), `src/challenge/result.rs` (results, their bytes and the
records save), `src/challenge/system.rs` (the ECS system), `src/stream.rs` (sequences as
streaming sources); exports in `src/lib.rs`; a dependency on `euc_world` (L3, downward; the
module spec already lists world-partition). Tests `tests/challenge.rs`,
`tests/challenge_result.rs`, `tests/sequence_stream.rs`, golden `tests/golden/time_trial.mchr`.
Settings in `narrative-cinematics.settings.ron`. No other crate changes.

**API.**

```rust
// challenge.rs
pub const CHALLENGE_VERSION: u16 = 1;
pub const MAX_RACERS: usize = 64;          // a data limit, not a setting
pub const MAX_GATES: usize = 4096;
pub struct ChallengeId(pub QuestKey);      // the asset's authored name, hashed
pub enum GateOrder { Sequential, AnyOrder }
pub enum GateShape {
    Plane { yaw_deg: f64, pitch_deg: f64, half_width_m: f64, half_height_m: f64 },
    Cylinder { radius_m: f64, half_height_m: f64 },
}
pub struct GateSource { pub position: [f64; 3], pub shape: GateShape, pub bonus_s: f64 }
pub struct GridSlot { pub position: [f64; 3], pub yaw_deg: f64 }
pub struct Leash { pub distance_m: f64, pub grace_s: f64 }
pub enum WinCondition { Finish, Place { at_most: u32 }, Time { under_s: f64 } }
pub struct Tier { pub name: QuestKey, pub time_s: f64 }
pub enum RewardOn { Win, Lose, Finish, Tier(QuestKey), PlaceAtMost(u32) }
pub struct Reward { pub on: RewardOn, pub effect: QuestEffect }
pub struct ChallengeSource {                // `.mchal` RON
    pub version: u16, pub name: String, pub title: LocKey,
    pub order: GateOrder, pub laps: u32, pub gates: Vec<GateSource>,
    pub grid: Vec<GridSlot>, pub countdown_s: f64,
    pub time_limit_s: Option<f64>, pub leash: Option<Leash>,
    pub win: WinCondition, pub tiers: Vec<Tier>, pub rewards: Vec<Reward>,
    pub on_win: Option<QuestKey>, pub on_lose: Option<QuestKey>,
}
impl ChallengeSource {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError>;
    pub fn to_ron(&self) -> Result<String, NarrativeError>;
    pub fn cook(&self) -> Result<Challenge, NarrativeError>;
}
pub struct Gate { /* centre, unit forward/right/up, extents, bonus */ }
pub struct Challenge { /* cooked; immutable */ }
impl Challenge {
    pub fn id(&self) -> ChallengeId;
    pub fn course_hash(&self) -> [u8; 32];  // blake3 of the cooked course and rules
    pub fn source(&self) -> &ChallengeSource;
    pub fn gates(&self) -> &[Gate];
    pub fn grid_pose(&self, slot: u16) -> Option<(WorldPos, f32)>;  // position, yaw radians
    pub fn start_source(&self) -> StreamingSource;                    // the grid, for prefetch
    pub fn outcome_rewards(&self, result: &RacerResult, won: bool, tier: Option<u8>,
        out: &mut Vec<QuestEffect>);
}

// challenge/run.rs
pub struct RaceTime(pub u64);              // 1/65536 of a tick since the start
impl RaceTime { pub fn from_secs(s: f64, tick_hz: u32) -> Self; pub fn as_secs(self, tick_hz: u32) -> f64;
                pub fn as_millis(self, tick_hz: u32) -> u64; }
pub enum RunPhase { Countdown, Running, Ended }
pub enum OutReason { TimeLimit, Leash, Retired, Unfinished, Rule(QuestKey) }
pub enum RacerStatus { Racing, Finished { place: u32, time: RaceTime }, Out { reason: OutReason, at: RaceTime } }
pub enum ChallengeEvent {
    Countdown { seconds_left: u32 }, Go,
    Gate { slot: u16, gate: u32, lap: u32, time: RaceTime },
    Lap { slot: u16, lap: u32, time: RaceTime },
    LeashWarning { slot: u16 },
    Finished { slot: u16, place: u32, time: RaceTime },
    Out { slot: u16, reason: OutReason },
    Ended { won: bool, tier: Option<u8> },
}
pub struct Standing { pub slot: u16, pub status: RacerStatus, pub lap: u32, pub gates: u32 }
pub struct ChallengeRun { /* … */ }
impl ChallengeRun {
    pub fn new(challenge: Arc<Challenge>, racers: u16, subject: u16, tick_hz: u32)
        -> Result<Self, NarrativeError>;
    pub fn tick(&mut self, positions: &[WorldPos]) -> Result<(), NarrativeError>;
    pub fn fail(&mut self, slot: u16, rule: QuestKey);
    pub fn retire(&mut self, slot: u16);
    pub fn end(&mut self);                 // racers still going are Unfinished
    pub fn phase(&self) -> RunPhase;
    pub fn elapsed(&self) -> RaceTime;
    pub fn status(&self, slot: u16) -> Option<RacerStatus>;
    pub fn time_left(&self, slot: u16) -> Option<RaceTime>;
    pub fn next_gate(&self, slot: u16) -> Option<u32>;
    pub fn standings(&self, out: &mut Vec<Standing>);
    pub fn drain_events(&mut self, out: &mut Vec<ChallengeEvent>);
    pub fn result(&self) -> Option<ChallengeResult>;   // once Ended
}

// challenge/result.rs
pub const CHALLENGE_RESULT_VERSION: u16 = 1;
pub enum ResultStatus { Finished { place: u32, time: RaceTime }, Out { reason: OutReason, at: RaceTime } }
pub struct RacerResult { pub slot: u16, pub status: ResultStatus, pub laps: Vec<RaceTime>, pub splits: Vec<RaceTime> }
pub struct ChallengeResult {
    pub challenge: ChallengeId, pub course_hash: [u8; 32], pub tick_hz: u32,
    pub subject: u16, pub won: bool, pub tier: Option<u8>, pub racers: Vec<RacerResult>,
}
impl ChallengeResult {
    pub fn to_bytes(&self) -> Vec<u8>;                 // magic "MCHR", version, body, blake3
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError>;  // never panics
    pub fn subject_result(&self) -> Option<&RacerResult>;
    pub fn beats(&self, other: &ChallengeResult) -> bool;
    pub fn rewards(&self, challenge: &Challenge, out: &mut Vec<QuestEffect>);
}
pub const RECORDS_SAVE_KEY: &str = "narrative.challenge_records";
pub struct ChallengeRecords { /* best result per challenge, BTreeMap */ }
impl ChallengeRecords { pub fn offer(&mut self, result: ChallengeResult) -> bool; pub fn best(&self, id: ChallengeId) -> Option<&ChallengeResult>;
                        pub fn iter(&self) -> impl Iterator<Item = &ChallengeResult>; }
pub struct ChallengeRecordSaves;           // SaveParticipant for ChallengeRecords

// challenge/system.rs
pub const CHALLENGE_SYSTEM: &str = "narrative.challenge";
pub struct Racer { pub slot: u16, pub position: WorldPos }   // Component, written by the game
pub struct ActiveChallenge { pub run: ChallengeRun }         // Resource
pub fn add_challenge_system(world: &mut World);
pub fn start_challenge(world: &mut World, run: ChallengeRun);

// stream.rs
pub struct CinematicStreaming { pub anchor: WorldPos, pub lookahead_s: f64, pub step_s: f64, pub radius_scale: f32 }
impl CinematicStreaming { pub fn from_settings(values: &Resolved) -> Self;
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self; pub fn at(self, anchor: WorldPos) -> Self; }
impl Sequence { pub fn streaming_source(&self, t: f64, how: &CinematicStreaming) -> StreamingSource; }
impl Sequencer { pub fn streaming_source(&self, how: &CinematicStreaming) -> Option<StreamingSource>; }
```

**Steps.**
1. The asset. `ChallengeSource` is versioned RON (`.mchal`). The cook refuses a newer version,
   an empty name, no gates or more than `MAX_GATES`, `laps` of 0, more than one lap in
   `AnyOrder`, a grid longer than `MAX_RACERS`, any non-finite number, a non-positive extent or
   leash distance, a negative countdown, bonus or grace, a time limit of 0 or less, a time win
   of 0 or less, a `Place` of 0, tiers that are not strictly faster first, a `Tier` reward
   naming no tier, and a pitch outside ±89°. Angles turn into unit vectors at cook time with
   `det::soft::sin64` and `cos64`, so every platform cooks the same bits; the evaluator then
   uses only `+ - * /` and `sqrt`. Yaw follows gameplay's convention (yaw 0 faces −Z, Y up).
   `course_hash` is the blake3 of the cooked course and rules in a fixed byte order, so two
   results compare only when their hashes match.
2. Gates. A `Plane` gate is a rectangle crossed in its facing direction: the segment from a
   racer's last position to this tick's goes from behind the plane to on or in front of it, and
   the crossing point is within the half extents. A `Cylinder` is entered from outside to
   inside, from any side, at the first point of the segment inside it. Either way the fraction
   along the segment gives a sub-tick time, so two racers who cross in the same tick are ranked
   by where they crossed. A racer standing still on a gate crosses nothing.
3. Order. `Sequential`: only the next gate counts; crossing a later one does nothing (so a
   start/finish line behind the grid is ignored on the way out). The last gate closes a lap,
   and the last lap's last gate is the finish. Several gates in one tick are taken in order
   along the segment. `AnyOrder`: any gate not yet taken counts, the earliest along the
   segment first, and the last one taken is the finish.
4. Time. `RaceTime` counts 1/65536 of a fixed tick from "go", an integer, so it orders and
   serialises exactly and never depends on frame time; results carry `tick_hz` to turn it
   into seconds. The countdown runs `ceil(countdown_s × tick_hz)` ticks with a `Countdown`
   event at each whole second left, then `Go`. Positions during the countdown are only
   remembered (false starts are the game's, through `fail`). The time limit is
   `time_limit_s` plus the bonus of every gate the racer took; a racer whose clock passes it
   is `Out(TimeLimit)`.
5. Leash. With a `Leash`, a racer farther than `distance_m` from its next gate (in
   `AnyOrder`, the nearest gate not taken) starts its grace (`LeashWarning`); back inside, the
   grace resets; out for longer than `grace_s`, it is `Out(Leash)`.
6. Ending. Places go by finish time, then slot. The run ends when no racer is still racing, or
   when the game calls `end` (racers still going are `Out(Unfinished)`). Then the subject's
   outcome is worked out: `Finish` wins on finishing, `Place` on finishing at or above it,
   `Time` on finishing under it; `tier` is the fastest tier its time beats; `Ended` carries
   both. Every racer is handled in slot order and every event is pushed in a fixed order,
   so the same positions give the same events and the same result bytes.
7. Results. `ChallengeResult` holds the challenge id, course hash, tick rate, the subject and
   its outcome, and per racer its status, lap times and the split at every gate. `to_bytes` is
   magic `MCHR`, the version, the body in little-endian fixed order and the blake3 of the body;
   `from_bytes` refuses damage, a newer version, a hash mismatch, trailing bytes and lists over
   their bounds, and never panics. `ChallengeRecords` keeps the best result per challenge for
   the subject (a win beats a loss, then a finish beats a non-finish, then the faster time);
   `ChallengeRecordSaves` writes it into a save as the count and each result's bytes.
8. The system. `narrative.challenge` reads the `ActiveChallenge` resource and every `Racer`
   component (sorted by slot; a slot with no racer keeps its last position), ticks the run,
   sends each `ChallengeEvent` as an ECS event, and on `Ended` sends the subject's reward
   effects as `QuestEffect` events (`ChallengeResult::rewards`, in authored order), its
   `on_win` or `on_lose` as `QuestEvent::Event`, so a mission can wait on a race, and offers
   the result to `ChallengeRecords` when there is one.
9. Sequences as streaming sources. `Sequence::streaming_source(t, how)` builds a
   `StreamingSource` with `SourcePriority::Cinematic` and `MotionModel::Scripted` at the
   camera's position at `t` (relative to `how.anchor`, since sequence positions are local),
   with `future` sampled every `step_s` up to `lookahead_s` ahead and at every cut and rail
   start in that window, so a shot's cells are asked for before the cut. `t` before the
   sequence plays (0) is the prefetch: a game spawns the source before it calls `play`.
   `Sequencer::streaming_source` is the same at the sequencer's time.

**Tests.** `tests/challenge.rs`: `a_time_trial_finishes_through_every_gate_in_order`,
`a_later_gate_does_not_count_before_the_next`, `laps_close_on_the_last_gate_and_the_finish_is_the_last_lap`,
`a_start_line_behind_the_grid_is_not_a_lap`, `any_order_takes_every_gate_and_finishes_on_the_last`,
`a_plane_gate_counts_only_in_its_facing_direction`, `a_cylinder_counts_from_any_side`,
`two_gates_in_one_tick_are_taken_in_order`, `same_tick_finishes_are_placed_by_where_they_crossed`,
`the_countdown_counts_seconds_then_goes`, `the_time_limit_fails_a_slow_racer_and_bonuses_extend_it`,
`the_leash_warns_then_fails`, `a_game_rule_fails_a_racer`, `end_marks_racers_still_going_unfinished`,
`win_conditions_and_tiers`, `rewards_follow_the_outcome`,
`the_cook_refuses_bad_sources` (every refusal in step 1), `the_cook_is_the_same_bits_twice`
(and `course_hash` changes with a gate), `same_positions_give_the_same_events_and_bytes`
(400 seeded random courses and paths, run twice), `the_system_sends_events_rewards_and_quest_events`
(a mission waits on `on_win` through `narrative.mission`). `tests/challenge_result.rs`:
`a_result_round_trips`, `the_result_golden` (`tests/golden/time_trial.mchr`, written with
`EUC_BLESS=1`), `damaged_results_never_panic` (every truncation and 10,000 seeded damages),
`records_keep_the_best`, `records_save_and_load_through_gameplay_saves`.
`tests/sequence_stream.rs`: `the_source_follows_the_camera_and_looks_ahead_to_the_cut`,
`a_rail_is_sampled_ahead`, `before_play_the_source_prefetches_the_opening`,
`the_planner_wants_the_cut_cells_before_the_cut` (a real `StreamingPlanner` on a generated grid).

**Settings.** `narrative.cinematic_lookahead_s` (how far ahead a sequence's source looks; live)
and `narrative.cinematic_sample_step_s` (how often it samples between cuts; live), read by
`CinematicStreaming::from_settings`. Race tuning is per asset, not a setting.

**Done when.** `cargo test -p euc_narrative`; `cargo run -p xtask -- check-settings`,
`check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** Nothing on the tick reads a clock, an unseeded RNG or a hash map; angles go through
`det` at cook time only. The result bytes are versioned and never panic on damage. No game's
names or content in the tests (generated courses only). No dependency on networking, online,
physics or the kernel beyond what the crate has; the only new edge is `euc_world` (downward).

**Built (review).** `euc_narrative::challenge` and `euc_narrative::stream`, as the API above,
with all the tests listed (22 in `tests/challenge.rs`, 6 in `tests/challenge_result.rs`, 6 in
`tests/sequence_stream.rs`; the 400-seed determinism run compares events and result bytes, and
its seeded racers finish courses so finishes are covered).
- Provisional on: nothing; NARR-02 and WPART-04 are `done`.
- Choices. Time is `RaceTime`, an integer count of 1/65536 of a tick since "go", so results
  order and serialise exactly and carry `tick_hz` to become seconds (`beats` compares across
  tick rates by cross-multiplying). Crossings are found on the segment between last tick's
  position and this one, so a fast racer cannot skip a gate and same-tick finishes are placed
  by where they crossed; places then go by time and slot. Angles become vectors at cook time
  through `det::soft::sin64`/`cos64`, which give the same bits whatever `det::set_strict`
  says (a test pins one); the evaluator uses only `+ - * /` and `sqrt`. Rewards reuse the
  closed `QuestEffect` enum and the outcome is raised as a `QuestEvent::Event`, so the mission
  system, saves and agent surface need nothing new and a mission can wait on a race. A run is
  judged for one subject; opponents (bots, ghosts) are slots in the same run. The asset holds
  positions as `f64` world positions, so courses work anywhere in an 11 km world; a sequence's
  positions stay local and its streaming source places them at an anchor. The sequence source
  puts cuts and rail starts first because the planner keeps only `MAX_LOOKAHEAD_SAMPLES`
  entries. `ChallengeRecords` keeps one best result per challenge and replaces it when the
  course hash changes, so a patched course never compares old times against new ones.
- Not built (split into NARR-16): the `narrative_*` challenge tools, ghosts, branching routes,
  score and collectible challenges, and saving a run part way.
- Still open: replicated races (each client's racers as server-owned state, spectating) and
  online leaderboards (submitting `ChallengeResult` bytes with the course hash, server-side
  validation of a run by replaying its inputs) are P4m follow-ups, not filed here.
- Still open: GAME-15 lists "race rules" in the gameplay framework. With this WP those become
  the game-mode side only: placing pawns or vehicles on `grid_pose`, holding them through the
  countdown, writing `Racer` positions and calling `fail` on a false start or a wreck.
- Still open: `start_source` streams the grid at `SourcePriority::Player`; a game that teleports
  its player to a race spawns it before the teleport.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md A4. The new downward edge `euc_narrative` → `euc_world` (L4 → L3; no `layers.ron`
  change, and the module spec already lists world-partition among narrative's dependencies).
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md P-NARR-08b (a later change to the bytes bumps `CHALLENGE_RESULT_VERSION` or says why not). The result golden `tests/golden/time_trial.mchr` (new bytes, blessed once).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #786 retro-reviewed and clear (`reviews/done-sweep/retro-NARR-08.md`); the downward edge approved (A4) and the result golden approved (P-NARR-08b); record `reviews/done-sweep/NARR-08.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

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

### NARR-16 Challenge tools, ghosts and routes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NARR-08 | todo |

**Scope.** What NARR-08 left out of the race and challenge assets:
- The `narrative_*` tools for challenges: validate every `.mchal` under `content/`, and run one
  headless with scripted racers and read its result.
- Ghosts: record a racer's positions on the tick beside a `ChallengeResult` and play them back
  as a slot of a later run.
- Branching routes (a gate with more than one next gate) and score or collectible challenges
  (points per gate or pickup rather than a time).
- Saving a run part way, for long open-world events.

**Spec.** Evolution path S (P4); NARR-08's Built paragraph.

## Module rules for implementers

1. Game words come from the game (its pack or its own assets), never from engine code.
2. No dependency on `euc_audio` or `euc_script`.
3. Servers own mission state; clients show it.
