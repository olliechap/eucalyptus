# PHYS-69: bodies on tiles, meshes and moving ground

Decision Maker (Opus 5.6), 2026-12-26, read and tested on `b22884540`. A delegated ruling, not the owner's. (M) measured here, in release unless it says otherwise, on the in-house step; (R) read.

**Approved with changes 1 to 5.** As it stands it may not merge: bodies that turn trip over flush seams between separate slabs and meshes, which they did not before. Changes 1 and 2 mend that, a few lines each, tried here. No second look is needed if they go in as written and the two new tests hold.

| Question | Ruling |
|---|---|
| 1. The look-ahead that counts turning | **Right idea, two faults**: `look_around` does not look as far (change 1), and hulls and compounds turn out farther than it says (change 3) |
| 1. Contacts that wait, from a mesh's or field's own triangles (`has_farther`) | **Accepted** |
| 1. Contacts that wait, of separate pieces (`waits`, `is_free`) | **Wrong as written**: they push in ways that no ground does (change 2). Worth having once mended |
| 1. The far points in `at_rim`; any free place, keep it; kinematic ground | **Accepted** |
| 1. The kept judgement | **Accepted.** It gives the same bits as judging anew each tick |
| 2. Golden `ed949d5a...` | **Approved.** All of the change is `has_farther`: with that alone off the hash is `919cec6f...` again (M) |
| 3. The bounds | **Accepted**, all four |
| 4. Bounded and not mended | **Accepted**, the closed mesh too. The text claims more than is so in some places (change 5) |
| 6. `done` | PHYS-10d, 10e, 63, 64, 53 and 11a may be marked, in that order |

## The fault (M)

A box of 1 m turns on the spot, without friction, where its corners cross the seam between two flush slabs. Nothing should slow it. The worst of 12 places, after 2 s:

| Turns at | 2 | 5 | 10 | 20 | 40 rad/s |
|---|---|---|---|---|---|
| Before PHYS-69, static slabs | 0 | 0 | 0 | 0 | 0 |
| Now: spin off by, rad/s | 0 | 2.2 | 4.4 | 8.4 | 15.7 |
| Now: thrown up by | 0 | 17 mm | 73 mm | 0.24 m | 0.71 m |
| With change 1 | 0 | 0 | 0 | 0 | 0 |

Kinematic slabs do the same now, and did it before too. With change 1 they are right for the first time.

Bodies that fall and tumble over flat pieces 4 m long, without friction. The ground can only push them up, so what they lose along it is a false hit. How many of 60 were off by over 0.02 m/s, and the worst:

| Thrown at, turning at | | Before | Now | With change 1 | With 1 and 2 |
|---|---|---|---|---|---|
| 0 m/s, 3 rad/s | Box | 0 | 10, 0.18 m/s | 10, 0.18 | 0 |
| | Hull | 0 | 6, 0.07 | 6, 0.07 | 0 |
| 3 m/s, 8 rad/s | Box | 0 | 15, 2.2 | 13, 0.11 | 0 |
| | Cylinder | 0 | 8, 0.8 | 8, 0.8 | 0 |
| 12 m/s, 20 rad/s | Box | 1, 0.03 | 31, 10 | 24, 1.7 | 0 |
| | Hull | 0 | 33, 7.9 | 26, 3.2 | 0 |
| | Capsule | 1, 5.1 | 17, 5.1 | 12, 5.1 | 0 |

Separate meshes are the same. One slab, one batch and tiles of fields have none, before or now, which is why the package's tests did not see it: its rough ground has no flat to compare with, and its one flat test does not turn the box.
With both changes it is better than before and than the backend: none of 200 a row, 24 rows, over 0.02 m/s. Bricks, pieces up to 0.2 mm proud and kinematic pieces have none over 0.05 m/s either. The backend has a few of each at 12 m/s, and so had bricks and proud pieces before. On slabs tilted by 0.35 rad up to 5 of 60 slow ones are off by up to 0.14 m/s, for 11 and 0.37 before.

**Why.**
1. A contact with the next slab is found from as far as the turning reaches, up to several cm. `look_around` still lists what is within 2 mm, or as far as the body moves. So the next slab is not listed, or the body has only one piece listed, and the contact is not weighed at all. Its push is off the slab's buried side.
2. `is_free` asks whether another piece is in the way of a point's push. It does not ask whether the push is straight out of the point's own piece. A tilted box over a seam touches the slab's rim with its flat, so the push leans as the box does. The patch's other points lie in the middle of the slab, where no other piece is near. They were called free, and pushed the box sideways. The build spec says "its points straight out of the ground", which is what it should be; `has_farther` does check it.

