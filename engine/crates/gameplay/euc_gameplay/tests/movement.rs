//! Movement on the standard greybox, driven by scripted input through the full ECS pipeline.

use euc_gameplay::harness::{wp, Course, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_math::{Vec3, WorldPos};

fn on(lane: impl Fn(&Course) -> WorldPos) -> (TraversalHarness, Course) {
    on_with(MovementParams::default(), lane)
}

fn on_with(
    params: MovementParams,
    lane: impl Fn(&Course) -> WorldPos,
) -> (TraversalHarness, Course) {
    let (mut h, course) = TraversalHarness::on_course(0, params, lane).unwrap();
    settle(&mut h);
    (h, course)
}

fn settle(h: &mut TraversalHarness) {
    for _ in 0..5 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    assert!(h.movement().unwrap().grounded, "pawn did not settle");
}

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

fn idle() -> MoveIntent {
    MoveIntent::idle_at(FACE_PLUS_X)
}

/// Steps with `intent` until `done` holds or `limit` ticks pass. Returns the ticks taken.
fn until(
    h: &mut TraversalHarness,
    intent: MoveIntent,
    limit: u32,
    done: impl Fn(&TraversalHarness) -> bool,
) -> u32 {
    for n in 1..=limit {
        h.step(intent);
        if done(h) {
            return n;
        }
    }
    panic!(
        "condition not met in {limit} ticks; at {:?}, {:?}",
        h.position(),
        h.movement().map(|m| m.mode)
    );
}

fn mode(h: &TraversalHarness) -> MovementMode {
    h.movement().unwrap().mode
}

fn x(h: &TraversalHarness) -> f64 {
    h.position().0.x
}

fn y(h: &TraversalHarness) -> f64 {
    h.position().0.y
}

#[test]
fn walk_reaches_its_position_on_flat_ground() {
    let (mut h, _) = on(|c| c.vault);
    let start = h.position();
    let trace = h.run(&harness::Script::new().hold(60, fwd()));
    let end = h.position();
    // Four ticks to reach 4 m/s, then a second of walking.
    assert!((3.8..4.0).contains(&(end.0.x - start.0.x)), "{end:?}");
    assert!((end.0.z - start.0.z).abs() < 1e-4);
    assert!(end.0.y.abs() < 0.03);
    assert_eq!(mode(&h), MovementMode::Walking);
    assert!(trace.samples.iter().all(|s| s.grounded));
    let v = h.movement().unwrap().velocity;
    assert!((v.x - 4.0).abs() < 1e-4, "{v:?}");
}

#[test]
fn stop_means_stop() {
    let (mut h, _) = on(|c| c.vault);
    h.run(&harness::Script::new().hold(60, fwd().with_sprint()));
    let moving = h.position();
    // Stop time is 0.08 s: five ticks to zero, then not a millimetre more.
    let stopped_in = until(&mut h, idle(), 10, |h| {
        h.movement().unwrap().velocity.length() == 0.0
    });
    assert!(stopped_in <= 6, "took {stopped_in} ticks");
    let rest = h.position();
    assert!(
        rest.0.x - moving.0.x < 0.3,
        "slid {}",
        rest.0.x - moving.0.x
    );
    for _ in 0..60 {
        h.step(idle());
    }
    let later = h.position();
    assert!((later.0.x - rest.0.x).abs() < 1e-6);
    assert!((later.0.z - rest.0.z).abs() < 1e-6);
    assert!((later.0.y - rest.0.y).abs() < 1e-4);
}

#[test]
fn input_wins_when_reversing() {
    let (mut h, _) = on(|c| c.vault);
    h.run(&harness::Script::new().hold(40, fwd().with_sprint()));
    let back = fwd().back();
    // Braking at twice sprint speed per 0.15 s, then accelerating at sprint speed per 0.1 s.
    for _ in 0..11 {
        h.step(back.with_sprint());
    }
    let v = h.movement().unwrap().velocity;
    assert!((v.x + 6.5).abs() < 1e-3, "{v:?}");
}

#[test]
fn sprint_and_crouch_speeds_come_from_params() {
    let params = MovementParams {
        sprint_speed: 8.0,
        crouch_speed: 1.5,
        ..MovementParams::default()
    };
    let (mut h, _) = on_with(params, |_| wp(-15.0, 0.0, 0.0));
    h.run(&harness::Script::new().hold(30, fwd().with_sprint()));
    assert_eq!(mode(&h), MovementMode::Sprinting);
    assert!((h.movement().unwrap().velocity.x - 8.0).abs() < 1e-4);
    h.run(&harness::Script::new().hold(10, idle()));
    h.run(&harness::Script::new().hold(30, fwd().with_crouch()));
    assert_eq!(mode(&h), MovementMode::Crouching);
    assert!((h.movement().unwrap().velocity.x - 1.5).abs() < 1e-4);
}

#[test]
fn jump_reaches_the_jump_height_and_lands() {
    let (mut h, _) = on(|c| c.vault);
    let floor = y(&h);
    let trace = h.run(
        &harness::Script::new()
            .hold(1, idle().with_jump())
            .hold(90, idle()),
    );
    let apex = trace.max_y() - floor;
    assert!((apex - 1.1).abs() < 0.01, "apex {apex}");
    assert_eq!(mode(&h), MovementMode::Walking);
    assert!((y(&h) - floor).abs() < 0.03);
    // Up and down in about 2 * sqrt(2h/g) = 0.95 s.
    let landed = trace
        .samples
        .iter()
        .skip(1)
        .position(|s| s.grounded)
        .unwrap();
    assert!((54..=60).contains(&landed), "landed after {landed} ticks");
}

#[test]
fn coyote_time_allows_a_late_jump() {
    let (mut h, _) = on(|c| wp(7.0, 0.0, c.gap.0.z));
    until(&mut h, fwd(), 120, |h| mode(h) == MovementMode::Falling);
    h.step(fwd());
    h.step(fwd().with_jump());
    assert!(
        h.movement().unwrap().velocity.y > 4.0,
        "coyote jump refused"
    );
}

#[test]
fn no_jump_after_coyote_time() {
    let (mut h, _) = on(|c| wp(7.0, 0.0, c.gap.0.z));
    until(&mut h, fwd(), 120, |h| mode(h) == MovementMode::Falling);
    for _ in 0..12 {
        h.step(fwd());
    }
    h.step(fwd().with_jump());
    assert!(h.movement().unwrap().velocity.y < 0.0);
}

#[test]
fn jump_buffer_jumps_on_landing() {
    let (mut h, _) = on(|c| c.vault);
    let floor = y(&h);
    h.step(idle().with_jump());
    // Falling and close to the floor: press jump a few ticks early.
    until(&mut h, idle(), 120, |h| {
        let m = h.movement().unwrap();
        m.velocity.y < 0.0 && y(h) - floor < 0.25
    });
    h.step(idle().with_jump());
    let rejump = until(&mut h, idle().with_jump(), 10, |h| {
        h.movement().unwrap().velocity.y > 4.0
    });
    assert!(rejump <= 8);
}

#[test]
fn sprint_jump_clears_the_gap() {
    let (mut h, _) = on(|c| c.gap);
    let run = fwd().with_sprint();
    until(&mut h, run, 300, |h| x(h) >= 9.0);
    h.step(run.with_jump());
    until(&mut h, run, 120, |h| h.movement().unwrap().grounded);
    assert!(x(&h) > 12.3, "landed at {:?}", h.position());
    assert!(y(&h).abs() < 0.03);
}

#[test]
fn falling_below_the_kill_height_respawns_at_the_checkpoint() {
    let (mut h, course) = on(|c| c.gap);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Falling);
    let point = *h.world.get::<RespawnPoint>(h.pawn).unwrap();
    assert_eq!(point.checkpoint, Some(course.checkpoint_id));
    until(&mut h, idle(), 300, |h| {
        h.position().distance(course.checkpoint_respawn) < 1e-6
    });
    let m = h.movement().unwrap();
    assert_eq!(m.velocity, Vec3::ZERO);
    // It stands again where it respawned.
    for _ in 0..5 {
        h.step(idle());
    }
    assert!(h.movement().unwrap().grounded);
    assert!(h.position().distance(course.checkpoint_respawn) < 0.03);
}

