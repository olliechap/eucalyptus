# PHYS-75: loaded arms and tables come to rest

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `503af3ae9`. A delegated ruling, not the owner's own. (M) measured here, in release, on a machine that was busy with other work; (E) from the evidence handed in; (R) read.

**Approved with changes. As it stands it must not be merged.** The idea is right and does what it says. But two faults came with it, and the suites see neither:
1. Joints come off altogether when they were not made in the order of their bodies.
2. Rings of joints with limits gain energy without end.

Both have a small mend, tried here. PHYS-75 may be `done` when changes 1 to 5 are in and "What closes it" holds. No further ruling is needed then.

| Question | Ruling |
|---|---|
| 1. A pressed stop as a lock | **Approved for trees. Refused for loops: change 2.** Change 1 is for the webs |
| 2. More passes under a load, and 15% | **Approved. By how fast the two go against each other: change 3** |
| 3. Tables with up to 30 times their weight | **Accepted. The package may close with it** |
| 4. PHYS-78 | **Approved as filed** |
| 5. Heaps of ragdolls, 7 for 4 | **Chance** |

## 1. The form

**Fault 1: webs are cut in two.** `begin` finds what hangs together with `heads`. `of` then reads `heads[b]` as if it were the lowest body. It is that only if the way there has been shortened, and nothing makes sure of it. If not, one chain becomes two webs. The second has links but no rows and no bodies, so its joints push nothing.

A chain of 12 links from a post, 10 starts, 3 s (M). How far its links part:

| The joints were made | Before | As built | With change 1 |
|---|---|---|---|
| From the post on | 11 mm | 11 mm | 11 mm |
| From the far end | 11 mm | **1,318 m** | 11 mm |
| In a mixed order | 11 mm | **1,428 m** | 11 mm |

A game makes joints in any order it likes, so this would be met soon.

**Fault 2: loops.** 600 worlds of each kind: 4 to 10 limbs with limits of up to 0.05, 0.3 or 1 rad, spun in space for 4 s (M). Nothing there can add energy.

| | Before | As built | With change 2 |
|---|---|---|---|
| Trees: over 1.5% more than they began with | 0 | 0 | 0 |
| Trees: rise by over 1% in a tick | 236 | 4 | 4 |
| Two joints between each two: over 1.5% more | 5, up to 31 times | 0 | 0 |
| Rings: over 1.5% more | 0 | **42, up to 48,674 times** | 0 |
| Rings: how far joints part | 3 mm | **19 m** | 3 mm |

I did not look for the cause. A stop in a ring often holds a way that the rest of the ring holds too, so what is solved exactly there may be next to nothing. To take in only the stops outside the ring is not enough: 13 of 600 still gain, up to 1,475 times (M).

**What it does well** (M).
- *Trees and two joints between two bodies* are better than before in every row above.
- *A stop hit hard.* Eight links flung at their stops at 50 rad/s go 0.005 rad past the first for 0.09, and half a second later they are still, where they had 9% of their energy before. At 300 rad/s they go 1.6 rad past it for 2.1. That is past what a game does.
- *Rounds.* A web that lets go of stops has four rounds. All four were used in 275 passes of 11 million with change 2, and in 18 a stop still pulled at the end. The next pass lets it go. No change is needed.
- *A stop whose way the locks have shut* (R): `LEFT` keeps what is left of it from being nothing. The trees have such stops, and the joints part by no more than before.

**What change 2 leaves.** Where anything in an island is in a loop, all stops there are solved as before this package. A loaded arm that touches such a thing may still tremble. That is accepted, and the text says so.

## 2. More passes

Approved, with 3 times, 12 passes and 0.5 m/s. 15% more for a pile of ragdolls under 1,350 kg is little for a thing that is rare. The plain pile and the city do not pay (E).

But 0.5 m/s is taken against the world. The 40 first tables on a floor that goes at 2 m/s, as on a lorry or a ferry (M):

| | Under 1 mm in half a second | The most |
|---|---|---|
| Floor at rest | 40 | 0.9 mm |
| At 2 m/s, before | 18 | 11 |
| At 2 m/s, as built | 19 | 13 |
| At 2 m/s, by how fast the two go against each other | 35 | 1.1 |

## 3. The known limit

Accepted. It is over ten times a table's own weight, it moves by 3 mm, and it is better than before and than the backend. The guide names it and says what to do. The gate is about up to ten times, and it is met.

## 4. PHYS-78

Approved as filed. The two heaps have no joints, so they do not belong here. It holds nothing up.

## 5. Heaps of ragdolls

Chance. 7 of 192 against 4 gives 0.27 by Fisher's exact test, one-sided, where the standing rule asks for over 0.05. And 7 of 192 is what the 576 drops before had, one in 25. Half of them are asleep after 4.9 s for 4.8. The figures are the evidence's.

## Required

### 1. Every body knows its lowest one

In `Ties::begin`, after the joints are gone over and before `webbed` is filled:

```rust
// Each points to a lower one, so by now that one points to the lowest.
for b in 0..bodies.len() {
    self.heads[b] = self.heads[self.heads[b] as usize];
}
```

