# POP-23: second review, of the mends (2026-12-29)

Decision Maker (delegated by the project owner). Read: `/tmp/char/pop23-mends.diff`, the new tests, the staged
documents and `/tmp/char/pop23-trips-figures.txt`. Nothing was built or run.

**Verdict: accepted. Commit it once the suites that now run have passed and the two lines below are in the documents.
No further look by me is needed, unless a suite fails or a figure moves. The package stays `review`; a person marks it
done.**

## Before the commit, documents only

1. **The build spec still advises what the guide no longer does.** In "Limits to write down": "To keep it, take it, or
   send it again to where it is." Make it "To keep it longer, take it", with the guide's reason.
2. **One limit is missing.** A new order is planned only while the line is far enough off (`may_draw_anew`): 12 m and
   the car's length at a stand, more at speed. So a car that stands nearer to its line, or is called there, cannot
   take a place in that street any more, not by `plan_beside` either: it drives on and comes round. Write it in both
   specs and the guide. It is the rule of step 5 and need not change.

## The mends

| | Verdict |
|---|---|
| M1 | Right. Past the place counts however far, and the tests hold both ways to it: called at speed, and 18 m long behind a junction |
| M2 | Right, and `crashed` with it is an improvement: a hook now sees the same world in both. The test reads activity and start from the record |
| M3 | Right. That it was hardly a part of the given up (12 % for 13) settles that question; I had said that I could not show it |
| M4 | Right, and wider than my text for a good reason. See below |
| S1 | Right, and the wider form too |

**The five places where you differ from my text**

1. *Both hooks after `with_live`*: accepted.
2. *No needed change with the place less than 15 m ahead*: accepted. It cannot shut a car in: `stop_short_m` still
   holds, so the car stands no later than where its change must begin, and that is there, for it is within 15 m. My
   "while it stands" left the second before it counts as there open; you found that and I had not.
3. *`plan_beside`*: accepted. It has no turn, stays before the line and on the car's own side, so it can neither lock
   nor skip a junction. The figures for "behind" hold for a car at speed too: with the place 4 m behind it stands 24 m
   past.
4. *Five seconds more in `it_stops_and_waits`*: accepted. The place had become "here" by S1, and what the test shows
   is the same.
5. *20 m at 58 km/h, and not 32*: accepted, it is measured. I had taken the rule's 3 m/s² for what the model does.

**The nine cars that stop where two of three lanes end** are the test that I had listed as not worked through. Good.

**Figures.** 0.88 and 0.81 are over their limits of 0.85 and 0.75. Given up at most 12 %, so at least 80 % `There`
holds everywhere. The longest stand is 92 s. The tables and both specs agree with the file. The file's one failed test
is the one of point 4, from before its five seconds; the final run must show all 22.

**Question 3.** 96 of 120 is worse than I thought, and it is older than this package. It is in the limits and in
POP-14. A game meets it whenever somebody stands in the road near a lane that ends. So name it when POP-14 is
expanded: it goes first there.

## After the runs

- The bench table was taken before the mends. If `bench_trips` or one of the others differs from it, put the new
  figures in.
- If the 250-car towns or a hash of a town without trips differ from what is written, do not commit; send me the
  figures.

## Not checked

- Nothing was run by me. That each test failed on the old code is your word.
- Small, and left: a trip whose sixth plan in vain is one of `plan_beside` ends as `GaveUp` with its place 20 m ahead.
  That follows D6 and is rare.