#[test]
fn respawn_on_request() {
    let (mut h, course) = on(|c| c.vault);
    h.run(&harness::Script::new().hold(30, fwd()));
    h.world.insert(h.pawn, RespawnRequest).unwrap();
    h.step(idle());
    assert!(h.position().distance(course.vault) < 1e-6);
    assert!(h.world.get::<RespawnRequest>(h.pawn).is_none());
}

#[test]
fn vault_goes_over_the_low_box() {
    let (mut h, _) = on(|c| c.vault);
    until(&mut h, fwd(), 200, |h| x(h) >= 8.9);
    h.step(fwd().with_jump());
    assert_eq!(mode(&h), MovementMode::Mantling);
    assert!(h.movement().unwrap().mantle.unwrap().vault);
    let trace = h.run(&harness::Script::new().hold(60, fwd()));
    assert!(trace.max_y() > 0.9 + 0.1, "max height {}", trace.max_y());
    assert!(x(&h) > 10.3 + 0.35, "ended at {:?}", h.position());
    assert!(y(&h).abs() < 0.03);
    assert!(h.movement().unwrap().grounded);
}

#[test]
fn plain_jump_far_from_the_box_does_not_vault() {
    let (mut h, _) = on(|c| c.vault);
    h.step(fwd().with_jump());
    assert_eq!(mode(&h), MovementMode::Falling);
}

