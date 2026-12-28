//! PHYS-10b: worlds whose whole step is in-house. The solver's own cases are in `src/solve/tests`; here they go through
//! a world, with contacts from real shapes, sleep, wakes, events and snapshots.

use euc_ecs::Entity;
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{PartShape, StaticBatchData, StaticBatchPart};

const DT: f64 = 1.0 / 60.0;
const QUARTER: f32 = std::f32::consts::FRAC_PI_2;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.f32()
}

fn direction(rng: &mut Rng) -> Vec3 {
    let mut b = || between(rng, -1.0, 1.0);
    let v = vec3(b(), b(), b());
    if v.length() > 0.01 {
        v.normalize_or_zero()
    } else {
        Vec3::Y
    }
}

fn desc() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    }
}

fn world() -> PhysicsWorld {
    PhysicsWorld::new(desc()).unwrap()
}

/// Undamped, for the energy and speed that a test expects.
fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let body = BodyDesc {
        linear_damping: 0.0,
        angular_damping: 0.0,
        ..body.clone()
    };
    let b = w.create_body(&body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
    b
}

fn cube(half: f32) -> ShapeRef {
    ShapeRef::cuboid(vec3(half, half, half))
}

fn floor(w: &mut PhysicsWorld) -> BodyHandle {
    let slab = ShapeRef::cuboid(vec3(500.0, 0.5, 500.0));
    add(w, &BodyDesc::fixed(at(0.0, -0.5, 0.0)), slab)
}

fn place(w: &PhysicsWorld, b: BodyHandle) -> Vec3 {
    w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN)
}

fn run(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) {
    (0..ticks).for_each(|_| w.step(jobs, DT));
}

fn asleep(w: &PhysicsWorld, bodies: &[BodyHandle]) -> usize {
    let is_asleep = |b: &&BodyHandle| w.is_sleeping(**b) == Some(true);
    bodies.iter().filter(is_asleep).count()
}

fn explicit(mass: f32, inertia: Vec3) -> MassProps {
    MassProps::Explicit {
        mass,
        center_of_mass: Vec3::ZERO,
        inertia,
    }
}

/// The energy of a body of known mass and inertia.
fn energy(w: &PhysicsWorld, b: BodyHandle, mass: f32, inertia: Vec3) -> f64 {
    let (_, turned) = w.body_pose(b).unwrap();
    let (v, spin) = w.body_velocity(b).unwrap();
    let own = turned.inverse().rotate(spin);
    let spin = own.x * own.x * inertia.x + own.y * own.y * inertia.y + own.z * own.z * inertia.z;
    let fall = 9.81 * mass * place(w, b).y;
    f64::from(0.5 * (mass * v.dot(v) + spin) + fall)
}

/// Asleep at 10 s, and where they were then at 30.
#[test]
fn askew_towers_sleep() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(77, StreamId(0));
    for _ in 0..if cfg!(debug_assertions) { 2 } else { 12 } {
        let mut w = world();
        floor(&mut w);
        let boxes: Vec<_> = (0..20)
            .map(|i| {
                let mut off = || between(&mut rng, -0.002, 0.002);
                let p = at(off(), 0.5 + i as f32, off());
                add(&mut w, &BodyDesc::dynamic(p), cube(0.5))
            })
            .collect();
        run(&mut w, &jobs, 600);
        assert_eq!(asleep(&w, &boxes), 20);
        let there: Vec<_> = boxes.iter().map(|b| place(&w, *b)).collect();
        run(&mut w, &jobs, 1_200);
        assert_eq!(asleep(&w, &boxes), 20);
        assert!(boxes.iter().zip(&there).all(|(b, p)| place(&w, *b) == *p));
    }
}

/// Twenty boxes, straight and askew. Kept awake they straighten; asleep before that, they stay as they lean.
#[test]
fn towers_lean_no_more_than_they_may() {
    let jobs = JobSystem::new(0);
    for (can_sleep, bar) in [(false, 0.01), (true, 0.04)] {
        let mut rng = Rng::stream(1234, StreamId(0));
        let mut most = 0.0f32;
        for tower in 0..if cfg!(debug_assertions) { 2 } else { 24 } {
            let mut w = world();
            floor(&mut w);
            let boxes: Vec<_> = (0..20)
                .map(|i| {
                    let mut off = || {
                        if tower == 0 {
                            0.0
                        } else {
                            between(&mut rng, -0.002, 0.002)
                        }
                    };
                    let p = at(off(), 0.5 + i as f32, off());
                    add(
                        &mut w,
                        &BodyDesc {
                            can_sleep,
                            ..BodyDesc::dynamic(p)
                        },
                        cube(0.5),
                    )
                })
                .collect();
            let from: Vec<_> = boxes.iter().map(|b| place(&w, *b)).collect();
            run(&mut w, &jobs, 600);
            for (b, a) in boxes.iter().zip(&from) {
                let p = place(&w, *b);
                most = most.max((a.x - p.x).hypot(a.z - p.z));
            }
        }
        println!("LEAN can_sleep {can_sleep}: {:.1} mm", most * 1e3);
        assert!(most < bar, "{can_sleep}: {most}");
    }
}

/// A stack knocked down upon every tick, and one under a box of a hundred times the mass.
#[test]
fn stacks_stand_under_loads() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    floor(&mut w);
    let mut boxes: Vec<_> = (0..6)
        .map(|i| {
            let p = at((i / 3) as f32 * 5.0, 0.5 + (i % 3) as f32, 0.0);
            add(&mut w, &BodyDesc::dynamic(p), cube(0.5))
        })
        .collect();
    let mass = w.mass(boxes[0]).unwrap();
    let load = BodyDesc {
        mass: explicit(mass * 100.0, Vec3::ONE * (mass * 100.0 / 6.0)),
        ..BodyDesc::dynamic(at(5.0, 3.5, 0.0))
    };
    boxes.push(add(&mut w, &load, cube(0.5)));
    for _ in 0..600 {
        let p = w.body_pose(boxes[2]).unwrap().0;
        let push = vec3(0.0, -30.0 * 9.81 * mass * DT as f32, 0.0);
        w.apply_impulse(boxes[2], push, p).unwrap();
        w.step(&jobs, DT);
    }
    let sunk = |b: BodyHandle, y: f32| (place(&w, b).y - y).abs();
    let (pressed, loaded) = (sunk(boxes[2], 2.5), sunk(boxes[6], 3.5));
    println!(
        "pressed in by {:.2} mm, loaded by {:.2}",
        pressed * 1e3,
        loaded * 1e3
    );
    assert!(pressed < 0.05 && loaded < 0.02);
    for b in &boxes {
        let p = place(&w, *b);
        assert!(p.z.abs() < 0.01, "{p:?}");
        assert!(p.x.abs().min((p.x - 5.0).abs()) < 0.01, "{p:?}");
    }
    assert_eq!(asleep(&w, &boxes[3..]), 4);
}

