# PHYS-11a: swept CCD on the in-house step

Decision Maker (Opus 5.6, high effort), 2026-12-26, read and tested on `9fa5b5fbf`. Not Ollie's ruling.

**Approved with changes.** Sweeping after the solve and putting back only what is really in something is the right design, and so is the split of PHYS-11.

| # | Finding | Severity | Ruling | What was done |
|---|---|---|---|---|
| 1 | Bodies are held up by the edges inside flat ground: a cylinder at 60 m/s on a flat mesh goes 0 to 11 m of 150 | High | Must change: a face it was before and is still before was not gone through; a hit within 0.1 mm of the start is a touch from the start; a test of the way gone | As ruled. 44 of 45 cases within 2 m, tiles under 20 times the weight 145 m, as in the review's trial. `nothing_is_held_up_on_flat_ground` |
| 2 | The hold pushes a body to the wrong side of a kinematic wall that comes at it: 11 to 41 of 100 at 5 m/s | High | Must change: sweep in the target's frame; add the test. At 20 m/s and more both steps let many through: accepted | As ruled, and every fast body is swept against kinematic ones, not only `Ccd::Swept`. 0 of 100. `nothing_passes_through_a_wall_that_comes_at_it` |
| 3 | The ball in a flat cylinder's middle is bigger than the cylinder | Medium | Must change | The ball is gone: the way of the centre is a ray. The least half-thickness counts for how deep a piece is |
| 4 | A fixed 5 mm lets bodies of 4 to 12 mm through | Medium | Must change: no more than a fifth of the thickness. 1 or 2 of 400 in 5 of 250 cases accepted | As ruled. 1 or 2 of 400 in 4 cases. Bodies of 4 and 6 mm are in the thin-sheet test |
| 5 | A warm step with swept bodies does allocate | Medium | Text now; remove in PHYS-11c | Numbers in the build spec; PHYS-11c's scope |
| 6 | The wider bound in `wheels.rs` loosens the default step | Low | Must change | 5 m/s on the backend, 15 in-house |
| 7 | Text: which tests were settled, what is left alone, wedges | Low | Must change | Done |
| 8 | Bouncy boxes and chains gain energy, with sweeps or without | Medium | PHYS-11c | In its scope |
| 9 | Narrow wedges: at 15 degrees and 60 m/s 281 of 57,600 body-ticks outside for the backend's 162 | Low | Text; may follow | Now 145, and fewer than the backend in all 24 cases |
| 10 | One body-tick of 302,400 goes 2 cm deeper for PHYS-57's rule | Low | Passed on to PHYS-11c | In its scope |

- The split loses nothing. "PHYS-11" elsewhere means PHYS-11c.
- `unreached.rs` relaxes only "the rule changes something". `met > 20` in `seams.rs` is fine.
- Not found: any difference between 0 and 3 workers in 16 mixed crowds, a gain of energy from a body put back, a fault with disabled or removed colliders.
- No second review is needed if the sliding and kinematic numbers come out as in the trial. They do.
- The package may be marked `done` once `xtask ci --affected` passes on the final commit and its dependencies are done.
