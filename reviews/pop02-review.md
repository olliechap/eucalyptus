# Review of POP-02, cars and signals on the lane graph (2026-12-28)

Decision Maker (delegated by the project owner). Read: `9f26d45b` on `traffic`. Nothing was built or run in the
worktree. One defect was checked with a small copy of the model in Python, `/tmp/char/sim.py`.

**Ruling: not yet. One defect has to be fixed first: a car that is held at a signal does not see its line while another
car is in front of it, so a line of cars can follow one another through a red light. Everything you added beyond the
text is accepted, the second draw included. The baseline file is approved as written.** After the fix below, with its
test, and the runs still open, it may go in without another look from me.

## Must change before it goes in

### 1. A car in front hides the line, and the bend

**What happens.** `next_speed` stops at the first car it finds ahead (`break 'way`). The line of a held car is looked
at only in the loop after that. A car counts as being on the lane until its tail has left it. So:

1. The light turns amber. The first car cannot stop and rightly drives on.
2. The second car can stop, and `decide_entries` holds it. `next_speed` lets it follow the first all the same.
3. When the first car's tail is over the line, the second is too near to stop at 3 m/s². It is let go.
4. The third follows the second, and so on.

**How far it goes.** I copied the car-following, the hold and the order of the checks, and ran ten cars up to an amber
light. "Built" is the code as it is. "Fixed" looks at the line as well as at the car in front.

| Limit, driver | Amber | Built: cars that could stop and did not | Fixed |
|---|---|---|---|
| 13.9 m/s, default | 3.5 s | None | None |
| 13.9 m/s, speed factor 1.5, headway 0.5 s | 3.5 s | All nine; the last 23.6 s after amber began | None |
| 13.9 m/s, speed factor 1.5, headway 1.5 s | 3.5 s | None | None |
| 25 m/s, default | 6.3 s | None | None |
| 33 m/s, default | 8.3 s | All nine; the last 37.1 s after amber began | None |

So default drivers in town are safe, which is why the tests pass. Hurried drivers in town and default drivers on a
fast road are not. No two arms' cars meet, because green waits for an empty junction. But the other arms wait as long
as the line lasts.

The same hole is there for a car held for **room**. It can follow the one in front into a junction it cannot leave,
which is what D5 forbids.

**The bend** is missed in the same way. The speed for a connector ahead is not looked at while a car is in front on the
lane. A hurried car 9 m behind one that goes straight on at 15 m/s sees its own turn only when that one's tail is over
the line. It would need more than 8 m/s² then. This one is worked out by hand and not run.

**Part of this is my text.** Step 6 says "the nearest of". The car in front is nearer than the line, so the code does
what it says. It should say that all of them count, and the hardest braking wins.

**Do this:**

- Keep the distance to the line with the hold (`Joining::to_line_m` has it). In `next_speed`, a held car always takes
  `stop_mps2` of that distance, whatever is in front.
- Look at `slows_to` for every connector and lane within `look`, whether or not a car was found. Follow only the first
  car found, as now.
- In step 6 replace "The nearest of" with "Every one of these counts, and the hardest braking wins", and name the bend.

**Test, `a_line_of_cars_stops_at_red`:** ten cars at speed on one street, speed factor 1.5, headway 0.5 s. Amber comes
when the first can no longer stop, then red. No car that could stop at 3 m/s² when amber came passes the line. The
control, by hand: the code as it is now lets them through. Do it again with a full street behind the junction and the
light green: no car stands in the junction.

**Test for the bend:** in `a_slow_bend_is_slowed_for`, add a car close in front that goes straight on, with a driver of
headway 0.5 s behind it.

Then run the whole of `tests/traffic.rs` and both benches again, and put the new numbers where the old ones are. The
bench has room: 0.021 ms against 0.15.

### 2. The runs that are open

The suites of `euc_nav`, `euc_nav_world` and `euc_behavior`, and the affected pre-merge check, on the commit that has
the fix. Also `check-code-pins`, `check-feature-tests` and `budgets-sync`, if they were not run on it.

## What you added, one by one

