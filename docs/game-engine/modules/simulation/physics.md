# Physics (`euc_physics`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | simulation |
| Layer | L2 Engine services |
| Crate(s) | `euc_physics` (runtime, L2), `euc_physics_format` (L0: the cooked collider format `.mphys`, read by the runtime and written by the cook), `euc_physics_cook` (L0: collider cooking over parry3d for the asset pipeline, tools and run-time cooking; the runtime never depends on it), `euc_world_physics` (L3: static colliders streamed with world partition's cells; physics never depends on it) |
| Depends on | [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md) |
| Used by | [vehicles](vehicles.md), [destruction](destruction.md), [animation](animation.md), [terrain-foliage](../world/terrain-foliage.md), [vfx](../rendering/vfx.md), [character-rendering](../rendering/character-rendering.md) (cloth `positions()`), [audio-engine](../audio/audio-engine.md) (via `AcousticQuery` adapter), [navigation](../game-ai/navigation.md), [behavior](../game-ai/behavior.md), [gameplay-framework](../gameplay/gameplay-framework.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md), [anti-cheat](../networking/anti-cheat.md) |
| Phase first needed | P1 (stub: planar collisions), P2 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `PhysicsWorld` wraps rapier3d 0.36 with enhanced determinism. It steps on one thread at a fixed tick with substeps. Bodies are dynamic, kinematic or static. Colliders are spheres, capsules, boxes, cylinders, convex hulls, triangle meshes and heightfields, with sensors and user tags. A material table sets friction, restitution and their combine rules. There are 64 collision layers and a symmetric matrix. Fixed, revolute, prismatic, spherical and distance joints can break under force or torque. Contact begin and end, trigger enter and exit, impacts, joint breaks, and sleep and wake come out as `CollisionEvent`s in a stable order. `SceneQuery` is a published snapshot, usable without stepping: raycasts, batch raycasts on the job system with results in input order, shape sweeps, overlaps and closest point. `SceneQuery::triangles` gives every collider surface in a box as triangles in collider order (`ColliderTriangle`, with its tag and material), tessellating rounded shapes and splitting compounds, for navigation bakes. `move_and_slide` moves a capsule with sliding, step-up, a slope limit and ground snapping. `SceneQuery::body_move` says how a kinematic body moved in the last step (`BodyMove`: where it went, how it turned, and `carry` for a point riding it), so a character can ride it; snapshots keep it. `PhysicsPlugin` syncs `WorldTransform`, `RigidBody`, `Collider` and `Joint` components in and out and sends the events. A world has one `f64` origin (D11), set at creation, and refuses bodies outside the local `f32` range. Snapshots restore and resimulate bit for bit. Replay hashes match across runs and across 0, 1, 2 and 4 workers. The planar stub (`Scene`, `Scene3`) stays in `euc_physics::planar`. `physics.max_active_bodies` is read: `create_body` refuses a dynamic body while that many are awake, with `PhysicsError::TooManyBodies` (sleeping bodies leave room; waking one is not refused). `PhysicsWorld::debug_draw` adds `DebugDraw` lines for a `DebugView`: each collider's box in its own frame (12 lines) and a normal from each contact point of touching pairs; `debug_ray` adds one query's ray with its hit normal. `DebugView::from_setting` reads a `physics.debug_draw` value; islands and BVH levels draw nothing yet. The engine MCP server has `physics_stats`, `physics_raycast`, `physics_snapshot` (every body's state with the hash) and `physics_spawn_test_body`, which adds physics to a headless session. The `physics_*` surface lives here behind the `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (PHYS-15). `physics.backend` defaults to `rapier`, and `engine` chooses the in-house step (PHYS-11c). The character controller's slope cosine and a mover's yaw call `euc_math::det`, and the cooked format's edge checks square by multiplication, so `check-det-math` lists no physics file as pending (PHYS-45, done).

**Done (restoring the bodies still here, NETC-24).** `PhysicsWorld::restore_present(snapshot, present)` restores the bodies and joints of a body-state snapshot that still exist with the same kind and returns how many bodies it left out, where `restore` refuses the whole snapshot; `present` is a snapshot the caller keeps, so a restore allocates nothing once it has grown.

**Done (pushes by source in the move result, ACHT-11).** The character controller credits each push out of an overlap at a move's start to what it overlapped. `MoveResult::character_push` is the push out of another character's collider (`ColliderDesc::character`, and the `Collider` component's `character`): that character moved into this one. `MoveResult::mover_push` is the push out of a kinematic body that is not a character, such as a door or platform the server moves. A push out of a static or dynamic body is in neither: it is part of the character's own move, as when it stands up into a low ceiling or shoves a prop. Anti-cheat's movement check subtracts only the character part.

**Done (a push a wall takes back, ACHT-12, done).** `depenetrate` records its pushes out of static bodies one by one, in the order it made them (at most eight, a fixed array), and `MoveResult::character_push` reports what the capsule kept of its pushes out of characters, `c`. Across, one pass over the static pushes: against each wall the credit still points into, it keeps its slide along the wall in full and, of its part into the wall, only what that wall's push did not cancel; a push with no horizontal part (a floor) is skipped. If the credit then points out of a steep wall it was pressed into (`StaticPush::steep`, the controller's own walkable test) by more than a tolerance, it is zeroed: a corner narrower than 90°. Walkable contacts take part in the pass but are never checked: a walkable surface never blocks motion out of it across. The tolerance is `1e-6 + Σ b` over the walkable contacts (a pass step moves the credit by at most its `b`, so floor noise of any size is covered) `+ 1e-3·|r|` (normal noise between contacts on one face, with no grouping). It replaces the tilt allowance (PHYS-25's C6, below). Upright, unchanged: with the static pushes against `c`, the upright part of `ĉ · clamp((c + st)·ĉ, 0, |c|)`. A capsule pressed into a wall by another character moves by the net, not by `c`, so reporting `c` left the wall's push back in its own motion. Only the report changes: where the capsule ends, and every position pin, does not.

> Resolution (delegated review, 2026-11-15; `reviews/acht12-plan-review.md`, with its addenda): the credit for a push out of a character is per wall. For one wall, or walls 90° or more apart, it is the projection of `c`'s horizontal part onto each opposing wall's half-space `{r·ŵ ≤ min(c_h·ŵ + b, 0)}`; the one pass and the final check make that deterministic for any number of walls. It is never longer than `c` across or upright, never points out of a wall that opposed the push beyond the allowance, and never includes a wall's pop out of its skin (the rule merged with ACHT-12 credited the pop's part across the push: one movement finding a seed in PHYS-21/22's soaks). It may point along a wall the push slid the capsule along, including off the axes.

> Resolution (delegated review, 2026-11-15; `reviews/phys25-plan-review.md`, C6, superseding the tilt allowance confirmed in `reviews/phys21-22-pr437-review.md`): the final check covers only steep opposing contacts, with tolerance `1e-6 + Σ_{walkable} b + 1e-3·|r|`. The tilt allowance zeroed legitimate credit on a walkable slope beside an oblique wall (a slide along the wall that goes downhill, out of the ramp) and on normal noise between contacts on one face; PR #437's soaks traced 51 distinct zeroings, of which 48 are now credited. The other 3 have wall contacts 1.2e-3 to 1.2e-2 rad apart, beyond the angular term, and stay zeroed (conservative). The abuse bound is unchanged: `|r_h| ≤ |c_h|` at every step, and the credit out of a steep wall is at most the walkable sum plus `1e-3·|c_h|`. The step at the walkable limit is the controller's own (49.9° walkable, 50.1° steep). `depenetrate` itself did not converge between a character and a wall: PHYS-21 makes static contacts resolve last. A glancing move can still end inside a wall's skin (PHYS-25).

**Done (two capsules measured from their segments, PHYS-22, done).** parry 0.31.1's `query::contact` and `query::cast_shapes` have no capsule-capsule case: two capsules go through GJK and EPA, and two parallel capsules level with each other (two pawns on flat ground) give a flat Minkowski core on which EPA returns an arbitrary normal with a distance near 0. A push out of another pawn came out up to 90° off and about 4 cm long whatever the overlap, and a sweep into one could miss or stop up to 3 mm off (`ci-logs/phys22-repro.txt`, `ci-logs/phys22-measure.md`). `SceneQuery`'s contacts and sweeps now measure two capsules from their segments with parry's own segment routine (`closest_points_segment_segment_with_locations_nD`, the one its capsule-capsule contact manifolds use), at any tilt; a sweep of two parallel capsules is a ray against the capsule that is their Minkowski difference, and non-parallel ones stay on parry, which is exact there. Two capsules whose segments meet are pushed apart along `+X` and `-X` by the order of the query's own body and the other's, never up or down. Every other shape pair is unchanged. A canary test fails when a parry upgrade fixes its general path. Issue text for parry: `reviews/phys22-parry-upstream-issue.md`.

> Resolution (delegated review, 2026-11-14; `reviews/phys22-plan-review.md`): capsule pairs use parry's segment routine, not parry's general contact or sweep. Stacked pawns are pushed horizontally by collider order. Pushes out of a level pawn grow from about 4 cm to the overlap plus the skin, as ACHT-11's cap allows; a client and server built either side of this change see corrections in contacts.

**Done (static contacts resolve last, PHYS-21, done).** `depenetrate` used to take the deepest contact under its threshold four times with no priority, so pressed between a character and a wall it could end on the push out of the character, up to 27 cm inside the wall in a 576-pinch sweep; its next step's push out of the wall then had no character push beside it and read as the pawn's own speed. A second pass now pushes out of static contacts only, deepest first, at most four times, after a first pass that pushed out of a character or mover or used all its iterations, within what the first pass left of the budget plus the length of its character and mover pushes. Statics are hard and characters soft: a capsule pressed into a wall ends outside it, still overlapping the character. An open field makes no extra query. With both passes' static pushes ACHT-12's crediting rule credited a wall's pop out of its skin, so it is now taken per static contact (above).

> Resolution (delegated review, 2026-11-14; `reviews/acht12-plan-review.md` A2, `reviews/phys22-plan-review.md` C8): one PR with PHYS-22 in two commits, each behind its own `test-faults` switch; with both switches on every value is main's before them. A client and server built either side of the change see corrections in pinches; no wire revision.

**Done (a capsule's contact on its core segment, PHYS-24, done).** parry's `query::contact` runs GJK on a capsule's whole support map, so once the capsule's skin overlaps a box or hull by any amount the result comes from EPA: at 0.1 to 5 mm deep it gave 14 of 1,080 cases against a tall cuboid and 68 of 1,080 against a hull box up to 90° off (a `+Y` normal, a 4 cm push upwards). `SceneQuery`'s contacts for a character capsule against anything but another capsule now query the capsule's core segment with the prediction plus its radius and take the radius off, as rapier's narrow phase does; below 1 cm from the core, a box or hull hands over to the whole capsule, which is exact there in face regions; below 1 cm of core gap, a contact whose closest feature is an edge or vertex is 5° to 89° off with depth errors up to 0.3 m (1e-2 to 1e-5) on single shapes and composite parts; the 1 cm band was measured only in face regions; owned by PHYS-30 (single shapes, down to `CORE_EXACT_GAP`) and PHYS-31 (below it). Composite parts are exact down to `CORE_EXACT_GAP` since PHYS-29, and single shapes since PHYS-30. Every C5 contact row is exact (`every_measured_wall_row_is_exact_on_the_core` and the tests beside it in `query.rs`); sweeps and casts are unchanged and measured as canaries. GJK in `f32` also loses accuracy with the size of the shape: every cuboid is therefore clipped to the part of it near the capsule (its own axes, the real faces kept exact), and every hull is queried in its own frame built in `f64` (`local_frame.rs`, `+ − × ÷ sqrt` and conversions only; the rotation is normalised in `f64`, and the tests grade against an independent rotation matrix). Deep inside a large box the clip widens to the nearest real face, so the push-out goes through a real face. A box of any size from 0.5 m to 5 km is within 2.1e-7 m and a hull at the cap within 2.6e-6 m (`ci-logs/phys24-cuboid-clip.md`). A compound's parts are culled by their bounds around the segment and queried one by one, the nearest reported with its part index. A round cuboid or round hull is queried as its inner shape with its border added to the capsule's radius, so it takes the clip or the hull frame too: parry's segment query against the round shape itself gave no contact in one placement 1e-4 m from it (`within_the_handover_the_push_is_along_the_face`). A hull over 10 m of half-extent (`MAX_HULL_HALF_EXTENT_M`), alone or as a compound's part, is refused by the cooker, by `ShapeRef::validate` and at `attach_collider` (`HullTooLarge`, `PhysicsError::InvalidShape`, the message naming the entity and body); cuboids are never capped. A hull, triangle mesh, height field or compound whose farthest bounding-box corner is past 35 m from its own origin draws a load-time warning and is counted (`PhysicsWorld::far_composites`): a composite's parts are still queried in its own frame (superseded by PHYS-29, which removes the warning and the counter). Projectile sweeps were unchanged and measured (`ci-logs/phys24-entry-points.md`); since PHYS-27 a projectile's ball is swept exactly. Overlaps against a height field are tested triangle by triangle since PHYS-28 (done), since parry has no capsule, box, hull or cylinder test against one; a pair query parry refuses is counted (`query_errors`) and logged, and a refused overlap counts as an overlap, so the step-up probe reads it as blocked. A capsule overlapping a cylinder whose axis is parallel to its own (a level pawn and an upright pillar) takes a closed form since PHYS-26 (done): their Minkowski difference is the cylinder lengthened by the segment and grown by the radius, so the push is sideways, along the axis or out of the rounded rim, whichever is shorter, exact at any depth; parry's general path is still wrong there, and a tilted cylinder stays on the segment query (`set_parallel_cylinder_off`, `EUC_PHYSICS_BEFORE=phys26`). Switches: `set_core_query_off` (`EUC_PHYSICS_BEFORE=phys24`) and `set_cuboid_clip_off` (`clip`, which also turns off the hull frame and the compound loop).

> Resolution (delegated review, 2026-11-16; `reviews/phys24-plan-review.md` with Addenda 1 to 3), not Decided: the character capsule's contacts are computed on its core segment with its radius as a margin, as rapier's narrow phase does, and capsule pairs keep PHYS-22's segment helper. Every cuboid is clipped to the box near the query, with no size threshold. Every hull is queried in a frame built in `f64`, and a composite's parts will be (PHYS-29). Hulls are capped at 10 m of largest half-extent and refused over it, at cook and at registration. The character controller makes no shape casts (PHYS-25 PR B). Below `CORE_HANDOVER` (1 cm) of core distance, flat-faced shapes (cuboid, hull, their rounded forms, triangle, trimesh, height field, half-space, and a compound when every part is one) use parry's whole-capsule query, which is exact there in face regions; a ball, cylinder or cone stays on the core (the ruling after Addendum 3). Below 1 cm of core gap, a contact whose closest feature is an edge or vertex is 5° to 89° off with depth errors up to 0.3 m (1e-2 to 1e-5) on single shapes and composite parts; the 1 cm band was measured only in face regions; owned by PHYS-30 and PHYS-31 (`reviews/phys29-plan-review.md` D23 and D33). The threshold is absolute, so it assumes a query capsule's radius is more than 4 cm (`debug_assert!` in `core_contact`; the character capsule is 0.33 m). Tests grade the `f64` frame against a reference rotation built independently from the normalised quaternion. A client and server built either side of PHYS-24 see corrections near walls; no wire, setting or handshake change. Until PHYS-29 lands, a contact on a triangle mesh, height field or compound loses up to about 3e-7 m per metre of its distance from the composite's local origin; S4's 1e-5 m is reached at about 35 m, where the load warning starts (this table and the next paragraph are superseded by PHYS-29):

> | contact's distance from the composite's origin | worst measured error (m) |
> |---|---|
> | 3.4 m (inside a 10 m mesh) | 4.8e-7 |
> | 25 m (a 50 m mesh's edge) | 5.3e-6 |
> | 35 m (a 50 m height field's corner) | 9.5e-6 |
> | 50 m (a 100 m mesh's edge) | 1.0e-5 |
> | 71 m (a 100 m height field's corner) | 2.1e-5 |
> | 100 m (a 200 m mesh's edge) | 1.8e-5 |
> | 141 m (a 200 m mesh's corner) | 2.0e-5 |

> Two more limits until PHYS-29 (superseded by PHYS-29). A hull's points far from its own origin lose accuracy the same way, though the hull itself is under the cap: a 2 m hull with its points 0, 10, 20, 40 and 80 m from its origin is within 2.9e-7, 6.9e-7, 1.1e-6, 2.5e-6 and 4.9e-6 m (`far_hull_row`), and one past 35 m is warned about and counted like a composite. A segment lying parallel to a large triangle at a touch is a separate effect, of the triangle's size, not its distance: GJK's witness wanders across the face, 9.0e-5 m on a 50 m-cell trimesh grid at its origin (`mesh_extent_table`); height-field triangles of 71 m and 283 m measure 8.1e-5 and 2.9e-4 m, which include the origin effect (`height_field_cell_table`). The 35 m warning does not cover it; PHYS-29's T4 measures it and sets a triangle cap.

**Done (contacts on composites far from their origin, PHYS-29, done).** A triangle mesh's, height field's or compound's contact with a character capsule is now as exact anywhere on it as at its origin. The composite's parts in the query's bounds are walked in a fixed order (the mesh's BVH, the height field's cell range, the compound's parts), each queried with the segment at the origin and the part rebased in `f64` around the query (`local_frame/composite.rs`), and the nearest kept with ties broken by part index. A triangle reaching past the query's neighbourhood is cut to it, at crossings computed the same from either end of an edge, so neighbours sharing an edge agree. A hull is queried through its support map moved to the query, so a hull whose points lie far from its own origin is within 2e-7 m like one built around it. Every row of meshes, height fields and compounds up to 1 km from their origin, triangles up to 2 km of edge and offsets of 0 and 500 m is measured within 2.1e-7 m against an independent `f64` reference and guarded at S4's 1e-5 m (`local_frame/tests/phys29_rows.rs`). The parts' core results are used while the nearest part's core is at least `CORE_EXACT_GAP` (3e-3 m) away, so a composite's shared edges and vertices are exact there (`composite_rows_near_shared_features_are_exact`); nearer, PHYS-24's composite path is kept unchanged, bit for bit (`below_the_exact_gap_a_composite_is_phys24s_bit_for_bit`). A height field's contact now names the triangle holding its witness, where parry gave part 0; below `CORE_EXACT_GAP` it is still 0. Triangles over `MAX_TRIANGLE_EDGE_M` (1 km) are refused at cook and at registration (`TriangleTooLarge`, naming the triangle or cell and its edge); the 35 m composite warning and `far_composites` are gone, replaced by a warning and count for colliders past 1 km from the physics origin: the public `PhysicsWorld::far_composites` is renamed `PhysicsWorld::beyond_world_extent` (a game that read it records the change in its `docs/engine-improvements.md`). No setting. Switches (`EUC_PHYSICS_BEFORE`): `rebase` (PHYS-24's composite path), `triclip`, `hullshift` and `handover` (PHYS-29's composite rule turned off, the parts handed over below 1 cm as before).

**Done (a single shape's core query down to the exact gap, PHYS-30, done).** A single cuboid, hull, round cuboid, round hull or lone triangle now hands a character capsule over to parry's whole-capsule query only when the core segment is within `CORE_EXACT_GAP` (3e-3 m) of it, not 1 cm (`single_handover`). The threshold is passed down `core_contact`, so the shipped build reads no switch on the cuboid's path. Between the two, the whole-capsule query was 2° to 14° off and up to 0.13 m deep at an edge or corner; the core is exact there. The rows (`phys30_rows`: cuboids of 1, 10 and 100 m, hulls of 1 m and 10 m, both round forms with the core inside the border, a lone triangle, face, edge and corner, an upright capsule beside a vertical edge, core gaps 0.1 m to 3.1e-3 m, predictions 0.1 and 0.5 m, offsets 0 and 500 m, against `f64` references) meet 0.1° and 2e-7 m (5e-7 m on the triangle). `the_handover_is_at_the_exact_gap` checks which path answered at 0.99 and 1.01 of the threshold, and `with_phys30_off_every_query_is_mains_bit_for_bit` checks that nothing moved outside `[CORE_EXACT_GAP, 1 cm)`. The `test-faults` switch `phys30` puts the handover back at 1 cm. A composite below `CORE_EXACT_GAP` keeps PHYS-24's path with its parts' 1 cm handover, bit for bit (`below_the_exact_gap_a_compounds_neighbour_keeps_phys24s_handover`, against a literal recorded on main), and edges and vertices below the exact gap stay PHYS-31's.

**Done (edges and vertices below the exact gap, and segments inside a solid, PHYS-31).** Where a flat-faced shape's core is under `CORE_EXACT_GAP`, or inside, `core_contact` no longer keeps the whole capsule's query: `local_frame::band` answers in `f64` in the shape's own axes. A part clear of the segment takes the precise mode's closest point (exact difference at an edge or vertex, face normal at a face), a composite the nearest part by its `f64` gap; a segment inside solids is pushed along the separating axis that clears every part it is in at once with the least travel, so a compound's seam is never an exit; a segment across a mesh or height-field sheet is pushed only out of the sheet's front, never down through it. Single shapes' edge and corner rows meet 0.1° and 2e-7 m down to 1e-5 m (they missed by up to 67° and 0.33 m before), and the shared-feature floors down to 1e-5 m. The `test-faults` token `phys31` restores the rule before. Open: two separate colliders flush at a seam (D31), which needs a union across colliders.

**Built (the band without allocation and across colliders, PHYS-48, done).** The band keeps its solids (with their point, face and edge lists), sheets, axes and index lists on a per-thread scratch, taken and put back around each answer, so a warm band answer allocates nothing (`tests/band_alloc.rs`: 15 answers over a cuboid, a hull, a compound at its seam, a mesh and a height field); every PHYS-31 row and pin is unchanged. The whole contact query that ends at the band allocates nothing either: `core_contact` finds the handover with GJK alone and no longer asks parry for the whole capsule's contact first, with the same answer to the bit (`local_frame/probe.rs`, PHYS-49, done). A core inside a static solid whose least push leads into another beside it takes the shortest of three ways out: that push and then the next, one out of it that leads into nothing, or one out of both at once (`local_frame/band/seam.rs`, asked from `SceneQuery::contacts_local`; `reviews/phys48-ruling.md`). So a character that has sunk in where two floor tiles or two lengths of wall meet leaves by the top or the side, and one at the foot of a thin wall does not go through it. What is not in the way, such as the floor under a wall, keeps its own push. Meshes and height fields are taken with the solids (PHYS-50, done): one is left only by its front, and a push out of a solid goes through it only where there is no other way (`reviews/phys50-ruling.md`).

> Resolution (delegated review, 2026-11-16; `reviews/phys30-plan-review.md`), not Decided: single flat-faced shapes take the core down to `CORE_EXACT_GAP` and the whole-capsule query below it. PHYS-24's composite path below ε keeps its 1 cm handover per part, bit-equal to main. The interim limit: below ε, single shapes and composites alike, edges and vertices are wrong as measured (M2, D17's table), owned by PHYS-31. A client and server built either side of PHYS-30 see corrections only for a capsule sunk more than r − 1 cm into a single box or hull; no wire, setting or handshake change. Input-only replays recorded on an older build can diverge where they cross that band, which is the engine's per-build determinism limit; replication replays record state and are unaffected. The `phys30` switch is a `test-faults` attribution switch, not versioned behaviour (`reviews/phys30-ver22-pr565-review.md`, V9).

> Resolution (delegated review, 2026-11-16; `reviews/phys29-plan-review.md` with its addenda and Amendment 3), not Decided: composite parts are queried in a query-centred `f64` frame, part by part in a fixed order with ties to the lower part index. Large triangles are clipped to the query's neighbourhood. The triangle cap is 1 km of longest edge, half the largest measured edge with every row within S4's bar; a triangle or height-field cell over it is refused at cook and at registration, and the cap is a constant, not a setting. S8's world-extent warning replaces the 35 m composite warning. A composite takes its parts' core results while its nearest part's core gap is at least `CORE_EXACT_GAP` (3e-3 m, three times the smallest gap at which every measured row passed, `ci-logs/phys29-m4-epsilon.log`; the row that set it is the hull at the 10 m cap, which misses at 5e-4). Interim limit, owned by PHYS-31: between 3e-3 m and 0, composites keep main's behaviour, bit-equal to it, wrong by up to the measured angles at shared features (5° to 89° at an edge or vertex, depth errors up to 0.3 m) but never through with the segment outside the parts; with the segment inside a solid part, as on main, it goes through in 1 to 33 of 72 seam cases (PHYS-31's input, `ci-logs/phys29-d14-flush-pair.log`). Below it a height field's contact names part 0, as parry's did (above it, the triangle holding the witness): nothing may key on a height field's `subshape2`. A capsule whose core has crossed a trimesh or height-field sheet gets a finite, deterministic push, main's, that can be up to 90° off at shared vertices and on faces deeper than about 1 cm, and in 366 of 5,184 measured cases points down through the sheet (`ci-logs/phys29-d17-below-a-sheet.log`, Amendment 5): a sheet has no inside, and the engine builds triangle meshes with no flags (`TriMesh::new`, `SharedShape::trimesh`), so nothing orients it. PHYS-31 owns it, with the bar "never through". Internal edges between separate colliders are PHYS-25 PR B's. A client and server built either side of PHYS-29 see corrections near meshes, height fields and compounds; no wire, setting or handshake change.

**Done (a precise mode of the core contact query, PHYS-32, done).** `local_frame::precise` (crate-internal; its caller is PHYS-25 PR B's mover) answers a capsule's core segment against one convex part in `f64`: a triangle of a mesh or height field, a cuboid, a hull, a capsule, a ball, their round forms and a compound's convex child, each in the part's own axes (a compound's for a child) with the capsule's centre as origin, from the same `f32` inputs as the default query. GJK on the segment minus the part runs to a relative tolerance of 1e-14. The certificate needs only its final direction u: L, the least of u·c over the Minkowski difference C from the two supports exactly, bounds the core distance below, and the length U of a real point of C (a convex combination of simplex vertices, never GJK's plane projection, `reviews/phys32-pr480-review.md` H2) bounds it above, so the gap is at least `dist_lo` = L − pad − |e| − r and the normal is within `normal_err` = √(2(U − L)/U) + 2|e|/L of the gap's gradient (a chord, `+ − × ÷ sqrt` only, H3). The pad is derived operation by operation, transforms included; the rounding of the capsule's centre in the part's axes is one shift e common to the whole part, which enters the normal linearly (H4). Where `f64` would lose L to a tilted direction (a part reaching past 16 times the distance, or |v| − L over four pads; changed by PHYS-34, below), the final direction and U are taken in double-double, with up to three more GJK steps. A non-finite value or touching cores give `None` (H1). Over 10⁵ queries in each of 16 classes (the five part classes, balls, round cuboids and hulls, compound children up to 300 m from their origin, an upright capsule against axis-aligned faces, edges and vertices, flat and vertical triangles, flat field cells, slivers, cuboids to 500 m, triangles to 1 km, hulls at the 10 m cap; gaps from −r/2 to 0.6 m, dense at the skin; origins 0 to 1,088 m) against an independent double-double reference that proves its own optimality: 0 uncertified, 0 normals outside their bound and 0 d_lo above the gap; the bound is at most 1.7e-6 for parts up to 10 m and 1.2e-5 on a 500 m box; d_ref − d_lo at most 2.6e-11 m (the 3e-9 an earlier log showed was the reference giving a compound's capsule child the wrong radius, `reviews/phys32-pr480-review.md` J1); U plus the shift bound is never under the reference's core distance. Loose certificates (a tolerance of 1e-3, caps of 2 and 3 iterations) hold too, with the true error up to 0.999 of its bound. The computed L is within 0.04 of its pad of a double-double L, and the shift within 0.09 of its bound (`ci-logs/phys32-precise-bars.log`, with the mutations it catches). A query costs 0.5 to 3.6 µs over two runs, release, single-threaded: about 1.6× the default on cuboids and hulls, and 2.6× to 2.8× on cuboids and hulls reaching past 16 times the distance, where the double-double path runs (per-part cost and allocation are H11's follow-up). The default query is unchanged: every pin passes as before. The tolerance, pad and constants are proof constants, not settings.

**Done (the precise query's cost, PHYS-34, done).** The certificate's support line (`Certified::support_line`) and free face-plane lines (`face_lines`: a triangle's plane, or a cuboid's three axes, on the side facing the capsule) give PHYS-25 PR B's mover lower bounds along a move with no query. A warm query allocates nothing: a part's points are read where they are or held in a fixed array of three, a cuboid's or hull's frame points in a per-thread buffer taken while in use (PHYS-42), and the simplex, its weights and the face lines in fixed arrays (`tests/precise_alloc.rs`: 0 allocations over 180,000 queries of 18 classes). Every result bit is as before over 10⁵ queries in each of 19 classes (`phys34_golden`). The double-double polish of the direction now runs only where |v| − L exceeds 1.5 pads (`TIGHT_PADS`, one constant for both switches); the size clause it also had was a guard on tightness, never on soundness. U has no size term: it is taken in `f64` with its rounding charged to the simplex (8·EPS·Σwᵢ|cᵢ|) where that keeps U − L within the same 1.5 pads, and in double-double otherwise, so up − lo stays within 3.5 pads and the normal's bound within PHYS-32's tightness bar. PHYS-32's bars hold at 10⁵ per class, with d_ref − d_lo at most 2.6e-11 m; the polish runs on 1,025 of 10⁵ triangles to 1 km, 557 flat field cells and 352 cuboids to 500 m (where it ran on 98,881) and on no other class, and U is taken in double-double on 1,178, 557 and 366 of those (`ci-logs/phys34/bars-abac53d3.log`). At 10⁶ on those three classes the bars hold too (`bars-1e6-large-abac53d3.log`), and with U always in double-double at 10⁵ (`variant-7-100k-abac53d3.log`). Per query, median of five interleaved runs, a 40 m floor box costs 0.65 µs where it cost 1.79 µs, and the other classes 0.25 to 0.68 µs but a 255-point hull at 4.2 µs. The ball is the one class slower than before, 247 ns where it was 194; why is not yet measured, and finding it is a follow-up in the build spec. U always in double-double would cost 50 to 230 ns more (`ci-logs/phys34/time-by-class-abac53d3.log`). Closed forms as GJK's warm start were measured and not adopted (`reviews/phys34-g1-g10-report.md`).

**Done (a production-path golden, PHYS-41, done).** Beside PHYS-34's digests on the paths as cut, every bit of every precise result on the production paths is pinned (500 queries per class in the suite, 10⁵ in release, ignored), so a later change sees any bit change in what the engine runs. A part's fixed points are at most three, with a cuboid's eight corners made from its half extents as they are read. A ball part's query measured more than before PHYS-34 in wall time (173 to 205 ns against 144 to 147 on one host) on the lib test build, with PHYS-34's path hooks compiled in.

**Done (the ball query's wall time, PHYS-42, done).** `faults::precise_time` (behind `test-faults`) times the precise query by class on a build without the `cfg(test)` path hooks (`tests/phys42_time.rs`). There the ball's gap to main before PHYS-34 was 10 to 14 ns, and it came from the frame clearing and moving room for eight points: a frame now holds three inline and a cuboid or hull takes the per-thread buffer. A ball's query measures 188 ns median against 190 before PHYS-34 (198 on main before the change), every other class the same or faster, and both goldens unchanged at 10⁵ per class.

**Done (a move ends outside the skin of what it passed, PHYS-25 PR B, review).** `move_and_slide` keeps its loop, step-up and ground probe, but every swept query is now an advance of the mover in `character/mover.rs` (the statement is "The character mover" below), and the controller makes no shape cast. Each candidate part is bounded by an envelope of certified support lines from PHYS-32's precise queries, PHYS-34's free face-plane lines and the call's earlier samples. Detection is at skin − τ and placement at the skin. The final check holds every part at the assigned `f32` pose: by a line moved to P by its own certificate shift (R163), or by a query there. A move that cannot be proven falls back to its start pose, and the fallback is counted. `MoverCounters` (`take_mover_counters`) counts every outcome, including queries, screens and measurements by part class. The move result reports the depenetration's static pushes with their steep flags and the raw character push (`MoveResult::raw_character_push`, `static_push`, `steep_static_push`; R140). Rows, a grader, the mutation matrix and the soaks are in `ci-logs/phys25-prb/`. On the soaks, the class-1 wall pop is gone: 0 movement `Review`s on loopback seeds 1 to 3 and UDP seed 1, and the A/B at loopback seed 3's tick 17385 is clean with the mover. R168's gate stops at the start where pose resolution makes every stop placement could take assign the start's pose. Cost (R84, R170): 0 warm allocations; the open field meets its bars; the crowds at 0 m take the valve (capsule neighbours); the far-origin crowds' replay and stairs at 1,000 m's p99 and replay are named exceptions that PHYS-39 removes; the all-axes crowd is reported; the wall at 0 m meets its bar (Addendum 22).

**Done (steps up to `step_height` at any speed, PHYS-60, review).** The mover refused any step whose edge its round foot met more steeply than the slope limit, which stopped a walker at 0.2 m with a `step_height` of 0.45 m. It now climbs every step up to `step_height` at every speed, over as many ticks as its pace asks, and is grounded all the way, if the step is deep enough to stand on (about 8 cm); a higher step is refused at every speed; steep slopes stay closed (see "A step's edge" below).

**Done (how characters meet, chosen per pair, PHYS-37, review).** Two characters are solid to each other, soft (they walk into each other and are pushed apart), or walk through each other, by group. Solid is the default and unchanged. See "A choice per pair" below.

**Audited (query normals used as gradients, PHYS-33, done).** Every caller of the core contact query was read for a normal used as the gap's gradient or a gap used as a bound: swept CCD and the swept queries never call it; the mover's advance, ground probe, snap and step-up read only PHYS-32's certified lines; its values-only fallback (cylinder, cone, touching cores) puts no slope in a bound; the slope limit is a classification; depenetration re-queries each push and holds with the default normal's accuracy; solver contacts and the credit rule were excluded; navigation bakes read collider triangles. No caller moved and the default mode is unchanged. The table is in the build spec under PHYS-33.

**Done (dense floors' query cost, PHYS-35).** An advance detects its candidate parts nearest first by a reach bound: the distance, in `f64`, between the part's box and the box of the capsule's core segment swept along the move, less the radius and a pad of 1e-6 m plus 16 `f32` ulps of the coordinates. Once a stop is found at t, a part whose bound up to t is above the skin is left out, as a part outside the candidates' box is; the stop is still the least t, ties to the first part in collider-then-part order, and the final check sees the parts in that order. The probe's start pass skips a part whose bound at the centre is at or above its bar. On 0.25 m and 0.1 m mesh and height-field floors the mover's part-queries a pawn-tick fall from 171 and 771 to 11 to 30, and its mean is 0.16× to 0.24× the controller before it (row M about 0.6×), so both are now under R84(4)'s bar in `phys25_cost`; every move on the cost scenes ends where it did without the cull, bit for bit. `MoverCounters::reach_culled` counts the parts left out; the `test-faults` token `phys35` restores every candidate.

**Done (the mover's cost in crowds and at far origin, PHYS-39).** A capsule or ball part, a compound's capsule or ball child included, is answered in closed form: the core segments' closest points (Ericson's segment–segment), the witness a convex combination of the two cores' end points, then PHYS-32's certificate as before, with no GJK step. A cuboid the core segment faces from one face region is answered the same way, the distance along that face's axis. A capsule or ball part also gives a free support line along that direction, so a capsule neighbour is screened like a wall's face. An advance that approaches a part whose t = 0 sample is above the level, and that R168's gate does not stop, places its stop on that sample's support line where it meets the skin when the sample's upper bound (`witness_rel`, as R168's) proves the path reaches the level within the move and is at most skin + `STOP_EPS` there, with no more queries. The probe's start pass leaves out a capsule or ball neighbour whose nearest direction is surely too steep to stand on (by 0.02 under `cos_max_slope`, the cores at least 0.1 m apart), since only walkable parts count there; at 1,000 m this took the crowd of 16's start-pass queries from 2.28 to 0.42 a pawn-tick. Four shortcuts move no output: one line of an envelope that clears an interval clears the envelope, the swept box is made once per advance, a `move_and_slide` call gathers its candidates once for a box 0.5 m wider and filters it for each advance, and the face lines live in the part's line list. In `phys25_cost` at a load under 1, three runs in three meet every R84 bar at 0 m and 1,000 m with no valve use and no named exception, the crowd of 16 at 1,000 m the closest at 1.77 to 1.86× today's mean, where the mover as PHYS-35 left it (the `phys39` token) fails six bars on the same host (`ci-logs/phys39/`); the shipped `mover-cost` meets its absolute bars with 0 warm allocations. Every non-crowd scene ends where it did, bit for bit; crowds end where the bound placement puts them. The precise results of other classes are unchanged (PHYS-34's and PHYS-41's digests, taken with PHYS-39 off); `phys39_production_golden` pins the moved classes. `MoverCounters::bound_places` and `steep_skips` count the placements and the skips; the `test-faults` token `phys39` puts the mover back as PHYS-35 left it.

**Done (the collider-posing point and the first-step hold, NETC-20, done).** `PhysicsPlugin` adds an empty marker system, `physics.pose_colliders` (`POSE_COLLIDERS`), before `physics.sync_in`. It is the one place a collider's pose is set from another entity's for this tick's step: a system that poses hit zones, sockets or volumes attached to a pawn is added with `add_system_between(POSE_COLLIDERS, SYNC_IN, ..)` on every side, networked or not, and whatever moves the entities it follows (gameplay's movement, netcode's server step, a client's `gameplay_net.follow_pawns`) runs before the marker. The marker writes what the syncs write, so the parallel executor keeps it in place. `PhysicsWorld::hold_first_step(entity)` leaves the dynamic body the next sync creates for `entity` out of the step that follows (disabled for that one step, so it keeps its pose and velocity and nothing collides with it), as if it were created after the step. Only a dynamic body is held, a request is used once, one the next step finds unused is dropped, and the held set is sorted. Netcode's server asks it for what its step spawns (see prediction and lag compensation). `sync_out` still writes a kinematic body's pose back over its `WorldTransform`; for a pawn the server steps that pose is now the step's own, round-tripped through physics' f32 frame and a re-normalised quaternion (within 0.2 µm on the hit-registration scene). Tests: `a_held_body_is_left_out_of_its_first_step_only` (`tests/physics.rs`).

**Done (projectile sweeps, PHYS-03).** `SceneQuery::sweep_projectiles` sweeps a batch of `Projectile`s (start, velocity, radius, dt) along their whole move for the tick and reports each one's first hit, in input order; a point projectile is a ray and a ball is a shape cast, so a thin wall stops it at any speed (the tests fire at 1,000 and 20,000 m/s through 1 cm walls). The batch runs in Morton order of the start points and keeps its order buffer per thread, so a warm batch allocates nothing beyond `out`. `sweep_projectile` is one of them. `sweep_projectiles_on` runs the same batch on kernel jobs, with the same results at any worker count. A shape sweep culls candidates by the shape's bounding sphere and casts them nearest entry first, stopping once an entry is past the best hit (PHYS-36). Ballistics runs its batch on the simulation's jobs when `SimJobs` has workers and serially otherwise; the physics plugin gives it workers by default (PHYS-43). `bench_projectile_sweeps` is the budget row's benchmark, on the row's scene (city statics and 300 dynamics, 2,000 rounds half points and half 2 cm balls): on a 4-vCPU cloud host, 0.76 to 0.82 ms on jobs with 4 workers, inside the 1.0 ms limit and over the 0.5 ms target, and 1.6 to 2.3 ms serially, over the limit, against 2.0 to 2.8 ms serially before PHYS-36's culling.

**Done (a projectile's hit on a large surface is exact, PHYS-27).** `sweep_projectile` sweeps a ball exactly (`ball_cast.rs`): a ray from its centre against the target grown by its radius, solved in closed form in `f64` in the collider's frame (faces moved out by the radius, cylinders round the edges, spheres round the vertices), for boxes, hulls, balls, capsules, triangles, meshes and height fields (their triangles under the ray, in 2 m pieces) and compounds of those, round forms included; a cylinder or cone still takes parry's cast. A start within the radius is a hit at 0, `penetrating`. Against a 200 m wall, a 10 m hull and an 800 m height field, from 1 m to 0.1 mm away, every hit is within 4e-6 m and 0.02° of the true touch, none missed (parry's stopped up to 1.5 cm short and missed 2 of 75 near starts). The city benchmark is faster: serially 0.90 to 1.26 ms against 1.65 to 2.18 ms, on 3 workers 0.39 to 0.54 ms against 0.70 to 0.78 ms, on one 4-vCPU host. Other sweeps keep parry's cast; the `test-faults` token `phys27` restores it for projectiles.

**Done (exact ball sweeps and rays for a scene query, PHYS-55, done).** `SceneQuery::sweep_ball` is the projectile's exact ball for a direction and a length, and `raycast_exact` an exact ray (`ball_cast/ray.rs`): closed forms in `f64` in the collider's frame, on boxes, hulls, balls, capsules, triangles, meshes, height fields and compounds of any size. A ray at a mesh's edge or vertex always meets a triangle there. Both are asked for by name; `sweep` and `raycast`, and so cameras, are unchanged to the bit by it (a height field has changed `raycast` since: PHYS-58). On the rows of PHYS-27 and on a tilted box 200 m across both are within 5e-6 m and 0.02° with none missed, on one 8 km across within 1.6e-4 m, where `sweep` is up to 5 cm and 62° off and misses 15 of 2,370. A cylinder or cone is still parry's. A mesh or height field is walked only where the query passes it. The wheels of `euc_vehicles` use both.

**Done (every ray meets a height field exactly, PHYS-58, done).** parry's ray slips through a height field between two cells or triangles, in up to 27 % of rays aimed there. On a height field every ray (`raycast`, `raycast_all`, the batches, a projectile without a radius, rewound views, static batches, regions) is now the exact ray, which walks the field's cells in `f64`. It gives parry's hit within 1e-4 m, from the same side and with the same feature, and mends the hits parry missed or found on a later slope. A ray that starts on the field's top and leaves it is not stopped where it starts, `raycast_exact` included; that a start is on the field reaches 2 mm at 2 km, and a ray down from the surface itself is unspecified. A 100 m ray costs about half of what it did (5.7 to 2.7 µs over hills it does not meet); 20 m straight down costs 0.22 µs for 0.18. Two tiles side by side are colliders of their own; PHYS-59 closes the gap between them.

**Done (rays meet the border between two height fields, PHYS-59, review).** Two tiles side by side can have a gap of `f32` rounding between them, which up to 30 % of rays aimed at the very border slipped through. A ray now meets a height field up to 4e-7 of its largest coordinate past its outer edge (0.05 mm at 128 m, 0.8 mm at 2 km), in the outermost triangle's own plane, and the query tree's box of a field is that and 1 mm larger. No ray slips on the same rows, where four tiles meet, across a region's edge, in a static batch or in a rewound view. The edges of holes and every hit over the field are unchanged to the bit. Two tiles met at one travel are a tie, which every query now gives to the lower collider handle. A ray costs 3 to 4 % more. Limits: a ray that passes beside the whole terrain by less than that meets it; tiles placed further apart are not closed; a shot within that of a ridge along a border can bounce twice; a ray within about 5 degrees of steep ground can still slip (2 of 630,000). With regions the coordinate is from the region's origin.

**Done (a speculative contact the motion does not reach is dropped, PHYS-57, done).** A fast body's contacts look up to 0.5 m ahead and the solver takes each for an endless plane, so a car 0.28 m over a tilted road of slabs was stopped by the end of the next one. A contact more than 2 cm off is now dropped when `unreached.rs` proves, along one direction and for the whole tick, that the two shapes stay over 5 mm apart, with every triangle or piece in the way of the other, and with a kinematic body going to its target; one whose own normal is that direction stays, so stacks are the same to the bit. Of 30,000 passes over seams of boxes, hulls, meshes, a batch and height fields at 20 to 80 m/s and up to 20 degrees none is caught (8,563 were). The step costs under 1 % more instructions. Limits: a box that starts under 2 cm above the road, or slides on it, has ordinary contacts and can still catch on a seam until PHYS-09d (1 cm up, at most 7 of 60 starts on boxes and about 15 on fields); and a body struck and turned aside within the tick can end deeper in a wall, by over 1 cm in 2 of 1,008,000 body-ticks up to 29 m/s and 56 at 60 to 90 m/s, and goes through a 4 cm wall 1 % more often than the backend alone lets it at that speed (accepted: `reviews/rays-kernel-seams-handling-ruling.md`, C; PHYS-11 allows none).

**Done (simulation workers by default, PHYS-43, done).** `PhysicsPlugin::install` inserts `SimJobs` with `physics.sim_workers` workers when a game gives none (new setting, 0 by default, which picks one fewer than the machine's cores, at most 8, since the calling thread helps; read at install, so a change takes effect at the next start; `PhysicsWorldDesc::sim_job_workers`), so a default game's ballistics sweeps on jobs. `sweep_projectiles_on` keeps its Morton order and its results in that order per thread, taken out for the batch so a nested batch on the same thread is safe, and each job writes its own part (`parallel_chunks_mut`); `batch_raycast` writes `out` in place the same way. A warm batch allocates nothing for its data, only the pool's two allocations a job and the scope's one (65 for a 2,000-item batch of 32 jobs; none needs KERN-31). Results are identical at any worker count. The default path is inside the 1.0 ms hard limit on a quiet 4-vCPU host with 3 workers: 24 of 24 rounds at 0.77 to 0.98 ms, against 2.3 to 2.5 ms serially (batch 12, main a0c4ccda); the margin is thin, and the reference runner settles it (VER-20). A ball's sweep is almost all parry's shape cast, about 1.6 µs a cast, so a faster serial batch would mean other results.

**Done (worlds share one pool, PHYS-44, done).** A world without `SimJobs` no longer gets a pool of its own: `PhysicsPlugin::with_jobs` names the pool, such as the app's (`App::shared_jobs`, `SimJobs::of_app`) or a client's `Client::jobs`, and without one `install` takes `SimJobs::shared(physics.sim_workers)`, the process's pool for that worker count, held weakly so it lives while a world holds it. Two worlds in one process (test worlds, headless sessions, server matches) run on one pool; results are the same at any worker count as before. Test: `tests/projectiles.rs` `physics_worlds_share_the_process_pool`.

**Done (an app's physics runs on the app's pool in the app's mode, PHYS-46, done).** `PhysicsPlugin::install_in(app, world)` gives a world without `SimJobs` the pool `with_jobs` names or else the app's own (`SimJobs::of_app`), never the process's shared pool, and refuses a pool whose job mode is not the app's (`PhysicsError::JobModeMismatch`), so a Deterministic app's physics never runs on a Normal pool. A `physics.sim_workers` count that a supplied pool does not run is logged once per install, so once per world (`PhysicsPlugin::unrun_workers_note`). `install(world)` is for a world with no app and is unchanged: it does no mode check. **Done (PHYS-47):** netcode's backstop, `NetcodeServerPlugin::install` and `NetcodeClientPlugin::install` refuse a world whose `SimJobs` pool runs in another job mode than the app's (a world with none counts as Normal), naming `install_in` and `with_jobs` (test `euc_netcode/tests/plugins.rs` `netcode_refuses_physics_on_a_pool_outside_the_apps_job_mode`); whether `install` should require an app at the next API break is a decision for a person in the build spec (delegated ruling: (b), amended). Netcode's held and predicted ticks step physics on the world's pool (NETC-56, done), and the headless hosts take the game's pool through the desc's `jobs` (KERN-43, done); a host that refuses a world on another pool is KERN-49. Tests: `tests/projectiles.rs` `physics_runs_on_the_apps_pool_in_the_apps_mode`, `a_sim_worker_count_a_supplied_pool_ignores_is_noted`.

**Built (nearest-hit ray walk, BEH-23, in part).** `SceneQuery::raycast` walks each query tree's BVH (parry's `Bvh::traverse`) and prunes every node the ray enters beyond the nearest hit found so far, instead of collecting every leaf the ray crosses and testing each. A node passes the full walk's own box test first. A node that test puts beyond the nearest hit is pruned only if its box, grown by a margin `g` in space, is not entered within the nearest hit plus `g`. The margin is in space because the rounding is: a box's faces are its pose plus or minus its half extents, rounded to an ulp of the coordinates, and a ray entering a face at a shallow angle magnifies that in its entry distance by 1 / the face's axis of the direction, without limit. `g` is 4e-6 of the ray origin's largest coordinate plus the hit distance plus 1 m (4 µm at the origin, 4 mm at 1 km), about ten times the rounding of any coordinate the ray reaches within the bound, so a collider whose hit ties the best is never pruned anywhere in a region, at any angle: the nearest hit and its tie-break (distance, then the lower collider handle) are the full walk's. A rewound or masked tree keeps the old full walk. In `bench_perceive` the raycasts fell from 1,124 to 619 instructions a ray (Callgrind, 69,615 rays). `the_pruned_ray_walk_is_the_full_walk` checks it against `raycast_all` on 140,000 seeded rays in scenes from the origin out to 3.9 km (the region limit is 4,096 m), with exact ties within and across the static and dynamic trees, rays along shared faces, at distance 0, and into walls at a shallow angle from a few mm beside them. It fails with a margin on the distance alone (as first written), and with the margin cut to 4e-8; it passes at 1e-7 (`EUC_RAY_SOAK=<n>` casts n times the rays).

**Done (per-triangle materials, PHYS-02).** `ColliderDesc::triangle_materials` (and the `Collider` component's `triangle_materials`) gives a triangle mesh a material per triangle in index order, so one level mesh can be concrete, metal and glass. Ray hits, shape sweeps, projectile sweeps and `SceneQuery::triangles` report the material of the triangle they touch, front or back face, and a mesh's `RayHit::feature` is now the triangle index. A count that does not match the triangles, or materials on a shape that is not a mesh, is refused with `InvalidShape`. Without them a collider keeps its one `material` at no extra cost. Contacts read them too since PHYS-83. Tests: `ray_hit_reports_triangle_material`, `sweep_hit_reports_triangle_material`, `triangle_queries_carry_each_triangles_material`, `meshes_without_triangle_materials_keep_one` and `ecs_colliders_take_triangle_materials`; the determinism tests are unchanged. A cooked height field's material per cell reaches the same hits, for a collider and for a static batch's part (TERR-03, review).

**Built (contacts read the triangle's material, PHYS-83, review).** What touches one part of a mesh or one cell of a height field slides, bounces and rolls by that part's material, on a collider, in a static batch and over a region's edge. `src/world/cover.rs` holds a collider's materials and is the one lookup from a part to its material.
- *A patch over several materials* has the mean of its points' friction, restitution and rolling resistance, each by how hard that point was pushed. Points of one material give its value to the bit. Where nothing has pushed yet, only points within 5 mm of the nearest count, so a tilted box bounces by the corner that lands.
- *Rolling resistance* is worked out as the solver takes the contacts, so a snapshot holds nothing new and a restore goes on to the bit.
- *`CollisionEvent::Impact`* names, for each side, the material that took the most push in that tick, the lowest id where two took the same.
- *On Rapier's step* a manifold has one friction and one restitution: with the engine's detection those of the part under its nearest point, and with Rapier's own those of the first part in the merged contact. So a slide over a border is not smooth there, and a flat box over one is named by one side. Rolling resistance is the engine's step's alone.
- *Known limits.* A body half on ice does not turn by itself, since both halves have one friction. A patch keeps at most four points, so a small spot under the middle of a large body does not count. A dynamic body has no parts with materials of their own, since it takes no mesh or height field.
- *Cost.* A part is looked up once, when its patch is found, and not every tick. Without such materials a step costs what it did. For 4,000 boxes on terrain whose material changes at every 2 m cell, each box over a corner of four, a step takes 2.4% more instructions than on the same terrain of one material (`bench_seam_covered`, `bench_seam_terrain`).
- Tests: `tests/grip.rs`, against the same ground all of one material, to the bit. Rulings: `reviews/phys83-ruling.md`.

**Done (ragdoll builder, PHYS-05).** A `RagdollDesc` lists bones parent before child, each with a model-space rest transform, a capsule between two points in its own space, a mass and `RagdollLimits` (a twist axis and twist and swing ranges). `PhysicsWorld::spawn_ragdoll` makes one dynamic body per bone at the given world poses and velocities. The velocity given is the bone origin's, and each body's centre of mass gets that plus the spin about the origin. It joins each body to its parent with the new `JointKind::SphericalLimited`, a ball joint with twist and swing limits measured from the rest pose; neighbours keep no contacts. A bad description or mismatched poses leave nothing behind. `ragdoll_pose`, `ragdoll_asleep` and `destroy_ragdoll` complete it. Bodies use an explicit mass with a capsule's largest moment about all three axes, which is stable whichever way a capsule points in its body. Physics knows no skeletons: animation's `RagdollRig` builds the description from a `RagdollProfile` and reads the bodies back into a pose. Whether a ragdoll is cosmetic or authoritative is the game's choice of world; the builder does not decide. Tests: `ragdoll_pile_settles` (20 ten-body ragdolls dropped in a heap are all asleep after 5.6 s; the gate is 8 s, every child stays within 2 cm of its joint and nothing sinks), `ragdoll_spawns_at_the_pose_with_its_velocities`, `ragdoll_joint_limits_hold`, and in animation `ragdoll_matches_pose_at_spawn` and `bad_profiles_are_refused`. Drive targets came with PHYS-12b; blending a ragdoll back into animation is still to come (ANIM-12).

**Done (collider cooking, PHYS-04, done).** Two L0 crates. `euc_physics_format` owns the `.mphys` format: `encode` writes a `CookedShape` (convex hull, compound, triangle mesh or height field) in canonical form behind the 96-byte header, and `decode` checks the header, the payload length, every count against `DecodeLimits` before allocating, the payload hash, finite numbers, indices, material and hole arrays, the bounding box and the canonical form, and never panics. It depends on no parry or rapier crate. `euc_physics_cook` cooks over parry3d `=0.31.1` with enhanced determinism and returns the file, its blake3 and a `CookReport`: `cook_trimesh` welds bitwise-equal positions, drops zero-area triangles with their materials and keeps the source triangle order; `cook_heightfield` quantises heights to 16 bits (error within half a step) with hole bits; `cook_convex` makes one hull (`ConvexMode::Hull`) or runs parry's V-HACD on one thread with exact hulls (`ConvexMode::Decompose`), then absorbs slivers into a touching part, merges to `max_hulls` by least added volume, and limits each hull's vertices by farthest-point selection, reporting the largest distance lost. `CookBudgets` (hulls, hull vertices, triangles, height-field samples, part volume fraction and ratio) reject bad colliders with the rule's name. Triangle-mesh and height-field cooks are `Strict`; convex and compound cooks are `PerHost`, and `host_math_fingerprint` (f32 `acos` and `cos`) keys them. `cook_fingerprint(kind)` goes in every header. The seven `physics.cook_*` settings are declared here; the asset pipeline reads them (APIPE-15), so they are live. `engine/licence_texts/parry3d.txt` carries the V-HACD BSD-3 notice. Tests: the format's round trip, canonical form, refusals, counts before allocation and 10,000 random and 8,000 mutated inputs; the cook's goldens (strict kinds pinned, convex kinds on the canonical host's maths), decompositions of an L and a U, the merge holding a budget parry alone exceeds, the vertex limit on a 65,536-triangle torus, budget rejections, invalid input, and parallel cooks matching serial ones. The asset pipeline cooks mesh colliders with them (APIPE-15, in the asset-pipeline spec).

**Done (loading cooked colliders, PHYS-16, done).** `ShapeRef::Cooked(CookedShapeRef)` puts a `.mphys` shape on a collider. `CookedShapeRef::decode` checks the file with the default `DecodeLimits` and also refuses a hull the backend cannot take as is (open, an edge used twice the same way, or not convex), so hostile bytes are an error and never a panic; the ref holds the decoded shape and its bytes behind an `Arc`, compares and hashes by the blake3 of its bytes, and serialises as the bytes. Hulls load as convex meshes with no hull computation, compounds as those at identity, triangle meshes as stored with their cooked triangle materials when the collider gives none, and height fields dequantised with holes as removed cells. `PhysicsWorld` keeps one backend shape per content hash while any collider holds it (`cooked_shape_count`). Tests: hull loading keeps the cooked vertices, a ray hits each compound part, cooked and overriding triangle materials, height-field samples within half a step and a hole with nothing under it, shared backend shapes, hostile bytes, serde, and a scene of cooked shapes bit-identical across 0, 1, 2 and 4 workers.

**Done (binary snapshots and filters, PHYS-07, done).** `PhysicsWorld::snapshot_filtered` takes a `PhysicsSnapshotFilter` (`BodySelection::All`, `Moving` for dynamic and kinematic bodies, or `Only` a list; unknown handles are refused) and keeps, per body, its pose, velocities, sleep state and sleep timer, a kinematic body's next target and its last `BodyMove`, plus the handles of the joints whose two bodies are both kept (a restore checks they still exist; joint warm-start impulses are not kept). `PhysicsSnapshot::to_bytes` writes the versioned `MPSN` format (magic, version 1, the world's tick layout hash, tick, body and joint counts, then each field as its own array, little-endian); a full snapshot writes every body's state the same way. `PhysicsSnapshot::from_bytes` reads it and never panics: truncated, trailing, non-finite, non-unit-rotation, out-of-order or impossible-count bytes are the new `PhysicsError::SnapshotCorrupt`, another version is `SnapshotMismatch`. Restoring a body-state snapshot sets the tick and those bodies and leaves every other body alone; if any of its bodies is gone or changed kind, or a joint is gone, nothing changes and it is `SnapshotMismatch`, and a position beyond `WorldPos::MAX_LOCAL_RANGE` changes nothing and is `OutOfRegion`. It rebuilds the static query tree only when it moves a static body. The solver's contact cache (warm-start impulses) is not kept, and a restore leaves the world's current contacts in place. Kinematic bodies (the characters prediction rolls back) and bodies with no contact in the resimulated ticks resimulate bit for bit. Awake bodies in contact do not: an awake pile drifts about 0.37 mm in 16 ticks after a body-state restore, and two resimulations from the same snapshot can differ by about 1 mm, depending on the world's state at restore. `snapshot()` stays the full in-memory copy, contacts included, and is the bit-exact rollback. Budget: `bench_snapshot_restore` (2,000 bodies, the moving filter, taken and restored in memory, as a rollback does) is the row's benchmark. On a 4-vCPU cloud VM (Xeon, 2.1 GHz) in release it takes about 0.32 ms, which exceeds the 0.1 ms row and its 0.2 ms hard limit on this VM; through the bytes (`bench_snapshot_restore_bytes`) it takes about 0.70 ms, and the full snapshot taken and restored (`bench_full_snapshot_restore`) about 1.0 ms. PHYS-17 owns the cost, and the reference-machine run is an open person check. Tests: `binary_snapshots_round_trip`, `filters_keep_only_what_they_name`, `filtered_restore_resimulates_the_filtered_bodies_bit_identically` (a kinematic mover, a spinning faller and a sleeping ball, in memory and through bytes, while a pile beside them keeps moving), `an_awake_pile_in_contact_resimulates_within_a_bound` (within 5 mm over 16 ticks), `a_restore_onto_a_different_world_changes_nothing`, `hostile_bytes_never_panic` (every truncation, NaN, trailing and count checks, an out-of-range position, and byte flips at every offset read or refused and, when read, restore or are refused, and a restored world steps) and `a_body_state_restore_keeps_the_static_query_tree`.

**Done (snapshot and restore cost, PHYS-17, done).** `PhysicsWorld::snapshot_filtered_into`, `PhysicsSnapshot::to_bytes_into`, `PhysicsSnapshot::read_bytes` and `PhysicsSnapshot::bodies_into` reuse the caller's buffers; `PhysicsSnapshot::default()` is an empty body-state snapshot to start from, which no world restores. A refused `_into` call leaves an empty snapshot. Taking `All` or `Moving` walks the backend's body arena beside the body metadata in handle order (the joint anchor is skipped), the reader fills the bodies in one pass over the bytes, the writer reserves the exact size and never clones the states, and a restore walks the metadata over the snapshot's handle span, so the in-memory path allocates nothing per body. The `MPSN` bytes are unchanged. `bench_snapshot_restore` now measures a rollback: it takes this tick's states and restores another tick's, so every backend setter writes (restoring the state just taken skips most of them, and took about 0.083 ms). On the 4-vCPU cloud VM in release it takes about 0.14 ms (about 0.35 ms before), over the 0.1 ms row and under the 0.2 ms hard limit on that VM; through the bytes, with reused buffers and the same two states, about 0.50 ms; the full snapshot, which clones the whole backend state, still about 1.1 ms. With rapier's public setters, the rest of the changed-state cost is mostly `set_position`'s world mass-property update, which stays as long as the backend keeps the bodies (PHYS-10e). On the in-house step it was counted: 13% of the cost for bodies apart, and 5% for bodies in contact (PHYS-67). The owner accepted the miss on the cloud VM (2026-11-20); the reference-machine run is carried to VER-20, where a result over 0.2 ms reopens PHYS-17 as a defect and one over 0.1 ms goes to a person as a budget question. Tests: `the_binary_format_is_unchanged`, `into_variants_match_and_refuse_cleanly` and `snapshot_filtered_into_reuses_its_buffers`.

**Done (rewind buffer, PHYS-08, done).** `PhysicsWorldDesc::rewind_ticks` (the live `physics.rewind_ticks`, default 48 since NETC-06 so 350 ms of `netcode.server_rewind_ms` fits at 128 Hz, clamped to 64) and `rewind_max_colliders` (`physics.rewind_max_colliders`, default 6,000) size a `RewindBuffer` the world owns outside its simulation state (`PhysicsWorld::rewind`; `None` when `rewind_ticks` is 0). After every `step`, and after a restore, it records one slot of `rewind_ticks + 1`: the pose of every hit-relevant collider on a dynamic or kinematic body (a `hit_index` kept with attach and detach, so nothing else is walked), 40 bytes each in handle order, with each collider's shape, layer, tag and materials kept once in a side table. Slots past the collider budget keep the lowest handles and count the rest in `RewindStats::dropped`; recording allocates nothing in steady state. A teleport or restore marks a pose as a jump, so it is not interpolated across. A hit-relevant collider that leaves the hit set (a static removed or teleported, a body destroyed, a collider detached) is kept as cover at its last pose with its removal tick, the first tick whose state lacks it, until that tick leaves the window, and a view at V includes it iff V is before that tick. `RewindBuffer::view_at(&live_query, view_time)` returns an owned `RewoundView` (`Send + Sync + 'static`, derefs to `SceneQuery`): the live static tree by `Arc` and a tree of the hit-relevant colliders interpolated to the view time (positions linearly, rotations by a shortest-arc slerp from `euc_math::det`), plus the cover. Each interval between two slots has one tree, built the first time a view needs it and shared by every view in it; its leaves are one per body (and one per cover), bounding the body's colliders at every fraction, and a query tests each collider's own bounds inside a leaf it reaches. A time outside the window is `PhysicsError::RewindOutOfRange`. `pose_at` and `rewound_batch_raycast` complete it. A restore to tick T drops newer slots, records T again and drops cover whose removal the restore undid; a collider handle reused after a restore gets its own record. A static moved twice in the window keeps one pose per view time. Rewinding never mutates the world: with rewind on or off the same steps give the same `state_hash`. Memory at 16 clients × 20 hitboxes × 33 slots, every interval tree built, is about 0.98 MB (`stats().memory_bytes`, pinned under 1 MiB, 1,048,576 B; removed cover counted). Benches on a 4-vCPU cloud VM in release, with turning hitboxes: recording with the step at 16 × 20 0.06–0.11 ms (0.05–0.07 ms with rewind off); lag compensation alone for one tick at 16 clients (`bench_rewind_rays_16`: the new interval tree, 16 views, 40 rays) 0.27–0.48 ms, over the 0.1 ms row, mostly building the 16 views; `rewound_batch_raycast` of 500 rays at 150 players (`bench_rewind_rays`) 0.32–0.50 ms on 4 workers and 0.35–0.38 ms serial, over the 0.15 ms row, mostly the rays. Tests: `rewind_query_hits_past_position` and 24 more in `tests/rewind.rs`.

**Done (rewind view cost, PHYS-19, done).** A rewound view no longer builds every hitbox's query entry: it holds the interval's tree and poses a hitbox the first time a query reaches its interval bounds, once per view. Interval trees share their slots' entries and the side table by `Arc`; recording takes each collider's record from the previous slot with no lookup, and only a collider new to the window reads its metadata; an interval tree groups by body with one sort. Removed cover has its own tree with each record's `[since, removed_at)`, so removing cover no longer drops the interval trees. Results are unchanged (`a_lazy_view_hits_what_an_eager_one_does`: 20,000 random rays against eagerly posed views). Memory at 16 × 20 × 33 with every tree built is 684,720 B. On the 4-vCPU cloud VM in release: `bench_rewind_rays_16` 0.020–0.034 ms (the 0.1 ms row is met), a warm view 0.4–0.6 µs, one interval tree at 320 hitboxes 7.9–9.7 µs, recording 320 hitboxes 7.1 µs, and `bench_rewind_rays` 0.20–0.24 ms on 4 workers, still over its 0.15 ms row.

**Still open (PHYS-19).** `bench_rewind_rays` is over its row; what is left is the ray cost itself (the narrow phase at 3,000 hitboxes, rays not in Morton order, 4 workers on a 4-vCPU VM). The benches on the reference machine are a person check.

**Done (subset step, PHYS-18, done).** `PhysicsWorld::step_subset(jobs, dt, bodies)` steps one tick in which only the listed dynamic bodies move, for client prediction. It checks the list first (sorted and deduplicated; an unknown handle is `StaleHandle`, a static or kinematic body `InvalidValue`, and a refusal changes nothing). Proxies are chosen from the bodies' current poses (collider poses are stale after a restore or teleport): every unlisted dynamic body in rapier's awake set (which holds an earlier call's proxies though they are flagged asleep), every sleeping one in reach of a listed or moving kinematic body this tick, and every one sharing a contact pair (touching or not) or a joint with those, closed over contact pairs and joints, because rapier wakes every contact neighbour of a body whose type changes; a debug assertion checks that every body left alone is still asleep. Each proxy is held as a kinematic body with its pairs kept active (`KINEMATIC_FIXED | KINEMATIC_KINEMATIC`); afterwards its type, CCD flag and active types come back and its MPSN state (pose, velocities, sleep flag and timer) is written back. A proxy that was asleep wakes with its island on the next step; its resting contacts go into the impact memory, so that wake raises `Wake` but no `Impact`. Kinematic bodies go to their targets with their `BodyMove`s. Events are only those of pairs with a listed body, sleep and wake only for listed bodies; joints never break, and no rewind slot is recorded. Tests in `tests/step_subset.rs` (19) name S1 to S8 and the review's cases: a restore then subset (current poses), two subset calls with no step between, a row of touching sleepers, a kinematic body reaching a sleeper, a sleeping pile in reach, joint drift, joints over the limit, the pawn crossing a trigger, full-snapshot rollback against a world that never ran it, and determinism across 0, 1, 2 and 4 workers. On a 4-vCPU cloud VM in release, `bench_step_subset_quiet` (one listed body and a kinematic pawn among 300 sleeping bodies out of reach, 32 calls) takes about 0.72 to 0.78 ms, the physics figure read against the 0.8 ms `bench_resim_window` row; the stress `bench_step_subset` (150 of them awake) about 6.5 to 6.8 ms, nearly all of it the backend stepping every awake body. `put_to_sleep(body)` (VEH-18) puts a dynamic body to sleep at the end of the next step whatever the sleep thresholds say, for a body that something other than physics holds still.

**Still open (PHYS-18).** Rapier steps every awake body, so the stress bench is far over the row; the in-house step solves only the islands of listed bodies (PHYS-10e, 0.85 ms). The reference-machine run is a person check.

**Done (external stepping and the drawn pose, NETC-13, done).** `PhysicsPlugin::with_step_mode(StepMode::External)` keeps `physics.sync_in`, `physics.step` and `physics.sync_out` in the schedule but makes `physics.step` do nothing, for a client whose netcode steps the world (`PhysicsWorld::step_mode()`); `new` keeps `Full`. `VisualOffset { translation, rotation }` beside `WorldTransform` is render-only: `WorldTransform::drawn(Option<&VisualOffset>)` and `drawn_transform(&World, Entity)` give the drawn pose, and no simulation path reads it. With NETC-15 (done) `drawn_transform` takes the offset of the nearest of the entity and its `ChildOf` ancestors, so a child is drawn rigidly with its smoothed ancestor (`a_child_is_drawn_with_its_ancestors_offset`).

**Done (tick interpolation of the drawn pose, REND-17, done).** `tick_interp.rs`. A tracked entity is drawn between its last two tick poses at the frame's alpha, inside `drawn_transform`, so every presentation reader gets it with no change of its own. `PreviousTransform { pose, teleport }` is the pose at the tick's start: sparse (it never moves an entity between tables) and not reflected, so it is in no snapshot, state hash, rollback or replicated state. `TickAlpha(f32)` is the frame's factor. `TickRecorder::record` runs as a tick begins: it copies each tracked entity's pose to its previous pose, clears `teleport`, starts tracking every root entity with a `WorldTransform` and a dynamic or kinematic `RigidBody` at its pose then (never from a default pose; a child is never tracked by default, a mover without a body is tracked with `PreviousTransform::track`, and `NoTickInterpolation` keeps an entity out), and sets the alpha to 1. At alpha 1, or with no `TickAlpha`, `drawn_transform` is the pose it was before, bit for bit, and does not enter the new walk, so nothing that runs in a tick can read a frame's alpha. Below 1 it walks the `ChildOf` chain once (16 links): the nearest tracked holder's blend (position lerped in `f64`, rotation by `rewind.rs`'s short-arc slerp), carried rigidly to an untracked descendant, then the nearest `VisualOffset` about its holder's interpolated pose. A move outside `Tick` says what it was: `PreviousTransform::shift` for a correction (the whole segment moves) and `snap` for a discontinuity (the current pose is drawn until the next tick begins); there is no distance heuristic. `TickInterpolationPlugin` records at `RECORD_PREVIOUS_ORDER` (-100) in `Tick` and publishes `TickClock::alpha` at -100 in `LateLatch`; a world stepped by hand calls `TickRecorder::record` and `publish_tick_alpha(world, alpha, ticks_ran, ticks_due)`, which holds the alpha at 1 from a frame that ran fewer ticks than were due until a tick runs again, so a paused game holds still. Only windowed clients install it; nothing installs it yet (GAME-29 will). A steady record and a drawn pose allocate nothing (`tests/tick_interp_alloc.rs`, which prints the cost: on the 4-vCPU cloud VM, in release, the record is 34 ns an entity and `drawn_transform` 53 ns blended against 24 ns at alpha 1). Posing systems at `POSE_COLLIDERS` read `WorldTransform`, never the drawn pose. Not built: animation pose rows still change at tick rate. 2D entities are interpolated in the canvas, not here (`euc_renderer::TickPose2d`, REND-29), since a lean 2D client links no physics. **Snap count (REND-28, done).** `PreviousTransform::snaps` counts the entity's discontinuities (wrapping): `snap` and a teleporting `shift` add one, `hand_over` copies it, and the record keeps it while it clears `teleport`. `drawn_snaps(world, entity)` reads the count of the holder `drawn_transform` blends the entity with (0 when none is tracked), so a drawer with motion history teleports on a change even when a frame ran two ticks after the snap; the character feature does (`snaps_count_discontinuities_and_survive_the_record`). The alpha is also reset to 1 as a frame begins (`reset_tick_alpha`, first in `PumpOs`), so only `LateLatch`, `Extract` and `Present` see a frame's alpha: netcode's re-simulation in `NetReceive` reads today's pose. `WorldTransform::interpolated` returns the previous pose itself at alpha 0 and below, never a computed one.

**Drawn cuts outside tick interpolation (NETC-26, done).** `DrawnCuts(u32)`, a wrapping count of teleports on an entity drawn outside tick interpolation (netcode's remote entities, which carry `NoTickInterpolation`). Whoever draws the entity bumps it (`DrawnCuts::bump`, registered sparse). `drawn_snaps` returns it for an entity, or ancestor, with no tracked `PreviousTransform`, so a camera following one and a drawer keeping motion history cut as they do on `PreviousTransform::snap`.

**Done (query filters for lag compensation, NETC-07, done).** `QueryFilter` has two more fields, set with `skip_rewound()` and `only_body(body)`: `skip_rewound` leaves out hit-relevant colliders on bodies that are not static, the ones a rewound view replaces (query entries carry `hit_relevant`; a rewound view's are all hit-relevant, removed cover is static), so a projectile swept in a shooter's past sweeps the live world with it and the rewound view for the movers; `only` keeps one body's colliders, for casting a drawn body alone. Test: `query_filters_leave_out_rewound_movers_or_keep_one_body` in `tests/rewind.rs`. Since NETC-18 `QueryFilter` is `#[non_exhaustive]`: outside the crate it is built from `default()` and its builder methods, or by setting fields on a copy. Still open: statics created, moved or destroyed inside the rewind window are taken live by a view (PHYS-20).

**Done (a static-only sweep for extrapolation, NETC-46, done).** `SweepShape::new(&ShapeRef)` builds a shape once (refusing a non-positive or non-finite size), and `SceneQuery::sweep_statics(&SweepShape, from, rot, dir, dist, &QueryFilter)` moves it against the static tree only and reports the first hit, allocating nothing. A start in contact that moves away from or along a surface is not a hit, so a shape resting on the ground slides over it. Netcode uses it to stop a remote entity's extrapolated pose short of level geometry; nothing a step or lag compensation reads changes.

**Done (a pairwise cast and a kinematic body's target, NETC-42, done).** `SweepShape::cast_against(from, rot, dir, dist, &other, at, at_rot)` moves one built shape against another standing outside any scene and returns the distance to first contact (a start in contact moving away or along is not a hit), allocating nothing; `PhysicsWorld::kinematic_target(body)` gives the pose a kinematic body moves to in the next step. Netcode uses both to lead remote proxies to the predicted tick and stop one at the client's own character, which is moved by queries and has no collider.

**Done (statics in the rewind window, PHYS-20, done).** A rewound view sees the statics that stood at its time. Every static collider that is detached, destroyed or teleported is kept as removed cover at its old pose with `[since, removed_at)`, hit-relevant or not (the query entry keeps its own `hit_relevant`), so static cover that is not a hit target is no longer forgotten. A static collider attached, or teleported, inside the window is kept as a changed static with the first tick whose state has its live pose (`since`, the world tick + 1, as removal ticks are); a view at a time before `since` leaves the live collider out of its static tree, through a masked tree over the shared live one with the hidden handles sorted, and a teleported one is in the view at its old pose as cover. A static built and destroyed in the window is cover only between the two. A change no view can come before (one before the first step) is not kept, so a level loaded before the first step adds nothing; changes leave with the window. With no static changed in the window a view shares the live static tree as before. Removed cover and changed statics together count toward `physics.rewind_max_colliders`; past it a change is dropped, counted in `RewindStats::dropped`, and the view sees the live pose. `RewindStats::changed_statics` counts them and `memory_bytes` includes them. A full restore undoes every change after its tick; a body-state restore undoes a teleport of a restored static body, not an attachment. Tests (`tests/rewind.rs`): a wall built three ticks before the newest is not cover at a view ten ticks back and is at one tick back, hit-relevant or not, and leaves with the window; a wall destroyed three ticks back is cover ten ticks back, hit-relevant or not; a wall teleported five ticks back blocks at its old place before then and at its new one after; a wall built and destroyed in the window; statics that never change give the live hits and no changes, and a full restore takes a change away; past the budget a change is counted and seen live; the existing teleport test now expects the new pose to be left out before the move. `memory_at_sixteen_clients_stays_under_one_mebibyte_and_does_not_grow` still holds, and `euc_gameplay_net`'s cover tests are unchanged. In release on the cloud VM, `bench_rewind_rays_16` is 0.036 ms median and `bench_rewind_rays_16_changed_statics` (eight static walls teleported across the rays' plane inside the window) 0.026 ms, both inside the 0.1 ms row.

**Done (views a dropped static affects, NETC-52, done).** `RewindBuffer::misses_dropped_static(at)` is true while the latest dropped static's removal or change took effect after `at`: the view misses the removed static, or sees the changed one at its live pose. It is false while no static has been dropped. Netcode counts such views as `LagCompensationStats::degraded`.

**Done (calls for a predicted spawn's body, NETC-22, done).** Three calls let netcode keep one first-step rule on both sides and hand a predicted spawn's body to the server's entity. `sync_in_entity(world, entity)` runs the body part of `physics.sync_in` for one entity at once: its body is made from its `RigidBody`, `Collider` and `WorldTransform` (or updated, as the sync would), and the next sync finds the link and keeps it. `PhysicsWorld::hold_body(body)` holds an existing dynamic body out of the step that follows, as `hold_first_step` holds one the sync creates: disabled, so the step does not move it and nothing collides with it. **A held body**, by either call, is also left out of scene queries and of the rewind slot until the step after the held one starts (`PhysicsWorld::is_held`), so the tick it is made in ends as it would with the body not made yet; its pose and velocity can be read and set. For lag compensation this means a remote client can see a just-spawned dynamic body, at its spawn pose, for one tick in which rewind slot N lacks it: a shot at view time N neither hits it nor is blocked by it. Kinematic and static bodies are never held. `PhysicsWorld::rebind_entity(from, to, rigid, shape)` gives the body the sync made for `from` to `to` in place: the same body and collider handles, order, pose, velocity and contacts, so a body-state snapshot taken before still restores it. It updates the sync's link, the body, each of its colliders, a pending hold and the rewind buffer's records of the body, so `body_of`, `body_entity`, a live query hit, a rewound query hit inside the window and a contact event all name `to`. It has one purpose, netcode's adoption of a predicted spawn. **The opt-in.** `PhysicsWorld::set_allow_rebind(true)` allows it on a world; it is off by default and only netcode's client plugin turns it on, so no server world can have a body's entity or its rewind records rewritten, which hit claims and the line-of-sight sampler are judged against. It refuses, with nothing changed: on a world that does not allow it (`PhysicsError::RebindNotAllowed`); when `from` is `to`; when `from` has no synced body; when `to` already has a body or a link; and when `rigid` or `shape`, the `RigidBody` and `Collider` `to` carries, differ from what the body was made from (the next sync would replace the body). `to` must also hold `from`'s `WorldTransform` at the next sync, or the sync moves the body. `PreviousTransform::hand_over(world, from, to)` (tick interpolation, REND-17) lets `to` take `from`'s place on screen: it removes `NoTickInterpolation` from `to` and gives it `from`'s previous pose, teleport mark included, or removes `to`'s when `from` has none; netcode calls it at the same hand-over (`tests/tick_interp.rs`: `a_previous_pose_is_handed_to_the_entity_that_takes_anothers_place`). Tests (`tests/physics.rs`): `an_entitys_body_can_be_made_before_the_sync_and_held`, `a_rebind_that_would_break_the_sync_is_refused_with_nothing_changed`, `a_synced_body_moves_to_another_entity_in_place`, `two_runs_with_a_rebind_have_the_same_state`.

**Done (ragdoll angle in strict maths, PHYS-40, done).** The ragdoll's joint drive angle goes through `det::atan2`, so strict replays match across platforms.

**Done (hull vertex floor, PHYS-38, done).** The collider cook refuses a hull vertex budget below 8, so a cooked hull never has more vertices than its budget.

**Done (region grid, PHYS-06a, done).** `PhysicsWorldDesc::regions: Option<RegionGrid>` divides space into square regions on x–z (`RegionGrid { anchor, size_m }`: `anchor` the corner of region `(0, 0)`, `size_m` a whole number of metres up to `RegionGrid::MAX_SIZE_M`, 2,816 m, so that a body in any corner, out to `SEAM_MARGIN_M` (64 m) past the edge, and a static batch at a corner where four regions meet, are within `WorldPos::MAX_LOCAL_RANGE` of each origin they are measured from; PHYS-62). `region_of` puts a point on an edge in the region on its +x or +z side and always agrees with `bounds`; `origin` is the region's centre at the anchor's height. A grid world keeps one backend world per region, measured from that region's origin (`src/world/grid.rs`): engine `BodyHandle`, `ColliderHandle` and `JointHandle`s come from one world-wide allocator per kind and map to a region and its own handle. A body goes to the region that holds its position; `teleport_body` past its region's core and margin moves it, with its colliders, velocity and handles, to the region that holds the target. A region is made when a body first lands in it and dropped at the end of the step that finds it empty. Each region with an awake dynamic or a kinematic body steps as one job on the caller's pool (`parallel_chunks_mut`), the others only advance their tick, and events merge in region order and then in the world's event order, so state hashes are the same on any worker count (`tests/regions.rs`, and at 1,000 bodies and 600 ticks in release). `PhysicsWorld::region_grid`, `body_region` and `regions` (ascending; `(0, 0)` alone without a grid), and `PhysicsStats::regions`, `regions_active` and `beyond_margin`. Full snapshots clone every region and restore the region set; body-state snapshots of a grid world hold region-local poses with a `BodyState::region` each and write `MPSN` version 2 (each body's region after the kinds), which a world without a grid never writes: it writes version 1 byte for byte as before, and version 1 reads with every body in region `(0, 0)`. A world without a grid is unchanged: its state hashes and snapshot bytes are pinned against the code before (`no_grid_world_is_unchanged`). `physics.region_size_m` is live as `PhysicsWorldDesc::region_size_m`, which `grid_at(anchor)` uses. Bodies crossing, touching and joined across an edge, and `step_subset` on a grid world, came with PHYS-06e; the streaming of static batches comes with PHYS-06c.

**Done (queries and rewind across regions, PHYS-06d, done).** A grid world's `SceneQuery` holds one part per region: the region's own query, in the region's `f32` frame and with the region's own handles, shared by `Arc`, so a region whose query did not change costs nothing to publish (`src/query_regions.rs`). A ray or sweep is clipped in `f64` against the box around each part's colliders (grown by the swept shape's reach) and run in that part's frame from where it enters, so no query converts a world position to `f32` outside a region frame; parts are walked in `RegionId` order, skipped when the ray enters their box beyond the best hit, and replace it only when strictly nearer, so the first hit wins and ties go to the lower region. Overlaps and triangles run on every part their box meets and merge in collider-handle order; the closest point merges by distance, then body handle. Filters name engine handles and every result comes back with them; `collider_info` and `body_move` route through the same maps (`HandleMaps` in `region.rs`, which also keeps a removed handle for the rewind window). Batch rays and projectile batches keep their input order and their zero-allocation rule; a projectile batch is ordered by each start's cell from the grid's anchor (the order alone, never a result). The character mover runs on the one part its reach touches, in that part's frame, or near a seam on a view that merges the parts it touches into the frame of the region it stands in (filled again for each move there in room each thread keeps, PHYS-52, review; so no move allocates, and one at a seam costs about 0.8 µs more). Each region records its own rewind buffer in its frame with its own handles; between operations the buffers live in the world's `RewindBuffer`, which keeps the window's ticks, and each operation that may record lends every region its buffer and takes it back. A view is one rewound part per region with a live part or a buffer; a dropped region's buffer is kept for its window, so its past bodies and removed cover stay in views; `pose_at`, `stats` and `misses_dropped_static` answer for every region. A world without a grid is unchanged: its query has no parts and every path is the one before. Against the same scene built without a grid at an origin on the corner of four regions 150 km out (`tests/region_queries.rs`): 5,000 rays, half crossing a seam, hit the same colliders within 2e-4 m across the surface (a region frame rounds a pose to about 6e-5 m per axis 1 km from its centre); sweeps hit the same colliders and differ by no more than the backend's own spread for the same cast started elsewhere on its path (about 1.5 cm on casts of tens of metres); overlaps, closest points, triangles, projectile batches, batch rays on 0 to 7 workers, a character walking over both seams (within 5 mm over 60 moves, same ground and hits), and rewound rays at quarter ticks over a hitbox walking across a seam, one teleported to another region and cover removed in the window. `tests/region_alloc.rs` counts nothing allocated by warm rays, sweeps, closest points, projectile batches, the mover, on the seam too, and a rewound view on two regions. `tests/bench_region_queries.rs` times every row against the same scene in a one-region world: most are within 5%, and the rest are accepted in `reviews/physics-vehicles-recut-ruling.md`.

**Done (static collider batches, PHYS-06b, done).** `euc_physics_format` reads and writes `MPSB` version 1 (`encode_static_batch`, `decode_static_batch`, `canonical_static_batch`): an 88-byte header (magic, version, lengths, shape and part counts, the `f64` origin, blake3 of the payload), the embedded `.mphys` shapes deduplicated by content, then 48-byte parts; one canonical file per batch, hostile bytes an error, at most 65,535 parts, 4,096 shapes and 256 MiB. `PreparedStaticBatch::prepare(data, grid)` runs on any thread and touches no world: it builds one backend compound per layer and material for the primitive and convex parts (a cooked convex decomposition's hulls go into it), a backend shape of its own for each mesh or height field part, and the query tree over every part, posed in the home region's frame on a grid (and refused when its bounds leave that region's core plus the seam margin) or from `(0, 0, 0)` without one. Its query entries carry handles taken from the blake3 of the batch's bytes, the same on every machine and known before it meets a world: the body's index has its top bit set and part `i`'s collider shares that index with generation `h1 + 1 + i`; hits report `part` (`NO_PART` off a loose collider), the part's material, tag and backend feature, `entity` `None`. `PhysicsWorld::insert_static_batch` adds one fixed backend body with those colliders (no density, so the backend sums no mass properties) and one leaf to the world's `BatchLayer`, which a world keeps between queries and changes one leaf per insert or remove; the loose statics' tree is not rebuilt, and every query walks the loose statics' tree and then each batch whose bounds it reaches, with the pruned ray walk in each. A grid world inserts the batch into its home region and, as a ghost with backend colliders only, into each neighbour whose core plus margin its bounds reach, so contacts on either side of the seam see it and queries see it through the home region; its handles pass through the region maps unchanged. Batches live in the state, so snapshots and restores bring them back; rewind views read the current statics, and hit-relevant cover stays a loose collider. Insert and remove each send a `GeometryChanged` for the batch's bounds and layers; debug draw draws each batch's bounds as one box (`DebugCounts::batches`). The same batch twice in one world is refused. `bench_cell_insert` (a 5,000-part batch with hulls and a 64 × 64 height field into a world of 200 batches, insert plus the next `query()`): 0.036 ms in release in a cloud container, against 0.2 ms, for shapes the world had seen already; until PHYS-84 a cell with new ones took 2.8 ms. **Since PHYS-84 (review)** a prepared batch brings the in-house contact kernel's forms of its shapes, and of the pieces it is cut into, so an insert makes no form and hashes no shape: 0.041 ms with every shape new to the world. A world without a grid whose origin is not `(0, 0, 0)` takes a batch from `PreparedStaticBatch::prepare_at(data, world_origin)` at the same cost (0.016 ms at either origin in a 4-core container); one prepared for another origin has its query tree moved first, in its parts (1.3 ms), and answers with coarser rounding (PHYS-51, review). `PreparedStaticBatch::prepare_height_field` (PHYS-85, review) takes one height field as values, a `HeightFieldBatch`: the same ground as from its bytes, which are never made. The heights are hashed once, for the handles and for the contact form, and the handles are not those of a batch read from bytes.

**Done (bodies across region edges, PHYS-06e, done).** Before each step of a grid world (`src/world/seams.rs`) every body's region is decided once, on the calling thread and in handle order. Dynamic bodies of different regions form a **seam group** when their solid colliders' boxes, swept over the coming tick, meet and their layers collide; the contact pairs between dynamic bodies and the joints inside each region complete the group. A kinematic body joins a group by a joint only, a static body never. A group is simulated in one region: the one that holds all its centres, or else the first whose core and margin fit them all of its lowest `BodyHandle`'s current region, that body's home region and each other member's home region in handle order; a body in no group goes to the region that holds its centre. A group that fits no region's core plus margin stays whole in one region all the same, which gets copies of what is static under the bodies past its margin (PHYS-53, "The group rule"). A group that is wholly asleep is not moved, and not searched for. A transfer re-bases the pose once through `f64` and keeps the handles, velocities, sleep flag, joints and rewind history (no jump); it does not carry the backend's contact warm-start impulses or its private sleep timer, so a body may fall asleep up to `sleep_time_s` later after crossing. **Ghosts**, which no query, snapshot count or rewind slot shows: a dynamic body within `SEAM_MARGIN_M` of a neighbour that steps appears there as a kinematic copy whose contacts are detected and never solved, but only while a dynamic body simulated there can come near it within the tick, or can be swept past its sensor (PHYS-82d, review). A kinematic body has a solid copy in every region whose dynamic bodies it could touch, however far they reach past their core, so crates ride a long platform over a seam each in its own region; one that moves steps a sleeping region it can touch a body of. A loose static body that reaches a neighbour's core and margin gets a solid copy there, as static batches do. `create_joint` between regions moves the second body to the first's region, but never a static one: the joint is in the other body's region and holds on to the static's copy there, which is made if there is none and follows a teleport of the static. A body-state restore remakes a static's copies only when it moves the static, so what sleeps on one stays asleep. In a rewound view a filter's `exclude_body` and `only_body` find a body under the handle its region recorded it by, so they hold for a body that has crossed since, or crossed and come back, or gone. `step_subset` runs region by region over the same reachable set as a world without a grid. Events come out once per pair, in the order of a world without regions. `PhysicsStats::transfers` (since the world was made), `seam_groups`, `split_groups` and `ghosts` (the last step's). A world without a grid takes none of these paths. **Measured at 150 km** (`tests/seams.rs`): 10,000 bodies in free flight for 600 ticks, 22,948 crossings on 256 m regions and 2,465 on 2,048 m, have exactly the pose of a reference that follows the same tick rule and stores its position as the world does (`f32` in the frame of the region that holds it); against a position kept in `f64` they stay within 1.3 cm on 256 m regions and 10.3 cm on 2,048 m (the test holds 2 cm and 15 cm), which is the `f32` rounding of each tick's position and not the crossing. A box sliding over a seam at 200 km/h: contact impulse per tick within 0.55% of the run with no seam; path within 9.7e-5 m over 100 ticks and 1.41e-4 m over 150 on 256 m regions, and within 2.67e-4 m on 2,048 m, where the same slide as far from its region's origin with no seam is 3.89e-4 m off (the test also holds 4e-4 m). A 10-box stack on a seam moves 5.5 mm sideways and sleeps (5.7 mm away from it). 2,000 bodies over 4 × 4 regions for 1,000 ticks hash the same on 0, 1, 2 and 4 workers and after a restore at tick 300. Crates on a row of slabs 164 m long over a seam, which no region's margin holds, and a chain 480 m long that lies on the ground over three regions, are within 1 and 2 cm of a world with no regions for 240 ticks. A step of a grid world against one with no grid (`tests/bench_seam_step.rs`, on a shared 4-vCPU 2.1 GHz Xeon, no workers): 4,000 awake bodies few of which are near the edge 8.87 ms against 8.40 ms; 6,064 bodies and 1,000 joints with about 7 crossings a step 13.6 against 10.5 ms; 2,000 bodies in a line along the edge 9.45 against 6.75 ms, since each region also detects against copies of the other's; a pile of 2,000 asleep on the edge 0.19 against 0.03 ms. The handle maps, which the published queries share, are in pages, so a crossing copies the few pages it changes: about 5 µs a body at 6,000 and at 20,000 bodies. The list of pages, 8 bytes for each 128 handles, still grows with the world (PHYS-54, review).

**Done (cloth, PHYS-12a, done).** `ClothSim` (`src/cloth.rs`, `src/cloth/`) is one piece of cloth stepped with XPBD small steps. It is made from a plain `ClothMesh { positions, triangles }`, with vertices at one position (texture seams) welded, and never touches a `PhysicsWorld`: the caller steps it after the rigid step with the wind and a slice of `ClothCollider`s (sphere, capsule, or a convex of up to 64 planes, one plane being solid ground), each at its final pose with its velocity, so the substeps meet it on its way there. Edges resist stretch and shear, the two triangles on an edge resist folding from their rest shape, every particle is tethered to its two nearest attachments (`max_stretch`), air drag acts through each particle's area, and contacts have Coulomb friction and never throw. Attachments follow the cloth's frame (`set_frame`) or their own targets (`set_attachment`); `teleport`, or a frame jump over 16 m, carries the cloth as it hangs. `positions()` is the origin and the origin-relative vertices in authored order. A step allocates nothing and uses only `+ - * /` and square roots in a fixed order. `ClothQuality`, read from `physics.cloth_quality`, scales the authored substeps by a quarter, a half, 1 or 2; `euc_client`'s garment system sets it from the player's setting each tick (CHAR-41). `ClothDesc::self_collision` (off by default) keeps folds of the cloth out of each other, a little over half its longest edge apart. No tearing, and cloth is in no physics snapshot (a clone of a `ClothSim` is its whole state). Soft bodies are not built.

**Done (ragdoll drives, PHYS-12b, done).** `PhysicsWorld::set_ragdoll_drive_targets(ragdoll, targets, strength)` gives each of a ragdoll's joints a damped spring toward a rotation: `targets[i]` is bone `i`'s rotation in its parent bone's space, and the first bone's is ignored, since nothing holds it. `RagdollDesc::drive` is the spring at strength 1 (12 Hz, critically damped by default), scaled at spawn to the inertia of what each joint carries; `strength` from 0 to 1 scales it, and 0 is limp. A target outside a joint's limits moves to them. The targets hold until the next call, and bodies wake only when something changed, so a held pose sleeps. `ragdoll_local_pose` reads the pose back in the same space, for animation to blend out of. Drives are the backend's joint motors and are deterministic. They are kept in a full snapshot but not a body-state one, so re-simulation gives the targets again each tick, and they go with their joints across regions. Under gravity the test humanoid holds a pose within 0.022 rad and follows one swinging once a second within 0.12 rad. Animation does not use it yet (ANIM-12).

**Done (the contact kernel, PHYS-09a, done).** `src/narrow.rs` finds where two convex shapes touch: spheres, capsules, boxes, cylinders, triangles and convex hulls, every pair, within a prediction distance. It is the first part of the in-house narrow phase, crate-private, and the queries and the mover do not call it yet. A shape is a sharp core with a radius round it, so a capsule or ball needs no overlap search until its core is reached; pairs of these have closed forms, and so has a capsule, cylinder or hull over the inside of a flat of a triangle or a box, and a capsule clear of a triangle (PHYS-76, done). GJK measures other cores that are apart, separating axes part overlapping segments, triangles and boxes, and EPA cylinders and hulls. A contact has one normal and one to four points, each in both shapes' own frames and named by the vertex, edge or face it is on, so the names last from tick to tick. It works in `f64` in the first shape's axes and gives the same bits 1.5 km from the region's origin as at it. Over 490,000 random contacts it is within 1e-6 m of an independent `f64` reference; where parry disagrees (2,163 of 67,488, level capsules, edges and cylinders above all) the reference sides with it every time. It allocates nothing once its scratch is made, and counts the overlap searches that end before they prove their answer the least. In the random matrices only something near a cylinder's axis needed so many steps, which is a regression guard and not a proof about other cases. Rows of every kind of shape and of prisms near such an axis hold those contacts to the same 1e-6 m, or 1e-5 m for a cylinder with a cylinder or capsule; so do rows of prisms of 21 to 127 sides, since PHYS-09c.

**Done (meshes, height fields and compounds, PHYS-09b, done).** `contacts` in `src/narrow/midphase.rs` runs the kernel on every pair of parts that are near: a mesh's triangles, a height field's, a compound's pieces, against convex shapes and each other. It is crate-private. What it finds is put right for the parts beside: an edge inside a flat or hollow stretch pushes nothing sideways, and contacts on one flat are one patch of up to four points, so a floor in pieces holds a body as one slab does. Over 54,000 places on a height field, a mesh and flush tiles no contact tilted by more than 4.5e-5 or was off by more than 1.0e-5 m. A point is named by its triangle or piece as well as its feature, and the names last while a body rests. Surfaces are one-sided, unlike the backend's: a triangle pushes only out of its front, and a mesh that is not closed gets both windings in the step (PHYS-09c). A height field's outer border is taken to go on level, so tiles meet without a seam; separate meshes and colliders side by side do not (PHYS-09d). A 10 m body on half-metre cells takes 0.6 to 1.8 ms. Its trees are built when a shape is made, not cooked, so the format's version-2 midphase sections do not exist yet. It allocates nothing once warm and gives the same bits 1.5 km out.

**Done (in-house detection in the step, PHYS-09c, done).** A world can take its step's contacts from the kernel in place of the backend's detection (`src/detect.rs`), region by region, with the backend's broad phase and solver as they were. A game has it with the whole in-house step (PHYS-11c); by itself only tests turn it on. Contacts last from tick to tick: a pair that has not moved is not worked out again, last tick's way out and points are tried first, and impulses follow a point by its name or its place. All of it is in full snapshots, which go on bit for bit. A closed mesh wound outwards is solid; any other holds from both sides. A mesh or height field on a dynamic body is refused there; use a compound. A busy city step takes about twice as long as on the backend's detection (17 ms against 9 ms on a cloud VM, 2,500 bodies awake), and neither meets its budget there.

**Done (seams between separate colliders, PHYS-09d, done).** With in-house detection on, a contact with static ground is weighed against the other static colliders near the body before the solver has it (`src/narrow/beside.rs`, `src/detect/beside.rs`). One that only the side of a flush neighbour makes is dropped, and one at the rim of a mesh or a terrain tile is taken as if the next tile were part of it. So a body slides over flush boxes, meshes side by side, two static batches, tiles that meet at a ridge and the edge of a region as over one piece, and a real step, wall or lip still stops it. A body near fewer than two colliders costs nothing more than the look around; one on a border of terrain tiles costs about 35 µs a tick. Static ground only, and ground that was made or moved counts from the next tick.

**Done (contact solver, PHYS-10a, done).** `src/solve.rs` moves bodies one tick under gravity, forces and contacts, as a pure function on plain data; the step below calls it. Six soft substeps with two passes each after the bodies move, central friction held to the cone with a twist, a contact found ahead that stops nothing before it is met, restitution last, and rotation that keeps energy and momentum. Towers of 20 boxes, straight or a little askew, lean by up to 5 mm in 10 s and sink 14 mm, stacks of two-brick bodies come to rest, and a box carries one 100 times as heavy with 7 mm of overlap. It allocates nothing and gives the same bits every time. 2,520 awake boxes take 12.4 ms on one core, 2 to 3.5 times the backend's whole step: PHYS-10d's to win back.

**Done (the step in-house, PHYS-10b, done).** `src/world/step.rs` takes a whole tick from the kernels above: pairs from the backend's tree, contacts, islands found anew each tick, the solver, sleep, wakes, events and impacts. `physics.backend: engine` turns it on (PHYS-11c). Full snapshots go on bit for bit. What a game pushes into the ground before a tick, as a car's wheels do, works through the whole tick as a force does, so stacks and thin sheets hold under it (`src/solve/rest.rs`). It takes six substeps at 60 Hz whatever `physics.substeps` says. The build spec has the older tests that differ on it, each with its cause, and what it costs. On either step an explicit mass over 1e30 kg is refused.

**Done (joints in the in-house step, PHYS-10c, done).** Every kind of joint, with limits, ragdoll drives and breaking. Joints that contradict each other pull their bodies at each other, and what that would speed up without end is stopped at the speed limit of all bodies, 400 m/s (PHYS-11c). The joints of an island are solved together and exactly in each pass, loops among them (`src/solve/ties.rs`), so a chain of 20 with 100 times a link's mass on it stretches by under 0.02%, and what hangs from a chain needs no more passes. A heap of 30 ragdolls falls asleep in 5 s for half of the ways of dropping it and in 9 for all of 330; on the backend one in five never does. The breaking force and torque are what the joint carried through the whole tick; the backend's step takes its last substep's for all of them. The build spec has the limits.

**Built (ragdolls on the in-house step, PHYS-12c, done).** A limb that lands, is struck or is flung at a wall nearly always stays within 0.05 rad of its joints' limits, where the backend's step lets it go up to 1.2 rad past. Joints and contacts are gone over together before the bodies move, for as long as the contacts still change something (`src/solve.rs`). At 20 m/s and 60 rad/s about one in 400 goes past, by up to 0.1 rad, and of slower ones about one in 3,000.

**Built (speed, PHYS-10d, done).** The in-house solver works on four contacts and four bodies at a time, in plain arrays that the compiler makes vectors of, without `unsafe`. Pairs and islands run as jobs, with the same bits on any number of workers. A city of 2,490 awake bodies, 50 ragdolls among them, takes 6.8 ms a step over four cores and 17.9 on one, where the backend, which uses one, takes 8.6. A single island of over 1,024 bodies is cut in parts (PHYS-65).

**Built (one big island over many cores, PHYS-65, done).** On the in-house step, an island of over 1,024 bodies without joints is cut in parts of up to 512 that are solved side by side (`src/solve/parts.rs`), with the same bits on any number of workers: 4,000 boxes in one pit take 11.3 ms a step on four cores, where the backend takes 14.1 to 15.0. An island with joints is solved by one core. A city on one core still takes nearly twice the backend's time.

**Built (subset steps and exact rewinds, PHYS-10e, done).** On the in-house step, `step_subset` solves only the islands of the listed bodies: everything else stands still, unwritten and unwoken. A body-state snapshot carries what its bodies touch and what their joints hold (`MPSN` version 3), so awake heaps and ragdolls resimulate bit for bit whatever the world's state at the restore; if the bodies left out do what they did, and with regions whether or not they have crossed an edge since (PHYS-82a, done). `Impact` events are told again. A body that crosses an edge keeps its contacts. What slept on a joint that is gone wakes at a restore, and a full snapshot has the bodies that are held out of a step (PHYS-66, both steps).

**Built (sweeps in the in-house step, PHYS-11a, done).** On that step a body that went over half of its thickness in a tick is swept against what is static or kinematic, and one with `Ccd::Swept` against loose bodies too (`src/world/step/sweep.rs`). A piece that ends more than 5 mm in something is put back to where it met it; what it was before and is still before is left alone, so round bodies roll, flat ones slide over joined ground, and nothing gains energy. The middle of a body that already touches a wall is kept on its side of it. Of 61,440 bodies thrown at a 1 cm sheet at up to 250 m/s, 3 end behind it. In narrow wedges and before walls that come faster than 20 m/s more get through, fewer than on the backend. It costs a busy city step 1 to 7%.

**Built (D6 joints, PHYS-11b, done).** `JointKind::D6` gives each of a joint's six ways by itself, shut, limited or free, with a drive of springs, dampers and motors that `PhysicsWorld::set_joint_drive` changes as the game goes, on both steps. Limits with a spring give on the in-house step only (`tests/d6.rs`). A free way of turning beside one that is not has no meaning near half a turn. Hulls from bare points are to be built by `parry3d` itself once the backend goes.

**Built (no energy from bounces and joints, PHYS-68, done).** On the in-house step, a contact bounces in the substep in which it closes and gives back its restitution's share of the energy that its points took, no more: a cube thrown about a closed room keeps what it had, where it reached many times its speed. The brake that a load is on a joint no longer drives what it is to stop, so chains thrown at a floor hold together but for a rare one at 150 m/s, and it leaves swivels and driven joints alone.

**Built (vehicles on the in-house step, PHYS-71, done).** `PhysicsWorldDesc::substeps_in_tick` says how many substeps a tick has, and what a vehicle meets in air and water is worked out for that many. A plank of 10 kg between a car and a lift or a truck holds the car within 10 mm on the in-house step, at rest and at a steady speed; while the ground gathers 3 m/s in a second the car sinks 130 mm and needs 4 s to come up. The spring past a limit about an axis counts the arm that a body is on where the joint holds it at a point.

**Built (what sweeps left, PHYS-70, done).** A warm step on the in-house step allocates nothing, but for the backend's tree in a step in which pairs come. A long body that a wall has stopped at one end is swept from there, so its other end stays before the wall too. A height field is ground: solid below, and left upwards.

**Built (tiles, meshes and moving ground, PHYS-69, done).** On the in-house step, a body that turns comes down on the ground it turns on to and hardly ever into it, on one field or mesh and on tiles (of 7,200 boxes 1 to 3 are over 3 cm deep for ten ticks), and a box beside a wall does not sink into the floor. Kinematic ground is weighed with static ground, so a body slides from a floor to a flush lift or over the seam of two carriages. What the ground beside a contact makes of it is kept while the body rests. What a blow drives over 2 cm into the ground is pushed out in a few ticks (PHYS-73, done): of 14,400 boxes with a load let fall on them 2 stay in for ten ticks.

**Built (the in-house step as the default, PHYS-11c and PHYS-74, done).** `physics.backend: engine`, the default, runs a world on the in-house step; `rapier` can be chosen. What slides as it knocks into something is slowed by the friction of the whole knock, but for the part that bounces. A load on a joint brakes slow trembling and lets a lamp or a wrecking ball swing on (`tests/joint_record.rs`). On it no dynamic body goes faster than 400 m/s or turns faster than 1,000 rad/s, loose or on joints, and what begins faster is slowed without being turned aside or torn from its joints (`src/solve/limit.rs`). `MPSN` version 3 is fixed. `xtask ci` runs the suites of both crates, rollback and driving over a link on the backend's step too. What a game should know:
- *Cost.* On four cores it is faster than Rapier (a city of 2,500 awake bodies 6.0 ms for 10.2), on two a little faster (9.0), and on one up to twice as slow (15.4, and a heap of 1,000 boxes 2.8 for 1.5; PHYS-72, PHYS-76). A heap of thousands can take up to half as long again to come to rest, and cost two to three times as much on one core over that time. 1,000 bodies asleep take 0.02 ms a step. To take and restore 64 bodies that touch, without stepping them again, takes 0.09 ms.
- *What rolls and what rocks* is braked a little (PHYS-78, done): a ball by a hundredth of its weight (`physics.rolling_resistance`) or by what its or the ground's material says (`PhysicsMaterial::rolling_resistance`, PHYS-81, review), and a tall stack that rocks from edge to edge, so that it nearly always sleeps within 5 s. Tall things need up to about 13% more speed to be knocked over for it.
- *Snapshots and restores* take about half as long as when this step became the default, and over the corner of four regions about a third (PHYS-67, done): 2,000 bodies in 0.19 ms apart and 0.8 in contact, on a busy cloud machine. Over a corner it is 1.24 ms, for a moving body has a copy over an edge only where something there can come near it (PHYS-82d, review). Of the three rows (0.1, 0.4 and 1.5) the last is met there. The first is missed, a question of the budget for the owner; the second is no longer a gate. Heaps over a region's edge go back bit for bit too, for what the step solves goes by the engine's handles there and not by each region's (PHYS-82a, done). One thing is missed: where the shape of a sleeping body was changed for another just before a restore brings it back over an edge, what lay on it may hang in the air until something wakes it.
- *Loaded arms and tables* come to rest, unless something that they touch or hang on is joined in a ring (PHYS-75, done): of 240 arms that lie on their limits under a load all sleep within 15 s, and of 240 tables with up to ten times their own weight on them 239. With far more on it a table may tremble by millimetres for ever. On Rapier nine in ten never rest.
- *Bridges and what else hangs taut* lie still under a car (PHYS-77, done): a push that lasts on a body on joints works through the tick, and joints do not chase rounding.
- *Lifts that crush* what they carry against a ceiling push it out through themselves. A game stops such a lift, or takes the body away.
- *A loose thing that sleeps* is pushed a tick late by a fast kinematic body on `rapier`: a car on its path at 14 m/s goes over a crate of 0.5 m that it throws on `engine` (PHYS-87).
- *A client and its server* must run the same step, and refuse each other where a setting that decides a tick differs (`PhysicsWorldDesc::deciding`; NETC-59, done).
- *Handling* of the example vehicles was approved on traces; not driven by a person.

**Built (two faults of the backend's step, PHYS-63 and PHYS-64, done).** Joints break at the force and torque they say, whatever the kind and the number of substeps (`src/world/load.rs`); they held four times as much. A body held out of a step (`hold_body`, `hold_first_step`) has its joints off for that step, where one could be left on, which flung its other body about or stopped the solver with a panic.

**Done (destruction bulk API, PHYS-13a, done).** `replace_static_with_compound` swaps a static collider for its chunks, and `replace_statics_with_compounds` many at once. The static may be a loose collider or one part of a static batch, whose other parts stay as they are. `detach_children` and `detach_groups` let chunks go as new bodies, `remove_children` takes them away, and `create_bodies` and `destroy_bodies` make and remove many bodies in one call. `freeze_to_count` turns the least important bodies static until a count is left, sleeping ones first, and `unfreeze_bodies` lets a count go again; no clock decides either. Every call is checked whole first, and a refusal changes nothing. New bodies start in the region their position is in. Rewound views see the wall as it stood at the view time, and full snapshots hold broken batches. `PreparedStaticBatch::prepare_part_removal` does a batch's first cut ahead of time on any thread. A cut costs what its chunks cost, not what is loaded: about 0.06 ms for 40 chunks, 0.11 ms on a region edge, over the 0.075 ms hard limit there, as are 200 chunks let go (build spec); a cell's first cut costs more unless its batch is marked destructible, and one not prepared warns in development builds. Debris LOD is PHYS-13b; destruction does not use this yet (DEST-04). A batch marked `destructible` when it is prepared goes in as the pieces a cut needs, so its first cut costs what a later one does and wakes only what is near; its insert costs 0.036 ms for 5,000 parts where an unmarked one costs 0.016 (PHYS-56, review), both for shapes the world had seen; for new ones, 0.124 and 0.041 (PHYS-84, review).

**Built (static colliders stream with their cells, PHYS-06c, review).** A new client and server crate, `euc_world_physics` (L3), joins physics to world partition; neither knows of the other. Its `StaticCollidersKind` is the `static_colliders` payload kind. When a cell is staged it copies the payload to a background job on the world's `SimJobs`, which decodes the `MPSB`, checks it is that cell's and prepares its batches for the world's own regions and origin; the cell spawns nothing until the job has ended (`CellPayloadKind::staged_ready`). Activation inserts the batches, deactivation removes them, and a data layer's come and go with the layer. A cell given up before then inserts nothing, and a job frees the batches of one that goes. The tick thread copies the payload's bytes and inserts the batch, about 0.04 ms for 5,000 colliders, new to the world or not (PHYS-84); one that waits on the same pool can be given a prepare job to run meanwhile, until waits take jobs by priority (KERN-11d). A pool with no workers, or in an ordered mode, prepares on the spot, so a test or a replay goes live on the same tick every run; with workers the tick depends on the job, as it does on the reads. `grid_for(&GridDesc, region_size_m)` lays the region grid over the cells from the world's low corner and refuses a size that is not a whole number of leaf cells or that `RegionGrid::new` refuses; `align_regions` puts it in a `PhysicsWorldDesc`. A cell's colliders go in as a batch per region, by where each one's middle is, measured from that region's origin. The cook is given the region size (`physics.region_size_m` in the project's `config/physics.ron`): a triangle mesh that reaches more than the 64 m margin past its region is cut along the regions' edges, and any other shape that does is refused with its object's guid (PHYS-61). A world loaded with a smaller region size than it was cooked for can fail a cell, and the reason says to cook it again. The `StreamedColliders` resource lists each active cell's batches, their memory, and any the world refused.

**Built (debris at scale, PHYS-13b, done).** While anything moves, a step on the in-house solver (not with `physics.backend: rapier`) passes over what lies between frozen bodies. `DebrisLod` turns how long a client's steps take into a count for `freeze_to_count`, for cosmetic debris only. A storm of 20,000 moving pieces misses its budget by far (`bench_debris_20k`), which PHYS-14 and VER-20 carry.

**Built (a query of the level alone, PHYS-88, review).** `PhysicsWorld::query_statics` is a snapshot of loose statics and static batches with no body that moves in it. It is kept while only bodies move, where `query` builds the tree of all bodies again after each move. `body_tree_builds` counts those builds for tests.

**Still to do.** The rollback budget on the reference machine; the full snapshot clones the whole backend state. Island and BVH debug draw, and wiring debug lines into a viewport. Allocation-free queries and Morton ordering of batch rays. The settings for later phases. Soft bodies and vehicles. The rest of the agent surface: batch rays, overlaps, sweeps, rewound rays, impulses, body edits, debug draw toggling, step capture, the determinism check, materials, the collision matrix and invariants.

## Purpose and scope

`euc_physics` is the rigid-body, collision and scene-query service for every simulated world in
Eucalyptus. It moves bodies, resolves contacts and joints, answers "what does this ray/shape hit"
millions of times per second for weapons, AI, audio and cameras, and keeps a short history of
collider positions so the server can rewind targets for lag-compensated hit registration. It is
an L2 service: it knows nothing about cars, buildings or animation graphs; those L3 modules build
on its bodies, joints, queries and events.

Two hard requirements shape the design and distinguish it from off-the-shelf engines:

1. **Scale**: a 200+ km² world with millions of static colliders, ~20k active dynamic bodies near
   the player (debris, props, ragdolls, vehicles) and a server shard simulating 150 players plus
   vehicles at 128 Hz.
2. **Responsiveness and integrity**: deterministic stepping for prediction, replays and tests;
   bounded, allocation-free query latency for hitscan; historical collider snapshots for rewind
   within the 250 ms lag compensation window (README §2.4).

**In scope**

- Rigid bodies (dynamic, kinematic, static) with mass properties, damping, sleeping, gravity scale.
- Colliders: sphere, capsule, box, cylinder, convex hull, triangle mesh, heightfield, compound; per-shape physical materials and collision layers.
- Broadphase over large worlds partitioned into regions (physics islands in camera-/region-relative `f32`), with incremental BVH and multi-SAP for dynamics.
- Narrowphase: GJK/EPA, SAT for boxes, specialised pairs (capsule-capsule, sphere-mesh), contact manifolds with persistence.
- Constraint solver: TGS (temporal Gauss-Seidel) with substeps for rigid contacts and joints; XPBD for cloth, soft bodies and rope.
- Joints: fixed, revolute, prismatic, spherical, distance, D6 (generic 6-DOF with limits, drives, breakable thresholds).
- Character-controller primitives: kinematic capsule sweep with step-up, slope limit, depenetration, ground probing, moving-platform velocity.
- Scene queries: raycast, sweep, overlap, closest point; batched variants (`batch_raycast`, and `batch_raycast_by` with a filter per ray, BEH-23) for hitscan, AI sensors and audio occlusion.
- Continuous collision detection (CCD) for fast projectiles, vehicles and thin geometry.
- Physical materials (friction, restitution, surface type ID used by VFX/audio/footsteps).
- Cloth and soft bodies via XPBD (`ClothSim`), ragdoll rigs (bodies + joints from a skeleton description).
- Deterministic mode (fixed step, ordered islands, deterministic float mode from `euc_math`).
- Rewind support: `RewindBuffer` of per-tick collider transforms for hit-relevant colliders; `PhysicsSnapshot` for full state save/restore (prediction rollback, replays, tests).
- Debug draw, profiling, agent surface.

**Out of scope (owned elsewhere)**

- Vehicle dynamics (tyres, suspension, drivetrain, flight models): [vehicles](vehicles.md).
- Fracture authoring, support graphs, debris policy: [destruction](destruction.md).
- Blending animation with ragdolls, active ragdoll controllers, IK: [animation](animation.md).
- Character movement modes and gameplay rules (sprint, vault, swim): [gameplay-framework](../gameplay/gameplay-framework.md) builds on our character-controller primitives.
- Hit validation policy and the rewind window decision: [prediction-lag-compensation](../networking/prediction-lag-compensation.md) and [anti-cheat](../networking/anti-cheat.md) consume `RewindBuffer`.
- Heightfield authoring and data: [terrain-foliage](../world/terrain-foliage.md) provides `HeightfieldTile` data; we own the collider.
- Water surfaces and buoyancy sampling: [environment](../rendering/environment.md) owns `WaterQuery`; buoyancy forces are applied by [vehicles](vehicles.md) and gameplay.
- Which cells are loaded: [world-partition](../world/world-partition.md); we load/unload collider batches on request.
- Navmesh generation: [navigation](../game-ai/navigation.md) reads collider geometry through our export API.

## What to build

1. **Body store**: SoA storage of body state (pose, velocities, inverse mass/inertia, flags) owned by `PhysicsWorld`, indexed by `BodyHandle` (generational, 32+32 bits); mirrored to ECS via `RigidBody` and `Collider` components with explicit sync systems.
2. **Shape library**: immutable, reference-counted cooked shapes (`ShapeHandle`) for convex hulls, triangle meshes (with BVH), heightfields (tile-based min/max quadtree) and compounds; shared across instances so 1M placed props cost one shape each.
3. **Collider cooking** (`euc_physics_cook`, L0): plain functions that cook convex hulls, decompositions (parry3d's V-HACD with an engine merge to the hull budget and a vertex limit per hull), triangle meshes and height fields into `.mphys`, with budgets that reject bad colliders. The asset pipeline calls them as a built-in step for mesh colliders, and terrain, world partition and destruction call them in their own processors. Output is keyed by `ContentHash`. Convex kinds are `PerHost` and the rest are `Strict`.
4. **Region manager**: partitions the world into physics regions (default 2 km, aligned to world-partition cells) each with its own local `f32` origin; bodies crossing a region boundary are re-based; queries spanning regions are split.
5. **Broadphase**: per region, a static incremental BVH (SAH-built, refit on change) plus a dynamic tree or multi-SAP for moving bodies; pair cache with add/remove events.
6. **Narrowphase**: GJK/EPA for convex pairs, SAT for box-box, specialised fast paths, mesh/heightfield midphase via BVH traversal, contact manifold reduction to 4 points, persistent manifolds with warm starting.
7. **Island builder**: union-find over contact and joint graph each tick; islands become solver jobs; sleeping per island with hysteresis.
8. **TGS rigid solver**: substepped temporal Gauss-Seidel with soft constraints (Box2D v3 / "Solver2D" style), relaxation pass, restitution pass; four manifolds at a time via graph colouring (PHYS-10d).
9. **Joint library**: fixed, revolute, prismatic, spherical, distance and D6 with limits, motors/drives, breakable thresholds that emit `CollisionEvent::JointBroken`.
10. **CCD**: speculative contacts for all dynamics plus time-of-impact sweeps (conservative advancement) for bodies flagged `Ccd::Swept` (bullets as bodies, vehicles above 30 m/s).
11. **Character-controller primitives**: `move_and_slide` (capsule sweep, iterative slide, step-up/down, slope limit, ground probe, depenetration, platform velocity inheritance); stateless functions plus a `KinematicCharacter` component, used by gameplay's `CharacterMovement` and by netcode re-simulation.
12. **Scene query engine**: single and batched raycast/sweep/overlap/closest-point with layer masks, query filters and per-hit shape/material/feature IDs and the collider's user tag; batch API that sorts rays by region and runs as kernel jobs with zero allocation (caller-provided output buffers).
13. **Physical material table**: dense `PhysicsMaterialId` table with friction, restitution, combine modes, density and `SurfaceType` used by VFX `ImpactTable`, audio and footsteps.
14. **Collision layers and filters**: 64 named layers in a project-wide collision matrix asset; query and contact filter masks; per-body "ignore" pairs.
15. **Events**: contact begin/end, trigger enter/exit, joint broken, wake/sleep, impact (impulse above threshold) delivered as ECS `Events<CollisionEvent>` after each step, in deterministic order; plus `GeometryChanged { bounds, layers }` whenever static colliders are inserted, removed or converted to dynamic (streaming, destruction), so [navigation](../game-ai/navigation.md) and AI cover caches can invalidate without depending on [destruction](destruction.md).
16. **Cloth and soft body (`ClothSim`)**: XPBD solver for cloth (stretch, bend, long-range attachments), collision with capsules/spheres/convex proxies, optional collision with itself, wind as a vector the caller samples from `WindField` each tick; tetrahedral soft bodies in v2.
17. **Ragdoll builder**: creates bodies and D6 joints from a `RagdollDesc` (bone list, shapes, limits); exposes per-bone drive targets so [animation](animation.md) can blend and drive active ragdolls.
18. **Deterministic mode**: fixed step, sorted pair lists and islands, deterministic float mode (`euc_math`), no thread-count-dependent reductions; verified by cross-worker-count hash tests.
19. **`PhysicsSnapshot`**: save/restore of all mutable body/joint/contact-cache state (or a filtered subset) for prediction rollback, replays and tests.
20. **`RewindBuffer`**: ring buffer of per-tick poses for colliders tagged `HitRelevant` (players, vehicles, hitboxes), up to 32 ticks at 128 Hz (250 ms); removed hit-relevant statics (destructible cover) are kept with their removal tick for the same window; rewound queries run against historical poses without mutating the live world.
21. **Streaming integration**: async creation of static collider batches when cells load (prebuilt BVH nodes inserted as subtrees), and bulk removal on unload, without stalls.
22. **Debug and diagnostics**: debug-draw of shapes, contacts, islands, BVH levels, query rays; metrics for body counts, pair counts, solver iterations, step time; capture-and-replay of a step for bug reports.
23. **Editor panels**: physics material editor, collision matrix editor, ragdoll setup tool, collider preview in the asset viewer, simulation playback scrubber (built in editor-shell (studio) using our agent surface).
24. **Agent surface** and benchmark scenes (see below).

## How it works

### World, regions and coordinates

A `PhysicsWorld` lives as a resource in each ECS `World` that simulates (client, server, editor
PIE, preview). Inside it, space is divided into **regions**: square 2 km tiles aligned to the
world-partition grid, each with an `f64` origin (`WorldPos`) and local `f32` coordinates (D11).
Each region's origin sits at its centre, so local coordinates stay within about 1.1 km (1,024 m
plus the 64 m margin), where `f32` rounding error is ≤ 0.06 mm (math's island-relative row),
inside the 0.1 mm world target.

What a character mover may assume about distance from the local origin (PHYS-24, PHYS-25):
with the default 2,048 m region, a pawn is at most about 1,088 m from its region's origin. At
that distance an `f32` position is rounded by up to about 6e-5 m, which is close to the mover's
τ (1e-4 m). PHYS-24's contact query is exact to 5.7e-7 m against the `f32` poses it is given, at
offsets of 0, 100 m and 1 km (`ci-logs/phys24-distance-accuracy.md`). The rounding of the pose
itself is not the query's error, and the mover has to allow for it. A larger
`physics.region_size_m` (up to 2,816 m, PHYS-62) puts a pawn up to about 1.5 km out on an axis, where the rounding
is still up to about 6e-5 m, but the mover has not been measured there. The mover's guarantees hold only within the
default region size. A collider reaching past 1 km from the physics origin draws a load
warning and is counted (`PhysicsWorld::beyond_world_extent`): contacts are not measured there.

```text
WorldPartition cells (128 m)          Physics regions (2 km, aligned)
+--+--+--+--+--+--+--+--+            +-----------+-----------+
|  |  |  |  |  |  |  |  |            | Region A  | Region B  |
+--+--+--+--+--+--+--+--+   ---->    | origin f64| origin f64|
|  |  |  |  |  |  |  |  |            | local f32 | local f32 |
+--+--+--+--+--+--+--+--+            +-----------+-----------+
  static collider batches              per region: static BVH, dynamic tree,
  stream in per cell                   islands, solver jobs
```

- Only regions near a streaming source are **active** (stepped). Distant regions keep static data
  only if something queries them (long-range sniper rays, aircraft), otherwise they are unloaded.
- A body crossing a region edge is moved to the neighbour with its pose re-based in the same tick
  (exact `f64` round-trip through `WorldPos`). Contacts across the seam are handled by giving each
  region a 64 m overlap margin in which bodies appear as **ghost proxies** in the neighbour's
  broadphase, while a body simulated there can come near them; which region solves them is the group rule's answer (below), which is deterministic.
- Queries carry a `WorldPos` origin; the query engine clips the ray/shape against region bounds
  and runs each segment in that region's local frame.

**The group rule (PHYS-06e): approved by delegated review** (`reviews/phys06e-ruling.md`), not
Decided. A stack or a jointed chain cannot be solved pair by pair in two regions, so the rule is for
whole groups:

- Dynamic bodies that touch or could touch in the coming tick are one group, and so are bodies that
  are joined. A group is simulated in one region: the one that holds all its centres, or else the
  first whose core plus the 64 m margin fits it of the lowest `BodyHandle`'s current region, that
  body's home region, and each other member's home region in handle order.
- A group that none of those fits stays whole too (PHYS-53, done). It is in the region that holds most
  of its bodies now, so that few of them move, until that region's core is 64 m further from holding the
  group than the best of the members' home regions is. Then all of it goes there.
- A region whose dynamic bodies are past its margin gets copies of the static bodies and batches that touch
  the 64 m squares those bodies are over. A square is kept for a second after the last body has left it, or for the
  rewind window if that is longer. `beyond_margin` counts the bodies and `far_squares` the squares.
- A kinematic body links nothing by touch, and its copies in other regions are solid.
- A static body is never moved by a joint and never ties a group to a region: a joint to it is
  solved in the other body's region, against the static's copy there. Static bodies are copied solid
  into every region whose core and margin they reach, or that has a joint to them.
- The copies of dynamic bodies are for detection only.
- A group that is wholly asleep keeps its region until something wakes it.

Its limits:

- **A group that reaches further than 3,500 m on x–z from its region's origin is split** at the edges, since a region's
  `f32` frame ends at 4,096 m. Joined bodies are never cut apart. Contacts between two dynamic bodies across such a cut
  are reported and not solved, so those bodies sink into each other; `split_groups` counts these groups. A row of
  touching awake bodies would have to be about 7 km long.
- **A group is one region's work.** Regions step side by side, so a pile over many of them is one job where it was several.
  On the in-house step its islands are still shared out (PHYS-10d), and so is one big island without joints (PHYS-65).
- **A position drifts from an `f64` one**, a cost of storing it as `f32` in its region's frame, seam
  or not: up to 2 cm in 600 ticks of free flight on 256 m regions and 15 cm on 2,048 m.

### Step pipeline

Physics runs inside the ECS `Tick` schedule, once per tick (60 or 128 Hz), with an internal
substep count (default 4 at 60 Hz, 2 at 128 Hz on the backend, 6 and 3 in the in-house step (PHYS-10b); TGS substeps, not separate broadphase passes).

```mermaid
flowchart LR
    A[sync_ecs_to_physics<br/>kinematic targets, forces,<br/>added/removed bodies] --> B[Broadphase update<br/>refit dynamic tree, pair diff]
    B --> C[Narrowphase<br/>manifolds, parallel by pair batch]
    C --> D[Island build<br/>union-find, wake/sleep]
    D --> E[Solve islands<br/>TGS substeps, joints,<br/>speculative CCD]
    E --> F[Swept CCD<br/>TOI for flagged bodies]
    F --> G[Cloth / soft XPBD]
    G --> H[Write RewindBuffer<br/>HitRelevant poses]
    H --> I[sync_physics_to_ecs<br/>Transform, Velocity,<br/>CollisionEvent]
```

| Stage | Parallelism | Notes |
|---|---|---|
| Sync in | Parallel over changed `RigidBody`/`Collider` components (`Changed<T>`) | Structural adds/removes are batched; no per-body allocation |
| Broadphase | One job per region, dynamic tree refit parallel by subtree | Pair diff produces sorted add/remove lists |
| Narrowphase | Pair batches of 64 per job | Manifolds stored in a pair-indexed SoA cache |
| Islands | Union-find serial per region (fast, < 0.2 ms for 20k bodies), islands then sorted by lowest handle | Large islands (> 1,024 bodies, e.g. debris piles) without joints are cut in parts of up to 512 bodies by where they are, solved side by side, with the contacts across parts between (PHYS-65) |
| Solve | One job per share of about 128 bodies in whole islands | Rows four lanes wide |
| Cloth | One job per cloth instance | Runs after rigid solve, collides against final rigid poses |
| Sync out | Parallel over awake bodies | Writes `Transform` (as `WorldPos` + rotation) and `Velocity`; emits events in sorted order |

### Collision detection

- **Broadphase**: statics live in a per-region SAH BVH built at cook time per cell and inserted as
  a subtree when the cell streams in (O(log n) insert of a prebuilt subtree, no rebuild). Dynamics
  live in a fattened-AABB dynamic tree (Box2D/Bullet "dbvt" style) with per-tick refit and
  incremental rotations; multi-SAP is the fallback for regions with > 5k dynamics moving
  coherently (debris storms).
- **Midphase**: triangle meshes carry a quantised BVH (16-byte nodes, 4-wide); heightfields use a
  min/max quadtree over 64×64 tiles; compounds use a small local BVH.
- **Narrowphase**: GJK with EPA fallback for penetration; SAT for box-box and box-triangle;
  analytic sphere/capsule pairs; contact reduction keeps the deepest point plus the three that
  maximise area. Manifolds persist via feature IDs so warm starting works across ticks.
- **Speculative contacts** (generated within `velocity * dt + margin`) handle most fast motion
  without tunnelling. One that the bodies' motion provably does not reach within the tick is dropped,
  since the solver would hold the body at its plane past the end of the shape (PHYS-57); **swept CCD** (conservative advancement on TOI) is reserved for bodies
  flagged `Ccd::Swept`, because it serialises within an island.

### Solver

TGS with soft constraints ("soft step", as in Box2D v3 and Solver2D): each tick performs
`substeps` iterations of integrate velocities → solve constraints (one iteration with bias) →
integrate positions → relax (no bias; two passes in the in-house solver), then one restitution pass on the backend (in-house, what bounces does so at the end of each substep). Constraint stiffness is
expressed as frequency/damping ratio, which keeps stacks and ragdolls stable without tuning
iteration counts per scene.

- **Contacts**: non-penetration with soft bias, Coulomb friction (two tangents + optional
  torsional/rolling friction), restitution with velocity threshold.
- **Joints**: rows built from the D6 description; limits are unilateral rows; drives are soft
  velocity/position targets; breakage compares accumulated impulse per tick against thresholds.
- **SIMD**: contacts in an island are graph-coloured so no two in a colour share a body (joints are not: an island's are solved together); each colour is processed four lanes wide, in plain arrays that the compiler makes vectors of (PHYS-10d).
- **Mass ratios**: soft constraints plus substeps tolerate 1:100 mass ratios (vehicle vs crate);
  articulated ragdolls use a reduced-coordinate option (Featherstone) in v3 for > 1:1000 ratios.

### Cloth and soft bodies

`ClothSim` uses XPBD (Macklin et al. 2016, "small steps" variant): per substep predict positions,
project stretch/shear/bend constraints with compliance, project collisions against capsule/sphere/
convex proxies of the owning character and nearby statics, then update velocities. Long-range
attachments prevent over-stretch on capes and flags. Wind is supplied per instance as a
`Vec3` sample per tick by the caller (gameplay samples `WindField` from
[time-weather](../world/time-weather.md)), keeping this L2 crate free of L3 dependencies.
GPU cloth for crowds and banners arrives in v3 via a compute path registered by
[character-rendering](../rendering/character-rendering.md) (physics provides the solver kernels).
`positions()` returns a `WorldPos` origin plus positions relative to it, in authored vertex order, without normals. This crate does not depend on rendering.

### Scene queries and hitscan

Queries never block on the step. Each region keeps a **query snapshot**: an immutable view of BVH
nodes and body poses published at the end of the step (double-buffered pose arrays, BVH nodes are
copy-on-write). Queries issued during the next tick read the snapshot from the previous step;
gameplay that needs post-step results runs its queries after `sync_physics_to_ecs`.

`batch_raycast` is the hot path for weapons, NPC perception and audio occlusion:

1. Caller passes a slice of `Ray` (origin `WorldPos`, direction, max distance, filter) and an
   output slice.
2. Rays are bucketed by region and sorted by Morton code of origin for coherent traversal.
3. Each bucket of 64 rays is a job: packet traversal of the static BVH (4-wide nodes), then the
   dynamic tree, then exact shape tests.
4. Results are written in input order (deterministic) with hit position, normal, distance,
   `BodyHandle`, collider `Entity`, `PhysicsMaterialId`, triangle/feature index and the collider's
   `user_tag` (gameplay stores hit zones there).

### The character mover (PHYS-25 PR B)

`move_and_slide` keeps its loop: up to `max_iterations` slides, then step-up and the ground probe. Every swept query is one **advance**: the capsule centred at `start` moves `len` along the unit `dir`. It returns three things:
- t;
- the pose P = `pose_at(start, dir, t)`, which the caller assigns exactly;
- the part it stopped on.

The slide, step-up's raise, across and descent, and the probe's raise and descent are all advances. The controller makes no shape cast.

**A step's edge (PHYS-60).** A round foot a few centimetres over a step's edge rests on it more steeply than the slope limit. The landing still counts as a step when the raised capsule can go on, along the move, to where an edge would hold it at the limit, and there comes down on walkable ground no lower than the landing. The character itself stays at the landing, so it never moves further than it asked to, and is grounded on the ground further on until it is over the edge.

A **part** is one convex piece: a primitive, one triangle of a mesh or height field, or one convex child of a compound.

**The envelope.** Each query of a part, in PHYS-32's precise mode, returns three things:
- d;
- a certified lower bound d_lo;
- u, the certificate's direction in world axes.

The certificate's L(u) is a support-function gap. Under any translation v of the capsule it shifts by exactly u·v, so a sample taken at x = t bounds the gap at any point x of the move:

> d_lo + (u·dir)(x − t) − SLOPE_PAD·|dir|·|x − t|

**At the assigned pose (R163).** The assigned f32 pose P is off the line's exact point E. The translation property applies to P − E as to any translation, so the gap at P is at least the line at t plus u·(P − E), less SLOPE_PAD·|P − E|, with each line taking its **own** u. That u is the sample's certificate direction, the face's normal for a face line, and the stored u for a reused line, whose REUSE_PAD is already in its constant. A values-only line holds only by the gap being 1-Lipschitz, so it gives the line at t less |P − E|.
- P − E is computed once per round in f64, from the same `on_line` point the lines are built on.
- Every term is then less ε = 1e-9 (`SCREEN_PAD`). ε is derived, not chosen:
  - E has one f64 rounding per axis, since start + dir·t with f32 factors is exact in f64 up to the sum. That gives |u·δE| ≤ √3·2⁻⁵³·max|E_i|, which is 7.9e-13 up to 4,096 m.
  - P − E is then exact (Sterbenz), and the dot product's rounding is under 1e-19.
  - Evaluating the line costs at most 4·2⁻⁵³ of |c| + (|m| + es)·|x − t|, which is under 6e-14 for the call's lengths, under 64 m.
  - The total is under 1e-12.
- ρ(n, P) at one normal is not a bound here. Where the axes' ulps differ, at x and z near 1,000 m with the height near 0, a floor's ρ is about 1e-6 while a diagonal u can move by about 4e-5 (R162).

The same holds at any translated pose, so within one `move_and_slide` call every sample of a part seeds a line in every later advance's envelope for that part. The cache is keyed by (collider, part) and dropped at the end of the call.

Each triangle or cuboid also gives **face-plane lines** at no query: the certificate along the plane's normal (along each of a cuboid's three axes, on the side facing the capsule), less its pad and the capsule's radius. They are computed once per part per call at the same centre (the probe's start pass and its descent, the ground probe and the first advance) and kept with the call's samples. A part with no certificate (cylinder, cone) gets the values-only line d − 1e-6 − |x − t|. It is counted by class in `uncertified`. A part's **envelope** is the largest of its lines.

**`bound_part(part, [a, b], threshold)`** repeats three steps:
1. If the envelope's minimum over [a, b] is at least the threshold, the part is **clear**.
2. Otherwise, if the advance's shared budget is spent, or the next pose repeats a sample's to the ulp, it returns the **end of the proven prefix**. That is the largest x up to which the envelope stays at least the threshold. It is found on the envelope's linear pieces, and bisected back to a point at or above the threshold where rounding puts the crossing under it.
3. Otherwise it queries at the envelope's minimum over [a, b]. A sample at or under the level **triggers**.

**The advance.**
1. **Candidates:** the parts whose bounds meet the swept box, in collider-then-part order. The part the previous slide stopped on at t = 0 is **guarded**: the advance skips it, and the final check still holds it at P.
2. **Detection:**
   - A part whose face lines alone stay at or above level + δ over [0, len] is clear.
   - Otherwise it takes its t = 0 sample. At or under the level, it stops the move at 0 if it approaches (u·dir < TANGENT); otherwise it is a **band start**.
   - Above the level, at the skin (within 1e-6) and approaching, it stops the move at 0 only when an upper bound proves the path reaches the level within [0, len]: the core segment's distance to the sample's witness, a point of the part, less the radius, plus the witness's rounding (Σ ulp) and 1e-6. The witness w* is a point of the part, so the gap at any pose is at most the segment's distance to w* less r. The stored witness is w* rounded to f32: off by at most ½·ulp per axis, so within ½·√(Σ ulp²) ≤ Σ ulp, with each axis's own ulp. The 1e-6 covers the f64 distance's rounding (under 1e-12 to 4,096 m) and GJK's witness tolerance (1e-14 relative). Placement would return this sample, so the outputs are the ones without the step, bit for bit; it saves the snap's descent its queries on flat ground.
   - Approaching and `reaches` holding, it also stops at 0 when every t up to where a second upper bound reaches the skin assigns the start's pose (R168). That bound is the core segment's distance to PHYS-32's `witness_rel` (a point of the part relative to the capsule's centre, formed in the query's frame), less r, plus 1e-9. It is convex in x; with T the last `f32` t whose pose is the start's (found on t's bits, since `pose_at` is monotone in t on every axis), its first skin crossing is at or before T when T is past its least candidate or the bound at T is at or under the skin. The gap is at most the bound, so the gap's own first crossing, and any stop placement takes, assigns the start's pose. A part under the skin whose detection without the gate would end a proven prefix is class (ε) (Addendum 22): with a raised budget, that detection places at s0 itself. The result rests on three things: the gap to one convex part being convex along the move, `reaches`, and, when s0 is above the skin, the pose condition.
   - Otherwise, above the level, `bound_part` runs over [0, len] at the level.
3. **Placement:** a triggered part is placed at the skin, between its last sample above the skin and the trigger. The placement is computed on the support lines in f64, then rounded down to f32. The advance's t is the least placed t, or len.
4. **The final check, at the assigned P:**
   - **I1:** each part is screened or measured at P. It is screened when one of its lines (face, sample or reused), moved to P by its own shift as above, is over its threshold.
   - **I2:** every unresolved, band-start or guarded part runs `bound_part` over [0, t] with the shared budget, against its threshold less |P − E|.
   - A part's threshold is level + δ. A part that started under level + δ has its t = 0 sample's own support line at t, less ρ(P): a band start sinks no faster than that line allows.
5. **Failures:**
   - A prefix moves t back to the end of the prefix, as one round.
   - A part under its threshold is re-placed over [0, t]. A face-cleared part takes its t = 0 sample first.
   - The advance returns t = 0 and the start pose unchanged in three cases: after K rounds, when a round makes no progress to the ulp, or when a guarded part fails.

| Outcome | Counter | What holds |
|---|---|---|
| Clear | `screened`, `end_checks`, `face_clears` | I1 at P; I2 for every part |
| Triggered and placed | `final_triggers` by class | I1 at P; I2 up to the placed t |
| Prefix stop | `prefix_stops`, `rounds` | I1 at the new P; I2 up to the prefix end |
| Band start | `band_pops` | I1 and I2 against the start-relative threshold |
| Start fallback | `fallbacks`, `guard_fallbacks` | t = 0: the start pose, unchanged |

**I2:** each part's envelope over [0, t], less |P − E|, is at least its threshold, or t is the end of its proven prefix.

**The ground probe.** It measures the start's least gap g_w over walkable parts (u·up ≥ cos(max_slope_rad)). Its start pass is screened by face lines: no query when they already prove g_w ≥ skin − RAISE_EPS.
- If g_w is under skin − RAISE_EPS and at least level − ρ, the probe raises by (skin − g_w)/cos(max_slope_rad) as an advance (a ceiling stops it), then descends to the skin.
- Under level − ρ is an overlap: there is no raise, and it is counted.
- The call's final probe takes the snap probe's result at the same pose, with no query.

Counters: `probe_raises`, `raise_blocked`, `probe_under_skin`, `probe_overlap`.

**Constants.** These are proof constants, not settings.

| Constant | Value | Use |
|---|---|---|
| skin, τ, δ | 0.02 m, 1e-4, 1e-6 | level = skin − τ |
| K | 4 | detection's queries per part (counting t = 0); the advance's shared final-check budget; re-placement rounds |
| P_max | K | placement's queries: what is left of detection's K, or a fresh K on re-placement |
| TANGENT | −1e-4 | approach at a start under the level; the slide's clipping |
| RAISE_EPS | 1e-7 | the probe's raise |
| ρ(n, P) | Σ\|n_i\|·ulp(P_i) + 1e-6 | the band-start threshold's sink allowance (R55(3)) and the probe's overlap rule; not the I1 screen (R163) |
| ε (`SCREEN_PAD`) | 1e-9 | the I1 screen's arithmetic, derived above: under 1e-12 to 4,096 m |
| SLOPE_PAD | (ROT_K + 8)·2⁻⁵², about 1.6e-14 | the support line's slope rounding, per metre |
| PHYS-32's tolerance | 1e-14 relative | the certificate |

**Cost (PHYS-39).**
- A capsule or ball part (a compound's child too) is queried in closed form: the closest points of the two core segments in `f64` in the part's frame, the witness as a convex combination of their end points with positive weights. A cuboid faced from one face region takes the distance along that face's axis, its witness a combination of the face's corners. Either then takes PHYS-32's certificate, so d_lo, U and the normal bound hold as for GJK. The default query (PHYS-31's band) and the paths as cut keep GJK.
- A capsule or ball part gives one free line, along the closed form's u, like a cuboid's face lines.
- **Bound placement.** At detection, an approached part whose t = 0 sample is above the level, and which neither `reaches` at the skin nor R168's gate stops at 0, is placed on that sample's support line when its upper bound (`witness_rel`'s distance, as R168's) reaches the level within [0, len]: t is where the line meets the skin, rounded down to `f32`, kept if the line there is at least the skin and the upper bound there at most skin + `STOP_EPS`. Otherwise `bound_part` runs as before. The final check holds the placement as any other. Mutant 47 drops the upper bound's test and stops short of the skin.
- The probe's start pass skips a capsule or ball part (not a compound's child) whose core-to-core direction at the closest points, in `f64` from the `f32` inputs, is under `cos_max_slope` by 0.02 with the cores at least 0.1 m apart (`surely_steep`; the `f32` inputs move the direction by under 2.1e-3). Its query would not be walkable, so it cannot be the least walkable gap; `MoverCounters::steep_skips` counts them.
- Shortcuts that move no output: one line clearing [a, b] at the threshold clears the envelope (`one_clears`, a 1e-9 pad); the swept box is made once per advance; a call's candidate box is gathered once, 0.5 m wider than the first advance's, and each advance inside it filters that list with the BVH's own box test, in the BVH's order.
- Off with the `phys39` token (`test-faults`).

**Limits.**
- A pawn stays within 1,088 m of its region's origin. A region over 2,048 m gets a counted diagnostic at load.
- Below 1,024 m, the rounding from the line to the f32 pose, at most √3·ulp/2 = 5.3e-5 along n, is absorbed by τ − δ = 9.9e-5. From 1,024 to 1,088 m it can reach 1.06e-4. There I1 fails, K rounds follow, and the move falls back to its start pose, counted in `fallbacks`. No pose under the level is assigned.
- A band start's threshold is relative to its own start. The wedge test is the bar: the gap is never under min(start, level) − ρ(P) on any tick, and from the first tick at or above the level the minimum over ticks 601 to 36,000 equals the minimum over ticks 1 to 600, bit for bit.

**Characters against characters (R86 and R88).** Another character's capsule is a part like any other, so the mover keeps pawns solid on approach: a pawn stops at the skin from another, as from a wall. Depenetration's push out of a character it already overlaps stays soft, and statics stay hard. That is today's documented policy. The behaviour change it declares: a pawn no longer squeezes past a pawn into a gap narrower than its width plus a skin on each side, which today's controller let it do by casting into the overlap, and the width a pawn needs to pass another grows by the skin. A start inside the band takes the non-deepening threshold (R90), so an overlapped start never locks. That is the policy between solid pawns, the default; a game chooses another per pair (below). A client and server built either side of PR B see corrections where pawns meet, and near walls where the mover's stops differ from the casts'; no wire, setting or handshake change.

The plan and its rulings: `reviews/phys25-prb-measurement-plan-review.md`.

**A choice per pair (PHYS-37).** A character's collider carries `CharacterContacts`: a group number, how it meets its own group, and how it meets everyone else. The softer of the two sides' choices holds for both, so a pair is the same from either side.

| Pair | The mover, the ground probe, step-up and the game's own probes | Depenetration |
|---|---|---|
| Solid | stop at the other, as at a wall | out of it, as above |
| Soft | do not see it: walked into, nobody stands on it | pushed out sideways, gently |
| PassThrough | do not see it | none |

- `QueryFilter::as_character` says whose query it is. A filter without it sees every pawn: shots, cameras and aim are not a character's own queries.
- The soft push is half of each overlap (the other side does its half), nothing under 1 mm, all neighbours together at most `soft_push_m` a move. `euc_gameplay` gives 1.5 m/s, below crouch speed, to a tick's one main move and nothing to its others. It comes before the pushes out of walls and solid pawns, so those have the last word.
- It is reported in `character_push` with ACHT-12's credit rule: what a wall took back is not credited. Who walked into whom is not worked out: the server computes the push and its cap bounds what two players can gain.

### Rewind for lag compensation

Moving colliders tagged `HitRelevant` (player hitbox compounds, vehicle hulls, detached cover
chunks) have their poses appended every tick to a `RewindBuffer`:

```text
RewindBuffer (ring of rewind_ticks + 1 slots: 33 at 128 Hz, 16 at 60 Hz; both span 250 ms)
 slot t-32 ... slot t-1, slot t
 each slot: tick u64, [ (ColliderKey, local pose f32x7, region id) ] sorted by ColliderKey
 + per-interval coarse BVH over HitRelevant bounds (built when first viewed; ~300 colliders at
   16 clients, ~3,000 at 150 players)
```

`rewound_batch_raycast` and `view_at` interpolate poses between two slots (shooter's view time
from [prediction-lag-compensation](../networking/prediction-lag-compensation.md)) and test
against the historical hit-relevant set and the *current* static world. Hit-relevant statics
(destructible cover) are not recorded per tick: when one is removed or detached, the buffer keeps
its shape, pose and removal tick until it leaves the window, so it still blocks at earlier view
times. The live world is never mutated by a rewind.

### Determinism

Deterministic mode (forced on servers, replays and tests) guarantees bit-identical results on the
same build and platform:

- Fixed tick and substep counts; no adaptive stepping.
- Pair lists, islands and constraint colours sorted by body handle; job results merged in index order.
- No reductions whose order depends on worker count; atomics only for counters not used in maths.
- `euc_math` deterministic float mode: no FMA contraction differences, fixed SIMD width per
  platform build, deterministic `sqrt`/`sin`/`atan2` implementations.
- Cooked colliders: triangle-mesh and height-field cooks give the same bytes on every host; convex and compound cooks give the same bytes on one host (`PerHost`, keyed by `euc_physics_cook::host_math_fingerprint`) and release cooks run on the canonical cook host. In networked or replayed sessions a convex or compound collider used by authoritative physics is cooked once and sent as bytes, never cooked by each peer.
- Cross-platform determinism (PC vs console) is a v3 goal using fixed-point or strict soft-float
  for the rollback mode of small games only.

### Memory

- Body, shape-instance and manifold SoA arrays allocate from `MemTag::Physics` pools; per-tick
  scratch (pair diffs, island lists, batch query buffers) comes from the kernel `FrameAllocator`.
- Cooked shapes are reference-counted and owned by the residency system via asset handles; a
  streamed cell's static colliders are freed when its last reference drops.
- Budget (client, flagship): 600 MB physics including statics for loaded cells; server shard 1.5 GB.

## Public API sketch

Signatures only. The public type names below are canonical; helper types are local to this crate.

```rust
// ---------- World ----------
/// Physics state for one ECS world. Inserted as a resource by `PhysicsPlugin`.
pub struct PhysicsWorld { /* regions, body store, shape refs, caches */ }

pub struct PhysicsWorldDesc {
    pub gravity: Vec3,
    pub tick_hz: u32,                 // 60 or 128; must match TickClock
    pub substeps: u8,                 // default 4 @60 Hz, 2 @128 Hz
    pub region_size_m: f64,           // default 2048.0; the size `grid_at` uses
    pub regions: Option<RegionGrid>,  // None: one region at `origin` (PHYS-06a)
    pub deterministic: bool,
    pub rewind_ticks: u16,            // 0 disables RewindBuffer
    pub memory_budget_bytes: u64,
}

impl PhysicsWorld {
    pub fn new(desc: PhysicsWorldDesc) -> Result<PhysicsWorld, PhysicsError>;
    /// Advances one tick. Called by the `physics_step` system; not by gameplay code.
    pub fn step(&mut self, jobs: &JobSystem, dt: f64);
    /// Prediction re-simulation: steps only `bodies` against statics and kinematic proxies.
    /// Deterministic on the same build and platform.
    pub fn step_subset(&mut self, jobs: &JobSystem, dt: f64, bodies: &[BodyHandle]);
    pub fn query(&self) -> &SceneQuery;
    pub fn rewind(&self) -> Option<&RewindBuffer>;
    pub fn snapshot(&self, filter: &PhysicsSnapshotFilter) -> PhysicsSnapshot;
    pub fn restore(&mut self, snapshot: &PhysicsSnapshot) -> Result<(), PhysicsError>;

    pub fn create_body(&mut self, desc: &BodyDesc) -> BodyHandle;
    pub fn destroy_body(&mut self, body: BodyHandle);
    pub fn attach_collider(&mut self, body: BodyHandle, desc: &ColliderDesc) -> ColliderHandle;
    pub fn create_joint(&mut self, desc: &JointDesc) -> JointHandle;
    pub fn apply_impulse(&mut self, body: BodyHandle, impulse: Vec3, at: WorldPos);
    /// How a dynamic body that the next step moves is moving, and what a push does to it (VEH-16).
    pub fn body_motion(&self, body: BodyHandle) -> Option<BodyMotion>;
    pub fn set_kinematic_target(&mut self, body: BodyHandle, target: WorldPos, rot: Quat);

    /// Streaming: insert prebuilt static colliders for a cell (BVH subtree inserted as-is).
    pub fn insert_static_batch(&mut self, batch: StaticColliderBatch) -> StaticBatchId;
    pub fn remove_static_batch(&mut self, id: StaticBatchId);

    /// Destruction: swap one static collider for a static compound of chunk colliders (no solver cost).
    pub fn replace_static_with_compound(&mut self, collider: ColliderHandle, children: &[ColliderDesc])
        -> SmallVec<[ColliderHandle; 32]>;
    /// Destruction: detach compound children into a new dynamic body (from the body pool).
    pub fn detach_children(&mut self, children: &[ColliderHandle], body: &BodyDesc) -> BodyHandle;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct BodyHandle { index: u32, generation: NonZeroU32 }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ColliderHandle { index: u32, generation: NonZeroU32 }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct JointHandle { index: u32, generation: NonZeroU32 }

// ---------- ECS components ----------
#[derive(Component, Reflect, Clone)]
pub struct RigidBody {
    pub kind: BodyKind,               // Dynamic, Kinematic, Static
    pub mass: MassProps,              // Auto(density) or Explicit { mass, inertia, com }
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_scale: f32,
    pub ccd: Ccd,                     // Off, Speculative (default), Swept
    pub can_sleep: bool,
    #[reflect(skip)] pub(crate) handle: Option<BodyHandle>,
}

#[derive(Component, Reflect, Clone)]
pub struct Collider {
    pub shape: ShapeRef,              // primitive inline or cooked AssetRef<CookedShape>
    pub local: Transform,
    pub material: PhysicsMaterialId,
    pub layer: CollisionLayer,
    pub sensor: bool,                 // trigger volume, no contact response
    pub hit_relevant: bool,           // recorded in RewindBuffer
    pub user_tag: u32,                // caller-owned, opaque to physics (e.g. gameplay hit zone); 0 = none
    #[reflect(skip)] pub(crate) handle: Option<ColliderHandle>,
}

pub enum ShapeRef {
    Sphere { radius: f32 },
    Capsule { half_height: f32, radius: f32 },
    Box { half_extents: Vec3 },
    Cylinder { half_height: f32, radius: f32 },
    Cooked(AssetRef<CookedShape>),    // convex, trimesh, heightfield, compound
}

#[derive(Reflect, Clone)]
pub struct PhysicsMaterial {
    pub static_friction: f32,
    pub dynamic_friction: f32,
    pub restitution: f32,
    pub density_kg_m3: f32,
    pub friction_combine: CombineMode,   // Average, Min, Max, Multiply
    pub restitution_combine: CombineMode,
    pub surface: SurfaceType,            // project-defined id: concrete, metal, flesh, glass...
    pub rolling_resistance: Option<f32>, // none: the other's, or the world's; of two the greater
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct PhysicsMaterialId(u16);

// ---------- Joints ----------
#[derive(Component, Reflect, Clone)]
pub struct Joint {
    pub body_a: Entity,
    pub body_b: Option<Entity>,          // None = world
    pub frame_a: Transform,
    pub frame_b: Transform,
    pub kind: JointKind,                 // axes and limits from frame_a to frame_b. Fixed, Revolute, Prismatic, Spherical, Distance, D6(D6Desc)
    pub break_force: Option<f32>,        // N
    pub break_torque: Option<f32>,       // N·m
}

pub struct D6Desc {                      // PHYS-11b
    pub linear: [AxisMotion; 3],         // Locked, Limited { lo, hi, stiffness_hz, damping }, Free
    pub angular: [AxisMotion; 3],
    pub drive: Option<JointDrive>,
}

pub struct JointDrive {                  // changed by PhysicsWorld::set_joint_drive
    pub position: Vec3,                  // where the springs rest: frame_b from frame_a
    pub rotation: Quat,
    pub linear_velocity: Vec3,           // what the dampers want
    pub angular_velocity: Vec3,
    pub linear: [AxisDrive; 3],          // stiffness, damping, max_force
    pub angular: [AxisDrive; 3],
}

// ---------- Scene queries ----------
pub struct SceneQuery { /* view over published query snapshots */ }

pub struct Ray { pub origin: WorldPos, pub dir: Vec3, pub max_dist: f32 }
pub struct QueryFilter { pub layers: LayerMask, pub exclude: SmallVec<[BodyHandle; 4]>, pub sensors: bool, pub character: Option<CharacterQuery> }

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub position: WorldPos,
    pub normal: Vec3,
    pub distance: f32,
    pub body: BodyHandle,
    pub entity: Entity,
    pub material: PhysicsMaterialId,
    pub feature: u32,                    // triangle index or sub-shape id
    pub user_tag: u32,                   // the hit collider's `Collider::user_tag`
}

impl SceneQuery {
    pub fn raycast(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit>;
    pub fn raycast_all(&self, ray: &Ray, filter: &QueryFilter, out: &mut Vec<RayHit>);
    pub fn sweep(&self, shape: &ShapeRef, from: WorldPos, rot: Quat, dir: Vec3, dist: f32,
                 filter: &QueryFilter) -> Option<SweepHit>;
    /// Exact on a shape of any size, where `raycast` and `sweep` lose precision (PHYS-55).
    pub fn raycast_exact(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit>;
    pub fn sweep_ball(&self, radius: f32, from: WorldPos, dir: Vec3, dist: f32,
                      filter: &QueryFilter) -> Option<SweepHit>;
    pub fn overlap(&self, shape: &ShapeRef, at: WorldPos, rot: Quat, filter: &QueryFilter,
                   out: &mut Vec<OverlapHit>);
    pub fn closest_point(&self, at: WorldPos, max_dist: f32, filter: &QueryFilter) -> Option<PointHit>;
    /// Hot path. Allocation-free; results written in input order. Runs on kernel jobs.
    pub fn batch_raycast(&self, jobs: &JobSystem, rays: &[Ray], filter: &QueryFilter,
                         out: &mut [Option<RayHit>]);
}

// ---------- Character controller primitives ----------
pub struct CharacterShape { pub radius: f32, pub half_height: f32, pub skin: f32 }
pub struct MoveSettings { pub max_slope_rad: f32, pub step_height: f32, pub snap_down: f32, pub max_iterations: u8 }
pub struct MoveResult { pub position: WorldPos, pub velocity: Vec3, pub grounded: Option<GroundInfo>, pub hits: SmallVec<[SweepHit; 4]> }

/// Pure function over the query snapshot: safe to call during netcode re-simulation.
pub fn move_and_slide(query: &SceneQuery, shape: &CharacterShape, from: WorldPos, desired: Vec3,
                      settings: &MoveSettings, filter: &QueryFilter) -> MoveResult;

#[derive(Component, Reflect, Clone)]
pub struct KinematicCharacter { pub shape: CharacterShape, pub settings: MoveSettings }

// ---------- Events ----------
#[derive(Clone, Debug)]
pub enum CollisionEvent {
    ContactBegin { a: Entity, b: Entity },
    ContactEnd { a: Entity, b: Entity },
    TriggerEnter { sensor: Entity, other: Entity },
    TriggerExit { sensor: Entity, other: Entity },
    // `point`: the middle of the contact, by how hard each part of it pushed.
    Impact { a: Entity, b: Entity, point: WorldPos, normal: Vec3, impulse: f32,
             material_a: PhysicsMaterialId, material_b: PhysicsMaterialId },
    JointBroken { joint: Entity },
    Sleep { body: Entity },
    Wake { body: Entity },
}
impl Event for CollisionEvent {}

/// Static world geometry changed (cell streamed, piece destroyed, static converted to dynamic).
/// Consumed by navigation tile rebuilds and NPC cover caches.
#[derive(Clone, Debug)]
pub struct GeometryChanged { pub min: WorldPos, pub max: WorldPos, pub layers: LayerMask, pub tick: u64 }
impl Event for GeometryChanged {}

// ---------- Snapshots and rewind ----------
pub struct PhysicsSnapshot { /* tick, body states, joint states, manifold cache (optional) */ }
pub struct PhysicsSnapshotFilter { pub bodies: BodySelection, pub include_contact_cache: bool }

pub struct RewindBuffer { /* ring of per-tick HitRelevant poses */ }
impl RewindBuffer {
    pub fn oldest_tick(&self) -> u64;
    pub fn newest_tick(&self) -> u64;
    /// `view_time` = tick + fraction in [0,1). Errors if outside the stored window.
    pub fn rewound_batch_raycast(&self, statics: &SceneQuery, view_time: TickTime, rays: &[Ray],
                                 filter: &QueryFilter, out: &mut [Option<RayHit>]) -> Result<(), PhysicsError>;
    pub fn pose_at(&self, collider: ColliderHandle, view_time: TickTime) -> Option<(WorldPos, Quat)>;
    /// Read-only view at `view_time` over hit-relevant colliders, current statics and
    /// hit-relevant statics removed after `view_time`. Errors if outside the stored window.
    pub fn view_at<'a>(&'a self, statics: &'a SceneQuery, view_time: TickTime)
        -> Result<RewoundView<'a>, PhysicsError>;
}
/// Same query methods as `SceneQuery` (raycast, sweep, overlap, batch_raycast).
pub struct RewoundView<'a> { /* borrows the buffer and the statics snapshot */ }
```

> **Resolution (delegated review, 2026-11-02).** `step_subset` returns `Result<(), PhysicsError>`: an unknown handle is `StaleHandle`, a static or kinematic body `InvalidValue`, and a refusal steps nothing. Kinematic bodies go to their targets as in `step`, with their `BodyMove`s, so re-simulation drives proxies and the predicted pawn with kinematic targets each tick. Unlisted dynamic bodies that a listed or moving kinematic body can reach, every awake one, and every body touching or jointed to one of those are held as kinematic proxies for the tick, and their pose, velocities, sleep state and timer and CCD flag are written back; every other unlisted body is left untouched. With rapier, a proxy that was asleep wakes with its island on the next `step` (raising `Wake`, and `Sleep` when it settles again), and awake proxies in contact keep the subset tick's warm-start impulses, so later `step`s can differ from a world that never ran it, as after a body-state restore. Events cover only pairs with a listed body: no `JointBroken`, and no trigger events of kinematic bodies, which the next `step` does not raise either. No rewind slot is recorded. With every dynamic body listed it matches `step` bit for bit apart from those events. A full snapshot restored afterwards is bit-exact. The in-house backend (PHYS-09/10) replaces the swap.

> **Resolution (delegated review, 2026-11-02).** `RewindBuffer::view_at(&self, statics: &SceneQuery, view_time: TickTime) -> Result<RewoundView, PhysicsError>` returns an owned `RewoundView` with no lifetime. It holds the live static tree by `Arc` and its own rewound tree, is `Send + Sync + 'static`, and derefs to `SceneQuery`, so every query works on it and it can be sent to jobs or kept past the tick. `RewoundView::view_time()` gives its time; its `tick()` is the view time's tick and its `body_move` is always `None`. `rewound_batch_raycast` takes `jobs: &JobSystem` first, like `SceneQuery::batch_raycast`. `PhysicsWorldDesc` also has `rewind_max_colliders`, and `RewindBuffer::stats` reports the window, drops and memory. The per-slot tree in "Rewind for lag compensation" spans the interval from one slot to the next, with bounds that hold each collider at every fraction, and is built the first time a view needs it rather than every tick. A removed hit-relevant static's removal tick is the first tick whose state lacks it, and a view at time V includes it iff V is before that tick.

> **As built (PHYS-12a, done).** The cloth sketch below differs from the code in four ways. `ClothDesc::mesh` is the plain `ClothMesh` itself, not an `AssetRef` (`reviews/physics-vehicles-recut-ruling.md`, 3). `ClothDesc` also has the frame it starts in, `self_collision`, `max_stretch`, `density`, `thickness`, `friction`, `damping`, `air_drag` and `gravity`. `step` returns `Result<(), PhysicsError>`, because it takes wind and colliders from the caller and the module refuses NaN and infinity at its boundary; on an error nothing has moved. `ClothSim` also has `set_frame`, `set_attachment`, `teleport`, `reset` and `set_quality`.

> **As built (PHYS-13a, done).** `replace_static_with_compound` and `detach_children` return `Result`s. A detached chunk gets a new collider handle, so `detach_children` returns `BodyParts { body, colliders }`, not a `BodyHandle`, and the handle lists are `Vec`s. The body pool is the backend's reused slots. The many-at-once calls, freezing and `prepare_part_removal` are not in the sketch.

> **As built (PHYS-05, PHYS-12b).** The ragdoll sketch below differs from the code. A bone carries its own joint limits, so there is no `RagdollJoint`, and the lists are `Vec`s. `spawn_ragdoll` takes each bone's world pose and velocities. `set_ragdoll_drive_targets` returns `Result<(), PhysicsError>`, takes a `strength` from 0 to 1, and ignores the first bone's target. `RagdollDesc::drive`, `RagdollPose` and `ragdoll_local_pose` are not in the sketch.

```rust

// ---------- Cloth ----------
pub struct ClothSim { /* XPBD particles, constraints, collision proxies */ }
pub struct ClothDesc { pub mesh: AssetRef<ClothMesh>, pub stretch_compliance: f32, pub bend_compliance: f32,
                       pub substeps: u8, pub attachments: Vec<ClothAttachment> }
impl ClothSim {
    pub fn new(desc: &ClothDesc) -> Result<ClothSim, PhysicsError>;
    pub fn step(&mut self, dt: f32, wind: Vec3, colliders: &[ClothCollider]);
    /// Origin plus origin-relative positions, authored vertex order, no normals.
    pub fn positions(&self) -> (WorldPos, &[Vec3]);
}

// ---------- Ragdolls ----------
pub struct RagdollDesc { pub bones: Vec<RagdollBone>, pub joints: Vec<RagdollJoint> }
pub struct Ragdoll { pub bodies: SmallVec<[BodyHandle; 24]>, pub joints: SmallVec<[JointHandle; 24]> }
impl PhysicsWorld {
    pub fn spawn_ragdoll(&mut self, desc: &RagdollDesc, root: WorldPos, pose: &[Transform]) -> Ragdoll;
    /// One local-space rotation per `RagdollDesc` bone, in skeleton order.
    pub fn set_ragdoll_drive_targets(&mut self, ragdoll: &Ragdoll, targets: &[Quat], strength: f32);
}

// ---------- Plugin and errors ----------
pub struct PhysicsPlugin { pub desc: PhysicsWorldDesc }
impl EnginePlugin for PhysicsPlugin { /* registers components, systems, cvars, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum PhysicsError {
    #[error("invalid shape: {0}")] InvalidShape(String),
    #[error("handle {0:?} is stale or unknown")] StaleHandle(u64),
    #[error("rewind time {requested:?} outside window [{oldest}, {newest}]")]
    RewindOutOfRange { requested: TickTime, oldest: u64, newest: u64 },
    #[error("snapshot from incompatible build or schema")] SnapshotMismatch,
    #[error("physics memory budget exceeded")] BudgetExceeded,
}
```

Example: hitscan from gameplay.

```rust
fn fire_hitscan(
    physics: Res<PhysicsWorld>,
    jobs: Res<JobSystem>,
    shots: Query<&PendingShot>,
    mut hits: EventWriter<ShotResolved>,
) {
    let rays: SmallVec<[Ray; 64]> = shots.iter().map(|s| s.ray).collect();
    let mut out = [None; 64];
    physics.query().batch_raycast(&jobs, &rays, &QueryFilter::weapons(), &mut out[..rays.len()]);
    for (shot, hit) in shots.iter().zip(out) { hits.send(ShotResolved::new(shot, hit)); }
}
```


## Data formats and schemas

- **`CookedShape` (binary, `.mphys`, `euc_physics_format`)**: a 96-byte little-endian header
  `{magic "MPHS", format_version u16, kind u8 (convex, compound, trimesh, heightfield), codec u8 (0 raw),
  flags u32, header_len u32, payload_len u64, cook_fingerprint [u8;16], aabb_min/aabb_max [f32;3],
  payload_hash [u8;32] (blake3 of the payload)}`, then the payload, every array 4-byte aligned:
  convex (≤ 255 vertices, `u16` triangles), compound (2 to 256 convex parts in the shape's frame),
  trimesh (`f32` vertices, `u32` triangles, optional `u16` material per triangle), heightfield
  (rows and columns 2 to 4,097, scale, `u16` heights over a minimum and step, optional hole bits and
  material per cell). Bytes are in canonical form, so one shape gives one file; the artifact's
  `ContentHash` is blake3 of the whole file, and the runtime never refuses on the cook fingerprint.
  Quantised vertices, cooked BVHs, face planes and half-edges, and height-field tiles with quadtrees
  are version-2 sections added with the in-house midphase (PHYS-06, PHYS-09). Rapier builds its own
  at load. Written by `euc_physics_cook`; stored in `.mpak` via [io-streaming](../assets/io-streaming.md).
- **`StaticColliderBatch` (per cell, cooked)**: list of `(ShapeRef, Transform relative to cell origin, material, layer)`
  plus a prebuilt BVH subtree over the batch; loaded with the cell and inserted in one operation.
- **Physics material table** (RON asset `physics_materials.ron`): `[{id, name, static_friction, dynamic_friction, restitution, density_kg_m3, combine, surface, rolling_resistance?}]`;
  `id` is the dense `u16` assigned when an entry is added and never reused (cooked shapes store it), ≤ 4,096 materials.
- **Collision matrix** (RON asset `collision_layers.ron`): 64 named layers and a symmetric 64×64 bit matrix; query presets (`weapons`, `camera`, `ai_sight`, `audio`, `vehicles`) as named masks.
- **`RagdollDesc`** (RON, authored in the ragdoll tool): bone names (matching `Skeleton` in [animation](animation.md)), shape per bone, D6 limits, drive defaults, mass distribution.
- **`PhysicsSnapshot` (binary)**: `{magic "MPSN", version, build_hash u64, tick u64, body_count}`, then SoA blobs
  (pose, velocity, sleep state, kinematic targets), joint states, optional manifold cache. Used for rollback, replays and repro bundles.

  > **Resolution (delegated review, 2026-11-01).** `MPSN` version 1 is the engine's own body-state
  > format: backend-neutral fields (pose, velocities, sleep state and timer, kinematic target, last
  > `BodyMove`) and joint handles, never third-party physics state. The header carries the tick
  > layout hash (tick rate and substeps) in place of `build_hash`, because the fields do not depend
  > on the backend. `PhysicsSnapshotFilter` has no `include_contact_cache` yet: the contact cache
  > is a future optional section, owned by the in-house backend, which owns its manifolds, and a
  > reader of that version still reads version 1. The full in-memory `snapshot()` is the bit-exact
  > path and `snapshot_filtered` the filtered one; a body-state restore is bit-exact only for
  > kinematic bodies and bodies out of contact. `RollbackSession` and any other use where peers
  > must agree bit for bit use the full snapshot. Body-state snapshots are for server-corrected
  > prediction, tests and repro bundles. A predicted vehicle chassis in contact resimulates within
  > about a millimetre, not bit for bit (vehicles, Networking).
  >
  > **Version 3 (PHYS-10e, fixed by PHYS-11c; with the in-house step).** The optional section is built: a world on the in-house step
  > always writes it, with contacts in the engine's handles and what joints hold, and a restore there is
  > bit-exact in contact too, if the bodies left out do what they did and none has gone to another region since. `Impact` events are told again.
  > What the step keeps is the last section, with a number (`u16`, now 1) and its length (`u32`) before it. Whatever changes it raises
  > the number, and a build refuses another one with `SnapshotMismatch`.
- **`RewindBuffer`** is in-memory only; for replays and anti-cheat review, [replication](../networking/replication.md)'s `ReplayLog` records the same `HitRelevant` poses.
- **Network**: physics owns no wire messages; replicated components (`Transform`, `Velocity`) are quantised by replication using `QuantizedQuat` and `WorldPos` delta encoding.
- **CVars owned**: `physics.backend` (engine), `physics.substeps` (4, for that backend only), `physics.region_size_m` (2048), `physics.sleep_linear_threshold` (0.05 m/s),
  `physics.sleep_time_s` (0.5), `physics.rolling_resistance` (0.01, not for `rapier`), `physics.ccd_swept_speed_mps` (30), `physics.max_active_bodies` (20000 client / 8000 server),
  `physics.rewind_ticks` (48), `physics.batch_ray_bucket` (64), `physics.deterministic` (forced true on server),
  `physics.debug_draw` (off), `physics.cloth_quality` (Low/Medium/High/Ultra).

## Integration points

| Module | Physics consumes | Physics provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `Scope`, `TaskPriority`, `TickClock`, `TickTime`, `EnginePlugin` | `PhysicsPlugin`; step runs as `Tick` systems |
| [memory](../core/memory.md) | `Pool<T>`, `FrameAllocator`, `MemTag::Physics`, `MemoryBudget`, `MemoryPressure` | Budget report; drops sleeping far regions on pressure |
| [math](../core/math.md) | `Vec3`, `Vec3A`, `Quat`, `Affine3`, `WorldPos`, `Transform`, `Aabb`, deterministic float mode | — |
| [ecs](../core/ecs.md) | `World`, `Query`, `Changed<T>`, `Events<T>`, `Commands`, `Resource` | `RigidBody`, `Collider`, `Joint`, `KinematicCharacter` components; `PhysicsWorld` resource; `Events<CollisionEvent>` |
| [reflection](../core/reflection.md) | `Reflect`, `CVar<T>`, `SchemaExport` | Reflected components and material/matrix assets |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `DebugDraw`, `ProfileScope` | `euc.physics.*` spans and metrics |
| [asset-pipeline](../assets/asset-pipeline.md) | — (the pipeline calls `euc_physics_cook`; a `Processor` adapter wraps the same functions when the pipeline has one) | Collider cooking functions; `.mphys` artifacts |
| [world-partition](../world/world-partition.md) | Through `euc_world_physics` (L3): a cell's `static_colliders` payload as it activates and goes, and `GridDesc` for the region grid (PHYS-06c) | `insert_static_batch` / `remove_static_batch`; region bounds for streaming hints. No `OriginShift` rebase: regions keep fixed `f64` origins on clients and servers |
| [terrain-foliage](../world/terrain-foliage.md) | Heightfield samples converted by terrain into our `HeightfieldDesc` | Heightfield colliders; foliage collision proxies (trees) as static batches |
| [vehicles](vehicles.md) | — | Bodies, D6 joints, `batch_raycast`/`sweep` for wheel probes, `Ccd::Swept`, contact `Impact` events, `move_and_slide` for ridden mounts |
| [destruction](destruction.md) | Debris LOD response when step time is over target | Bulk body creation/destruction, `replace_static_with_compound`, `detach_children`, `Impact` events, joint breakage, `GeometryChanged`; `RewindBuffer` keeps removed hit-relevant chunks for rewound checks |
| [animation](animation.md) | — | `spawn_ragdoll`, `set_ragdoll_drive_targets`, body poses for blend-out, foot/hand IK probes via `SceneQuery` |
| [navigation](../game-ai/navigation.md) | — | Collider geometry export (triangles by AABB and layer mask) for navmesh build; `GeometryChanged` events for tile invalidation |
| [behavior](../game-ai/behavior.md) | — | `batch_raycast` for sight checks, `overlap` for perception volumes |
| [audio-engine](../audio/audio-engine.md) | — | `SceneQuery` used by `euc_audio_world` to implement `AcousticQuery`; `Impact` events with materials |
| [vfx](../rendering/vfx.md) | — | `SceneQuery` (collision for particles via trait in vfx), `Impact` events, `SurfaceType` for `ImpactTable` |
| [gameplay-framework](../gameplay/gameplay-framework.md) | — | `move_and_slide`, `KinematicCharacter`, hitscan queries with `RayHit::user_tag` (hit zone) and material, triggers |
| [character-rendering](../rendering/character-rendering.md) | — | `ClothSim::positions()` → `(WorldPos, &[Vec3])`, authored vertex order, no normals (character-rendering rebuilds them) |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | `TickTime` view times from `LagCompensator` | `RewindBuffer` (`view_at`, `rewound_batch_raycast`), `PhysicsSnapshot` save/restore and `step_subset` for re-simulation, deterministic stepping |
| [anti-cheat](../networking/anti-cheat.md) | — | Line-of-sight queries against rewound state, movement sweep validation |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `physics.*` commands (see Agent surface) |
| [verification](../ai-tooling/verification.md) | — | Benchmark scenes, determinism hashes, golden step captures |

**Interface requests**

- **`TickTime` (kernel, answered)**: [runtime-kernel](../core/runtime-kernel.md) defines
  `TickTime { tick: u64, fraction: f32 }` next to `TickClock`. Physics uses `euc_kernel::TickTime`
  and defines no local copy.
- **Deterministic transcendental functions (math)**: math's strict mode covers `sqrt`, `sin`/`cos`
  and `atan2`. Physics derives `acos` from `atan2` and `sqrt`, so nothing more is needed.
- **Wind for cloth**: physics (L2) cannot depend on `WindField` (L3). Callers pass a wind vector;
  no interface change needed, recorded here so writers of [time-weather](../world/time-weather.md)
  and [animation](animation.md) do not add the edge.
- **Hit zones (gameplay, answered)**: `Collider::user_tag` is a caller-owned `u32` returned in
  every `RayHit`, so `batch_raycast` gives gameplay the hit zone and the material in one result.
- **Heightfield handoff**: [terrain-foliage](../world/terrain-foliage.md) depends on physics
  (permitted) and converts `HeightfieldTile` into our `HeightfieldDesc`; physics must not import `HeightfieldTile`.

## Performance budgets

Reference machine: console baseline (README §2.1), 14 worker threads unless stated. Benchmarks
in `euc_physics/benches`, run as CI perf gates on a fixed runner class.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Client step, flagship city scene (2,000 active dynamics, 300 sleeping islands, 50 ragdolls, 40 vehicles) | ≤ 1.2 ms | 2.0 ms | `bench_city_step`, `euc.physics.step` span |
| Client step, debris storm (20,000 active dynamics in one area) | ≤ 3.0 ms | 4.5 ms (triggers debris LOD) | `bench_debris_20k` |
| Server step, P7 150-participant session (150 players, 60 vehicles, 1,500 dynamic props) at 128 Hz | ≤ 1.0 ms | 1.5 ms | `bench_server_step_150` |
| `batch_raycast`, 10,000 rays vs city statics + dynamics | ≤ 0.6 ms | 1.0 ms | `bench_batch_ray_10k` |
| `sweep_projectiles`, 2,000 projectiles (ball and point) vs city statics + dynamics | ≤ 0.5 ms | 1.0 ms | `bench_projectile_sweeps` |
| Single `raycast` p99 (cache-warm, city) | ≤ 2 µs | 5 µs | `bench_single_ray` |
| `rewound_batch_raycast`, 500 rays, 150 players | ≤ 0.15 ms | 0.3 ms | `bench_rewind_rays` |
| `move_and_slide`, per character | ≤ 8 µs | 15 µs | `bench_character_move` |
| Character moves, 150 players server re-sim of 8 ticks (prediction) | ≤ 0.5 ms | 1.0 ms | `bench_resim_characters` |
| Insert static batch (cell with 5,000 colliders) | ≤ 0.2 ms main-thread | 0.5 ms | `bench_cell_insert` |
| Snapshot + restore 2,000 bodies (rollback) | ≤ 0.1 ms | 0.2 ms | `bench_snapshot_restore` |
| Cloth: 40 characters × 600-particle capes, Medium | ≤ 0.6 ms | 1.0 ms | `bench_cloth_40` |
| Static part swapped for 40 chunks, batch marked destructible (physics' share of destruction's activation) | ≤ 0.03 ms | 0.075 ms | `bench_activate_chunks_40`, the worse of one region and a region edge |
| 200 chunks let go as bodies (physics' share of destruction's explosion) | ≤ 0.35 ms | 0.70 ms | `bench_let_go_chunks_200`, the worse of one region and a region edge |
| Static colliders resident (flagship client) | 3M | — | `physics.static_count` gauge |
| Memory, client flagship | ≤ 600 MB | 750 MB | `MemTag::Physics` budget |
| Memory, server shard | ≤ 1.5 GB | 2 GB | same |
| Steady-state allocation in step or queries | 0 | 0 | allocation-counting test allocator |

Engine context: of the README's ≤ 5 ms simulation critical path at 60 fps, physics owns ≤ 1.5 ms
including vehicles' calls into it; on the server's ≤ 6 ms at 128 Hz, physics plus lag
compensation queries owns ≤ 1.5 ms.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `rapier3d` (Apache-2.0) | latest stable 0.x (verify at implementation time) | 1 | v1 backend behind `PhysicsWorld` for P2–P3: bodies, colliders, joints, queries, CCD, character controller, enhanced-determinism feature | Single world origin in `f32` (or `f64` build that halves SIMD width); no region partitioning; PGS/TGS-style solver without soft-step substepping parity; no rewind buffer; static BVH rebuilt rather than streamed as prebuilt subtrees; limited batch-query API | Wrap behind our API from day one; feed it one region at a time. Fork in P3 to add query snapshots, batched rays and a rewind buffer if v2 is not ready. Replace solver, broadphase and query engine in-house for v2 (P4) because regions, streamed BVH subtrees and rewind are structural, not patchable |
| `parry3d` (Apache-2.0) | latest stable | 1 | Shape types, GJK/EPA, TOI and BVH reference in v1 (comes with rapier); cook-time hulls and V-HACD (direct dependency of `euc_physics_cook` only) | General-purpose; no packet traversal; allocates in some query paths | Keep as a correctness oracle in tests after v2 replaces it on the hot path |
| `avian3d` (MIT/Apache) | latest stable | Reference | ECS-native XPBD rigid bodies; design reference for ECS sync and substepping | Bevy-coupled; XPBD for rigid contacts is less stiff for stacks than TGS soft-step | Study only |
| Box2D v3 (MIT, C) | v3.x | Reference | Soft-step TGS, graph colouring, SIMD solver, continuous design; the v2 solver follows its approach in 3D | 2D, C | Port algorithms, not code |
| Jolt Physics (MIT, C++) | 5.x | Reference / optional Tier 1 via FFI | Benchmark baseline and design reference for large-world broadphase, character controller, determinism | C++ FFI adds build and safety cost; not wanted in core | Use in a benchmark harness to keep our numbers honest; fallback v1 backend only if rapier blocks P3 |
| `parry3d` V-HACD (Apache-2.0; port of V-HACD 2.x/3, BSD-3 notice) | `=0.31.1` with rapier 0.36 | 1 | Convex decomposition at cook time, single-threaded | No merge to a hull count and no vertex cap (the cook adds both); exhaustive plane search slows at high resolution; no fill for open meshes; host libm in its eigensolver (`PerHost`) | Replace with an in-house CoACD-style decomposition on deterministic math in v2 (better fit, `Strict`); C++ V-HACD 4 only as an optional cook backend by a new decision |
| `meshopt` (MIT) | latest stable | 0 | Mesh simplification for collision proxies at cook time | None significant | Keep |
| `glam` (via `euc_math`) | latest stable | 0 | Vector types under `euc_math` | — | Owned by math |
| `proptest`, `criterion`/`divan`, `loom` | latest stable | 0 | Property tests, benchmarks, concurrency checks on query snapshot publication | Test-only | Keep |

No mature Rust crate offers streamed large-world partitioning, lag-compensation rewind or
deterministic batched hitscan at our scale; those are in-house from the start (v1 wraps them
around the bootstrap backend).

## Everything needed to be fully operational

- **Backend abstraction**: internal `Backend` trait so v1 (rapier) and v2 (in-house) run behind the same API; selectable per world for A/B determinism and perf comparisons.
- **Cook processors**: convex, trimesh BVH, heightfield and compound processors registered with [asset-pipeline](../assets/asset-pipeline.md); per-cell `StaticColliderBatch` built during world cook.
- **Content**: project default `physics_materials.ron` (≥ 40 surfaces: asphalt, concrete, glass, metal sheet, wood, flesh, water, grass, sand, mud, snow, ice...), `collision_layers.ron` with standard presets, ragdoll templates for the standard humanoid and quadruped skeletons.
- **Test scenes**: stacking pyramid (stability), domino chain, ragdoll pile, vehicle on terrain, debris storm 20k, city block statics (5M triangles), 150-participant hitbox scene, cloth gallery, region seam crossing at 200 km/h.
- **Editor tools**: collider preview and edit in asset viewer, physics material and collision matrix editors, ragdoll setup tool with limit visualisation, simulation scrubber (record N ticks, scrub, inspect contacts), "drop object here" PIE tool.
- **Debug overlay**: active bodies, islands, pairs, solver time, top-10 most expensive islands with their location.
- **Docs**: rustdoc with examples on every public item; `AGENT.md` with the invariants below.
- **CI**: unit, property, determinism, perf gates; loom on query-snapshot publication.
- **Runtime dependencies**: kernel jobs, ECS `Tick` schedule ordering (physics after gameplay intent, before animation post-physics and netcode record), memory budgets.

### Definition of done (v1, P2)

- [ ] Items 1–3, 5–15, 18, 19 and 22–24 of "What to build" exist behind this doc's API (v1 may be backed by the wrapped crate).
- [ ] The P2 climb runs the player character's movement and scene queries on `euc_physics` with no third-party physics types outside the crate.
- [ ] Stacking and character tests pass; all perf hard limits at P2 scene scale met.
- [ ] Deterministic mode passes the cross-worker-count hash test.
- [ ] Agent surface registered with contract tests.

v2 (P4) adds: in-house solver/broadphase/query engine, regions and seam handling, streamed static
batches, `RewindBuffer` and query snapshots (needed already in P3: shipped as a fork extension if
v2 slips) and swept CCD for vehicles; cloth and ragdolls follow in P5. v3 (P7) adds: flagship-scale budgets, GPU cloth,
reduced-coordinate ragdolls, cross-platform deterministic mode for rollback games, server
meshing support (bodies handed between shards).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Shape tests (every pair in the shape matrix), mass properties, joint limits, sleeping, layer filtering, event ordering | 100% of pairs covered; line coverage ≥ 85% on narrowphase and solver |
| Property | Raycast vs brute-force reference over random shapes and transforms; `sweep` TOI ≤ exact TOI; `overlap` matches SAT oracle | 10k cases per PR, 1M nightly; zero mismatches beyond 1e-4 m |
| Property | Region seam: bodies crossing region edges have exactly the pose of a reference with the same tick rule that stores its position as `f32` in the frame of the region holding it | Zero violations |
| Stability | 20-box stack, 100-box pyramid, 30-body ragdoll pile settle and sleep | Stack drift < 1 cm sideways over 10 s, and < 2 cm down by its own weight; pile asleep within 5 s |
| Tunnelling | 900 m/s projectile vs 1 cm plate; 80 m/s vehicle vs 10 cm pole; 10k random fast bodies vs thin walls | Zero tunnelling events |
| Determinism | Debris and ragdoll scene, 10k ticks, worker counts 1/4/14, deterministic mode; snapshot hash every tick | Bit-identical |
| Rollback | Snapshot at tick t, simulate 16 ticks, restore, re-simulate with same inputs | Bit-identical to first run |
| Rewind | 150 moving hitboxes; rewound rays at random view times vs analytically computed hits | 100% agreement at slot times; ≤ 1 mm error at interpolated times |
| Golden | 600-tick capture of standard scenes (pose hashes) per build | Matches approved golden; changes need human approval |
| Perf | Bench table above | Hard limits block merge; > 5% regression blocks merge unless approved |
| Soak | 1-hour city drive with debris, ragdolls and streaming at 300 km/h | No memory growth > 1% after warm-up; zero frames where physics > hard limit |
| Fuzz | `cargo fuzz` on `CookedShape` and `PhysicsSnapshot` deserialisation; degenerate geometry (zero-area triangles, NaN inputs rejected) | 1 CPU-hour nightly, zero crashes or panics |
| Concurrency | `loom` model of query snapshot double-buffer publication | All interleavings pass |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: crate with all public types from this doc as stubs; compile-only. Context: API sketch, workspace conventions.
2. **v1 backend wrap**: implement `Backend` over the bootstrap crate for one region; ECS sync systems; events. Gate: unit tests, stacking test, P2 sample scene.
3. **Material table and collision matrix** assets plus editor panels (separate editor-crate task). Gate: schema tests, filter unit tests.
4. **Character-controller primitives** (`move_and_slide`) as pure functions. Gate: character test suite (stairs, slopes, ledges, moving platforms), perf budget.
5. **Cook processors** (convex, trimesh BVH, heightfield). Gate: deterministic cook hash test, fuzz.
6. **Batched queries and query snapshots**. Gate: property tests vs brute force, loom, perf.
7. **`PhysicsSnapshot` and deterministic mode**. Gate: determinism and rollback tests.
8. **`RewindBuffer`** with the netcode team's hit-registration harness. Gate: rewind tests, perf.
9. **Ragdoll builder** with animation's ragdoll blending task. Gate: ragdoll pile stability.
10. **v2 broadphase and regions** (static BVH subtrees, dynamic tree, seams). One agent per sub-part; lead agent integrates. Gate: seam property test, cell insert budget.
11. **v2 narrowphase** (GJK/EPA/SAT/specialised pairs, manifolds). Gate: shape-matrix tests against `parry3d` oracle.
12. **v2 TGS solver** (scalar first, then four lanes wide). Gate: stability suite, and bit-identical whatever else is solved with an island and on any number of workers.
13. **CCD (speculative + swept)**. Gate: tunnelling suite.
14. **XPBD cloth**. Gate: cloth gallery golden, perf.
15. **Agent surface and debug draw**. Gate: contract tests.

### Context to give agents

- This doc; `euc_math` (`WorldPos`, deterministic mode), `euc_ecs` (schedules, events, change
  detection), `euc_kernel` (`Scope`), the crate's `AGENT.md`, benchmark baselines, and the
  reference oracle tests.
- For solver tasks: the "Solver" subsection plus Box2D v3 soft-step notes; for query tasks: the
  "Scene queries and hitscan" subsection verbatim.

### Invariants to put in every prompt

1. No allocation in `step`, queries or `move_and_slide` in steady state; scratch comes from the frame allocator or caller buffers.
2. In deterministic mode, results never depend on worker count, job timing or hash-map order.
3. Queries never block on or observe a half-finished step; they read the last published snapshot.
4. All positions crossing the crate boundary are `WorldPos` (`f64`); `f32` is region-local only.
5. Rewind never mutates live state.
6. No third-party physics type appears in the public API.
7. NaN/inf from content or network input is rejected at the boundary with `PhysicsError`, never propagated into the solver.
8. No `unsafe` (PHYS-10d needed none).

### Known traps for agents

- Raising iteration counts or stiffness to pass a stability test instead of fixing warm starting or mass-ratio handling.
- Using `f32` world positions "temporarily" in a new code path (breaks at 10 km from origin; seam tests catch it only if the scene is far from origin, so test scenes sit at 150 km).
- Parallel reductions (sum of impulses, island merges) whose order depends on threads.
- Sorting by pointer or `TypeId` for determinism (not stable across builds).
- Tuning CCD thresholds per benchmark scene; gates include randomised variants.
- Making the character controller "feel better" by adding hidden velocity smoothing that breaks netcode re-simulation.

### Human review required

- Solver and narrowphase algorithm changes, determinism rules, any `unsafe`, `RewindBuffer`
  semantics and window length, public API, budget relaxations, and bootstrap-crate fork patches.

## Agent surface

Registered under `physics.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). All commands take `world`.
Mutating commands need `world.write` scope and are audited. `physics.capture_step` needs
`capture`, and `physics.determinism_check` needs `session.manage`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `physics.stats` | `{world}` | `{bodies: {dynamic, kinematic, static, sleeping}, islands, pairs, regions_active, step_ms_p50, step_ms_p99, memory_bytes}` | None |
| `physics.raycast` | `{world, origin: WorldPos, dir, max_dist, preset?: string, layers?: [string]}` | `RayHit` JSON or `null` | None |
| `physics.batch_raycast` | `{world, rays: [..], preset}` | `[RayHit or null]` | None |
| `physics.overlap` | `{world, shape, at, rot, preset}` | `[{entity, body}]` | None |
| `physics.sweep` | `{world, shape, from, rot, dir, dist, preset}` | `SweepHit` or `null` | None |
| `physics.rewind_raycast` | `{world, view_tick, fraction, origin, dir, max_dist}` | `RayHit` or `null` | None (server/headless only) |
| `physics.apply_impulse` | `{world, entity, impulse, at}` | `{ok}` | Wakes and pushes the body |
| `physics.set_body` | `{world, entity, patch}` | `{ok}` | Edits `RigidBody`/`Collider` (schema-validated) |
| `physics.spawn_test_body` | `{world, shape, at, velocity?, material?}` | `{entity}` | Spawns a dynamic body |
| `physics.debug_draw` | `{world, categories: [shapes, contacts, islands, bvh, queries], duration_s}` | `{ok}` | Toggles debug draw |
| `physics.capture_step` | `{world, ticks}` | `{capture_id, hashes: [u64]}` | Records snapshots per tick for repro bundles |
| `physics.determinism_check` | `{scene, ticks, worker_counts: [n]}` | `{identical: bool, first_divergence_tick?}` | Runs headless sessions |
| `physics.materials` | — | Material table JSON | None |
| `physics.collision_matrix` | — | Layers and matrix JSON | None |
| `physics.invariants` | — | The eight invariants above | None |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Wrapped bootstrap backend, single region, ECS sync, character primitives, batched queries, snapshots, deterministic mode, rewind as a fork extension for P3 | Any of: P4 world > 4 km from origin; cell insert > 0.5 ms; batch ray budget missed with 16-player P3 bots; rollback restore budget missed |
| v2 | P4–P5 | In-house regions, streamed static BVH subtrees, dynamic tree, TGS soft-step SIMD solver, swept CCD, XPBD cloth and ragdolls (P5), destruction bulk APIs | Flagship city soak misses step budget; debris storm > 4.5 ms; 150-participant 128 Hz server step > 1.5 ms |
| v3 | P7 | Reduced-coordinate articulations, GPU cloth and GPU debris (cosmetic, non-authoritative), cross-shard body handoff for server meshing, cross-platform deterministic rollback mode, learned contact models for cosmetic piles | — (10-year target) |

10-year notes: agents will create physics content at volume (generated props with auto-cooked
colliders). The cook pipeline must reject bad colliders automatically (budgets on hull count,
triangle count, mass ratios), and the agent surface must let an agent reproduce any physics bug
from a capture id alone.

## Risks and open questions

- **Bootstrap backend lock-in.** v1 behaviour (friction feel, character tuning) differs from v2. Mitigation: golden feel tests (character trajectories, vehicle skid curves) recorded in P2 and re-approved on switch; both backends runnable side by side.
- **Region seams.** Stacks or joints straddling a seam can jitter. Mitigation: 64 m ghost margin; joints force both bodies into one region; seam stress test in CI.
- **Rewind memory at 128 Hz.** 33 slots × 150 players × ~20 hitbox shapes is small (~3 MB of poses; with every interval tree cached about 6 to 7 MB), but adding vehicles and cover pieces grows it. Mitigation: `hit_relevant` opt-in with a count budget (≤ 6,000 colliders per slot) and metric.
- **Determinism with SIMD across CPUs.** Lanes are four wide on every machine and no product is fused, so builds do not differ (PHYS-10d).
- **Debris explosions** blowing the budget. Mitigation: debris LOD (sleep, freeze to static, despawn) driven by [destruction](destruction.md) when `euc.physics.step` exceeds target for 3 ticks.
- **GPU cloth ownership.** Solver kernels here, dispatch in rendering. Open question: does the compute pass live in `euc_char_render` or a physics-owned render feature? Current lean: character-rendering registers it; physics provides WGSL/Slang kernels as data.
- **Decomposition quality**: parry's V-HACD is the 2.x/3 algorithm. Mitigation: the corpus check and the triggers in the PHYS-04 decision record (4.6).
- **Open question**: should vehicles get a dedicated reduced-coordinate solver path (wheels as articulations) in v2? Decide with the vehicles team after P4 feel tests.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| PHYS-D1 | 2 km physics regions with `f64` origins and local `f32` | Meets 0.1 mm precision at 100+ km while keeping SIMD `f32` math | `f64` everywhere (half SIMD throughput); single origin with rebasing (breaks servers with players far apart) |
| PHYS-D2 | TGS soft-step solver with substeps | Stable stacks, ragdolls and mass ratios without per-scene tuning | PGS with many iterations (soft, slow); XPBD for rigid contacts (less stiff stacks) |
| PHYS-D3 | XPBD for cloth and soft bodies only | Robust and simple for deformables | One solver for everything (compromises both) |
| PHYS-D4 | Speculative contacts by default, swept CCD opt-in | Cheap and parallel for most bodies; exact where it matters | Swept CCD for all (serialises islands) |
| PHYS-D5 | Query snapshots published per step | Queries from any system without locks or step stalls | Locking the world (contention); queries only between steps (scheduling rigidity) |
| PHYS-D6 | `RewindBuffer` stores only `HitRelevant` colliders | Small, fast rewind for lag compensation | Full-world snapshots per tick (memory and time) |
| PHYS-D7 | Character controller as pure functions plus a thin component | Netcode can re-simulate movement without side effects | Stateful controller object (hard to roll back) |
| PHYS-D8 | Prebuilt per-cell BVH subtrees inserted on stream-in | No rebuild hitch while driving at 300 km/h | Runtime BVH build per cell (ms-scale hitches) |
| PHYS-D9 | Bootstrap with wrapped `rapier3d`, replace core by v2 | Ship P2 fast with a proven Rust engine | Build in-house first (slow); C++ engine via FFI (safety, build complexity) |
| PHYS-D10 | Wind and water reach physics as caller-supplied values | Keeps L2 physics free of L3 dependencies | Physics importing `WindField`/`WaterQuery` (layer violation) |
| PHYS-D11 | Cooked format in `euc_physics_format` and cooking in `euc_physics_cook`, both L0, the runtime depending only on the format | Every producer (pipeline, terrain, world, destruction, games) and both backends reach it without peer edges; no parry type can enter cooked data | `euc_physics_cook` at L2 with the runtime depending on it; a single crate with a `cook` feature; the format inside `euc_physics` |
| PHYS-D12 | parry3d's V-HACD plus an engine merge and vertex limit, convex cooks `PerHost` | Pure Rust, no new C++ build, measured fit within 5 % on simple shapes; the merge and limit make budgets hold | C++ V-HACD 4 (FFI, `unsafe`, still per host); CoACD (heavy C++, stochastic) |