/// What pushes a body on every tick works as a force does, wherever on it that is.
#[test]
fn a_sheet_lies_still_under_what_rolls_over_it() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    floor(&mut w);
    let sheet = BodyDesc {
        mass: explicit(5.0, vec3(240.0, 255.0, 15.0)),
        ..BodyDesc::dynamic(at(0.0, 0.01, 0.0))
    };
    let sheet = add(&mut w, &sheet, ShapeRef::cuboid(vec3(3.0, 0.01, 12.0)));
    run(&mut w, &jobs, 30);
    let mut most = 0.0f32;
    for tick in 0..90 {
        // Two wheels of a car at 14 m/s, 3.4 kN on each.
        for x in [-0.8, 0.8] {
            let on = at(x, 0.02, 11.0 - tick as f32 * 14.0 * DT as f32);
            let push = vec3(0.0, -3_400.0 * DT as f32, 0.0);
            w.apply_impulse(sheet, push, on).unwrap();
        }
        w.step(&jobs, DT);
        let (p, turned) = w.body_pose(sheet).unwrap();
        for (x, z) in [(3.0, 12.0), (-3.0, 12.0), (3.0, -12.0), (-3.0, -12.0)] {
            let corner = p.offset(turned.rotate(vec3(x, -0.01, z)));
            most = most.max(corner.0.y.abs() as f32);
        }
    }
    println!("a corner is {:.2} mm from the floor", most * 1e3);
    assert!(most < 0.012, "{most}");
}

/// A push that the ground does not hold moves its body at once.
#[test]
fn a_push_that_moves_a_body_is_not_put_off() {
    let jobs = JobSystem::new(0);
    for push in [vec3(0.0, 3.0, 0.0), vec3(3.0, 0.0, 0.0)] {
        let mut w = world();
        floor(&mut w);
        let b = add(&mut w, &BodyDesc::dynamic(at(0.0, 0.5, 0.0)), cube(0.5));
        run(&mut w, &jobs, 30);
        let (from, mass) = (place(&w, b), w.mass(b).unwrap());
        let on = w.body_pose(b).unwrap().0;
        w.apply_impulse(b, push * mass, on).unwrap();
        w.step(&jobs, DT);
        let went = (place(&w, b) - from).dot(push) / 3.0;
        // All but what gravity or friction takes in the tick.
        let least = (3.0 - 9.81 * DT as f32) * DT as f32;
        assert!(went > least, "{went} {least}");
    }
}

/// Sticks and slats thrown spinning on the floor: no tick gives them energy.
#[test]
fn spinning_bodies_gain_nothing_when_they_hit() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(11, StreamId(0));
    for spin in [20.0, 50.0, 100.0] {
        let mut most = 0.0f64;
        for _ in 0..if cfg!(debug_assertions) { 20 } else { 200 } {
            let mut w = world();
            floor(&mut w);
            let mut b = |a: f32, c: f32| between(&mut rng, a, c);
            let half = vec3(b(0.02, 0.1), b(0.02, 0.3), b(0.3, 1.0));
            let mass = 8_000.0 * half.x * half.y * half.z;
            let two = |a: f32, b: f32| mass / 3.0 * (a * a + b * b);
            let inertia = vec3(
                two(half.y, half.z),
                two(half.x, half.z),
                two(half.x, half.y),
            );
            let (speed, angle) = (b(-5.0, 5.0), b(0.0, 3.0));
            let thrown = BodyDesc {
                linear_velocity: vec3(speed, -2.0, 0.0),
                angular_velocity: direction(&mut rng) * spin,
                rotation: Quat::from_axis_angle(direction(&mut rng), angle),
                mass: explicit(mass, inertia),
                ..BodyDesc::dynamic(at(0.0, 1.5, 0.0))
            };
            let c = add(&mut w, &thrown, ShapeRef::cuboid(half));
            let first = energy(&w, c, mass, inertia);
            let mut last = first;
            for _ in 0..240 {
                w.step(&jobs, DT);
                let now = energy(&w, c, mass, inertia);
                most = most.max((now - last) / first);
                last = now;
            }
        }
        println!("{spin} rad/s: gained at most {most:.2e} in a tick");
        assert!(most < 0.01);
    }
}

/// Bodies of two bricks each, as rubble is.
#[test]
fn stacks_of_bricks_sleep() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(5, StreamId(0));
    let mut w = world();
    floor(&mut w);
    let mut bodies = Vec::new();
    for i in 0..if cfg!(debug_assertions) { 20 } else { 200 } {
        let (x, z) = ((i % 15) as f32 * 3.0, (i / 15) as f32 * 3.0);
        let mut y = 0.0;
        for _ in 0..4 {
            let mut b = |a: f32, c: f32| between(&mut rng, a, c);
            let half = vec3(b(0.1, 0.3), b(0.05, 0.15), b(0.1, 0.3));
            let off = b(-0.02, 0.02);
            let p = at(x + off, y + half.y + 0.001, z + off);
            let body = w.create_body(&BodyDesc::dynamic(p)).unwrap();
            for side in [-half.x, half.x] {
                let mut c = ColliderDesc::new(ShapeRef::cuboid(half));
                c.local.translation = vec3(side, 0.0, 0.0);
                w.attach_collider(body, &c).unwrap();
            }
            bodies.push(body);
            y += 2.0 * half.y + 0.001;
        }
    }
    run(&mut w, &jobs, 600);
    assert_eq!(asleep(&w, &bodies), bodies.len());
}

#[derive(Clone, Copy, Debug)]
enum Round {
    Ball,
    Cylinder,
    Capsule,
}

impl Round {
    fn shape(self, radius: f32) -> ShapeRef {
        match self {
            Round::Ball => ShapeRef::sphere(radius),
            Round::Cylinder => ShapeRef::Cylinder {
                half_height: radius * 2.0,
                radius,
            },
            Round::Capsule => ShapeRef::capsule(radius * 2.0, radius),
        }
    }
}

/// The ground that things roll on, with its top at 0.
#[derive(Clone, Copy, Debug)]
enum Ground {
    Slab,
    /// Boxes of a metre and a half, side by side.
    Tiles,
    /// A mesh of cells of a metre, whose triangles meet along the way, across it and aslant.
    Mesh,
}

