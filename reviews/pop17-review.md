# POP-17 review: parked cars (2026-12-29)

Decision Maker (delegated by the project owner). Read: the staged work over `c564e403` on `trees`. Nothing was built or
run; the numbers of runs are the coordinator's. What I worked out and did not measure is marked "estimate".

**Verdict: approved after M1. Do S1 to S4 in the same go.** I need not see it again if the new tests pass, each new test
fails on the staged state, and no limit moves. The status stays `review`; a person marks it `done`.

## Must

**M1. On a steep street a car that only settles counts as taken.** `bodies_come` keeps the pose from the moment the car
is set down, and `is_ours` allows 0.25 m and 3 degrees from it. The bicycle already turns 2.36 degrees on a slope of 10
degrees. Steeper than about 13 degrees it passes 3 (estimate, by proportion), and cars follow on steeper streets. Then:

- the car leaves the list, though it stands there, and its spot is empty for 20 minutes;
- its entity goes to `left`, which `max_bodies` does not count, so bodies pile up past the limit along the street;
- once the player has been away, the entity is removed and the street is empty when he comes back.

The town tests are level or 5 % and cannot show it. My settle ruling asked for a new reference 3 s after the car came if
a model turns more than 1.5 degrees; the bicycle does. Do it for every model, so that there is one rule:

- For the first 180 ticks (3 s) after it came, allow 0.25 m and 10 degrees from where it was set down.
- Then take its pose as the reference once. From there on 0.25 m and 3 degrees, as now.
- Whoever sets it to Full, damages it or takes `ParkedCar` off is still seen at once, in the 3 s too.

Test: streets of 10 and 15 degrees, one that climbs along the lane and one that leans across it, with the cars of the
town and the bicycle, one minute. None is let go, `gone` is 0, the bodies stay within `max_bodies`, and as many entities
have a `ParkedCar` as there are bodies. If a model cannot stand on 15 degrees at all, report its number; do not widen
the 10 degrees.

## Should, in the same go

**S1. The list must see vehicles that are not its own (your item 7).** A player parks at the kerb in an empty spot, the
hour raises the share, and a car of the list is drawn inside his. Its body is refused every 2 s, so it stays a picture
one can walk through, for as long as he parks there. That is ordinary play, not a limit to write down. A car the game
kept has the same fault once its lane unloaded and came back, for `left` forgets it then.

- Twice a second, with the sweep, gather the poses and sizes of the vehicles that have no `KinematicPath` and are not
  bodies of the list. Keep the buffer, so that `parked_alloc` still holds.
- A spot does not fill while one of them reaches into it. Test boxes, not the distance of the middles: along the lane
  half the spot plus the vehicle's half length, across it half the lane plus its half width, with its turn counted in.
  With "less than 6 m" a car in the next spot can keep this one empty.
- This replaces the check over `left` in `some_come`. `left` then only holds what is to be cleared away.
- A car already on the list without a body, with such a vehicle in its spot, goes by the usual rule: unseen only.

Tests: a vehicle left in an empty spot at share 0, then share 1: that spot stays empty, both neighbours fill, and it
fills after the vehicle went and nobody looks. The same with a kept car after its cell went and came again. Take the
limit out of the docs.

**S2. A car that was nudged jumps back when it loses its body.** Up to 0.25 m and 3 degrees it is still ours, and at
96 m the list draws it at the old place: about 3 pixels at 1080p (estimate), in view. In `take_body`, if the vehicle is
more than 5 cm or 1 degree from its entry on the list, write the vehicle's pose into the entry. This also covers what a
steep street does under M1. Test: move one 0.2 m, go 100 m off, and the entry is where the vehicle was.

**S3. At `max_bodies` the furthest body is taken away before the new one stands.** `bodies_come` calls `take_body` and
then `stand`. A near car whose place always refuses costs a far body each 2 s, which then comes back. Stand the new one
first, and take the other away only if that worked. Test: 10 bodies, one near spot with a box in it, ten seconds: no
body goes.

