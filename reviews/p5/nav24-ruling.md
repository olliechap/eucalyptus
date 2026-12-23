# NAV-24 flow fields and the crowd on jobs: ruling (Decision Maker, delegated, 2026-12-23)

Delegated ruling for the owner, made by a Decision Maker subagent (an Opus model at high effort; its
exact version was not visible to the session that ran it). This is a record of what it decided,
condensed by the implementer, not its full text.

**Asked.** Game feedback: a horde chasing one moving target plans a path for every member, and the
crowd steps on one thread. NAV-09 holds flow fields with sidewalks and crowd LOD. What is the scope,
the design and the gate of building the shared route map now?

1. **Scope.** A new work package, NAV-24 "Flow fields for shared goals, and the crowd on jobs" (P5,
   L, depends on NAV-05). NAV-09 becomes "Sidewalks and crowd LOD" and keeps SoA ORCA and the P5 city
   soak; its dependencies do not change. NAV-22 also edits `crowd.rs`.
2. **The field.** A standalone type in `flow.rs`. Followers hold no corridor. It never routes up a
   one-way drop, and its costs are the path search's. Followers look about 8 polygons ahead and
   string-pull; in the goal's polygon or in plain sight each heads for its own goal. The search is
   lazy and resumable. `follows_flow_field()` and stats are public, and `corridor()` returning `None`
   is documented. Duplicate goals inside `PathRequests` stay unmerged.
3. **Grouping.** Snap each distinct goal once a tick. The field follows the polygon most members
   share, ties by `PolyRef`. Form at the threshold, dissolve below half of it. A goal off the mesh
   keeps the last polygon, with no `Arrived`. Members plan for themselves only when a finished field
   does not cover them. Joining cancels the agent's ticket and sends one `PathReady`.
4. **Refresh.** Never restart a running build; oldest build first; one shared budget; ties by cost
   then insertion; capped at `MAX_SEARCH_NODES`.
5. **Settings.** `nav.flowfield_nodes_per_tick` and `nav.flowfield_max_cost_m` are accepted, and
   `nav.flowfield_min_agents` becomes live. The help of the cost limit must say it is an
   area-weighted cost.
6. **Single agents.** A queued request can be given a new goal; a path's end moves with the goal on
   its last polygon; replan above a tenth of drift (a documented constant); `Arrived` is judged
   against the actual goal.
7. **Threads.** `Crowd::update_with` takes a job system. `euc_kernel` is layer 0, so `layers.ron`
   does not change. Planning and field builds stay serial.
8. **Gates.** Route cost against a search from each start; a 256-agent chase with no path request
   and at most a tenth of the search; a fast goal with changing tiles; forming and dissolving; a goal
   off the mesh; a small group that is always served; the same result at any worker count; no
   allocation in a warmed refresh. Docs in the same change. Status `review`, not `done`.

**What the implementer added.** Crossings are labelled instead of polygons, and a goal off the mesh
is held for only 10 m. Reasons are in NAV-24's Built paragraph.
