# Done sweep 10: marked on the owner's instruction (2026-12-22)

The owner was given the list of work packages at `review` that looked ready, with the three open
hardware checks named, and approved marking the ones that hold up. The 18 below were rechecked on main
`5221c13d9` before they were marked.

**What was checked.** Each package's own conditions; that its dependencies are `done` (IO-25's IO-23 is
marked here with it); that the tests its text names are in the merged code (TERR-06's three renamed
ones are in `euc_terrain_render/tests/vt.rs`); and that main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). The code was not re-reviewed line by line.
The relation benches were rerun in release at that commit.

| WP | Note |
|---|---|
| UI-11 | Built in #1120. Accessibility names re-resolve on a locale switch and the update carries the normalised tag (`a11y_locale_switch_renames_nodes`), which closes the Still open line on UI-12. |
| WTHR-09 | Built in #1115. `bench_wetness` misses its 0.15 ms target on a container (0.196 to 0.234 ms) and is inside its 0.30 ms hard limit; its reference run is carried to VER-20. |
| TILE-05 | Built in #1109. |
| BUILD-13 | Built in #1112. |
| TERR-06 | Built in #1088. `terrain.vt_compose` on reference hardware is REND-43; whether `terrain.vt_cache_size` is retired stays a person's choice. |
| ECS-13 | Built in #1113. On a container `bench_relation_cascade_despawn` is over its 6 ms hard limit (12.1 ms when built; 8.6 ms at `5221c13d9`, after ECS-45) and `bench_relation_link` over its 150 ns target (188, now 160 ns; hard limit 300); both reference runs are carried to VER-20. |
| MEM-23 | Built in #1127. The figure is over the 5% trigger, so MEM-24 was built (review). |
| IO-20 | Built in #1103. The unreported start path on a target without range chunks, named under Built, is accepted. |
| VER-59 | Built in #1091. What the lines do not yet say is VER-68. |
| DIAG-18 | Built in #1090, with its review's ruling applied. The shapes still kept are DIAG-19. |
| IO-23 | Built in #1107. |
| IO-25 | Built in #1108. IO-23 is done with it. |
| REPL-25 | Built in #1025, reviewed and approved there. |
| ONLN-32 | Built in #1092. |
| IO-38 | Built in #1129. |
| APIPE-54 | Built in #1105. |
| WTHR-15 | Built in #1126. |
| POST-34 | Built in #1123. Its bounds are lavapipe measurements; the real GPU run is carried to VER-23. |

**Carried.** ECS-13 and WTHR-09 to VER-20, POST-34 to VER-23.

**Not marked.** Every other package at `review`, TRAN-48 among them: each has a gap, a hands-on check or
an approval of its own.
