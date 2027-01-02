# NAV-36 review: a fast agent brakes in time for its goal

2027-01-02

From the Decision Maker, delegated by the project owner. Read: `/tmp/char/nav36.diff`, `crowd.rs` around it, and the
cost code of NAV-33 as committed (937e596f). Nothing of the engine was built or run. I ran two small models on a line
and round one corner, outside the repository; what they say is marked. All other figures are yours.

**Verdict: approved once S1 is done and the bench and the dependents pass. You are right about step 3, and the goal's
own speed is the right answer to it. No second review.** The amended text of NAV-36 and an outline for the corners,
NAV-37, are at the end.

## What I got wrong

Step 3 said that a goal that moves "is run after at full speed as long as it is farther away than that". That is the
same rule as step 2, and it makes a chaser hang back: to run at 5 m/s behind a goal it has to be 1.56 m away from it,
by the root. You measured 1.46. What an agent has to brake from is its speed against the goal, not against the ground.
Your "goal's speed away from the agent, plus the root" says just that.

It is also safe in the other direction. The result is the smaller of today's rule and the new one, so a wrong guess of
the goal's speed can at worst give back today's run past the goal. It can never make an agent faster than it was.

## What must change

**S1. The goal's speed is forgotten too soon.** Your tests set the goal at even intervals. Games do not always. Two
cases, in my model at 7 m/s after 5 m/s and 60 ticks:

| The goal is set every | Gap before | Gap now | With the change below |
|---|---|---|---|
| 1 tick | 0.49 m | 0.49 m | 0.49 m |
| 6 ticks | 0.68 m | 0.68 m | 0.68 m |
| 2 ticks, then 14, and so on | 1.01 m | 2.22 m | 1.01 m |
| 30 ticks (0.5 s) | 1.83 m | 1.83 m | 1.83 m |
| 40 ticks (0.67 s) | 2.29 m | 3.93 m | 2.29 m |
| 60 ticks (1 s) | 3.53 m | 5.29 m | 3.54 m |

- After a short interval the speed lives for 1.5 times that short interval only. So with uneven intervals it is gone
  for most of the time. Keep it for the longer of 1.5 times the last interval and 0.25 s.
- 0.5 s is an interval that a game is likely to choose for its thinking, and it lies exactly on your border, where the
  rounding of `age_s` decides. Put `STANDS_S` at 1 s and a little more, 1.05.

The price is that a chaser whose goal stops dead runs on a little longer, up to what it did before. Add both cases to
`a_chaser_keeps_up_with_what_it_chases` (2 and 14 ticks in turn, and every 60), each with its own limit, since the
goal's place is old by then. Run that test at 30 ticks a second too.

## What should change

- **N1.** One comment for `vel`, as for the fields above it: on the ground plane, zero when it is not known.
- **N2.** Say in the doc comment of `MoveTarget::Direct`, and in the guide where it speaks of moving agents, that an
  agent brakes for a direct target. A game that hands a fast runner one corner after another as direct targets now
  slows down at each, from 2.45 m off at 7 m/s and not from 0.8 m. A way with corners belongs in a path.
- **N3.** In **Built**, give the run past a goal that stops dead while it is chased. It is as before and cannot be
  helped, but a reader will ask.

## What I looked for and did not find

- **A change at the default speed.** With 10 m/s² and a radius of 0.4 m the root is above today's rule for every
  distance up to 3.5 m/s. Your bit for bit run agrees. An agent with a low acceleration does change at any speed, and
  should: it ran past before.
- **A goal off the mesh, or one that cannot be reached.** The corridor ends where it can, and the goal's raw speed
  still counts. So an agent brakes less there than it could. At worst that is today's behaviour.
- **A jump or a flicker.** A goal that jumps is dropped by the limit of twice the agent's speed. One that trembles
  makes the limit go up and down between the two rules, and the acceleration smooths it.
- **Order and workers.** The state is the agent's own and steps once for each update. Nothing depends on the order.
- **No acceleration, or a bad one.** A value of 0 gives a speed of 0; such an agent never moved before either.

## NAV-33 as committed

I read the cost code again, since the look at later polygons has changed. The rule of eight polygons and 1 m is right,
and it is better than the one that I called sound: I had missed that the chain breaks at a polygon that lies behind
already. One weak place is left. When the look finds polygon `m`, the count goes on from `m`, and those between are
not asked again. If the way ran along `m`'s edge early and came to `m` itself only later, the rest would be charged at
the last polygon's price. I made this case up; none of your 17,736 walks shows it. A cure is to keep `k` and take only
the end and the price from `m`. It does not hold up anything. If you touch that function again, do it then.

## Corners taken wide: NAV-37

