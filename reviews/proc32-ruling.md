# PROC-32, parking lanes in generated streets: the full text (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: the worktree at `/home/claude/wpart45`; `spec.rs`,
`terrain.rs` and the tests of `euc_procgen_bake`; `city.rs` and `highway.rs` of the offline nodes; terrain's road
types, lane export and junctions; navigation's lane cook; `parking.rs`, `parked_cars.rs`, `kerb.rs` and the test towns
of `euc_population`. Nothing was built or run. "Estimate" marks what I worked out with a small model of my own.

**Ruling: S, as filed. A road style gets `parking_width_m`. The graph makes the room: a spline's width is all of the
paved road, parking included. The writer lays a parking lane on both sides, 0.1 m clear of the outer car lane, and
leaves both out and says so where the road is too narrow. No lot, golden, format version, bake version, layer edge or
new crate changes. One test drives it from a baked graph to a car at the kerb.**

## What I found that the outline does not say

**Edge to edge is not enough in a bend.** Population refuses a spot that is nearer to another lane than half a car,
half the lane and 0.09 m. A spot is a straight 6 m, and the lane beside it bends. On the outside of a bend the middle
of the spot comes nearer to the car lane by 4.5 m² over the radius. Lanes drawn edge to edge have 0.01 m to spare, so
the outside loses every spot. By my model of `spots_of` (car lane 3.5 m, parking 2.3 m, a point every 2 m as the road
cook has it):

| Radius | Outside, edge to edge | Outside, 0.1 m clear | Inside, both ways |
|---|---|---|---|
| 45 m | none | all | none: the spots are too short |
| 60 m to 400 m | none | all | all |
| 600 m and more | all | all | all |

The generated highways have bends of 250 m and more, so edge to edge half of their kerbs would stay empty. The tests
of POP-17 and POP-25 have straight streets with parking and do not show it. With 0.1 m the car lane still counts as
beside the kerb (`EDGE_TO_EDGE_M` is 0.3 m). It holds for hand-made roads too, and the guide should say so.

**There are no generated streets yet.** The only node that makes roads is `road.highway@3`; streets are PROC-27
(todo). So until then this serves highways, a game's own nodes, and the contract that PROC-27 and PROC-29 build on. In
the POP-25 ruling I called it the one to take next because "a generated city has no kerb"; that is true, but it alone
does not give one. It stays next all the same: it is small, and PROC-27 has to know what its width means.

## Your eight points

**1. The graph makes the room.** `SplineVertex::width_m` is "edge to edge", and four things go by it already: terrain
flattens and paints that width, the road mesh runs from edge to edge, junctions take their radius from it, and
`city.layout` leaves half of it plus its sidewalk. If the writer added to it, the same spline would have two widths,
and the lots, the mask of roads and the exact match between layout and junctions (`tests/city.rs`) would go by the
wrong one. So the writer only checks. What a street needs:

`2 × (lanes_each_way × lane_width_m + 0.1 + parking_width_m)`

That is 11.8 m for one lane of 3.5 m each way and parking of 2.3 m, and 18.8 m for two. The lots then need no change:
the outer edge of the parking lane is never further out than half the width, where the layout's sidewalk begins.

**2. Where it does not fit** the road is written without parking lanes, as if the style had none, and
`SplineIssue::NoRoomToPark` gives the road, what it needs and what it has at its narrowest point. Not an error and not
`Invalid`: a road without parking is worth more than no road. A lane runs the whole length of its road, so one narrow
point counts for all of it.
- Only a `Road` with at least one lane each way gets parking. A rail, a path, a river and a road with `lanes_each_way`
  0 get none, without an issue. A style goes by tag, and one tag may be on a road and a river, as in the test graph; a
  river ignores the lane width and the sidewalk in the same way.
- A style without parking whose lanes are wider than the road stays as it is, accepted in silence. PROC-20 ruled that,
  and a new issue there could turn up in bakes that people have. If you want a warning for it, file it.

**3. Both sides.** The graph has no one-way roads: `lanes_each_way` is all there is. A street with parking on one side
only would need the lanes off the middle of the spline. Not now.

**4. The range is 0, or 2.0 to 3.0 m.** Population makes spots in a lane of any width, but a car must be 0.2 m
narrower than the lane. Below 2.0 m most cars would not fit and the kerb would stay empty for no reason that anybody
sees. Spots lie along the road, so more than 3.0 m is wasted, and cars turning across it is something nobody has
built. 2.3 m is what the tests of population use; the guide says that. The bake cannot ask population, so the two
numbers stand in `spec.rs` with this reason.

