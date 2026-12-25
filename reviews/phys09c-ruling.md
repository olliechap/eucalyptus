# PHYS-09c: algorithm review and ruling (Decision Maker, 2026-12-25)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort, read and run at
the branch's second commit. **Approved with changes**; it may merge behind the switch once they are made. No
second algorithm review is needed if only those places change.

## Bugs found, both only with in-house detection on

- **A.** A mesh on a dynamic body was refused by `attach_collider` alone: `create_bodies`, `detach_children` and
  `detach_groups` let it through, with and without a grid, and a frozen body could be given one and let go.
- **B.** Two worlds restoring each other's full snapshots on two threads could wait for each other for good:
  `Shapes::absorb` held one registry's lock while it took the other's.

## Rulings

1. **Algorithm: passes**, subject to A and B. Same bits in debug and release; nothing rests on addresses or map
   order; restores, impulses, sensors, the triangle kept in hand and the outermost of equally deep points are sound.
2. **Both golden hashes: approved.** The outermost point and the outline's edges explain them.
3. **One-sided by the content's choice: deferred.** Both windings is the safe default and no content asks.
4. **The backend's contact clustering off with in-house detection: approved.** With it on, the impulses carried
   by name and place would never be used.
5. **The overlap search's tolerance stays 1e-9 m: approved.** 1e-6 m saves about 14% and spends the whole accuracy bar.
6. **Wide bodies on rough ground: accepted as an amendment.** Rough ground has nearly a normal for each triangle, so
   sorting by normal does not help it. A 10 m box takes under 0.8 ms, from 1.1 to 1.2. The rest is PHYS-09d's.
7. **Overlaps with a closed mesh and no push: accepted as an amendment.** The ruled "always" becomes: all but at most
   1 in 10,000 random overlaps, none found shallower than 0.2 m. The 9 in 117,709 were 0.21 to 0.51 m deep. PHYS-11
   closes or bounds them.
8. **The city step at twice the backend's: may merge behind the switch**, not become the default at that cost.
   Measured again: 16.9 against 8.7 ms, and 0.74 against 0.42 ms a warm nested step.
9. **Five tests differ on in-house detection: left to PHYS-11.** Two of the explanations given were wrong and are
   put right in the build spec.

## Required before merge

1. Refuse the surface on every path to a dynamic body, frozen ones too, before anything changes.
2. `Shapes::absorb` never holds both locks; a test on two threads.
3. The closed-mesh test holds the bar of ruling 7 at any number of cases.
4. The build spec's explanations and amendments put right.
5. The follow-ups filed under PHYS-09d, PHYS-10 and PHYS-11.
