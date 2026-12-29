# NAV-27, lane routes and nearest lanes in a large town: review (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: the staged change on `trees` on top of 8cbfe4ba, whole
(`lane_route.rs`, `lane.rs`, the three test files, population's two files, the documents, the two baseline rows),
against `reviews/nav27-ruling.md` and the old search. I ran nothing. Test results, digests, hashes and times are the
coordinator's.

**Verdict: accepted, on two conditions.** Nothing must be fixed. The unoptimised runs and the determinism run, which
were still going, must pass, and S1 to S4 go in before the commit. They are a unit test and words. They need no second
review. The work package goes to `review`, not `done`.

## Must be fixed

None.

## Should be fixed

**S1. The order of equal times has no test.** `Ord for Open` puts the lower node first, and the comment on
`LaneGraph::route` promises that ties break by lane slot. Your extra control shows that nothing holds this: the digest
has no case where it matters. A later change of the heap could then change routes without a red test. *Mend*: none in
the code. *Test*: in the unit tests of `lane_route.rs`, push three entries with the same `f` and the nodes 5, 3, 9:
they come out as 3, 5, 9; and one with a lesser `f` and a higher node comes out before them. *Control*: leave the node
out of the order. It fails.

**S2. "The same graph" is not said where a caller reads it.** The ruling asks for this limit. `go_on` finds another
graph by its revision and slots. If these are equal by chance it goes on, and may give a route that mixes two graphs;
your own test allows that (`may_be`). No panic, which is right. *Mend*: one sentence in the comment on `go_on` ("Give
it the graph that the search began with") and one in the limits of the module spec.

**S3. The limit you found is written too mildly.** The module spec says that a lane is entered once from its beginning
and once by a change, "where that is reached first". A reader cannot see what follows from it. The start counts as the
entry from the beginning (`begin` uses `start * 2`), so a route can never come round to its own first lane from the
beginning. Found by reading: to a place behind the start on the same piece of a street with one lane each way, there
is no route at all, though a way round the block exists. *Mend*: say so in the limits of navigation's module spec and
under "Built, and what differs": "No route is found to a place behind the start on the same piece of lane, unless a
change of lanes leads there; and a lane reached by a change is not tried again from another place (NAV-28)". Correct
the comment on `plan_beside` in `trips.rs` too, which says that a route to a place behind the car leads round the
block: that holds only where there is a second lane.

**S4. Small things in the documents.**

- `progress.md`, first row: a word was lost: "(NAV-08) flying agents (NAV-26) and lane routes". Put a comma after
  "(NAV-08)" and one after "(NAV-26)".
- Navigation's build spec, NAV-06, "Still open": it still lists the missing index for `nearest_lane` ("scans every
  loaded lane") and routing without allocation as not built. Say that NAV-27 did both.
- "Up to 64 bytes for each lane slot" is 48 for the nodes and about 16 for the open list. A `Vec` that grows as chunks
  stream in may hold up to twice what it uses. Write "about 64 bytes, up to twice that while the graph grows", in the
  comment on `LanePlanner` and in the spec.
- The file table names `AGENT.md`. `euc_nav` has none, and none is needed. Take the name out.
- Population's module spec: the two new limits ("In a large town" and "In that town") have a line over 120 characters
  each. Wrap them.

## Your questions

**A work package for the one entry: yes, NAV-28, not now.** You were right to leave the search alone here: this
package promises the same routes to the bit, and a mend changes routes and hashes. Cars live with it: a plan in vain,
a turn at random, and a new plan in the next street. A virtual trip goes direct instead. File this outline in
navigation's build spec:

```markdown
### NAV-28 A lane route that comes back to its own lane

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-27 | todo |

**Scope.** Outline, filed by `reviews/nav27-review.md`; expand before starting. `LaneGraph::route` finds no way to a
place behind the start on the same piece of a one-lane street, because the start takes the node of that lane's
beginning. Give the start a node of its own, so that the lane can be entered again. A test shows the fault first:
`grid(6)`, 30 m back on the same lane.

To settle: how many of NAV-27's 1,154 pairs without a route have one, sorted by this cause and by the other, a lane
reached by a change at a place too far on. Mend the second only if it is found in real streets. Whether any route that
is found today changes: none should. The traffic hashes with trips will change; without trips they must not.
```

**The number goes up by two.** Right, and better than a field of its own. I checked the end: the last number is
`u32::MAX - 1`, its closed mark `u32::MAX`, and the next gives 0, which clears the list and begins at 2. A node made
by growing the list has 0, which no search uses.

**The bounds in a list of their own.** Accepted. The entry goes in `unload` and comes in `insert_chunk` after it, so a
replaced chunk has one; a refused chunk changes nothing.

**`lane_alloc.rs` in `euc_nav`.** Accepted. It covers `begin`, `go_on` and `nearest_lane`.

**The first chunk** is the one with the nearest middle; the ruling said the one with the least possible distance. The
answer cannot differ, as all others are checked after it. Accepted.

**The outliers.** One of 11 ms and one of 2.7 ms in single runs: I take them for the machine, since the same searches
did not repeat them. That is a judgement, not a finding.

**The virtual simulation** is still over its limit with four trips of 2 km in a tick (3.4 ms). As ruled: the limit is
written down, and POP-30 is next.

## What I looked at and found right

- The search is the old one: the same order of ways out and changes, the same sums, the first of equal times stays,
  the same steps on the way back. A time that is not finite was no way before either.
- `begin` drops the old search before it can fail. `go_on` keeps the search only when the nodes run out, counts
  entries that were already closed, and says "no route" if nothing is open even with no nodes left.
- With another graph no index can leave its list: slots are compared first, every lane is taken by `in_slot`, ways out
  by `get`.
- The settings and the costs are those of the beginning; congestion and signals are read as the search goes. Written
  down.
- Nearest lane: a chunk is passed over only if it is further than the best by more than 0.01 m, so equals are always
  looked at, and the lower slot wins whatever the order of the chunks. The distance is worked out from the lane's own
  origin, as before.
- `TrafficFlow` keeps the planner outside the hash, and no existing assertion changed.
- The two baseline rows match the ruling and the spec's budget rows. I approve them. No other protected path is
  touched.
- POP-30, the limits in population's spec, NAV-D10 and the guide are as ruled.

## After the mending

The new unit test and its control, `euc_nav`'s suite, `fmt`, clippy, `doc_freshness`, the build plan check, then the
usual gate. The digests need no new run, as no code of the search changes.

## Not checked

I built and ran nothing. S3 is found by reading, and so is the share of real trips it touches, which I do not know.
The time of `nearest_lane` with a heading is not in the bench: if no lane in the nearest chunk goes that way, more
chunks are looked at. The answer is the same.