fn ground(w: &mut PhysicsWorld, ground: Ground) {
    match ground {
        Ground::Slab => {
            floor(w);
        }
        Ground::Tiles => {
            for i in 0..24 {
                for k in 0..4 {
                    let p = at(i as f32 * 1.5 - 2.0, -0.5, k as f32 * 1.5 - 2.25);
                    let tile = ShapeRef::cuboid(vec3(0.75, 0.5, 0.75));
                    add(w, &BodyDesc::fixed(p), tile);
                }
            }
        }
        Ground::Mesh => {
            let (long, wide) = (37u32, 7u32);
            let vertices = (0..long * wide)
                .map(|i| vec3((i % long) as f32 - 2.0, 0.0, (i / long) as f32 - 3.2))
                .collect();
            let mut indices = Vec::new();
            for i in (0..long * (wide - 1)).filter(|i| i % long != long - 1) {
                indices.push([i, i + long, i + 1]);
                indices.push([i + 1, i + long, i + long + 1]);
            }
            let sheet = ShapeRef::TriMesh { vertices, indices };
            add(w, &BodyDesc::fixed(at(0.0, 0.0, 0.0)), sheet);
        }
    }
}

/// A round body on its side that rolls along X.
fn roll(w: &mut PhysicsWorld, form: Round, radius: f32, speed: f32) -> BodyHandle {
    let body = BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::X, QUARTER),
        linear_velocity: vec3(speed, 0.0, 0.0),
        angular_velocity: vec3(0.0, 0.0, -speed / radius),
        can_sleep: false,
        ..BodyDesc::dynamic(at(0.0, radius, 0.0))
    };
    add(w, &body, form.shape(radius))
}

/// What is round rolls on at its speed, on its line, and does not sink or hop: on one slab, over the seams of tiles and of a
/// mesh, and whichever of the pair it is.
#[test]
fn round_bodies_roll() {
    let jobs = JobSystem::new(0);
    for on in [Ground::Slab, Ground::Tiles, Ground::Mesh] {
        for form in [Round::Ball, Round::Cylinder, Round::Capsule] {
            for (radius, speed) in [(0.5, 10.0), (0.1, 2.0), (0.1, 10.0), (0.02, 5.0)] {
                for is_first in [false, true] {
                    let mut w = world();
                    let mut b = None;
                    if is_first {
                        b = Some(roll(&mut w, form, radius, speed));
                    }
                    ground(&mut w, on);
                    let b = b.unwrap_or_else(|| roll(&mut w, form, radius, speed));
                    let (mut low, mut high) = (f32::MAX, f32::MIN);
                    let ticks = (30.0 / speed * 60.0).min(180.0) as usize;
                    for _ in 0..ticks {
                        w.step(&jobs, DT);
                        let y = place(&w, b).y - radius;
                        (low, high) = (low.min(y), high.max(y));
                    }
                    let (v, _) = w.body_velocity(b).unwrap();
                    println!(
                        "{on:?} {form:?} {radius} m at {speed} m/s, first {is_first}: {:.5} and {:.5} across, {:.3} to {:.3} mm",
                        v.x,
                        v.z,
                        low * 1e3,
                        high * 1e3
                    );
                    // It is braked by a hundredth of its weight, which slows its turning too: a ball's is 2/5 of its mass at its
                    // radius, and a cylinder's half, and a capsule's between.
                    let braked = 0.01 * 9.81 * ticks as f32 / 60.0;
                    let expected = speed - braked / 1.4..speed - braked / 1.5;
                    let off = (expected.start - v.x).max(v.x - expected.end);
                    assert!(off < speed * 1e-3, "{v:?}, {expected:?}");
                    // Along the border of two tiles it leaves the line by itself, as with the backend. A cylinder that hops comes down
                    // askew: one of 2 cm at two speeds in five, by up to 0.5 m/s.
                    let across = match (on, form) {
                        (Ground::Tiles, _) => 0.02,
                        (Ground::Mesh, Round::Cylinder) => 0.5,
                        _ => 0.0,
                    };
                    assert!(v.z.abs() < across + speed * 1e-3, "{v:?}");
                    // A cylinder hops from triangle to triangle, and what rolls along a border of tiles does, as far as chance has it.
                    let is_hopping = match on {
                        Ground::Slab => false,
                        Ground::Tiles => true,
                        Ground::Mesh => matches!(form, Round::Cylinder),
                    };
                    let hop = if is_hopping { 5e-3 } else { 1e-3 };
                    assert!(low > -1e-3 && high < hop, "{low} {high}");
                }
            }
        }
    }
}

/// How far cylinders hop on a mesh, at 40 speeds near 10 m/s.
#[test]
fn few_cylinders_hop_on_a_mesh() {
    let jobs = JobSystem::new(0);
    let mut hops = Vec::new();
    for i in 0..40 {
        let mut w = world();
        ground(&mut w, Ground::Mesh);
        let b = roll(&mut w, Round::Cylinder, 0.1, 9.5 + 0.025 * i as f32);
        let mut high = 0.0f32;
        for _ in 0..180 {
            w.step(&jobs, DT);
            high = high.max(place(&w, b).y - 0.1);
        }
        hops.push(high);
    }
    hops.sort_by(f32::total_cmp);
    println!("{hops:?}");
    assert!(hops[hops.len() / 2] < 1e-3 && hops[hops.len() - 1] < 4e-3);
}

/// A ball that lands spinning leaves rolling, at 2/7 of its rim's speed less what its rolling is braked by, wherever in a tick it lands.
#[test]
fn spinning_balls_land_rolling() {
    let jobs = JobSystem::new(0);
    let (radius, spin) = (0.1, 100.0);
    let rolling = radius * spin * 2.0 / 7.0;
    let mut worst = 0.0f32;
    for i in 0..40u8 {
        let mut w = world();
        let ball = |w: &mut PhysicsWorld| {
            let body = BodyDesc {
                angular_velocity: vec3(0.0, 0.0, -spin),
                ..BodyDesc::dynamic(at(0.0, radius + 3.2 + f32::from(i) * 0.004, 0.0))
            };
            add(w, &body, ShapeRef::sphere(radius))
        };
        let b = if i % 2 == 0 {
            let b = ball(&mut w);
            floor(&mut w);
            b
        } else {
            floor(&mut w);
            ball(&mut w)
        };
        // The default friction is enough at the speed it lands with.
        run(&mut w, &jobs, 75);
        assert!(place(&w, b).y < radius + 0.01, "it has not landed");
        let (v, _) = w.body_velocity(b).unwrap();
        let rolls_for = 1.25 - (2.0 * (3.2 + f32::from(i) * 0.004) / 9.81).sqrt();
        let expected = rolling - 0.01 * 9.81 / 1.4 * rolls_for;
        worst = worst.max((v.x / expected - 1.0).abs());
    }
    println!("at most {:.4}% off", worst * 1e2);
    assert!(worst < 1e-3);
}

