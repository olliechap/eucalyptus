# CHAR-36 ruling: a lighter mesh for each level of detail

Delegated Decision Maker, Claude Opus 5.6 (`claude-opus-5-6`) at high effort, 2026-12-23. Read at
commit 4da6907 of the branch; nothing was built or run for the ruling. That commit also held a baked
crowd (CHAR-07). It was dropped before review because another change had already built CHAR-07, so the
points on it are left out here, and the lighter meshes, ruled on as CHAR-25, are filed as CHAR-36.

1. **The lighter meshes are a package of their own** (P5, M, depends on CHAR-05), to `review`.
2. **`r.char.near_cap` is approved as a live setting, 0 to 1000, default 56** (proposed: 64), so that
   heroes and near characters together are the 64 the spec and `bench_crowd_skinning` plan for. The
   table's distances and the hero cap do not change. The competitive limit stays with CHAR-12.
3. **`LOD_HYSTERESIS` 0.1 is approved** as a constant: the coarser LOD at the edge, the finer one 10%
   inside it.
4. **The impostor LOD draws as the crowd LOD** until CHAR-08, and `r.char.lod2_cap` stays not live.

Left open and listed in the package: characters only a shadow map sees rank by distance alone.
