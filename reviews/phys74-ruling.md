# PHYS-74: the in-house step as the default

Decision Maker (`claude-opus-5-6`), 2026-12-27, read and run on `0e1422631`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores that was busy with other work; (E) from the evidence handed in; (R) read.

**A. Yes, with changes. `physics.backend: engine` becomes the default once changes 1 to 4 are made and the checks under "What turns it" pass.** No further ruling is needed then. Until then `rapier` stays.

**B. The brake as built is refused for a default.** It gets a most: over 0.25 rad/s it brakes no harder than at 0.25. This was tried here. Swings go on nearly as on the backend, and every test of `euc_physics` that I ran passes.

**C. The other misses are accepted**, each by itself, below. One new fault is filed: a deck between two banks that trembles under a load (PHYS-77). It does not hold the switch.

| Question | Ruling |
|---|---|
| 1. The brake | **Missed. Change 1** |
| 1. The friction of limits | **Missed, and accepted as it is** |
| 1. Handling | **Met**: no new miss |
| 1. Ceilings | **Accepted**, by turns with PHYS-11c's own build |
| 2. One core | **Missed, and accepted for a default** |
| 3. What it gives | **Enough** |
| 4. Who gets it without choosing | **Right for most games. The guide names those that should choose `rapier`** |

## 1. The brake

**Which reading holds.** The bar asks for the same swing in small steps. That is to find what the solver adds to the physics. The brake is what it adds, so an equation that has the brake in it cannot judge the brake. By the equation without it, or by the backend, a weight on 1 m misses: half its swing is gone after 9.5 s, and both of the others have over 80% after 30. The evidence is right that the solver does what it was told.

**Why it matters.** Lamps, swings, signs and wrecking balls are what games hang on joints. A default that stops them in half a minute is one that players see and game makers cannot explain. A setting for each joint leaves the fault in place for all who do not know of it. A weaker brake loses what it is for.

**What is right.** The brake is there for slow trembling, and there it may stay as it is. A swing is fast. With a most, the brake is what a dry bearing does: a big swing loses a little each time, and a small one dies away. Fading the brake out with speed was tried in PHYS-10c and let a bridge creep. This does not fade: it stays at its most.

Left of a swing begun at 1 rad (M; the rows without a most and the backend's are the same as E's):

| | Weight on 1 m, 10 s | 30 s | Chain of five, 10 s | 30 s | Ragdoll by a hand, 30 s |
|---|---|---|---|---|---|
| Equation, no brake | 1.00 | 0.99 | 0.99 | 0.98 | |
| Backend | 0.93 | 0.83 | 0.95 | 0.89 | 0.19 |
| As built | 0.48 | 0.12 | 0.77 | 0.56 | 0.13 |
| At most as at 0.4 rad/s | 0.88 | 0.65 | 0.90 | 0.77 | 0.15 |
| 0.3 | 0.91 | 0.74 | 0.92 | 0.80 | 0.16 |
| **0.25** | **0.92** | **0.78** | **0.93** | **0.82** | **0.17** |
| 0.2 | 0.94 | 0.82 | 0.93 | 0.85 | 0.17 |
| 0.1 | 0.97 | 0.91 | 0.96 | 0.89 | 0.19 |

What the brake is for (M). A car on the bridge of `a_car_crosses_a_plank_bridge_and_stands_on_it`, at 24 places, with the banks 0 to 30 cm nearer to each other than the planks are long, so 192 runs in all:

| | Car creeps over 10 mm in 5 s | The most | The middle plank goes up and down by, median | The most |
|---|---|---|---|---|
| Backend | 19 | 19 mm | 3.5 mm | 13 mm |
| As built | 19 | 41 | 6.5 | 44 |
| 0.4 | 20 | 29 | 6.5 | 40 |
| 0.3 | 15 | 25 | 3.7 | 20 |
| **0.25** | **17** | **23** | **4.3** | **34** |
| 0.2 | 27 | 33 | 5.0 | 55 |

Loaded arms and tables sleep as often at 0.2, 0.3 and 0.4 as now, 28 and 29 of 60, and at 0.25 too. A weight on 0.3 m that swings by 0.3 rad sleeps after 23 s for 9, and one on 1 m after 53 for 35.

