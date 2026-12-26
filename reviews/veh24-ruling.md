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
