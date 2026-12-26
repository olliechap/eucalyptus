# PHYS-68: bounces, chains and joints that gain no energy

Decision Maker (Opus 5.6), 2026-12-26, read and tested at `5a554659d` against `7fb75b99a`. A delegated ruling, not Ollie's. (M) measured here in release, (R) read.

**Approved with changes 1 to 5.** None is to the solver. No second look is needed.

| Question | Ruling |
|---|---|
| 1. The bounce | **Accepted.** What a contact gives back is worked out exactly from what it took (R), and no case of mine broke it (M) |
| 2. The joints' brake | **Accepted**: the clamp as each substep begins, nothing about the load's line, none on driven joints. The last has a cost to write down (change 5) |
| 3. Four bounds | **Accepted**, all four. See below |
| 4. The split | **Accepted** once three things that fell out are back (change 3) and one dependency is added (change 4) |
| 5. Numbers | True where checked, but one (change 2) |

**What was tried** (M). "Before" is `7fb75b99a`.

| Case | Before | Now | Backend |
|---|---|---|---|
| A bouncy cube, restitution 1, under a plate that comes down at 0.5 m/s: its fastest | 2,318 m/s | 0.48 | 141 |
| A cube that falls flat from 0.5 to 11 m, restitution 1, for a minute: the highest it comes, for its first height | 19.8 times | 0.999 | 0.97 |
| 64 cubes that hit each other in a room, one in five of 50 kg, 5 to 120 m/s: the most energy one tick gives, for the first | 0.18 | 0.0005 | 0.013 |
| Cubes and planks on a box, a flat and a rough mesh, restitution 0.5 to 1: the most energy | 3.6 times | 1.00 | 1.37 |
| Chains of eight boxes in a room, restitution 0 to 1, ball joints: the most energy | 291 times | 1.00 | 1.00 |
| Eight boxes let fall in a stack 5 cm apart, restitution 1 | still moves after 20 s | still after 3.6 s, all standing | falls over |
| A heap of 60 cubes, restitution 0.9: still after | 7.1 s | 5.9 s | 7.8 s |

- Head-on knocks at mass ratios of 1 to 10,000 are right to 0.001 m/s. A ball or box that falls 0.5 m or more comes back to at least 97% of the height that its restitution says.
- A ball between walls 0.3 to 1.5 m apart at up to 120 m/s, or between free thin plates, gets through none. Of 64 cubes on a mesh none goes through.
- A plank that slaps down about an edge that rests gains nothing, and comes to rest three times sooner than the backend's at restitution 1.
- Bouncy bodies that begin inside each other part gently.

**The bounds.**
- `limbs_gain_nothing`: one of 10,000 gains 1.02% (M). It gained nothing before because the brake took energy that was not its own to take.
- `a_spent_motor_keeps_its_joints`: 7.6 mm for 1.6, and 130 on the backend (M).
- `a_net_carries_a_load`: a like net built through the world's own calls is still after 8 s for 3, and the backend's still swings at 0.6 m/s after 15 (M).
- `nothing_goes_deeper_into_a_wall_than_it_did`: 0, 2, 1, 2 and 1 body-ticks are turned aside at the five speeds, and none goes over 1 cm deeper. Bodies past the inner face fall from 640 to 276 of 115,200 (M).

## Required before merge

1. **Test bodies that touch each other.** `tests/energy.rs` throws each body by itself, so no test there sees what was worst. Add the cube under the plate: 1 kg, half 0.2 m, restitution 1, friction 0.3, on a floor, with gravity; a kinematic plate comes down on it at 0.5 m/s and stops 1 cm into it. It stays under 1 m/s (0.48 now, 2,318 before).
2. **One wrong number.** `build/simulation/physics.md`, PHYS-68, chains: the most energy that one tick gives on the backend is 0.016, not 0.007 (0.0164, or 0.0155 with in-house detection, both at 5 m/s) (M).
3. **Three things that the split dropped.** Same file:
   - PHYS-11c's own rule: the default does not change while the in-house city step is slower than the backend's on the same machine, unless a person accepts the number. The new text names one and two cores only. Put the rule back.
   - PHYS-10c's text leaves to PHYS-11 one speed limit for all bodies (500 m/s for those on joints, the backend's 400) and how the brake and the friction of limits look. No scope has them. Give them to PHYS-11c.
   - "Where a document names PHYS-11 for a test, a number or the default backend, it means PHYS-11c" is no longer true. Say: tests that differ are PHYS-71's, or whose the table says; overlaps and tiles PHYS-69's; the default and its numbers PHYS-11c's. PHYS-11a's numbers say of the body-tick that goes 2 cm deeper that it "is PHYS-11c's": it is PHYS-70's.