Worth an outline. 1 walk in 9 at 7 m/s is still over 1.15, and a wall's end costs 1.19 times the way. I asked myself
whether it is quicker to run wide at full speed. It is not, in a model of one right-angled corner with 15 m on each
side and no walls:

| Speed | Corner at | Time | Way | Too wide by |
|---|---|---|---|---|
| 3.5 m/s | full speed | 8.95 s | 1.01 | 0.8 m |
| 7 m/s | full speed | 5.37 s | 1.07 | 3.1 m |
| 7 m/s | 3.5 m/s | 5.27 s | 1.01 | 1.3 m |
| 10 m/s | full speed | 4.88 s | 1.19 | 6.2 m |
| 10 m/s | 3.5 m/s | 4.62 s | 1.02 | 1.7 m |

So slowing down for a corner costs no time and looks better. At 3.5 m/s nothing need change. It comes after NAV-35.

---

## The package texts

### NAV-36 A fast agent brakes in time for its goal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | todo |

**Why.** `toward` in `crowd.rs` slows an agent down over the last two radii before its goal, 0.8 m by default,
whatever its speed. With 10 m/s² an agent at 7 m/s needs 2.45 m to stop. So it runs 1.74 m past its goal and comes
back, and at 10 m/s 4.33 m. On bare floors, 875 of 1,471 walks at 7 m/s were over 1.15 times as long as their plan.

**What.**

1. **Show it in a test first.**
2. **The speed before a goal** is also at most what the agent can still brake from: the root of 2 x 0.8 x its
   acceleration x the distance that is left. The smaller of this and today's rule counts, so a slow agent walks as
   before. It holds for a path's goal, a `Direct` target and a follower's goal, which all go through `toward`.
3. **A goal that runs away** is braked for less: its speed away from the agent is added to the root. Each agent keeps
   how fast its point goal moves (`GoalPace`): how far it went since it was last seen to move, over that time. It is
   nothing when the goal had stood for over 1.05 s, when it went faster than twice the agent, and when it has not
   moved for the longer of 0.25 s and 1.5 times its last interval.

**Tests.** In `euc_nav_build/tests/goals.rs`, at 30 and 60 ticks a second.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_fast_agent_stops_at_its_goal` | At 1.5, 3.5, 7 and 10 m/s, by a path, straight at it and on a shared field: nobody gets over 0.1 m past the arrive radius, and the walk is at most 1.03 times the way | The old rule |
| `a_chaser_keeps_up_with_what_it_chases` | A goal that runs round a circle, set every tick, every 6, 2 and 14 in turn, and every 60: the gap is at most 0.1 m more than by the old rule, as a figure for each case. When the goal stands, the chaser comes to it | The goal's speed left out; the 0.25 s left out |
| `a_goal_that_ran_and_stands_is_braked_for` | Nobody runs past a goal that stood still in time | The speed is never forgotten |

At 1.5 and 3.5 m/s a crowd walks bit for bit as before at the default acceleration. The random floors of NAV-33 at 7
m/s, before and after, are written down. `bench_crowd_1000`: at most 5 % more.

**Limits.**
- A goal that stops dead is run past by who is close behind it, as before.
- A goal that the game sets less often than about once a second is braked for as if it stood each time.
- A way given corner by corner as `Direct` targets is braked for at each corner. Use a path.

**Not in it.** Braking before corners (NAV-37).

### NAV-37 A fast agent slows down for a corner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-35, NAV-36 | todo |

**Scope.** Outline, filed by `reviews/nav36-review.md`; expand before starting. An agent goes to each corner of its
way at full speed and turns there. At 7 m/s and 10 m/s² it goes up to 3 m wide: 161 of 1,471 walks on random floors
are over 1.15 times their plan, and a wall's end costs 1.19 times the way, 1.49 at 10 m/s. A model of one corner says
that slowing down to 3.5 m/s is shorter and no slower. To settle: the speed for a corner, by its angle, the
acceleration and how wide is allowed; two corners close together; followers, who know only their next corner; what it
does in a press at a door. Nothing changes at 3.5 m/s and the default acceleration. Measure the time to the goal
beside the way, and not the way alone.

---

## What next

S1, N1 to N3, then the bench and the dependents with NAV-35 in, as you plan. Put the two texts into the build spec,
with NAV-36 at `review`. If S1 moves the figures at 7 m/s, take them again; those at 1.5 and 3.5 m/s cannot move.

## Not checked

- The gaps in S1 in the engine. My model is a goal on a straight line, without replanning. It gives your circle's 0.50
  m as 0.49, but at 6.5 m/s it has not settled, so I use it for 5 m/s only.
- The corner model against the engine: it has no walls and no mesh.
- The bench, the dependents and the goldens, which have not run.
