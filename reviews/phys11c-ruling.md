# PHYS-11c: a game may choose the in-house step

Decision Maker (`claude-opus-5-6`), 2026-12-26, read and run on `5bef5afb4`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores; (E) from the evidence handed in; (R) read.

**Approved with changes 1 to 4.** Change 1 mends a fault: a motor that asks for over 1,000 rad/s throws its wheels off. It was tried here and passes. No second look is needed if they are made as written and `xtask ci --affected` passes. It may be marked `done` by this ruling once the packages it depends on are.

| Question | Ruling |
|---|---|
| 1. One speed limit | **Approved with change 1** |
| 1. `WHIRL` at 1,000 rad/s, and `round_bodies_roll` at 990 | **Accepted. It is not raised** |
| 2. `MPSN` version 3 | **Approved.** It is frozen as this merges |
| 3. The setting | **Approved** |
| 4. The gate, which edits the protected `engine/ci/pre-merge.ron` | **Approved with changes 2 and 3** |
| 5. A client and a server on different steps | **Accepted**, with NETC-59 as filed |
| 6. Texts | **Change 4**: some are out of date, some say too much |

## Required before merge

### 1. A wheel at the limit stays on its axle

`Ties::calm` puts a body on a joint that is over the limit back to its speeds as the tick began, in every pass, and forgets the pushes of its joints. A motor that asks for more than 1,000 rad/s brings its wheel there and keeps it there, so the axle holds nothing. A high speed with a most that it pushes is how a game writes a throttle. Four wheels on `JointKind::D6` motors for ten seconds, sizes as radii (M):

| | As built | With the change | Backend |
|---|---|---|---|
| 30 cm wheels in the air, asked for 1,050 rad/s: off the axle | **157 m** | 2.7 mm | 41 mm |
| The same, asked for 10,000 | **158 m** | 2.7 mm | 41 mm |
| 2 cm wheels on the ground, asked for 3,000: off the axle | **29 mm** | 0.08 mm | 1 mm |
| The speed of that car | 2.2 m/s | 20.0 | 0.87 |

At the old 5,000 rad/s few would have met it. Two halves, and each alone is not enough (M):

- `src/solve/ties.rs`, `calm`: turning over the limit is scaled down to it, and only a straight speed over it, or what is no number, is put back.

   ```rust
   let (body, speed) = (&bodies[b], &mut speeds[b]);
   let (most, size) = (body.angular.length().max(WHIRL), speed.angular.length());
   if size > most {
       speed.angular *= most / size;
   }
   let is_calm =
       speed.linear.length() <= body.linear.length().max(FASTEST) && size.is_finite();
   if !is_calm {
       (speed.linear, speed.angular) = (body.linear, body.angular);
       is_wild = true;
   }
   ```

   Its doc gets: "One that only turns faster is slowed to the most that it may, for a motor or the ground brings a wheel there and its axle is to hold it."
- `src/world/step.rs`, where `Motor` is made: it asks for no more than a body may do, or it pushes for ever. `solve.rs` gets `pub(crate) use limit::{FASTEST, WHIRL};`.

   ```rust
   let most = if way < 3 { solve::FASTEST } else { solve::WHIRL };
   // ...
   speed: motor.target_vel.clamp(-most, most),
   ```
