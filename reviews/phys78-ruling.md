# PHYS-78: what rolls and what rocks is braked

Decision Maker (`claude-opus-5-6`), 2026-12-28, on `68bd4f0cf`. A delegated ruling, not the owner's own. Measured in release, in copies of this commit and of the one before it; "off" and "on" are one program with both brakes switched. What was handed in and not measured again is marked (E).

**Approved with changes. Both brakes were tried hard and no fault was found in them.** One small thing is to be built, a setting for rolling. The rest is text. The missed height gate is accepted. No further ruling is needed.

## 1. Rolling needs a setting

0.01 stays as the default: it is plausible, it works, and the heaps need it. But a game could not turn it off, which leaves pool, pinball and marbles stuck at it.
- Now: `physics.rolling_resistance`, for a world, 0 to 0.1.
- A value by material is PHYS-81, and does not hold this up.
- The brake on rocking stays a constant. It is there for stability, and is no property of a surface.

## 2. The brake on rocking is sound

It is an equal and opposite pair on the two bodies and never more than stops their turn against each other, so it adds no energy.

| Scene | Off | On |
|---|---|---|
| Dominoes of 0.048, 1 and 3 m at three gaps, 30 each | as many fall | the last up to 5% later, some 2% sooner |
| Crates 1 mm to 10 cm over an edge, or pushed over it; leaning planks of 20 to 80° | | identical |
| Four on a platform that shakes and tilts, 40 runs | 8 fall | none |
| Rocking stack, the last asleep | 5.5 s | 2.9 s |
| The same, light under heavy, and masses mixed 1 to 800 | | no worse; the mixed one has some awake at 30 s |
| Small stacks on a slab, two meshes and tiles, 100 each | none awake | none awake |
| Rocking stack at 20, 30, 60 and 128 Hz | 5.1 to 6.0 s | 2.7 to 3.0 s |
| Thrown boxes, how far | 6.11 m | 6.10 m |
| Boxes that collide in zero gravity | | identical |
| 2,500 mixed bodies on 0 and 3 workers | | the same bits |

Both brakes are needed: of 150 other heaps of every shape 15 have some awake without, 3 with the one on rolling and none with both.

**The price: things are harder to knock over.** The spin that topples them:

| Body | Off | On | More |
|---|---|---|---|
| Slab 2 × 0.4 m | 0.538 rad/s | 0.609 | 13% |
| Cabinet 1.8 × 0.6 m | 0.905 | 1.019 | 13% |
| Monolith 6 × 1 m | 0.260 | 0.292 | 12% |
| Crate 1 m | 2.494 | 2.634 | 6% |
| Domino 48 mm | 2.870 | 3.085 | 7% |

A steady push at the top must be no harder on large things, and 27% harder on the domino. That is acceptable, and a game is to be told.

## 3. The height gate

A stack of four left standing is no fault. The backend's falls because its bricks sink into each other. In 400 other worlds 2 were awake past 5 s, the last at 5.45 s, for 82 without the brakes.

## 4. The changed limits

- `what_carries_a_load_on_joints_sleeps`, 2 mm for 1: accepted. Of 2,400 tables 15 are awake, up to 1.81 mm, for 23 and 1.44 without. It is not to be raised again without a cause.
- `events_across_a_seam_are_those_of_one_region`: accepted. Of 200 speeds 9 differ, for 7 without.
- `round_bodies_roll`: accepted for the cylinder on a mesh, where 68 of 200 speeds veer, for 64 without. The 5 mm on tiles were not checked again (E).
- `round_bodies_roll_on_each_other`, 3% for 2, and the golden bits: accepted.

## 5. The cost gate is met

By turns with the commit before, four rounds, one core: the city 4.7% and 6.7% faster, the heap of 1,000 3.3% faster. The heap of 4,000 read 9.0% slower, where the backend's code, which did not change, read 6.3% slower. Counted in instructions it takes 1.5% less (27.99 and 27.59 thousand million over 150 steps), and off and on in one program take the same time, so it is how the program is laid out.

## 6. The texts, all changed

How far a ball rolls, what tipping costs, "nearly always" within 5 s, no claim on what hard balls do or that real stacks rest so soon, the figures of the final code, and what a ball does on a slope.

## What closes it

- The changes are in, and the settings check passes with the new key.
- The debug suites of `euc_physics` and `euc_vehicles` pass, on the backend's step too, and those of `euc_netcode` and `euc_gameplay_net`.
- `cargo run -p xtask -- ci --affected` passes on the final commit, after fetching main.
- PHYS-75 is `done`.
