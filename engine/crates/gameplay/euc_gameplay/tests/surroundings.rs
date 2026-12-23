//! Surfaces (GAME-67), and volumes and pushes (GAME-68), through the full ECS pipeline.

use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, MaterialTable, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorldDesc,
    ShapeRef, SimJobs, SurfaceType, WorldTransform,
};

const ICE: SurfaceType = SurfaceType(3);
const MUD: SurfaceType = SurfaceType(4);
const RUBBER: SurfaceType = SurfaceType(5);
const DT: f32 = 1.0 / 60.0;

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

fn idle() -> MoveIntent {
    MoveIntent::idle_at(FACE_PLUS_X)
}

fn table() -> SurfaceMovement {
    SurfaceMovement::from_ron(
        "(surfaces: {
            3: (grip: Some(3.0)),
            4: (speed: 0.5, jump: 0.25),
            5: (bounce: 0.8),
        })",
    )
    .unwrap()
}

/// A pawn standing at the origin of a wide flat floor of `surface`, with the test's table.
/// Every world has a material of each test surface: ids 1 to 3.
fn floor_with(params: MovementParams, surface: Option<SurfaceType>) -> TraversalHarness {
    let mut materials = MaterialTable::new();
    for surface in [ICE, MUD, RUBBER] {
        let physical = PhysicsMaterial {
            surface,
            ..PhysicsMaterial::default()
        };
        materials.add(physical).unwrap();
    }
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        materials,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    GameplayPlugin::default().install(&mut world).unwrap();
    if surface.is_some() {
        world.insert_resource(table());
    }
    let feet = wp(0.0, 0.02, 0.0);
    let bot = ControllerKind::Bot;
    let (controller, pawn) =
        spawn_player(&mut world, PlayerId(1), bot, params, feet, FACE_PLUS_X).unwrap();
    let mut h = TraversalHarness {
        world,
        controller,
        pawn,
        tick: 0,
    };
    let material = surface.map_or(PhysicsMaterialId::DEFAULT, material);
    block(
        &mut h,
        wp(0.0, -0.5, 0.0),
        Vec3::new(60.0, 0.5, 60.0),
        material,
    );
    for _ in 0..5 {
        h.step(idle());
    }
    assert!(h.movement().unwrap().grounded);
    h
}

fn material(surface: SurfaceType) -> PhysicsMaterialId {
    PhysicsMaterialId(surface.0 - ICE.0 + 1)
}

fn block(h: &mut TraversalHarness, at: WorldPos, half: Vec3, material: PhysicsMaterialId) {
    let e = h.world.spawn();
    h.world.insert(e, WorldTransform::at(at)).unwrap();
    let collider = Collider {
        material,
        ..Collider::new(ShapeRef::cuboid(half))
    };
    h.world.insert(e, collider).unwrap();
}

fn floor(surface: Option<SurfaceType>) -> TraversalHarness {
    floor_with(MovementParams::default(), surface)
}

