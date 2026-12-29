# POP-15, cars change lanes: review as built (2026-12-28)

Decision Maker (delegated by the project owner). Read: `5aeb860e` on `trees`. Nothing was built or run there; the
metres below come from small models of my own (boxes and the car-following rule), not from the engine.

**Verdict: approved after M1, M2 and S1.** M1 leaves cars standing for good on a street that loses two lanes. M2 lets
bodies touch when a long one goes round a standing one. S1 is small and closes a lock that I meant to have closed.
The rest is notes. The status stays `review`; a person marks it done.

Lines are in `engine/crates/game-ai/euc_population/src/traffic.rs` unless a file is named.

## Must be done

### M1. A car that needs two changes can be lost after the first

`note_needs` (894) takes only cars with `change.is_none()`, and `begun` sets `stop_short_m` to infinity (2178). So
nothing slows a car for its second place while it makes its first change. `move_to` asks only that this change fits.

- A 4.5 m car that stands at its place, two lanes to cross, both ending: it leaves the first change at 5.9 m/s with
  3.0 m left to its last place, and needs 5.9 m to stop. A 12 m one: 7.5 m/s, 3.0 m left, 9.5 m needed.
- `note_needs` then sets `stays` (917). It drives to the end, stands there for good, and counts as the end of the
  lane for those behind. This is the ordinary case and not a rare one: every car that starts from standing does it.
- No test drives such a street. `THREE_ONE_WAY` is used only by unit tests and by `two_go_for_one_gap`.

**Do both halves. The first alone makes a new lock.**

1. A changing car that still has a `need` is in `needy` too, so that it slows for its next place during the change.
   While it changes, its stop is at `left_m`, without `SPARE_M`. With the spare metre kept, a driver with a least gap
   of 0.5 m stops exactly where its change would end and stands between the lanes for ever.
2. A needed change with `count > 1` begins only if this change, the body, `changes_m(count - 1)` and the driver's
   least gap fit before the end. Without it, a car that begins at 8 m/s with 48 m left stops 3 m short of the end of
   its change, for ever. If it does not fit, the car slows for its place and the change it needs gets shorter.
   From its standing place it always fits, with 1 m over.

**Test.** `THREE_ONE_WAY` into one lane that goes on, cars in all three, bodies of 4.5 and 12 m, least gaps of 0.5
and 2 m, thin and full. All get through; none given up, none at the end, none stands in a change for more than 60 s
with nobody ahead. It must fail at `5aeb860e`. If the two waiting rows lock each other for another reason, tell me the
numbers and do not widen a limit.

### M2. The car behind does not see a long one that is past the car ahead

`next_on`, `last_on`, `ahead_on` and `fits` take the car with the nearest **front** and use that car's back. Let O
stand, and let a long X go round it. Once X's front is past O's front, the next car Y on the old lane has O as its
lead. X's back is still behind O's, and only part of the way over. Y drives up to O and into X's side.

Room between Y and X's side, X 2.5 m wide and begun from standing; below 0 they touch:

| X | Y a car, least gap 2 m | Y a lorry, 2 m | Y a car, 0.5 m | Y a lorry, 0.5 m |
|---|---|---|---|---|
| 12 m | 1.01 | 0.66 | 0.73 | 0.38 |
| 15 m | 0.58 | 0.23 | 0.27 | -0.08 |
| 16 m | 0.43 | 0.08 | 0.13 | -0.22 |
| 18 m | 0.16 | -0.19 | -0.13 | -0.48 |
| 20 m | -0.08 | -0.43 | -0.36 | -0.71 |
| 25 m | -0.59 | -0.94 | -0.83 | -1.18 |

Bodies of 1 to 25 m are allowed. The towns have none over 15 m, and their boxes are 1.8 m wide, so they cannot show it.

**Do.** The lead is the one with the nearest **back** among those whose front is ahead, both lanes of a changer
counted. Look on past the first entry only while a longer body could still reach back nearer: the longest body in the
flow is the bound, so a flow of short cars pays one more look at most. Say it once, in one helper, and use it in all
four. `asked` may keep the nearest front if the car it lets in still follows by the helper; say so in a comment.

**Test.** Two lanes, O stands, X of 25 m goes round it from standing, Y 2.5 m wide behind. Real widths in the boxes.
Once X goes through, and once X is stopped by a car on the new lane with its front just past O. Nobody touches, and Y
goes on after X is over. It must fail at `5aeb860e`.