## The kept judgement (M, R)

- *Nothing stale.* The stamp has the handle and generation of each piece, its place to the bit, and its shape. A shape's address cannot be used again while the registry's `Weak` holds it (R), and the engine has no call that changes a collider's shape in place. A new layer, a sensor, a joint or a piece that goes changes the list, so the stamp too.
- *Tried*: 12 worlds of 40 slow boxes on 64 slabs, a third kinematic, 24 rounds each in which slabs are made anew, moved by up to 3 mm, taken away or driven, and boxes are pushed at 0.1 mm/s to 1 m/s. With the kept answers and with all judged anew: the same hash. With 0 and 3 workers: the same. In debug, two of the worlds: the same as in release.
- *Rewinds*: in those worlds 576 restores, half full and half of body states, each stepped 8 ticks again: none differs. The test can see it: with the stamp not looked at, 50 of 576 differ.
- *Two contacts at two poses.* They are up to 0.1 mm apart for each, and one could clear the other both ways. Then the body moves, both are found anew at one pose, and it ends. 200 boxes a row creep at 0.3 to 100 mm/s over seams, along walls and between two, 15 s each: none sinks over 0.24 mm on the eight rows that ran, where the backend's sink up to 1.2, and none falls for a tick. On the rows that ran both ways, keeping the answers changed nothing.
- `Turned` and its points are moved with the body rightly (R).

## Rough ground (M)

The table's rows are right for its 150 rooms. Of 600 others, 7,200 boxes a row, over 3 cm deep for 10 ticks or more:

| | One field | Tiles | One mesh | Tiles of meshes | Backend, tiles |
|---|---|---|---|---|---|
| Let fall, before | 8 | 20 | 9 | 8 | 1 |
| Let fall, with the changes | 1 | 2 | 1 | 0 | 1 |
| Loaded, before | 28 | 36 | 26 | 26 | 0 |
| Loaded, with the changes | 3 | 14 | 3 | 2 | 0 |
| Thrown, before | 5 | 6 | 4 | 3 | 0 |
| Thrown, with the changes | 1 | 3 | 1 | 0 | 0 |

As committed it gives 2, 15 and 1 on tiles of fields, so the changes cost nothing here that can be told from chance. They are up to 13 cm deep. All but one come out by themselves within 27 ticks. That one stays 3.7 cm in on one field and one mesh, and on tiles is at 2.6 cm at the end. None falls through. This is a large gain, and enough behind the switch. It is not nought.
Both kinds of waiting points earn their place. Of 18,000 boxes let fall on tiles of fields 9 sink, 16 without `waits`, 20 without `has_farther`, 28 without either. Loaded: 28, 36, 41, 52.

## The bounds

| Test | Ruling |
|---|---|
| `impacts_on_a_ridge_tell_what_was_given`, over 400 | The count only shows that the test sees enough. What matters, none too much, is unchanged. It is 520 with the changes (M) |
| `a_heap_of_every_shape_settles`, 18 s | One still moves at 17 (M). It rocks, and gains nothing |
| `few_steep_fast_cylinders_land_deep`, 1 cm for nine in ten and 2 cm for all | Tighter, and earned: 7.2 and 12.7 mm (M) |
| Loaded boxes, two spared | **Accepted.** 2 of 1,800 with the changes, so it stands at its bound. If a later change tips it over, look at the counts of more rooms before the bound is widened. The reason given for it is not right (change 5) |

## Required before merge

