# VEH-24 Pursuit: plan ruling

Decision Maker (delegated), 2026-12-26, on the plan over `05d5e9dce`: **approved with conditions**. No second ruling on the plan is needed if they go in as they stand. `euc_vehicles` is the right home:
pure functions, no system, no new crate edge; behaviour has no vehicles edge and population never writes `VehicleInput`, so gameplay calls it.

1. **Split.** VEH-24: Follow, Get ahead, corridor, neighbours, an unseen quarry, stuck, gears. VEH-29, after it: Box, Stop, `box_slots`, ramming. Until then `PursuitGoal` has two goals and is `#[non_exhaustive]`.
2. Perception is BEH-05 and the driver task BEH-12, not BEH-14.
3. **The caller.** `DriveRequest` cannot carry a pursuit and behaviour cannot name `PursuitGoal`: BEH-12 makes the request, POP-07 gives goals and slots, GAME-19 maps, calls and writes, and depends on both packages. The rustdoc shows
   that caller. No guide page.
4. The chaser has its `gear` and `shifting`: a manual gearbox starts in neutral, and an automatic in reverse stays there until asked. Shifts by road speed, as `rig.rs`, which stays as it is.
5. `ChassisKinematics` in place of a pose and two velocities.
6. Neighbours are boxes, not circles: the side cars of a box would overlap as circles. One above or below is left out. In VEH-29 a neighbour has its slot.
7. `pursue(&Pursuit, &mut PursuitState, dt)`; `drive_towards` is public.
8. The corridor's points have their own half width, begin at or behind the chaser, end where it stops, and a way too narrow to pass on means waiting behind.
9. The state is registered, not replicated, and says `is_stuck` and `has_lost`. The tuning's defaults may be in code, as `LeanDesc`'s are; every field is public and brought into range, and no behaviour number is hidden.
10. The table of bounds in VEH-24. The plan's own could not all be judged: its bend asked for over 2 g, and its gap did not say from where to where.
11. The bounds of Stop in VEH-29. The plan's was met by a quarry alone, in 16 to 20 of 20: its heading turns by 60 degrees as it steers. A sideslip of 60 degrees or 3 m/s counts.
12. The bounds of Box in VEH-29, with where each begins.
13. "Read first", "Tests", "Done when". Misses are reported, never loosened; an impossible bound of 10 comes back before the code is bent to it.
14. `done` by delegated review of each package, once each condition has its test, the specs and `progress.md` agree, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

**Not checked.** The bounds of 10 are estimates. Those of 11 and 12 come from a crude driver, 8 seeds for Box, the brush alone with the assists off. The cost of a call, two-wheelers, trucks, ice, slopes and Reduced were not tried.

# VEH-24 Code review

Decision Maker (delegated), 2026-12-26, on `4e26f2bab`: **approved with fixes; not `done` until a second, short review of them.** The interface, the split, the crate boundary and the state stay as they are. The driver was not
sound outside the tested cases.

1. Two-wheelers weaved for ever (steer up to 0.74 a tick) and spoilt their braking by it.
2. It ran up to 8.2 m off long bends: it could steer no tighter than the bend its speed was chosen for.
3. Getting ahead in a left bend it drove into the quarry.
4. Behind a crawling quarry, and in a start on ice, it took itself for stuck and backed out.
5. It stopped up to 8.4 m past the end of its way.
6. It hit oncoming traffic, and followers touched on a way. Several chasers told to get ahead at once may still touch: allowed until VEH-29, if the documentation says one at a time.
7. Eight parts of the driver could be broken without a test failing. Each needs one that does.
8. What `gap_s`, `gap_m` and the 10 m/s² also decide must be said on those fields.
9. A comment in `tests/bench.rs` had moved to the wrong bench.
10. "Every bound is met" was not true, and is corrected.

**Accepted:** the time of a call as an open miss, no more work asked while it is under the hard limit of 3 µs; all five differences from the plan.
**`done` when:** the fixes are in, each with a test that fails without it; the second review; `xtask ci --affected --test-jobs 4` on the merged tree with cargo-deny and cargo-vet.

# VEH-24 Second code review

Decision Maker (delegated), 2026-12-26, on `6ef9cd35d`: **the rewrite is approved as the base; not `done` until A to D are in, each with a test that fails without it.** No third full review if the bounds are met. A bound that proves
impossible comes back.

- **A.** It gets out from behind something that stands: from where Follow leaves it, on open ground and on a way 10 m wide, in front within 20 s and without a touch; from nearer, past it, or `is_stuck()` within `stuck_s` and a second.
- **B.** Get ahead with oncoming traffic: 240 runs, no contact, at least 200 in front.
- **C.** Following traffic that brakes: 126 runs, no contact.
- **D.** At least 140 of the 180 passes in bends; a test of crossing traffic; a test for each part that could be broken unnoticed, or the part removed; the claim that each broken part fails a test corrected, with which they were; the cost
  of `corridor` and `neighbours`, and that Follow begins behind, in the rustdoc; rows for A, B and C.

**Accepted:** the time of a call as an open miss, under 3 µs in the bench. **Filed as VEH-30:** what the review found beyond these. Several chasers told to get ahead at once may touch until VEH-29.
**`done` when:** A to D are in, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

# VEH-29 Code review

Decision Maker (delegated), 2026-12-26, on `d9ea09682`: **approved with fixes.** The interface, the split into `close_in.rs` and the way of boxing stay. No third review if the bounds are met.

