# PHYS-77: what hangs between two banks lies still under a load

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `204225c1b`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores that was busy with other work; (E) from the evidence handed in; (R) read.

**Approved with changes.** Both causes are real and the deck lies still. But the first mend goes too far: a spring that a game makes with a push each tick gains energy without end once its body is on a joint. Change 1 takes that away and keeps the deck as still. PHYS-77 may be `done` when changes 1 to 5 are in and "What closes it" holds. No further ruling is needed then.

| Question | Ruling |
|---|---|
| 1. Every steady push on a body on joints is a force | **Refused as built. Change 1** |
| 2. The margin of 0.01 mm and 0.00001 radians | **Approved. For angles it must not grow far out: change 2** |
| 3. Restores over a region's edge | **Accepted. The text says too little: change 3** |
| 4. A stiff box on a deck with no slack | **Accepted as a known limit. The package may close with it** |
| 5. The texts | **Changes 3 and 4** |

## 1. Pushes on bodies on joints

**The fault.** A push at once moves its body for the whole tick. The same push spread over six substeps moves it by 5/12 of a tick less. A spring that a game works out each tick from where the body is then acts late, and what acts late drives a swing. The backend, and the in-house step before this, do not have it.

A body of 10 kg with 0.1 kg on a ball joint, no gravity, begun at 1 m/s, with a game's spring by `apply_impulse` (M). How far it goes in the first second and in the tenth:

| Spring | Its damping | Before | As built | With change 1 |
|---|---|---|---|---|
| 1 Hz | none | 0.16, 0.16 m | 0.18, **0.59** | 0.16, 0.17 |
| 2 Hz | none | 0.08, 0.08 | 0.13, **15** | 0.08, 0.09 |
| 3 Hz | 5% | 0.05, 0.00 | 0.07, **0.52** | 0.05, 0.00 |
| 5 Hz | 5% | 0.03, 0.00 | 0.10, **19** | 0.03, 0.00 |
| 8 Hz | 10% | 0.02, 0.00 | 0.02, **9.7** | not looked at; 0.00 with 5% |

The same body without the joint stays at the first column. A spring that carries its body and a load up against their weight, at 2 Hz with 2% of damping, goes from 6 mm to 29 m in 30 s as built, and dies away before and with change 1 (M). Springs damped by 30% or more are well either way (M). So most games would not see it, and the one that did could not explain it: its spring breaks when something is hung on it. Joints that gain no energy are a reason why this step is the default.

**What was asked about** (M, a body of 5 kg that a chain of five hangs on):
- *Its velocity set every tick*: it goes 9.941 m in 5 s for 9.946 before. Held still by a velocity of zero it sinks 2.43 m for 2.10. Both sink, for the chain's weight is let go anew each tick; the guide need not say more.
- *A thruster*: 38.0 m for 38.1. *One that stops*: nothing is left over and nothing is lost.
- *A push that only turns* is never a knock as built, not even the first, since `is_blow` looks at the straight part alone. The text says otherwise. With change 1 it stays a knock.
- *Ragdoll drives* are motors of the joints and are not touched (R).

**What was tried** (M).
- *Only where the body hardly moves* (under a tenth of the push). The deck lies as still. But springs without damping still grow, and one with 2% under four times its weight goes from 1 to 5 cm. At a twentieth the bridge fails. Refused.
- *Only what the game has pushed on average over the last second.* The rest is a knock. **Taken.** A lasting push is a force after about a second, and what changes from tick to tick acts at once, so a spring stays a spring. It also works on a bridge that itself moves.

The 192 runs with change 1 and 2: the deck's median at most 0.28 mm and its most 1.6 mm, the car's creep at most 3.3 mm (M). As built, run again here: 0.17, 2.3 and 3.9, as the evidence says.

## 2. The margin

- *It is needed.* Without it the deck with 30 cm of slack sways by 28 mm (M).
- *It costs nothing that can be seen* (M). A rope of 100 links ends 0.04 mm lower. A beam of 20 boxes on fixed joints, 10 m long, droops by 1 mm for 0.03. All sleep within 32 ticks as before, and nothing drifts.
- *Far out* it grows with the distance, which is right for places. For angles it is not: how a body lies is rounded alike everywhere. The beam droops by 2.8 mm at 1 km and at 4 km, and by 1 mm there too when angles keep the margin that they have at the origin. The deck at 1 km lies still with that as well.

## 3. Restores

Accepted. 200 heaps of `a_heap_in_a_region_goes_back_bit_for_bit`, with the region's edge moved on by a millimetre each time (M; no game pushes there, so it is the margin alone):

| | Before | Now |
|---|---|---|
| Differ when gone back to at once | 4 | 28 |
| Differ when gone back to a second later | 95 | 147 |
| The most | 0.9 µm | 1.9 µm |
| Over the test's bound of 0.1 mm | 0 | 0 |