#[test]
fn climb_moves_at_climb_speed() {
    let (mut h, _) = on(|c| c.tall_wall);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Climbing);
    let start = h.position();
    let trace = h.run(&harness::Script::new().hold(120, fwd()));
    let end = h.position();
    // 1.5 m/s for 2 s.
    assert!(
        ((end.0.y - start.0.y) - 3.0).abs() < 1e-3,
        "{start:?} -> {end:?}"
    );
    assert!((end.0.x - start.0.x).abs() < 1e-3);
    assert!(trace
        .samples
        .iter()
        .all(|s| s.mode == MovementMode::Climbing));
    for s in trace.samples.windows(2) {
        let dy = s[1].position.0.y - s[0].position.0.y;
        assert!((dy - 1.5 / 60.0).abs() < 1e-4, "dy {dy}");
    }
}

#[test]
fn empty_stamina_hangs_rather_than_falls() {
    let params = MovementParams {
        stamina_max: 2.0,
        ..MovementParams::default()
    };
    let (mut h, _) = on_with(params, |c| c.tall_wall);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Climbing);
    let start = y(&h);
    let ticks = until(&mut h, fwd(), 200, |h| h.movement().unwrap().hanging);
    // Two seconds of stamina at one per second.
    assert!((119..=122).contains(&ticks), "hung after {ticks} ticks");
    let hang_y = y(&h);
    assert!(
        (hang_y - start - 3.0).abs() < 0.05,
        "climbed {}",
        hang_y - start
    );
    // Still pushing up: no climbing, no falling.
    let trace = h.run(&harness::Script::new().hold(180, fwd()));
    for s in &trace.samples {
        assert_eq!(s.mode, MovementMode::Climbing);
        assert!(s.hanging);
        assert!((s.position.0.y - hang_y).abs() < 1e-6);
    }
    // Letting go of the stick does not drop the pawn either.
    let trace = h.run(&harness::Script::new().hold(30, idle()));
    assert!(trace
        .samples
        .iter()
        .all(|s| s.mode == MovementMode::Climbing));
}

#[test]
fn hanging_rests_then_climbs_again() {
    let params = MovementParams {
        stamina_max: 1.0,
        stamina_resume: 0.5,
        ..MovementParams::default()
    };
    let (mut h, _) = on_with(params, |c| c.tall_wall);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Climbing);
    until(&mut h, fwd(), 100, |h| h.movement().unwrap().hanging);
    // 0.5 stamina at 0.5 per second.
    let rest = until(&mut h, fwd(), 100, |h| !h.movement().unwrap().hanging);
    assert!((59..=62).contains(&rest), "rested {rest} ticks");
    let before = y(&h);
    h.run(&harness::Script::new().hold(10, fwd()));
    assert!(y(&h) > before + 0.2);
}

#[test]
fn climb_over_the_top_edge() {
    let (mut h, course) = on(|c| c.short_wall);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Climbing);
    until(&mut h, fwd(), 200, |h| mode(h) == MovementMode::Mantling);
    until(&mut h, fwd(), 120, |h| h.movement().unwrap().grounded);
    let p = h.position();
    assert!((p.0.y - course.short_wall_top).abs() < 0.03, "{p:?}");
    assert!((10.0..11.0).contains(&p.0.x), "{p:?}");
}