## Should be done, in the same go

### S1. A changer that is far from its line does not hold its old line

`list_joining` leaves out a car whose line is further than it looks (1403). Standing, that is about 12 m at
1.5 m/s². A car behind it on the old lane that pulls away harder looks further, 48 m at 6 m/s². It is listed and not
held, so it claims its way and is promised room while it is stuck behind the changer. That stops the other arms.
This is the lock that the rule "a changer holds both its lines" was for.

The default driver hardly reaches it, so no town shows it. **Do:** a car with `beside` is listed up to its first line
however far it is. **Test:** a changer stands 20 to 25 m from its line, one with 6 m/s² behind it on the old lane; the
one behind claims nothing and another arm goes.

## Can be written down or filed

- **N1, the edge of what is loaded.** While the next cell is not loaded every lane ends, so nobody has a need. When it
  loads, a car in the last metres of a lane that ends is already past its place. It is given up and stands until it is
  unseen. Write it as a limit in "Built"; no WP now.
- **N2, density bench.** See the answer below. File it if the cheap step does not bring it down.
- **N3, `open_s`** adds up and only a change clears it. Harmless while nobody is given up. Say it in its comment.
- **N4, unfair.** One that asks between two others may wait for the nearer one first. It is in your limits; right.
- **N5,** the doc comment of `come_on` in `traffic_vehicles.rs` has one line that is far too long. Wrap it.

## The five places you named

| Place | What I found |
|---|---|
| Two that ask on both sides of one lane | No lock. The nearest back is let in first, then the other. `open_s` counts only for the one let in. Two for one gap in one tick: the id decides. |
| An asker whose lane or junction unloads | No lock. `let_in` asks for a `need`, and `asks` is cleared in the same step. Its lane and the one beside are in one chunk, so they go together. Only N1. |
| A changer held at a line | Right when it is listed: both lines are held, and those behind claim nothing. Not when it is far from the line: S1. |
| A long body across two pieces | `move_to`, the covers and `back_beside` are right over a cell edge. The search for the lead is not: M2. |
| Letting in, and the claims of a junction | Right. It asks only if that leaves the promised room, and who lets in must stand clear of the junction. |

Also right: following the old lead until 0.9 of the way; passing one that is 0.9 out, as its curve is fixed in place;
both directions in `may_begin`, with the covers of other changers; starting and keeping to let in (2 and 3 m/s², 1 m);
the state hash; the draw. The docs, POP-23 and the pictures say what I ruled.

## Your questions

- **Car 20: the rule working, not a fault.** While it could still have stopped, car 16 was between it and the asker,
  and a car must not brake for one that is not next to it. No change.
- **"In a row" cannot fail in the control:** accepted. The other three do, and one that fails is enough.
  All limits stay as they are.
- **Density, 0.231 ms: accepted for this WP, not explained yet.** It is well under the target of 0.5 ms. But 0.016 to
  0.031 ms is five to ten times what the same 150 cars add in their own bench. My guess, not measured:
  `to_change_m` and `needs` are now worked out for each slot that is tried. **Do** move them behind the cheaper checks
  (unseen, room), measure once, and write the number. If it is still over 0.21, file it with the number.
- **The one tick of 2.9 ms:** time it three times more with M1 and M2 in. If it comes back, it is ours and I want to
  see it. If not, write "once, not repeated".
- **Seed 7, least by a car 11 to 6:** accepted, the limit holds. **142 s with every arm green:** accepted, as a
  number to know.
- **The 72 runs from before the last edits** would have been fine for edits to tests only. M1, M2 and S1 change how
  cars drive, so they are run again.

## To run again after the fixes

The whole `euc_population` suite in release with all features and once in debug; seeds 7, 8 and 9; the new grid with
24 seeds and 3 kinds; `a_full_street_lets_them_in`; the benches; the determinism double run; then the usual gate.
No limit moves without asking me. I need not see it again if all of these hold and both new tests fail at `5aeb860e`;
send me only what differs.

## Not checked

I ran nothing in the engine, so your numbers are taken as given. The workspace clippy and debug suite were still
running when you wrote. M2 has no run in the engine behind it: if its test does not fail at `5aeb860e`, stop and tell
me what kept them apart.