So it happens more often, and that is not chance. The evidence's 52 for 42 is another set of heaps, and by itself could be chance. My reading is that a joint used to pull such a difference away and now leaves it when it is inside the margin; a smaller margin of 3 µm gave as many. I accept it because it is a fiftieth of the bound at the most, needs a body that crosses an edge, and is taken away by PHYS-67. No bound is moved. The test's own heap goes back as before, and so does the one on a corner.

## 4. The known limit

A box of 1,350 kg on twelve planks with no slack still goes up and down: by 8 mm in the start tried here (M), 9 to 25 in the evidence's. At 5 mm of slack and more it lies still (M). The gate is about the car, and it is met with no slack too. A deck with none at all is a thing that games can avoid and the guide names it. The package closes with it. Nothing is filed: it needs a solver in more digits, and no game has asked.

## Required

### 1. Only the lasting part of a push is a force

- **`Known`** in `src/world/step.rs` gets `steady: Vec3`: what the game has added to the body's velocity on average, per second, over about the last second. It is zero wherever `kicked` is set to zero.
- **Where the kicks are made**, with `linear` and `size` as they are there:

```rust
/// How long a push has to go on before it works through the tick, in seconds, about.
const LASTS: f32 = 1.0;

let of = known.steady.dot(linear) * dt;
// Up to twice, or a push that shrinks a little would count as all of it, and a spring that carries a weight would be driven.
let lasting = if size > 0.0 { (of / size).clamp(0.0, 2.0) } else { 0.0 };
// Kept for the next tick:
let steady = known.steady + (linear * (1.0 / dt) - known.steady) * (dt / (LASTS + dt));
```

  `Kick` carries `lasting`. A tick of no length leaves `steady` as it was.
- **`spread`** in `rest.rs`: a body that the ground holds is treated as today, all of it. Any other body on joints has `lasting` times its kick, straight and turning, taken out of its velocity and given as `push` and `spin`. `is_drawn` says only that joints hold it, whether or not it is a blow.
- **Snapshots**: `steady` is kept and restored beside `kicked`, and the number of what the step keeps goes from 1 to 2. `by_hand.rs` and the text on `MPSN` in the build spec follow.
- **Comments**: the head of `rest.rs`, `Kicked::is_drawn` and `spread` say what is now so.

**Tests**, in `tests/joints.rs`:
1. `a_games_spring_gains_nothing_on_a_joint`: the body, load and start of the table above. With no damping at 1, 2, 3, 5 and 8 Hz the most in the tenth second is under 1.25 times the most in the first (found: 1.12 at the most). With 5% it is under a tenth.
2. The same spring that carries 10 kg and a load of 10 kg against gravity, at 1, 2 and 4 Hz with 2%: after 30 s under a tenth of the first second's (found: 0.03).
3. A plank that is pushed every tick goes on bit for bit after a restore to the middle of it.

`a_steady_push_on_what_hangs_is_no_knock` stays as it is (found: 0.6 mm for its 1).

### 2. Angles keep their margin

In `Row::take`, `near` for the ways 3 to 5 is `NEAR`, and for 0 to 2 it is as now. The comment says that only places are rounded by more far out.

### 3. The build spec, PHYS-77

- "Built" says what change 1 does. "A push of over twice the last one's speed is still a knock" goes.
- The tables have the figures of the final code.
- "or by what the numbers round where the body is" is about places only.
- "A restore over a region's edge" gives the table above beside its own figures, says that it is **more often than before**, and names the cause as likely and not proven.
- This file is named.

### 4. The other texts

- *`docs/guide/bodies.md`*: "A push that you give every tick to something on joints, as wheels, wind or a thruster do, works evenly through the tick once it has gone on for about a second. One that comes suddenly, or changes from tick to tick, acts at once."
- *The module spec* and *`progress.md`*: "a push that lasts", for "a push that comes every tick" and "what a game pushes every tick". `progress.md` also says that a body-state snapshot from before this commit is refused.
- The rest of the texts is true and plain. The advice of a centimetre of slack in 12 m stands.

### 5. Measured again, on the final code

The 192 runs; the 240 arms and 240 tables; the city on one core by instructions; `solve_alloc`; the time to take and restore 64 bodies.

## Gates

| Gate | As built | With the changes |
|---|---|---|
| The deck: 4 mm in the median, 10 at the most | Met (M) | Met (M) |
| The car: 10 mm | Met (M) | Met (M) |
| Arms and tables sleep as often as before | Met, 113 and 133 for 113 and 125 (E) | `what_carries_a_load_on_joints_sleeps` passes (M); to be counted |
| Heaps sleep as often | `a_heap_of_ragdolls_sleeps` passes (M) | The same (M) |
| The city: 2% | Met, +0.2% (E) | To be counted |

## What closes it

