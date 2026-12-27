# GAME-74 Race starts: ruling

Decision Maker (delegated), 2026-12-27, on the plan: **approved with conditions.** All are in the package's text.

1. Feature `race` in `euc_narrative`. The crate links physics through `euc_gameplay` already; the feature keeps out `euc_vehicles` and `euc_env_water`. Nothing in `challenge/` uses physics or vehicles. A row in xtask's `LEAN` proves it, and the crate's dev-dependency on itself builds the tests.
2. A `use` held through the countdown stays masked after "go" until it was let go.
3. Two holds: `race.hold` for `PawnInput`, between controllers and riders; `race.hold_vehicles` for `VehicleInput`, after the vehicle seats and warped starts and before the vehicles' own steps, so a computer driver that writes late is held too.
   Throttle 0, brake 1, handbrake on, steering and `assists_override` kept; no gear request for an automatic; gears and clutch let through for a manual. Only in the countdown, and only for who still races.
4. `ChallengeRun::moved` is kept in a recorded ghost, or its replay would take gates on the jump. Version 2 of the bytes only when there are moves; version 1 loads. It snaps to the ghost's grid, clears the leash, takes nothing, sets a place and never none, and refuses a ghost's slot and a place that is not finite. The run's own save version stays.
5. `last_gate` is the end of the route. The racer is put at least 0.5 m past a plane gate.
6. One resource `Race`, and no component on each racer: a despawned one would keep the race from ending. Whoever is gone is out as `race.gone`.
7. All vehicles are placed at once, or none: `place_vehicles`. What moves too is in nobody's way, whatever its number, and the placed are tested against each other by their turned boxes. Refused: on a path, networked, exploded, a lost wheel.
8. Whoever sits on what is moved is seated again there at once, with no ease and no lean from the jump. `reset_racer` seats a rider who is off in the seat they had, without the climb; refused when it is taken. `place_pawn` is respawn's own, bit for bit.
9. A respawn is a jump too: it takes no gate on the way.
10. The place that counts is that of what the racer started on. Nobody takes a gate on foot who started in a car. A dead mount is a wreck.
11. A false start is measured along the ground.
12. Order: sync out, telemetry, damage, respawn, `race.follow`, `narrative.challenge`, saves. Without races only sync out before the challenge.
13. `start_race` also refuses a run that has ticked, another tick rate, a racer on a ghost's slot, a left-over slot without a ghost, a seat that does not drive, two on one mount, and a pawn in a warped move.
14. `resume_race` takes each racer's mount. A loaded vehicle goes on from rest.
15. Without ground or room at the last gate: the gate before it on the route, and at last the grid.
16. The guide's "Not built yet" lines, and in `races.md`: a game's own rules by `run.fail`, its own reset points, and that a racer far from every `VehicleFocus` may have no body.

**Accepted.** Rules by name, with the names as constants. 10 s off. A wreck is out. No revving on the line. One race at a time and one mount for each racer.

**Not checked.** No run was made. Trailers, moving ground, cooked chassis colliders, a held ridden animal that turns with its rider's look, and the cost of 64 racers.

## Code review

Decision Maker (delegated), 2026-12-27: **approved with fixes**, by reading; no second review asked for. All seven are made, each with a test in `euc_narrative/tests/race.rs`.

1. A race that is over, as another challenge began or was loaded, holds and follows nobody (`ActiveChallenge::raced`).
2. What is placed is in the scene at once (`sync_in_entity`), so two put back in one tick do not stand in each other. `gameplay.respawn` keeps its own way, bit for bit. A pawn takes no pawn, vehicle or crate for ground.
3. A `RiderEjected` of a bike that was put upright since throws nobody off.
4. `reset_racer` says why for a vehicle that lost a wheel or blew up (`may_place_vehicle`), and `NoRoom` only for places.
5. `resume_race` asks nothing of a slot that is out, and takes a seat that drives.
6. `reset_racer` is called between ticks or before `VehicleSet::PREPARE`.
7. Tests for `RaceError::Ghost` and `Busy`.

The row in `WEB_LEAN` instead of `LEAN` is accepted.

**Not checked by the review.** Trailers, moving ground, offset chassis colliders in the box test, the cost of 64 racers, a mount montage that a reset cuts short.
