# PHYS-10e: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run on the range `phys-64..phys-10e`. It is the Decision Maker's ruling, not the owner's own.
Written out by the implementer from the review, slightly condensed.

**Approved with changes 1 to 9.** Six are faults in the code, each found with a small experiment and each with a fix that was tried. The rest are a test and texts. No second look is needed if they are made
as below and the new tests pass. The package stays at `review`.

| Question | Ruling |
|---|---|
| 1. As built | **Approved with changes** 1 to 9 |
| 2. Two wider bounds in `tests/seams.rs` | The slide: **right**. The ball: the cause is right, **the form is refused** (change 7) |
| 3. Changed expectations in `snapshots`, `regions`, `step_subset` | **Right**, all three |
| 4. Mass properties in a restore | **Not doing it is accepted**. File PHYS-67 (change 9) |
| 5. 0.85 ms, and 0.31 ms | **Accepted for this package**, with conditions on PHYS-11 (change 9) |
| 6. An unlisted body hangs in `step_subset` | **Right**, but with regions it does not wake afterwards (change 1) |

All six faults are on the in-house step only, which is off, so none reaches a game today.

## Required before merge

1. **With regions, a held body that was roused never wakes.** A region where all sleep is not stepped, so nobody reads the note. A box whose support went during a subset step hung for good. Set `seam.unsettled`.
   Test `what_is_held_wakes_in_the_next_step` with regions too.
2. **What slept on something that is gone hangs in the air after a restore.** This is netcode's own case: a body despawned inside the rollback window, then `restore_present`. The snapshot now knows what the body lay
   on, so there is no reason left to hang. A touching solid pair, one of whose colliders is gone, rouses the other's body. With regions the end of that contact is lost as well.
3. **A contact that is restored and not found again disappears without a word.** With regions it stays in `seams.touching` for ever, so the next real contact of the two raises no `ContactBegin`. A box that slept hangs
   where the block was. Tell its end and rouse both.
4. **A joint made since the snapshot keeps what it held.** Two restores of one snapshot gave different bits, up to 4 µm apart in 12 ticks. Set it to nothing first.
5. **An index out of bounds** in `note_changes`: a restored pair with a body that no step has seen, whose other collider goes before the next subset step.
6. **With regions a restore costs by what the world has, not by what is restored.** 20 bodies among 20,000 loose statics: 1.2 to 3.7 ms, and 0.11 to 0.16 with the fix.
   Tests for 2 to 5 go in `tests/replay.rs`, each without regions, inside one region and on a corner. Change 6 gets an ignored bench.
7. **The ball's bound passes by its start.** The 5 mm covers every body; the others keep 2 mm. Test the spread for the ball: 40 starts within 5 mm, half under 2 mm, all under 10. The one fixed start may keep 5.
8. **Texts that are not so, or say too little.** Impacts are told again after a restore, on both steps (113 the first time, then 119, 123 and 131). The two conditions of "bit-exact". How far off it is on a corner, 65 mm
   in 12 ticks. A world that has never stepped wakes what sleeps: 1.2 mm in 20 ticks. What bodies in contact cost to take and restore.
9. **The build spec's later packages.** PHYS-67, "Bodies of the engine's own". PHYS-11, before the default turns: `bench_resim_window` itself on the in-house step under 1.5 ms, and a person accepts anything over 0.8;
   `bench_snapshot_restore` on the reference machine, and over 0.2 ms the default does not turn unless a person accepts it; a bench of a restore in contact with regions, whose number a person accepts.

## Rulings

1. **As built.** The design is right: one step instead of proxies, contacts by the engine's handles, and a section that only the in-house step writes.
2. **The bounds.** *The slide.* In 2,048 m regions a body is up to 1,024 m from its region's middle, where one step of an `f32` is 1/16,384 m. That is what was added, and the limit of 0.4 mm stands. From 60 starts: half
   0.16 mm, most 0.22. *The ball.* Without regions a start 0.05 mm aside ends 5.9 mm aside. The backend is no steadier: from starts within 1 mm, one in ten is 16 mm apart across the seam.
3. **The expectations.** 3 is a version now, so the first unknown one is 4. The default step's tests still ask for 1 and 2. At 2 mm the in-house step rightly has the ball in touch already, and the test is about poses that
   are out of date, which 3 cm tests as well.
4. **Mass properties.** `RigidBody::set_position` of 0.36.1 works them out whenever the pose changes, and no public way round it was found. Nothing in the plan owned the day that ends.
5. **The numbers.** Seen in two runs each: `bench_step_subset` 0.82 and 0.85 ms for the backend's 5.1; `bench_snapshot_restore` 0.30 for 0.22 and 0.25. The owner has accepted the backend's miss (2026-11-20). That does
   not cover a step that is a third slower, so it is asked again before the default turns.
6. **Hanging.** `step_subset` says that only the listed bodies move. A client that let others fall would show something the server did not say.

## What holds

- **The default step.** Its path through `step_subset`, restore and transfer is as it was. `mover_regions` visits the same regions in the same order. The pinned hashes and the version 1 and 2 bytes pass.
- **Bit for bit.** 45 bodies of five forms on a batch of 64 tiles, with a sensor, a lift and joints, from five moments: the same at once, after a hundred ticks more, after two restores in a row, and with three workers.
- **A snapshot taken straight after a restore** has the same bytes as the one restored.
- **Hostile bytes.** 12,000 damaged snapshots, 9,232 of them restored and stepped: no panic.

## Not blocking

- A body asleep on a joint that is gone hangs after a restore, on both steps. It is older than this package. It is in PHYS-66 now.
- With regions a restore in contact is still slow after change 6. PHYS-11's bench will show it.

## What was done with it

All nine changes are made. The implementer found one more fault beside change 2: a contact with a part of a static batch that is not in the region a body goes to could be taken for one with another collider. It names nothing now.