**5. The way of the lane** is that of the traffic beside it: left `Backward`, right `Forward`, as the lanes are. Not
`Both`: that makes two lanes in one place, and population uses only one of them. The speed is that of the road, as in
population's own towns. Kind `Parking`. It is on the right of its car lane then, which is where a car pulls in.

**6. The test** is in `euc_procgen_bake`, which has navigation and its lane cook as dev-dependencies already. **I rule
three more dev-dependencies there: `euc_population`, `euc_physics`, `euc_vehicles`.** They are not layer edges, as
with PROC-20 and NAV-19, and nothing that ships links them. The town comes from population's `tests/support/town.rs`
by `#[path]`, as other crates here do. The other way round, population would need six. A test in two halves, each with
its own numbers, would not have found the 0.1 m. The price: `ci --affected` runs the tests of the bake after a change
of population. Print how long they take; if it is more than two minutes, tell me before you merge.

**7. All of it stays byte for byte.** The field is left out of the text when it is 0, so the text of a bake file, its
key and its outputs stay. `BakeSpec::FORMAT_VERSION` stays 1 and the step `euc.procgen.bake@1`: an older engine
refuses a file with the new field, as it did with `Splines` itself. `the_reference_world_matches_its_golden` passes
without `EUC_BLESS`, and `the_reference_files_read_back_and_name_each_other` shows the text. The reference bake gets
no parking: its road is a highway.

**8. Agent tools: nothing.** No `procgen_*` tool reads, writes or shows a road style, and none calls `write_terrain`.
The catalogue must not change. The guide gets one paragraph (below).

## Approved, and not

| | |
|---|---|
| `RoadStyle::parking_width_m`, public | Approved |
| `SplineIssue::NoRoomToPark`, public | Approved |
| Three dev-dependencies of `euc_procgen_bake` (point 6) | Approved |
| A new field in the `RoadStyle` literals of tests that are there | Approved |
| A changed assertion in a test that is there, or a blessed golden | No. If one fails, send it to me |
| A change in `euc_population`, `euc_nav*`, `euc_terrain*`, `euc_procgen` or the nodes | No. If the test finds a fault there, send it to me |
| Another width of the spline's points, or a change of `city.layout` | No |

## For the build spec: PROC-32

Replace the outline in `docs/game-engine/build/world/procedural-generation.md` by this.