- `JointDrive`'s doc: on the step of `physics.backend: engine` a drive goes for at most 400 m/s and 1,000 rad/s.
- The test, at the end of `tests/limit.rs`. It fails without either half (M):

   ```rust
   /// A wheel that a motor or the ground would turn faster than it may stays on its axle, and the car goes on.
   #[test]
   fn a_wheel_at_the_limit_stays_on() {
       let jobs = JobSystem::new(0);
       let about = |axle: AxisMotion| [AxisMotion::Locked, AxisMotion::Locked, axle];
       // On the ground with wheels of 2 cm, and in the air with wheels of 30; `None` for no motor.
       for (radius, height, speed, motor) in [
           (0.02f32, 0.0f32, 30.0f32, None),
           (0.02, 0.0, 0.0, Some((3000.0f32, 0.02f32))),
           (0.3, 50.0, 0.0, Some((1050.0, 5e4))),
           (0.3, 50.0, 0.0, Some((1e4, 5e4))),
           (0.3, 50.0, 0.0, Some((1e5, 1e9))),
       ] {
           let mut w = world(if height > 0.0 { 0.0 } else { 9.81 }, None);
           let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -1.0, 0.0))).unwrap();
           let slab = ShapeRef::cuboid(vec3(400.0, 1.0, 400.0));
           w.attach_collider(floor, &ColliderDesc::new(slab)).unwrap();
           let place = |v: Vec3| wp(v.x.into(), (height + v.y).into(), v.z.into());
           let (way, half) = (Vec3::X * speed, vec3(5.0, 0.5, 2.0) * radius);
           let at = place(Vec3::Y * (1.5 * radius));
           let car = thrown(&mut w, at, ShapeRef::cuboid(half), way, Vec3::ZERO);
           let mut wheels = Vec::new();
           for (x, z) in [(4.0, 3.0), (4.0, -3.0), (-4.0, 3.0), (-4.0, -3.0)] {
               let axle = vec3(x, -0.5, z) * radius;
               let at = place(axle + Vec3::Y * (1.5 * radius));
               let wheel = ShapeRef::sphere(radius);
               let wheel = thrown(&mut w, at, wheel, way, Vec3::Z * (-speed / radius));
               let drive = motor.map(|(turn, most)| JointDrive {
                   angular_velocity: Vec3::Z * -turn,
                   angular: [AxisDrive {
                       stiffness: 0.0,
                       damping: most * 50.0,
                       max_force: Some(most),
                   }; 3],
                   ..JointDrive::default()
               });
               let kind = JointKind::D6(Box::new(D6Desc {
                   linear: [AxisMotion::Locked; 3],
                   angular: about(AxisMotion::Free),
                   drive,
               }));
               w.create_joint(&JointDesc {
                   frame_a: Transform {
                       translation: axle,
                       ..Transform::IDENTITY
                   },
                   ..JointDesc::new(car, Some(wheel), kind)
               })
               .unwrap();
               wheels.push((wheel, axle));
           }
           let (mut off, mut most) = (0.0f32, 0.0f32);
           for _ in 0..600 {
               w.step(&jobs, DT);
               let (at, turn) = w.body_pose(car).unwrap();
               for (wheel, axle) in &wheels {
                   let axle = at.offset(turn.rotate(*axle));
                   off = off.max(w.body_pose(*wheel).unwrap().0.relative_to(axle).length());
                   most = most.max(fastest(&w, &[*wheel]));
               }
           }
           let goes = w.body_velocity(car).unwrap().0.length();
           println!(
               "{radius} m, {motor:?}: {} mm off, {most} of the limit, {goes} m/s",
               off * 1e3
           );
           assert!(most > 0.95 && most <= 1.001, "{most} of the limit");
           assert!(off < 0.02 * radius, "{off} m off its axle");
           assert!(height > 0.0 || goes > 19.0, "{goes} m/s");
       }
   }
   ```

With both, all 66 test programs of `euc_physics` and `euc_vehicles` pass in release on the in-house step, the golden hashes among them (M). After that only the test for what is no number was put as it stands above, and the eight programs with joints, limits, determinism and what sweeps leave were run again (M). The debug run is the gate's.

### 2. The gate tests the backend whatever the caller's environment says

`xtask ci` hands its environment on. With `EUC_PHYSICS_STEP=in-house` left set in a shell, as anyone who works on this step has it, the step `test` runs on the in-house step too, and nothing tests the default (R). In `ci`, beside `command.current_dir(&root)`, for every step:

```rust
// Which physics step is tested is the pipeline's to say.
command.env_remove(physics_step::STEP.0);
command.env_remove("EUC_PHYSICS_DETECTION");
```

`STEP` becomes `pub`. `test-physics-step` sets the variable itself, after that.

### 3. Whose approval the gate has

The route ruling asked for the step, and this one approves it as written. The line in `engine/ci/pre-merge.ron` becomes `// Approved: reviews/phys11c-ruling.md, Decision Maker (delegated, 2026-12-26)`.

### 4. Texts