#[test]
fn ladder_up_and_off_the_top() {
    let (mut h, course) = on(|c| c.ladder);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Ladder);
    // Snapped onto the ladder line in front of the rungs.
    h.run(&harness::Script::new().hold(12, MoveIntent::idle_at(FACE_PLUS_X)));
    let grip = h.movement().unwrap().ladder.unwrap();
    assert!((x(&h) - grip.anchor_x).abs() < 1e-3, "x {}", x(&h));
    let start = y(&h);
    h.run(&harness::Script::new().hold(30, fwd()));
    assert!(((y(&h) - start) - 1.0).abs() < 1e-3, "ladder speed");
    until(&mut h, fwd(), 120, |h| mode(h) == MovementMode::Mantling);
    until(&mut h, fwd(), 120, |h| h.movement().unwrap().grounded);
    let p = h.position();
    assert!((p.0.y - course.platform_top).abs() < 0.03, "{p:?}");
    assert!(p.0.x > 11.3, "{p:?}");
}

#[test]
fn ladder_stamina_hangs_without_falling_then_climbs_on() {
    let params = MovementParams {
        ladder_drain_moving: 10.0,
        hang_regen: 4.0,
        stamina_resume: 2.0,
        ..MovementParams::default()
    };
    let (mut h, course) = on_with(params, |c| c.ladder);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Ladder);
    // A full bar of 10 lasts one second of climbing at 2 m/s.
    until(&mut h, fwd(), 90, |h| h.movement().unwrap().hanging);
    let hang_y = y(&h);
    assert!((1.8..2.2).contains(&hang_y), "hung at {hang_y}");
    // Holding up while hanging goes nowhere and never lets go.
    let trace = h.run(&harness::Script::new().hold(25, fwd()));
    assert!(trace
        .samples
        .iter()
        .all(|s| s.mode == MovementMode::Ladder && (s.position.0.y - hang_y).abs() < 1e-6));
    // Half a second at 4 per second gives back the 2 needed to climb on.
    until(&mut h, fwd(), 60, |h| !h.movement().unwrap().hanging);
    until(&mut h, fwd(), 120, |h| mode(h) == MovementMode::Mantling);
    until(&mut h, fwd(), 120, |h| h.movement().unwrap().grounded);
    assert!((y(&h) - course.platform_top).abs() < 0.03);
}

#[test]
fn external_mode_leaves_the_pawn_to_its_owner() {
    let (mut h, _) = on(|c| c.vault);
    let lifted = h.position().offset(Vec3::new(0.0, 5.0, 0.0));
    h.world
        .insert(
            h.pawn,
            euc_physics::WorldTransform {
                position: lifted,
                rotation: euc_math::Quat::IDENTITY,
            },
        )
        .unwrap();
    h.world.get_mut::<CharacterMovement>(h.pawn).unwrap().mode = MovementMode::External;
    let trace = h.run(&harness::Script::new().hold(30, fwd().with_jump()));
    for s in &trace.samples {
        assert_eq!(s.mode, MovementMode::External);
        assert!(s.position.relative_to(lifted).length() < 1e-5, "{s:?}");
    }
    // Handing the pawn back as falling drops it to the floor.
    h.world.get_mut::<CharacterMovement>(h.pawn).unwrap().mode = MovementMode::Falling;
    until(&mut h, idle(), 120, |h| h.movement().unwrap().grounded);
    assert!(y(&h).abs() < 0.03);
}

#[test]
fn ladder_down_to_the_bottom() {
    let (mut h, _) = on(|c| c.ladder);
    until(&mut h, fwd(), 300, |h| mode(h) == MovementMode::Ladder);
    h.run(&harness::Script::new().hold(40, fwd()));
    assert!(y(&h) > 1.0);
    until(&mut h, fwd().back(), 120, |h| {
        mode(h) == MovementMode::Walking
    });
    assert!(y(&h).abs() < 0.03);
}

