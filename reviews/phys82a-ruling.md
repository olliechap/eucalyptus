# PHYS-82a: heaps over a region's edge go back bit for bit

Decision Maker, 2026-12-28, delegated; not the owner's. It read the code and the text and built and ran nothing, so every figure is the implementer's. **Approved with five changes**; it may be `done` when they are in and the checks below pass.

- *The gates*: heaps, `what_is_gone` and round patches are met; the restore is met by time. That no bit changes without regions was likely and not shown, and the step was measured only without regions: changes 1 and 2.
- *Six causes* where the scope named one: accepted, for the gate was "bit for bit" and each was needed.
- *Groups at an edge* from pairs that touch or were looked at: accepted. Only pairs that were already apart drop out, and a restore could not have known those.
- *The gap* of a collider changed just before a restore over an edge: accepted as a known limit, told in the module spec with what a player sees.
- *30 bits of the generation* in a rank (29 since what stands still ranks first): accepted. Two live handles never share an index.

Required:
1. The state of every tick without regions, before and after, for the city, a heap with joints and restores in it, and a broken wall: equal, or it comes back.
2. The city's and the heap's step on a grid, before and after: at most 2% more instructions, or it comes back.
3. The restore's instruction count and the shortest runs in the text.
4. The 150 heaps without a grid. If any differs, a small package of its own; it does not hold this one.
5. The missed rows go to PHYS-82b to 82d, and not to 82d alone.

What came of them: 1 is equal, on the last commit that changes code. 2 was 46% more for the heap, and was mended before landing: 0.1% less now, and the city 0.3% more. The Decision Maker read the mend and approved it, with a count of transfers and cuts over 600 ticks and `bench_seam_step` as conditions. That a round links all pairs that can meet is accepted: groups may be larger, and what happens at one edge may change the grouping at another. Both conditions are met: 2% more transfers at most and no cuts, and at most 0.6% more instructions.

What stands still ranks first, which mended the train's step from 2.6% to 0.6% more. The Decision Maker read and approved it. The rank goes by whether the body was fixed when the collider was made; that a collider changed while its body is frozen may rank otherwise than it does after a teleport is accepted as a known limit. 4: none of 150.

*The tower test* (`pieces_that_land_on_each_other_sleep`): an earlier ruling let one start in ten be late on a grid if that came only from the order of contacts, and asked for the same orders in both worlds. That showed a fault in the new code instead. The limit was withdrawn and the test is as it was.

Before `done`: physics, vehicles and netcode in debug on the final commit, and in release again where code changed after the ruling; rustdoc and test-no-default; `xtask ci --affected --test-jobs 4` after fetching main. No golden may move.