/// A cylinder dropped on its rim, `tilt` from lying, that rolls at `speed` for 3 s: the most energy it gains in a tick, as a share,
/// how far it jumps and how deep it goes.
fn tip(tilt: f32, speed: f32) -> (f64, f32, f32) {
    let jobs = JobSystem::new(0);
    let (radius, half) = (0.1, 0.2);
    let shape = ShapeRef::Cylinder {
        half_height: half,
        radius,
    };
    let mass = 10.0;
    let across = mass * (3.0 * radius * radius + 4.0 * half * half) / 12.0;
    let inertia = vec3(across, mass * radius * radius / 2.0, across);
    let mut w = world();
    floor(&mut w);
    let height = radius * tilt.cos() + half * tilt.sin();
    let body = BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::X, QUARTER - tilt),
        linear_velocity: vec3(speed, 0.0, 0.0),
        angular_velocity: vec3(0.0, 0.0, -speed / radius),
        mass: explicit(mass, inertia),
        can_sleep: false,
        ..BodyDesc::dynamic(at(0.0, height, 0.0))
    };
    let b = add(&mut w, &body, shape);
    let first = energy(&w, b, mass, inertia);
    let (mut last, mut most, mut jump, mut low) = (first, 0.0f64, 0.0f32, 0.0f32);
    let mut before = [place(&w, b).y; 2];
    for _ in 0..180 {
        w.step(&jobs, DT);
        let now = energy(&w, b, mass, inertia);
        most = most.max((now - last) / first);
        last = now;
        // How far it rose beyond where it was going.
        let y = place(&w, b).y;
        jump = jump.max(y - before[1] - (before[1] - before[0]).max(0.0));
        before = [before[1], y];
        let up = w.body_pose(b).unwrap().1.rotate(Vec3::Y).y.abs();
        low = low.min(y - half * up - radius * (1.0 - up * up).sqrt());
    }
    (most, jump, -low)
}

/// A cylinder that tips from its rim on to its side and rocks, and ones that roll about as far from level as where
/// they are no longer taken as on their side, gain nothing and do not jump.
#[test]
fn tipping_cylinders_gain_nothing() {
    for tilt in [0.3f32, 0.1, 0.03, 0.012, 0.01, 0.008, 0.003] {
        for speed in [0.0, 3.0, 10.0] {
            let (most, jump, deep) = tip(tilt, speed);
            println!(
                "tilted {tilt} at {speed} m/s: gained {most:.2e} in a tick, jumped {:.3} mm",
                jump * 1e3
            );
            assert!(most < 1e-3, "{most}");
            // How deep the steep fast one lands is the next test's.
            assert!(deep < 2e-3 || (tilt == 0.3 && speed == 10.0), "{deep}");
            // A steeper one that spins is thrown up as its other end lands.
            assert!(tilt > 0.02 || jump < 1e-3, "{jump}");
        }
    }
}

/// A steep one that spins fast lands on its other end with all of that speed, and how deep is chance, so
/// 40 are tried.
#[test]
fn few_steep_fast_cylinders_land_deep() {
    let tilts = (0..40).map(|i| 0.27 + 0.0015 * i as f32);
    let mut deep: Vec<f32> = tilts.map(|tilt| tip(tilt, 10.0).2).collect();
    deep.sort_by(f32::total_cmp);
    println!("{deep:?}");
    let count = deep.len();
    assert!(deep[count / 2] < 2e-3 && deep[count * 9 / 10 - 1] < 0.01 && deep[count - 1] < 0.02);
}

/// A box without friction slides off a table by 0.05 mm a tick. What a pair touched at is kept while it has hardly moved, but
/// since it was found and not since the last tick, so the box tips once its middle is over the edge.
#[test]
fn what_creeps_is_looked_for_anew() {
    let jobs = JobSystem::new(0);
    let (desc, ice) = with(0.0, 0.0);
    let mut w = PhysicsWorld::new(desc).unwrap();
    let table = BodyDesc::fixed(at(-1.0, -0.5, 0.0));
    made_of(&mut w, ice, &table, ShapeRef::cuboid(vec3(1.0, 0.5, 1.0)));
    let body = BodyDesc {
        can_sleep: false,
        linear_damping: 0.0,
        angular_damping: 0.0,
        linear_velocity: vec3(0.003, 0.0, 0.0),
        ..BodyDesc::dynamic(at(-0.01, 0.1, 0.0))
    };
    let b = made_of(&mut w, ice, &body, cube(0.1));
    let tipped = (0..300).find(|_| {
        w.step(&jobs, DT);
        w.body_pose(b).unwrap().1.rotate(Vec3::X).y < -0.1
    });
    println!("tipped at {tipped:?}");
    assert!(tipped.is_some_and(|tick| tick < 160), "{tipped:?}");
}

/// A box pushed over a stack of rollers' tops, and balls that roll on each other.
#[test]
fn round_bodies_roll_on_each_other() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    floor(&mut w);
    let bed = BodyDesc::fixed(at(0.0, 0.0, 0.0));
    let bed = add(
        &mut w,
        &bed,
        ShapeRef::Cylinder {
            half_height: 0.5,
            radius: 1.0,
        },
    );
    w.teleport_body(
        bed,
        at(0.0, 1.0, 0.0),
        Quat::from_axis_angle(Vec3::X, QUARTER),
    )
    .unwrap();
    // Let go near the top, a rolling ball has 10/7 of the drop as its speed's square over g.
    for form in [Round::Ball, Round::Cylinder] {
        let off = 0.1f32;
        let body = BodyDesc {
            rotation: Quat::from_axis_angle(Vec3::X, QUARTER),
            can_sleep: false,
            ..BodyDesc::dynamic(at(1.2 * off.sin(), 1.0 + 1.2 * off.cos(), 0.0))
        };
        let shape = match form {
            Round::Ball => ShapeRef::sphere(0.2),
            _ => ShapeRef::Cylinder {
                half_height: 0.3,
                radius: 0.2,
            },
        };
        let b = add(&mut w, &body, shape);
        let start = place(&w, b).y;
        while place(&w, b).y > 1.0 + 1.2 * 0.9 {
            w.step(&jobs, DT);
        }
        let (v, _) = w.body_velocity(b).unwrap();
        let share = if matches!(form, Round::Ball) {
            10.0 / 7.0
        } else {
            4.0 / 3.0
        };
        let theory = (share * 9.81 * (start - place(&w, b).y)).sqrt();
        println!("{form:?}: {} m/s, {theory} by theory", v.length());
        // 1.3% of it goes to the brake on what rolls.
        assert!((v.length() / theory - 1.0).abs() < 0.03);
        w.destroy_body(b).unwrap();
    }
}

