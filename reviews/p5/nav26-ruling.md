# NAV-26 flying agents: ruling (Decision Maker, delegated, 2026-12-23)

Delegated ruling for the owner, made by a Decision Maker subagent (Opus 5.6 at high effort) on the
implementer's proposal. This is a record of what it decided, condensed by the implementer, not its
full text.

**Asked.** Game feedback: flying enemies have no navigation; simple flying first: head for a target
at a chosen height, steer round walls and other flyers, and swoop on request.

1. **Scope.** NAV-26 (P5, L, depends on NAV-02 and NAV-24), split out of NAV-11, its own pull request
   after NAV-24 and NAV-25, `review`. NAV-11 loses flight and depends on NAV-26; the spec's levels
   move flight to v2.
2. **Volume.** The octree as sorted bricks, with the clearance stored and larger flyers refused. A
   voxel is solid if any triangle comes within the clearance of any part of it. A solid point snaps
   only to the flyer's own connected space. A line that touches an edge or a corner is blocked.
3. **Bake.** From the navmesh's triangles, optional explicit bounds, a brick limit, every triangle
   blocks whatever its area.
4. **Paths.** A* over open cubes, then shortened. Gate: every reachable route found, within 1.15 of a
   reference on 95% and 1.5 on all, never through a solid. If it fails, build lazy theta*; do not
   loosen the gate. Capped searches give a partial way.
5. **Crowd.** `None`, `Stop`, `Point` and `Above`, which rises through the point's own column. A
   failure is sent once. The old way is kept until the new one is ready.
6. **Avoidance.** ORCA in three dimensions, the last move swept through voxels, ties by id,
   acceleration limited before the sweep.
7. **Swoop.** A clear line means clear to the first point within reach of the target. Strikes are
   tested along the whole move, sent at most once; the end is sent exactly once, before the climb.
   A dive turns within the flyer's acceleration and ends past its target, at a wall, or after twice
   its distance. Others give way; two divers share.
8. **Determinism.** The same bits at any worker count; nothing allocated once warm.
9. **Settings.** Nodes per tick, and the voxel size, which needs a new bake. Clearance and headroom
   stay in the build config.
10. **Left open** as in the work package. Swapping a whole volume is in scope.
11. **Gates** as in its tests. The bench has no hard budget row until the reference runner has
    samples.
12. **Code-pin rows** (a second ruling, 2026-12-23). `fn each_agent` and `FlightVolume::neighbours`
    are `call-only` in `engine/ci/code-pins/allow.ron`: both only call the closure they are given, and
    nothing keeps it after they return.