#[test]
fn sprint_then_crouch_slides() {
    let (mut h, _) = on(|_| wp(-15.0, 0.0, 0.0));
    h.run(&harness::Script::new().hold(40, fwd().with_sprint()));
    let x0 = x(&h);
    h.step(fwd().with_sprint().with_crouch());
    assert_eq!(mode(&h), MovementMode::Sliding);
    let m = h.movement().unwrap();
    assert!(m.crouched);
    assert!(m.velocity.length() > 6.5, "boost {:?}", m.velocity);
    let collider = h.world.get::<euc_physics::Collider>(h.pawn).unwrap();
    assert_eq!(*collider, pawn_capsule(&MovementParams::default(), true));
    let held = fwd().with_crouch();
    let ticks = until(&mut h, held, 90, |h| mode(h) != MovementMode::Sliding);
    // Slides end by the max slide time.
    assert!((59..=63).contains(&ticks), "slid {ticks} ticks");
    assert_eq!(mode(&h), MovementMode::Crouching);
    assert!(x(&h) - x0 > 4.5, "slid {} m", x(&h) - x0);
}

#[test]
fn root_motion_adds_its_displacement() {
    let (mut h, _) = on(|c| c.vault);
    let start = h.position();
    h.world
        .insert(
            h.pawn,
            RootMotion {
                displacement: Vec3::new(0.0, 0.0, 0.25),
                ..RootMotion::default()
            },
        )
        .unwrap();
    h.step(idle());
    assert!((h.position().0.z - start.0.z - 0.25).abs() < 1e-4);
    assert_eq!(
        h.world.get::<RootMotion>(h.pawn).unwrap().displacement,
        Vec3::ZERO
    );
}

#[test]
fn root_motion_yaw_turns_capsule() {
    let (mut h, _) = on(|c| c.vault);
    h.step(idle());
    let yaw0 = h.movement().unwrap().facing_yaw;
    let start = h.position();
    // Animation hands back a quarter turn left; gameplay.root_motion carries it to movement.
    h.world
        .insert(
            h.pawn,
            euc_animation::RootMotionDelta {
                translation_m: [0.0; 3],
                yaw_rad: 0.4,
            },
        )
        .unwrap();
    h.step(idle());
    let m = h.movement().unwrap().clone();
    let turned = (m.facing_yaw - yaw0 - 0.4).abs();
    assert!(turned < 1e-5, "facing {} from {yaw0}", m.facing_yaw);
    let rotation = h
        .world
        .get::<euc_physics::WorldTransform>(h.pawn)
        .unwrap()
        .rotation;
    let want = euc_math::Quat::from_axis_angle(Vec3::UP, m.facing_yaw);
    let gap = (rotation.rotate(Vec3::FORWARD) - want.rotate(Vec3::FORWARD)).length();
    assert!(gap < 1e-5, "the capsule turns with it");
    assert!(
        (h.position().0.x - start.0.x).abs() < 1e-4,
        "a turn does not move it"
    );
    assert_eq!(
        *h.world.get::<RootMotion>(h.pawn).unwrap(),
        RootMotion::default()
    );
    // The next tick carries no turn.
    h.step(idle());
    assert!((h.movement().unwrap().facing_yaw - m.facing_yaw).abs() < 1e-6);
}

#[test]
fn unpossessed_pawn_stops() {
    let (mut h, _) = on(|c| c.vault);
    h.run(&harness::Script::new().hold(30, fwd()));
    let controller = h.controller;
    assert_eq!(unpossess(&mut h.world, controller).unwrap(), Some(h.pawn));
    h.run(&harness::Script::new().hold(10, fwd()));
    assert_eq!(h.movement().unwrap().velocity, Vec3::ZERO);
    possess(&mut h.world, controller, h.pawn).unwrap();
    h.run(&harness::Script::new().hold(10, fwd()));
    assert!(h.movement().unwrap().velocity.x > 3.9);
    let stranger = h.world.spawn();
    assert_eq!(
        possess(&mut h.world, controller, stranger),
        Err(GameplayError::NotAPawn(stranger))
    );
}