/// States what a thin disc on its edge does at a high spin: the review of PHYS-10a saw it steer by a degree or two.
#[test]
fn a_disc_on_its_edge_stays_near_its_line() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let slab = ShapeRef::cuboid(vec3(2_000.0, 0.5, 2_000.0));
    add(&mut w, &BodyDesc::fixed(at(0.0, -0.5, 0.0)), slab);
    let (radius, speed) = (0.1, 100.0);
    let body = BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::X, QUARTER),
        linear_velocity: vec3(speed, 0.0, 0.0),
        angular_velocity: vec3(0.0, 0.0, -speed / radius),
        ..BodyDesc::dynamic(at(-300.0, radius, 0.0))
    };
    let b = add(
        &mut w,
        &body,
        ShapeRef::Cylinder {
            half_height: 0.02,
            radius,
        },
    );
    run(&mut w, &jobs, 300);
    let (v, _) = w.body_velocity(b).unwrap();
    let steered = (v.z / v.x).abs().to_degrees();
    println!("steers {steered:.3} degrees in 5 s, {} m/s", v.length());
    assert!(steered < 5.0 && (v.length() / speed - 1.0).abs() < 0.01);
}

/// Ten boxes in two stacks and one apart, all asleep.
fn sleepers() -> (PhysicsWorld, JobSystem, BodyHandle, Vec<BodyHandle>) {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let ground = floor(&mut w);
    let boxes: Vec<_> = (0..11)
        .map(|i| {
            let p = at((i / 5) as f32 * 4.0, 0.5 + (i % 5) as f32, 0.0);
            let body = BodyDesc {
                entity: Entity::from_bits(1 << 32 | (i as u64 + 2)),
                ..BodyDesc::dynamic(p)
            };
            add(&mut w, &body, cube(0.5))
        })
        .collect();
    run(&mut w, &jobs, 240);
    assert_eq!(asleep(&w, &boxes), 11);
    (w, jobs, ground, boxes)
}

#[test]
fn only_what_touches_the_woken_wakes() {
    let (mut w, jobs, _, boxes) = sleepers();
    let was: Vec<_> = boxes.iter().map(|b| w.body_pose(*b)).collect();
    w.wake_up(boxes[4]).unwrap();
    w.step(&jobs, DT);
    assert_eq!((asleep(&w, &boxes[..5]), asleep(&w, &boxes[5..])), (0, 6));
    let wakes = w.events().iter();
    let wakes = wakes.filter(|e| matches!(e, CollisionEvent::Wake { .. }));
    assert_eq!(wakes.count(), 5);
    // One that lies above the rest leaves, and one below.
    run(&mut w, &jobs, 120);
    assert_eq!(asleep(&w, &boxes), 11);
    for (gone, left) in [(0, 1..5), (9, 5..9)] {
        w.destroy_body(boxes[gone]).unwrap();
        w.step(&jobs, DT);
        assert_eq!(asleep(&w, &boxes[left.clone()]), 0, "{left:?}");
        assert_eq!(asleep(&w, &boxes[10..]), 1);
    }
    assert_eq!(w.body_pose(boxes[10]), was[10]);
}

#[test]
fn what_loses_its_ground_falls() {
    let (mut w, jobs, ground, boxes) = sleepers();
    let mut moved = w.clone_by_snapshot();
    w.destroy_body(ground).unwrap();
    moved
        .teleport_body(ground, at(0.0, -5.5, 0.0), Quat::IDENTITY)
        .unwrap();
    for w in [&mut w, &mut moved] {
        run(w, &jobs, 30);
        assert_eq!(asleep(w, &boxes), 0);
        assert!(boxes.iter().all(|b| place(w, *b).y < 4.0));
    }
}

trait Copied {
    fn clone_by_snapshot(&self) -> PhysicsWorld;
}

impl Copied for PhysicsWorld {
    fn clone_by_snapshot(&self) -> PhysicsWorld {
        let mut w = PhysicsWorld::new(self.desc().clone()).unwrap();
        w.restore(&self.snapshot()).unwrap();
        w
    }
}

/// A platform keeps what is on it awake while it moves, carries it, and lets it sleep when it stops.
#[test]
fn a_platform_carries_and_lets_sleep() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let slab = ShapeRef::cuboid(vec3(3.0, 0.25, 3.0));
    let platform = add(&mut w, &BodyDesc::kinematic(at(0.0, 0.0, 0.0)), slab);
    let boxes: Vec<_> = (0..3)
        .map(|i| {
            let p = at(0.0, 0.75 + i as f32, 0.0);
            add(&mut w, &BodyDesc::dynamic(p), cube(0.5))
        })
        .collect();
    run(&mut w, &jobs, 120);
    assert_eq!(asleep(&w, &boxes), 3);
    for t in 1..=240 {
        // Up to 1 m/s in half a second.
        let t = t as f32 / 60.0;
        let x = if t < 0.5 { t * t } else { t - 0.25 };
        w.set_kinematic_target(platform, at(x, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        w.step(&jobs, DT);
        assert_eq!(asleep(&w, &boxes), 0);
    }
    for b in &boxes {
        let off = place(&w, *b).x - 3.75;
        assert!(off.abs() < 0.01, "{off}");
    }
    // It stops at once, which rocks them for a while.
    run(&mut w, &jobs, 300);
    assert_eq!(asleep(&w, &boxes), 3);
}

/// Told to sleep, a body goes on for that tick, and sleeps if all that it touches may.
#[test]
fn a_body_told_to_sleep_does() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    floor(&mut w);
    let body = BodyDesc {
        linear_velocity: vec3(3.0, 0.0, 0.0),
        ..BodyDesc::dynamic(at(0.0, 5.0, 0.0))
    };
    let b = add(&mut w, &body, cube(0.5));
    w.step(&jobs, DT);
    let was = place(&w, b).x;
    w.put_to_sleep(b).unwrap();
    w.step(&jobs, DT);
    let there = place(&w, b);
    assert!(there.x > was + 0.04);
    assert_eq!(w.body_velocity(b).unwrap().0, Vec3::ZERO);
    run(&mut w, &jobs, 60);
    assert_eq!((place(&w, b), w.is_sleeping(b)), (there, Some(true)));
    w.wake_up(b).unwrap();
    run(&mut w, &jobs, 10);
    assert!(place(&w, b).y < there.y - 0.05);
}

