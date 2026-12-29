# POP-28 review: cars near a source are solid (2026-12-29)

Decision Maker (delegated by the project owner). Read: the staged work over `dff08030` on `trees`, with the one change
in the worktree that is not staged, and the eight pictures of key 5. Nothing was built or run; the numbers of runs are
the coordinator's. "Estimate" marks what I worked out and did not measure.

**Verdict: approved after M1, and once the runs that are still going pass. Do S1 to S4 in the same go.** I found no
fault in the engine code. I need not see it again if the changed tests pass and no limit moves. If the lorry of S2
throws a crate faster than its limit, that comes back to me. The status stays `review`; a person marks it `done`.

## Must fix

**M1. Stage `traffic_vehicles.rs`.** `git status` shows it as `MM`: the worktree has
`self.ticks.is_multiple_of(LOOK_TICKS)`, the index still has `self.ticks % LOOK_TICKS == 0`. A commit now would not be
the code that was checked. Both do the same, so no run needs repeating for it.
The determinism, docs, wasm32 and unoptimised runs must pass before the commit. I have not seen them.

## Should fix

**S1. Assert 20 m/s in `a_person_is_pushed_not_passed`.** The spec and the guide promise that at 20 m/s somebody in
the way is pushed, and the test only prints it (`else if limit_mps < 15.0`). You measured an overlap of 0. Ask the
same at 20 as at 8 and 14. I had asked only for a print; the promise came later. Go on printing 25.

**S2. A crate under a car is not tested as the table says.** The row of `a_crate_in_the_road` says that a crate which
ends up under the car never goes faster than 10 m/s. The test asks for 28 m/s for every size, and your own note says
that the small ones pass under without a touch. So nothing yet shows what happens to one that is caught. The last
picture does show one under a lorry: a crate of 0.7 m, and the lorry's box begins at about 0.7 m (estimate, from
`truck.vehicle.ron`). Add the lorry over a crate of 0.7 m at 14 m/s to the test: finite, under 28 m/s, and the lorry
where it is without it, to the bit. Print the speed. Then correct the row: 28 m/s for crates, 10 m/s for the player's
car between the lorry and the wall.

**S3. Write down the squeeze** (your point 3). Add to the limits in the build spec and the module spec: somebody
between two cars that both have a body can be pressed some centimetres into one of them, 6 cm in the example.

**S4. Two lines of prose are far too long**: in the build spec, the one with "Target 0.06 ms, limit 0.12 ms" (206
characters) and the one with "POP-28 (review) gives the cars near a source a body" (154). Several others are over 120
by one to three characters; wrap them if you touch them.

## Your five points

1. **`tests/external.rs`: accepted.** The assertion is as exact as before: the whole body is compared, and only the
   mass differs, which I ruled should change. Damping and CCD stay as they were, which is better than a new body.
2. **0 and 50 ms each way: accepted.** I did not say whether 100 was each way or there and back. 100 there and back is
   a fair reading, and it is written down. That claims are refused with 100 each way is so without traffic too, by your
   account, so it is not this package's. The control has no hit at a car, so the test shows what it should.
3. **0.289 m from a car's box: accepted, with the limit of 0.25 m.** Two bodies that nothing can push leave a person no
   place to go, so no answer is right there. It is the example's own test. The tests of the engine stay at 2 cm for
   one car, and beside a wall. See S3.
4. **The baseline file: accepted.** One new entry, 0.06 ms and 0.12 ms as ruled, and the text of one metric, which has
   to match the spec's row. No target, limit or tolerance that was there has changed.
5. **The two more tests: accepted, and both are wanted.** `a_body_that_is_refused_comes_later` is the only one that
   shows a ghost becoming solid once its place is free. `somebody_on_foot_stops_at_a_car_of_the_traffic` is what I asked
   for if the harness had pawns beside vehicles, and it has a control.

## The pictures

- Cars near the camera are orange and those far off are not. Parked cars keep their paint, as they should: the colour
  is for the traffic's bodies.
- The person is before the car, then between the lorry and the car, then beside them. In none is he seen inside one.
- The crates further off have been pushed along. In the last picture one is under the lorry, behind its wheel: S2.
- No car is out of its lane.

## Accepted

- `path_body.rs`: what it refuses and what it ignores is as ruled. One function says "followed" for both places in
  the chassis system, and such a body is not in `started`.
- `follow.rs`: tracking begins after the new place is written, and only where a world has a `TickAlpha`.
- `traffic_vehicles.rs`: bodies come and go after the flow has stepped, and nothing goes back into it.
  `the_flow_does_not_notice` compares every tick. All ways out go through `let_go` or `forget`, and the count is
  compared with the world in `those_near_have_one`.
- At the cap, the new body is granted before the furthest is taken away. That is the order I asked for.
- Without sources every body goes. The ruling said only that none comes; this is the better reading.
- `on_the_roof` has its car stand behind a road user and not at a light. It shows the same. The table of measurements
  says "at a light"; correct the word if you are there.
- `traffic_alloc.rs` counts population's tick, not the schedule of the world. That is what the row promises.
- The guide and the module specs say what is built, with its limits. POP-29 is complete enough to start from.

## Not checked

- No run of mine: not the tests, the controls by hand, the benches, clippy or the xtask checks.
- The four runs that were still going when you wrote.
- How the lorry of the last picture touches the crate; the height is an estimate from its description.
- Motion between the pictures, half a second apart.