These scenes are chaotic, and the differences between 0.2, 0.3 and 0.4 on the bridge are partly chance. 0.25 is taken because it is within 0.07 of the backend's swing after 30 s and over all 192 runs no worse on the bridge than what is there. With 5 mm to 2 cm of slack it is a little worse, and with none far better (PHYS-77). It is a choice and not an optimum.

## 2. The friction of limits

The bar is missed and I accept the friction at 0.5.
- *It was the wrong bar.* It took for granted that a limp body has one place to end in. By a hand and over a ledge, 1 mm aside moves a limb by more than the friction does (E).
- *By a foot and on 30 degrees it is the friction*, as the evidence says. In the frames both ways of the in-house step fold alike for the first 2.75 s by a foot, and on 30 degrees all three rows look the same (I looked at the frames of the foot, 30 degrees, the nearer ledge and the swung hand). No limb sticks out or hangs in the air.
- *The backend is farther off* in seven of eight rows, by the median and by the most.
- *It does work.* At 0.3 four heaps of ragdolls in 330 were awake after 9 s, and at 0.5 none (PHYS-10c).

With change 1 the medians are 0.14 to 0.28 on slopes and the most on 30 degrees is 0.53 for 0.35 (M). That is accepted with it. The bar is closed and not asked for again.

## 3. Handling and ceilings

- *Handling* (R, both files): 4,140 rows on each, 19 misses in-house, all of them among the backend's 20. Met.
- *Ceilings.* They were set "on this kind of machine", and this one takes a third longer for the same build. By turns PHYS-74 takes 0.42, 1.36, 6.2 and 0.10 ms where PHYS-11c's build takes 0.43, 1.25, 5.9 and 0.10 (E). As shares of the day on which the ceilings were set that is 0.30, 1.03, 4.6 and 0.09, under all four. Accepted. The milliseconds on this machine are over in three rows, and the text says so. A client restores a few bodies and pays for those.

## 4. One core, and who gets it

The bars are missed: 1.51 for the city and 1.87 for a heap of 1,000, for 1.5. Accepted for a default, for these reasons.
- *Most games have more than one core.* On two the city is faster than the backend (0.89), and the heap of 1,000 slower (1.29). On four all four scenes are faster.
- *It is a ratio of small numbers for most scenes.* The city has 2,490 bodies awake and takes 15 ms on one core. What a small game has awake is a small part of that on either step. What sleeps costs 0.02 ms for 1,000 (E).
- *What it gives cannot be had otherwise*: contacts that go on bit for bit after a restore, hardly anything through a wall, joints that do not gain energy, and loads that rest where the backend's go on by a metre.
- *A wrong choice is seen at once in one case and not in the other.* A game that is short of time finds it in its frame check and sets one line. A game whose bodies go through a wall one time in a thousand finds it from its players.

**Who should choose `rapier`**, client and server alike: a server that runs more worlds than it has cores and has little of its tick left, and a game in a browser with many hundreds of bodies awake at once. No default by platform: a client and its server must run the same step.

## Required, in this order

### 1. The brake gets a most

In `src/solve/joint.rs`, beside `BOUNDLESS`:

```rust
/// The turning, in radians per second, past which a load brakes no harder. Slow trembling is braked in full. A swing is
/// faster, and loses a little each time, as in a dry bearing: without this a weight on a metre is still in half a minute.
const BRAKED_TURN: f32 = 0.25;
```

Where the tick's brake is taken up again:

```rust
let most = -turning.dot(*axis).clamp(-BRAKED_TURN, BRAKED_TURN) * self.brake_rate;
```

In `rub_two`:

```rust
let mut now = u * now.dot(u) + v * now.dot(v);
let (size, most) = (now.length(), self.brake_rate * BRAKED_TURN);
if size > most {
    now *= most / size;
}
self.brake = now;
self.twist(two, self.brake - was);
```

`MPSN`'s number stays at 1: the field is still an impulse, and it is clamped as each substep begins.

**Tests**, in `tests/joint_record.rs`, not ignored:
1. `what_swings_goes_by_its_equation` gets the most in its equation. The turning that is braked is the part across the load, so `twist` is multiplied by `min(1, 0.25 / (|turning| * sqrt(share)))`. The bound of 0.01 rad over 6 s stands. Its last line, that the brake can be seen, asks `left(10) < 0.95` over 12 s.
2. New, `a_swing_goes_on`: the weight and the chain from 1 rad, in-house, have at least 0.90 left at 10 s, and at least 0.75 at 30 s.
3. New, `a_small_swing_dies_away`: the weight on 1 m from 0.05 rad has half after 8.5 to 10.5 s.

