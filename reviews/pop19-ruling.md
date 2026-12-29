# POP-19, Lights that answer the traffic: ruling and build spec text (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: POP-19's outline, `reviews/pop16-ruling.md` and
`reviews/pop16-review.md`, `src/signals.rs`, `src/traffic.rs` and their tests on `7c8e26da`, the settings, the module
spec and the guide. Nothing was built or run. The figures are the coordinator's, estimates are marked.

**Ruling: build POP-19 next, once POP-20 and what lies under it are merged. Longer greens begin with a measurement and
are left out if they do not beat a plain longer green. Offsets and `force_phase` are built in any case. Three things
in the outline change: what counts as a line, what an offset does to a longer green, and how the settings get in.**

## Is it the right one now?

Yes, but for another reason than the one I gave before. I said that lights cost every car. That is still so, but with
lights the town on trips now goes 1.009 times as fast as the one that wanders, so there is no hole left to close.
- *What a game lacks.* A mission cannot turn a light green, and a long road cannot be driven at one speed. Both are
  small and need no measurement.
- *What may be gained.* Of a phase of 12 s, about 5 s more go to amber, red and an empty junction (estimate from
  `AMBER_S_PER_MPS`, `ALL_RED_S` and the wait for the junction). A green of 24 s loses half that share. So a full town
  may gain something like a tenth. That is an estimate, and it is why the package measures first.

| Other package | Why not first |
|---|---|
| POP-24, what making cars costs | 0.2 ms of a target of 0.5 when it was filed. Nothing waits for it |
| POP-33, a car's plan in parts | Only towns much larger than today's feel it. Take it next if a game brings one |
| POP-21, which junctions have lights | P5, and a new version of `.mlane`. It will use the plans as POP-19 leaves them |
| POP-14, POP-18, POP-32 | P5 |

POP-19 is then followed by POP-33 and POP-24, both S, and with them the P4 work of this module is done but for reviews.

## What I found

**F1. The outline's count would almost never be 3.** It counts cars "not let in" that are slower than half their
wanted speed. While a light is green, `decide_entries` lets a car in as soon as nothing holds it, long before its
line, so the cars of a line that flows are all let in. And 12 s into a green, the cars within 60 m are moving again:
at 8 to 10 m/s with 18 to 20 m from one to the next (estimate), three or four of them, none slower than half. The rule
would fire only for cars that a longer green does not help, those behind a full street or one that waits to turn.

**F2. A longer green and an offset pull against each other.** With two phases of 12 s, a green that grows to 24 leaves
the other arm its least, 3 s, in every cycle, and its line then grows.

**F3. Nothing hands the actuation settings to the traffic.** `PopulationConfig::from_settings` makes the tiers and the
spawning; a game makes its `TrafficVehicles` by itself. A setting that nothing reads cannot go live.

**F4. A cycle has no fixed length.** Green waits until the junction is empty, so each phase starts late by what that
takes. An offset therefore has to be reckoned from the clock at every start, not once.

**F5. What the flow held in the last tick** is in `Car::held_at`, which is state. `entries` is scratch by the car's
place in the list, and cars come and go between two ticks, so the lights must not read it.

## Decisions

- **D1. What counts.** For each lane, going back from its line: cars on their way to that line, with the front within
  60 m of it, up to the first one that was held there in the last tick (`held_at`). So it counts the cars that would
  use more green. One that waits to turn across, or for room, and those behind it, do not count; the turner goes at
  amber, as now. Speed does not matter. The longest line of the phase's arms decides.
- **D2. How green grows.** As settled: at the end, with the setting's number or more, 2 s more, then again, up to
  twice the plan's green from its start. Not for a plan of one phase, a forced green, or a junction with an offset.
- **D3. An offset means fixed times.** A junction in a green wave keeps its greens. This replaces "a longer green takes
  its time from the phases after it".
- **D4. Where a phase with an offset ends** comes from the clock at each start (step 4). One that starts late is
  shorter and ends on time, but has 3 s at least, or its green if that is shorter.
- **D5. Off by default in the code**, as everything since POP-23: no town changes unless a game asks. The setting's
  default stays `true`, so a game that passes its settings on has it. If the measurement fails, both settings stay not
  live.
