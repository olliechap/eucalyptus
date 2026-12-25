# VEH-08 Net state and pure step: ruling (2026-12-25)

Decision Maker (delegated; the project owner has asked not to be the one who approves). Read on commit
`1e2559b6`. This file records the ruling's findings and decisions as they were given to the implementer,
condensed; it is not a transcript.

## Findings

1. **Medium.** The size claim held on surface 0 only: 32 bytes, 34 in a shift. All wheels on one other
   surface take 34 and 36, wheels on mixed surfaces 40 and 42.
2. **Low.** `VehicleNetState` derived serde, which built states past `from_bytes`' checks.
3. **Low.** A model reloaded in the middle of a shift with `shift_time_s: 0` packed a state that the same
   model then refused.
4. **Note.** The range of a tyre's bend can clip a hard landing, or a surface with a grip above 1.5.
5. **Trivial.** A badly wrapped doc comment in `wheels.rs`.

## Decisions

1. **The wire layout is approved.** 34 bytes on a surface other than 0 is recorded as a miss of the
   32 byte target; it is within the 48 byte hard limit, and no field is narrowed to hide it. Any later
   change of a field, a width or a range (VEH-10, VEH-12 and VEH-13 will each want one) needs a ruling on
   the layout again. What other clients draw of a remote vehicle is a separate mirror with its own ruling.
2. **The API's differences from the module spec are accepted**, and `VehicleSimState` is dropped: `Wheels`
   is that state. The module spec's sketch, its Networking text and invariants 1 and 2 are corrected;
   invariant 1's list gains the fidelity, tyre model, substeps, assists, surface table and material table.
3. **The split is accepted.** The networked session is filed as VEH-17 "Networked vehicles" (P4, L, after
   VEH-08, before the P4 gate). VEH-09, VEH-11 and VEH-13 depend on what they did; VEH-14 also depends on
   VEH-17. VEH-17's text holds, by name:
   1. the mirrors, the owner's prediction and remote drawing live in `euc_gameplay_net` as a plugin of
      their own, with no new edge from `euc_vehicles`;
   2. what is carried to it: the vehicle step inside prediction's loop under `StepMode::External` (from
      VEH-02), and impacts raised again by a re-simulating client, of which only a tick's first run
      reaches the game (from VEH-07);
   3. the mirror carries the model's identity and a hash of its description, as `NetAnimGraph` does; a
      mismatch is refused and counted; tyre model, substeps, assists, wetness, grip table and tick length
      must agree;
   4. server and owner step at the same fidelity, tested by whichever of VEH-09 and VEH-17 lands second;
   5. the drift is measured again with the chassis itself rounded as replication sends it (5 cm and
      0.5 degrees after 1 s);
   6. a test through the real reconciliation loop, with `NetConditioner`'s latency and loss;
   7. the 8-client soak at 30 Hz against replication's P4 row (24 KB/s target, 32 KB/s hard, a client),
      and two players in a race;
   8. what remotes draw (steer, compression, skid), sent or worked out again, with the reason.

   The module spec's definition-of-done line on the soak and the race stays unticked and names VEH-17.
4. **`PhysicsWorld::is_held_from_next_step` is approved**, with a test in a world with regions.
5. **VEH-08 may be marked `done` by delegated review** once all of these hold:
   - findings 1, 2, 3 and 5 are fixed, with tests where there is behaviour;
   - finding 4 is tested by a drop of about 1 m at speed, car and cart, within the same drift limits. If it
     fails, the range is widened, not the limit; a wider range at the same bit widths is covered by this
     approval. The docs say that a bend past the range is held to it;
   - the docs are in the same change: every figure with its machine, the differences, each note "for
     VEH-08" closed or moved, VEH-17 filed, the old names corrected;
   - performance is written as measured: 16 ticks took 214 µs (142 µs of vehicle steps at 8.9 µs each,
     72 µs of `step_subset`) on a shared 4-core cloud machine, over the 200 µs target, under the 400 µs hard
     limit, not judged on the reference machine. VER-20 carries that run; the physics share is PHYS-10's.
     No budget or baseline changes;
   - `cargo run -p xtask -- ci --affected --test-jobs 4`, after `git fetch origin main`, passes on the final
     commit with cargo-deny and cargo-vet run. A change to code after it means running it again.

## Done

Decision Maker, 2026-12-25: `done`. The check passed in parts, which the letter of ruling 5 does not allow. It is accepted
as the same for this change only: the fix after the main tests moves the guard in two ignored benches, the other 679 of 680
programs had passed, and every step passed on the fixed commit with the main tests narrowed to `euc_vehicles` and `xtask`.