**S4. `the_cells_come_in_any_order` has no control that fails (your item 4).** Try it by hand without "the spots are
made again when a lane goes on in a new cell or a new lane comes in its way". It must fail. If it passes, add a cell
that brings a crossing lane later, until it fails. Write the result in "Built".

## Notes, one line each in the guide or a comment

- N1. A `parked` hook that sets Full or adds `VehicleLod` makes the car taken in the same second. Say in the guide and
  at the hook: paint it there; change its fidelity when somebody gets in.
- N2. When a lane that was in the way unloads, the spots are not made again, and a car already on the list stays until
  unseen when a crossing lane loads. Only the edge of what is loaded can differ so. Accepted; write it down.
- N3. A tick without sources clears the list and the bodies in one go. After a teleport, spots in view stay empty until
  nobody looks. Guide: keep the sources, and give the first tick after a teleport a source without a view.
- N4. `ParkedCars` belongs to one world and one lane graph. Whoever replaces or removes it leaves its entities behind.
  One line in its doc comment.
- N5. `docs/guide/traffic.md`: the line "Traffic drives through a parked car that was pushed into the road" was not
  wrapped.

## Your seven items

1. **Bicycle, 70 mm and 3 degrees on 10 degrees: accepted**, for this test. It is a light thing on soft tyres, and
   nobody sees 54 mm in 3 s at the kerb. With M1 it no longer decides whether the car is ours.
2. **`VehicleModel::rest_pitch_rad()`: approved.** It is a fact of the model, read only, and a test compares it with the
   vehicle that stands.
3. **"No 5 m at the ends" still holds: accepted.** The 5 m are kept for how a street looks and for who turns in.
4. **Enough for the numbering**: 232 of 432 is a clear failure. The order test needs its own control, S4.
5. **All three approved**: the first parking lane by key; no refill with a car in the way, by the box test of S1 in
   place of 6 m; and spots made again when a lane comes or goes on.
6. **VEH-18 out of "Depends on": approved.** It is done, "Built" says so, and the check's rule is right.
7. **Not accepted as a limit.** See S1.

## The benches

- 0.048 to 0.049 ms against a target of 0.1 is good. S1 adds a pass twice a second; stay within the target.
- Worst tick: write 0.28 to 0.33 ms, and that 1.57 ms was seen once and not again. Do not leave it out.
- The bodies' 0.17 ms in the world's tick for 50 of them: accepted. Keep the number in "Built".
- 4 % more on the traffic benches: accepted. The untouched `bench_minimal_traffic` rose by 3 % as well, so it is mostly
  the machine or the build.
- `bench_signals` after a chunk came, 3.45 ms over a limit of 3: not from this change, and it does not hold POP-17 up.
  Run it three times with nothing else running. If the median is over 3, file it with the numbers. Do not raise the
  limit.

## Read and found right

- What stands in a spot depends on the seed, the spot and the hour only; a higher share only adds cars.
- Lanes that unload and come back under another id are told apart; a lane's spots stay until the new ones are made.
- Going and coming both ask for nose and tail unseen; only our own entities are despawned; `gone` is bounded.
- `let_go` runs before bodies are given or taken, so a taken car is never despawned by the list.
- `spawn_standing_vehicle` leaves nothing behind when refused. Handbrake, else brake, never for a hull; every assist for
  a two-wheeler; its comment says that whoever takes it writes the whole input.
- Old profile files load as before with a share of 0, and the hash of traffic is the same with and without the resource.
- The baseline file has the one approved entry and nothing else.
- Pictures: from above, from the street and on the walk the cars stand in line at the kerb and face their way. In the
  eight pictures of the walk none changes or jumps. Eight stills a second apart do not show a jump between them; the
  4.8 mm and 0.06 degrees of the test do.

## Run again after the changes

`parked_cars` and `parked_alloc` in release and debug, `bench_parked_cars`, the three drives (none in view), ten minutes
by traffic, the rest of the `euc_vehicles` suite, rustdoc, `doc_freshness`, determinism, the short xtask checks, then
the usual gate. Those you listed as not run are still owed.

## Not checked

I did not run or measure anything, did not try the controls, and did not look at a steep street or at wasm32.
