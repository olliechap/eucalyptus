# CHAR-07 and CHAR-25 ruling: lighter meshes and baked crowds

Delegated Decision Maker, 2026-12-23. Read at commit 4da6907 of the branch; nothing was built or run
for the ruling. The ruling was made by Claude Opus 5.6 (`claude-opus-5-6`) at high effort: Opus 5.5,
which such rulings normally use, was not available where the work ran.

1. **Pull CHAR-07 forward and file CHAR-25** (P5, M, depends on CHAR-05), both to `review`; CHAR-07
   depends on both CHAR-05 and CHAR-25. The spec uses the built names.
2. **Baking when the game loads is right for now**: it keeps CHAR-D5, and games need no cook step. The
   offline cook is its own package, CHAR-26, not an open item of CHAR-07.
3. **`r.char.near_cap` is approved as a live setting, 0 to 1000, default 56** (proposed: 64), so that
   heroes and near characters together are the 64 the spec and `bench_crowd_skinning` plan for. The
   table's distances and the hero cap do not change. The competitive limit stays with CHAR-12.
4. **`LOD_HYSTERESIS` 0.1 is approved** as a constant: the coarser LOD at the edge, the finer one 10%
   inside it.
5. **The impostor LOD draws as the crowd LOD** until CHAR-08, and `r.char.lod2_cap` stays not live.
6. **A body-shape morph the crowd mesh has keeps a character in the skinning pass**: the right shape
   matters more than the saving. The docs say to leave facial targets out of a crowd mesh.
7. **A baked body coming near is held for the one frame that asks for its pose**: better than a frame in
   a stale pose.
8. **`r.char.animtex` stays on by default.** The GPU gate is a person check with `bench_crowd_p5` to
   run. The software driver's figures, on which baked bodies are slower, are recorded in CHAR-07.

Found while reading, and done before `review`: clips were told apart by name, and two clips exported
under one name would have been mixed up (they are now told apart by `Arc`); the bridge's per-frame
lists moved into reused storage. Left open and listed in the packages: characters only a shadow map
sees rank by distance alone; baked sets cannot be removed (CHAR-26).
