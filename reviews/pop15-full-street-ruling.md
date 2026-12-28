# POP-15: the limit of `a_full_street_lets_them_in` (2026-12-28)

Decision Maker (delegated by the project owner). Read: `13bda084` on `trees`. I ran nothing; the numbers are the
coordinator's.

**Ruling: (a), with a margin. Keep the 1 m. My limit was wrong, not the code. Replace it with the three below.**

**Why the limit was wrong.** It was an estimate from a model of one street, and I said so. Its purpose is that the lane
that ends is not starved. The street settles at exactly one for every three, so "one in four of all" sits on the
settled value with nothing to spare: the first and last cars alone decide it. 40 of 159 passed by the same luck by
which 39 fails.

**The new limits**, in both runs (green for ever, and 12 s in 40):

| Limit | Now |
|---|---|
| After the second car from the lane that ends, never more than **four** from the live lane in a row, up to the end of the run | 3 |
| Over the whole run, at least one in **five** of all that pass is from the lane that ends (`out * 5 >= through`) | 39 of 159, 14 of 56 |
| No car stands for **60 s** (was 180) | 8 s, 32 s |

- Four and not three: three is what it does today, and a limit without a margin brings this question back at the next
  change of a constant. A street where it slips to four still does its job.
- The count over the whole run is looser than before, and the PR says so. The other two are new or stricter, and they
  are what the test is for.
- *Control by hand, again*: nobody lets one in. Each run must fail at least one of the three; say which. If one run
  passes without anybody letting one in, that run shows nothing, and I want to know.

**Not (b).** The metre is `CREEP_M`, for the reason it has everywhere else: the model only nears its standing distance.
A smaller number chosen because this test gives 40 with it would be fitted to the test, and the towns would have to
show again that the 298 s stay mended. It would gain one car in 159.

**The fault behind the 1 m needs a test of its own**, if it has none: one that lets in stands behind the asker, the gap
ahead is not open yet for 20 s, and it lets that car in in every tick until the change begins. It fails with a spare
of 0. A town that happened to show it is not enough.

**The first gap of five does not hold up the new limits, but look at it once.** I expect this, from the code: the first
cars come at speed. A car is asked only after the asker has stood for 2 s, and lets it in only if 2 m/s² is enough. At
10 m/s that is 25 m and the spare, so those that are nearer drive past. Later the lane is slow and the next one can
always stop. That is a guess, not a finding: print the speed and the gap to the asker's back of those five as they pass,
and send it with the review. Each must have been too near to stop at 2 m/s², or have come before the 2 s were over. If
one of them could have stopped and drove on, that is a fault: tell me then, before the review.

In "Built": the old limit, the 39 of 159, why it changed, and the settled pattern of one for every three.
