# PHYS-73: what a blow drives into the ground comes out soon

Decision Maker (`claude-opus-5-6`), 2026-12-26, read and run on `befc36e09`. A delegated ruling, not the owner's own. (M) measured here, in release on the in-house step; (E) from the evidence handed in; (R) read.

**Approved with changes 1 and 2**: one test and texts. The code stays as it is. No second look is needed if they are made as written, the test passes and `xtask ci --affected` does. It may then be marked `done` by this ruling, after PHYS-69 is.

| Question | Ruling |
|---|---|
| 1. Fit to merge | **Yes, with the changes.** No fault in the code. In the gate only the golden hash guards it (change 1) |
| 2. A faster push past 2 cm, against what is not moved | **Accepted** |
| 3. Golden `6061d668` to `f12ba18d` | **Approved.** With `DEEP_RATE` at 0 the old hash comes back, so all of the change is this push (M) |
| 4. One loaded box of 1,800 | **Accepted** |

It is on the in-house step only, which is off, so no game sees it yet.

## Required before merge

1. **A test that the gate can fail.** A debug build runs 20 rooms, and in those no loaded box sinks without the push either (M). In release the test of fields fails without it by one box, and that of meshes passes. Add to `src/solve/tests/rest.rs`, as tried:

   ```rust
   /// What is deep in the ground is out of it within ten ticks and brings no speed along. Two that move are parted as softly
   /// as ever, in one island and in parts.
   #[test]
   fn only_the_ground_pushes_out_faster() {
       for cores in [None, Some(JobSystem::new(0))] {
           let mut w = World::new();
           w.cores = cores;
           w.settings.gravity = Vec3::ZERO;
           floor(&mut w);
           let half = vec3(0.5, 0.5, 0.5);
           let sunk = w.cube(vec3(0.0, 0.42, 0.0), half);
           let pair = [0.0, 0.92].map(|y| w.cube(vec3(5.0, 3.0 + y, 0.0), half));
           for _ in 0..10 {
               w.step();
               let speed = w.bodies[sunk].linear.length();
               assert!(speed < 0.05, "it comes out at {speed} m/s");
           }
           let deep = 0.5 - w.bodies[sunk].centre.y;
           let [a, b] = pair.map(|b| w.bodies[b].centre.y);
           println!("{deep} m deep, two {} m", 1.0 - (b - a));
           assert!(deep < 0.03, "{deep} m deep yet");
           assert!(1.0 - (b - a) > 0.05, "two that move are {} m apart", b - a);
       }
   }
   ```

   It gives 25 mm and 56 mm. Without the push the first is 56 mm, and with the push for all the second is 26 mm: it fails both ways (M).

2. **Texts.**
   - "What rests is never so deep", in `blocks.rs` and the build spec, is not so under extreme loads: a box under 10,000 times its weight rests 5 cm in (22 cm before) (M). Say "What rests is not so deep, but for under thousands of times its own weight".
   - `tests/beside.rs`: "none in one piece" is so of the rooms counted, not of others. Say that about 1 in 7,200 sinks, in tiles and in one piece alike. Add the row of other rooms below to the build spec's **Measured**.
   - The build spec gets a **Limits** line: what a lift crushes against a ceiling to a few centimetres comes out through the lift, and more often than before (below). And the **Reviewed** line with this file.

## What it does (M)

Boxes on rough ground in 600 other rooms, 7,200 a row, over 3 cm deep for ten ticks or more:

| | Loaded, tiles | One field | Tiles of meshes | One mesh | Thrown, tiles | Let fall, tiles |
|---|---|---|---|---|---|---|
| Before | 12 | 8 | 9 | 7 | 2 | 0 |
| Now | 1 | 1 | 1 | 1 | 3 | 0 |

Over 3 cm for even one tick: 39 now, 43 before, 368 on the backend. So the spec's account of the cause is right.

- *Pops.* A cube put 5, 10 and 30 cm into the floor is under 3 cm in after 5, 10 and 16 ticks, for 15, 35 and 65 before and 2, 5 and 9 on the backend. The most in a tick is 6, 15 and 50 mm. It never rises over the floor, and has 0.001 m/s left at most; with eight times its weight on it under 0.17, for the backend's 0.47. The passes after the move take the speed out. At 30 cm the 3 m/s shows as a quick slide, which the backend has too.
- *Energy.* 1,500 loaded boxes a row on flat ground, three rows: the worst gain in a tick is the same to four digits with the push and without, and as many gain over 0.1%, within two.
- *Thin floors and lifts.* Boxes, hulls, cylinders and capsules with eight times their weight let fall on them, on sheets of 1 to 10 cm, fixed and rising at 1.5 m/s, at 2 and 10 m/s, 300 a row: none goes through, with the push or without.
- *Slots too narrow by up to 20 cm*: the box sleeps, as before.
- *Lifts that stop 3 to 20 cm short of the room a body needs*, slabs of 10 to 50 cm: none is pushed out and none trembles, where the backend's cylinders and capsules do.
- *Lifts that crush* what is 0.2 to 1.2 m to a gap of 5 cm, at 0.5 m/s: of 60 each, out through a lift 20 cm thick come 25 boxes, 22 hulls, 42 cylinders and 58 capsules. Before it was 1, 10, 18 and 0; on the backend 21, 36, 25 and 33. At 2 m/s most come out either way. No solver can hold what has no room, and a game stops such a lift or removes the body. A cap of 0.5 m/s on the push mends the capsules only. Accepted as a limit.
- *Loads of 10 to 1,000 times*: the same or better, and all sleep.
- *Vehicles*: all 23 suites pass on the in-house step (E). The push goes by the depth and not by the weight, so a heavy hull is no other case.

## The design

- *Where it acts.* The blocks with what is fixed come last in the order, so one index parts them from the others. In parts the contacts within, across and with the ground are sets of their own, and the index is right in each (R, and the test has it). Kinematic and held bodies count as ground. No new state, nothing by worker or by address: as deterministic as the spring was.
- *Only against what is not moved* is right. The ground cannot be thrown, and pushing two bodies apart faster feeds a heap.
- *Other ways.* Not tried here: a stiffer spring for all, which stacks would have to bear, and looking farther ahead, which mends the cause and costs contacts that are never met. A push from 1 cm on is refused by the package for good reasons. The step at 2 cm is one of slope and not of speed, so nothing jumps there.

## The one box spared

Release has 1 in tiles for 0 in one piece, so the test stands at its bound, as PHYS-69's did at two. At about 1 in 7,200 either way that one is chance and not the tiles. If a later change tips it over, count other rooms before the bound is widened.

## Follow-ups, not blocking

- PHYS-11c: when the default turns, `beside` runs in the gate in release or with more rooms in debug, for 20 rooms show nothing of this.
- PHYS-11c: the line that a person accepts the loaded boxes (`reviews/phys69-ruling.md`) is met by this package. Lifts that crush are looked at with the feel.

## Not run

`xtask ci`, clippy, debug builds, ARM and WebAssembly, the vehicles' suites and the heap with the push for all, which I take from the package. The solver's own 38 tests pass, with the new one. Experiments were in a worktree that is gone.