- **D6. The measurement has a control**: fixed greens of 24 s. If those do as well, the right answer is a line in the
  guide.
- **D7. `force_phase` takes a `usize`**, the place in the plan's phases, not a `u8`. A second call replaces the first.
  A new plan forgets it.
- **D8. A green that nobody uses still runs its time.** Ending it early would make a quiet town look more awake, but
  the controller does not know of the player's car or of people on foot at a line, and would turn on them. It goes into
  POP-21's outline as a line, to settle with stop signs.

| Approved | Not |
|---|---|
| Fields of `Junction`, one of `SignalPlan` | Anything read from the graph in `match_junctions` |
| One pass over the cars in a tick in which a green ends | A count in every tick, or state in the flow |
| The two settings go live if step 1 passes | A new setting, a new default green |
| Public API as in the text | New crates, crate edges, goldens, protected paths |

## For the build spec

```markdown
### POP-19 Lights that answer the traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-16 | todo |

**Goal.** A green lasts longer while cars still come, if a game asks for it. Lights along a road can turn green one
after the other. A mission can give a phase green. If nobody asks, every town runs as before, to the bit. **Longer
greens begin with a measurement, and are left out if they do not beat a plan with longer times.**

**Read first.** `reviews/pop19-ruling.md`, `reviews/pop16-review.md`. `src/signals.rs`, all of it; in `src/traffic.rs`
`decide_entries`, `list_joining` (how far it is to a line), `leaves_at` and `held_at`; `tests/traffic.rs` (`drive`,
`full_town`, `greens`, `two_arms_at_once_move_more`).

**Change.**

| File | What |
|---|---|
| `src/signals.rs` | Longer greens, the offset, `force_phase` |
| `src/traffic.rs` | The cars before each line, on request. No new state |
| `src/lib.rs` | Export `wave_offset_s` |
| `tests/lights.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Every `SignalPlan { phases }` in tests, the example and the guide | `..SignalPlan::none()` |
| `population.settings.ron`, the module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.**

    pub struct SignalPlan {
        pub phases: Vec<SignalPhase>,
        /// The first phase gets green when the lights have run for so many seconds, 0 to 3,600, and again after each
        /// cycle: all greens, ambers and a second of red after each. Its greens never grow. None: whenever.
        pub offset_s: Option<f32>,
    }

    /// The offset of a junction so far along a road, so that cars at that speed find green after green. The plans must
    /// have the same greens, with the road's arms in the first phase.
    pub fn wave_offset_s(along_m: f32, speed_mps: f32) -> f32;

    impl TrafficController {
        /// Green goes on while at least so many cars (1 to 20) still come to one line, up to twice the plan's. None,
        /// as at first: the plan's times.
        pub fn set_longer_greens(&mut self, cars: Option<u32>);
        /// `pop.signal_actuation` and `pop.signal_actuation_queue`, for [`Self::set_longer_greens`].
        pub fn longer_greens_from(values: &Resolved) -> Option<u32>;
        /// Gives a phase of a loaded junction green for 1 to 600 s, once the one that is on has ended through amber
        /// and the junction is empty. Then the plan goes on with the phase after it. Forgotten with a new plan, and
        /// when the junction unloads.
        pub fn force_phase(
            &mut self,
            junction: JunctionId,
            phase: usize,
            duration_s: f32,
        ) -> Result<(), PopulationError>;
    }

**Steps.**