| What | Ruling |
|---|---|
| **A second draw after 2 s of waiting for room** | **Accepted.** See below. |
| **Braking for a line** | **Accepted**, once item 1 is in. See below. |
| Room is the car, its gap and 1 m; it runs on through continuations | Accepted. A tail left in the junction would hold every arm. The cell edge was a hole in my text. |
| Decides within four times the wanted standing distance | Accepted. At the capped braking of 2 m/s² it is always more than `v² / 6`, so a car never meets a line it could have stopped for. |
| A lane that leads nowhere at a corner | Accepted as a limit. See "May wait", 1. |
| `set_plan` checks a loaded junction at once | Accepted. `plan` then always shows what runs. |
| Twelve pieces of road under a car | Accepted. 25 m of car needs lanes of about 2 m to pass it. |
| `DriverParams::ranges`, shared by district and `insert` | Accepted. One list of limits is better than two. |
| Five tests beyond the table | Accepted, and `drivers_of_every_kind_do_not_touch` is the best of them. |

**The second draw.** I missed this. D5 lets a car enter only where there is room, and D2 fixes its way for good. The
two together can lock a ring of streets, and your town shows that they do. The answer is right:

- The car stands at its line, so nobody relies on its way.
- The new draw comes from its seed, its turns and the number of ways given up, so a seed still gives one result.
- The hash covers both new numbers.
- It waits only while the light lets it go, since a signal is looked at before room.

It changes D2, so add there: "or when it has waited 2 s for room". One thing to know: the 2 s add up over several
greens while the car does not move. That is good, and "has stood 2 s at a green light" is near enough.

**Braking for a line.** Right, and needed. The model lets braking grow to the driver's own number, which may be 9, and
D6 lets a car go past 3. With 2 m/s² planned, and `v² / 2d` once that is more, a car alone that is held stays held.
The cap of 6 for a car ahead is right for the same reason, with 8 as the limit.

## My own review points

| Point | Found |
|---|---|
| `ten_minutes_without_a_touch` fails with signals off | The test asserts it: the same check on the same start must find two cars that touch. I read this and did not run it. The check has its own trail of each car and does not ask the flow. |
| Nothing but the model keeps cars apart | Yes. `advance` stops a car only at the end of the road. The 8 m/s² limit makes braking weaker, not stronger. |
| A held car stays held | **No**, see item 1. Yes for a car with nobody in front. |
| No `HashMap`, closure or trait object kept | Yes. `BTreeMap` and vectors only. The closures live inside one call. |

Also right: moves come from the state at the start of the tick; a signal write is one lookup; `connector_at` refuses a
stale connector; the revision moves only when lanes do; the plan's outlines and the three dependencies are as ruled.

## The baseline file

**`verify/baselines/reference/euc_population.json` is approved as written.** It has exactly the three entries I
approved, with no samples, and its targets and limits are the spec's: 0.15 and 0.3 ms, 0.05 and 0.1 ms, 20 and 40 µs.
The commit changes no other file under `verify`, and nothing in `engine/ci`, `engine/layers.ron` or `goldens`. The
fix must not change this file.

## May wait

1. **POP-13's outline** should say three more things to settle. A car's way can change while it waits at a line, so a
   path must not be fixed past that line. Somebody must take out the cars in `at_end`, or they hold up everyone behind
   them. A draw might avoid a lane that leads nowhere when there is another way. A line for each is enough, and it is
   easiest to add with this fix.
2. **POP-15's outline:** a car with a place to go needs a new route after 2 s, not a new draw.
3. **A town changes its lights in one tick.** The phase differs by junction and the time does not, so all of them turn
   amber together until a wait for an empty junction shifts some. That is my text's fault. It is where the 0.16 ms
   comes from. Give it to POP-16 with the offsets.
4. **Loops shorter than the look.** A car whose way comes back to a lane can find itself in `joining` twice and follow
   itself. It costs a little speed and nothing else. Skip a pair with the same car when someone is next in there.
5. **A new junction starts with green at once.** If a chunk is swapped for one with other arms while cars are in the
   junction, green does not wait for them. Starting a new junction at the all-red stage would close that.
6. **`DriverParams`** should say that `comfort_decel_m_s2` counts as 2 at most for a line, and as 6 at most behind a
   car.
