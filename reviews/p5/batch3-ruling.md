# Phase 5 batch 3 ruling (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6`. Read at `81827043`, on `d5e5fdb6`. Nothing was built, so timings are the
builders'.

1. **ADB-12, `verify/baselines`: approved, target included.** One row: 3 s target, 10 s hard limit, no
   samples. The spec table matches it. Reference samples stay open (VER-20).
2. **TERR-39, `layers.ron`: approved.** One line, `("euc_terrain_cook", "euc_weather")`, and the spec
   sentences naming it. `check-deps` and `check-server` must be green on the integrated head.
3. **WPART-47: accept.** File WPART-48. The cell gap may stand until then: it is older than this batch
   and no case has a pop-in. The PR states 95.7% against the 98% hard limit, and no WP may claim that
   row before WPART-48.
4. **TERR-39: accept with one fix.** Straight-down exposure, 2 m clearance and the slope numbers stand
   until ENV-09 has a picture to tune against. The hollow bonus has no cap, so a 25% slope that curves
   both ways at a 10 m radius gets a full puddle. Cap it at one puddle. Capacity is then 0 from a 20%
   slope (4% on roads), and the spec says so. File TERR-42.
5. **TILE-18: accept all four.**
   - No `MTCH` version 2: Morton order does not cure the late reads. Larger chunks and margins do more.
   - Refusing unknown option keys: the PR names this behaviour change.
   - The `command` feature: tests must also pass with `--no-default-features`.
   - The 64 MiB fuzz bound equals the format's 4 M entries at 16 bytes, and covers only the two world
     targets.
6. **ADB-12 and ADB-15: accept all four.** The benches make the same equality check at 100,000 assets.
   Redirects never outlived a session. Old caches rebuild once. The PR says that `asset_validate` now
   checks budgets on a freshly opened folder.
7. **Lost ids: fix hot reload in this batch, as an ADB-12 follow-up, not a seventh WP.** ADB-12 adds a
   second case: in a storm, a sidecar that does not parse (a merge conflict) drops its record, then
   `ensure_source` writes a fresh id over the file. Before, the record stayed.
   - Sources with a `.meta` but no record go through one `refresh_paths` first, at any poll size.
   - If there is still no record, report an error for that file and leave its `.meta` alone.
   - Test a small pull, a small rename and a conflicted sidecar.

   File ADB-16 for the other callers.
8. **`uri_decode`: fix in the batch.** Put `#[cfg(any(test, feature = "loopback"))]` on it, in its own
   commit named for APIPE-22.
9. **Shipping: keep the order.** Push after 1142 merges **and** 1143 is retargeted to `main`. Then
   merge `main` and rerun the batching ruling's point 3 checks. Until then, keep a git bundle outside
   the container.
10. **Batch 4,** three builders: ECS-43, then ADB-16; WPART-48, then WPART-40; WTHR-17, then TILE-20.
    Dependencies are built; those at `review` make these provisional. Waiting:
    - UI-29, UI-30, UI-39, PLAT-42: 1143 changes the same crates.
    - IO-34: the world cook does not write cells into packages yet.
    - MEM-22: Miri and loom logs. MEM-27: the reference machine.
    - TERR-42: batch 5.

Filed: WPART-48, TERR-42, ADB-16. All six WPs stay at `review`. Person checks stand.

Note at the merge (2026-12-24): TERR-42 was taken on `main` meanwhile. The shelter cook command this
ruling calls TERR-42 is TERR-43.