1. **Measure first.** Build steps 2 and 3 roughly, on a branch. Each run below 20 minutes, seeds 7, 8 and 9, four ways:
   greens of 12 s as now; fixed greens of 24 s; longer greens from 3 cars; and from 2.

   | Run | Look at |
   |---|---|
   | `grid(4)` with lights, cars that wander, 150 and 250 | Mean speed, junctions passed, longest stand |
   | `grid(4)` with lights, 150 cars on trips that keep clear (POP-20) | The same, and trips there |
   | One `cross(500)`: cars keep coming on two arms that face each other, one in 20 s on each of the others | Cars through, by arm; longest stand on the quiet arms |

   Means of the seeds; for the longest stand the worst seed. **Longer greens are built if**, with 3 cars, all of this
   holds:
   - In at least one run 5 % more junctions are passed (in the last run: cars through) than with 12 s, and in none
     over 1 % fewer.
   - No longest stand is over 360 s, the limit of `a_full_town_keeps_moving`.
   - In at least one run they pass 3 % more than fixed 24 s, and in none over 3 % fewer.

   If only 2 cars pass, send the figures before going on. If neither does, leave out step 3 and its tests, keep both
   settings not live, write the table under "Built, and what differs", and go on with steps 4 to 6. If fixed 24 s are
   as good, say in the guide that a busy junction wants a longer green. The default of 12 s stays: another one changes
   every town and needs its own ruling.
2. **The cars before a line.** A function of the flow fills a list it is given: for each car that is not in a junction
   and not at the kerb, the first line on its way, if its front is within 60 m of it: the signal slot, the lane that
   ends there, how far, and whether `held_at` is that lane. Sorted by slot, lane, distance and id. The count of a lane
   stops at the first car that is held. It reads the cars only, never `entries` or other scratch.
3. **Longer greens.** When a green ends that may grow, count. As many cars as asked, in one lane of an arm that has
   green: `until` goes on by 2 s, but not past twice the plan's green from its start. The first, shorter green after
   loading has the same end. The pass over the cars runs at most once a tick, and only in a tick in which such a green
   ends.
4. **Offsets.** In `Junction::start`, for a plan with an offset and more than one phase. A phase's length is its
   green, its longest amber and the second of red, in ticks; the cycle is their sum. The place in the cycle is the
   controller's tick less the offset, modulo the cycle.
   - The next phase: if it is late by up to half a cycle, its green is that much shorter, but 3 s at least, or the
     plan's
     green if that is less. If it is early, longer.
   - After loading, after a new plan and after a forced phase: the phase that the clock says; if less than the least is
     left of its green, the one after it, early.
   - A phase of green for good (one phase) takes no notice of the offset.
5. **`force_phase`.** Refuse a junction that is not loaded, a phase the plan has not got, and a time that is not 1 to
   600 s. If the phase is green now, it stays so for the time, from now. If another is green, it ends in the next tick.
   In amber or red, the forced one is next. A plan of one phase: nothing to do, `Ok`. A forced green does not grow.
   `set_plan` forgets it. It never cuts amber, red or the wait for an empty junction.
6. **Nothing in `match_junctions`** but the first values of the new fields. `fits` and the default plan stay; a plan
   that does not fit loses its offset with it.