This is a commit by itself. Its goldens that change are listed.

### 2. The record is made again

`record` is run on change 1, and the table in the build spec replaced. The equation has two rows, without the brake and with it as it is now, and the backend stays beside them. The old figures of the in-house step stay in one line as what was refused. No second look at frames is needed.

### 3. The switch

- **`PhysicsWorldDesc::default()`** and `physics.settings.ron` both say the in-house step. A game that builds the struct and reads no settings gets the default too, as `third_person.rs` does.
- **`"rapier"` in `apply_with` must set both fields to `false`.** Today it takes them from `Self::default()`, so after the switch `rapier` would choose the in-house step. The check in `tests/physics.rs` that says "Until PHYS-74" asserts `false` for `rapier` and `true` for `engine`, on any environment.
- **`EUC_PHYSICS_STEP`**: unset is the default step, `backend` is the backend's, `in-house` stays allowed. `EUC_PHYSICS_DETECTION` as now.
- **`xtask test-physics-step`** runs its suites on the step that is no longer the default, with `EUC_PHYSICS_STEP=backend`. `rapier` is a choice that games have, so it stays gated as `engine` was. Its docs, `ci/pre-merge.ron`'s comment and `detection`'s check that the step is on follow.
- **Tests that need the backend's step** name it in their description. No tolerance and no bound is changed to make a test pass on the new default. One that fails for any reason but bits comes back here.
- **Goldens that change** are listed in the build spec, each with its reason.

### 4. Texts

- **`docs/guide/bodies.md`**, the table: `engine` "(the default)" for "Nearly every game: heaps, ragdolls, chains, fast bodies, and online games that predict them". `rapier` for "A server with more worlds than cores, or a web game with many hundreds of bodies awake at once, if the frame check says that physics is what takes too long. Set it on the client and the server".
- The same page, a new section, "Things that swing": "What hangs on a joint swings on for minutes and then comes to rest by itself. For a door or lamp that should stop sooner, raise its `angular_damping`."
- The same page, under "Not built yet": "On `engine`, a deck of planks pulled straight between two banks may tremble by one to three centimetres under a car. Give it 5 cm of slack in 12 m or more. On `rapier` the same deck lies nearly still but sinks by a metre."
- **The setting's help**: "On two cores or more it is mostly faster than Rapier. On one it takes up to twice as long."
- **`joint_brake`**, the doc, and PHYS-10c in the build spec: "A weight on a metre loses 7% of its swing a second" holds for swings slower than 0.25 rad/s. For larger ones it loses about a twentieth of a radian in 7 s.
- **`progress.md`**, a line for games that move to this commit: bits of replays and golden hashes change; a body-state snapshot saved by a world on the backend's step is refused where the substeps differ, which they do by default; `physics.backend: rapier` keeps all as it was.
- **The build spec, PHYS-74**: status, this file, and the misses as **missed** and accepted here, not as met.

## What turns it

All of these, and nothing else:
1. changes 1 to 4, as written;
2. `a_swing_goes_on` and the other tests of change 1 pass;
3. `cargo test -p euc_physics -p euc_vehicles -p euc_netcode -p euc_gameplay_net` on both steps, and `beside`, `unreached` and `joints_random` in release;
4. `handling` recorded again in-house after change 1, with no miss that is not in today's 20;
5. the city on one core, by turns with today's commit, no slower by over 3%;
6. `xtask ci --affected`, and PHYS-11c, PHYS-72 and PHYS-76 `done`.

If 2 to 5 fail, the numbers come back here and only the thing that failed is ruled on. The friction of limits, the ceilings, one core and the choice of default are settled and are not opened again. The owner is told of the outcome and may turn it back.

## Status, and what is filed

PHYS-74 stays `doing` until the changes are in, goes to `review` with them, and may be marked `done` by this ruling once "What turns it" holds.

**PHYS-77, "What hangs between two banks lies still under a load"**, P5, M, depends on PHYS-74. It does not hold the switch.

*What was found* (M). No test looks at the deck: the bridge's test asks only how far the car creeps. The middle plank as the car stands braked, 24 places a row, up and down in 5 s:

