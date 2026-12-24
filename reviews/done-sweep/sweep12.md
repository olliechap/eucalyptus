# Done sweep 12: the Vulkan backend's first five packages, and interiors (2026-12-24)

Marked by delegated review (Decision Maker, Opus 5.6; the delegation names Opus 5.5, which the session
could not select). Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it).

| WP | Ruling | Carried |
|---|---|---|
| RHI-10b, RHI-10c, RHI-10d | `reviews/rhi-reconciled-ruling.md` held them for R1 to R5. All five are fixed; `reviews/rhi-r5-ruling.md` checked R1 to R4 and read R5 | VER-23 |
| RHI-11a, RHI-12a | `reviews/rhi11a-rhi12a-done-ruling.md`: approved; its conditions C1 to C3 and its follow-ups are in the marking change | VER-23 |
| WPART-15 | `reviews/done-sweep/sweep11-ruling.md`: format approved, held for WPART-39 only, which is now at review. The format's code (`manifest.rs`, reader and writer) is unchanged since that ruling; `portal.rs` changed for WPART-40's search, at review itself | VER-20, with WPART-39 |

## Recheck of sweep 11's marks

Seven packages marked in sweep 11 had files changed by other PRs in the same merge batch. The changes
between `b7a0eda19` and `625b5772e` were read against the rulings (by the marking session, not the
Decision Maker). All seven marks stand.

| WP | What changed | Why the mark stands |
|---|---|---|
| IO-24 | IO-37: signature checks and mount trust | The pin is still checked first on every route; IO-37 only refuses more |
| INPUT-11 | Remaps, copilot | The hold assists, both defaults and their ranges are unchanged |
| ADB-07 | Search | `graph.rs` and the registry are unchanged |
| UI-20 | A text field's code | The glyph field generator is unchanged |
| WPART-16 | The atlas is drawn (WPART-42) | The MHLD and MHAT code is unchanged |
| TERR-10 | A fade flag on foliage types' draws | The removal key and guid are unchanged |
| POST-33 | The crate's module list | The study's code is unchanged |

The tests of `euc_input`, `euc_asset_db` and `euc_io` passed there; the other crates rest on the batch's
gate.
