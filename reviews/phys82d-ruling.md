# PHYS-82d: fewer copies over a region's edge

Decision Maker, 2026-12-28, delegated; not the owner's. It read the code and the text and built and ran nothing, so every figure is the implementer's. **Approved with six changes**; it may be `done` when they are in and the checks below pass.

- *Four faults mended*, each of which can change a bit or an event against PHYS-82a: accepted. Old copies with three of the mends and the new code end alike in 239 of 240 random worlds, and the fourth mend explains the last. How often plain PHYS-82a differs was not counted.
- *The box search*: the first reading found no way for two bodies to touch unseen. That was wrong; see the addendum. Contacts and sensors are judged from where bodies stand when the tick begins, groups and joints are settled before, and a swept body never stopped at another region's loose body.
- *The copy that is pointed at its body's new place*, and *the one pass over touches*: right.
- *The restore over a corner*: at least a quarter less is needed to land, and 1.5 ms is the aim. Over 1.75 ms it comes back.
- *PHYS-82b and PHYS-82c are closed.* A restore is at most 19% of a restore with its first step, so the 30% they waited for cannot be reached. A game that shows the need gets a new package.
- *The rows*: 0.4 ms in contact, set by a delegated ruling, is withdrawn as a gate; the measured time must not get worse by more than a tenth without a ruling. 0.1 ms apart is the owner's and goes to the owner as a question of the budget. The advice is to budget a restore with its first step instead. Nothing waits for it.

Required:
1. The farther look for sensors costs by the swept bodies and not by all, measured with 2,000 loose bodies with sensors: no slower than PHYS-82a, or it comes back.
2. A kept test each for mends 1 and 3 that fails with the mend undone.
3. The restore over the corner timed on the final code.
4. The train in instructions: at most 2% more.
5. Texts: which mends the old code had in each comparison, what the new count leaves out, and whether the random worlds had swept bodies.
6. PHYS-82b and PHYS-82c closed in the build spec, and what pointed to them put right.

What came of them: 1 takes 38% fewer instructions than PHYS-82a with regions of 64 m and no swept body, and 24% fewer with 20. 2 is `a_copy_of_a_loose_body_is_no_ground` and `a_sensor_moved_away_from_an_edge_tells_that_it_left`. 3 is 1.24 ms, for 2.06 before. 4 is 0.1% more on the final commit.

Before `done`: physics, vehicles and netcode in release and debug on the final commit; `fewer_copies_change_nothing_at_full_size` once; the heaps over a corner and the tries of `what_is_gone_is_left_out` again, none different; rustdoc and test-no-default; `xtask ci --affected --test-jobs 4` after fetching main. No golden may move, or it comes back with the mend that moved it.

## Addendum: three faults found late (Decision Maker, 2026-12-28, delegated; not the owner's)

It read the code and ran nothing; the figures are the implementer's. The first reading held that no two bodies can touch unseen. That was wrong.

- **A. Bodies put far past an edge, or moved from far inside.** A body that changes its region can be far past the edge there in the same tick, beside one that was not looked at. It now has a copy in every region within the margin for that tick. What a tick moves from far inside, as in a row longer than a region, is looked at with the rest.
- **B. Sleepers beside a new copy.** A copy newly made beside a sleeping body woke it, which PHYS-82a did too. The copy of a body that itself sleeps now wakes nothing. The first mend spared every copy that lay still, and would have left a box in the air when the one under it was put aside. That was refused and put right.
- **C. Copies that go.** With fewer copies, one is also taken away while its body is still near. That made what it had touched wait to sleep all over again, which it would not have done had the copy stayed. Now it is roused but keeps its waiting time. This holds only while the body is within the margin, in another region, and has the colliders that the copy was made from. In every other case what it touched is woken as before.

*The group test* stays as in PHYS-82a: the row sleeps in tick 31 with regions and 30 without, before and after this change.

*Evidence:* in about 980 random worlds all but one end in the same state as with all the copies, and mend 3 explains that one. A restore over a corner takes 1.24 ms, for 2.06 before, and the train 0.8% fewer instructions. A, B and C each have a test in the normal suite that fails without the mend.

**Approved to land** when the condition on colliders in C is in the code, the list of copies that go is cleared in every tick, the texts are put right and the checks pass on the final commit. A person marks it `done`.