- **"Lets nothing fast through"**, in the setting's help and `docs/guide/bodies.md`: "hardly anything fast". The module spec has 3 of 61,440 behind a sheet, and more in narrow wedges and before fast walls.
- **"On four cores or more"** in the help: "on four cores". Nobody measured more.
- **`docs/guide/bodies.md`, "Give it cores with `physics.sim_workers`"** is wrong for most games. Say: "It runs on the app's job pool (`PhysicsPlugin::install_in`). `physics.sim_workers` gives the number of threads only in a world with no app whose game supplies no pool." The example uses `install_in(&app, &mut world)?`. The help of `physics.sim_workers` names the in-house step beside the sweeps and raycasts.
- **The same page, "bit for bit after a rollback"**: add "if the bodies left out of it do what they did".
- **The same page and the module spec, "put right by a few centimetres"**: "in a drive that we tried, by up to 2 cm; heaps and ragdolls would differ by more".
- **The same page, "Fast bodies"**, and **Limits** in the build spec: a ball or wheel of radius r rolls no faster than 1,000 r m/s: 20 m/s for 2 cm, 5 for 5 mm. What is thrown faster slides and brakes down to that. A motor asks for no more than 1,000 rad/s.
- **Limits** in the build spec, one more: a slider whose load passes 400 m/s, as on a carrier that is fast already, leaves its line, by up to 0.9 m in a second (M). The guard for straight speeds is as it was.
- **Module spec, "A rollback of 64 bodies that touch takes 0.09 ms"**: that is taking and restoring them, not stepping them again. Say so.
- **Out of date:**
  - module spec, PHYS-10b: "Only tests turn it on, with an internal switch on top of in-house detection" becomes "`physics.backend: engine` turns it on (PHYS-11c)";
  - module spec, first **Done**: "the backend this build always uses; `engine` comes in phase 4";
  - module spec, PHYS-70: "off by default" goes, as it did in its neighbours;
  - build spec, the state at its top: "`rapier`, the only backend built. Settings: 24 keys, 20 live" (22 are live), and D6 joints and the contact cache in body-state snapshots under **Missing**;
  - build spec, PHYS-10c: "past 500 m/s ... Since PHYS-11c this step holds every body to 400 too" becomes one sentence with 400, and "PHYS-11 chooses one limit" goes. Where `Ties::calm` is described there, give the new numbers and what change 1 does;
  - `progress.md`, the line of P4 (v2): "`physics.backend = engine` is not implemented; rapier is always used".
- The **Reviewed** line with this file, and the wheel's test under **Tests**.

## Why the limit of turning stays

- The step has 360 substeps a second. At 1,000 rad/s a body turns by 159 degrees in one, and at 1,131 by half a turn, after which the way that it turns can no longer be told from where it was and is. A higher limit would need more substeps.
- What it does to a small ball is mild (M). One of 2 cm thrown at 30 m/s slides, is braked by friction as any that slips, and rolls on at 20.0 m/s, straight and within 0.03 mm of the floor. At 19 it keeps its speed. One of 5 mm keeps 4 m/s and comes down from 10 to 5.
- On the backend the 2 cm ball rolls no faster than 0.9 m/s, so no game loses by it.
- So `round_bodies_roll` asks for the right thing. Its four speeds stay for the two larger sizes, and of the smallest only the one of 30 m/s is lowered.

## The rest of what was looked at

- *Loose bodies.* The cap is before the move in each substep and once more as the tick ends, in whole islands and in parts, which share the code (R). 10^18 m/s goes on at 400 the same way. From about 10^19 the square is no number any more and the body stops, as on the backend (M). Not worth a line of code.
- *Bodies on joints that begin too fast.* One share for all that hang together, least first, passed on until nothing changes: it ends, for shares only go down (R). A chain of eight that falls into the limit under gravity has its joints 3.7 mm apart at the most and its limits 0.006 rad over (M).
- *Going back.* 30 bodies at the limits, ten pairs of them on joints, taken to bytes, restored and stepped again: the same bits 20 times of 20 (M).
- *`MPSN` version 3* (R). The number and the length come before what the step keeps and are checked before it is read. The test by hand has every field, both with regions and without, each cut, other numbers and wrong lengths. `layout` has the step's own substeps, and tells the two steps and a grid apart as before, so no snapshot goes from one step to the other. A change in what a field means, with the same bytes, is caught by no test: the comment on `NUMBER` is what there is.
- *The setting* (R). It turns both switches together, both ways, and the environment variable of the tests still wins over `rapier`. It is read as the world is made, and is marked `restart`. A game that builds its `PhysicsWorldDesc` by hand is not reached, as with every other setting.
- *The gate.* With a change that reaches none of its crates it runs nothing and says so (M). `--affected` hands on what depends on the change too, so `euc_vehicles` brings `euc_gameplay_net` along (R). `detection` fails if the variable is not heeded. Twenty-five minutes (E) for each change that reaches physics is much, and is right while games may choose either step. 120 minutes as its limit is enough with `--test-jobs 4`. If it is run one program at a time and comes near, raise the limit and leave no suite out.
- *Two steps in one game.* The test says what happens and asks for at least one correction, so it turns red when NETC-59 is done, as it should.

## Follow-ups, not blocking

- PHYS-74: the backend throws wheels too, with a motor of boundless push on a car that turns: 15 m off, at 67,000 rad/s (M). So this is no reason against the switch.
- PHYS-72 may change what the step keeps. `NUMBER` goes to 2 then, and the layout by hand is written anew.

## Not run

`xtask ci`, clippy, rustdoc, debug builds, `test-physics-step` in full, `prediction` and `vehicle` with change 1, the backend's suites, the benches, ARM and WebAssembly. Their results are the evidence's, which is from before change 1. The experiments were in a copy outside the repository that is gone. Its builds went to the repository's target directory and were taken out again, so the next build there makes some crates anew.