/// A floor at y = 0 and a kinematic platform the test moves by hand, centred at `centre` with
/// half extents `half`, and a wall block if `wall` is set. The pawn starts on the platform's
/// top at `pawn` (x and z) and settles there.
fn platform_course(
    centre: WorldPos,
    half: Vec3,
    pawn: (f64, f64),
    wall: Option<(WorldPos, WorldPos)>,
) -> (TraversalHarness, euc_ecs::Entity) {
    let mut greybox =
        harness::GreyboxBuilder::new().block(wp(-40.0, -1.0, -40.0), wp(40.0, 0.0, 40.0), 0);
    if let Some((min, max)) = wall {
        greybox = greybox.block(min, max, 0);
    }
    let top = centre.0.y + f64::from(half.y);
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        &greybox,
        RespawnRules::default(),
        wp(pawn.0, top + 0.03, pawn.1),
        FACE_PLUS_X,
    )
    .unwrap();
    let platform = h.world.spawn();
    for result in [
        h.world
            .insert(platform, euc_physics::WorldTransform::at(centre)),
        h.world.insert(
            platform,
            euc_physics::Collider::new(euc_physics::ShapeRef::cuboid(half)),
        ),
        h.world
            .insert(platform, euc_physics::RigidBody::kinematic()),
    ] {
        result.unwrap();
    }
    until(&mut h, idle(), 60, |h| h.movement().unwrap().grounded);
    for _ in 0..3 {
        h.step(idle());
    }
    (h, platform)
}

fn body_of(h: &TraversalHarness, entity: euc_ecs::Entity) -> Option<euc_physics::BodyHandle> {
    h.world
        .resource::<euc_physics::PhysicsWorld>()
        .unwrap()
        .body_of(entity)
}

