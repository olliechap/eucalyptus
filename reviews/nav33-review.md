# NAV-33 review: short cuts keep off dear ground

2027-01-02

From the Decision Maker, delegated by the project owner. Read: `/tmp/char/nav33.diff`, which is the same as the
uncommitted change in `/home/claude/pop31`; `path.rs`, `crowd.rs`, `flow.rs`, the tests in `narrow.rs`. Nothing of the
engine was built or run; all figures are yours. What I say about the code is found by reading.

**Verdict: approved once S1 to S4 are done and the dependents' tests pass. I agree with the three parts, and with
NAV-35 as a package of its own. No second review, unless S2 finds agents that are stuck or S1 moves a figure by
much.** The text for both packages is in `reviews/nav33-ruling.md`.

## What must change

**S1. Count the metres with the height.** `cost_along` uses `dist_xz` for the length. The old `cut_across` used the
distance with the height, and so does the search (`expand`, `.length()`). So on floors of one cost with slopes or
stairs the cut is now judged by another measure than before, and than the plan. Use `(*b - *a).length() * (to - at)`
in the sum. The tests for which polygon the way is over stay on the ground plane. Correct the doc comment ("metres on
the ground plane").

**S2. Measure faster agents, and fewer ticks a second.** Part (3) acts only within 0.05 m of the corner. An agent at
3.5 m/s and 60 ticks a second already goes 0.058 m in a tick, at 7 m/s and 30 ticks 0.23 m. It can step over that
circle again and again, and stay in the same polygon, so that `advance` does not ask for a cut either. I have not
shown that this happens. Your 1,469 walks seem to be at the default 3.5 m/s and 60 ticks, and there nobody was stuck.
Run the random floors at 1.5, 3.5 and 7 m/s, with 30 and 60 ticks. If one is stuck, widen the circle for the cut alone
to what the agent goes in a tick (`steer` has no `dt`, so it has to be given one). Do not widen the circle that
chooses the next corner. Run the test itself at one more speed.

**S3. The control for part (3) alone,** which you say you have not run. If `a_walk_costs_what_its_plan_does` passes
without part (3), the test does not hold it: take a start and a goal of a walk that was stuck and add them by hand.

**S4. The texts.** Implementation status in the module spec, `progress.md`, the sentence in the guide, and **Built,
and what differs** with your figures, the 9 dear walks and their cause, and the deepest walk of each hand map.

## What should change

- **N1.** `cut_across` works out the cost of the old way again for each `k`. It is the same each time. Do it once,
  after the first portal is found. It matters more now, since an agent held at a corner in a press asks in every tick.
- **N2.** `steer` asks "within 0.05 m of a corner" twice in a row. Name the distance once.
- **N3.** Add the test `a_short_cut_takes_dear_ground_that_pays` from the ruling. Without it a ban on all dear ground
  would pass both new tests, and the rule by cost is the choice that this package makes.
- **N4.** Assert the mean in `a_walk_costs_what_its_plan_does`: at most 1.0. You have it already as a printed line.
  Old 1.135, new 0.926, so it tells the two apart better than the worst walk does.

## Your questions

**Followers: package or here?** A package, NAV-35. The faults are older, lie in other code (`flow.rs`), and mending
them changes where every follower goes, so goldens may move. Your cause for (a) is right by reading: `hop` takes
`(way.out - pos).length() * here + way.cost`, and `way.out` is the middle of the edge. Leaving the 32 m case out of
the followers' part, with the comment, is right. The comment names NAV-35, so file it in the same change.

**The overshoot past a corner.** Not worth a package of its own: 9 walks of 1,469 cost over 1.15, the worst 1.67, and
all arrive. It is the same question as NAV-35 (an agent a little way into dear ground should step out by the short
way), so it is a last, optional step there. S2's figures at 7 m/s may change that: the overshoot grows with about the
square of the speed (an estimate). Tell me if over 1 walk in 20 is dear at 7 m/s.

**The test limits.** Sound.

| Limit | New | Old | |
|---|---|---|---|
| At most 1 walk in 20 over 1.15 | 0.6 % | about 25 % | Far from both |
| None over 2 | worst 1.67 | worst 2.87 | Weak alone, since few old walks pass 2. Keep it as a guard, with N4 |
| Under 0.8 m deep | "under 0.8" | up to 8.6 m | Write down the real figure. If it is over 0.7, set the limit to 1.0: the old one fails by far either way |

The seeds are fixed, so none of them can fail by chance. "Cheapest within 0.1 m" is lenient, and the same for the plan
and the walk, so it is fair.

**Can (1) to (3) make an agent swing?** Not between two ways, by reading. Neither a line nor a cut ever adds a polygon
to the corridor, a cut takes at least one out, and only `advance` puts any in front. So a standing agent cannot be
sent to and fro between the two rules, although a line may cost 0.1 % more. A line that is refused now and taken later
changes the course once. What can still swing is an agent near a corner for which no cut is found: the polygon that it
is in borders none of the polygons that the cut looks at (the corridor's first eight), or it steps over the circle
(S2).

**Lose a link?** No. `cut_across` looks no further than the polygon where the next link starts and takes out only
steps before it. `optimise_visibility` stops at the same polygon, as before. In `steer` the corners are read again
after a cut, and the link's direction after that.

**Floors with one cost.** (1) is exactly as before: no polygon is dearer than the cheapest, so nothing is measured.
(2) is as before but for S1 and the rounding of `f32`, which can only decide between ways of the same length. (3) is
new there too: it can cut at a corner a few ticks before `advance` would. It is strictly shorter, so I expect no harm,
but it can move a golden with a crowd in it. Say which, if one moves.

**Zero, endless or bad costs.** `QueryFilter::cost` gives 1 for them, so the sums cannot become NaN.

## What you got wrong, and what I did

- "`sees` wants every polygon as cheap as the cheapest" is true, but the cheapest is that of all areas the filter
  allows, whether they are on the map or not. With a road at 0.5 no follower on plain ground ever goes straight to its
  goal at sight. They follow the field, which is safe, so it is no fault to mend here. Write it in **Built**.
- "So no cost to be seen" holds for that bench. Two runs each cannot show a few per cent. It is enough here, since the
  limit is 5 % and the new figures are not above the old ones.
- My outline asked for a test of cost "as `cut_across` does since NAV-30". It did not do that: it compared lengths,
  with a ban on dearer ground. Your change is the first that compares cost, and it is better than what I asked for in
  NAV-30. That ban is also why an agent in mud could stay at its corner: a cut that began in mud was never allowed.

## What next

S1 to S4, N1 to N4. Then the old figures and controls again on the final code, the dependents, `cargo run -p xtask --
ci --affected --test-jobs 4`, NAV-33 to `review`, NAV-35 filed as `todo`.

## Not checked

- That an agent can step over the 0.05 m circle for ever (S2). It follows from the code and the step lengths, not from
  a run.
- The dependents' tests and goldens, which have not run.
- The four traced walks and the two faults of the followers, beyond the line in `hop`.
