# PHYS-11c: the way to the in-house step as the default

Decision Maker (`claude-opus-5-6`), 2026-12-26, read and run on `3c08ace48`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud Xeon of four cores; (E) from the evidence handed in; (R) read.

**PHYS-11c is split.** What makes the in-house step a choice for a game is finished now, as PHYS-11c. The default turns in a package of its own, PHYS-74, after PHYS-72. It does not turn on today's numbers for one core.

| Question | Ruling |
|---|---|
| 1. The city on two cores | **Accepted** |
| 1. The city on one core | **Refused at twice the backend's time.** PHYS-72 goes first, with a bar of 1.5 times. PHYS-67 comes after the switch |
| 2. Resimulation | **Met.** Both are under the goal of 0.8 ms, so there is nothing to accept |
| 2. Restores | **Accepted for the switch**, with ceilings. The row of 0.1 ms stays, is missed, and is PHYS-67's |
| 3. One speed limit | **400 m/s and 1,000 rad/s**, for every dynamic body on the in-house step |
| 4. Vehicles: handling, the cart's landings, the SUV's shift | **Approved on traces; not driven by a person** |
| 4. Lifts that crush | **Accepted as a limit** |
| 4. Loaded arms and tables | **Do not hold the switch**, for the backend's are far worse. They are a fault, not a look: PHYS-75 |
| 4. The brake, and the friction of limits | **Open.** Numbers and drawn frames, in PHYS-74 |
| 5. `MPSN` version 3 | Three changes, in PHYS-11c |

## 1. The city's step

Times the backend's, by turns on one machine (M):

| | One core | Two cores | Four cores |
|---|---|---|---|
| City with ragdolls | 1.9 to 2.0 (17.7 ms for 8.7) | 1.1 to 1.2 | 0.7 |
| City without | 1.5 to 1.6 | 1.0 | 0.7 |
| Heap of 1,000 | 1.9 | 1.35 | 1.0 |
| Heap of 4,000 | 1.3 | 0.9 | 0.8 |

- *Two cores* are close enough for what the step gives: contacts that go on bit for bit after a restore, no body behind a wall in `thrown_about`, and far fewer joints that gain energy.
- *One core* is what a server with several worlds pays for each, and a game whose other cores are busy. Twice is too much for a default. A game that has cores to spare may choose the step before then.
- *PHYS-67 would win little here.* A profile of the city on one core (M): solving 40%, contacts found 32%, the step's own code 14%, the backend's own functions under 4%, and parry outside the sweeps 4%, most of it bounds and the tree. So it is no part of PHYS-72 and does not go before it. It is for restores.

**PHYS-72's gates change.** The backend's own time on one core stays as the goal. To close it, by turns on one machine, medians of three runs:
- one core: at most 1.5 times the backend in `bench_city_step`, with ragdolls and without, and in both heaps;
- two cores: at most 1.2 times in all four. `bench_city_step` and `bench_heap_step` get a row with one worker, which they lack;
- four cores: no row slower than now by over 5%;
- no change of bits without the tests of the spread, as it says already.

If it misses after joints, closest points and contacts have each been worked on, it comes back here with a profile. It is not to be stretched.

## 2. Going back in time

- *Resimulation*: 0.060 and 0.62 ms (E). `prediction` and `vehicle` pass on both steps (M).
- *Restores.* Netcode restores the bodies that a client predicts, not the world (R). Of 2,000 stacked boxes (M), taken and restored:

  | | 16 | 64 | 256 | 2,000 |
  |---|---|---|---|---|
  | In-house, ms | 0.007 | 0.025 | 0.10 | 1.1 |
  | The same on the corner of four regions | 0.026 | 0.13 | 0.64 | 4.5 |
  | Backend, on the corner | 0.004 | 0.016 | 0.06 | 0.66 |

  It costs by what is restored, and a client's few bodies are cheap. The backend is quicker because it restores no contacts, and then goes on differently.
