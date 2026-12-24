# Phase 5 batch 1 ruling: builder questions (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6` at high effort, as the project's instructions now name. Read at `f9fbeef`;
nothing was built or run, so read counts and timings are the builders'.

Before the merge gate: fixes 2, 6a and 8, each a follow-up commit named for its WP. Filed: UI-39,
IO-39.

1. **INPUT-21, lone shift: keep.** It is the only built way to reach and hold RB with one hand. The
   cost is that holding LB for over 0.25 s before the first other input presses RB. Add that
   hesitation to the person check.
2. **INPUT-21, Start and Select: fix in this batch.** Add `(Select, Start)` to the buttons of
   `ControlRemap::one_handed`, so LB + Select reads as Start and RB + Start as Select. This extends
   point 18 of the INPUT-11 ruling.
3. **INPUT-22, copilot off: keep.** Ignoring a second pad would break players who swap pads. Merging
   is also right without a copilot: before, one pad's release let go of the other's button. The pull
   request states this behaviour change. INPUT-12's scope says a waiting copilot row takes a free pad
   before join-on-press does.
4. **TILE-19, chunk order: keep row-major, no WP.** It costs fewer reads in 16 of 20 counts and ties
   in one. The worst case is 395 reads against 247 over 4,800 frames, too few to justify `MTCH`
   version 2. For wide layers, 64-cell chunks nearly close the gap (136 against 124); `big-maps.md`
   says so. The limit is bytes per chunk row against `io.coalesce_gap_kb`, not width alone. TILE-18
   reruns the table at its sizes and proposes version 2 only if reads arrive late.
5. **TILE-19, World budget: file IO-39.** `IoSettings::budget_key` returns `None` for World alone.
   The default pool gives World 512 MB, so only small pools are affected, and charging is opt-in.
6. **UI-35, stale sizes.** The locale fix belongs in UI-35: without it the audit judges a layout the
   player never sees, and 10 to 13 ms is well inside 100 ms.
   - **6a. `set_viewport`: fix in this batch.** Call `remeasure_all()` only when the scale changes,
     since games may call it every frame.
   - **6b. Labels: file UI-39**, because it can change pictures.
7. **UI-35, second locale: no table, no WP.** The UI-11 ruling keeps only English UI strings in the
   engine. Tests cover switching, and games audit their own tables with `UiTree::loc_audit`.
8. **UI-36, other regions: accept, fix in this batch.** In `match_locale` only, for each preferred
   tag in order: its CLDR chain first, then a table with the same language and likely script, the
   first in tag order, returning the table's tag. `set_locale` stays strict.

All six WPs stay at `review`. Existing person checks stand.
