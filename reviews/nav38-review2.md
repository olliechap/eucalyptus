# NAV-38 second review: the press at the mud

2027-01-02

From the Decision Maker, delegated by the project owner. Read: `/tmp/char/nav38b.diff`, and `crowd.rs` around it at
c1adaa38. Nothing of the engine was built or run. All figures are yours.

**Verdict: approved, to merge with NAV-35 and NAV-36, once S1 and S2 are done and the dependents pass. The rule for an
agent that is held up is right, and so is its 0.3 s. No third review, unless S2 goes against it.**

You found with this run what neither of us had seen by reading: I asked for walls and avoidance because of the aim
past the edge, and the harm lay in the press. 170 more jams in 64,000 walks, four standard errors, is a real fault,
and taking the parts apart shows where it comes from.

## What must change

**S1. 0.3 s is too short for a fast or a slow-starting agent.** From rest an agent needs `0.5 * speed / acceleration`
to reach half its speed. At the default that is 0.18 s. At 7 m/s it is 0.35 s, and with an acceleration of 2 m/s² at
3.5 m/s 0.88 s. Such an agent counts as held up while it only sets off or turns, and goes along inside the mud for
that time. Use the longer of 0.3 s and `0.75 * speed / acceleration`. At the default that is still 0.3 s, so no figure
of yours moves. Then let one start of `an_agent_steps_out_of_the_mud_first` run with an acceleration of 2 m/s², with
its own limit on the cost.

**S2. The followers on as many seeds as the own paths.** 220 against 245 on 20 seeds is +1.25 a seed with a standard
error of 1.29. That does not show harm, and it does not show that there is none: +3 a seed would still fit, which is a
quarter more jams. The own paths had 40 seeds. Run seeds 21 to 40 for the followers too, old and new. If the
difference over all 40 is within two standard errors, merge and write it down as it is. If it is above, stop and tell
me.

## What should change

- **N1. Keep the press as a measurement in the tree.** You are right that a single press is too chaotic for a test.
  But the rule has no guard now, and NAV-32 and NAV-37 will both change what it depends on. Put the run into
  `narrow.rs` as an ignored test, `measure_a_press_at_the_mud`: seeds from the environment or a constant, it prints
  the jams for own paths and followers. It asserts nothing. Its figures and those of the control go into **Built**.
- **N2. The guide line of S3** still has to come, as you say.
- **N3. The sums in the text** were taken before the last changes. Say so beside them, and add seed 23 on the final
  code. It is in the text below.

`goal_next` without a test of its own is fine.

## What I checked in the code, by reading

- **When `held_s` counts.** It compares the speed and the wish of the same tick. Whoever stands at its goal, waits for
  a path or is on a link wishes for nothing, so it stays at 0. It is the agent's own, so the order and the workers do
  not matter.
- **On and off.** A held agent that gets loose steps out again at once. In a press that can change every 0.3 s. It is
  the same choice between two ways that both lead to its corner, so it cannot swing for ever by itself; your followers
  with avoidance off agree.
- **Price and walk** differ for an agent that is held: it is priced as if it stepped out. Your run with the pricing
  and without the steering gave 172 jams against 181, so that does no harm.
- **`out_of`.** It never makes an agent faster than before, and at a distance of nothing it gives nothing.
- **Arriving.** A follower within its arrive radius arrives now while its next aim is a step out, as an own path does.

## The two worst walks

Both causes are accepted, and neither is to be mended here.

- **The follower** is the field's way by the middles of the edges. That is in the limits already.
- **The own path** runs on for 0.6 m after the step out, which is just what an agent at 3.5 m/s and 10 m/s² needs to
  stop. So a strip of road narrower than that cannot be used at full speed. It belongs to NAV-37: a step out is a
  sharp corner. The same goes for the follower that ran 2.1 m wide of a goal to the side. Add both cases to NAV-37's
  "to settle".

For NAV-32, one sentence in its scope: with walls and mud, 362 of 64,000 agents with a path of their own never got
within 3 m of their goal in 40 s, before any of these packages.

---

## The package text

In NAV-38 itself two places change. At the end of step 3 of **What**:

> An agent that is held up by others does not step out: one that has gone at under half the speed it wants for the
longer of 0.3 s and three quarters of its speed over its acceleration. It goes straight to its corner. A press gets
loose by those who go round it on the mud.

And in **Limits**:

> - A strip of cheap ground that is narrower than an agent needs to stop, 0.6 m at 3.5 m/s, is run over (NAV-37).

