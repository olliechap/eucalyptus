# PHYS-76: round bodies on flat ground, and heaps that come to rest

Decision Maker (`claude-opus-5-6`), 2026-12-27, read and run on `06f439f1c`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores; (E) from the evidence handed in; (R) read.

**A. Approved with changes 1 to 4.** No wrong push, missed event, missed wake or bit that hangs on the number of workers was found. Two things in the step cost time where they need not (changes 1 and 2).

**B. PHYS-76 closes with its misses written down.** The bars stay as they are. Nothing more is built for one core.

**C. PHYS-74 goes on, and a Decision Maker rules on the switch.** Missed gates no longer settle it by themselves. This replaces what `reviews/phys72-ruling.md`, B, says of the switch.

| Question | Ruling |
|---|---|
| 1. `over_flat`, `triangle_segment`, the routing | **Exact. Approved** |
| 1. The early end of a quiet step | **Right, but lost for good once a moving body is destroyed: change 1** |
| 1. Few pairs on the calling thread | **Same bits. Counts the wrong thing: change 2** |
| 2. The two goldens | **Approved** |
| 3. Close with the misses | **Yes** |
| 4. Four passes over 1,024 bodies | **Rightly left out** |
| 5. The limits for heaps of ragdolls | **Approved with change 3** |
| 6. PHYS-74 | **The evidence goes on; the switch is a Decision Maker's** |
| 7. Status | `review` now, `done` by this ruling after the changes and checks |

No second look is needed if the changes are made as written and `xtask ci --affected` passes.

## Required before merge

### 1. A body that is gone does not keep the world busy

`is_quiet` asks every entry of `own.known` whether it `is_moved`. `find_pairs` clears that only for bodies that exist. One that is destroyed while it moves leaves its mark until another takes its place. Until then no step ends early (M): of 200 steps with 1,000 asleep none was quiet, at 0.041 ms for 0.021. Every bullet casing that is taken away in flight does this.

In `src/world/step.rs`:

```rust
fn is_quiet(&self, st: &State, own: &Own) -> bool {
    own.fresh.is_empty()
        && !own.has_guests
        && !(self.slots.iter()).any(|s| s.is_looked_at() || s.is_roused)
        && !(st.bodies.iter()).any(|(h, _)| own.known[index(h)].is_moved)
}
```

and `if s.is_quiet(st, &own) {` where it is called. With it 200 of 200 are quiet, at 0.021 ms (M). It adds about 3% to a quiet step, so the row of 1,000 asleep is measured again.