1. In bends the chasers left their way, in 10 of 54 boxes by up to 5.1 m, for they used all of the grip. On a way they keep `share_of_grip`. Bound: Stop 0 of 54 until the quarry stands; Box at most 3 of 54, none by over 1 m, 40 held.
2. The places swapped sides when the quarry backed or went against the way.
3. `is_stuck()`, the backing out and a push outlived what they were for.
4. After a lost quarry the grip and the slant of a box stayed.
5. `box_slots` cost 4.3 µs and no one had said so. Bound: 1.5 µs, with a row in the bench.
6. Chasers hit each other on the way from behind, 15 of 99 touches at over 5 m/s, and no one had said so. A row, a floor and a line in the rustdoc.
7. Five parts could be broken without a test failing: each gets one or goes.
8. The rustdoc says what a game sees of the grip, the 3 m, one place each, the 2.5 s and the speed across.

**Bounds replaced.** The closing speed in the box: the chaser's own part, against the quarry's course 0.6 s before, at most `most_ram_mps` plus 1 m/s, with the floor on the whole beside it. Stop at 25 m/s without assists: with hands
of up to 0.08 of the lock, alone 0 of 20 and chased at least 16; the old row is reported.
**Accepted:** leaning at once; all of the grip on open ground; the constants of `close_in.rs` as private, for they are technique and `most_ram_mps` is the behaviour number; 1.7 µs a call as an open miss under the hard 3; an equal car and
three cars from behind, 25 m/s with the assists on and the truck, as reported. **To VEH-30:** those, chasers that meet, a quarry that turns round on a way.
**Not checked:** ice, slopes and Reduced; trucks that box; a quarry seen late; real walls.
**`done` when:** 1 to 8 are in with their tests, the specs and `progress.md` agree, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

# VEH-30 Ruling on bounds

Decision Maker (delegated), 2026-12-26, on `1b90a9398`, before the work: **approved, with turning round on a way split off as VEH-31.** The bounds are the table of VEH-30, and that of VEH-31, in the build spec.

- **To be done, in this order:** traffic that crosses, a way that narrows, fast and narrow passes, one that comes where there is no free lane, Follow from beside or in front, chasers that meet, the time of a call.
- **Permanent limits, for the rustdoc and the caller:** holding an equal car, or a quarry with three cars, from behind (send four, faster ones, or begin beside it); Follow in front of the quarry on a way too narrow to be passed on (ask for Get ahead); the truck's
  fast pushes, which are the quarry's own swerves (new assertion on its own part).
- **Not possible:** no contact with one that drives on where there is no room; there the chaser's own speed counts.
- If the work outgrows size M, it is cut from the end, and what is cut comes back. No bound of VEH-24 or VEH-29 is loosened.

**Not checked:** Magic Formula tyres, ice, slopes, Reduced; crossers that brake or come at a slant, two at once, crossing in bends.
**`done` when:** every row has a test that fails without its fix, the rustdoc states the limits, the specs and `progress.md` agree, a short delegated review passes, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

# VEH-30 Code review

Decision Maker (delegated), 2026-12-26, on `3858f20e3`: **approved as `done` once three fixes are in, with their tests.** They are.

1. Told to follow from in front in the quarry's lane, a chaser could go to the side that had no room, and then never fell in: 18 of 36 runs on ways 7 to 10 m wide. It takes the side that has room.
2. A quarry on the far leg of a hairpin, level with the chaser but far ahead on the way, counted as beside. It goes by the way.
3. The contacts between chasers round an equal car got harder, at most 16.9 m/s against 8.9. That row is reported, not bound; the build spec says it.

**Accepted:** the time of a call as a bench without an assertion; the quarry of `pushes_for_a_while_and_keeps_to_its_side`, which now goes along the way; an own part of 6.3 m/s over 100 seeds, against the bound of 5 on 20. No bound of VEH-24 or VEH-29 is loosened.
**Noted:** a chaser stands for one that fills the way by itself, not for two side by side.
**Not checked:** Fixes 1 and 2 with other vehicles on two lanes; Magic Formula tyres, ice and slopes in the new rows.

# VEH-31 Code review

Decision Maker (delegated), 2026-12-26, before the merge: **approved as `done` once five fixes are in, with their tests.** They are.

1. A chaser that cannot come round never said so: shut in on a way of 10 m it changed gear 114 times in 40 s. It is stuck when its nose gains nothing for 5 s.
2. A two-wheeler rode into what it was told of. It leaves the way sooner than that, and stands before it where it can do neither.
3. It left a way that begins at it or 10 m behind it, by up to 10.1 m. It takes the way to go straight on back from there.
4. The test of four did not check that they come round: now all four within 30 s in at least 9 of the 10 runs in which the quarry gets away, and at most 2 of 16 over 1 m off, none over 6.5 m.
5. The specs and the rustdoc say what is left. The jam of two that turn beside each other, a nice-to-have, is gone too: whoever is further on goes first, and it is 10 of 10. This rule came after the review.

**Accepted:** that a chaser that the quarry shoves off the way does not count as leaving it, with the bound of 4 on the whole; in bends 3 of 54 by at most 0.56 m, with no room left for the next change; the truck at 24.3 s of 25, and about 26 s from other starts; the time of a call.
**Not checked:** Magic Formula tyres, ice, slopes, Reduced, several trucks together.
**`done` when:** `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet.

## VEH-31 Who goes first

Decision Maker (delegated, asked in the merge review), 2026-12-27, on `91c85b393`: **the rule that came after the review is sound, and `turns.rs` stays as it is.** `done` stands with two additions, without a further review. They are in.

VEH-34 changed this rule: `reviews/veh34-ruling.md`.

1. A test of the rule by itself, `waits_for_one_that_is_further_on`.
2. The build spec and the rustdoc of `corridor` say whom it waits for, for how long, and who does not wait.