1. **`look_around` looks as far as the contacts are found**, and
2. **a point waits only if its push is straight out of its own piece too**, and
3. **a hull and a compound have no ball to take off.** Of random hulls of four corners the bound was up to 19% short, 11 mm for one of 1 m. Their sphere is about the mean of their corners, and `ccd_thickness` is half of their box's least side, which is no ball in their middle. Boxes, balls, capsules and cylinders are right.

   All three, as tried. The bench is unchanged by them: tiles 26.0 ms, one field 9.3, city 18.4 to 19.2.

   ```diff
   --- a/engine/crates/simulation/euc_physics/src/detect/beside.rs
   +++ b/engine/crates/simulation/euc_physics/src/detect/beside.rs
   @@ -15,6 +15,7 @@ use rapier3d::prelude as rp;
    
    use super::*;
    use crate::narrow::{is_free, weigh, Placed, Push, Seen, Weighed, Weighing};
   +use crate::world::turns_out;
    
    /// In a manifold's user data: those of its points, a bit each from the first, that the solver was not given.
    type Unsent = u32;
   @@ -205,7 +206,9 @@ impl Detector {
                    let ahead = body.linvel() * params.dt;
                    let ahead = ahead.clamp_length_max(body.soft_ccd_prediction());
                    let mut reach = here.merged(&Aabb::new(here.mins + ahead, here.maxs + ahead));
   -                reach.loosen(params.prediction_distance());
   +                // And as the step does for one that turns, or it finds contacts that are not weighed.
   +                let turned = turns_out(collider, body, params.dt).min(body.soft_ccd_prediction());
   +                reach.loosen(params.prediction_distance() + turned);
                    let first = ground.len();
                    for (other, c) in near.intersect_aabb_conservative(reach) {
                        let on = c.parent().and_then(|b| bodies.get(b));
   @@ -378,7 +381,7 @@ impl Detector {
            if weighed == Weighed::Needless {
                for (i, (on, gap)) in ends.enumerate().take(u8::BITS as usize) {
                    let at = (on[usize::from(!is_first)], push.normal);
   -                if gap > YET && is_free(&pieces, own, at, memory, scratch) {
   +                if gap > YET && is_free(&pieces, at, memory, scratch) {
                        waits |= 1 << i;
                    }
                }
   --- a/engine/crates/simulation/euc_physics/src/narrow/beside.rs
   +++ b/engine/crates/simulation/euc_physics/src/narrow/beside.rs
   @@ -187,15 +187,15 @@ pub(crate) fn weigh(
        }
    }
    
   -/// Whether a push of the piece `own` straight out at `place` is a real one, with no other piece in its way.
   +/// Whether a push along `normal` from `place`, on the ground, is straight out of it there, its own piece as well as the others.
    pub(crate) fn is_free(
        ground: &[Placed<'_>],
   -    own: usize,
        (place, normal): (Vec3, Vec3),
        memory: &mut Memory,
        scratch: &mut Scratch,
    ) -> bool {
   -    most_moved(ground, own, &[place], normal, &mut memory.near, scratch).is_none_or(|m| m <= MOVED)
   +    let near = &mut memory.near;
   +    most_moved(ground, usize::MAX, &[place], normal, near, scratch).is_none_or(|m| m <= MOVED)
    }
    
    /// [`weigh`] for a push that is as upright as it gets.
   --- a/engine/crates/simulation/euc_physics/src/world.rs
   +++ b/engine/crates/simulation/euc_physics/src/world.rs
   @@ -14,6 +14,8 @@ mod load;
    mod seams;
    mod step;
    
   +pub(crate) use step::turns_out;
   +
    pub use bulk::BodyParts;
    
    use std::collections::{BTreeMap, BTreeSet};
   --- a/engine/crates/simulation/euc_physics/src/world/step.rs
   +++ b/engine/crates/simulation/euc_physics/src/world/step.rs
   @@ -685,8 +685,8 @@ fn thickness(shape: &dyn rp::Shape) -> f32 {
    }
    
    /// How much farther a collider may reach some way as its body turns for `dt`: by no more than what sticks out of the ball in
   -/// its middle goes about the centre.
   -fn turns_out(c: &rp::Collider, rb: &rp::RigidBody, dt: f32) -> f32 {
   +/// its middle goes about the centre. A hull and a compound have none to go by: the middle of what is round them is not theirs.
   +pub(crate) fn turns_out(c: &rp::Collider, rb: &rp::RigidBody, dt: f32) -> f32 {
        let turn = rb.angvel().length() * dt;
        if turn == 0.0 {
            return 0.0;
   @@ -694,7 +694,10 @@ fn turns_out(c: &rp::Collider, rb: &rp::RigidBody, dt: f32) -> f32 {
        let ball = c.shape().compute_bounding_sphere(c.position());
        let off = (ball.center() - rb.center_of_mass()).length();
        let far = ball.radius();
   -    let near = thickness(c.shape()).min(far);
   +    let near = match c.shape().as_typed_shape() {
   +        rp::TypedShape::ConvexPolyhedron(_) | rp::TypedShape::Compound(_) => 0.0,
   +        _ => thickness(c.shape()).min(far),
   +    };
        (turn * (off + (far * far - near * near).sqrt())).min(2.0 * off + far - near)
    }
    
   ```

