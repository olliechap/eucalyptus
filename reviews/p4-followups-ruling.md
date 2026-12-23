# ECS-45, ACHT-24, PHYS-51 and VER-69 ruling

2026-12-21. Decision Maker, ruling on Ollie's delegation. Read at branch
`claude/project-thread-tkhq5r`, commits `25c6fe8` (VER-69), `fc13388` (ECS-45), `d410200` (PHYS-51)
and `158ae88` (ACHT-24), against `origin/main` `976cf7bba`. The delegation names Opus 5.5; this
ruling was made by `claude-opus-5-6`, because the session could not start the named version.

## Verdict

All four are accepted for `review` once the edits below are in. A person still marks each `done`.

## Rulings

1. **ECS-45: accepted with `bench_despawn_tracked` past its limit.** The Decision Maker's own runs
   agree with the implementer's: `bench_archetype_move` 143-154 ns before, 52-62 ns after (limit
   120); `bench_despawn_batch` 6.7-6.9 ms before, 3.80-4.00 ms after (limit 4);
   `bench_despawn_tracked` 9.7-10.3 ms before, 5.1-5.4 ms after (limit 4). The "Done when" lets a
   row stay past its limit when its cost is named and brought to a person; this ruling is that step.
   What remains is one virtual swap-remove a column an entity plus the records, so going further is a
   batched despawn API: a WP of its own, filed only if the reference machine misses 4 ms too. No
   limit, target or baseline changes. Both despawn rows are carried to VER-20, and
   `bench_despawn_batch` is described as at its limit, not inside it.
2. **The removal ring's memory, written when tracking starts: accepted.** All of it was reserved
   there already, tracking is opt-in, and the page faults leave the tick.
3. **ACHT-24: accepted.** `Info` a strike, `Review` at `anticheat.tap_strikes` (default 3, 1 to 60)
   in the strike window, never `Restrict`. Counting ticks, not presses, is right: one hitch is one
   event. On harsher links than the soak's, 40,000 ticks on four seeds each, a player with three
   hitches a second gave 0 to 2 `Info` a run (cross-continent with outages), 0 (3% independent
   loss) and 21 to 26 (8% bursty loss, 40 ms jitter), and no `Review`; a default of 1 would be
   wrong. The simulated input-path soak meets "the soak row", and the text must say that is what it
   is. Netcode's 16-tick drop of stale presses (NETC-33) does not change.
4. **PHYS-51: accepted.** `prepare_at` is the WP's first option. A batch prepared for another
   origin still goes in by moving its tree; refusing it would break callers that work today. No
   budget row.
5. **VER-69: accepted.** The check is stronger than before (every tick on two threads, not one
   system of 400), the 60 s give-up only fails the test, and `submitted` is the counter that is
   settled when a step returns.
6. **One pull request for the four: accepted**, one commit each plus this ruling's edits, merged
   with a merge commit so each can be reverted alone, with one full `xtask ci` on the final head.
   A WP that is sent back is dropped rather than holding the others.

## Edits required (all made)

- **D1, ECS-45.** `remove` dropped the removed value in the middle of the move, so a panic in its
  `Drop` left another live entity unreadable. It is now dropped after the locations are right, with
  a test.
- **ACHT-24.** The 15-a-second soak row asserts a bound (one press at most, and only with a run past
  16 ticks) instead of skipping its check; doc comments corrected; the spec's CVars and the setting
  counts updated.
- **PHYS-51.** `prepare_at` says that a moved batch answers with coarser rounding, so peers that must
  agree prepare for the same origin.

## Not this change's

- `World::despawn` has D1's fault on main too: a component whose `Drop` panics leaves the row half
  removed (`Archetype::drop_row`). Noted in ECS-45's Still open.
