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

## C. PHYS-57 (read on 07944e80e, built and run in a copy): passed

1. **Low, `unreached.rs`, `way_of`.** One body's turn times the other's swing was left out; the box is widened by
   it, which can only keep more contacts. Approved in advance.
2. **Low.** Of the 9 body-ticks 8 start within 5 mm of a wall, and 46 of the 56 in a million.

Bodies thrown about, 1,008,000 body-ticks a row, by the reviewer's own run:

| Speed, m/s | Deeper by over 1 cm, with and without the change | Middle past the inner face, without and with |
|---|---|---|
| 3 to 29 | 2 and 0 | 33 and 34 |
| 30 to 60 | 17 and 3 | 739 and 741 |
| 60 to 90 | 56 and 39 | 1,618 and 1,634 |

- **Accepted: no fix and no package.** "None through" was badly put: the backend alone lets about 1,600 in a
  million through a wall of 4 cm, and the change adds 1 %. With walls of a mesh none is deeper. The fix thought of
  needs to know other pairs inside a hook for one pair. PHYS-11 runs the harness with none allowed.
- The ignored test becomes a normal one: 70 seeds at 60 to 90 m/s, at most 12 in 100,000 deeper by over 1 cm;
  through a wall at most 2 % or 3 bodies more than without the change; none deeper by over 1 cm in mesh rooms.
- "Through a wall" is the middle ending past the wall's far face, 4 cm on (a mesh's own face), having started short
  of it. Past the inner face alone is deep, which the 1 cm bound covers.

## D. VEH-06 (read on 31a51e499, with its traces and animation): approved on traces; not driven by a person

1. The slalom over tilted seams at 94.85 %: accepted as a recorded miss. The bound stays 95 %; the other
   choice raises the yaw rate under braking by 27 %.
2. Reduced over 3 us: waits for the reference machine (VER-20), with these numbers added there.
3. The body's rise of 5.2 cm over the bump: accepted, 0.9 cm over fine steps where it was 0.7 under.
4. The bounds set for rough ground: confirmed. The straight run there is symmetric about its line, so its
   drift and sideslip bounds test nothing; the method says so.
5. To state: after braking in a turn the outer front wheel's slip flickers between 0.05 and 0.11 for 0.4 s;
   over the 10 cm bump the car's wheels are off the ground for 7 ticks.
6. It stands for the joined branch if the traces recorded there show no new miss and that slalom stays at 94.5 %
   or more.

## E. `done`

Pull request 1149 (merge bc6d2d94f; the full check passed on d5b1a6de4, whose tree is main 6171db5f1). Read there
against each package's conditions, these may be marked `done`, in this order: PHYS-06d, PHYS-06e (its seam tests run
20 of 20 and both full-size tests pass, by the reviewer), PHYS-12a, PHYS-12b (its two hashes are the same in debug and
release, by the reviewer), VEH-04, VEH-02, VEH-03, VEH-05, VEH-07, PHYS-13a.

With one full check on the final joined commit, in this order: PHYS-55, PHYS-58, PHYS-09a (its last kernel
change read afresh, and passed), PHYS-09b with its golden bits unmoved, PHYS-57 with the test as in C, VEH-06 with
D carried out.