4. **Tests.** Both below, in `tests/beside.rs`. They fail as it is now, the second with change 1 alone too, and pass on all three changes, whichever step the environment asks for. They ask for the in-house step themselves, for the gate does not. For the same reason `a_box_slides_over_the_seam_of_moving_slabs`, `boxes_loaded_*` and `boxes_thrown_*` set `in_house_step: true` as well: as they are, the gate runs them on the backend's step only, and nothing there guards this package.

   ```rust
   /// A floor without friction, 4 m a piece, on the in-house step.
   fn ice_floor(is_mesh: bool) -> PhysicsWorld {
       let mut w = world(WorldPos::ORIGIN, None, 1.0);
       let desc = PhysicsWorldDesc {
           in_house_step: true,
           ..w.desc().clone()
       };
       w = PhysicsWorld::new(desc).unwrap();
       for i in -6..6 {
           let shape = if is_mesh {
               let corner =
                   |i: u32| Vec3::new((i % 2) as f32 * 4.0 - 2.0, 0.0, (i / 2) as f32 * 10.0 - 5.0);
               ShapeRef::TriMesh {
                   vertices: (0..4).map(corner).collect(),
                   indices: vec![[0, 2, 1], [1, 2, 3]],
               }
           } else {
               ShapeRef::cuboid(Vec3::new(2.0, 0.5, 5.0))
           };
           let top = if is_mesh { 0.0 } else { -0.5 };
           let at = WorldPos::ORIGIN.offset(Vec3::new(i as f32 * 4.0 + 2.0, top, 0.0));
           add(&mut w, &BodyDesc::fixed(at), shape);
       }
       w
   }

   /// A box that turns on the spot over a seam goes on turning, and stays where it is.
   #[test]
   fn a_box_turns_on_the_spot_over_a_seam() {
       let jobs = JobSystem::new(0);
       for is_mesh in [false, true] {
           for spin in [2.0, 5.0, 10.0, 20.0, 40.0] {
               for from in 0..12 {
                   let mut w = ice_floor(is_mesh);
                   let at = Vec3::new(-0.75 + 0.03 * from as f32, HALF, 0.0);
                   let body = BodyDesc {
                       angular_velocity: Vec3::Y * spin,
                       angular_damping: 0.0,
                       ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
                   };
                   let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
                   (0..120).for_each(|_| w.step(&jobs, DT));
                   let (v, turn) = w.body_velocity(b).unwrap();
                   let off = (turn - Vec3::Y * spin).length();
                   assert!(
                       off < 0.01 && v.length() < 0.01,
                       "{spin} {from}: {v:?} {turn:?}"
                   );
               }
           }
       }
   }

   /// What tumbles over flat ground without friction is pushed up by it and never along it, seams or not.
   #[test]
   fn what_tumbles_over_flat_pieces_is_not_pushed_along_them() {
       let jobs = JobSystem::new(0);
       let runs = if cfg!(debug_assertions) { 10 } else { 60 };
       for (is_mesh, kind) in (0..8).map(|i| (i % 2 == 1, i / 2)) {
           for (speed, spin) in [(0.0, 3.0), (3.0, 8.0), (12.0, 20.0)] {
               for run in 0..runs {
                   let mut rng = Rng::stream(run, StreamId(77 + kind));
                   let mut r = |a: f32, b: f32| a + (b - a) * rng.f32();
                   let mut any = |x: f32, y: f32| Vec3::new(r(-x, x), r(-y, y), r(-x, x));
                   let (axis, turn) = (any(1.0, 1.0), any(1.0, 1.0));
                   let points = (0..12).map(|_| any(0.6, 0.4)).collect();
                   let shape = match kind {
                       0 => ShapeRef::cuboid(Vec3::new(r(0.1, 0.6), r(0.1, 0.6), r(0.1, 0.6))),
                       1 => ShapeRef::Cylinder {
                           half_height: r(0.1, 0.5),
                           radius: r(0.1, 0.5),
                       },
                       2 => ShapeRef::Capsule {
                           half_height: r(0.1, 0.5),
                           radius: r(0.1, 0.4),
                       },
                       _ => ShapeRef::ConvexHull { points },
                   };
                   let body = BodyDesc {
                       linear_damping: 0.0,
                       angular_damping: 0.0,
                       rotation: Quat::from_axis_angle(axis.normalize_or_zero(), r(0.0, 3.0)),
                       linear_velocity: Vec3::X * speed,
                       angular_velocity: turn.normalize_or_zero() * spin,
                       ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(Vec3::new(
                           r(-2.0, 2.0) - speed * 0.8,
                           0.9,
                           0.0,
                       )))
                   };
                   let mut w = ice_floor(is_mesh);
                   let b = add(&mut w, &body, shape);
                   (0..100).for_each(|_| w.step(&jobs, DT));
                   let v = w.body_velocity(b).unwrap().0;
                   let along = Vec3::new(v.x - speed, 0.0, v.z).length();
                   assert!(
                       along < 0.01,
                       "mesh {is_mesh}, kind {kind}, {speed} m/s, run {run}: {along} m/s"
                   );
               }
           }
       }
   }
   ```