/// A volume filling the box from `min` to `max`, turned by `yaw` about its centre.
fn volume(
    h: &mut TraversalHarness,
    min: WorldPos,
    max: WorldPos,
    yaw: f32,
    volume: MovementVolume,
) -> Entity {
    let half = max.relative_to(min) * 0.5;
    let e = h.world.spawn();
    h.world
        .insert(
            e,
            WorldTransform {
                position: min.offset(half),
                rotation: Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .unwrap();
    h.world
        .insert(e, Collider::sensor(ShapeRef::cuboid(half)))
        .unwrap();
    h.world.insert(e, volume).unwrap();
    e
}

fn everywhere(h: &mut TraversalHarness, v: MovementVolume) -> Entity {
    volume(h, wp(-50.0, -1.0, -50.0), wp(50.0, 30.0, 50.0), 0.0, v)
}

fn run(h: &mut TraversalHarness, ticks: u32, intent: MoveIntent) {
    for _ in 0..ticks {
        h.step(intent);
    }
}

fn v(h: &TraversalHarness) -> Vec3 {
    h.movement().unwrap().velocity
}

#[test]
fn ice_is_slow_to_start_and_slow_to_stop() {
    let mut h = floor(Some(ICE));
    run(&mut h, 30, fwd());
    // Half a second at 3 m/s².
    assert!((v(&h).x - 1.5).abs() < 1e-3, "{:?}", v(&h));
    run(&mut h, 120, fwd());
    assert!((v(&h).x - 4.0).abs() < 1e-3);
    let from = h.position();
    run(&mut h, 60, idle());
    assert!((v(&h).x - 1.0).abs() < 1e-2, "{:?}", v(&h));
    // v²/2a = 2.7 m to stop altogether, against centimetres on the default floor.
    run(&mut h, 60, idle());
    assert_eq!(v(&h).x, 0.0);
    let slid = h.position().0.x - from.0.x;
    assert!((2.5..2.8).contains(&slid), "{slid}");
    assert_eq!(h.movement().unwrap().mode, MovementMode::Walking);
}

#[test]
fn grip_holds_a_pawn_that_stops_at_once() {
    let mut h = floor_with(
        MovementParams {
            stop_time: 0.0,
            accel_time: 0.0,
            ..MovementParams::default()
        },
        Some(ICE),
    );
    run(&mut h, 60, fwd());
    assert!((v(&h).x - 3.0).abs() < 1e-2, "{:?}", v(&h));
    h.step(idle());
    assert!(v(&h).x > 2.9);
}

#[test]
fn a_slide_runs_further_on_ice() {
    let slid = |surface| {
        let mut h = floor(surface);
        run(&mut h, 180, fwd().with_sprint());
        assert!(v(&h).x > 6.4);
        let from = h.position();
        run(&mut h, 40, fwd().with_sprint().with_crouch());
        assert_eq!(h.movement().unwrap().mode, MovementMode::Sliding);
        h.position().0.x - from.0.x
    };
    let (ice, plain) = (slid(Some(ICE)), slid(None));
    assert!(ice > plain + 0.15, "{ice} against {plain}");
}

#[test]
fn a_long_sprint_still_ends_in_a_slide() {
    // The slide's time limit counts from the slide's start, not the sprint's.
    let mut h = floor(None);
    run(&mut h, 180, fwd().with_sprint());
    run(&mut h, 30, fwd().with_sprint().with_crouch());
    assert_eq!(h.movement().unwrap().mode, MovementMode::Sliding);
    run(&mut h, 40, fwd().with_sprint().with_crouch());
    assert_eq!(h.movement().unwrap().mode, MovementMode::Crouching);
}

#[test]
fn mud_slows_and_holds_down_jumps() {
    let mut h = floor(Some(MUD));
    run(&mut h, 60, fwd());
    assert!((v(&h).x - 2.0).abs() < 1e-4);
    let mut top = 0.0f64;
    for _ in 0..60 {
        top = top.max(h.step(idle().with_jump()).position.0.y);
    }
    assert!((0.22..0.32).contains(&top), "{top}");
}

#[test]
fn the_surface_changes_where_the_pawn_walks() {
    // Ice from x = 3 on, on a floor with no response.
    let mut h = floor(None);
    h.world.insert_resource(table());
    block(
        &mut h,
        wp(13.0, -0.49, 0.0),
        Vec3::new(10.0, 0.5, 10.0),
        material(ICE),
    );
    while h.position().0.x < 1.0 {
        h.step(fwd());
    }
    h.step(idle());
    run(&mut h, 6, idle());
    assert_eq!(v(&h).x, 0.0);
    while h.position().0.x < 4.0 {
        h.step(fwd());
    }
    run(&mut h, 7, idle());
    assert!(v(&h).x > 3.5, "{:?}", v(&h));
}

#[test]
fn rubber_bounces_lower_each_time_and_comes_to_rest() {
    let mut h = floor(Some(RUBBER));
    let mut tops = Vec::new();
    let (mut last, mut rising) = (h.position().0.y, false);
    let mut intent = idle().with_jump();
    for _ in 0..900 {
        let y = h.step(intent).position.0.y;
        intent = idle();
        if y < last && rising {
            tops.push(last);
        }
        rising = y > last;
        last = y;
    }
    assert!(tops.len() >= 5, "{tops:?}");
    // Each rebound keeps 0.8 of the speed, so 0.64 of the height.
    for w in tops.windows(2).take(4) {
        let kept = (w[1] - 0.02) / (w[0] - 0.02);
        assert!((0.56..0.70).contains(&kept), "{kept} in {tops:?}");
    }
    assert!(h.movement().unwrap().grounded);
    assert_eq!(v(&h), Vec3::ZERO);
}

#[test]
fn a_river_carries_a_pawn_that_stands_and_one_that_walks() {
    let river = MovementVolume {
        flow: Vec3::new(0.0, 0.0, 2.0),
        speed: 0.5,
        ..MovementVolume::default()
    };
    let mut h = floor(None);
    everywhere(&mut h, river);
    run(&mut h, 60, idle());
    assert!(
        (v(&h) - Vec3::new(0.0, 0.0, 2.0)).length() < 1e-3,
        "{:?}",
        v(&h)
    );
    let from = h.position();
    run(&mut h, 60, idle());
    let moved = h.position().relative_to(from);
    assert!(
        (moved.z - 2.0).abs() < 0.01 && moved.x.abs() < 1e-3,
        "{moved:?}"
    );
    // Wading across at half speed while it carries on downstream.
    run(&mut h, 60, fwd());
    assert!(
        (v(&h) - Vec3::new(2.0, 0.0, 2.0)).length() < 1e-3,
        "{:?}",
        v(&h)
    );
    assert!(h.movement().unwrap().grounded);
}

#[test]
fn a_volume_flows_the_way_it_is_turned() {
    let mut h = floor(None);
    volume(
        &mut h,
        wp(-20.0, -1.0, -20.0),
        wp(20.0, 5.0, 20.0),
        std::f32::consts::FRAC_PI_2,
        MovementVolume {
            flow: Vec3::new(0.0, 0.0, 2.0),
            ..MovementVolume::default()
        },
    );
    run(&mut h, 30, idle());
    assert!(
        (v(&h) - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-3,
        "{:?}",
        v(&h)
    );
}

#[test]
fn shallow_water_acts_in_part() {
    let mut h = floor(None);
    // Half a metre deep, in full at one metre.
    volume(
        &mut h,
        wp(-50.0, -1.0, -50.0),
        wp(50.0, 0.52, 50.0),
        0.0,
        MovementVolume {
            flow: Vec3::new(0.0, 0.0, 2.0),
            speed: 0.5,
            full_depth_m: 1.0,
            ..MovementVolume::default()
        },
    );
    run(&mut h, 60, fwd());
    assert!(
        (v(&h) - Vec3::new(3.0, 0.0, 1.0)).length() < 0.02,
        "{:?}",
        v(&h)
    );
}

#[test]
fn a_wall_stops_what_the_water_carries() {
    let mut h = floor(None);
    let half = Vec3::new(5.0, 2.0, 0.5);
    block(&mut h, wp(0.0, 1.0, 3.5), half, PhysicsMaterialId::DEFAULT);
    everywhere(
        &mut h,
        MovementVolume {
            flow: Vec3::new(0.0, 0.0, 4.0),
            ..MovementVolume::default()
        },
    );
    run(&mut h, 240, idle());
    let z = h.position().0.z;
    assert!((2.5..3.0 - 0.35 + 1e-3).contains(&z), "{z}");
    assert!(v(&h).z.abs() < 1e-3);
}

#[test]
fn deep_water_floats_a_pawn_at_its_surface() {
    let mut h = floor(None);
    let water = volume(
        &mut h,
        wp(-50.0, -1.0, -50.0),
        wp(50.0, 4.0, 50.0),
        0.0,
        MovementVolume {
            flow: Vec3::new(0.0, 0.0, 1.5),
            gravity: -0.4,
            drag: 3.0,
            full_depth_m: 1.8,
            ..MovementVolume::default()
        },
    );
    run(&mut h, 90, idle());
    // The steady rise is 9.81 × 0.4 / 3 = 1.3 m/s.
    assert!((v(&h).y - 1.308).abs() < 0.02, "{:?}", v(&h));
    assert_eq!(h.movement().unwrap().mode, MovementMode::Falling);
    run(&mut h, 600, idle());
    // Weightless where 1 - 1.4 × depth / 1.8 is 0: 1.286 m under.
    let y = h.position().0.y;
    assert!((y - (4.0 - 1.286)).abs() < 0.02, "{y}");
    assert!(v(&h).y.abs() < 0.02);
    // Carried by the share of the full depth it floats at.
    assert!((v(&h).z - 1.5 * 1.286 / 1.8).abs() < 0.01, "{:?}", v(&h));
    // The water drains: the pawn falls and stands again.
    h.world.despawn(water).unwrap();
    run(&mut h, 120, idle());
    assert!(h.movement().unwrap().grounded);
}

#[test]
fn a_launch_pad_throws_every_pawn_as_high() {
    let apex = |sprint: bool| {
        let mut h = floor(None);
        volume(
            &mut h,
            wp(5.0, 0.0, -2.0),
            wp(7.0, 0.3, 2.0),
            0.0,
            MovementVolume {
                launch: Vec3::new(0.0, 12.0, 0.0),
                ..MovementVolume::default()
            },
        );
        let intent = if sprint { fwd().with_sprint() } else { fwd() };
        let mut top = 0.0f64;
        for _ in 0..240 {
            top = top.max(h.step(intent).position.0.y);
        }
        assert!(h.position().0.x > 8.0);
        assert!(h.movement().unwrap().grounded);
        top
    };
    let (walk, sprint) = (apex(false), apex(true));
    // 12²/2g is 7.34 m, from no higher than the pad's top.
    for top in [walk, sprint] {
        assert!((7.2..7.75).contains(&top), "{top}");
    }
}

#[test]
fn an_impulse_lands_once() {
    let mut h = floor(None);
    h.world
        .insert(
            h.pawn,
            MovementPush {
                impulse: Vec3::new(5.0, 6.0, 0.0),
                ..MovementPush::default()
            },
        )
        .unwrap();
    h.step(idle());
    assert_eq!(h.movement().unwrap().mode, MovementMode::Falling);
    assert!((v(&h).y - (6.0 - 9.81 * DT)).abs() < 1e-3, "{:?}", v(&h));
    assert_eq!(
        *h.world.get::<MovementPush>(h.pawn).unwrap(),
        MovementPush::default()
    );
    h.step(idle());
    assert!((v(&h).y - (6.0 - 2.0 * 9.81 * DT)).abs() < 1e-3);
}

#[test]
fn a_steady_push_carries_until_it_is_cleared() {
    let mut h = floor(None);
    let wind = MovementPush {
        flow: Vec3::new(0.0, 3.0, -1.0),
        ..MovementPush::default()
    };
    h.world.insert(h.pawn, wind).unwrap();
    run(&mut h, 60, idle());
    // Level only: the 3 m/s up does nothing.
    assert_eq!(v(&h), Vec3::new(0.0, 0.0, -1.0));
    assert!(h.movement().unwrap().moved_by_surroundings);
    h.world.insert(h.pawn, MovementPush::default()).unwrap();
    run(&mut h, 10, idle());
    assert_eq!(v(&h), Vec3::ZERO);
    assert!(!h.movement().unwrap().moved_by_surroundings);
    // Numbers that are not finite push nothing.
    let bad = Vec3::new(f32::NAN, 0.0, f32::INFINITY);
    h.world
        .insert(
            h.pawn,
            MovementPush {
                flow: bad,
                impulse: bad,
            },
        )
        .unwrap();
    run(&mut h, 10, idle());
    assert_eq!(v(&h), Vec3::ZERO);
}

#[test]
fn surroundings_that_change_nothing_move_a_pawn_bit_for_bit_as_before() {
    let trace = |neutral: bool, workers: usize| {
        let (mut h, _) =
            TraversalHarness::on_course(workers, MovementParams::default(), |c| c.vault).unwrap();
        if neutral {
            let mut t = SurfaceMovement::new();
            t.set(SurfaceType(0), SurfaceResponse::default()).unwrap();
            h.world.insert_resource(t);
            everywhere(&mut h, MovementVolume::default());
            h.world.insert(h.pawn, MovementPush::default()).unwrap();
        }
        let script = harness::Script::new()
            .hold(40, fwd().with_sprint())
            .hold(30, fwd().with_sprint().with_crouch())
            .hold(20, idle())
            .hold(60, fwd())
            .hold(5, fwd().with_jump())
            .hold(90, fwd())
            .hold(30, fwd().back());
        h.run(&script).hash()
    };
    let plain = trace(false, 0);
    assert_eq!(trace(true, 0), plain);
    assert_eq!(trace(true, 3), plain);
}

#[test]
fn numbers_movement_cannot_use_are_refused() {
    let mut t = SurfaceMovement::new();
    let bad = |r: SurfaceResponse| SurfaceMovement::new().set(ICE, r).is_err();
    let base = SurfaceResponse::default();
    assert!(bad(SurfaceResponse {
        speed: -1.0,
        ..base
    }));
    assert!(bad(SurfaceResponse {
        bounce: 1.1,
        ..base
    }));
    assert!(bad(SurfaceResponse {
        grip: Some(f32::NAN),
        ..base
    }));
    assert!(t.set(ICE, base).is_ok());
    assert!(SurfaceMovement::from_ron("(surfaces: {1: (speed: -2.0)})").is_err());
    assert!(SurfaceMovement::from_ron("(surfaces: {1: (sped: 2.0)})").is_err());

    // A bad volume is left out rather than moving anyone.
    let mut h = floor(None);
    everywhere(
        &mut h,
        MovementVolume {
            flow: Vec3::new(f32::NAN, 0.0, 0.0),
            speed: 0.1,
            ..MovementVolume::default()
        },
    );
    run(&mut h, 60, fwd());
    assert!((v(&h).x - 4.0).abs() < 1e-3);
}

#[test]
fn only_what_can_add_speed_is_reported() {
    // Ice and mud hold a pawn back: its motion stays its own.
    for surface in [ICE, MUD] {
        let mut h = floor(Some(surface));
        for _ in 0..60 {
            h.step(fwd());
            assert!(!h.movement().unwrap().moved_by_surroundings);
        }
    }
    let mut h = floor(None);
    everywhere(
        &mut h,
        MovementVolume {
            speed: 0.5,
            drag: 1.0,
            gravity: 0.5,
            ..MovementVolume::default()
        },
    );
    run(&mut h, 30, fwd());
    assert!(!h.movement().unwrap().moved_by_surroundings);
    let mut h = floor(None);
    everywhere(
        &mut h,
        MovementVolume {
            speed: 1.5,
            ..MovementVolume::default()
        },
    );
    run(&mut h, 30, fwd());
    assert!(h.movement().unwrap().moved_by_surroundings);
}

#[test]
fn a_throw_onto_a_ladder_ends_there() {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.ladder).unwrap();
    run(&mut h, 5, idle());
    let push = MovementPush {
        impulse: Vec3::new(0.0, 3.0, 0.0),
        ..MovementPush::default()
    };
    h.world.insert(h.pawn, push).unwrap();
    h.step(fwd());
    assert!(h.movement().unwrap().moved_by_surroundings);
    for _ in 0..300 {
        h.step(fwd());
        if h.movement().unwrap().mode == MovementMode::Ladder {
            break;
        }
    }
    h.step(idle());
    let m = h.movement().unwrap();
    assert_eq!(m.mode, MovementMode::Ladder);
    assert!(!m.moved_by_surroundings);
}
