# POP-30, virtual trips get their routes in parts: review (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: the staged change on `trees` on top of 2cdeb433, whole,
with the parts of `virtual_sim.rs`, `store.rs` and `plugin.rs` it stands on, against `reviews/nav27-ruling.md`. I ran
nothing: test results, hashes and times are the coordinator's.

**Verdict: accepted, on one condition.** Nothing must be fixed. The unoptimised runs and the determinism run, which
were still going, must pass. S1 to S3 are words; they go in before the commit and need no second review. The work
package goes to `review`, not `done`.

## Must be fixed

None.

## Should be fixed

**S1. `LaneRouter::route` on a kept router drops the search of the queue's head.** Both share the planner and the
trip. A game that asks a kept router for a whole route between two ticks makes the head begin again; if it does so in
every tick, the head never gets there and the queue stands until that trip arrives. Nothing in the engine does this.
*Mend*: one sentence in the comment on `LaneRouter::kept`: "A whole route asked of it drops the search under way; use
a router of your own for others."

**S2. What a game's own `route_part` must do.** If it finds a route and takes nothing from `nodes`, the queue's loop
goes on to the next one, up to 32 whole routes in a tick.
*Mend*: in the comment on `CoarseRouter::route_part`: "One that searches must take what it used, or a step does not
know when to stop."

**S3. A long line.** Population's module spec, "In a town of 2,025 loaded junctions one plan ...", is over 120
characters. Wrap it.

## The benches

**`bench_trips`: accepted, though it is over 5 %.** The bench is the difference between two towns that both run the
whole population tick, so what this package adds to a tick (taking `LaneRoutes` out and putting it back) is in both
and cancels. The code of the cars did not change. `bench_minimal_traffic` times the flow alone, in which nothing
changed either, and it went up by about 2 % too. So I take it, as you do, for the layout of the program. That is a
judgement and not a finding. In all it is about 0.001 ms, against a target of 0.05 and a limit of 0.15.

The new bench is under its target: 0.20 ms against 0.5, the worst tick 0.50 under the limit of 0.8. **The baseline row
is approved** as it stands.

## The differences

- *Tests in a file of their own, and one as a unit test*: accepted.
- *The same trip only if its whole motion is the same*: accepted, and better than my text. My rule would have taken a
  trip that came alive and went back for the same one.
- *Going into the queue takes one of `routes_per_tick`*: accepted. A full queue refuses more than 32 anyway.
- *`LaneRouter` no longer `Clone` and `Copy`*: accepted; `MAX_WAITING` public too.

## What I looked at and found right

- The queue is served before the parallel part, in one thread and in a fixed order, so workers cannot change it.
- A route that is built always gets its user in the same step; one that is not finished gives its place in the cache
  back. So nothing is left behind.
- The head keeps its search only while it is the same trip. If it changed, the next one begins anew. `LanesChanged`
  ends it as "no way", so a town that streams all the time does not hold up the queue.
- The queue is only left at `GoesOn` or with no nodes left, so nobody is passed over.
- A trip with its route late is timed from its own beginning. If that puts its arrival in the past, its next turn
  deals with it as with any that is due.
- Places that are not a number never become a trip, so the comparison of trips cannot fail for ever.
- `population_tick_on_lanes` puts `LaneRoutes` back on every way through.
- The limits are in the module spec, with the 43 of 5,000 that got a route.

## Not checked

I built and ran nothing. The hashes of the game's own router before and after are yours. Whether 600 nodes a tick is
the best number for a real town: the bench has a grid only.