- *Ceilings at the switch*, on this kind of machine: 0.35 ms apart, 1.2 in contact, 5.0 over the corner, and **0.2 ms for 64 bodies in contact over the corner**, which is a new row of `bench_snapshot_restore_in_contact`.
- *PHYS-67* gets two gates more: 0.4 ms in contact and 1.5 over the corner, for 2,000. No text may call the 0.1 ms row met.
- *The reference machine.* The run stays with VER-20 and no longer holds the switch. This replaces that part of `reviews/phys10e-ruling.md`, 9.

## 3. One speed limit

400 m/s is what every game has today, so none changes by it. The backend also stops turning at 45 degrees a tick, 47 rad/s at 60 Hz (R, M). That is too little for a small ball that rolls, and is not copied. The in-house step has no limit for a loose body: one at 900 m/s and 1,000 rad/s keeps both (M).

- *Where.* One pair of constants in `src/solve`, in place of `WILD` and `WHIRL`, for all dynamic bodies.
- *Loose bodies*: in each substep, after the solver and before the body is moved, a speed over the limit is scaled down to it. Its direction stays.
- *Bodies on joints*: the guard stays as it is, at the new numbers.
- *What began faster is slowed*, in its first step, as on the backend. Those that joints tie together are all scaled by one factor, straight speeds and turning alike, so that no joint is torn. `set_velocity` refuses nothing new, and its doc says this.
- *Not touched*: kinematic bodies, projectiles, and the backend's own caps.

**Tests**, in `tests/step.rs` or `joints_random.rs`:
1. No dynamic body is over either limit by more than 0.1% after any step: loose, on a joint, a ragdoll, under an engine's force, struck, with regions and without.
2. A body at 900 m/s goes on at 400 the same way. Five links thrown at 600 fly on at 400, their joints never over 2 mm apart.
3. Under the limits no bit changes: the golden hashes stand.
4. At 400 m/s, `tests/sweep.rs`'s thin sheets and `thrown_about` have no body whose middle ends behind.
5. `a_blow_does_not_fling_limbs` holds with its bounds as they are.

## 4. The feel

`reviews/physics-vehicles-ruling-2.md` lets a Decision Maker approve handling on traces, so no person is needed. It is recorded as "approved on traces; not driven by a person".

**Approved now:**
- *Six wheeled vehicles, both tyre models, four grounds* (M). All 1,532 measures were recorded on both steps. The same five miss on both, all pinned already, and none is new. 31 differ by over 1% of their bound, 6 by over 5%. The largest is the hatchback's, which settles 0.93 s after a bump for 0.70, under a bound of 1.5. With grip, speed and steering a little off 14 miss for the backend's 15, and none that holds there.
- *Two wheels and boats*: `lean` and `hull` pass (M).
- *The cart's landings and the SUV's shift.* What a client predicts for a second from a rounded state drifts 59 mm at the most in-house and 71 on the backend, and 0.73 and 0.75 degrees (M, `a_second_from_a_rounded_chassis_hardly_drifts`). The rarer cases of `reviews/phys71-ruling.md` are as large on both steps, and the server's next state ends them.
- *Ragdolls on slopes* (M): at rest up to 20 degrees and sliding from 25 on both steps, within 10% of each other from 28 on.
- *Lifts that crush.* No solver holds what has no room. The guide gets a line: a lift stops, or the body is taken away.

**Loaded arms and tables** (M), 240 of each, moved in half a second by those that are awake after 15 s:

| | Asleep | Half of the rest move | The most |
|---|---|---|---|
| Arms, in-house | 114 | 132 mm | 303 mm |
| Arms, backend | 14 | 1,390 | 2,710 |
| Tables, in-house | 119 | 11 | 23 |
| Tables, backend | 26 | 66 | 341 |

This is no trembling: it can be seen, and earlier rulings called it too little. In-house all tables sleep under loads of 150 kg, for 25 on the backend. Arms fail at any load, of one link's mass too. The switch makes both better, so it need not wait. The module spec's limits give these numbers.

