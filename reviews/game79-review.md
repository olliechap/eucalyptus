# GAME-79, recording a game without a network: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `d259dbbf` on `session-record`, against
`reviews/next2-ruling.md`. Nothing was built or run: what follows about behaviour is read from the code.

**Ruling: not yet. The design is right and the recorder writes nothing that the game reads. But a world with
`add_race_systems` and `SessionRecordPlugin` panics at its first tick, and a race is what this package is for. Six
changes, below. The budget row is approved, with one baseline entry and no change to a gate. 0.146 ms is accepted.**

## Must change

### 1. A race cannot be recorded: the schedule is refused

`SESSION_RECORD` reads `PHYSICS_ACCESS`, `TRANSFORM_ACCESS` and `GAMEPLAY_ACCESS`. `race.follow` writes all three. Both
are after `RESPAWN` and before `LOUDNESS`, and nothing orders the two. A Deterministic world, which is the default,
refuses that pair and panics (`World::plan`, `check_graph`). `every_kind_of_world_builds_its_schedule` has no race, and
`a_race_without_a_network_can_be_watched` drives eight cars without `euc_narrative`.

The same happens in a world with vehicles and `AnimationPlugin` but no `GameplayPlugin`: `anim.motion_match`,
`anim.mounts` and `anim.sockets` write transforms, and only gameplay's own chain puts them later.

- Order `SESSION_RECORD` after `race.follow`, and before `euc_animation::EVALUATE`. The names are enough: a chain skips
  those a world lacks. Do not empty `reads` and do not use `allow_ambiguity`.
- `every_kind_of_world_builds_its_schedule` gets both worlds, the race installed before and after the recorder.
- `a_race_without_a_network_can_be_watched` runs a real race: `add_race_systems`, `start_race`, and one `reset_racer`.
- The guide says that a game's own system which writes places after the respawns is ordered against `SESSION_RECORD`.

A server has the same gap today: `RESPAWN_MIRRORS`, `RECORD_MOTION` and `SYNC_RIDES_LATE` have no order against
`race.follow`, nor `RECORD_BEFORE_RESPAWN` against `race.before_respawn`. That is older than this change. File it as a
package of its own, with a test of a race in a networked world. Do not fix it here.

### 2. The first test's control proves nothing about its scene

The server's world is stepped only while `differs` is `None`. It differs in tick 0, so it runs one tick. No seat, crash,
respawn or root motion is ever played on it. What differs in tick 0 is probably `HIT_HULLS`, which marks every hull
`hit_relevant`.

- Run the server's world for all 1,200 ticks, and compare by thing, not by physics' hash. The pawn that root motion
  moves must stand elsewhere, which is `NO_ROOT_MOTION`. The car must have `NetworkedSeats` and a `hit_relevant` hull,
  and the recorded world's must have neither. Print the first tick at which each differs.
- Add a camera with its LOD viewer. A server removes `CameraLodViewer` and `AnimLodViewer`; the recorded world must
  still have both.

### 3. The first test does not compare "every gameplay component"

`state` lists 24 types by hand. It leaves out, among others, `ControllerInput`, `PawnEye`, `CameraRig`, tags and
attributes. A type added later is not compared.

- Take the list from the world: every name in `reflected_names`, without those that replication registers. Keep the
  hand-written lines only for types that are not reflected, such as `ExternalStep` and `NetworkedSeats`.
- Compare the order too: `planned_order(Tick)` of the recordable world without `SESSION_RECORD` must be the bare
  world's. That tests "no system of the game added, moved or taken away" exactly, and it costs nothing.
- Add a pawn and a car that are never recorded, and record another from tick 200 and `stop_recording` it at 400. Mirrors
  move an entity to another archetype, so they change the order in which an unsorted query sees the pawns. With
  everybody recorded, everybody moves alike. The guide itself says to leave a crowd out.

### 4. Every first recording opens with the drivers on foot

`NetId`s are given in the gather, after the mirrors are written. So in the first tick of a world's first file no vehicle
has a name, and everybody seated is written as standing. My ruling allowed that for a vehicle made in the same tick. It
did not see that it holds for a whole grid on the line. A viewer that opens paused shows that very tick, with the
drivers standing in their cars and the view on foot. The race test does not see it: it plays from `first + 2`.

- Give the vehicles their names before the mirrors are written in a recording's first tick. `begin_tick` is the place:
  what was made before the tick then has a name. If that disturbs the gather, let the first tick only give the names,
  and start the file with the next.
- The race test checks the first tick, by a seek and by playing from it. A vehicle made in a tick stays as it is.
- Correct the Built line and the module spec, which describe the tick on foot as expected.

### 5. The two rules that no test covers

