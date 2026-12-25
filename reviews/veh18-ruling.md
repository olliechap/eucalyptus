# VEH-18 Parked vehicles sleep: code review for `done`

Decision Maker (delegated), 2026-12-25, in two reviews.

**First, on `2bf3a5da1`: approved with required fixes.** The design is accepted: `Rest` and `Held`, one ray a wheel,
`put_to_sleep`, and the velocity given back on waking.

| | Required | What was done |
|---|---|---|
| R1 | Alone in a region of a grid a car never slept, since the region skipped its step | `wants_step` counts a sleeping body that still has a speed. `a_car_alone_in_its_region_sleeps`, and a case in `euc_physics` |
| R2 | A change on the tick it falls asleep, or up to 7 before, was slept through: a brake released, the ground gone, a tyre burst | What it rests on must be as it was for half a second. `a_change_just_before_it_sleeps_is_not_slept_through`, on each of the last ten ticks |
| R3 | It slept with its engine at 5,687 rpm and its wheels at 230 rad/s, for ever | No shift, a steady engine, no wheel over 10 rad/s, and those in the air stopped. `an_overturned_car_comes_to_idle_before_it_sleeps` |
| R4 | No test of a car on a car, of the grip table, or of taking over a sleeping car | All three. That a take-over does not wake it is accepted |

Each new test of R1 to R3 fails on `2bf3a5da1`.

**Second, on `f3d176297`: approved with two small fixes**, `done` "without coming back" once they are in, the traces are
compared again and the affected gate passes on the merged tree.

| | Required | What was done |
|---|---|---|
| F1 | A lost wheel keeps the spin it had, so its car stayed awake for ever | It no longer counts. `a_wreck_sleeps` loses one at 15 m/s too |
| F2 | The documents: the size of the correction at a stop, which wrecks stay awake, and the car without a rear wheel | All three; VEH-22 filed for wheels in the air |

**The test that changed.** `a_driver_is_not_corrected_on_a_clean_link` "may stand as it is". It had passed by its one timing.
Of 1280 drives 27 got one correction, as the car stops; 27 on `2bf3a5da1` and 30 with sleep switched off. The new test is
stricter everywhere but at the stop. Its bound of 5 mm holds for that one drive; if a later change trips it at the stop it
may be raised to 10 mm with a reference to this ruling. "At most one" and "only at the stop" stay, and so does `NEAR_MPS`.
