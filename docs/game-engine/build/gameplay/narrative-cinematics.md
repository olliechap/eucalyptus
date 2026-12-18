# Narrative and cinematics build spec (`euc_narrative`)

| | |
|---|---|
| Module spec | [gameplay/narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) |
| Crates | `euc_narrative` (L4) |
| Level now | S: camera sequences and text-box dialogue |
| Next level | dialogue choices (M1), missions, journal and the sequencer for the 3D slice (P3a), replication hints (P3b), races (P4: NARR-08, NARR-16 to NARR-19 done), v2 (P5), v3 (P7) |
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
  and read-only `ReplicatedJournal` (NARR-07, done).
- `challenge`: races and challenges as data (`.mchal`: gates in order or any order, laps, a
  grid, a countdown, a time limit gates extend, a leash, win conditions, tiers and reward hooks),
  `ChallengeRun` on the fixed tick, `ChallengeResult` bytes and `ChallengeRecords` in saves, and
  the `narrative.challenge` system; `stream`: sequences as streaming sources (NARR-08, done).
- `challenge` routes, points, pickups and score challenges, ghosts recorded beside a result and
  raced as a slot, ghosts kept with the best result, the scripted racer, and the challenge
  tools behind `NarrativeSurface::with_challenge_tools` (NARR-16, done).
- `challenge` cylinder gates taken by a racer passing right through in one tick, and points
  standings that rank finishers not yet placed by score, then time (NARR-19, done).
- `challenge` runs saved part way (`MCRS`) and the active challenge with them (`MCAC`,
  `ActiveChallengeSaves`), resumed exactly in a fresh world (NARR-17, done).
- `conversation` version 2: condition nodes, line variants, conditional options, choice ids
  that answer missions, voice channels and `VoiceCut`; the `narrative.dialogue` system
  (NARR-09, review).
- `scene`: named scene overrides (`.mscene`) claimed by the game, the mission and the playing
  sequence, `SceneChange` events and `apply_layers` on a `DataLayerTable`; the
  `narrative.sequence` and `narrative.scene` systems; sequence format version 3 (NARR-09,
  review).