| Banks nearer by | Backend, median and most | As built | At 0.25 |
|---|---|---|---|
| 0 | 3.6, 6.9 mm | **33, 35** | 3.9, 18 |
| 5 mm | 3.8, 9.1 | **11, 19** | **14, 22** |
| 1 cm | 3.8, 7.1 | **8.7, 13** | **13, 17** |
| 2 cm | 3.8, 6.3 | 7.2, 10 | **8.7, 15** |
| 5 cm | 2.5, 6.3 | 2.8, 7.0 | 2.4, 5.6 |
| 10 cm | 2.9, 5.9 | 1.7, 9.1 | 1.7, 5.3 |
| 20 cm | 1.8, 6.4 | 1.4, 12 | 1.4, 34 |
| 30 cm | 6.0, 13 | 2.2, 44 | 1.7, 9.5 |

As built it goes round in three ticks, for ever, and can be seen. It is not the car's: a box of 1,350 kg in its place does the same, by 25 mm on the straight deck. More brake does not help: twice as much makes it 45 mm.

*Why it does not hold the switch.* The backend's deck sinks by 1.07 m where the in-house one sinks by 2 cm, with no slack at all. Either can be seen, and the car creeps over 10 mm about as often on both. Five centimetres of slack mend it.

*Scope.* Why a deck that is pulled straight goes on. Begin with one plank between two banks, and with what a joint that pulls nearly along its bodies makes of a push across them. Then the longer tail at 20 and 30 cm. `BRAKED_TURN` may be moved, inside the bars of `a_swing_goes_on`.

*Gates.* In the 192 runs, as a test in release with fewer in debug: at each slack the deck moves by at most 4 mm in the median and 10 at the most, and no car creeps over 10 mm. Arms, tables and heaps sleep as often as before. The city on one core is no slower by over 2%. If each cause found has been worked on once and a gate is missed, it closes with its numbers.

**PHYS-75** stays as it is. PHYS-77 looks first whether the two are one fault, and says so there.

## Not run

`xtask ci`, clippy, debug builds, ARM, WebAssembly, the switch itself, and the suites of `euc_vehicles`, `euc_netcode` and `euc_gameplay_net` with change 1. The equation with the most in it, and the two new tests, are written here and not run. No bench was run: the machine was busy, so costs and ceilings are the evidence's.

With change 1 at 0.25, in-house and in release, these passed: `euc_physics`' own tests, `energy`, `ragdoll`, `limit`, `step`, `d6`, `joints_random`, `determinism`, `snapshots`, `physics` and `joints`. They also passed at 0.3. The experiments were in a copy outside the repository that is gone. The most was read from the environment there, and is otherwise the code above.

# Second ruling: what came back

Decision Maker (`claude-opus-5-6`), 2026-12-27. A delegated ruling, not the owner's own. I read the code. I ran nothing, so the figures are the evidence's.

**The in-house step stays the default.** A mends a real fault. B to E show no fault that turns it back. No further ruling is needed unless a condition below fails.

**A. Friction by the push that is left: approved, `LITTLE` = 0.02.**
- The digest of `the_same_heap_gives_the_same_bits` is recorded again and listed with its reason.
- `handling` and `record` are run with the mend in.
- Wall time cannot show 3% on this machine, so check 5 is judged by instruction count: the city on one core against `0e1422631`, with everything since. If it is over 3%, `LITTLE` is 0.03 and it is counted again. If it is still over, it comes back.
- `give_back` pushes after the last friction, so by reading, a bouncing knock still rubs too little. Measure the new test's share at restitution 0.5 and write it in the build spec. The new test's comment says "without bounce". This does not hold the switch.

**B. Two drivers who touch: changed.** A limit of 0.3 for both steps is refused. The test exists to catch a led car that stands still in each step, which gave 0.27 m, and 0.3 would let that through.
- *Leaning*: 0.2 stays on the backend's step. In-house it is 0.3, chosen by `PhysicsWorldDesc::default().in_house_step`.
- *After the last touch*: the backend keeps 36 ticks, 0.05 m and 0.5 degrees. In-house has two checks: from 36 ticks under 0.2 m and 1 degree, and from 66 under 0.05 m and 0.5 degrees.
- `apart` gives zero for an empty range, so the test also asserts `last + 96 < frames`. If that fails, raise `frames`.
- `test-physics-step` runs `--test vehicle`, which leaves `vehicle_world` out. Add it, and mend xtask's own test. Without this the 0.2 guards nothing.
- The comments give the cause and the 16-start figures.
- **NETC-60** is filed: P5, M, depends on PHYS-74, with a person's review. A led body gives way in a touch as its own mass would. It also looks at the second touch that only the client predicts. Gate: leaning under 0.2 in-house over 16 starts, and the in-house exceptions removed or their figures given.

