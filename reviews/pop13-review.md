# POP-13 review: traffic is vehicles (2026-12-28)

Decision Maker (delegated by the project owner). Read: `8274f1b8` on `traffic`. Nothing was built or run.

**Ruling: not yet. One fault in the code must be fixed first, and one sentence in the guide. Then it may go to its PR
without another look from me, if the new test fails on the old code. The pictures are approved. Both protected edits
match the ruling. The WP stays in `review`.**

## Must be fixed before the PR

**1. A car can vanish while its tail is still in the picture.** A car at the end of the road, or one whose street
unloaded, goes as soon as `unseen` holds for `l.pos` (`tiers.rs`, `plan_with_traffic`). That is the car's front only.
When a car comes, `come` asks for the front and the rear.

The view's margin is 10 degrees. The truck is 8.8 m long, and cars may be up to 25 m. I worked it out for an 8 m truck
25 m away: its nose can be just past the margin with its tail up to 8 degrees inside the picture. A player who turns
from a truck at a dead end can see its back half disappear. That breaks module rule 2.

My own text was loose here: step 8 said "one that no source sees". It means the whole car.

- Keep the rear's place in `Run`, written where `MemberPose` is written. A lost car keeps its last one. A car in
  `leaving` goes only when `unseen` holds for both ends.
- Ordinary demotion by distance stays as it is: at 480 m a car's length does not matter.
- Test: a truck at a dead end, more than `min_spawn_m` away, with its nose outside the cone and its tail inside it. It
  stands. Turn the view until both ends are outside, and it goes in that tick. The first half must fail on `8274f1b8`.

**2. `docs/guide/traffic.md`, last line.** "After a load the streets fill again" is not true as it stands. The store is
not saved (POP-08), so a new world has no records until the game adds them. A load into the running world leaves the
cars as they are. Write: "Traffic and its records are not saved. After a load into a new world, put the records in the
store again."

## May wait, but write it down

3. **The cost of a try in a big town is not measured.** Each tick may make 16 tries. Each one looks at every loaded lane
   and at every car, up to twice. The bench has 16 junctions and brings nobody in while it is timed. At POP-02's 2,025
   junctions I guess 0.05 to 0.1 ms a try, so 0.8 to 1.6 ms a tick, against a hard limit of 1.5 ms. That happens only
   with many traffic records near the player and far from any lane. Time 16 refused tries once at that size, and put
   the number in the WP. If it is over 0.5 ms, lower `TRIES_PER_TICK` to 4 in this package.
4. **The guide's "Online" part needs one more line.** A source with no view sees nobody, so on a server cars come and go
   in plain sight from 25 m. Tell the game to give each player a source with a view.
5. **"Take a car" in the guide:** a despawned car's record is removed for good, unless it is notable. Say so.
6. **The WP's list of differences lacks two you told me about:** the bench town runs until all 150 cars are live, and
   the planner takes the traffic resource and not a closure. Add both. I accept both.

Points 4 to 6 are a few lines; do them with the fix.

## The differences you listed

| Difference | Answer |
|---|---|
| At most 16 tries a tick | Accepted, with point 3. My text gave no bound, and needed one. |
| A car that comes may take the turn of the farthest other member | Accepted. It is still nearest first. |
| `DriverParams` is `Copy`; `euc_population` uses `tracing` | Accepted. `tracing` was already in the lock file, so it is no new crate. |
| The example fills for 5 s | Accepted. |
| The street of 300 m is 150 m in one POP-02 test | Accepted. The new draw would have avoided the other street, and the test is about something else. |
| Control of `another_way_is_taken` | Accepted. The test says what it proves. Keep the next lane in the key: a two-wheeler leans by the road ahead. |
| A new path must also go at the car's own speed | Accepted, and better than my text. |

## What I checked in the code

- The flow holds the place, and the path's speed is worked out from what is left to go. No drift is possible.
- A car the game took leaves before the step, and its path is removed. A despawned one leaves in the same way.
- Plain `population_tick` stops the cars and brings none.
- `nearest_lane` passes a lane over only if no part of it can win, and the first of equals still wins.
- The hook runs after the vehicle and its path are there. A world without the table takes the old way through.
- The tests can fail, and they look at the vehicles themselves, not at the flow's own word for them.

## Protected files

| File | Answer |
|---|---|
| `engine/layers.ron` | Matches the ruling: the one row and its comment. Approved. |
| `verify/baselines/reference/euc_population.json` | Matches: one new entry, 0.001 s and 0.0015 s, no samples. The three others are unchanged. Approved. |

`Cargo.lock` changes only by edges to crates that were there. No other protected file changed.

## The pictures

**Approved**, all sixteen. Cars keep to the right and to their lanes. They stand in line at red with gaps between them,
turn with their nose along the bend, and queues grow and move off. None is inside another: where a truck seems to cover
a car, it hides it from the camera, and `vehicles_do_not_touch` agrees.

In the street pictures a blue car passes its line on amber (840 to 900) and is still turning at red (960). That looks
right: it was already near the line when amber came, and nobody else has green until it is out.

Pictures a second apart cannot show a jump at a junction. For that I rely on `a_new_path_moves_nothing`.

**Where they go: outside the repository.** Do not commit them, and do not put them in the PR. This replaces "Put both
sets of pictures in the pull request" in my ruling. They are evidence for one look, not something a test reads, and
anyone can make them again. Commit this review as `reviews/pop13-review.md`; it is the record of the approval. The PR
names it and gives the two film commands. The fix above does not change these pictures, so no new film is needed.

# What I did not check

- I ran no test, bench or control, and take your numbers as you gave them.
- The tests still running for vehicles, behaviour, network and client must pass before the PR.
- How long the amber lasted for the blue car: I judged it from pictures a second apart.
- The figures in points 1 and 3 are mine: the first from a small geometry model, the second a guess.