The test, at the end of the same file. It fails without the change (M):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// A scene in which all sleep ends its steps early, also after a body was taken away while it moved.
    #[test]
    fn what_sleeps_is_quiet_after_a_moving_body_is_gone() {
        let jobs = JobSystem::new(0);
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            in_house_detection: true,
            in_house_step: true,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let add = |w: &mut PhysicsWorld, y: f64, desc: fn(WorldPos) -> BodyDesc| {
            let at = WorldPos(euc_math::DVec3::new(0.0, y, 0.0));
            let body = w.create_body(&desc(at)).unwrap();
            let shape = ColliderDesc::new(ShapeRef::cuboid(Vec3::ONE * 0.5));
            w.attach_collider(body, &shape).unwrap();
            body
        };
        add(&mut w, 0.0, BodyDesc::fixed);
        add(&mut w, 1.0, BodyDesc::dynamic);
        (0..120).for_each(|_| w.step(&jobs, 1.0 / 60.0));
        let falls = add(&mut w, 50.0, BodyDesc::dynamic);
        w.step(&jobs, 1.0 / 60.0);
        let is_quiet = |w: &PhysicsWorld| {
            let own = w.state.own.as_ref().unwrap();
            w.stepper.is_quiet(&w.state, own)
        };
        assert!(!is_quiet(&w));
        w.destroy_body(falls).unwrap();
        (0..2).for_each(|_| w.step(&jobs, 1.0 / 60.0));
        assert!(is_quiet(&w));
    }
}
```

### 2. Few pairs, not few bodies

One body may have thousands of pairs. A wide sensor or a wide plate that moves over 3,600 sleeping boxes is one body, so all its pairs are now met on one core (M, four cores):

| | Shared out, as before | As built | With the change |
|---|---|---|---|
| Sensor | 0.97 ms | **1.60** | 1.00 |
| Plate | 0.98 | **1.34** | 0.95 |

In `find_contacts`, and `FEW` goes:

```rust
// What sleeps is passed over at once, and to wake a worker for a few others costs more than they do.
let is_looked_at = |p: &&Pair| p.bodies.iter().any(|b| slots[index(*b)].is_looked_at());
let looked_at = own.pairs.iter().filter(is_looked_at);
match looked_at.take(PAIRS).count() < PAIRS {
```

The doc of `PAIRS` gets: "With fewer than this to look at the calling thread does." No test: only time tells the two apart.

### 3. The debug run of the ragdoll heap

A debug build tries one drop. The limit of 7 s held only for many drops before and now holds for that one too, so a change of bits fails it by luck one time in 25. Today's drop takes 5.2 s. In `a_heap_of_ragdolls_sleeps`:

```rust
assert!(over(12.0) * 16 <= seeds, "{times:?}");
if seeds > 1 {
    assert!(over(7.0) * 8 <= seeds, "{times:?}");
    assert!(times[seeds / 2] < 5.5, "{times:?}");
}
```

In its doc "The limits find a heap that got worse" becomes: "The limits find heaps that all take a second longer, and mostly four times as many that take over 7 s. Twice as many they hardly find."

### 4. Texts

- **`src/narrow.rs`**, *Which method*: "Balls against anything but a hull, and two capsules, have closed forms (`narrow/analytic.rs`). So has a capsule, a cylinder or a hull that lies over the inside of a flat of a triangle or a box, and a capsule clear of a triangle."
- **`over_flat`**, the doc: "which is at least as far off and has at least as large a circle".
- **Build spec, PHYS-76**: status `review`. *As built* says fewer than 64 pairs in place of 16 bodies. The rows measured here go beside the evidence's. The city is "at its bar", not "met". The gates are **missed**, and closed by this ruling. *Tests* gets the numbers of section 5. A **Reviewed** line with this file.
- **Module spec**, which this package did not touch: the kernel's paragraph (PHYS-09a) gets the new closed forms in a sentence. *Cost* (PHYS-11c) gets today's figures: the city 15.4 ms for 10.2 on one core. A heap of thousands "can take up to half as long again to come to rest, and cost two to three times as much on one core over that time".
- **`docs/guide/bodies.md`**: the same sentence on heaps. "Up to twice as slow" stays true.
- **`progress.md`**, the row of `euc_physics`: what lies on a flat is answered at once, and what sleeps costs next to nothing (PHYS-76, review).
- **PHYS-74 and PHYS-75**: as section C and "Filed" have them.

## 1. The code

**`over_flat` is exact** (R, and M below).
- *Clear.* The flat's plane parts the two, and the foot of the deepest point is in the core. Nothing is nearer.
- *Sunk into a box by `d`.* The deepest point is in the box, and every side is at least `d` away: the other two pairs by the test of room, the far side by `d <= h`. So a push of less than `d` leaves it inside, whichever way. The mended test of the far side is what this needs.
- *Sunk into a triangle.* Up to a right angle from the normal the push is at least `d cos t + r sin t`, which is no less than `d` while `r >= d`. Past it the middle has to come clear. It is at least `d` above with a circle of at least `d`, so the same holds. `centre` is inside each core, as this needs.
- *What is not shown* goes to the search, as before.

**`triangle_segment` is exact.** Of two that do not cross, the nearest points are an end and the triangle, or the segment and a side. What crosses, or nearly touches, goes to the search.

**Measured.** 3,000,000 random pairs of a triangle or a box with a capsule, a cylinder or a hull, 5 cm to 300 m, clear and up to 2 m deep, beside the searches:

| | Answered at once | A lesser push exists, at the most | |
|---|---|---|---|
| Clear | 66 to 99% | none | 0.7 µm nearer than the search for cylinders, else none |
| Sunk in | 25 to 71% | none | none |
| A capsule clear of a triangle, and not over its inside | all | none | none |

"None" is under 1e-12 m.

**The routing** (R). The answer goes the way that the search's did, for meshes too: which side pushes is still `facing.rs`'s to say. A ball had no part that faces before either, so leaving `meet` early changes nothing.

**The early end of a step** (R).
- Whatever falls asleep, stops or is put back is marked as moved. So one whole step always follows, and it clears what joints pushed, stops kinematic bodies and tells the tree. Only then is a step quiet.
- What the game changes shows as fresh, changed, roused or live. Ends of contacts with what was removed are told of before the early end.
- The tree sees fewer updates, which moves only how it is laid out. Pairs are kept by handle.

**Measured.** 500 random worlds of 3,000 ticks with changes 1 and 2: bodies made, destroyed, pushed, teleported, put to sleep and woken; colliders and breaking joints that come and go; sensors, kinematic bodies, moved ground, snapshots put back, subset steps and ticks of another length. Each ran without the early end and the calling thread, and with them, on 1, 3 and 4 cores. All state hashes and all events were the same. 680,000 steps were quiet. Two worlds were run with the code as built, also the same.

## 2. The goldens

Approved. Both are hashes of the kernel's bits, and the kernel now answers most of those pairs by another formula. The tests that say what is right stand with their tolerances and pass (M), and the table above is a second witness. The new code uses only `+ - * /`, comparisons and `sqrt`, so the bits are the same on every target by the kernel's own rule. ARM and WebAssembly were not run.

## 3. The gates

Times the backend, medians. The machine here was slower than the evidence's, so only ratios compare. Each scene ran three times, both cities on one core five times.

| | One core (E) | One core (M) | Two (E) | Two (M) |
|---|---|---|---|---|
| City with ragdolls | **1.51** | 1.45; the first three 1.41; single runs 1.41 to 1.57 | 0.89 | 0.85 |
| City without | 1.24 | 1.21 | 0.80 | 0.85 |
| Heap of 1,000 | **1.87** | **1.92** | **1.29** | **1.34** |
| Heap of 4,000 | 1.33 | 1.32 | 0.96 | 0.97 |

- *The city* is at its bar. One machine puts it a hair over, another under. It is not called met on the better of the two.
- *The heap of 1,000* misses, as was foreseen.
- *The heap of 4,000* rests late: 1.38 for 1.25 by the measure that was asked for, 1.26 by the larger one (E). Both miss. The number asked for is the one that counts.
- *Asleep* meets its bound (E), to be measured again after change 1.

It closes, for each thing was to be worked on once and was. What is left in the heap is solving, which two packages have now gone over. The bars are not lowered to fit.

## 4. Four passes

Right to leave it. It mends one bar and breaks two that are met: one core to 1.54 for 1.5, and four cores to 13.5 ms for 12.9. It also makes a heap of 1,025 behave otherwise than one of 1,023. Over the whole time that a heap takes to rest it might even cost less, up to a tenth by the numbers given. But a game feels its dearest tick, and a heap that is stirred never gets that back.

## 5. The heap of ragdolls

576 drops were run again (M): half sleep within 4.8 s, 22 take over 7 s and 6 over 12.

| | Fails by chance |
|---|---|
| Old: none of 24 over 12 s | 19 to 22% |
| Old: nine in ten within 7 s | 6 to 8% |
| New: at most 3 of 48 over 12 s | 0.1 to 0.2% |
| New: at most 6 of 48 over 7 s | 0.2 to 0.5% |
| New: half within 5.5 s (107 of 576 take longer) | under 0.001% |
| New, together | about 0.4% |

So the old limits did fail by luck about one time in five, and the new ones do not.

| What got worse | Found |
|---|---|
| All take 0.5 s longer; 0.7; 1 s | 9%; 49%; 99% |
| Twice as many over 7 s; three times; four; five | 9%; 35%; 66%; 87% |

It is a weak guard for the rare slow heap and a good one for all heaps. More drops cost 1.4 s each, so 48 is enough.

*What is lost*: a heap awake after 15 s no longer fails by itself. Two of the 576 are, one of them among the 48. Both come to rest, after 22.6 and 35.2 s (M).

This is no weakening to get green: the rates are the same before and after, and the document gives them. If it fails later the limits stay, and neither are the drops chosen anew. The 576 are run before and after the change. If the rates are the same within two standard errors, it comes back here with them. If not, the change made heaps worse.

## 6. PHYS-74

**The evidence goes on**, made on PHYS-76's end, for ragdolls, cylinders and hulls have other bits now.

**Who decides.** A Decision Maker, in a ruling of its own. No implementer turns the default, and no gate does either. The last ruling left it to the owner because the bars were missed. The owner's standing word is that another agent decides wherever one can, and this one can be: it is one line, a game can choose the other value, and an earlier change of this same default was accepted by a delegated ruling (PHYS-01). The owner is told of the outcome and may turn it back.

**On what.** All of it is in front of that ruling, or it waits:
1. *The brake, the friction of limits, handling and the ceilings*, by the bars that PHYS-74 has. A miss there holds the switch until it is ruled on by itself.
2. *What it costs*, as measured and with the misses: the four scenes on one, two and four cores, and the heaps left to rest.
3. *What it gives* in the same scenes: what stays bit for bit after a restore, what goes through walls, joints that gain energy, loads that come to rest.
4. *Who gets it without choosing.* A server with several worlds and a game in a browser have one core. The ruling says why the default is right for most games and what those two should do. A default that differs by platform is no way out, since a client and its server must run the same step.

The misses on one core weigh against the switch and do not forbid it. Nothing here says how it will go: `rapier` stays the default until then, and that ruling may keep it.

In the build spec, PHYS-74, "The switch needs PHYS-76's gates met. If any is missed …" to the end of that paragraph becomes: "PHYS-76's gates were missed on one core. That weighs against the switch and does not settle it: a Decision Maker rules on it, by the four points of `reviews/phys76-ruling.md`, 6. Until then `rapier` is the default." And "on PHYS-72's end, and is looked at again only where PHYS-76 changes bits" becomes "on PHYS-76's end".

## 7. Status, and what is filed

PHYS-76 goes to `review` with the changes. It may be marked `done` by this ruling once `xtask ci --affected` has passed with them and PHYS-72 is `done`.

**Filed.** No new package. *PHYS-75* gets a line under its scope: "Two of 576 heaps of 30 ragdolls (`a_heap_of_ragdolls_sleeps`, drops 1 and 451) come to rest only after 22.6 and 35.2 s. See whether it is the same fault."

**Known and left**: a heap of thousands rests later than the backend's, with the table of what was tried. Whoever takes it up again starts from there.

## Not run

`xtask ci`, clippy, rustdoc, debug builds, the net tests, `euc_vehicles`' tests, ARM and WebAssembly. `bench_heap_rests`, the arrangements of the heap of 4,000 and four passes are the evidence's. With changes 1 and 2 these passed in-house, in release: the crate's own tests, `determinism`, `limit`, `region_alloc`, `regions`, `seams`, `snapshots`, `solve_alloc`, `step`, `step_subset` and `sweep`. The benches here had both changes in; neither is on the way of a scene that is awake.

The experiments were in a copy outside the repository that is gone. Its builds had names of their own and were taken out again.

## Done after the ruling

Change 1 asks for the same thing without going over the bodies a second time: `note_changes`, which visits them all, notes whether one is elsewhere than the tree was told (`is_any_untold`). The second walk cost 0.005 ms a step.