**What is still to be shown**, in PHYS-74, by an ignored `record` in a test file, as `handling` has. It writes tables and drawn frames, both steps side by side, from plain poses; no renderer is needed. A Decision Maker reads them.
1. *The brake.* A door, a chain of five links, a weight on an arm and a ragdoll held by one hand, let swing: the time to half the swing is within 20% of the same equation in small steps, or no farther from it than the backend's.
2. *The friction of limits.* A limp ragdoll over a ledge, held by a hand, by a foot, and on slopes of 10 to 30 degrees: after 5 s no limb is over 0.25 rad from where it lies without that friction. Any that is, is shown.
3. *Frames*: 12 of each, 0.25 s apart, from the side.

## 5. `MPSN` version 3

Frozen as PHYS-11c merges, for from then a game can write it.
1. **What the step keeps gets a number and a length** before it: a `u16` and a `u32`. It is the solver's own memory, and PHYS-67 and PHYS-72 will change it. Another number is refused with `SnapshotMismatch`, never guessed at. The bodies, joints and what hung before it are fixed for good. Then the backend's handles in it (`is_inner`) may stay until PHYS-67, which raises the number.
2. **`layout`** takes `substeps_in_tick` on the in-house step. It takes `physics.substeps` now, which that step does not read.
3. **A test by hand**, as version 1 has: a contact, a joint, what hung, with regions and without, byte for byte. It fails on a changed field if the number is not raised. Also tests of another number and of a wrong length.

Versions 1 and 2 stay as they are to the byte. The comment that version 3 may change goes.

## 6. The packages

**PHYS-11c, "A game may choose the in-house step"**, P4, M:
- `physics.backend: engine` is live and read by `PhysicsWorldDesc::from_settings`. `rapier` stays the default. The help says what one core costs, and that `physics.substeps` is the backend's only;
- sections 3 and 5 above, and the new bench rows of sections 1 and 2;
- the five tests that assert the backend's defaults or bytes name the backend's step themselves;
- *the gate*: `xtask ci` runs the suites of `euc_physics` and `euc_vehicles`, `prediction` and `vehicle` on the in-house step too, when a change can reach them, and `beside` in release. A choice that games have is not left to runs by hand;
- a client and a server on different steps: a test says what happens. If nothing refuses it, file it for netcode; it does not hold this package.

**PHYS-74, "The in-house step as the default"**, P5, S, depends on PHYS-11c and PHYS-72:
- section 4's evidence, ruled on; the ceilings of section 2, measured again after PHYS-72;
- handling recorded again: no new miss;
- the default turns, the goldens that change are listed with their reason, and a game can still choose `rapier`. When that goes is not decided here.

**PHYS-75, "Loaded arms and tables come to rest"**, P5, M, depends on PHYS-11c. Of the 240 of each above at least 216 sleep within 15 s, and none that is awake moves over 1 mm in half a second. It starts with why an arm at its limit goes on for ever. It does not hold PHYS-74.

PHYS-12c and PHYS-67 need the step and not the default, so they go on depending on PHYS-11c. PHYS-67 starts after PHYS-74.

## Order

1. PHYS-11c, and the build spec with these packages.
2. PHYS-72.
3. PHYS-74's evidence, which can be made beside PHYS-72, and then the switch.
4. PHYS-75, at any time after PHYS-11c.
5. PHYS-67.

PHYS-11c gets a review of its own before it merges. It may not be marked `done` before the packages it depends on are.

## Not run

`xtask ci`, clippy, debug builds, ARM, WebAssembly, the reference machine and whole suites, whose results I take from the evidence. Run here on the in-house step: 12 suites of `euc_vehicles`, `handling` among them, five of `euc_physics`, `prediction`, and `vehicle` of `euc_gameplay_net`. The city on two cores was run both held to two cores and with one worker. Arms, tables, slopes, speeds and restores by count were measured in a crate outside the repository that is gone. Nobody has looked at pictures.
