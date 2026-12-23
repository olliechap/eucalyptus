# Vehicles (VEH-02 to VEH-04) and cloth (PHYS-12a): review and ruling (Decision Maker, 2026-12-23, read on ee23c6cf1)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read
from the code; nothing was built or run.

## Findings

1. **High, VEH-03.** A freely rolling wheel corners up to 4 times too hard, with a jump near 4 m/s
   (`wheels.rs`): the step tests for full slide with the wheel locked, shrinks both slips, and then
   releases only the slip along the wheel. Decide what the brake can hold first. Test: steady lateral
   force against the tyre model for a free and a partly braked wheel, 1 to 40 m/s, several slip
   angles, both tyre models.
2. **High, VEH-03.** Wheels treat dynamic bodies as fixed ground: no velocity from them, and no equal
   and opposite impulse on them.
3. **Medium, VEH-02.** A shape reload or a promotion from Kinematic to Full loses a game's own
   collider settings (tag, layer, material).
4. **Medium, VEH-03.** The 10,000-motion property test starts every wheel afresh each round, so it
   never reaches rolling, full slide or drag. Carry the wheels over several ticks.
5. **Medium, VEH-03.** The pole test's box is 10 to 25 cm smaller than the chassis, and the runs at
   offset 0.85 have no end check.
6. **Low, VEH-03.** A body held for one step gets one tick of gravity without wheels.
7. **Low, VEH-04.** Descriptions cooked before the new fields do not load; say they are recooked.
8. **Low, PHYS-12a.** Attaching both vertices of a texture seam is refused.
9. **Low, PHYS-12a.** A crease can settle mirrored; state the limit.
10. **Low, PHYS-12a.** The moving-collider test allows 25 m/s from a 6 m/s ball; test it directly.

## Rulings

1. Chassis frame with -Z forward: accepted, recorded under VEH-01, which stays `done`. An older file
   loads silently mirrored, since descriptions have no version.
2. VEH-03 depends on VEH-04: accepted; amends the table in `physics-vehicles-recut-ruling.md`.
3. The two new `TyreParams` fields: accepted.
4. Test conditions, to be listed with reasons in Built. Accepted: 20 m and 100 m boxes until ruling 6
   lands, the Reduced exemption at 150 km/h only, the 0.1 m rock after a stop, the bump limits, the
   150 J allowance. Required: the pole test on the real chassis box with a stated tolerance (2 cm) and
   an end check at every offset; the tests of findings 1 and 4; every Built number measured again after
   finding 1's fix, with no bound widened to pass.
5. Reduced fidelity uses the brush tyre: accepted; correct the LOD table and log the cost.
6. Large-box precision: a physics package (filed as PHYS-55, since PHYS-54 was taken): ball sweeps and
   rays against large boxes, hulls, meshes and height fields, reusing PHYS-27's exact ball cast. Opt-in,
   or shown not to change camera results. VEH-06's feel check waits for it, before the P4 gate.
7. `bench_cloth_40`: accepted with a reference run carried to VER-20. The authored substeps stay 8.
   Over 1.0 ms there reopens PHYS-12a; 0.6 to 1.0 ms is a budget question for a person.
8. Cloth API deviations: accepted. Correct item 16 of the physics spec.
9. `done` by delegated review, each on the full `xtask ci` with cargo-deny on the final commit: VEH-04
   first (finding 7), VEH-02 (finding 3), VEH-03 after both (findings 1, 4, 5, ruling 4, and a fresh
   reviewer on finding 1's fix). PHYS-12a waits for a person to approve the gallery.
   Finding 2 does not block VEH-03 if Built states it and a vehicle package is filed (VEH-16), before the P4
   gate. Finding 6: fix it or carry it to VEH-08 by name. VEH-05 waits for finding 1's fix.

Not decided: handling feel, the gallery's look, reference-machine results.

## Afterwards

A person turned the gallery down the same day. The cause was the missing self-collision that the
package had listed as a limit; it is built now, with findings 8 to 10 (PHYS-12a's Built paragraph). The
same person then approved the new gallery, so PHYS-12a may be marked `done` once the full `xtask ci`
passes on the final commit.
