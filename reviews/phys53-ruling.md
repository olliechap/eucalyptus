# PHYS-53: groups larger than a region's margin

Decision Maker (Opus 5.6, high effort), 2026-12-26, read on `ebf927faa`. Not Ollie's ruling.

**Approved with changes.** The package's scope proposed to solve one island across two regions. Keeping the whole group in one region
and copying the ground to it is accepted instead: it meets the goal, and on the backend's step too, which is the default. Chains of 480 m in four directions
stay within 1.2 mm of a world without regions for 240 ticks, and 24 random scenes gave the same hashes on 0 and 3 workers.

| # | Finding | Severity | Ruling | What was done |
|---|---|---|---|---|
| 1 | A body that leaves the group's region can meet another part of the group in the tick it leaves; the contact is seen, not solved. 56 such pair-ticks in 30 random scenes (2,156 before the package) | Medium-high | Must change | `find_partings`, after the reviewer's trial patch, and `bodies_that_overlap_are_in_one_region`, which fails without it on both steps |
| 2 | `bench_seam_train` fails its own check on the default step: the train was in the air | Medium | Must change | One floor under the whole track; it passes on both steps, and the figures are measured again |
| 3 | "A pair asleep in two regions came from a cut" is false: a restore of one body alone can leave one | Low | Text must change | Build spec and the comment on `find_links` |
| 4 | Each new square works out the bounds of every loose static: 6.7 ms with 40,000 | Medium | Follow-up | In PHYS-13b's scope |
| 5 | A move of a loaded group jolts its loads by up to 0.039 m/s on the backend; under 0.001 in-house | Low | Accepted | |
| 6 | 4,000 crates under a far chain: 9.1 ms a step, 7.6 with no regions | Low | Accepted | |
| 7 | `no_grid_world_is_unchanged` fails on the in-house step, before this package too | Note | File if not known | Known: in PHYS-10b's table |

- The two tests that held the old limit may go. The cut itself is still tested (`a_group_past_a_frames_range_is_cut`).
- Vehicle and destruction gates may rely on groups past the margin, up to 3,500 m from the region's origin, but not on one that `split_groups` counts.
- PHYS-13b no longer waits for PHYS-53.
- Once `xtask ci --affected` passes on the final commit and its dependencies are done, the package may be marked `done`.