`head()` is then not needed after that point. A `debug_assert` says that the webs together have all links, all rows and all of `tied`.

**Test**, in `tests/joints.rs`: `joints_hold_in_whatever_order_they_were_made`. The chain above, made from the post on, from the far end and in 10 mixed orders. No two links part by over 20 mm in 3 s.

### 2. No stop comes in where there are loops

`Ties::press` returns `false` if `self.loops > 0`. Its comment says why, with the figure.

**Test**, in `tests/joints_random.rs`: `limbs_in_trees_and_rings_gain_nothing`. The three kinds above, 600 of each in release and fewer in debug. None has over 1.5% more than after the start, and no joint parts by over 20 mm (found: 4.3).

### 3. How fast a load goes against what it lies on

`is_laden` compares the length of the difference of the two velocities with `UNRESTED`, and not each by itself. The comment follows.

**Test**: 8 of the loaded tables on a kinematic floor that goes at 2 m/s. None moves by over 3 mm against the floor in the last half second (found: 1.1 of 40).

### 4. The texts

- *Build spec*: both faults and their mends; that islands with loops are as before; the tables on a floor that goes along; the final figures; this file.
- *Module spec and guide*: loaded arms and tables come to rest "unless something that they touch or hang on is joined in a ring".
- `progress.md` stays as it is.

### 5. Measured again, on the final code

The 240 arms and tables; the city; the two piles of 30, for a box that falls with the ragdolls now counts as slow against them; `solve_alloc`. The box's pile may cost up to 20% more than before this package.

## Gates

| Gate | As built | With the changes |
|---|---|---|
| 216 of 240 arms | Met, 240 (E) | Met, 240 (M) |
| 216 of 240 tables | Met, 239 (E) | Met, 239 (M) |
| None awake moves over 1 mm | Met, 0.93 (E) | Met: the test passes (M) |
| Nothing else is worse | **Missed**: chains and rings | Met in what was tried (M) |

## What closes it

1. Changes 1 to 5, with every gate above on the final code.
2. `cargo test -p euc_physics -p euc_vehicles` on both steps, and `xtask ci --affected`.

If only a figure of change 5 is missed, only that comes back. The bits of worlds with loops and limits change again.

## Not run

Debug builds, clippy, `xtask ci`, the backend's step, instruction counts, allocations, ARM and WebAssembly. The tables under 30 times their weight and the heaps of ragdolls are the evidence's. With changes 1 to 3 all of `joints` passed; the other suites were not run with them. All was tried in copies outside the repository that are gone.

# Addendum: what came up with the changes

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `6bc8db642`. A delegated ruling, not the owner's own. I read the diff and ran nothing. The figures are the evidence's.

**Changes 1 to 3 are in as asked.** The three questions are approved, with four small points to do. No further ruling is needed.

**A. Rings of hinges are left out of the energy check: fair, with a bound.** The fault was there before this package, the test says so, and PHYS-79 has it with a gate that takes the exception away. My own rings mixed hinges and ball joints and were counted from the first tick, so they did not show it. But a test that asks nothing would not see it get worse, and a game can meet it now.
1. Rings of hinges are held to 20 times their energy after half a second, for the ten found. The comment names PHYS-79 as what takes that away.
2. `docs/guide/bodies.md`, under "Not built yet", says now and not only if PHYS-79 fails: "On `engine`, a ring of hinges with limits that spins freely may gain speed by itself. Give its bodies some `angular_damping`." Whether damping is enough has not been tried: try it on the worst ten first. If it is not, say "Use ball joints with limits" instead.

**B. The two restore faults: right to mend here.** A restore that goes on otherwise by up to 0.2 m is a fault that online games would see. Both mends make a restore do what the step does. By reading:
- `lead` uses the same sum as before, from this tick's target, before pairs are found and not after. It is also the better answer when nothing is restored: a lift that begins to move finds its contacts in that tick, and one that stops does not look ahead any more.
- What lay on something that is gone is woken by the same call as in the step.

**The 9 on regions may stay.** They differ by less than 0.0001 mm. That is the case accepted in `phys77-ruling.md`, and PHYS-67 takes it away.
3. `what_is_gone_is_left_out` asks for equal bits on regions at three ticks where they are equal. Its comment says that about 1 try in 50 on regions differs by less than 0.0001 mm, so that whoever sees it fail after another change of bits knows what it may be. If it then fails by that alone, other ticks may be taken, with the 477 tries counted again. Without regions no difference is allowed.
4. `progress.md` says that on the in-house step the bits of worlds with a moving kinematic body change too, and that restores with such a body now go on as they had.

**C. One pull request for PHYS-77, PHYS-75 and the mends: no objection.** They stand on each other. These hold:
- The commits stay apart and are not squashed, so that one can be turned back. The restore mends are inside the commit of PHYS-75; the pull request names them by themselves.
- The debug and release suites run on the final code, after points 1 to 3 and after main is merged in. A change of text alone after that needs no new run. A change of code does.
- Both steps, and `xtask ci --affected` after `git fetch origin main`, as the rule for merges says.
- The pull request lists what a game sees: bits, snapshots from before that are refused, the known limits, PHYS-78 and PHYS-79.