The row for the new test:

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_step_out_brakes_for_the_goal_behind_it` | At 7 m/s, with the goal 0.6 m past the edge: under 0.5 m past it, and it arrives. For an own path and a follower | The braking left out |

**Built, and what differs.** As written, with these points. Places in angle brackets are for figures that I do not
have.

- **No exemption at the edge.** The outline had 0.02 m within which an agent counts as out. It would have stayed in
  the mud there. The gain goes to nothing at the edge by itself.
- **The search's first step** was not in the outline. Without it an own path from (20, 19.50) costs 28.2, where the
  best way is about 20. `NavHierarchy` searches from each of its nodes, so its costs fall by this at each node in dear
  ground.
- **Who is held up does not step out.** This was not in the outline either. With walls, mud and avoidance on, the step
  out made more jams: in a narrow gap the agents that were pushed on to the mud all turned back to the road and stood
  against those who came the other way. 40 agents at 3.5 m/s on each of 40 maps a seed; a jam is an agent that never
  came within 3 m of its goal in 40 s:

| | Seeds | Walks | NAV-33 | Now | Difference a seed, standard error |
|---|---|---|---|---|---|
| Own paths, without this rule | 1 to 40 | 64,000 | 362 | 532 | +4.25, 1.07 |
| Own paths | 1 to 40 | 64,000 | 362 | 331 | -0.78, 0.82 |
| Followers | 1 to 20 | 32,000 | 220 | 245 | +1.25, 1.29 |
| Followers | 1 to 40 | 64,000 | <n> | <n> | <d>, <e> |

  Over 20 of these seeds, own paths: 181 on NAV-33, 181 with NAV-36 and with NAV-35, 172 with the prices of this
  package only, 255 with its steering too. Seeds 21 to 40 were not used to choose the rule. Without the 0.3 s there
  were fewer jams still, 137, but a follower with avoidance off went to and fro for ever, and a walk from rest cost
  more. A single press is too chaotic for a test, so `measure_a_press_at_the_mud` prints the figures and asserts
  nothing.
- **Followers cut the mud's corners** and so have their own limits in the test: 0.85 to 1.02 m in the mud for each
  corner, 0.05 to 0.29 m deep. Own paths are at most 0.12 m over the way out, and come in again at most 0.04 m deep.

| Start | Best way, about | Own path | Follower |
|---|---|---|---|
| (10.10, 5) | 43 | 43.3 to 43.8 | 47.7 to 49.4 |
| (10.50, 5) | 45 | 45.0 to 46.1 | 49.9 to 51.8 |
| (12, 19.90) | 26 | 26.3 to 26.6 | 29.2 to 30.1 |
| (20, 19.50) | 20 | 20.3 to 21.0 | 23.1 to 23.8 |

  Random floors of 48 m with 8 patches of mud, avoidance off, by the mesh's own areas. "Before" is NAV-33. Who was
  stuck before is not in the sums. The first two rows were taken before the rule for who is held up, the braking for a
  goal behind the edge and the arriving from the mud; the others on the code with them.

| | Walks | Sum before | Sum now | Stuck before, now |
|---|---|---|---|---|
| Followers, four pairs of seed and speed | 6,400 | 226,064 | 211,989 | 50, 0 |
| Own paths, 3.5 m/s, seeds 5, 11 and 23 | 4,800 | 170,259 | 163,801 | 0, 0 |
| Followers, seed 23 | 1,600 | 56,115 | 53,175 | 6, 0 |
| Own paths, seed 23 | 1,600 | 54,806 | 52,742 | 0, 0 |
| Followers, 12 boxes as well, seed 5 | 1,600 | 56,118 | 54,542 | 1, 0 |
| Own paths, 12 boxes as well, seed 5 | 1,600 | 53,246 | 51,421 | 0, 0 |

  In the first row 614 walks are over 1.15 times cheaper and 13 dearer, in the second 305 and 6. With NAV-35 alone the
  first row's sum was 226,969.
- **The two worst walks.** A follower, 23.7 to 42.6: the field counts by the middles of the edges and prices the cheap
  way, a strip between two muds, too high. Before, a long edge's middle priced the bad way out by luck. An own path,
  26.7 to 42.8: two muds lie 0.1 m apart, and the agent steps out into the strip at 3.5 m/s and runs 0.6 m into the
  other.
- **A step out brakes for a goal behind it.** At 7 m/s, with the goal 0.6 m past the edge, 0.05 m past it at most;
  1.80 and 1.84 m with the braking left out. A follower whose goal lies well to the side still ran 2.1 m wide
  (NAV-37).
- **Time to the goal,** median, before and after: followers 7.83 and 7.96 s, with boxes 8.07 and 8.12; own paths 7.76
  and 7.83, with boxes 7.71 and 7.78.
- **By hand** each control in the table fails its test. The narrow mud alone did not show a step out without a price,
  so the ground at 1.2 was added.
- **`bench_crowd_1000`,** 10 runs in turn, against the state before NAV-33, NAV-35, NAV-36 and NAV-38: a shared field
  on one thread 3.078 and 3.127 ms (+1.6 %), own paths 3.913 and 3.979 ms (+1.7 %). On all threads the runs spread by
  0.4 ms and more, too much to compare.

Reviews: `reviews/nav38-review.md` and `reviews/nav38-review2.md`.

---

## What next

S1 and S2, N1 to N3, the dependents, `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin
main`. Then the squash, NAV-35, NAV-36 and NAV-38 to `review`, NAV-37 filed as `todo`, and the PR.

## Not checked

- I took 1,600 walks for each row with one seed, from 40 maps with 40 agents. Put the right figure in if it is
  another.
- The numbers of the seeds in the table of jams: I took 1 to 20 for the first half from your "21 to 40 were not used".
- The dependents and the goldens, which were still running.