```markdown
### PROC-32 Parking lanes in generated streets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PROC-20, POP-25 | todo |

**Goal.** A road that a bake writes into terrain has a parking lane on both sides if its style says so. Cars park there
and pull in there with nothing else to set up. A bake without the new value stays the same, to the byte.

**Read first.** `reviews/proc32-ruling.md`; PROC-20 above; `euc_population`'s `parking.rs` (`spots_of`) and
`parked_cars.rs` (`is_beside`).

**Change.** `euc_procgen_bake`: `src/spec.rs`, `src/terrain.rs`, `Cargo.toml` (dev-dependencies `euc_population`,
`euc_physics`, `euc_vehicles`), `tests/roads.rs`, `tests/parking.rs` (new). `docs/guide/traffic.md`, the module spec,
`progress.md`.

**API.**

    pub struct RoadStyle {
        // ... after sidewalk_width_m:
        /// Width of a parking lane between the outer lane and the sidewalk on each side of a road, metres;
        /// 0 for none, else 2 to 3. The spline's width must hold it.
        #[serde(default, skip_serializing_if = ...)]   // left out when 0
        pub parking_width_m: f32,
    }
    pub enum SplineIssue {
        // ...
        /// The road is written, but without the parking lanes of its style: with them it needs `needs_m`, and
        /// is `has_m` wide where it is narrowest.
        NoRoomToPark { element: ElementId, needs_m: f32, has_m: f32 },
    }

**Rules.**
1. `RoadStyle::check` takes 0, or 2.0 to 3.0 m, and refuses anything else, not a number too.
2. A `Road` with `lanes_each_way` of 1 or more, in a style with parking, needs
   `2 * (lanes_each_way * lane_width_m + 0.1 + parking_width_m)`. If the least `width_m` of its points is less by more
   than 1 cm, it gets no parking lane on either side, its other lanes are as without, and `NoRoomToPark` is reported.
3. Else the lanes are, left to right: sidewalk, parking `Backward`, the car lanes as before, parking `Forward`,
   sidewalk. The parking lane begins 0.1 m outside the outer car lane; the sidewalk begins where it ends. The 0.1 m is a
   constant with its reason: edge to edge a spot on the outside of a bend would reach into the car lane.
4. The speed is the road's, the kind `Parking`.
5. Rails, paths, rivers and roads without lanes get none and report nothing.
6. A road that terrain refuses is `Invalid` only, not both.
7. The width of the points, the mesh, the paint and the bank do not change.

**Tests.**
- `src/spec.rs`: a style without parking writes no `parking` in its text, and a text without it reads as 0; one with 2.3
  comes back the same; -1, 1.9, 3.1 and not a number are refused, 2.0 and 3.0 are not.
- `tests/roads.rs`, `parking_lanes_lie_between_the_lanes_and_the_sidewalks`: the test graph's lines with lanes of 3.0 m,
  a sidewalk of 2.0 m and parking of 2.3 m. At 10.8 m wide: offsets -6.4, -4.25, -1.5, 1.5, 4.25, 6.4, with widths,
  ways, kinds and speeds; the river has none, and there is no issue. At 10.7 m: the lanes of
  `lanes_and_style_come_from_the_tag_and_unknown_tags_are_reported`, and one issue with 10.8 and 10.7.
- `tests/parking.rs`, `cars_park_along_a_baked_road`: `road.highway@3` between the four towns of `tests/roads.rs`, one
  lane each way, 13.9 m/s, 11.8 m wide, baked, written, through `find_junctions` and `cook_road_data` (default
  parameters) into lane chunks and a `LaneGraph`. In it a town of `euc_population` with every spot taken, and no bodies
  (`max_bodies` 0):
  - each piece of parking lane more than 40 m from a junction has at most three cars fewer than it has whole 6 m;
  - some of these pieces lie on the outside of a bend of less than 400 m, or the test says nothing: assert it;
  - each parked car points the way of the car lane beside it, and stands to the right of it.
- The same file, `a_car_pulls_in_on_a_baked_road`: the same road with no spot taken. A car on it is sent to stop
  150 m on and is at the kerb within a minute (`TrafficStats::at_kerb`), once on each side of the road.
- As before, without a changed assertion: `tests/roads.rs`, `tests/reference.rs` (its golden not blessed),
  `tests/city.rs`, `tests/terrain.rs`, `tests/cook.rs`.

By hand, each must make a test fail: 0 m instead of 0.1 m; `Both` as the way; the parking lanes changed over; the width
not checked; the field written when it is 0.

**Settings.** None. It is part of a style in the bake file.

**Done when.** `cargo test -p euc_procgen_bake`, `xtask check-deps`, `check-server`, `plan` and the affected gate pass,
the reference golden is untouched, and a person has marked it.

**Limits.**
- Both sides or none, the same along the whole road; one narrow point takes the parking from all of it.
- The graph must make its roads wide enough. No node asks for parking: set `width_m`.
- In a bend tighter than about 50 m there are no spots on the inside, as there the 6 m of a spot are too short.
- Parking lanes stop at a junction's mouth, and population keeps 5 m clear of it.
- Turning parking on moves the numbers of a road's lanes, as a sidewalk does. Whatever names a lane by number has to be
  made anew.
- Generated streets come with PROC-27; until then only highways and a game's own nodes make roads.
```

## Other texts

**PROC-27**, add to its scope: "The widths of `arterial` and `local` include parking where their style has it
(PROC-32), so the node's help says so." **PROC-29**: "The styles for `arterial` and `local` have parking (PROC-32)."

**PROC-20's choices**, after "are not checked against the width": "(PROC-32 checks it for a style with parking)".

**Module spec**, Implementation status, "Generated splines into terrain roads": add parking lanes to what a style
lists, and a sentence on the width and `NoRoomToPark`. The row of procedural generation in `progress.md` in the same
change.

**Guide**, `docs/guide/traffic.md`, "Parked cars", after the first paragraph:

```markdown
Leave 0.1 m between the car lane and the parking lane: edge to edge, a street that bends has no spots on its outer side.
A road from a bake gets both lanes by its style (`parking_width_m: 2.3` in the `.procbake.ron`). The road must be wide
enough in the graph: `width_m` is all of it, so 11.8 m for one lane of 3.5 m each way. If it is too narrow the bake
writes it without parking and says so (`SplineIssue::NoRoomToPark`).
```

## Order

After POP-25 as planned, then POP-31. It touches nothing of the two.

## Not checked

Nothing was built or run. The spots in bends are from my model of `spots_of`, not from the code; the first test proves
them. I did not check whether the highways of the test bend enough on this seed; if not, choose other towns. I did not
check how a car swings in on a bend: the way in is drawn along the lanes, but every test so far is on a straight
street, so look at one picture. By my small model a wider lane, up to 3.0 m and 0.1 m clear, needs no more road for
the way in and out than 2.3 m does. The time that three more crates add to the tests of the bake is not measured.
