# PHYS-09a, 57, 58 and VEH-06: last review and ruling (Decision Maker, 2026-12-23)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort.

## A. PHYS-09a (read on baa9af5fd, built and run in a copy): passed on code

- Every push is measured along a unit direction, so it always parts the shapes. The search is bounded (256
  steps), deterministic and allocates nothing. `down_the_side` is accepted as part of the package.
- The test reference is sound and independent: in over 100,000 cases the kernel never beat it.
- **Medium.** Regular prisms of 21 to 127 sides: 9 of 14,500 were over the 1e-6 m bar, the worst by 7.2e-5 m.
  A limit of 1e-4 m is stated and tested now; PHYS-09c tries every edge of the hull's outline seen along the
  cylinder's axis, and the bar is then 1e-6 m.
- 0.28 to 0.78 ms for a search that ends early is accepted only because nothing calls the kernel yet. PHYS-09c:
  20 nested bodies, hulls of 32 sides among them, add at most 2 ms to a warm step.
- Before `done`: the rows and the check of the reference, the limit and `nearest_open`'s comment, tests and docs
  only, then the full gate. PHYS-09b follows it with its golden bits unmoved.

## B. PHYS-58 (read on 88b0d74c6, run in a copy): passed

- 17 degrees as the line for a clear hit: accepted.
- Slips at the border of two tiles are no regression: the backend's ray slips as often. Accepted as a limit
  here, with a package of its own: PHYS-59 (P4, S), before the P4 gate.
- Before `done`: count the exceptions in the test, state both rates, then the full gate. PHYS-55 waits only for
  the full gate.