1. Changes 1 to 5.
2. All gates above on the final code, and restoring 64 bodies takes no more than 5% longer.
3. `cargo test -p euc_physics -p euc_vehicles` on both steps, and `xtask ci --affected`.

Then PHYS-77 is `done` by this ruling. Until then it stays in `review`. If a gate fails, only that comes back.

## Not run

Debug builds, clippy, `xtask ci`, the backend's step, instruction counts, allocations, ARM and WebAssembly. The changes were tried in a copy outside the repository that is gone. There `steady` was kept as a velocity a tick and not in snapshots, which is the same for ticks of one length. With changes 1 and 2 all of `joints` and `ground` and the three tests of `joint_record` that are not ignored passed. `replay` passed with change 1 alone.

# Addendum: the form of change 1

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `a094e0f58`. A delegated ruling, not the owner's own.

**Approved: the average is taken out whole, and not as a share.** It replaces the form in change 1. My form was wrong for a spring that carries a weight: a share with ends to it is not even from tick to tick, and holds the swing up. In the new form what is a force depends on the past pushes alone and adds up like them, so that it can be worked out as well as tried. Change 2 is in as asked. Changes 3 to 5 and "What closes it" stand, with the points below.

**Springs, worked out** (six substeps at 60 Hz, a body alone, the push by where it is and how fast it goes). Up to 8 Hz:

| Damping | The most that a swing grows |
|---|---|
| none | 0.3% a second, at about 0.4 Hz; from about 1.2 Hz on it shrinks |
| 0.5% and more | never |

A knock each tick keeps a spring without damping as it is. The same holds with three substeps at 128 Hz. Near 12 Hz, where a knock each tick is about to fail too, one with 50% fails a little sooner. That is accepted. The two spring tests give the figures handed in (M).

**What was asked about** (M; "before" is a knock each tick, as before this package):

| | Before | My form | The new one |
|---|---|---|---|
| A thruster stops at 36 m/s: how far it goes in the next second | 35.637 m | 35.638 | 35.638 |
| It falls to a ten-thousandth instead | 35.638 | 35.639 | 35.588 |
| It turns round instead | 29.596 | 29.600 | 29.576 |
| A box on a joint, pressed to the floor by 2 m/s a tick, then torn up as hard for two ticks: how high it is | 93 mm | 93 | 119 |
| The same box pressed on, then hardly at all, or hardly and aside | 0.4 mm | 0.4 | 0.4 |
| A plank pressed by 2 m/s a tick, then let go: how far it swings in the next second | 30 mm | 30 | 30 |
| Pressed on by a ten-thousandth | 30 | 30 | 12 |
| Pushed up as hard for good | 465 | 471 | 465 |
| A chain's head held still by a velocity of zero: how far it sinks in 10 s | 4.21 m | 4.82 | 4.82 |
| Sent to and fro by its velocity, turned round each second: the same | 3.66 | 4.55 | 5.02 |
| Drawn to a place and back by its velocity: how far it is off at the end | 13 mm | 18 | 19 |
| A door turned by its velocity, then the other way, after 2 s more | 0.393 rad | 0.393 | 0.400 |
| A sled drawn at 2 m/s by its velocity, pressed down by 1 m/s a tick until it is let go: how high it hops | 0 | 0 | 6.8 mm |
| How far behind it is a second and more later | 0 | 5 mm | 97 mm |

- *A push that stops* leaves nothing. With no push at all in a tick nothing is taken out.
- *One that stops while the game still pushes otherwise* is let go over about a second: in each tick the body is knocked back by what is left of the average and brought up to speed again. It ends each tick at the right speed. It is a little behind, and what is pressed to the ground may hop. The hop is about 7 mm for each m/s that a tick was pushed by, so 1 mm for a push as strong as gravity. Accepted: it is small, is over in a second and gains nothing.
- *A sudden push the other way* goes farther by the same measure, once. Accepted.
- *A push that turns* now has an average of its own, which is right.
- Limits on how much of the average is taken, at 2, 4 and 10 times the push, were tried. At 2 and 4 the loaded spring of 4 Hz lasts again, and at 10 the sled still hops by 5 mm. None is taken.

**The bridge**: 192 runs again, the deck 1.4 mm at the most and the car's creep 4.5 (M). As handed in.

## What is still to do

1. Changes 3 to 5. The build spec describes this form and not mine, says why, and gives the sled's hop and the spring without damping as what is known.
2. Of the tests: the bounds stay. The one for the load may stay at a tenth. Add `a_push_that_ends_leaves_little`: the sled above hops by less than 10 mm in the second after it is let go, and by less than 2 mm from a second after on (found: 6.8 and 0.7).
3. The time to take and restore 64 bodies is measured with the 24 bytes, not the 12 I allowed for. The bound of 5% stands.

**Not run**: what the first part names, and `replay`, `snapshots`, `solve_alloc` and the rest of the suites on this commit, which the release run covers.
