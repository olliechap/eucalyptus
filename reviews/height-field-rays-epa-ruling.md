# PHYS-09a's overlap search and PHYS-58's rays: second review and ruling (Decision Maker, 2026-12-23, read on e1d5450a1 and b8fdc40be)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read from
the code; the measurements are the authors'.

## A. PHYS-09a: not passed

1. **High, `src/narrow/epa.rs`, the refinement.** A search that ends early refines only inside a window
   round its best direction, so it can miss the least push outside it: for prism hulls near a cylinder's
   axis by up to 0.34 mm. When a window is solved, go on to the next-best direction not tried yet, within
   the same 128 steps. Golden bits stay.
2. **Tests.** Add near-axis rows for a cylinder against every kind: offsets 1e-7 to 0.02 m, tilts 1e-6 to
   0.3 rad, regular prisms among them. The bars, 1e-6 m and 1e-5 m, hold for every pair, but for a cylinder
   with a cylinder or capsule near its axis: 1e-5 m on the gap.
3. **Wording.** The table of early ends stays, called what it is: a regression guard over random matrices.
   "Any other: none" in `tests/matrix.rs`, the build spec and the module spec is not proved; correct it.
4. Run the 5,000 and the 20,000 matrices again. Kernel arithmetic changes, so a fresh reviewer reads that
   diff, and that diff only.
5. **To PHYS-09c:** measure a step with 20 round bodies nested in cylinders, cold and warm, and try ending
   at 1e-6 m. Warm stays within 1e-6 m of cold, nested round pairs within 1e-5 m; normals may differ.

## B. PHYS-58: the exact ray replaces the backend's

1. On height fields the exact ray replaces the backend's in `ray_hit`, for every ray. The `phys58` switch
   brings the old one back. It costs less than half on long rays and mends a wrong later hit.
2. Assertions of the same bits become: distance within 1e-4 m on clear hits, the same side of the normal,
   the same `feature` and material, exceptions listed. Moved goldens are recorded again, each one named.
3. Run the cost table again, with a row for a 100 m ray over terrain that hits nothing, held to 5 us.
4. A ray that starts on the top and leaves it is never stopped at 0 m, in every ray, `raycast_exact`
   included. The API doc says that a downward ray from the surface itself is unspecified, and that the
   start rule reaches 2 mm at 2 km.
5. Border rows with sloped tiles, slanted rays and at least six tile origins out to 2 km. Any rate of
   slips is stated as a limit.
6. The vehicle, movement, behaviour and netcode tests are green.

## C. What is left before `done`

In this order: PHYS-55, on the full gate alone; PHYS-58, after B; PHYS-09a, after A; PHYS-09b, which waits
only for PHYS-09a and for its own golden bits not to move.