**Tests.** `tests/lights.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `nobody_asked` | `grid(4)`, 150 cars, 10 minutes: flow and signal states tick for tick as before. The old hash is printed on the commit before and compared by hand; in the test, a controller with `Some` and then `None` before the first tick is the same as a new one | |
| `green_grows_while_cars_come` | The last run of step 1, 5 minutes: greens of the busy arms last up to 24 s and never longer; those of the quiet arms 12 s | Do not look at the twofold: longer than 24 s |
| `green_does_not_grow_for_a_full_street` | The street behind the green is full: 12 s. A car that waits to turn across with five behind it, and nobody coming: it goes; oncoming cars without end: they alone make it grow | Count held cars too |
| `a_line_is_counted` (unit test in `traffic.rs`) | Cars at 5, 20, 59 and 61 m: 3. Over a cell edge as well. The second one held: 1. Two lanes: the longer, not the sum | |
| `a_full_town_with_longer_greens` | 250 cars, seeds 7, 8 and 9, 20 minutes: no touch, the limits of `a_full_town_keeps_moving`, and as many junctions as step 1 gave, less a third of the gain | |
| `an_offset_is_kept` | Empty junction, offsets 0, 7.5 and one over the cycle: the first phase gets green in the very tick, for ten cycles; loaded in the middle of a cycle too | Reckon the offset once, at the start |
| `an_offset_is_kept_with_traffic` | 150 cars: the first phase never starts over 10 s late, 20 minutes; every phase has at least 3 s | |
| `a_green_wave` | Five junctions 200 m apart, a group of eight cars that go straight on: offsets by `wave_offset_s` against all at 0. Print the stands; at most half as many | |
| `a_phase_is_forced` | From green of another phase, from amber, from red, from its own green; the time; the phase after it; never two phases at once; amber and red whole; a car in the junction is waited for | Leave out the wait: a car is met in the junction |
| `what_force_phase_refuses` | An unknown junction, one that is unloaded, one without lights, a phase too many, 0.5, 601 and no number. After a new plan and after unloading: forgotten | |
| `the_same_with_all_of_it` | Longer greens, offsets on one row, a forced phase now and then: two runs, cars put in forwards and backwards: the same flow and signal states | |
| `tests/traffic_alloc.rs` | Warm, with longer greens on: a tick allocates nothing | |

Every test that is there passes unchanged but for `..SignalPlan::none()`. TOURHASH, TRIPHASH and CITYHASH stay.

**Bench.** No entry. `bench_signals` within its limits and, off, within 5 % of before; the tick after a chunk came is
not longer than before (limit 3 ms). Printed: `bench_minimal_traffic` with longer greens on, at most 0.005 ms a tick
more in the mean.

**Settings.** `pop.signal_actuation` and `pop.signal_actuation_queue` go `live: true` if step 1 passes, read by
`longer_greens_from`; its unit test reads the file, as `config_reads_the_settings` does. The help of the second says
"Cars that still come to one line for a green to go on". 60 m, 2 s, twice and 3 s are constants with a comment each.
**Goldens, file formats, crate edges.** None.

**The rest.**
- *Guide*, "Signals": how to turn longer greens on, with settings and without; a green wave, with the helper, and that
  it is for one direction; `force_phase` for a mission, with the warning that a player may still be in the junction.
  Take the three out of "What is not built yet".
- *Module spec*: "Signals", the API sketch, build item 10, the data formats line on offsets; the limit about a car
  that waits to turn names no package any more. *POP-21's outline* gets: "a green that nobody uses ends early, once
  the lights know of the player and people at a line".

**Limits to write down.**
- The lights count the traffic's own cars, not the player's nor virtual ones.
- In a street of one lane a car that waits to turn across still holds up those behind it; a longer green does not help.
- An arm on red waits up to twice as long while the other one is busy.
- A green nobody uses runs its time.
- A wave fits one direction and plans with the same greens and speed limits. Each green starts late by the time the
  junction takes to empty, and a full road breaks the wave.
- An offset counts from when the game's lights began to run, so lights in two worlds agree only if they began together.
- `force_phase` is forgotten when the junction unloads and is not saved.

**Not in it.** Greens that end early. Phases for people on foot (POP-06). Red for all. Priority for emergency vehicles
(POP-07 may call `force_phase`). Which junctions have lights (POP-21). Waves that find themselves. Lights online.

**Done when.** The figures of step 1 are in "Built, and what differs" with the outcome; the tests pass and the changes
by hand fail as told; the hashes with nothing asked are those from before; the benches are as said; the usual gate
passes.

**Review.** The Decision Maker, first with the figures of step 1, then with the change. No pictures.

**If it grows past an M**: offsets, the helper and their three tests become a package of their own. `force_phase` stays.
```

## Order, and what to send back

1. Merge the stack under POP-20, with its R1 to R3.
2. Steps 2 and 3 roughly, then the table of step 1, four ways and four runs. Send it with the outcome by the rule. You
   may go on with steps 4 to 6 meanwhile; they do not depend on it.
3. The finished change with its figures by hand and the benches.

If a car stands longer than 360 s in one seed only, send that seed's figure for 12 s beside it, as
`a_full_town_keeps_moving` allows one of three to be over 240.

## Not checked

That longer greens gain anything: the tenth is an estimate, and no figure of today says it. How cars are spaced 12 s
into a green (F1) is an estimate from the car model, so the measurement prints 2 cars beside 3. That eight cars stay
together over 800 m, and that a phase starts at most 10 s late with 150 cars: if either is wrong, send me the figure
and do not loosen the test alone. I did not read the example in `euc_client` beyond its call of `set_plan`.