- **Missing:** game-defined tracks. Settings: 11 keys, 5 live.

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
| P3b | M | NARR-02, REPL-04, REPL-06, REPL-10 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 16, reviewed in `reviews/narr07-pr436-review.md`; record `reviews/done-sweep/NARR-07-b32.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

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
| P5 | L | NARR-04, WPART-10 | review |

**Goal.** Conversations branch on game and mission state: condition nodes, line variants drawn
among those whose conditions pass, options offered only when their condition holds, and choice
ids whose answers reach the mission as `QuestEvent::Chose`. Voice events name their line and
channel, and a voiced line that is cut says so, so a client's audio bridge can stop it.
Conversations and sequences run in the world as systems, and a mission's `StartSequence` plays.
Named scene overrides (data layer states and population profiles) hold while the mission or a
sequence claims them and pop on end, skip and fail, with each layer's earlier state put back.
Ruling: `reviews/p5/narr09-ruling.md` (R1 to R16).

**Read first.** `reviews/p5/narr09-ruling.md`. Module spec: What to build items 6, 8, 14, 15 and
16; "Dialogue and barks"; "Sequencer"; "Tick and frame split"; the API sketch (Dialogue,
Sequencer); Data formats (dialogue source, sequence source, CVars); Integration points
(world-partition, population, audio-engine); Testing (Integration, Determinism); Task slicing
steps 4 to 6; Invariants 1, 4, 6 and 7; Known traps (popping overrides on skip). Code:
`euc_narrative` `src/conversation.rs` (all of it), `src/lib.rs` (`Sequence`, `Sequencer`),
`src/tracks.rs` (`Track`, `SequenceEvent`, `fire`), `src/quest.rs` (`QuestKey` and its serde,
`QuestEffect`, `QuestEvent`, `MissionState`, `ObjectiveState`, `MissionJournal::node`,
`QuestGraph::nodes`, `effects`), `src/mission.rs` (`MissionDirector`, `start_mission`,
`retry_mission`, the system pattern), `src/save.rs` (`JournalSaves`), `src/challenge/system.rs`
(an ECS host), `src/runner.rs` (`journal_hash`); tests `conversation.rs`, `sequence.rs`,
`mission.rs`, `journal_save.rs`, `journal_net_alloc.rs` (the counting method),
`data/heist.mquest`. `euc_world` `src/layers.rs` (`DataLayerTable`: `by_name`, `iter`, `state`,
`set_state`, `is_overridden`, `clear_override`, `evaluate`; `LayerCondition::Manual`;
`PartitionRole`), `src/types.rs` (`LayerState`, `DataLayerId`). `euc_ecs` `World::events`,
`read_events`, `resource_mut`, `remove_resource`. `euc_audio::AudioEngine::post` and `stop` (for
the guide page only).

**Change.** `euc_narrative` only, plus docs:
- `src/conversation.rs`: format version 2 (R3), `VoiceChannel`, the new node kinds and fields,
  the checks, the runner's `_with` entry points, `skip_line`, `stop`, `is_idle`, `answers`, the
  `narrative.dialogue` stream, the event changes (R6); `mod condition; mod system;`.
- `src/conversation/condition.rs` (new): `DialogueCondition`, `Cmp`, `DialogueFacts`, `NoFacts`,
  `FactTable`, `WorldFacts`.
- `src/conversation/system.rs` (new): `Conversations`, `add_dialogue_system`,
  `start_conversation`, `choose_in_conversation`, `DIALOGUE_SYSTEM`, `impl Event for
  DialogueEvent`.
- `src/scene.rs` (new): the override sets and library, `OverrideOwner`, `SceneOverrides`,
  `SceneChange`, `LayerApply`, `apply_layers`; `mod system;`.
- `src/scene/system.rs` (new): `SequenceLibrary`, `ActiveSequence`, `SequenceSettings`,
  `SequenceStarter`, `add_sequence_system`, `play_sequence`, `skip_sequence`, `add_scene_system`,
  `SEQUENCE_SYSTEM`, `SCENE_SYSTEM`, `impl Event for SequenceEvent`.
- `src/lib.rs`: `pub mod scene;`, `SEQUENCE_VERSION` 3, `Sequence::overrides`, its check,
  `Sequencer::sequence`.
- `src/quest.rs`: the doc comment of `QuestEffect::PushOverride` only (R10).
- `Cargo.toml`: `[[test]] name = "scene_alloc"`, `harness = false`. Nothing else.
- Tests: new `tests/dialogue_graph.rs`, `tests/scene.rs`, `tests/dialogue_mission.rs`,
  `tests/scene_alloc.rs`; edited `tests/conversation.rs` (new fields in struct literals, the new
  `Voice` and `Choices` shapes, `VoiceCut` where a conversation now cuts a voiced bark; no
  assertion removed), `tests/sequence.rs` and `tests/sequence_stream.rs` (`overrides` in struct
  literals), the unit tests in `src/lib.rs` if they build a `Sequence` literally.
- Settings: `narrative.skip_enabled` gets `live: true`.
- Docs as Steps 9 lists.

No new crate, crate edge, third-party dependency or golden. No baseline or protected path.

**API.**

```rust
// conversation.rs
pub const DIALOGUE_VERSION: u16 = 2;
pub const MAX_VARIANTS: usize = 16;
pub const MAX_ARMS: usize = 16;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceChannel { #[default] Spoken, Radio, Phone, Narration }
pub struct DialogueLine {
    pub id: u32, pub speaker: SpeakerId, pub text: LocKey,
    #[serde(default)] pub voice: Option<SoundEventId>, pub duration_s: f32,
    #[serde(default)] pub channel: VoiceChannel,                       // new
}
pub struct ChoiceOption {
    pub text: LocKey, pub next: Option<u32>,
    #[serde(default)] pub when: Option<DialogueCondition>,             // new
}
pub struct LineVariant {
    pub line: DialogueLine,
    #[serde(default = "one")] pub weight: f32,
    #[serde(default)] pub when: Option<DialogueCondition>,
}
pub struct ConditionArm { pub when: DialogueCondition, pub next: Option<u32> }
pub enum DialogueNode {
    Line { line: DialogueLine, next: Option<u32> },
    Lines { variants: Vec<LineVariant>, next: Option<u32> },            // new
    Choice { #[serde(default)] id: Option<ChoiceId>, options: Vec<ChoiceOption>, default: usize,
             #[serde(default)] timeout_s: f32 },                        // `id` new
    Condition { arms: Vec<ConditionArm>, #[serde(default)] otherwise: Option<u32> },  // new
    Event { name: String, next: Option<u32> },
}
pub enum DialogueEvent {
    Subtitle(SubtitleLine),
    Voice { event: SoundEventId, speaker: Option<Entity>, line: u32, channel: VoiceChannel },
    VoiceCut { line: u32, speaker: Option<Entity> },                   // new
    Choices { options: Vec<LocKey>, indices: Vec<u32>, default: usize },  // `indices` new
    Chose { choice: ChoiceId, option: u32 },                           // new
    Event(String),
    Finished { name: String },
    Stopped { name: String },                                          // new
}
impl DialogueRunner {
    // `start`, `choose` and `tick` keep their signatures and call these with `&NoFacts`.
    pub fn start_with(&mut self, graph: Arc<DialogueGraph>, cast: &[(SpeakerId, Entity)],
        facts: &dyn DialogueFacts) -> Result<(), NarrativeError>;
    pub fn choose_with(&mut self, index: usize, facts: &dyn DialogueFacts)
        -> Result<(), NarrativeError>;                                 // authored index
    pub fn tick_with(&mut self, dt_s: f64, facts: &dyn DialogueFacts);
    pub fn skip_line(&mut self, facts: &dyn DialogueFacts) -> bool;
    pub fn stop(&mut self) -> bool;
    pub fn is_idle(&self) -> bool;
    /// This conversation's answers to choices with ids, in order.
    pub fn answers(&self) -> &[(ChoiceId, u32)];
}

// conversation/condition.rs (re-exported from conversation)
pub const MAX_CONDITION_DEPTH: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp { Eq, Ne, Lt, Le, Gt, Ge }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DialogueCondition {
    Fact { key: QuestKey, cmp: Cmp, value: i64 },
    Objective { id: ObjectiveId, state: ObjectiveState },
    Mission(MissionState),
    Chose { choice: ChoiceId, option: u32 },
    All(Vec<DialogueCondition>),
    Any(Vec<DialogueCondition>),
    Not(Box<DialogueCondition>),
}
impl DialogueCondition {
    pub fn holds(&self, facts: &dyn DialogueFacts) -> bool;
    pub fn depth(&self) -> usize;                                      // a leaf is 1
}
pub trait DialogueFacts {
    fn fact(&self, key: QuestKey) -> Option<i64>;                      // None reads as 0
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState>;
    fn mission(&self) -> Option<MissionState>;
    fn chose(&self, choice: ChoiceId) -> Option<u32>;
}
pub struct NoFacts;                                                    // every answer None
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactTable { /* BTreeMap<QuestKey, i64> */ }                 // Resource
impl FactTable {
    pub fn set(&mut self, key: QuestKey, value: i64);
    pub fn get(&self, key: QuestKey) -> Option<i64>;
    pub fn remove(&mut self, key: QuestKey) -> Option<i64>;
    pub fn iter(&self) -> impl Iterator<Item = (QuestKey, i64)> + '_;
}
impl DialogueFacts for FactTable { /* facts only */ }
pub struct WorldFacts<'a> { pub table: Option<&'a FactTable>, pub journal: Option<&'a MissionJournal> }
impl DialogueFacts for WorldFacts<'_> { /* facts from the table; the rest from the journal */ }

// conversation/system.rs (re-exported from conversation)
pub const DIALOGUE_SYSTEM: &str = "narrative.dialogue";
pub struct Conversations { pub runner: DialogueRunner /* , tick_hz, kept buffer */ }  // Resource
impl Conversations { pub fn new(runner: DialogueRunner, tick_hz: u32) -> Self; }
impl Event for DialogueEvent {}
pub fn add_dialogue_system(world: &mut World);
pub fn start_conversation(world: &mut World, graph: Arc<DialogueGraph>,
    cast: &[(SpeakerId, Entity)]) -> Result<(), NarrativeError>;
pub fn choose_in_conversation(world: &mut World, index: usize) -> Result<(), NarrativeError>;

// scene.rs
pub const SCENE_OVERRIDES_VERSION: u16 = 1;
pub const MAX_LAYER_OVERRIDES: usize = 64;
pub const MAX_POPULATION_OVERRIDES: usize = 16;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerOverride { pub layer: QuestKey, pub state: LayerState }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideDef {
    pub name: String,
    #[serde(default)] pub layers: Vec<LayerOverride>,
    #[serde(default)] pub population: Vec<QuestKey>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideSource { pub version: u16, pub overrides: Vec<SceneOverrideDef> }  // `.mscene`
#[derive(Clone, Debug, Default)]
pub struct SceneOverrideLibrary { /* BTreeMap<QuestKey, SceneOverrideDef> */ }  // Resource
impl SceneOverrideLibrary {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError>;
    pub fn to_ron(&self) -> Result<String, NarrativeError>;
    pub fn insert(&mut self, def: SceneOverrideDef) -> Result<(), NarrativeError>;
    pub fn get(&self, key: QuestKey) -> Option<&SceneOverrideDef>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverrideOwner { Game(u32), Mission, Sequence }
#[derive(Clone, Debug, PartialEq)]
pub enum SceneChange {                                                 // Event
    Layer { layer: QuestKey, state: Option<LayerState> },              // None: released
    Population { name: QuestKey, on: bool },
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerApply { pub set: u32, pub restored: u32, pub unknown: Vec<QuestKey>,
                        pub refused: Vec<(QuestKey, String)> }
#[derive(Debug, Default)]
pub struct SceneOverrides { /* claims, resolved layers and population, baselines, caches */ }  // Resource
impl SceneOverrides {
    pub fn claim(&mut self, slot: u32, overrides: &[QuestKey]);        // replaces that slot's claim
    pub fn release(&mut self, slot: u32);
    pub fn claims(&self) -> &[(OverrideOwner, QuestKey)];              // as last resolved
    pub fn layer(&self, layer: QuestKey) -> Option<LayerState>;        // resolved
    pub fn layers(&self) -> impl Iterator<Item = (QuestKey, LayerState)> + '_;  // key order
    pub fn population(&self) -> &[QuestKey];                          // first-claim order
    pub fn unknown(&self) -> &[QuestKey];
    pub fn apply_layers(&mut self, table: &mut DataLayerTable, tick: u64) -> LayerApply;
}
/// The mission's claims: `PushOverride` keys of latched nodes while the journal is Active.
pub fn mission_overrides(graph: &QuestGraph, journal: &MissionJournal, out: &mut Vec<QuestKey>);

// scene/system.rs (re-exported from scene)
pub const SEQUENCE_SYSTEM: &str = "narrative.sequence";
pub const SCENE_SYSTEM: &str = "narrative.scene";
pub const SETTING_SKIP_ENABLED: &str = "narrative.skip_enabled";
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SequenceSettings { pub skip_enabled: bool }                 // default true
impl SequenceSettings {
    pub fn from_settings(values: &Resolved) -> Self;
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceStarter { Game, Mission }
#[derive(Clone, Debug, Default)]
pub struct SequenceLibrary { /* BTreeMap<QuestKey, Arc<Sequence>> */ }  // Resource
impl SequenceLibrary { pub fn insert(&mut self, seq: Arc<Sequence>); pub fn get(&self, key: QuestKey) -> Option<&Arc<Sequence>>; }
pub struct ActiveSequence { pub sequencer: Sequencer, pub settings: SequenceSettings /* , … */ }  // Resource
impl ActiveSequence {
    pub fn new(tick_hz: u32, settings: SequenceSettings) -> Self;
    pub fn started_by(&self) -> Option<SequenceStarter>;
    pub fn missing(&self) -> u32;
}
impl Event for SequenceEvent {}
pub fn add_sequence_system(world: &mut World);
pub fn add_scene_system(world: &mut World);
pub fn play_sequence(world: &mut World, seq: Arc<Sequence>) -> Result<(), NarrativeError>;  // no ActiveSequence: Err
pub fn skip_sequence(world: &mut World) -> bool;

// lib.rs
pub const SEQUENCE_VERSION: u16 = 3;
pub struct Sequence { /* … */ #[serde(default)] pub overrides: Vec<QuestKey> }
impl Sequencer { pub fn sequence(&self) -> Option<&Arc<Sequence>>; }
```

If a serde spelling must differ (for example a default on an enum variant's field), change the
spelling, not the meaning, and say so in the PR.

**Steps.**
1. **Conditions** (`condition.rs`): the enum, `Cmp`, `holds` (missing fact is 0; `Objective`,
   `Mission`, `Chose` with nothing to read are false; `All` of nothing is unreachable because the
   check refuses it), `depth`, the facts trait, `NoFacts`, `FactTable`, `WorldFacts` (`chose` is
   the journal's last answer for that choice).
2. **Format** (`conversation.rs`): the new kinds and fields with serde defaults; `validate` does
   R3's checks in order (version features, then per node, then reachability by an index BFS with a
   `Vec<bool>`, no `petgraph`). Every refusal is `NarrativeError::Invalid` naming the graph and
   node index, or `BadVersion`.
3. **Runner.** Keep one `enter` loop. `Condition` and an all-failing `Lines` do not wait, so they
   count toward the existing one-visit-per-node guard that ends a loop of non-waiting nodes.
   `Lines` draws (R5) from a `narrative.dialogue` stream created in `new`. A choice evaluates each
   option's `when` once on opening, raises `Choices { options, indices, default }`, and keeps the
   offered indices; `choose_with` refuses a hidden or out-of-range index; an answer to a choice
   with an id is appended to `answers` and raised as `Chose` before the next node is entered (a
   timeout's default too). `answers` clears when a conversation starts. Track whether the playing
   line's voice was raised, so `VoiceCut` is raised exactly when R6 says. `start_with` raises
   `VoiceCut` for a playing bark whose voice was raised, then drops the queue (as now).
   `skip_line`, `stop` and `is_idle` as R6 and R7 say. `Voice` for barks carries the bark
   line's id and channel.
4. **Dialogue system** (`conversation/system.rs`) as R7. The busy path takes `Conversations` out
   of the world (`remove_resource`), ticks with `WorldFacts` over the `FactTable` and
   `MissionJournal` resources, drains into a kept buffer, puts it back, then sends the events and
   their quest events in order. The idle path only calls `runner.tick` through `resource_mut`.
5. **Sequence format** (`lib.rs`): version 3, `overrides`, the version check, `Sequencer::sequence`.
6. **Override sets** (`scene.rs`): the defs, `SceneOverrideSource` and its checks (R10), the
   library, `mission_overrides`.
7. **Scene and sequence systems** (`scene/system.rs`):
   - `narrative.sequence` as R8. It reads `QuestEffect`s with `World::events` (no copy) to find
     the last `StartSequence` key, then works on `ActiveSequence` through `resource_mut`; it
     drains into a kept buffer and sends after.
   - `narrative.scene` as R10. Pass 1, all shared borrows: walk the claims the world has now (the
     resource's game claims; `mission_overrides`' keys, read through a per-graph cache of the
     nodes that have `PushOverride` effects, built when the graph's content hash changes; the
     playing sequence's `overrides`) in owner order, and compare with the last resolved claims
     element by element. Equal: return, nothing allocated. Different (or the cache is stale):
     take `SceneOverrides` out, rebuild claims and resolution, compute the `SceneChange`s, put it
     back, send them.
   - `apply_layers` as R11. It builds the name-to-id map from `table.iter()`
     (`QuestKey::from_name(&layer.name)`) on each call that has work to do.
   - The systems run in the order the game adds them; the guide and rustdoc say: mission, then
     dialogue, then sequence, then scene. Quest events and effects reach the next system's run on
     the next tick (the ECS's one-run lag).
8. **Settings**: `SequenceSettings`, and `live: true` on `narrative.skip_enabled` (R12).
9. **Docs** (R16):
   - Module spec: a new Implementation status paragraph "Done (branching dialogue, scene
     overrides and voice lines, NARR-09)" saying what was built in the terms above, with the
     integration test's result; the NARR-04 paragraph's "Not done" drops "condition nodes" and
     "the mission integration test"; "Still to do" lists what R2 leaves and names NARR-20 to
     NARR-23; Data formats: the dialogue source at version 2 (`.mdlg`), the sequence source at
     version 3 (`overrides`), and a new `.mscene` bullet; the API sketch's Dialogue section
     (`DialogueNode` kinds as built, `DialogueCondition`, `DialogueFacts`,
     `DialogueRunner::choose(index)`, `start` with a cast) and a short Scene overrides block;
     Integration points: the population row says population claims are `SceneChange` events
     until NARR-22, the world-partition row names `SceneOverrides::apply_layers` on a
     `DataLayerTable`, the audio row names `Voice`/`VoiceCut`. Not "Risks and open questions",
     Design decisions or the Definition of done boxes.
   - Build spec: "Where the code stands" (dialogue v2 and its system, the sequence and scene
     systems, settings "11 keys, 5 live"); NARR-10 and NARR-11 Scope sentences; NARR-20 to NARR-23
     appended after NARR-19 (the ruling's texts).
   - Population build spec: POP-08 Scope sentence.
   - `progress.md`: the status row and section 37 (the ruling's list).
   - `docs/guide/dialogue.md` (new) and its row in `docs/guide/README.md`; the `make-a-game`
     skill's description gains "dialogue".

**Tests.** All in `euc_narrative`, 60 Hz, generated neutral data only (speakers, keys and
names like `speaker_a`, `line.1`, `override.street`, `layer.night`).

`tests/dialogue_graph.rs`:
- `conditions_read_facts_objectives_the_mission_and_choices`: every `Cmp` on a set and a missing
  fact (missing is 0); `Objective` and `Mission` against a started journal and against none;
  `Chose` from the conversation's answers, then from the journal, and false with neither; `All`,
  `Any`, `Not`; `depth`.
- `a_condition_node_takes_the_first_arm_that_holds_or_otherwise`: three arms where the second and
  third hold take the second; none holding takes `otherwise`; `otherwise: None` ends with
  `Finished`.
- `line_variants_draw_among_those_whose_conditions_pass`: weights 3 and 1 over 10,000 seeds pick
  the first 75% ± 1.5 points; a variant whose `when` fails is never said; with no variant passing,
  the node says nothing and the next line follows on the same tick.
- `one_passing_variant_does_not_move_the_stream`: a graph with a one-passing `Lines` node before a
  two-variant node picks, over 200 seeds, exactly what the same graph without the first node picks.
- `bark_draws_do_not_move_conversation_draws`: the same conversation with and without barks drawn
  before and between its lines says the same variants.
- `hidden_options_are_not_offered_and_cannot_be_chosen`: `Choices` lists only the offered
  options with their authored `indices`; `choose` of a hidden index is refused; visibility does
  not change when a fact changes while the choice is open.
- `a_choice_with_an_id_reports_the_answer_and_later_nodes_read_it`: `Chose { choice, option }` is
  raised for a pick and for a timeout's default, before the next node's events; a later
  `Condition` on `Chose` follows it; `answers` lists it and is empty after the next `start`.
- `voice_lines_name_their_line_and_cuts_are_reported`: `Voice` carries the line id and channel;
  a conversation starting over a bark whose voice was raised raises `VoiceCut` for it; one
  starting inside the bark's subtitle lead raises none; `skip_line` cuts a voiced line and enters
  its next; `skip_line` with a choice open returns false; `stop` raises `VoiceCut` and `Stopped`
  and no `Finished`; a line that ends normally raises no `VoiceCut`.
- `the_graph_check_refuses_bad_version_2_graphs`: one case per R3 refusal (at least 12), each an
  error naming the node, never a panic.
- `version_1_graphs_load_and_play_as_before`: the NARR-04 test graph written as version 1 RON
  loads and plays the same subtitles, choices and finish; a version 1 file using each version 2
  feature is refused.
- `same_seed_and_inputs_give_the_same_lines_and_choices`: 300 seeded random version 2 graphs (at
  most 24 nodes of every kind, random conditions to depth 3, random facts), each played twice with
  the same seed, facts and scripted `choose` ticks; the event lists are equal. Every random graph
  either passes the check or is refused; none panics.

`tests/scene.rs`:
- `override_sets_load_and_refuse_bad_ones`: a library round-trips through RON; each R10 refusal.
- `claims_resolve_by_owner_then_order`: a game claim, the mission and a sequence setting the same
  layer: the sequence wins; release the sequence: the mission wins; a later set in one owner's list
  beats an earlier one; population is the union in first-claim order; an unknown set is listed and
  skipped.
- `apply_layers_sets_and_puts_back`: on a server `DataLayerTable` with a `Manual`, a conditioned
  and a replicated layer: claiming sets each; releasing puts the `Manual` one back to its earlier
  state, clears the conditioned one's override (the next `evaluate` follows the condition), and
  puts back a layer that was already overridden before the claim; a second call with no change
  sets nothing; an unknown name is in `unknown`. On a client table the replicated layer is in
  `refused` and the others are applied.
- `scene_changes_report_layers_and_population`: the exact `SceneChange` list for a claim, a
  change and a release, in the R10 order.
- `mission_overrides_follow_the_journal`: a generated mission whose nodes push sets before and
  after a checkpoint: claims grow as nodes latch; `MissionJournal::fail` releases them all;
  `retry_mission` to the checkpoint brings back exactly the sets latched before it; a success
  releases them; a journal loaded through `JournalSaves` claims what the loaded journal has
  latched.
- `sequence_overrides_hold_while_it_plays_and_pop_on_skip`: claimed on the scene run after
  `play_sequence`; a skip to a middle checkpoint keeps them; a skip past the last checkpoint
  releases them on the next scene run; playing to the end releases them; with
  `narrative.skip_enabled` false `skip_sequence` returns false and they stay.
- `start_sequence_effects_play_from_the_library`: a mission's `StartSequence` plays the named
  sequence on the next run as started by the mission; two in one run play the last; an unknown
  key adds 1 to `missing` and plays nothing; sequence `Effect` keys arrive as `QuestEffect`
  events.
- `a_failed_mission_stops_its_sequence_and_pops_its_overrides`: a mission-started sequence stops
  on the run after the fail and fires nothing more; a game-started one plays on; a mission that
  succeeds lets its sequence finish.
- `sequences_at_version_3_round_trip_and_older_ones_load`: `overrides` round-trips; version 1 and
  2 files load; a version 2 file with `overrides` is refused.
- `skip_setting_is_read`: `SequenceSettings::from_values` with `narrative.skip_enabled` false,
  true, and absent (true).

`tests/dialogue_mission.rs` (the spec's integration row and the step-6 gate):
- `a_mission_waits_on_a_conversation_choice`: a world with the mission, dialogue, sequence and
  scene systems in that order, a `FactTable`, a `SceneOverrideLibrary` and a `SequenceLibrary`.
  A generated mission: start → an objective on `Overlap("zone.a")` → an objective on
  `DialogueFinished("talk.a")` → `Branch(choice: 7)` → option 0 a checkpoint and a node pushing
  `override.a` and starting `seq.a`; option 1 a fail. The test sends the overlap, starts the
  conversation (a line, a `Condition` on a fact, a choice with `id: Some(7)`, an `Event` node
  "talk.event"), answers option 0, and the journal follows: the event node's `QuestEvent::Event`
  arrives, the choice latches the branch, the conversation's finish completes its objective,
  the checkpoint is reached. Then it saves through gameplay's saves, loads into a fresh world and
  plays on to success. The run with the reload and a run without it end with the same
  `MissionRunner::journal_hash`-style blake3 of the journal's save bytes; the test prints it.
  The other option, in a second run, fails the mission.
- `overrides_pop_on_skip_and_fail`: the same world with a `DataLayerTable` of three generated
  layers, `apply_layers` called after each run. `override.a` (from the mission) and `seq.a`'s own
  set are applied; `skip_sequence` past the end puts `seq.a`'s layers back on the next scene run
  while the mission's stay; failing the mission (a `Killed` of the player under
  `FailRule::PlayerKilled`) puts every layer back to its state before any claim on the next scene
  run, and `SceneChange::Population { on: false }` is sent for each population name; a retry to
  the checkpoint claims `override.a` again.
- `scene_runs_are_deterministic`: the first test's run twice with the same seed; an FNV-1a 64
  hash per tick over the `Debug` text of every `DialogueEvent`, `SequenceEvent`, `SceneChange`
  and `QuestEffect` sent is identical; seed + 1 with a two-variant `Lines` node gives a different
  hash at least once over 50 seeds.

`tests/scene_alloc.rs` (`harness = false`, the `journal_net_alloc.rs` method):
`idle_scene_ticks_allocate_nothing`: after two warm-up runs, 600 runs each allocate no more than
the same number of runs of an empty schedule, in three worlds: no mission, no sequence and an idle
`Conversations`; a mission active with one latched `PushOverride` and nothing changing; and the
same with a bark cooldown running (the runner idle between barks).

**Settings.** `narrative.skip_enabled` gains `live: true` (read by
`SequenceSettings::from_settings`, obeyed by `skip_sequence`). No key added. `cargo run -p xtask
-- check-settings` passes.

**Done when.**
- `cargo test -p euc_narrative` (every test above, the existing ones unchanged in meaning)
- `cargo test -p euc_narrative --all-features`
- `cargo test -p euc_engine_mcp --test narrative` (the `narrative_*` tools unchanged)
- `cargo test -p euc_gameplay` (saves through `SaveParticipant`, unchanged)
- `cargo run -p xtask -- check-settings`, `cargo run -p xtask -- check-deps`,
  `cargo run -p xtask -- check-server`, `cargo run -p xtask -- check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check four things:
  - the NARR-04 tests still pass with only literal and shape updates, and `bark_draws_are_reproducible_from_the_seed`
    is untouched;
  - `euc_narrative/Cargo.toml`'s `[dependencies]` are unchanged;
  - nothing in `src/` reads the mixer, a clock or a `HashMap`;
  - no golden, baseline or protected path changed.

**Review.**
- Conditions read only `DialogueFacts`; no new predicate is a string evaluated at run time.
- A model or free text can change nothing here: only a choice id reaches the journal, as
  `QuestEvent::Chose` (NAR-D3).
- Mission claims are derived from the journal and nothing else; there is no second saved
  override state (NAR-D1).
- Every way to end a beat (end, skip past the last checkpoint, `stop`, a failed mission, a retry)
  releases its claims on the next scene run; `apply_layers` puts layers back as R11 says.
- `VoiceCut` exactly when R6 says; no line timing comes from audio.
- Idle runs of the three systems allocate nothing (invariant 7).
- Every graph, set and sequence check gives an error, never a panic.
- No game words: generated keys and names only; the engine has no literal dialogue text.
- `QuestEffect` gained no variant; `PushOverride`'s doc comment is the only change in `quest.rs`.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build items 6, 8, 14, 15 and 16; Dialogue and barks; Sequencer; Data formats; Integration points;
Testing: Integration and Determinism; Task slicing steps 4 to 6; Evolution path v2).

**Built.** `euc_narrative` as the ruling says, with no new crate, crate edge, dependency or
golden:
- `conversation`: dialogue format version 2 (`Condition` and `Lines` nodes, choice ids, option
  conditions, voice channels; version 1 files load and play as before and refuse version 2
  features, naming the node), `DialogueCondition` over `DialogueFacts` (`FactTable`,
  `WorldFacts`), variant draws on a `narrative.dialogue` stream of their own, `Voice` with the
  line and channel, `VoiceCut`, `Choices` with authored indices, `Chose`, `skip_line`, `stop`,
  `is_idle`; the `narrative.dialogue` system (`Conversations`, `start_conversation`,
  `choose_in_conversation`) sends answers, event nodes and finishes as `QuestEvent`s.
- `scene`: `.mscene` override sets in a `SceneOverrideLibrary`, `SceneOverrides` with claims by
  owner (game slots, the mission's latched `PushOverride`s derived from the journal, the playing
  sequence's `overrides`), `SceneChange` events, `apply_layers` on a `DataLayerTable`, and
  `mission_overrides`; the `narrative.sequence` system (`SequenceLibrary`, `ActiveSequence`,
  `play_sequence`, `skip_sequence` obeying `narrative.skip_enabled`) and the `narrative.scene`
  system. Sequence format version 3 adds `overrides`.
- `SceneOverrides::resolve` is public as well, for a game that resolves claims without the
  systems; the systems call it.
- Tests: `tests/dialogue_graph.rs` (11), `tests/scene.rs` (10), `tests/dialogue_mission.rs` (3:
  the mission waits on the conversation, saves at the checkpoint and reloads into a fresh world
  to the same journal hash, `7da38777ea38fa4c…`; overrides pop on skip and fail; per-tick
  hashes match), `tests/scene_alloc.rs` (no allocation on idle runs in all three worlds). The
  NARR-04 tests changed only in literals and shapes; the "newer version" case of
  `graphs_are_checked_when_loaded` is now version 3, as version 2 is read.
- In `tests/scene_alloc.rs` the baseline is a schedule of three empty systems, as many as the
  three systems measured; the mission system is left out of that test and the journal is put
  in place by hand (its own idle allocations are not this WP's).
- Settings: `narrative.skip_enabled` is live (11 keys, 5 live).
- The board was not updated: the `eucalyptus` MCP server does not connect in this container.

### NARR-10 Phone and pager messages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09 | todo |

**Scope.** Message threads delivered by missions, shown by UI widgets. Delivery conditions are
NARR-09's `DialogueCondition` over `DialogueFacts`; reply choices are dialogue choices with ids,
so a mission waits on a reply through `QuestEvent::Chose`.

**Spec.** Evolution path v2.

### NARR-11 Dynamic slots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09, BEH-15 | todo |

**Scope.** Lines filled through behaviour's gated intent layer with fallbacks and journalled line ids.
Gate: the safety set. A dynamic slot is a new `DialogueNode` kind (dialogue format version 3)
whose fallback is a `DialogueLine`; the line id it plays is recorded in the journal so a replay
asks no model.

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
| P4 | S | NARR-07 | done |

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

**Built.** (#936, `1dfb1325`) `register_replication` gives `mission_journal` base priority `JOURNAL_PRIORITY` (4.0, above the default 1), which `join_queue` folds into each entity's catch-up weight (N2). `NetObjectives::get` returns `None` and `push` returns `false` when the length is past `MAX_NET_OBJECTIVES`; `encode` already refused one (C8; unit test `a_reflected_length_past_the_cap_is_invalid`). `narrative_validate_missions` adds a `warnings` list, one entry for each mission that cooks but has more than 64 objectives; such a mission still counts as `ok` (N3; `euc_engine_mcp/tests/narrative.rs` `validate_missions_warns_about_too_many_objectives`). `tests/journal_net.rs` `a_client_cannot_write_the_servers_journal` writes a client's proxy `NetJournal` and checks the server's journal and its `NetJournal` are unchanged and the other client still follows the server, then sends a raw `EventState` (kind 4 on `events`) and checks the server drops that client (N1). N5 does not apply: `euc_replication` does not re-export `NetCodec`, `BitReader` or `BitWriter`, so `euc_narrative` keeps its direct `euc_transport` edge.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R3, NARR-14's lines of #936 (`1dfb1325`) read on main, which no earlier review read; record `reviews/done-sweep/NARR-14.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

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
| P4 | M | NARR-08 | done |

**Goal.** What NARR-08 left out of races and challenges, except saving a run part way (split
into NARR-17): branching routes, score and collectible challenges, ghosts recorded beside a
`ChallengeResult` and raced as a slot of a later run, and two `narrative_*` tools that check
every `.mchal` under `content/` and run one headless with scripted racers. Everything stays on
the fixed tick and deterministic: the same positions give the same events, result bytes and
ghost bytes on every machine.

**Read first.** Module spec: Evolution path S (P4), invariants, Agent surface. NARR-08 above (its
API, steps and Built paragraph) and its code: `src/challenge.rs`, `src/challenge/run.rs`,
`result.rs`, `system.rs`; `tests/challenge.rs`, `tests/challenge_result.rs`. The narrative agent
surface `src/agent_surface.rs` (NARR-06) and how `euc_engine_mcp` registers it
(`NarrativeSurface`); `euc_engine_mcp_client`'s `catalogue.json` and its `REFRESH` command;
`euc_verify`'s DocFreshness gate (`src/freshness.rs`, `verify/doc_freshness.ron`).

**Change.** `euc_narrative` only:
- `src/challenge.rs`: `CHALLENGE_VERSION` 2; `GateSource::next` and `points`; `PickupSource` and
  `ChallengeSource::pickups`; `Scoring` and `ChallengeSource::scoring`; `WinCondition::Score`;
  `Tier::points`; the cook's checks; the course hash grows only for what a version 1 course
  cannot have, so a version 1 course hashes as before.
- `src/challenge/run.rs`: candidate next gates, pickups and points, places for a points
  challenge, ghost recording and playback, `ChallengeEvent::Score`.
- `src/challenge/result.rs`: `CHALLENGE_RESULT_VERSION` 2 (the scoring, each racer's score and
  the gate of every split); version 1 bytes still load. `ChallengeRecords` keeps a ghost beside
  each best result; the records blob is version 2 and version 1 blobs still load.
- New `src/challenge/ghost.rs`: `Ghost`, its bytes.
- `src/challenge/system.rs`: the system offers the subject's ghost with its result.
- `src/agent_surface.rs`: `narrative_validate_challenges` and `narrative_run_challenge`, offered
  by a surface built `NarrativeSurface::with_challenge_tools`, and the scripted racer they use
  (new `src/challenge/bot.rs`, public, so games and tests share it).
- Tests: new `tests/challenge_routes.rs`, `tests/challenge_ghost.rs`,
  `tests/challenge_tools.rs`; the existing tests take the new fields; the result golden is
  written again as version 2 and the version 1 bytes are kept as `tests/golden/time_trial_v1.mchr`.
- No MCP crate changes. `euc_engine_mcp` registers the whole narrative surface, but its own
  test pins the surface's tool count, so serving the two tools is an MCP crate edit: NARR-18.
  Until then the catalogue, the module spec's Agent surface table and the DocFreshness
  baseline do not change.

**API.**

```rust
pub const CHALLENGE_VERSION: u16 = 2;     // 1 still loads; branches, points, pickups need 2
pub const MAX_BRANCHES: usize = 8;        // next gates one gate may name
pub const MAX_PICKUPS: usize = 4096;

pub struct GateSource {
    pub position: [f64; 3], pub shape: GateShape, pub bonus_s: f64,
    /// The gates that may come next (later gates only); empty is the gate after it. The last
    /// gate closes a lap and names none.
    #[serde(default)] pub next: Vec<u32>,
    #[serde(default)] pub points: u32,
}
/// A collectible: an upright cylinder each racer takes once, at any time, in any order.
pub struct PickupSource { pub position: [f64; 3], pub radius_m: f64, pub half_height_m: f64,
    #[serde(default)] pub points: u32, #[serde(default)] pub bonus_s: f64 }
#[derive(Default)] pub enum Scoring { #[default] Time, Points }
pub enum WinCondition { Finish, Place { at_most: u32 }, Time { under_s: f64 },
    Score { at_least: u32 } }
pub struct Tier { pub name: QuestKey, #[serde(default)] pub time_s: f64,
    #[serde(default)] pub points: u32 }        // time_s for Time, points for Points
pub struct ChallengeSource { /* NARR-08's fields */
    #[serde(default)] pub scoring: Scoring, #[serde(default)] pub pickups: Vec<PickupSource> }
impl Challenge {
    pub fn next_gates(&self, gate: u32) -> &[u32];   // empty after the last gate
    pub fn pickups(&self) -> &[Pickup];
    pub fn branches(&self) -> bool;
    pub fn scoring(&self) -> Scoring;
}

pub enum ChallengeEvent { /* NARR-08's */ ,
    /// `slot` scored `points` (a gate's or a pickup's), `total` so far.
    Score { slot: u16, points: u32, total: u32, pickup: Option<u32> } }
impl ChallengeRun {
    pub fn next_gates(&self, slot: u16, out: &mut Vec<u32>);   // the candidates, authored order
    pub fn score(&self, slot: u16) -> Option<u32>;
    pub fn frame(&self) -> u64;                       // ticks since the run began, countdown in
    pub fn record_ghost(&mut self, slot: u16) -> Result<(), NarrativeError>;  // before tick 1
    pub fn ghost(&self, slot: u16) -> Option<Ghost>;
    pub fn race_ghost(&mut self, slot: u16, ghost: Arc<Ghost>) -> Result<(), NarrativeError>;
}

pub const CHALLENGE_RESULT_VERSION: u16 = 2;
pub struct RacerResult { pub slot: u16, pub status: ResultStatus, pub laps: Vec<RaceTime>,
    pub splits: Vec<RaceTime>,
    /// The gate taken at each split (the route); empty in a version 1 result.
    pub gates: Vec<u32>, pub score: u32 }
pub struct ChallengeResult { /* NARR-08's */ , pub scoring: Scoring }
impl ChallengeRecords {
    pub fn offer_with_ghost(&mut self, result: ChallengeResult, ghost: Option<Ghost>) -> bool;
    pub fn ghost(&self, id: ChallengeId) -> Option<&Ghost>;
}

pub const GHOST_VERSION: u16 = 1;
pub const GHOST_STEPS_PER_M: i64 = 1024;              // positions on a 1/1024 m grid
pub const MAX_GHOST_FRAMES: usize = 1 << 22;          // over 19 hours at 60 Hz
pub struct Ghost { /* challenge, course hash, tick rate, slot, frames */ }
impl Ghost {
    pub fn challenge(&self) -> ChallengeId; pub fn course_hash(&self) -> [u8; 32];
    pub fn tick_hz(&self) -> u32; pub fn frames(&self) -> usize;
    pub fn position(&self, frame: u64) -> Option<WorldPos>;   // the last frame after the end
    pub fn to_bytes(&self) -> Vec<u8>;
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError>;   // never panics
}

pub struct ScriptedRacer { pub speed_mps: f64, pub branch: u32 }   // bot.rs
pub fn scripted_positions(run: &ChallengeRun, racers: &[ScriptedRacer],
    positions: &mut Vec<WorldPos>);
pub fn scripted_start(challenge: &Challenge, slot: u16) -> WorldPos;
```

**Steps.**
1. Routes. A gate's `next` names later gates, 1 to `MAX_BRANCHES`, no repeats; empty is the gate
   after it, and the last gate closes a lap. The cook refuses a `next` on the last gate, a name
   at or before its own gate or past the end, and a gate no route from gate 0 reaches. Names
   only point forward, so every route ends at the last gate and a lap always terminates. On
   the tick a racer heading for several candidates takes the one its segment crosses first;
   a tie goes to the earlier in `next`. The leash and `next_gate` use the nearest candidate.
   Branches need `order: Sequential`.
2. Points. `scoring: Points` adds each gate's and pickup's points to the racer's score (a
   `Score` event each). Pickups are taken once per racer, on the segment as gates are, any
   time while racing, and carry a time bonus like gates. In a points challenge the time limit
   running out finishes a racer rather than failing it; places wait for the run's end and go
   by score (higher first), then time, then slot, and `Finished` events come at the end in
   place order. `Score { at_least }` wins on reaching the score; tiers are reached by points
   (best first, `points` strictly falling). In a time challenge points are kept but do not
   rank, and pickups still give their bonus. `RewardOn::Tier` and the reward machinery are
   unchanged.
3. The course hash. `CHALLENGE_VERSION` 2 is what the source carries; the hash keeps its own
   layout tag (1) and adds a section only when the course has branches, points, pickups or
   points scoring, so every version 1 course keeps its hash and its records. A version 1 source
   that uses any of them is refused (it would load silently on an older build otherwise).
4. Results. Version 2 bytes add the scoring after the tier, and per racer its score and the gate
   of every split (`u16`, as many as the splits). Version 1 bytes load with time scoring, score
   0 and no gates. `beats` in a points challenge goes win, finish, higher score, faster time.
5. Ghosts. `record_ghost(slot)` before the first tick keeps that slot's position on every tick
   from the countdown on, snapped to the 1/1024 m grid, and the run judges that slot on the
   snapped position, so a replay reproduces its splits and times exactly. Recording stops on
   the tick the racer stops racing. The bytes are magic `MCGH`, the version, the challenge id,
   course hash, tick rate, slot and frame count, then per frame and axis the residual against
   a linear prediction from the last two frames (the first frame absolute, the second against
   the first) as zigzag LEB128, then the blake3 of the body; `from_bytes` refuses damage, a
   newer version, a hash mismatch, a frame count over the bound or not matching the data, and
   trailing bytes, and never panics. `race_ghost(slot, ghost)` before the first tick, for a
   ghost of the same challenge, course hash and tick rate, puts the ghost's frame in place of
   that slot's position each tick (the last frame after its end), so it races as a slot.
6. Records and the system. `ChallengeRecords::offer_with_ghost` keeps the ghost with the
   result it came with and drops a kept ghost when a result without one replaces it. The
   records blob version 2 writes each ghost's bytes after its result (length 0 for none);
   version 1 blobs load with no ghosts. The `narrative.challenge` system offers
   `run.ghost(subject)` with the result when the subject's slot was recorded.
7. The scripted racer. Each tick it steers straight at its next gate's centre (the candidate
   at index `branch`, clamped, at a branch) at `speed_mps`, and carries on through the centre
   in the same direction with the step left over. `scripted_start` is the grid slot, or with no
   grid a spot 5 m behind gate 0 (behind its plane, or outside its cylinder on +X).
8. Tools. `narrative_validate_challenges` (asset read) cooks every `.mchal` under `content/`
   and returns `{checked, ok, findings: [{path, message}]}`. `narrative_run_challenge`
   (session manage) takes `challenge_asset` or `challenge` (RON text), `racers` (each
   `{speed_mps, branch}`, default one at 20 m/s), `subject`, `tick_hz` (default 60) and
   `max_ticks` (default 36,000; the run is ended there), records the subject's ghost, and
   returns the outcome, every racer's status, place, time in seconds, laps, splits, route and
   score, the ticks run, the result bytes' length and blake3, and the ghost's size. It keeps
   nothing between calls. Both live in the narrative surface, which `euc_engine_mcp`
   already registers whole.

**Tests.** `tests/challenge_routes.rs`: `a_branch_takes_whichever_gate_is_crossed_first`,
`a_tie_between_branches_goes_to_the_first_named`, `routes_rejoin_and_the_last_gate_closes_the_lap`
(two laps, a different branch each lap, the result's gates), `the_leash_follows_the_nearest_branch`,
`the_cook_refuses_bad_routes` (backwards, past the end, repeated, too many, unreachable, on the
last gate, with `AnyOrder`, in a version 1 source), `routes_and_points_change_the_course_hash`,
`points_from_gates_and_pickups`, `a_points_challenge_places_by_score_when_it_ends`,
`the_time_limit_finishes_a_points_racer`, `score_wins_and_point_tiers_give_rewards`,
`pickups_extend_the_time_limit`, `same_positions_give_the_same_bytes_on_branching_courses`
(300 seeded random branching, scored courses and paths, run twice).
`tests/challenge_ghost.rs`: `a_ghost_round_trips`, `a_ghost_replays_its_recorded_times_exactly`
(record a run, race the ghost alone and against a live racer, the ghost's splits match),
`the_ghost_golden` (`tests/golden/slalom.mcgh`), `damaged_ghosts_never_panic` (every
truncation and 10,000 seeded damages), `a_ghost_of_another_course_is_refused`,
`a_minute_at_speed_fits_the_size_bound` (60 Hz, 30 m/s through turns: under 16 KiB a minute),
`records_keep_the_ghost_beside_the_best_result` (and through gameplay's saves),
`the_system_offers_the_subjects_ghost`. `tests/challenge_result.rs`: the golden written again as
version 2; `a_version_1_result_still_loads` (`tests/golden/time_trial_v1.mchr`);
`version_1_records_still_load`. `version_1_courses_keep_their_hash` (the hash in the version 1 golden).
`tests/challenge_tools.rs` (feature `tools`, which the crate's dev-dependency on itself turns
on): `validate_challenges_finds_broken_ones`, `run_challenge_reports_the_result_and_route`,
`run_challenge_is_the_same_twice`, `run_challenge_refuses_bad_input`,
`the_challenge_tools_are_offered_only_when_asked_for` (and their examples keep their schemas).

**Settings.** None: race tuning is per asset, and the tools' defaults are arguments.

**Done when.** `cargo test -p euc_narrative --all-features`; `cargo test -p euc_engine_mcp --test
narrative` (unchanged: the engine server serves the same tools); `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** Nothing on the tick reads a clock, an unseeded RNG or a hash map. Result, records and
ghost bytes are versioned, checksummed, load their older versions and never panic. Branch
choice, pickups and places are fixed by crossing fraction, authored order and slot. No new
dependency or crate edge; no MCP crate source change; no game content (generated courses).

**Built (review).** As the API above, in `euc_narrative`: `src/challenge.rs`, `run.rs`,
`result.rs`, `system.rs`, the new `ghost.rs` and `bot.rs`, and `src/agent_surface.rs`, with
every test listed (12 in `tests/challenge_routes.rs`, 8 in `tests/challenge_ghost.rs`, 5 in
`tests/challenge_tools.rs`, 3 new in `tests/challenge_result.rs`); NARR-08's 22 challenge tests
pass unchanged but for the new fields in their literals. A minute of driving at 30 m/s through
turns at 60 Hz is a ghost of 11,073 bytes (about 3 bytes a tick); the format's worst case is 30
bytes a tick (108 KB a minute at 60 Hz).
- Provisional on: nothing; NARR-08 is `done`.
- Choices. Routes name later gates only, so a lap cannot loop and one pass in index order
  checks that every gate is reachable; the last gate always closes the lap. The first crossing
  on the tick's segment picks the branch and a tie goes to the earlier named, so the choice is
  fixed by positions and authored order. The result records the route as the gate of every
  split (`u16`, since `MAX_GATES` is 4096), which also says which gates an any-order racer took.
  Pickups are cylinders taken on the segment like gates, but by a segment passing right through
  as well as one ending inside, so a fast racer cannot skip one. In a points challenge running
  out of time (or the game ending the run) finishes a racer with its score, because the score is
  what counts, and places wait for the end, so `Finished` events come at the end in place order
  and a `Finished { place: 0 }` status means "done, not yet placed"; points are kept, and
  announced, in time challenges too. Tiers and rewards reuse NARR-08's machinery (a tier is
  reached by `time_s` or by `points`). The course hash keeps its own layout tag at 1 and grows a
  section only for what a version 1 course cannot have, so every version 1 course keeps its
  hash and its records (a test checks it against NARR-08's golden). A version 1 source that
  uses a version 2 field is refused, because an older build would read it and ignore the field.
  Ghosts keep positions on a 1/1024 m grid, and a recorded slot is judged on the snapped
  position, so a ghost's replay reproduces its result's splits and times exactly (bit for bit,
  with no float error between the recording and the replay); the cost is that recording moves
  a racer by under half a millimetre. Frames are residuals against a linear prediction from the
  two before, zigzag LEB128, since a vehicle's velocity changes slowly; orientation is not kept.
  A ghost starts at the run's first tick, countdown included, so the same course and tick rate
  line it up with any later run, and it holds its last frame after its end. Records keep the
  ghost of the best run, and a better run without one drops the old ghost so a record never
  pairs a result with another run's ghost. The scripted racer steers straight at its next
  gate's centre; it is enough to check a course end to end, not to drive one well.
- Not built (split into NARR-17): saving a run part way.
- Not built (split into NARR-18): serving the two tools from the engine server. They live in the
  narrative surface behind `NarrativeSurface::with_challenge_tools`; `euc_engine_mcp`'s
  `tests/narrative.rs` pins the surface's tool count, and that crate belongs to other work, so
  turning them on there (one call, the count, the catalogue, the namespace row and the module
  spec's Agent surface table) is NARR-18.
- Still open: a cylinder gate (NARR-08) counts only a segment that ends inside it, so a racer
  passing right through one in a tick misses it; pickups do not have this. Changing gates
  changes NARR-08's results, so it is noted here, not changed. Filed and built as NARR-19.
- Still open: ghost orientation (a game can face a ghost along its motion), replicated ghosts
  and online leaderboards (P4m follow-ups, not filed here).
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch31-ruling.md P9. The result golden `tests/golden/time_trial.mchr` written again at
  `CHALLENGE_RESULT_VERSION` 2 (NARR-08's bytes kept as `tests/golden/time_trial_v1.mchr`, which
  still loads), and the new ghost golden `tests/golden/slalom.mcgh`.
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch31-ruling.md P9. `CHALLENGE_VERSION`, `CHALLENGE_RESULT_VERSION` and the records version all go
  to 2; each loads its version 1.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The board was not updated: the `eucalyptus` MCP server does not connect in this container.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 12; the goldens and versions approved (P9); `cargo test -p euc_narrative --all-features` run in `ci-logs/done-sweep/extra-b31.log`; record `reviews/done-sweep/NARR-16.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### NARR-17 Saving a challenge run part way

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NARR-16 | done |

**Goal.** A challenge run saved part way and loaded again carries on as if it had never
stopped, for long open-world events a player saves in the middle of. Split from NARR-16. The
run's whole state goes into the game's save through gameplay's `SaveParticipant`, as
versioned, blake3-checked bytes keyed by the challenge and its course hash: the phase, the
countdown, the ticks and frames, every racer's last position, progress (the gate it came
from, laps, gates taken, splits, the route, pickups taken), score, status, time bonuses and
leash grace, the places given so far and the outcome, events not yet drained, and every ghost
being recorded or raced. A run loaded into a fresh world and ticked on gives the same events,
the same result bytes and the same ghost bytes, tick by tick, as the run that never stopped.
Single-player: a replicated run is P4m and needs nothing from this format.

**Read first.** Module spec: Implementation status (NARR-08, NARR-16, NARR-19), "Out of scope"
(world persistence is gameplay's `SaveGame`), NAR-D1. NARR-08, NARR-16 and NARR-19 above (the
Built paragraphs). Gameplay-framework spec: save/load and `SaveParticipant` (a participant
blob carries its own version; `restore_save` calls `load` with it). The code:
`src/challenge/run.rs` (`ChallengeRun`, `RacerState`, `Recording`), `src/challenge/system.rs`
(`ActiveChallenge`: the last position of each slot and whether the end was reported),
`src/challenge/result.rs` (the `MCHR` framing and `ChallengeRecordSaves`),
`src/challenge/ghost.rs` (`MCGH`), `src/save.rs` (`JournalSaves`, the resolver pattern and
`JournalLoaded`), `tests/fuzz.rs` (VER-07).

**Change.** `euc_narrative` only: new `src/challenge/run/saving.rs` (the run's encoding, a
child of the run so it reads the run's private state) and `src/challenge/saving.rs` (the active
challenge's encoding, the participant, the load report); `pub(crate)` access to a ghost's
frames in `ghost.rs`; `ActiveChallenge`'s positions and end flag `pub(super)`; exports
in `src/challenge.rs`; `tests/challenge_save.rs` and its golden `tests/golden/slalom_part.mcrs`;
a new fuzz target in `tests/fuzz.rs`. No other crate, no new dependency, no layer edge.

**API.**

```rust
pub const CHALLENGE_RUN_VERSION: u16 = 1;          // MCRS: ChallengeRun bytes
pub const ACTIVE_CHALLENGE_VERSION: u32 = 1;       // participant blob version
pub const ACTIVE_CHALLENGE_SAVE_KEY: &str = "narrative.active_challenge";

impl ChallengeRun {
    pub fn to_save_bytes(&self) -> Vec<u8>;
    /// Refuses damage, a newer version, another challenge or course, and state that does not
    /// hold together on `challenge`. Never panics.
    pub fn from_save_bytes(challenge: Arc<Challenge>, bytes: &[u8]) -> Result<Self, NarrativeError>;
    /// The challenge and course hash a save names, read without loading it.
    pub fn saved_course(bytes: &[u8]) -> Result<(ChallengeId, [u8; 32]), NarrativeError>;
}
impl ActiveChallenge {
    pub fn to_save_bytes(&self) -> Vec<u8>;            // MCAC: the run, positions, reported
    pub fn from_save_bytes(challenge: Arc<Challenge>, bytes: &[u8]) -> Result<Self, NarrativeError>;
    pub fn saved_course(bytes: &[u8]) -> Result<(ChallengeId, [u8; 32]), NarrativeError>;
}
pub enum ActiveChallengeLoaded { Resumed(ChallengeId), ChallengeGone(ChallengeId),
    CourseChanged(ChallengeId) }                     // a resource left by each load
pub struct ActiveChallengeSaves { /* a resolver ChallengeId -> Arc<Challenge> */ }
impl ActiveChallengeSaves {
    pub fn new(resolve: impl Fn(ChallengeId) -> Option<Arc<Challenge>> + Send + Sync + 'static) -> Self;
    pub fn from_challenges(c: impl IntoIterator<Item = Arc<Challenge>>) -> Self;
}
impl SaveParticipant for ActiveChallengeSaves { /* key ACTIVE_CHALLENGE_SAVE_KEY */ }
```

**Steps.**
1. `MCRS` bytes: magic, `u16` version, the body little-endian in a fixed order, the blake3 of
   the body (the framing of `MCHR` and `MCGH`). The header: challenge id, course hash, tick
   rate, subject, racer count, phase, countdown ticks left, running ticks, frame, places given,
   outcome. Each racer: its last position as the `f64` bit patterns (so a resume moves from the
   exact point), the gate it came from, laps and gates done, bonus, lap start, lap times,
   splits, the route (one gate a split), the gates taken in any order and the pickups taken as
   bit sets whose length the cooked challenge gives, score, status and leash start. Then the
   events not drained, every recording (slot, still live, frames as a ghost's bytes) and every
   raced ghost (slot, the ghost's bytes, kept in the save so a resume does not depend on the
   records still holding it). Derived values (the time limit, the leash in ticks) are
   recomputed from the challenge and not saved; scratch lists are empty between calls.
2. Loading refuses, without panicking: bytes that are not `MCRS`, damaged or trailing; a newer
   version (`NarrativeError::BadVersion`); another challenge id or course hash; and state that
   does not hold together on this challenge: racer count, grid and subject as `new` checks,
   gate and pickup indices and bit-set lengths, a route as long as the splits, laps and gates
   done that match the lists, times past the run's elapsed time, a leash start after now, a
   phase that does not match the ticks, places and outcome, and recordings or ghosts on a slot
   twice, out of range, or of another course or tick rate. Every list length is checked
   against the bytes left before it allocates.
3. `MCAC` bytes for `ActiveChallenge`: the same framing around the run's bytes, each slot's last
   position given by the game (bits), and whether the end was reported, so a save made after the
   end does not send the rewards twice.
4. `ActiveChallengeSaves`: no active challenge saves as an empty blob, which loads as none (the
   resource is removed). Otherwise it reads the saved course, resolves the challenge, and puts
   the `ActiveChallenge` back. A challenge the game no longer has, or whose course has changed,
   cannot resume: the run is dropped and the load goes on, reported in
   `ActiveChallengeLoaded`, as `JournalSaves` drops a gone mission, so one patched course never
   makes a whole save fail. Damaged bytes or a newer blob version fail the load with
   `SaveError::Participant`.
5. Versioning: version 1 of each. A later version adds what it needs and keeps reading
   version 1; an older build refuses newer bytes rather than resume a run it cannot hold whole.

**Tests** (`tests/challenge_save.rs`).
- Resume equals the run that never stopped: for a sequential multi-lap course with a time
  limit, bonuses and a leash, a branching points course with pickups, and an any-order course,
  with several racers on generated paths (one recording a ghost, one racing a ghost), save at
  many ticks (in the countdown, the first running tick, mid-lap, after a finish, during leash
  grace, after the end), load into a fresh `ChallengeRun`, and tick both on: every tick's
  events, the standings, and at the end the result and ghost bytes are equal.
- Same state, same bytes: saving twice, and saving the loaded run, give the same bytes.
- Through gameplay's saves: a world with the `narrative.challenge` system saved part way with
  `Saves`, loaded into a fresh world, and run on, against a world that never stopped; a slot
  with no `Racer` keeps its last position; a save made after the end does not send the rewards
  again; no active challenge saves empty and loads as none.
- Refusals: another course, another challenge, a newer version, damage (every byte flipped in
  turn, truncation, trailing bytes), and state that does not hold together (resealed by the
  test); a gone challenge or a changed course drops the run and reports it.
- The golden `tests/golden/slalom_part.mcrs`: a slalom saved mid-run with a ghost recording,
  written with `EUC_BLESS=1`; it loads and gives the same bytes.
- VER-07: a `narrative_challenge_run` fuzz target over `ChallengeRun` and `ActiveChallenge`
  save bytes (round trip, then the loaded run ticked on), in `tests/fuzz.rs`.

**Settings.** None.

**Done when.** `cargo test -p euc_narrative --all-features`; `cargo run -p xtask -- ci`.

**Review.** The resume tests compare every tick, not only the end; the decoder never panics
or allocates past its input; nothing outside `euc_narrative` changes.

**Built (review).** `ChallengeRun::to_save_bytes` writes the run's whole state as `MCRS`
version 1 (magic, version, body, blake3 of the body) and `from_save_bytes` reads it back on the
challenge the save names (`saved_course` reads which without loading); `ActiveChallenge` wraps
it as `MCAC` with each slot's last position and whether the end was reported, and
`ActiveChallengeSaves` (key `narrative.active_challenge`, version 1) is its `SaveParticipant`,
leaving `ActiveChallengeLoaded` after a load. Tests: `tests/challenge_save.rs` (a seven-racer
two-lap circuit with a recording, a raced ghost, the leash, the time limit, a game rule and a
retirement; a branching points course with pickups; an any-order course the game ends; 40
seeded runs; every one saved at dozens of ticks, loaded on a course cooked again and compared
with the run that never stopped on every tick (events and standings each tick, the whole saved
state every 16 ticks and at the end, then the result and ghost bytes); the same run through
gameplay's `Saves` into a fresh world, records included; refusals; the golden
`tests/golden/slalom_part.mcrs`) and the `narrative_challenge_run` and
`narrative_active_challenge` fuzz targets in `tests/fuzz.rs`.

Provisional on: nothing; NARR-16 is `done`.

Choices:
- The save is the whole state, not a replay. Re-simulating from the start would need every
  position since the countdown (a ghost per racer) and would get slower the longer the event
  runs; the state is a few hundred bytes a racer plus any ghost. Positions and the game's last
  positions are kept as `f64` bit patterns, so a resume moves on from exactly the same point
  and every later tick is the same bits (the tests compare bytes, not values with a tolerance).
- Values the challenge gives (the time limit, the leash distance and grace in ticks) are not
  saved but worked out again from the challenge, which the course hash pins, so the save
  cannot disagree with the course it loads on. Scratch lists are empty between calls and not
  saved. Events not yet drained are saved, so a save made between a tick and its drain loses
  nothing.
- A raced ghost is kept in the save whole (its own `MCGH` bytes) rather than by reference to
  the records, so a resume does not depend on the records still holding that ghost (a better
  run, another save slot). A recording is kept the same way, with whether it is still live.
- A course that changed, or a challenge the game no longer has, cannot resume (the run's
  progress means nothing on other gates). The participant drops the run and reports
  `ActiveChallengeLoaded::CourseChanged` or `ChallengeGone` rather than failing the whole save,
  as `JournalSaves` drops a gone mission; damaged bytes and a newer version do fail the load.
  NARR-03's patching by id does not carry over: a mission's progress is a set of latched nodes,
  a race's is positions on a course.
- A newer version is refused, as every format in this crate refuses one; a later version adds
  what it needs and keeps reading version 1. An older build that skipped unknown state could
  not resume a run bit for bit, which is the point of the format.
- The loader checks that the state holds together on the challenge (indices, bit-set lengths,
  a route as long as the splits, laps and gates done against their lists, times no later than
  the run's elapsed time, the phase against the counters, places and outcome, at most 2^40
  ticks), so a loaded run can play on without panicking; the fuzz target plays every loaded run
  on for 20 ticks and ends it.
- The encoding helpers (`seal`, `unseal`, `Writer`, `Reader`) live with the run's encoding and
  are crate-private; `MCHR` and `MCGH` keep their own readers, unchanged, so no existing golden
  moves.

- Still open: replication of a saved run (resuming a race several clients are in) is P4m and
  needs nothing from this format beyond what it holds; not filed, as NARR-08 and NARR-16 left
  replicated races to P4m.
- Still open: saving and loading a run from the `narrative_run_challenge` tool (an MCP surface)
  is not built; a follow-up if a tool needs it (NARR-18 owns serving the tools).
- Still open: a save without the `narrative.active_challenge` blob (made before this
  participant was added) leaves whatever challenge the world held; gameplay calls participants
  only for blobs a save has, as for every participant.
- (Delegated, Decision Maker, 2026-12-08: approved, batch39-ruling-b R4.) Person check: the new formats `MCRS` (`CHALLENGE_RUN_VERSION` 1) and `MCAC`
  (`ACTIVE_CHALLENGE_VERSION` 1), the save key `narrative.active_challenge`, and the golden
  `tests/golden/slalom_part.mcrs`, written with `EUC_BLESS=1`.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) Person check: the board was not updated: the `eucalyptus` MCP server does not connect in this
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R4, #889 (`06417b3c`) read on main; `cargo test -p euc_narrative --all-features` in `ci-logs/sweep2/extra-b39.log` (exit 0, L391); the formats, save key and golden approved; record `reviews/done-sweep/NARR-17.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### NARR-18 Serve the challenge tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NARR-16 | done |

**Scope.** Split from NARR-16. `euc_engine_mcp` registers the narrative surface built
`NarrativeSurface::with_challenge_tools`, so the engine server serves
`narrative_validate_challenges` and `narrative_run_challenge`: the narrative tool count in
`euc_engine_mcp/tests/narrative.rs`, its namespace row in `src/lib.rs`, `catalogue.json`
regenerated with the client's `REFRESH` command, and the two tools named in the module spec's
Agent surface table so the DocFreshness gap does not grow. Whether the opt-in stays (a
project without races might not want the tools listed) or the default flips is that WP's call.

**Tests.** `the_engine_server_serves_narrative` counts seven narrative tools in a debug build
(six without the flag tool); the SurfaceContract gate runs both new examples in a fresh
session; the DocFreshness gate finds both tools in the spec's table.

**Done when.** `cargo test -p euc_engine_mcp -p euc_narrative`, the `euc_verify` surface
contract and doc freshness tests, and `cargo run -p xtask -- ci`.

**Spec.** Agent surface; NARR-16's Built paragraph.

**Built (review).** Provisional on: nothing.

- The opt-in stays and the engine server takes it: `engine_registry` registers
  `NarrativeSurface::new(root).with_challenge_tools()`. A project without races sees the two
  tools check no files and refuse a run for want of a `.mchal`, which costs it two catalogue
  entries; a game's own server built on the surface can still leave them out.
- `euc_engine_mcp`: the `narrative` namespace row names the challenge tools, the narrative
  test counts 7 tools (6 without debug assertions), and `catalogue.json` is regenerated.
- The module spec's Agent surface table names `narrative.validate_challenges` and
  `narrative.run_challenge`; the DocFreshness baseline drops them from its undocumented list.
  `narrative_run_challenge`'s example names a course a fresh project does not have, so the
  SurfaceContract baseline accepts its `not_found` refusal, like the mission tools' examples.
  A missing `.mchal` now points at `narrative_validate_challenges` rather than the missions tool.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R5, NARR-18's lines of #934 (`1e365ccb`) read on main; record `reviews/done-sweep/NARR-18.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### NARR-19 Cylinder gates catch a pass within one tick, and points standings rank pending finishers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NARR-08, NARR-16 | done |

**Goal.** Two fixes NARR-16 noted outside its scope. A cylinder gate is taken by a racer whose
tick passes right through it: the segment starts and ends outside but crosses the cylinder, as
a fast racer's often does. It is taken at the segment's entry point, at the same sub-tick
precision as plane gates and pickups. And in a points challenge, `ChallengeRun::standings` ranks
finishers not yet placed by score (higher first), then time, then slot, which is how they will
be placed when the run ends, instead of by slot.

**Read first.** Module spec: Implementation status (NARR-08, NARR-16), invariants (determinism).
NARR-08's step 2 (gates) and NARR-16's step 2 (points) and Built paragraphs above. The code:
`Gate::crossing` and `Pickup::crossing` in `src/challenge.rs`; `ChallengeRun::step_racer`,
`place_by_score` and `standings` in `src/challenge/run.rs`; ghost snapping in `prepare_inputs`.

**Change.** `euc_narrative` only:
- `src/challenge.rs`: the segment-against-cylinder test that `Pickup::crossing` held moves into a
  private `cylinder_entry`, unchanged; `Pickup::crossing` calls it. `Gate::crossing` for a
  cylinder: a segment starting inside is still not a crossing; one ending inside keeps NARR-08's
  arithmetic exactly; one ending outside is taken at `cylinder_entry`'s fraction, if any.
- `src/challenge/run.rs`: `standings` keys a points challenge's finishers by score, then time.
- New `tests/challenge_gates.rs`.
- No format, version, hash or setting change: the course, result and ghost bytes are as before.

**API.** No new public API. Behaviour:

```rust
impl Gate {
    /// A cylinder: a segment that starts outside and enters it, ending inside or passing
    /// through; the fraction of its first point inside.
    pub fn crossing(&self, a: [f64; 3], b: [f64; 3]) -> Option<f64>;
}
impl ChallengeRun {
    /// Finishers (in a points challenge by score, then time; otherwise by place), then racers
    /// going, then those out; ties by slot.
    pub fn standings(&self, out: &mut Vec<Standing>);
}
```

**Steps.**
1. Crossing. For a segment `a` to `b` that starts outside the cylinder (radius `r`, half height
   `h`, both closed) and ends outside it, clip the segment's fraction `[0, 1]` to the circle in
   the ground plane (the quadratic's roots; no crossing if the discriminant is negative, or if
   the segment is vertical and outside the circle) and to the slab `|y| <= h` (no crossing if the
   segment is level and outside it). If what is left is not empty, its start is the entry
   fraction; the time is the tick's start plus that fraction of a tick in `RaceTime` units, as
   for every gate. A segment touching only the rim touches it, as the closed inside test says.
   Only `+ - * /` and `sqrt`.
2. Existing results. A segment ending inside is judged by NARR-08's code, unchanged, so every
   crossing NARR-08 found keeps its fraction to the bit; the fix adds crossings only where none
   was found. A course a racer crosses as before gives the same events and bytes, and no golden
   changes. A ghost's racer is judged on its snapped positions on both the recording and the
   replay, so replays still reproduce their splits.
3. Standings. In a points challenge a finisher's key is (score, higher first; time; slot), the
   same order `place_by_score` gives, so the standings neither change at the run's end nor
   between a finisher's tick and the end. A time challenge's finishers stay by place. Racers
   still going and racers out keep NARR-08's order.

**Tests.** `tests/challenge_gates.rs`: `a_fast_pass_through_a_cylinder_is_taken_from_any_angle`
(24 headings, five offsets from the axis, the time against the analytic entry
`(20 - sqrt(r² - o²)) / 40` within one unit), `a_cylinder_off_the_origin_is_entered_at_the_analytic_point`,
`grazing_the_rim_takes_it_only_from_inside` (1 µm either side of the rim),
`passing_over_or_under_is_not_a_crossing` (level above and below, and climbing over the top),
`the_top_and_the_side_give_the_later_entry` (down through the top, climbing in through the
side, diving in through the top), `leaving_or_staying_inside_is_not_a_crossing`,
`a_segment_ending_inside_is_judged_as_before`, `several_cylinders_in_one_tick_are_taken_in_order`
(sequential and any order), `points_standings_rank_pending_finishers_by_score_then_time` (finished
and pending, racing and out; the places at the end agree), `time_standings_still_go_by_place`,
`fast_racers_finish_cylinder_courses_the_same_way_twice` (300 seeded cylinder courses, three
scripted racers at up to 60 m a tick, run twice: the same events, result and ghost bytes; every
racer finishes; over a thousand gates taken on a tick that ended outside them),
`a_ghost_through_cylinders_replays_its_splits` (40 seeded courses). NARR-08's and NARR-16's
tests and goldens pass unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_narrative --all-features`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** The crossing uses only `+ - * /` and `sqrt` and reads no clock, RNG or hash map. A
segment ending inside a cylinder gives the same bits as before. No byte format, version, course
hash or golden changes. Standings in a time challenge are unchanged.

**Built (review).** As above, in `euc_narrative` (`src/challenge.rs`, `src/challenge/run.rs`),
with the 12 tests in the new `tests/challenge_gates.rs`; run against the code before the fix,
9 of them fail. Every existing narrative test passes unchanged, the goldens
(`time_trial.mchr`, `time_trial_v1.mchr`, `slalom.mcgh`) included.
- Provisional on: NARR-16 (`done`). NARR-08 is `done`.
- Choices. The pass-through test is the one pickups already used (moved into a shared private
  function, not rewritten), so gates and pickups agree on what touching a cylinder is. A
  segment ending inside keeps NARR-08's own arithmetic rather than going through the shared
  function: the two agree analytically, but not necessarily to the last bit, and keeping it
  means no crossing NARR-08 found moves by even one `RaceTime` unit, so no existing result,
  record or golden changes. The fix only adds crossings that were missed; a run whose racers
  never passed through a cylinder in one tick gives the same bytes as before. No version or
  hash moves, because the course format is unchanged; results recorded before the fix on a
  course where a racer missed a cylinder stay as they were (the racer did not finish then).
  A segment that only touches the rim counts, as the closed inside test and pickups say. In
  the standings, a points challenge's finishers are ranked by the key `place_by_score` uses,
  so the order never jumps when places are given at the end; racers still going stay after
  every finisher, as NARR-08's standings say, even when their score is higher.
- Still open: a points challenge's racers still going are ranked by gates taken and distance,
  not score, and after every finisher; a live points leaderboard may want them mixed by score.
  That is a design call for whoever builds one, so it is noted, not changed.
- (Delegated, Decision Maker, 2026-12-08: met, NARR-16's goldens approved in batch31-ruling.md P9, and #817 changes none, batch39-ruling-b R6.) Person check (carried from NARR-16, now `done`): the result golden
  `tests/golden/time_trial.mchr` at `CHALLENGE_RESULT_VERSION` 2 and the ghost golden
  `tests/golden/slalom.mcgh`; this WP changes neither, nor any other golden.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The board was not updated: the `eucalyptus` MCP server does not connect in this container.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R6, #817 (`2f90a25c`) read on main; `cargo test -p euc_narrative --all-features` in `ci-logs/sweep2/extra-b39.log`; record `reviews/done-sweep/NARR-19.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### NARR-20 Cooked dialogue and loc-key checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). The dialogue cook the spec names:
- `.mdlgb`, the cooked dialogue: magic `MDLG`, version, body (line table with ids, `LocKey`s,
  `SoundEventId`s, durations and channels; node table; condition table) and the blake3 of the
  body; loading runs the version 2 checks again and never panics on damage;
- a cook check that every `LocKey` a dialogue graph uses (lines, variants, options) and every
  `LocKey` a mission uses (title, objectives) is in a given `euc_reflect::LocKeySet`, failing with
  the graph and node;
- `narrative_validate_dialogues` in the narrative surface behind `tools`, cooking every `.mdlg`
  under `content/` and reporting node and message, with its `euc_engine_mcp` contract test and
  the tool version bump `xtask surface-check` asks for;
- a golden of a generated sample graph's cooked bytes (a person approves it).

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build items 6 and 18; Data formats: dialogue source; Agent surface: `narrative.validate`; Testing:
Cook and Golden).

### NARR-21 Lipsync on voiced lines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NARR-09, ANIM-12 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). Once animation names the call that starts
a viseme clip (ANIM-12): `DialogueLine` gains the line's viseme clip reference; when a voiced line
starts, `narrative.dialogue` inserts animation's `LipsyncLine` (the clip and the line's start tick)
on the speaker entity, and removes it when the line ends or is cut (`VoiceCut`). Narrative
defines no viseme type. Test: a voiced line's speaker carries the `LipsyncLine` for exactly the
line's ticks; a cut line's is removed on the cut tick.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 9; Integration points: animation; Interface requests; Risks: lipsync entry point).

### NARR-22 Population overrides through `euc_population`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NARR-09, POP-08 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). A system in `euc_narrative` (a downward
edge to `euc_population`, L3, which the module spec already lists) turns
`SceneChange::Population` into `PopulationOverrides::push` and `pop`, resolving each name through
a game-registered table of `PopulationOverride`s, keeping the `OverrideId`s, and popping all of a
released claim's; `force_phase` for staged traffic if POP-08 provides it. Gate: with real
population, a scene override that clears an area holds while the beat runs and is popped on skip
and on fail (the area's density returns to its profile within population's own hysteresis).

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 15; Integration points: population; Known traps).

### NARR-23 Barks by score and priority, and brains' bark requests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09, BEH-27 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). The spec's barks:
- `DialogueLine` gains `priority`; a bark that outranks the one playing cuts it (`VoiceCut`) and
  the queue is ordered by priority, then arrival; with all priorities 0 the NARR-04 behaviour and
  its seeded draws are unchanged;
- a bark set may ask for a utility score (recent events, cooldowns, distance to the listener,
  mission phase from `DialogueFacts`) in place of the plain weighted draw, deterministic on the
  `narrative.bark` stream;
- a `narrative.barks` system that plays the `BrainActions::bark` keys behaviour sets (BEH-27)
  from a game-registered bark-set table, the brain's entity as the speaker, on the rising edge;
- `bench_barks` against the bark selection row (0.05 / 0.15 ms).

Barks still never change quest state.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 7; Dialogue and barks; Performance budgets: bark selection);
[behavior.md](../../modules/game-ai/behavior.md) (Integration points: narrative-cinematics).

## Module rules for implementers

1. Game words come from the game (its pack or its own assets), never from engine code.
2. No dependency on `euc_audio` or `euc_script`.
3. Servers own mission state; clients show it.