4. **Dependencies.** PHYS-68 depends on PHYS-11a too: the bounces and chains are its findings, and bodies at 120 m/s stay in the room by its sweeps. Change both tables, and add "Provisional on: PHYS-11a, PHYS-11b" to **Built**. The others are right.
5. **Text that is stale or missing.**
   - `modules/simulation/physics.md`, the solver's steps: "then one restitution pass" is now the backend's alone. In-house, what bounces does so at the end of each substep.
   - `build/simulation/physics.md`, PHYS-10c, "A load brakes the turning": "but about its own line, and where a drive turns it" can be read the wrong way round. Say "except about its own line, and not at all on a joint with a drive about any of its turning ways".
   - PHYS-68, **Limits**: add the five below.

## Limits accepted, for the docs (M)

- *A drive of any strength switches the brake off.* A hanging bridge of 16 planks of 25 kg under 500 kg is still without drives. With a damper of 0.001 to 100 Nms on its hinges it trembles at 0.34 to 0.50 m/s and creeps 2 to 5 mm in 5 s. The backend's trembles at 0.62 to 0.68 and creeps 38 to 45 mm.
- *Heavy on light goes deeper than before.* A bouncy cube of 1 kg under one of 100 kg is pushed up to 85 mm into the floor for 35 before, and 21 for 5 at restitution 0.5. The backend's go 116 and 97 mm.
- *A box that lands a little askew*, by 0.03 to 0.1 rad with friction 0.3, comes back to about half the height that its restitution says, or 0.7 at restitution 1. The backend's comes to 0.7 to 0.96. Without friction and with restitution 1 it keeps all its energy, so nothing is lost by mistake.
- *Newton's cradle* works with gaps of 2 cm. With 1 mm or none the last ball leaves with 4.6 or 4.5 m/s of 5 and the first comes back at 1.2 (3.0 and 1.6 before). The backend is exact at 1 mm and worse at none.
- *Friction does not count the bounce's own push.* A ball at 20 m/s along and 5 down, friction 0.2, restitution 1, keeps 19.0 m/s along where Coulomb says 18.0. It was so before, and the backend does the same.

## Optional

- `boxes_on_a_d6_gain_nothing` shares the bound of 1.015 and needs none of it: it is at 1.0000001. Keep 1.01 there.
- `nothing_goes_deeper_into_a_wall_than_it_did` could still want one body-tick turned aside at each speed on the backend's step, where there are 2 to 14.
- PHYS-69 has whether a limit's spring counts its arm, which has nothing to do with ground. It fits PHYS-71 as well. It must be decided before the switch.

## Notes

- The energy tables for cubes, balls, planks and chains come out as written but for change 2. The random joints come out alike by my own draw of 10,000: ball joints 0, and 14 on the backend; with limits 1 and 0; D6 0 and 406; with two free turns 7, up to 23 times.
- `bench_city_step`, one core: 19.0 and 18.6 ms now, 20.4 before. No cost to see.
- With `EUC_PHYSICS_STEP=in-house`, `unreached`, `joints`, `ragdoll`, `ragdoll_drive`, `cloth`, `physics`, `step` and `solve_alloc` pass. `detection`, `beside` and `seams` fail only where PHYS-10b's table says so. `d6`, `joints_random` and `energy` pass.
- Of the five tests that differed on in-house detection (PHYS-09c), the three that are not in PHYS-10b's table pass now, so nothing is lost there.
- Not run: `xtask ci`, clippy, `check-plan`, debug builds, the tests inside `src/` (`a_net_carries_a_load` was judged by a like net), any of `euc_vehicles`, `destruction_bulk`, `regions`, `replay` and `determinism`, worlds of several regions, and more than one worker outside the bench. The claim that all vehicle tests fail only where the table says so was not checked.