| Mutation that survived | Ruling |
|---|---|
| A jump stamped on a seated pawn | You are right that the viewer ignores it for one aboard. Keep the rule, since the file should not say it. In `jumps_are_cut` put a driver in the car that is placed, and require no stamp on him |
| A pawn staying put in a vehicle without a name | Test it: in `getting_in_and_out_is_seen`, at tick 150, the pawn's `NetPawn` is where its seat is, not where it got in |
| A vehicle that goes after `gameplay.riders` in the same tick | See below |

The third is reachable: a system of the game that despawns a wreck between `gameplay.riders` and `SESSION_RECORD` is
enough. The pawn then keeps a `NetSeat` whose vehicle has left the file, and a `NetPawn` from where it got in. In a
keyframe's tick the recorder writes every value again and `map_ref` turns the reference into `UNMAPPED`. The file then
has the pawn on foot where it boarded, perhaps a kilometre back, with no cut. A seek can land there.

A server waits because prediction needs it. A recording does not. Take the early return out of `record_seat`: the pawn
is on foot at its seat's place in that tick, with a cut. Test it with a despawn from such a system, once in a plain tick
and once in a keyframe's, and check the place in the viewer both times.

A vehicle despawned later still, after `SESSION_RECORD` or in a callback after the schedule, has the same fault in a
keyframe's tick, and this does not cure it: the mirrors are written by then. It is one tick in 600. I accept it; name
it in Built and say in the guide to despawn a vehicle with riders before the tick or in a system ordered before
`SESSION_RECORD`.

### 6. The bench and the docs

- The bench does not print the worst tick, which the ruling asked for. Print it.
- It never checks its scene. The cars start at `z = 400` and drive for 65 s on a floor that ends at `z = -500`. If they
  fall off, the number is for cars in the air. Require at the end that all 16 are on the floor and moving, and all
  drivers seated. If they are not, fix the scene and measure again before the row goes in.
- The guide's weather line needs `NetWeatherPlugin::register_replication` in the shared registration; without it the
  weather is not sent and only a log line says so. That plugin also works while no file is written, so "while none is
  written it costs nothing" holds for the pawns and vehicles only.
- Prose lines in the guides and the build spec are over 120 columns, up to 156. Wrap them.

## The two questions

**1. The budget row: yes.** In `docs/game-engine/modules/gameplay/gameplay-framework.md`, under "Performance budgets",
after the save snapshot's row:

```
| Recording a game without a network, added to a tick (16 driven cars, 40 pawns on foot, 40 registered types) | ≤ 0.15 ms | 0.4 ms | `bench_session_record` |
```

- **The name fits.** `budgets-sync` takes the first crate of the spec, so it looks for
  `euc_gameplay::bench_session_record`, which the bench records already.
- **`verify/baselines/reference/euc_gameplay.json`: one new entry, approved**, as `reviews/next2-ruling.md` said, but
  in this file and not beside `bench_replay_append`'s. Write it with `cargo run -p xtask -- budgets-sync --write`:
  target 0.00015, hard limit 0.0004, `samples` empty. If the command changes any other entry, do not commit that.
- **`verify/gates` and `engine/ci`: no change.** `gate.perf` runs every ignored `bench_*` test of the workspace, and
  this one needs no feature, unlike the save bench. It is in the run today and is not judged, for want of the entry.
- The pull request lists the JSON file as a protected edit, approved here. Run `budgets-sync --check` after it.
- The gate judges the median. The worst tick and the keyframe's are printed and not guarded.

**2. 0.146 ms against 0.15: accepted.** The target is met and the limit is 2.7 times away. The target was my estimate,
not a need: it is under 1% of a 60 Hz tick. Do not tune for it and do not loosen it. There is no margin, so say so in
Built, and that the machine was a cloud container and not the reference one. Going over the target is a note; going
over the limit fails. The number has to come from a scene that passes the check in 6, and is measured again after 4.

## What I looked at and found right

- **What `record_pawn` and `record_vehicle` insert.** Mirrors, `NetTeleport`, `NetSeat`, `NetReplicate`, and later
  `LastTick` and `NetId`. No system that an unnetworked game has reads any of them. No `AimRig`, `ExternalStep` or
  `NetworkedSeats`. Leaving out `NetPawnMotion` is right: no file has it.
- **The cost when idle.** Two locks and one resource written in `begin_tick`, one lock at the end, one resource read in
  the system. Nothing grows with the pawns, and the allocation test covers both before and after a file.
- **`begin_tick` and `Recording`.** A better answer than my "a resource that `start` and `finish` set": a file started
  in the middle of a tick begins with a whole one.
- **The shared code.** `publish_all`, `put_mirrors`, `publish_rig` and `held_still` do what the old code did.
  `Agreements::known` asks what `of` asks, and falls back to it.
- **The order in the chain** otherwise agrees with gameplay's, the weapons' and the server's.

## Optional

- `install` refuses a world that is networked already; `GameplayNetPlugin` installed after it is not refused. One line
  in the guide.