/// Each touch is told of once as it begins and once as it ends, however it ends.
#[test]
fn touches_begin_and_end_once() {
    let jobs = JobSystem::new(0);
    for how in 0..3 {
        let mut w = world();
        let entity = |i: u64| Entity::from_bits(1 << 32 | i);
        let fixed = BodyDesc {
            entity: entity(1),
            ..BodyDesc::fixed(at(0.0, -0.5, 0.0))
        };
        let slab = add(&mut w, &fixed, ShapeRef::cuboid(vec3(5.0, 0.5, 5.0)));
        let zone = w.create_body(&BodyDesc::fixed(at(0.0, 0.5, 0.0))).unwrap();
        let mut sensor = ColliderDesc::new(cube(0.3));
        sensor.sensor = true;
        sensor.entity = entity(2);
        w.attach_collider(zone, &sensor).unwrap();
        let falls = BodyDesc {
            entity: entity(3),
            ..BodyDesc::dynamic(at(0.0, 2.0, 0.0))
        };
        let b = add(&mut w, &falls, cube(0.5));
        let mut told = [0; 5];
        let mut run = |w: &mut PhysicsWorld, ticks: usize| {
            for _ in 0..ticks {
                w.step(&jobs, DT);
                for e in w.events() {
                    match e {
                        CollisionEvent::ContactBegin { .. } => told[0] += 1,
                        CollisionEvent::ContactEnd { .. } => told[1] += 1,
                        CollisionEvent::TriggerEnter { .. } => told[2] += 1,
                        CollisionEvent::TriggerExit { .. } => told[3] += 1,
                        CollisionEvent::Impact { impulse, .. } => {
                            told[4] += 1;
                            assert!(*impulse > 0.0);
                        }
                        _ => {}
                    }
                }
            }
            told
        };
        assert_eq!(run(&mut w, 120)[..4], [1, 0, 1, 0]);
        match how {
            0 => w.teleport_body(b, at(0.0, 400.0, 0.0), Quat::IDENTITY),
            1 => w.destroy_body(b),
            _ => w.set_velocity(b, vec3(0.0, 300.0, 0.0), Vec3::ZERO),
        }
        .unwrap();
        let told = run(&mut w, 30);
        assert_eq!(told[..4], [1, 1, 1, 1], "{how}");
        assert!(told[4] >= 1);
        let _ = slab;
    }
}

/// Every kind of shape in a heap, on a grid of regions and off it.
fn heap(w: &mut PhysicsWorld) -> Vec<BodyHandle> {
    floor(w);
    let hull = ShapeRef::ConvexHull {
        points: (0..9)
            .map(|i| {
                let (sin, cos) = (i as f32 * 2.4).sin_cos();
                vec3(sin * 0.3, (i as f32 - 4.0) * 0.06, cos * 0.3)
            })
            .collect(),
    };
    let shapes = [
        ShapeRef::sphere(0.25),
        ShapeRef::capsule(0.2, 0.15),
        ShapeRef::cuboid(vec3(0.3, 0.2, 0.25)),
        ShapeRef::Cylinder {
            half_height: 0.25,
            radius: 0.2,
        },
        hull,
    ];
    (0..50)
        .map(|i| {
            let (x, z) = ((i % 5) as f32 * 0.7 - 1.5, (i / 5 % 3) as f32 * 0.7 - 1.0);
            let body = BodyDesc {
                rotation: Quat::from_axis_angle(vec3(0.6, 0.0, 0.8), 0.1 * i as f32),
                ..BodyDesc::dynamic(at(x, 0.5 + (i / 15) as f32 * 0.7, z))
            };
            add(w, &body, shapes[i % 5].clone())
        })
        .collect()
}

fn hashes(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) -> Vec<u64> {
    let mut one = || {
        w.step(jobs, DT);
        w.state_hash()
    };
    (0..ticks).map(|_| one()).collect()
}

/// A block of 1,100 bricks, which is one island and is solved in parts, gives the same bits on any number of cores, and
/// changes nothing for what lies far from it.
#[test]
fn a_big_block_is_the_same_on_any_number_of_cores() {
    const TICKS: usize = 20;
    let made = |has_block: bool| {
        let mut w = world();
        let heap = heap(&mut w);
        for i in 0..if has_block { 1_100 } else { 0 } {
            let (row, x, z) = (i / 110, i / 10 % 11, i % 10);
            let off = 20.0 + 0.125 * (row % 2) as f32;
            let place = at(
                0.52 * x as f32 + off,
                0.2 + 0.4 * row as f32,
                0.52 * z as f32 + off,
            );
            let half = vec3(0.25, 0.2, 0.25);
            let block = add(&mut w, &BodyDesc::dynamic(place), ShapeRef::cuboid(half));
            let push = vec3((i % 7) as f32 - 3.0, 0.0, (i % 5) as f32);
            w.set_velocity(block, push * 0.3, Vec3::ZERO).unwrap();
        }
        (w, heap)
    };
    let places = |w: &PhysicsWorld, heap: &[BodyHandle]| -> Vec<_> {
        heap.iter().map(|b| w.body_pose(*b).unwrap()).collect()
    };
    let (mut without, heap) = made(false);
    run(&mut without, &JobSystem::new(0), TICKS);
    let (mut w, _) = made(true);
    let alone = hashes(&mut w, &JobSystem::new(0), TICKS);
    assert_eq!(places(&w, &heap), places(&without, &heap));
    for cores in [1, 2, 4] {
        let (mut w, _) = made(true);
        assert_eq!(hashes(&mut w, &JobSystem::new(cores), TICKS), alone);
    }
}

/// A full snapshot has all that the step keeps: from it the same world, and another with other things in its
/// memory, go on bit for bit.
#[test]
fn a_full_snapshot_goes_on_bit_for_bit() {
    let grid = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
    for regions in [None, Some(grid)] {
        for ticks in [40, 150] {
            let made = || PhysicsWorld::new(PhysicsWorldDesc { regions, ..desc() }).unwrap();
            let jobs = [0, 3].map(JobSystem::new);
            let mut w = made();
            heap(&mut w);
            hashes(&mut w, &jobs[0], ticks);
            let snapshot = w.snapshot();
            let then = hashes(&mut w, &jobs[0], 60);
            w.restore(&snapshot).unwrap();
            assert_eq!(hashes(&mut w, &jobs[1], 60), then);
            let mut other = made();
            heap(&mut other);
            hashes(&mut other, &jobs[0], 7);
            other.restore(&snapshot).unwrap();
            assert_eq!(hashes(&mut other, &jobs[0], 60), then);
        }
    }
}

/// Neither kind of step reads the other's snapshots.
#[test]
fn the_steps_do_not_share_snapshots() {
    let mut w = world();
    let backend = PhysicsWorldDesc {
        in_house_step: false,
        ..desc()
    };
    let other = PhysicsWorld::new(backend).unwrap();
    assert_eq!(
        w.restore(&other.snapshot()),
        Err(PhysicsError::SnapshotMismatch)
    );
}

/// A tower stands though ticks are of two lengths by turns.
#[test]
fn a_tower_stands_through_uneven_ticks() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: false,
        ..desc()
    })
    .unwrap();
    floor(&mut w);
    let boxes: Vec<_> = (0..5)
        .map(|i| {
            let body = BodyDesc {
                can_sleep: false,
                ..BodyDesc::dynamic(at(0.0, 0.5 + i as f32, 0.0))
            };
            add(&mut w, &body, cube(0.5))
        })
        .collect();
    for t in 0..300 {
        w.step(&jobs, if t % 2 == 0 { DT } else { 2.0 * DT });
    }
    for (i, b) in boxes.iter().enumerate() {
        let off = place(&w, *b) - vec3(0.0, 0.5 + i as f32, 0.0);
        assert!(off.length() < 0.01, "{off:?}");
    }
}

