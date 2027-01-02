# NAV-33 second review: short cuts keep off dear ground

2027-01-02

From the Decision Maker, delegated by the project owner. Read: the uncommitted change in `/home/claude/pop31`
(`path.rs`, `narrow.rs`), with `query.rs` and `crowd.rs` around it. Nothing of the engine was built or run. I ran one
small model of an agent on a line, outside the repository. All other figures are yours.

**Verdict: approved once S1 is done, the figures are taken again on the final code, and the dependents pass. A and B
are right, and so is taking the change in `steer` out. No third review, unless S1 brings back stuck agents or a golden
moves.** The package text is amended in `reviews/nav33-ruling.md`, with NAV-36 for 7 m/s.

My S2 found the right case and proposed the wrong cure. A wider circle would have hidden what A and B mend.

## What must change

**S1. A limit in metres on "the same cost".** 1.001 is a share of the whole way up to the goal. On your 48 m floors
that is a few centimetres. On a way of 1 km it is a metre, and the cut now takes ties on floors of one cost too, where
until now it had to be strictly shorter. So an agent on plain ground may turn off into a way up to a metre longer, at
each polygon that it slides into. Put the rule in one function for all three places: no dearer means at most `1.001 *
old` and at most `old + 0.05`. Rounding stays far below that: I estimate about a millimetre at 1 km.

## What should change

- **N1. Put the old way back without a loop.** See "Can it grow" below. When the jump is refused, do not take `(0, 0)`
  but the last visited polygon `i` whose first place `j` in the corridor is not after `i`. For A to M that is still
  `(0, 0)`. For M back to A it is `(1, 1)`, which gives the old corridor straight away. If you leave it as it is, say
  in the comment that `cut_across` takes the loop out again.
- **N2. `j > i` misses a case.** In one tick an agent can cross two polygons, A, X, C, where its way was A, B, C. Then
  `i` and `j` are both 2 and B is dropped without a price. Compare the polygons and not the places: something is
  skipped when a polygon of `self.polys[..j]` is not in `visited`. It is rare, and fast agents at tile corners are
  where it happens.
- **N3. A test with a link,** `a_way_round_mud_keeps_its_link` in the ruling. I found no fault by reading, but no test
  has mud and a link together.
- **N4. Look at the walk of 2.39.** One in 17,736, but it is over the limit of your own test, which passes because its
  seed is fixed. Trace it, and write the cause into **Built**. If it is a new kind of fault, tell me.
- **N5.** `visited.first() == self.polys.first()` is always true, since the walk starts at `self.polys[0]`. Leave it
  out.

## What you asked me to look for

**Can the corridor grow?** It gets a loop for a moment, and the cut takes it out.

| Step | Corridor |
|---|---|
| The way goes round M to a goal in it | A, B, C, M |
| The agent grazes M; the jump is refused | M, A, B, C, M |
| It steps back to A. The search takes the last M, the jump is refused again | A, M, A, B, C, M |
| `cut_across`: A borders B, and the cut is no dearer | A, B, C, M |

So growth is held by the tie rule of another function, which looks at the first eight polygons only. With two or three
polygons crossed in a tick that is enough. With six or more it would not be. I found no way to endless growth with
real steps, and your test's limit of 6 watches it. N1 takes the dependence away.

**Can it flip between A's two choices?** No. The jump drops the cheap polygons, so from then on there is nothing to go
back to: it is made once. Keeping the old way is asked again in every tick while the agent is in the mud, but it is
then walking back to the edge, which makes the jump dearer and not cheaper. A push by others can turn the choice once.

**Links.** Safe. `found` looks no further than the polygon where the next link starts. What is put in front are plain
portals, and the steps from `j` on are kept as they are, the link and its direction among them. The prices go up to
the link's start. If the link has lost an end, `leg_end` gives none and the old behaviour stands.

**Floors of one cost.**

- The line and the merge are exactly as before: no polygon is cheaper than another, so neither is priced.
- The cut is different. It takes ties (S1), and it counts in `f32`. `many_ways_only_get_shorter` allows 0.02 m a tick
  and passes on 48 m. It would not see the metre at 1 km.

A golden with a crowd may move by this. Say which.

**Storeys and spiral stairs.** Sound by reading. `cost_along` goes through the corridor in order, and its look at
later polygons stops at the first one that the way is not over at that point. To reach another storey it would need a
whole turn of polygons that all lie over the same point. Two polygons that follow each other share an edge and do not
lie over each other. There is one weak place: if the way is lost by a rounding error, the loop runs on to whichever
later polygon lies over the point, or to the last one, and charges the rest there. The 0.02 m on the way in guards
against it. I see no case that gets past that, and the result would be a wrong price, not a crash.

**Time.** An agent in the mud prices two whole ways in every tick, and each price grows with the polygons up to the
goal. +0.7 % in the bench is fine. The bench has short ways. If a long way through mud ever shows in a profile, this
is the place.

## 7 m/s: a package of its own, NAV-36

It is real, and it is not mud. I think it is mostly the goal and not the corners. `toward` slows down over the last
two radii, 0.8 m, at any speed, and at 10 m/s² an agent at 7 m/s needs 2.45 m. My model of that rule, on a line of 20
m without corners:

| Speed | Walked, times the way | Past the goal |
|---|---|---|
| 1.5 m/s | 0.99 | 0 |
| 3.5 m/s | 0.99 | 0 |
| 7 m/s | 1.24 | 1.7 m |
| 7 m/s, braking in time | 1.00 | 0 |

Your mean is 1.19 on bare floors, where the way is a straight line, so this explains most of it. NAV-36 is small, and
it shows in every game with agents that run. NAV-33 has one line on it in its limits. Your 7 m/s figures go into
**Built** with that cause marked as a model's, until NAV-36 shows it.

## The rest

- **The figures** are convincing: one seed to tune, two to check, 28 stuck to none, 1,864 dear walks of 5,884 to 75 of
  17,736. Write into **Built** that seed 11 was measured with the change in `steer` still in, or run it again after
  S1, which is better.
- **The test limits** (1 in 30, mean 1.0, 6 polygons, 0.8 m) are sound. I asked for the real deepest figure of the
  hand maps. It still goes into **Built**.
- **NAV-35** is now about followers only. Your A does what its last step was for.

## What next

S1, then N1 to N5. The random floors again on all three seeds at 1.5 and 3.5 m/s, `bench_crowd_1000`, the controls,
the dependents, `cargo run -p xtask -- ci --affected --test-jobs 4`. File NAV-35 and NAV-36 as `todo`, and set NAV-33
to `review`.

## Not checked

- The dependents and the goldens, which were still running.
- That corners play no large part at 7 m/s. The model has none.
- The loop of six or more polygons in a tick, and the case of N2, in a run. Both follow from the code.