- Measure `finish` once with a real file. 0.9 ms is with the file in memory, and it runs on the tick's thread.
- The guide could say that the recorder is locked before the world, for a game that starts files from another thread.

## Before it goes in

Changes 1 to 6; the mutations again for `record_seat` and the names; then `xtask check-code-pins`,
`check-feature-tests`, `budgets-sync --check` and `cargo run -p xtask -- ci --affected --test-jobs 4`. Status stays
`review`. It cannot be `done` before GAME-75 and GAME-77 are. I want to see 1, 2, 3 and 4 again; 5 and 6 need no second
look if the tests are there.

# Second look (2026-12-28)

Read: `git diff d259dbbf aa87d7e1`. Nothing was built or run.

**Ruling: changes 1 to 4 are right, and 5 and 6 too. It can go in once the code-pin row is added with its cap raised,
two small texts are corrected, and the three crates' tests and the pre-merge check pass. No third look is needed.**

## The four

1. **The schedule.** Right. The test covers a race and a world without gameplay, installed either way round, and the
   replay test runs a real race with a reset.
2. **The control.** Right. Hulls, seats, camera and the root-motion pawn are each named, and the first three are held
   to `false` in the bare and the recorded world at every tick.
3. **What is compared.** Right. You were right to leave `reflected_names`, which I named wrongly: `snapshot_ron` has the
   components that gameplay registers. The order is compared, and there are gaps among the recorded.
4. **The names.** Right; below.

## `assign_ahead`

I looked for a way in which the gather sees something other than it would have, and found none.

| Case | What happens |
|---|---|
| A real server | `ahead` is always empty, so `begin_assign` clears as before and `end_assign` takes nothing out |
| Named ahead, in a later file | In `new`, so every component is encoded and not only what changed. This is why the list has to be passed on |
| Gone since the last file | Retired between two sends, and `send` then clears `retired_now`. Nothing is lost: a new file holds no entity yet, and there are no clients |
| Named, then despawned in the tick | The removal record, or the first gather's full scan, retires it. The recorder skips it, as the table does not have it |
| Its index | Not free until the gather, so no name is given twice in a tick |
| Refused, no index or an unknown class | Parked and tried again by the gather, which drops doubles |
| The file is finished before the tick is recorded | The list waits for the next send, which takes out what has gone |

**Keep the `retain`.** Without it `history.spawn` makes an entry for an entity that the table no longer has, and it
stays until its index is used again. No file shows that, so no test of a file can fail.

Optional: `debug_assert!(self.clients.is_empty())` in `assign_ahead`, since its doc rests on it; and a unit test beside
the server's others that `history.born` is `None` after such a despawn.

## The row in `engine/ci/code-pins/allow.ron`

**Approved as `pending: SCRIPT-32b`, and it needs a second edit that the proposal leaves out.** The file has 199 pending
rows and `pending_max: 199`, so the row alone fails the check with another message.

- The class is honest. The recorder lives in `RecorderPlugin`, outside the world, and nothing pins the output. It is not
  `call-only`, since the server inside it keeps the output, and `Recorder.pending` and `start_replay` are pending for
  the same reason. SCRIPT-32b settles the three together.
- Add it after `priority.rs`'s `fn select` and before the `registry.rs` rows, on one line:

```ron
(file: "crates/networking/euc_replication/src/recorder.rs", item: "ReplicationRecorder::start", class: "pending: SCRIPT-32b", reason: "a replay output, handed to the replication server that keeps it"),
```

- `pending_max: 199` becomes `pending_max: 200`. That number only.
- Nothing else in the file changes. The pull request lists it as a protected edit, beside the baseline entry. If the
  check then names another item, stop and ask.

## To correct

- **The comment on `RACE_FOLLOW` in `session_record.rs` is wrong.** `race.follow` puts nobody back; `reset_racer` does,
  when the game calls it. The system writes each `Racer`'s place and puts racers out by the rules, and it declares that
  it writes places. Say that. The Built line, "a race writes places after the respawns", has the same slip.
- **GAME-84 is wider than filed.** `gameplay.weapon_loudness` and `race.follow` both write `GAMEPLAY_ACCESS` between the
  respawns and `gameplay.loudness`, with no order between them. So a race in a world with `WeaponsPlugin` is refused
  with no network and no recorder either. Add it to the scope, with a test. The recorder's chain happens to order the
  two; do not count on that as the fix.

## The bench

**Still accepted, one run over included.** Three runs at 0.145 and one at 0.156 say that the cost is about the target,
on a machine that is not the reference one. The target is a note and the limit is what fails, 2.6 times away at the
worst run. The worst tick, 0.39 ms, is not judged. Leave the row at 0.15 and 0.4. Built says this as it is. The baseline
entry is right.

Copy this section to `reviews/game79-review.md` with the change. Status stays `review`.