/// What cannot be solved is refused, or leaves the rest as it was.
#[test]
fn what_it_cannot_do_is_refused() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let heavy = |mass| BodyDesc {
        mass: explicit(mass, Vec3::ONE * mass),
        ..BodyDesc::dynamic(at(0.0, 0.5, 0.0))
    };
    assert!(w.create_body(&heavy(1.1e30)).is_err());
    floor(&mut w);
    let mut above = heavy(1e30);
    let one = add(&mut w, &above, cube(0.5));
    above.position = at(0.0, 1.5, 0.0);
    let two = add(&mut w, &above, cube(0.5));
    run(&mut w, &jobs, 120);
    assert!(place(&w, one).y > 0.49 && place(&w, two).y > 1.48);
    let fast = add(&mut w, &BodyDesc::dynamic(at(9.0, 5.0, 0.0)), cube(0.5));
    let speed = vec3(f32::MAX, f32::MAX, 0.0);
    w.set_velocity(fast, speed, speed).unwrap();
    run(&mut w, &jobs, 10);
    let at = place(&w, fast);
    assert!((at.x + at.y + at.z).is_finite(), "{at:?}");
}

/// A ball that rolls slowly against a wall: what the wall pushes with dies away to a number whose inverse is infinite.
#[test]
fn a_ball_lies_by_a_wall() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    floor(&mut w);
    add(&mut w, &BodyDesc::fixed(at(1.0, 0.5, 0.0)), cube(0.5));
    let radius = 0.05 + 194.0 * 0.002;
    let ball = BodyDesc {
        linear_velocity: vec3(0.05 + 7.0 * 0.1, 0.0, 0.0),
        ..BodyDesc::dynamic(at(0.45 - radius, radius, 0.0))
    };
    let b = add(&mut w, &ball, ShapeRef::sphere(radius));
    run(&mut w, &jobs, 120);
    assert!((place(&w, b).x + radius - 0.5).abs() < 0.01);
}

fn with(restitution: f32, friction: f32) -> (PhysicsWorldDesc, PhysicsMaterialId) {
    let mut desc = desc();
    let material = PhysicsMaterial {
        dynamic_friction: friction,
        restitution,
        restitution_combine: CombineMode::Max,
        friction_combine: CombineMode::Min,
        ..PhysicsMaterial::default()
    };
    let material = desc.materials.add(material).unwrap();
    (desc, material)
}

fn made_of(
    w: &mut PhysicsWorld,
    material: PhysicsMaterialId,
    body: &BodyDesc,
    shape: ShapeRef,
) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    let c = ColliderDesc {
        material,
        ..ColliderDesc::new(shape)
    };
    w.attach_collider(b, &c).unwrap();
    b
}

/// A ball struck against one that it touches passes the blow on, as far as they bounce.
#[test]
fn a_struck_ball_passes_the_blow_on() {
    let jobs = JobSystem::new(0);
    for restitution in [0.0, 0.5, 1.0] {
        let (desc, material) = with(restitution, 0.0);
        let mut w = PhysicsWorld::new(desc).unwrap();
        let slab = ShapeRef::cuboid(vec3(50.0, 0.5, 50.0));
        made_of(&mut w, material, &BodyDesc::fixed(at(0.0, -0.5, 0.0)), slab);
        let balls = [0.0, 0.2].map(|x| {
            made_of(
                &mut w,
                material,
                &BodyDesc::dynamic(at(x, 0.1, 0.0)),
                ShapeRef::sphere(0.1),
            )
        });
        run(&mut w, &jobs, 30);
        w.set_velocity(balls[0], vec3(5.0, 0.0, 0.0), Vec3::ZERO)
            .unwrap();
        w.step(&jobs, DT);
        let [a, b] = balls.map(|b| w.body_velocity(b).unwrap().0.x);
        let theory = 2.5 * (1.0 + restitution);
        assert!(
            (b - theory).abs() < 0.05 && (a + b - 5.0).abs() < 0.05,
            "{restitution}: {a} {b}"
        );
    }
}

/// And a stack of things that bounce still stands under a push on every tick.
#[test]
fn a_bouncy_stack_stands_under_a_load() {
    let jobs = JobSystem::new(0);
    let (desc, material) = with(0.5, 0.6);
    let mut w = PhysicsWorld::new(desc).unwrap();
    floor(&mut w);
    let boxes: Vec<_> = (0..3)
        .map(|i| {
            made_of(
                &mut w,
                material,
                &BodyDesc::dynamic(at(0.0, 0.5 + i as f32, 0.0)),
                cube(0.5),
            )
        })
        .collect();
    let mass = w.mass(boxes[2]).unwrap();
    run(&mut w, &jobs, 60);
    for _ in 0..300 {
        let p = w.body_pose(boxes[2]).unwrap().0;
        w.apply_impulse(boxes[2], vec3(0.0, -30.0 * 9.81 * mass * DT as f32, 0.0), p)
            .unwrap();
        w.step(&jobs, DT);
    }
    let p = place(&w, boxes[2]) - vec3(0.0, 2.5, 0.0);
    assert!(p.length() < 0.03, "{p:?}");
}

/// A tick of next to no time leaves impulses that say nothing of a longer one's.
#[test]
fn a_tiny_tick_throws_nothing() {
    let jobs = JobSystem::new(0);
    for tiny in [1e-3, 1e-4, 1e-6, 1e-9] {
        for every in [2, 20] {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: false,
                ..desc()
            })
            .unwrap();
            floor(&mut w);
            let boxes: Vec<_> = (0..5)
                .map(|i| {
                    let body = BodyDesc {
                        can_sleep: false,
                        ..BodyDesc::dynamic(at(0.0, 0.5 + i as f32, 0.0))
                    };
                    add(&mut w, &body, cube(0.5))
                })
                .collect();
            for t in 0..300 {
                w.step(&jobs, if t % every == 0 { tiny } else { DT });
                for b in &boxes {
                    let v = w.body_velocity(*b).unwrap().0.length();
                    assert!(v < 0.2, "{tiny} every {every}: {v} m/s");
                }
            }
        }
    }
}