**C. A chain thrown at a floor: changed.** At 5 m/s only, the second-worst of the 12 starts is under 0.3 and the worst under 0.5. At the other speeds all 12 stay under 0.3. The gain of 0.01 and the 0.75 m stand.
- Condition: none of the 200 starts at 5 m/s has over 0.5 left. If one has, it comes back.
- The build spec records the 200 starts, the gain of 0.0236 in a tick and the speeds from which links part by over 0.75 m. PHYS-68's text in the module spec says that this is rare and not that it never happens.

**D. Boxes thrown on rough tiles: approved.** One is spared for `Loaded` and `Thrown`, and none for `Let`. The comment says: "Of 36,000 thrown boxes 5 sink in tiles and of 36,000 in one piece 4, so in these rooms it is chance where."

**E. A heap over a corner: approved, with a check added.** The bound of 1e-4 m counts from tick 300. The test also asks under 0.1 m from tick 100, so that a broken restore over a corner is still seen. If this start is over that, it comes back.
- The comment gives the figures with the mend: 5 of 150 from tick 300, and the count from tick 100 measured again, for 60 is from before the mend.
- 1, 3 and 5 of 150 are too few to call a trend. The build spec says so.
- The cause goes into PHYS-67's scope, which takes the bodies from the backend.

**Status.** PHYS-74 may be marked `done` once these are in and "What turns it" holds, with check 5 as changed here. The owner is told that three bounds were loosened in-house, and why.

# Third ruling: tests that fail by their start

Decision Maker (`claude-opus-5-6`), 2026-12-27. Delegated, not the owner's own. I read `3f7c5b053` and ran nothing. The figures are the evidence's.

**The in-house step stays the default.** New limits are for the in-house step only. The backend keeps its own.

**F. Pieces that fly over a region's edge: approved.** 600 ticks, y under 1.8, your comment with the 200-world figures. PHYS-75 gains the stack of four that sways for up to 9 s.

**G. A heap of every shape: approved** as proposed: at most 4 awake, none moving over 3 cm in 600 more ticks. `y > -0.95` stays for all, at both times. PHYS-75 gains the figures.

**H. A body turned aside within a tick: approved.** 1 in that row, 0 in the others, for meshes and through walls. This replaces the "none" of `seams-handling-ruling.md`, A1.
- PHYS-70 recorded one such tick in 5.8 million, at mixed speeds. Now it is 8 or 9 in 1.7 million. The mend is not the cause.
- Run the same 1,728,000 on `20b75e86b`. At 2 or fewer, something since made it worse: file PHYS-78 (P5, S) to find it. At 3 or more, correct PHYS-70's text. Neither holds the switch.

**I. A standing rule: approved, changed.** A limit may be set without coming back if all of these hold:
1. At least 50 starts, or 20 times what the test sees, are measured on the final bits, mend off and on.
2. On is no worse than off, or Fisher's exact test, one-sided, gives over 0.05.
3. The limit is the tightest that fails by chance in at most 1 start in 100.
4. The fault that the test was written for is turned on, or its recorded figure cited, and the limit fails for it.
5. Test, figures, and old and new limits are listed in the build spec.

These always come back: anything through a wall or floor, bit-for-bit or restore checks, energy gained, allocations, costs and network corrections. So does the sixth test under this rule. It ends when PHYS-74 is `done`. If the solver's bits change again, the figures are measured again.

**Two gaps in `3f7c5b053`.**
- It says that links part from 90 m/s with the mend and from 150 without. I was told that both were alike. Write both counts of 200 at 90 m/s. If on is worse by rule 2, it comes back.
- Say whether `record` was run with the mend, and that the instruction count is of the final code.

**Status.** `done` once these are in and "What turns it" holds. Tell the owner of every loosened limit.