/// Where the platform moves in the next physics step.
fn place(h: &mut TraversalHarness, platform: euc_ecs::Entity, at: WorldPos, yaw: f32) {
    h.world
        .insert(
            platform,
            euc_physics::WorldTransform {
                position: at,
                rotation: euc_math::Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .unwrap();
}

#[test]
fn a_grounded_pawn_rides_the_kinematic_body_under_it() {
    let centre = wp(0.0, 1.0, 0.0);
    let (mut h, platform) = platform_course(centre, Vec3::new(2.0, 0.25, 2.0), (1.0, 0.0), None);
    assert_eq!(h.movement().unwrap().ground_body, body_of(&h, platform));
    let start = h.position();

    // Along +X at 3 m/s for a second, then up 1 m and down again. The pawn rides a tick
    // behind the platform and is level with it once it stops.
    let mut at = centre;
    let mut legs = Vec::new();
    legs.extend([Vec3::new(0.05, 0.0, 0.0); 60]);
    legs.extend([Vec3::new(0.0, 0.05, 0.0); 20]);
    legs.extend([Vec3::new(0.0, -0.08, 0.0); 12]);
    legs.extend([Vec3::new(0.0, -0.01, 0.0); 4]);
    for leg in legs {
        at = at.offset(leg);
        place(&mut h, platform, at, 0.0);
        let s = h.step(idle());
        assert!(s.grounded && s.mode == MovementMode::Walking, "{s:?}");
    }
    h.step(idle());
    let carried = h.position().relative_to(start);
    let moved = at.relative_to(centre);
    assert!(
        (carried - moved).length() < 2e-3,
        "{carried:?} vs {moved:?}"
    );
    assert!(moved.y.abs() < 1e-5 && (moved.x - 3.0).abs() < 1e-5);

    // A quarter turn about +Y over half a second swings the pawn, 1 m out along +X, round to
    // -Z and turns its facing with it.
    let before = h.position().relative_to(at);
    let facing = h.movement().unwrap().facing_yaw;
    for tick in 1..=30 {
        let yaw = std::f32::consts::FRAC_PI_2 * tick as f32 / 30.0;
        place(&mut h, platform, at, yaw);
        let s = h.step(idle());
        assert!(s.grounded, "{s:?}");
    }
    h.step(idle());
    let after = h.position().relative_to(at);
    assert!(
        (before.x - 1.0).abs() < 2e-3 && before.z.abs() < 2e-3,
        "{before:?}"
    );
    assert!(
        after.x.abs() < 2e-3 && (after.z + 1.0).abs() < 2e-3,
        "{after:?}"
    );
    assert!((after.y - before.y).abs() < 2e-3);
    let turned = h.movement().unwrap().facing_yaw - facing;
    assert!(
        (turned - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
        "{turned}"
    );

    // Off the platform nothing carries it: a still pawn on the floor stays put.
    let (mut h, platform) = platform_course(centre, Vec3::new(2.0, 0.25, 2.0), (6.0, 0.0), None);
    let floor = h.position();
    assert!(
        floor.0.y.abs() < 0.03,
        "the pawn starts on the floor beside it"
    );
    assert_ne!(h.movement().unwrap().ground_body, body_of(&h, platform));
    for tick in 1..=30 {
        place(
            &mut h,
            platform,
            centre.offset(Vec3::new(0.0, 0.0, 0.05 * tick as f32)),
            0.0,
        );
        h.step(idle());
    }
    assert!(h.position().relative_to(floor).length() < 1e-4);
}

#[test]
fn a_wall_stops_a_riding_pawn_and_the_platform_slides_on_under_it() {
    let centre = wp(0.0, 1.0, 0.0);
    // A wall across the platform's path from x = 3. The platform is kinematic and passes it.
    let wall = (wp(3.0, 0.0, -5.0), wp(3.5, 4.0, 5.0));
    let (mut h, platform) =
        platform_course(centre, Vec3::new(4.0, 0.25, 2.0), (0.0, 0.0), Some(wall));
    let radius = f64::from(MovementParams::default().radius);
    for tick in 1..=60 {
        place(
            &mut h,
            platform,
            centre.offset(Vec3::new(0.05 * tick as f32, 0.0, 0.0)),
            0.0,
        );
        let s = h.step(idle());
        assert!(s.grounded, "{s:?}");
        assert!(s.position.0.x <= 3.0 - radius, "{s:?}");
    }
    // Held against the wall, a skin away, while the platform moved 3 m.
    assert!(x(&h) > 3.0 - radius - 0.05, "{:?}", h.position());
}

#[test]
fn a_jump_from_a_moving_platform_keeps_its_velocity_and_lands_back_on_it() {
    let centre = wp(-10.0, 1.0, 0.0);
    let (mut h, platform) = platform_course(centre, Vec3::new(20.0, 0.25, 2.0), (-20.0, 0.0), None);
    let body = body_of(&h, platform);
    assert_eq!(h.movement().unwrap().ground_body, body);
    // The platform runs along +X at 3 m/s throughout.
    let mut at = centre;
    let mut step = |h: &mut TraversalHarness, intent: MoveIntent| {
        at = at.offset(Vec3::new(0.05, 0.0, 0.0));
        place(h, platform, at, 0.0);
        h.step(intent)
    };
    for _ in 0..30 {
        step(&mut h, fwd());
    }
    let walking = h.movement().unwrap().velocity;
    assert!(
        (walking.x - 4.0).abs() < 1e-3,
        "relative to the platform: {walking:?}"
    );
    let jumped = step(&mut h, fwd().with_jump());
    assert_eq!(jumped.mode, MovementMode::Falling);
    assert!((jumped.velocity.x - 7.0).abs() < 1e-3, "{jumped:?}");
    let mut landed = None;
    for _ in 0..120 {
        let s = step(&mut h, fwd());
        if s.grounded {
            landed = Some(s);
            break;
        }
        assert!((s.velocity.x - 7.0).abs() < 1e-3, "{s:?}");
    }
    let landed = landed.expect("the pawn lands");
    assert!((landed.velocity.x - 4.0).abs() < 1e-3, "{landed:?}");
    assert!(
        landed.position.0.y > 1.2,
        "on the platform, not the floor: {landed:?}"
    );
    assert_eq!(h.movement().unwrap().ground_body, body);
}

/// A step across the pawn's way, from x = 1 on, at `height`, and how the pawn gets on with `intent` held for
/// `ticks`: the furthest it got, its last height, and the slowest it went after its first ten ticks.
fn over_a_step(height: f64, intent: MoveIntent, ticks: u32) -> (f64, f64, f32) {
    let greybox = harness::GreyboxBuilder::new()
        .block(wp(-40.0, -1.0, -40.0), wp(40.0, 0.0, 40.0), 0)
        .block(wp(1.0, 0.0, -10.0), wp(40.0, height, 10.0), 0);
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        &greybox,
        RespawnRules::default(),
        wp(-2.0, 0.03, 0.0),
        FACE_PLUS_X,
    )
    .unwrap();
    settle(&mut h);
    let mut slowest = f32::INFINITY;
    for tick in 0..ticks {
        h.step(intent);
        let m = h.movement().unwrap();
        assert!(m.grounded, "{height} m, tick {tick}: {m:?}");
        if tick >= 10 {
            slowest = slowest.min(m.velocity.x);
        }
    }
    (x(&h), y(&h), slowest)
}

/// PHYS-60: a pawn goes up a step of any height up to `step_height_m` at every speed it has, on the ground all the
/// way and without being stopped by an edge.
#[test]
fn a_pawn_climbs_steps_up_to_its_step_height_and_keeps_moving() {
    let crouched = MoveIntent {
        crouch: true,
        ..fwd()
    };
    let sprinting = MoveIntent {
        sprint: true,
        ..fwd()
    };
    for (intent, ticks) in [(crouched, 150), (fwd(), 90), (sprinting, 60)] {
        let (flat, _, pace) = over_a_step(0.0, intent, ticks);
        for height in [0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45] {
            let (far, up, slowest) = over_a_step(height, intent, ticks);
            assert!((up - height).abs() < 0.03, "{height} m: ended at {up} m");
            assert!(far > flat - 0.35, "{height} m: {far} m of {flat} m");
            assert!(
                slowest > pace * 0.35,
                "{height} m: {slowest} m/s of {pace} m/s"
            );
        }
    }
}

/// PHYS-37: a pawn's params say how it meets other pawns. A change reaches its capsule, so both sides know of it, and
/// `contact_clear` tells when two that were let through each other are apart again.
#[test]
fn pawns_meet_as_their_params_say() {
    let floor =
        harness::GreyboxBuilder::new().block(wp(-40.0, -1.0, -40.0), wp(40.0, 0.0, 40.0), 0);
    let start = |params: MovementParams| {
        let rules = RespawnRules::default();
        let mut h =
            TraversalHarness::new(0, params, &floor, rules, wp(-2.0, 0.03, 0.0), FACE_PLUS_X)
                .unwrap();
        // The other pawn never has a choice of its own: the first one's holds for both.
        let (_, other) = spawn_player(
            &mut h.world,
            PlayerId(1),
            ControllerKind::Bot,
            MovementParams::default(),
            wp(0.0, 0.03, 0.0),
            FACE_PLUS_X,
        )
        .unwrap();
        settle(&mut h);
        (h, other)
    };
    let with = |contact| MovementParams {
        contact_group: 3,
        contact_other: contact,
        ..MovementParams::default()
    };

    let (mut h, other) = start(with(0));
    for _ in 0..60 {
        h.step(fwd());
    }
    assert!(x(&h) < -0.7, "solid: {}", x(&h));
    assert!(contact_clear(&h.world, h.pawn));

    // Let through where it stands, by its params alone.
    h.world.insert(h.pawn, with(2)).unwrap();
    until(&mut h, fwd(), 30, |h| x(h) > -0.3);
    let capsule = h.world.get::<euc_physics::Collider>(h.pawn).unwrap();
    assert_eq!(capsule.contacts, with(2).contacts());
    assert!(!contact_clear(&h.world, h.pawn) && !contact_clear(&h.world, other));

    // Then soft, inside the other: they part by themselves, no faster than the soft push.
    h.world.insert(h.pawn, with(1)).unwrap();
    let mut last = x(&h);
    let ticks = until(&mut h, idle(), 60, |h| contact_clear(&h.world, h.pawn));
    assert!(ticks > 5, "{ticks} ticks");
    for _ in 0..5 {
        h.step(idle());
        assert!((x(&h) - last).abs() < 0.5);
        last = x(&h);
    }

    // Soft from the start: walked past, and the speed is the pawn's own.
    let (mut h, _) = start(with(1));
    for _ in 0..90 {
        h.step(fwd());
        assert!(h.movement().unwrap().pushed_out.length() <= 1.5 / 60.0 + 1e-6);
    }
    assert!(x(&h) > 2.0, "soft: {}", x(&h));
    assert!((h.movement().unwrap().velocity.x - 4.0).abs() < 1e-4);
}

#[test]
fn contact_choices_are_checked() {
    for (group, same, other, good) in [
        (255, 2, 2, true),
        (256, 0, 0, false),
        (0, 3, 0, false),
        (0, 0, 3, false),
    ] {
        let params = MovementParams {
            contact_group: group,
            contact_same: same,
            contact_other: other,
            ..MovementParams::default()
        };
        assert_eq!(params.validate().is_ok(), good, "{group} {same} {other}");
    }
}