/// A box that slides along another as it knocks into it is slowed by the friction of the whole knock, wherever in the tick
/// they meet, and whether the other gives way or is driven. Without bounce.
#[test]
fn a_knock_rubs_by_how_hard_it_is() {
    let jobs = JobSystem::new(0);
    for is_driven in [false, true] {
        for along in [1.0, 5.0] {
            for start in 0..16 {
                let (mut desc, material) = with(0.0, 0.3);
                desc.gravity = Vec3::ZERO;
                let mut w = PhysicsWorld::new(desc).unwrap();
                let shape = || ShapeRef::cuboid(vec3(0.9, 0.5, 2.0));
                let place = at(1.801 + 0.001 * start as f32, 0.0, 0.0);
                let other = match is_driven {
                    true => BodyDesc::kinematic(place),
                    false => BodyDesc::dynamic(place),
                };
                made_of(&mut w, material, &other, shape());
                let b = made_of(
                    &mut w,
                    material,
                    &BodyDesc::dynamic(at(0.0, 0.0, 0.0)),
                    shape(),
                );
                w.set_velocity(b, vec3(1.0, 0.0, along), Vec3::ZERO)
                    .unwrap();
                run(&mut w, &jobs, 3);
                let (v, _) = w.body_velocity(b).unwrap();
                let share = (along - v.z) / (1.0 - v.x);
                assert!(
                    (share - 0.3).abs() < 0.03,
                    "driven {is_driven}, {along} m/s, start {start}: {share}"
                );
            }
        }
    }
}

/// Four bricks on each other, 2 m high and 0.4 m thick, pushed at the top so that they rock from edge to edge as one. The knocks take little
/// from it, and the brake on what rocks has it asleep within 4 s, where it took up to 6.6 (PHYS-78).
#[test]
fn a_tall_stack_stops_swaying() {
    let jobs = JobSystem::new(0);
    for i in 0..if cfg!(debug_assertions) { 3 } else { 30 } {
        let mut w = world();
        floor(&mut w);
        let r = |k: usize| ((k * 7919 + i * 104_729 + 13) % 1000) as f32 / 1000.0 - 0.5;
        let bricks: Vec<_> = (0..4)
            .map(|k| {
                let y = 0.25 + 0.5 * k as f32;
                let body = BodyDesc::dynamic(at(0.2 * r(k), y, 0.1 * r(k + 50)));
                add(&mut w, &body, ShapeRef::cuboid(vec3(0.5, 0.25, 0.2)))
            })
            .collect();
        run(&mut w, &jobs, 5);
        let spin = 0.3 * (1.0 + 0.5 * r(77));
        for (k, b) in bricks.iter().enumerate() {
            let y = 0.25 + 0.5 * k as f32;
            w.set_velocity(*b, vec3(0.0, 0.0, spin * y), vec3(spin, 0.0, 0.0))
                .unwrap();
        }
        run(&mut w, &jobs, 240);
        for b in &bricks {
            assert_eq!(w.is_sleeping(*b), Some(true), "{i}");
        }
        assert!(place(&w, bricks[3]).y > 1.7, "{i} fell");
    }
}

/// `rolling_resistance` stops a ball where the reckoning says so, and at 0 lets it go on at its speed.
#[test]
fn a_ball_rolls_as_far_as_the_world_says() {
    let jobs = JobSystem::new(0);
    let far = |rolling_resistance: f32| {
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            rolling_resistance,
            ..world().desc().clone()
        })
        .unwrap();
        floor(&mut w);
        let b = roll(&mut w, Round::Ball, 0.25, 1.0);
        run(&mut w, &jobs, 600);
        (place(&w, b).x, w.body_velocity(b).unwrap().0.x)
    };
    let (x, v) = far(0.0);
    assert!((x - 10.0).abs() < 0.01 && (v - 1.0).abs() < 1e-3, "{x} {v}");
    // By 5/7 of the resistance times g, from 1 m/s.
    let (x, v) = far(0.05);
    let expected = 0.5 / (0.05 * 9.81 / 1.4);
    assert!(
        (x / expected - 1.0).abs() < 0.02 && v.abs() < 1e-3,
        "{x} for {expected}, {v}"
    );
}

/// A material's own rolling resistance holds where the other has none, and the greater of two, whichever of the pair is which and on a
/// batch too. One that has none leaves the world's.
#[test]
fn a_ball_rolls_as_far_as_the_materials_say() {
    let jobs = JobSystem::new(0);
    let far = |ball: Option<f32>, ground: Option<f32>, is_batch: bool, is_first: bool| {
        let mut desc = world().desc().clone();
        let [ball, ground] = [ball, ground].map(|rolling_resistance| {
            let of = PhysicsMaterial {
                rolling_resistance,
                ..PhysicsMaterial::default()
            };
            desc.materials.add(of).unwrap()
        });
        let mut w = PhysicsWorld::new(desc).unwrap();
        let slab = ShapeRef::cuboid(vec3(50.0, 0.5, 50.0));
        let under = at(0.0, -0.5, 0.0);
        let lay = |w: &mut PhysicsWorld| match is_batch {
            true => {
                let data = StaticBatchData {
                    parts: vec![StaticBatchPart {
                        shape: PartShape::Cuboid([50.0, 0.5, 50.0]),
                        translation: [0.0, -0.5, 0.0],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        material: ground.0,
                        layer: 0,
                        user_tag: 0,
                    }],
                    ..StaticBatchData::default()
                };
                let made = PreparedStaticBatch::prepare(&data, None).unwrap();
                w.insert_static_batch(&made).unwrap();
            }
            false => {
                made_of(w, ground, &BodyDesc::fixed(under), slab.clone());
            }
        };
        if !is_first {
            lay(&mut w);
        }
        let body = BodyDesc {
            linear_velocity: vec3(1.0, 0.0, 0.0),
            angular_velocity: vec3(0.0, 0.0, -4.0),
            linear_damping: 0.0,
            angular_damping: 0.0,
            can_sleep: false,
            ..BodyDesc::dynamic(at(0.0, 0.25, 0.0))
        };
        let b = made_of(&mut w, ball, &body, ShapeRef::sphere(0.25));
        if is_first {
            lay(&mut w);
        }
        run(&mut w, &jobs, 120);
        // Another world goes on from there as this one does.
        let kept = w.snapshot();
        run(&mut w, &jobs, 600);
        let there = place(&w, b);
        w.restore(&kept).unwrap();
        run(&mut w, &jobs, 600);
        assert_eq!(place(&w, b), there);
        there.x
    };
    for is_batch in [false, true] {
        for is_first in [false, true] {
            for (ball, ground, holds) in [
                (None, Some(0.05), 0.05),
                (Some(0.05), None, 0.05),
                (Some(0.02), Some(0.05), 0.05),
                (Some(0.05), Some(0.02), 0.05),
                (Some(0.001), None, 0.001),
                (None, Some(0.001), 0.001),
                (Some(0.0), None, 0.0),
                (None, None, 0.01),
            ] {
                let x = far(ball, ground, is_batch, is_first);
                let slows = holds * 9.81 / 1.4;
                // It has stopped, or is 12 s on its way.
                let t = (1.0_f32 / slows).min(12.0);
                let expected = t - 0.5 * slows * t * t;
                assert!(
                    (x / expected - 1.0).abs() < 0.02,
                    "{x} for {expected}: {ball:?} on {ground:?}, {is_batch} {is_first}"
                );
            }
        }
    }
}