5. **Text.**
   - `build/simulation/physics.md`, **Built**: that ground is listed as far as turning reaches; that a waiting point's push is straight out of its own piece; that hulls and compounds count whole. In *Moving ground*, add that a box which turned over such a seam tripped before too.
   - The table of 1,800: loaded on tiles of fields is 2 with the changes. Add the table of 7,200 above. Take out "The one is set spinning by its load within the tick, which nothing sees coming": in two of the rooms above the same box sinks alike with and without a load. The comment in `boxes_stay_on_rough_tiles` the same: say that 14 of 7,200 sink.
   - "No box of the rows above was thrown up or sank" goes: say how many sink, and that they come out.
   - *Overlaps with a closed mesh*: a sweep is only for what goes more than half its thickness in a tick, and slower bodies are the contacts' to keep out. Say so. Nothing here shows that a body pressed in by a load cannot get there.
   - `impacts_on_a_ridge_tell_what_was_given`: 520 ticks, not 465, and count the blows again or leave them out.
   - `modules/simulation/physics.md`: "comes down on the ground it turns on to and not into it" becomes "hardly ever into it", with the numbers. The same for `progress.md` if it says more.
   - `src/detect/beside.rs`, head: "A contact is judged from this tick alone" is no longer so. It rests on the pose it was found at and on the ground as it is now, and the step keeps the answer while neither changes.
   - `bench_tiles_step` before: 52.6 ms here for the 62.4 given, on the same bench and the parent's source. So a border cost 44 µs, and costs 17. The gain is real either way.
   - **Known limits** of PHYS-10b: the steep cylinder is 13 mm deep at most, but nine in ten are under 8 mm, not 5.
   - "RULING" becomes this file.

## Limits accepted, for the docs

- *Boxes under loads on rough tiles of fields* sink at about 1 in 500, over 3 cm for up to half a second and seldom longer. None of 7,200 does on the backend.
- *Poses pushed too far on saddles, rims that do not quite meet, closed meshes*: as the build spec has them. The first two were not taken again here. "Closed or bounded" was the scope, and this is bounded.
- *A body with `Ccd::Off`* is looked at no farther ahead for its turning, as for its speed (R). Say it in **Built**.

## `done`

All six were merged in PR 1192, whose merge is in this branch's history (M). That its merge check was clean I take from the request; I did not see it. Each has a ruling that approves it, with its changes recorded as made, and none has an open person check.

| Package | Depends on | May be `done` |
|---|---|---|
| PHYS-10d, 10e | PHYS-10c, `done` | Yes |
| PHYS-63, 64 | PHYS-10c, `done` | Yes. `reviews/phys63-ruling.md`, 6, left it to a person and to PHYS-10c. Add its **Reviewed** line to both sections, which have none |
| PHYS-53 | PHYS-10c, `done` | Yes |
| PHYS-11a | PHYS-09d, `done`; PHYS-10d, 10e | Yes, after those two, in the same change |

This is the delegated ruling that marked PHYS-09c to 10c, on the same terms. The log says so, and not that the owner did it. PHYS-11b, 68, 69, 70 and 71 stay at `review` until they are merged after a clean check; then 11b, 68, and the other three.

## For later packages

- PHYS-11c: a person accepts the loaded boxes' row above, or it is mended first. It is where the in-house step is still behind the backend.
- PHYS-11c: when the default turns, the whole of `beside` runs on the in-house step in the gate.

## Notes

- Not run here: `xtask ci`, `check-plan`, whole suites of other crates. Clippy on `euc_physics`, all targets, is clean with the changes. On the in-house step `beside`, `step`, `sweep`, `unreached`, `energy`, `d6`, `joints`, `ragdoll`, `snapshots`, `determinism`, `detection`, `detection_alloc`, `narrow_alloc`, `seams`, `regions`, `static_batch`, `rewind`, `replay`, `step_subset`, `character_contacts` and the vehicles' `wheels`, `hull`, `rest`, `lean`, `ground`, `spawn` and `damage` pass with them, but for the known `it_is_off_by_default` and `no_grid_world_is_unchanged`; so do both crates' unit tests, `beside`, `step` and `detection` on the default step. The gate that merges is still `cargo run -p xtask -- ci --affected --test-jobs 4`.
- `turns_out` is now called from `detect/beside.rs`. If the code pins ask for a row, that is approved for this call only.
- All probes and changes were taken out again.
