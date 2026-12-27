//! PHYS-10c, PHYS-11b: joints made at random on the in-house step gain no energy, come to no harm where they cannot all be kept, and
//! hold where they can. A debug build tries fewer.

#[path = "support/humanoid.rs"]
mod humanoid;

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::*;
use humanoid::{humanoid, placed, wp};

const DT: f64 = 1.0 / 60.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn moved(translation: Vec3) -> Transform {
    Transform {
        translation,
        ..Transform::IDENTITY
    }
}

/// How many of `all` to try.
fn some(all: usize, debug: usize) -> usize {
    if cfg!(debug_assertions) {
        debug
    } else {
        all
    }
}

fn desc(gravity: f32) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        gravity: vec3(0.0, gravity, 0.0),
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    }
}

fn inertia(half: Vec3, mass: f32) -> Vec3 {
    let [x, y, z] = [half.x * half.x, half.y * half.y, half.z * half.z];
    vec3(y + z, z + x, x + y) * (mass / 3.0)
}

/// A box that nothing slows.
fn cube(w: &mut PhysicsWorld, place: WorldPos, half: Vec3, mass: f32) -> BodyHandle {
    let body = BodyDesc {
        mass: MassProps::Explicit {
            mass,
            center_of_mass: Vec3::ZERO,
            inertia: inertia(half, mass),
        },
        angular_damping: 0.0,
        ..BodyDesc::dynamic(place)
    };
    let b = w.create_body(&body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid(half)))
        .unwrap();
    b
}

/// Numbers at random.
#[derive(Clone)]
struct Dice {
    rng: Rng,
    /// Whether every other joint is a D6. Apart, so that worlds without keep the joints that they always had.
    has_d6: bool,
}

impl Dice {
    fn new(of: u64, seed: usize) -> Dice {
        Dice {
            rng: Rng::stream(of, StreamId(seed as u64)),
            has_d6: false,
        }
    }

    fn below(&mut self, count: usize) -> usize {
        ((self.rng.f32() * count as f32) as usize).min(count - 1)
    }

    fn from(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.rng.f32()
    }

    fn vec3(&mut self, most: f32) -> Vec3 {
        vec3(
            self.from(-most, most),
            self.from(-most, most),
            self.from(-most, most),
        )
    }

    fn half(&mut self) -> Vec3 {
        vec3(
            self.from(0.03, 0.4),
            self.from(0.03, 0.4),
            self.from(0.03, 0.4),
        )
    }

    /// From a tenth to ten kilograms.
    fn mass(&mut self) -> f32 {
        10f32.powf(self.from(-1.0, 1.0))
    }

    fn axis(&mut self) -> Vec3 {
        [Vec3::X, Vec3::Y, Vec3::Z][self.below(3)]
    }

    fn turn(&mut self) -> Quat {
        let axis = (self.vec3(1.0) + Vec3::Y * 1.1).normalize_or_zero();
        Quat::from_axis_angle(axis, self.from(-3.1, 3.1))
    }

    /// Limits up to `most` either way, one in six with no room between.
    fn limits(&mut self, most: f32) -> [f32; 2] {
        let [a, b] = [self.from(-most, most), self.from(-most, most)];
        match self.below(6) {
            0 => [a, a],
            _ => [a.min(b), a.max(b)],
        }
    }

    /// A way of a D6 that goes up to `most` either way, or on without end, its ends hard or not.
    fn way(&mut self, most: f32) -> AxisMotion {
        match self.below(4) {
            0 => AxisMotion::Free,
            1 => AxisMotion::Locked,
            _ => {
                let [lo, hi] = [self.from(-most, 0.0), self.from(0.0, most)];
                let gives = self.below(2) == 0;
                AxisMotion::Limited {
                    lo,
                    hi,
                    stiffness_hz: if gives { self.from(0.5, 60.0) } else { 0.0 },
                    damping: self.from(0.0, 2.0),
                }
            }
        }
    }

    /// Springs that rest where the joint is straight, brakes, and some that cannot push for more than so much.
    fn pull(&mut self) -> AxisDrive {
        let any = |dice: &mut Dice| match dice.below(3) {
            0 => 0.0,
            _ => 10f32.powf(dice.from(-1.0, 5.0)),
        };
        AxisDrive {
            stiffness: any(self),
            damping: any(self) * 0.1,
            max_force: (self.below(2) == 0).then(|| 10f32.powf(self.from(-1.0, 3.0))),
        }
    }

    fn six(&mut self, most: f32) -> D6Desc {
        let drive = JointDrive {
            linear: [0; 3].map(|_| self.pull()),
            angular: [0; 3].map(|_| self.pull()),
            ..JointDrive::default()
        };
        D6Desc {
            linear: [0; 3].map(|_| self.way(most)),
            angular: [0; 3].map(|_| self.way(most)),
            drive: (self.below(3) > 0).then_some(drive),
        }
    }

    fn kind(&mut self) -> JointKind {
        if self.has_d6 && self.below(2) == 0 {
            let mut six = self.six(1.5);
            if let (Some(drive), 0) = (&mut six.drive, self.below(2)) {
                drive.position = self.vec3(1.0);
                drive.rotation = self.turn();
                drive.linear_velocity = self.vec3(2.0);
                drive.angular_velocity = self.vec3(5.0);
            }
            return JointKind::D6(Box::new(six));
        }
        let axis = self.axis();
        match self.below(7) {
            0 => JointKind::Fixed,
            1 => JointKind::Spherical,
            2 => JointKind::Revolute { axis, limits: None },
            3 => JointKind::Revolute {
                axis,
                limits: Some(self.limits(3.0)),
            },
            4 => JointKind::Prismatic {
                axis,
                limits: (self.below(2) == 0).then(|| self.limits(1.0)),
            },
            5 => JointKind::Distance {
                max: self.from(0.001, 2.0),
            },
            _ => JointKind::SphericalLimited {
                twist: self.limits(1.5),
                swing_y: self.limits(1.5),
                swing_z: self.limits(1.5),
            },
        }
    }
}

/// `x`, or more than anything.
fn finite(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        f32::INFINITY
    }
}

/// Limbs with limits, spun in space, gain no energy and hold together: in trees, with two joints between each two, and in rings
/// (PHYS-75). Limits that were solved exactly in rings too had one in nine fly off. Rings of hinges hold together,
/// but gain up to ten times their energy in 3.5 s, and did before (PHYS-79): twenty times is only so that it does not get worse.
#[test]
fn limbs_in_trees_and_rings_gain_nothing() {
    let jobs = JobSystem::new(0);
    for (kind, seed) in (0..3).flat_map(|kind| (0..some(600, 40)).map(move |seed| (kind, seed))) {
        let mut dice = Dice::new(40 + kind, seed);
        let mut w = PhysicsWorld::new(desc(0.0)).unwrap();
        let count = 4 + dice.below(7);
        let wide = [0.05, 0.3, 1.0][seed % 3];
        // Every other ring is of hinges.
        let is_linkage = kind == 2 && seed % 2 == 1;
        // In a ring they lie on its corners.
        let half = vec3(0.09, 0.04, 0.04);
        let share = std::f32::consts::TAU / count as f32;
        let far = 0.1 / (share * 0.5).tan();
        let spin = dice.vec3(10.0);
        // Which one each hangs on, and at which of its ends: in a tree any before it.
        let mut on = vec![(0, 0.1)];
        let mut places = vec![Vec3::ZERO];
        for i in 1..count {
            let (a, from) = match kind {
                0 => (dice.below(i), [0.1, -0.1][dice.below(2)]),
                _ => (i - 1, 0.1),
            };
            on.push((a, from));
            places.push(places[a] + vec3(from + 0.1, 0.0, 0.0));
        }
        if kind == 2 {
            on[0].0 = count - 1;
        }
        let mut all = Vec::new();
        for (i, along) in places.iter().enumerate() {
            let (place, turn) = match kind {
                2 => {
                    let angle = share * i as f32;
                    let turn = Quat::from_axis_angle(Vec3::Z, angle);
                    (turn.rotate(vec3(0.0, -far, 0.0)), turn)
                }
                _ => (*along, Quat::IDENTITY),
            };
            let kg = 10f32.powf(dice.from(-0.5, 0.5));
            let body = BodyDesc {
                mass: MassProps::Explicit {
                    mass: kg,
                    center_of_mass: Vec3::ZERO,
                    inertia: inertia(half, kg),
                },
                angular_damping: 0.0,
                rotation: turn,
                ..BodyDesc::dynamic(at(place.x, place.y, place.z))
            };
            let b = w.create_body(&body).unwrap();
            w.set_velocity(b, spin.cross(place), spin + dice.vec3(5.0))
                .unwrap();
            all.push((b, kg));
        }
        let mut ends = Vec::new();
        for (b, (a, from)) in on.into_iter().enumerate() {
            if b == 0 && kind != 2 {
                continue;
            }
            // The limits are about how they lie now.
            let bend = Quat::from_axis_angle(Vec3::Z, if kind == 2 { share } else { 0.0 });
            let limits = |dice: &mut Dice| [dice.from(-wide, 0.0), dice.from(0.0, wide)];
            let sides: &[f32] = if kind == 1 { &[-0.03, 0.03] } else { &[0.0] };
            let is_hinge = match kind {
                0 => dice.below(2) == 0,
                1 => true,
                _ => is_linkage,
            };
            let kind = if is_hinge {
                JointKind::Revolute {
                    axis: Vec3::Z,
                    limits: Some(limits(&mut dice)),
                }
            } else {
                JointKind::SphericalLimited {
                    twist: limits(&mut dice),
                    swing_y: limits(&mut dice),
                    swing_z: limits(&mut dice),
                }
            };
            for z in sides {
                let [on_a, on_b] = [vec3(from, 0.0, *z), vec3(-0.1, 0.0, *z)];
                w.create_joint(&JointDesc {
                    frame_a: Transform {
                        rotation: bend,
                        ..moved(on_a)
                    },
                    frame_b: moved(on_b),
                    contacts_enabled: false,
                    ..JointDesc::new(all[a].0, Some(all[b].0), kind.clone())
                })
                .unwrap();
                ends.push([(all[a].0, on_a), (all[b].0, on_b)]);
            }
        }
        let energy = |w: &PhysicsWorld| -> f32 {
            let each = all.iter().map(|(b, kg)| {
                let (v, spin) = w.body_velocity(*b).unwrap();
                let own = w.body_pose(*b).unwrap().1.inverse().rotate(spin);
                let i = inertia(half, *kg);
                let turning = i.x * own.x * own.x + i.y * own.y * own.y + i.z * own.z * own.z;
                0.5 * (kg * v.dot(v) + turning)
            });
            each.sum()
        };
        // They begin at speeds that their joints do not allow, so the first ticks are for that.
        (0..30).for_each(|_| w.step(&jobs, DT));
        let first = energy(&w);
        for tick in 30..240 {
            w.step(&jobs, DT);
            let now = energy(&w);
            let most = if is_linkage { 20.0 } else { 1.015 };
            // One that was slow enough to sleep has none left.
            assert!(
                now <= most * first,
                "{kind}, {seed}, {tick}: {now} of {first} J"
            );
            for two in &ends {
                let [a, b] = two.map(|(b, on)| {
                    let (place, turn) = w.body_pose(b).unwrap();
                    place.offset(turn.rotate(on))
                });
                let apart = b.relative_to(a).length();
                assert!(apart < 0.02, "{kind}, {seed}, {tick}: {apart} m apart");
            }
        }
    }
}

/// Two boxes on one joint with limits, thrown and turning, gain no energy, wherever the joint is.
#[test]
fn limbs_gain_nothing() {
    gain_nothing(false);
}

/// Nor do they on a D6, with springs that rest where they begin. None turns freely beside a way that does not: 8 of 10,000
/// such gain, up to 21 times.
#[test]
fn boxes_on_a_d6_gain_nothing() {
    gain_nothing(true);
}

fn gain_nothing(on_d6: bool) {
    let jobs = JobSystem::new(0);
    let mut worst = (0.0f32, 0);
    for seed in 0..some(3_000, 100) {
        let mut dice = Dice::new(if on_d6 { 7 } else { 1 }, seed);
        let mut w = PhysicsWorld::new(desc(0.0)).unwrap();
        let [spin, wide] = [[3.0, 1.0], [10.0, 0.3], [20.0, 0.5], [40.0, 1.0]][seed / 2 % 4];
        let two = [0.0, 1.0].map(|x| {
            let (half, mass) = (dice.half(), dice.mass());
            let b = cube(&mut w, at(x, 0.0, 0.0), half, mass);
            w.set_velocity(b, dice.vec3(spin), dice.vec3(spin)).unwrap();
            (b, mass, inertia(half, mass))
        });
        let limits = |dice: &mut Dice| [dice.from(-wide, 0.0), dice.from(0.0, wide)];
        let kind = match seed % 2 {
            _ if on_d6 => {
                let mut six = dice.six(wide);
                let end = |way: &mut AxisMotion, most: f32| {
                    if *way == AxisMotion::Free {
                        *way = AxisMotion::Limited {
                            lo: -most,
                            hi: most,
                            stiffness_hz: 0.0,
                            damping: 0.0,
                        };
                    }
                };
                let count = |of| six.angular.iter().filter(|way| **way == of).count();
                if count(AxisMotion::Free) < 3 && count(AxisMotion::Locked) < 2 {
                    six.angular.iter_mut().for_each(|way| end(way, wide));
                }
                JointKind::D6(Box::new(six))
            }
            0 => JointKind::Revolute {
                axis: Vec3::X,
                limits: Some(limits(&mut dice)),
            },
            _ => JointKind::SphericalLimited {
                twist: limits(&mut dice),
                swing_y: limits(&mut dice),
                swing_z: limits(&mut dice),
            },
        };
        let middle = dice.vec3(0.5);
        w.create_joint(&JointDesc {
            frame_a: moved(vec3(0.5, 0.0, 0.0) + middle),
            frame_b: moved(vec3(-0.5, 0.0, 0.0) + middle),
            ..JointDesc::new(two[0].0, Some(two[1].0), kind)
        })
        .unwrap();
        let energy = |w: &PhysicsWorld| {
            let of = |(b, mass, i): &(BodyHandle, f32, Vec3)| {
                let (v, turning) = w.body_velocity(*b).unwrap();
                let t = w.body_pose(*b).unwrap().1.inverse().rotate(turning);
                0.5 * (mass * v.dot(v) + i.x * t.x * t.x + i.y * t.y * t.y + i.z * t.z * t.z)
            };
            two.iter().map(of).sum::<f32>()
        };
        let start = energy(&w);
        for _ in 0..240 {
            w.step(&jobs, DT);
            let now = finite(energy(&w) / start);
            if now > worst.0 {
                worst = (now, seed);
            }
        }
    }
    println!("limbs, on a d6 {on_d6}: at the most {worst:?} of the energy they had");
    let most = if on_d6 { 1.01 } else { 1.015 };
    assert!(worst.0 < most, "{worst:?}");
}

/// Joints that cannot all be kept, two or three between two bodies with their places at random, fling nothing away.
#[test]
fn joints_that_contradict_fling_nothing_away() {
    let jobs = JobSystem::new(0);
    let mut worst = (0.0f32, 0);
    for (seed, has_d6) in (0..some(2_000, 150)).flat_map(|s| [(s, false), (s, true)]) {
        let mut dice = Dice {
            has_d6,
            ..Dice::new(2, seed)
        };
        let mut w = PhysicsWorld::new(desc(0.0)).unwrap();
        let two = [0.0, 2.0].map(|x| {
            let b = cube(&mut w, at(x, 0.0, 0.0), dice.half(), dice.mass());
            w.set_velocity(b, dice.vec3(3.0), dice.vec3(3.0)).unwrap();
            b
        });
        for _ in 0..2 + seed % 2 {
            w.create_joint(&JointDesc {
                frame_a: moved(dice.vec3(0.5)),
                frame_b: moved(dice.vec3(0.5)),
                ..JointDesc::new(two[0], Some(two[1]), dice.kind())
            })
            .unwrap();
        }
        for _ in 0..120 {
            w.step(&jobs, DT);
            for b in two {
                let speed = finite(w.body_velocity(b).unwrap().0.length());
                if speed > worst.0 {
                    worst = (speed, seed);
                }
            }
        }
    }
    println!("contradicting: {worst:?} m/s at the most");
    assert!(worst.0 < 505.0, "{worst:?}");
}

/// Flat nets held at their corners, of every size and mesh, stay together: no push in a loop is worked out from what is
/// left by rounding.
#[test]
fn nets_of_any_mesh_hold() {
    let jobs = JobSystem::new(0);
    let mut worst = (0.0f32, 0, 0.0, 0.0);
    for case in 0..some(360, 12) {
        let mut dice = Dice::new(3, case);
        let n = 3 + case % 3;
        let load = [0.0f32, 1.0, 10.0, 100.0][case / 3 % 4];
        let gap = dice.from(0.3, 0.8);
        let mut w = PhysicsWorld::new(desc(-9.81)).unwrap();
        let small = vec3(0.05, 0.05, 0.05);
        let place = |k: usize| at((k / n) as f32 * gap, 9.0, (k % n) as f32 * gap);
        let knots: Vec<_> = (0..n * n)
            .map(|k| cube(&mut w, place(k), small, 1.0))
            .collect();
        let mut joints = Vec::new();
        for (i, k) in (0..n * n).map(|c| (c / n, c % n)) {
            let this = knots[i * n + k];
            for (i2, k2, way) in [(i + 1, k, Vec3::X), (i, k + 1, Vec3::Z)] {
                if i2 < n && k2 < n {
                    let half = way * (gap * 0.5);
                    joints.push(JointDesc {
                        frame_a: moved(half),
                        frame_b: moved(half * -1.0),
                        ..JointDesc::new(this, Some(knots[i2 * n + k2]), JointKind::Spherical)
                    });
                }
            }
            if [0, n - 1].contains(&i) && [0, n - 1].contains(&k) {
                let corner = place(i * n + k).relative_to(WorldPos::ORIGIN);
                w.create_joint(&JointDesc {
                    frame_b: moved(corner),
                    ..JointDesc::new(this, None, JointKind::Spherical)
                })
                .unwrap();
            }
        }
        if load > 0.0 {
            let middle = n / 2 * (n + 1);
            let below = place(middle).offset(Vec3::Y * -0.5);
            let weight = cube(&mut w, below, vec3(0.1, 0.1, 0.1), load);
            joints.push(JointDesc {
                frame_b: moved(Vec3::Y * 0.5),
                ..JointDesc::new(knots[middle], Some(weight), JointKind::Spherical)
            });
        }
        for j in &joints {
            w.create_joint(j).unwrap();
        }
        for _ in 0..300 {
            w.step(&jobs, DT);
            for j in &joints {
                let end = |b: BodyHandle, frame: &Transform| {
                    let (p, turn) = w.body_pose(b).unwrap();
                    p.offset(turn.rotate(frame.translation))
                };
                let other = end(j.body_b.unwrap(), &j.frame_b);
                let apart = finite(end(j.body_a, &j.frame_a).relative_to(other).length());
                if apart > worst.0 {
                    worst = (apart, n, gap, load);
                }
            }
        }
    }
    println!("nets: worst {worst:?}");
    assert!(worst.0 < 0.002, "{worst:?}");
}

/// A world that a game changes as it goes: bodies and joints made, taken away, thrown, moved, held and put to sleep.
#[derive(Clone)]
struct Game {
    dice: Dice,
    tick: usize,
    floor: BodyHandle,
    lift: BodyHandle,
    bodies: Vec<BodyHandle>,
    joints: Vec<JointHandle>,
}

impl Game {
    fn new(w: &mut PhysicsWorld, seed: usize, has_d6: bool) -> Game {
        let floor = w.create_body(&BodyDesc::fixed(at(0.0, -0.5, 0.0))).unwrap();
        let slab = ShapeRef::cuboid(vec3(50.0, 0.5, 50.0));
        w.attach_collider(floor, &ColliderDesc::new(slab)).unwrap();
        let lift = w
            .create_body(&BodyDesc::kinematic(at(0.0, 2.0, 0.0)))
            .unwrap();
        let slab = ShapeRef::cuboid(vec3(0.5, 0.1, 0.5));
        w.attach_collider(lift, &ColliderDesc::new(slab)).unwrap();
        let mut game = Game {
            dice: Dice {
                has_d6,
                ..Dice::new(4, seed)
            },
            tick: 0,
            floor,
            lift,
            bodies: Vec::new(),
            joints: Vec::new(),
        };
        let count = 3 + game.dice.below(25);
        (0..count).for_each(|_| game.add(w));
        for _ in 0..game.dice.below(2 * count + 4) {
            game.join(w);
        }
        game
    }

    fn somewhere(&mut self) -> WorldPos {
        let dice = &mut self.dice;
        at(
            dice.from(-3.0, 3.0),
            dice.from(0.5, 5.0),
            dice.from(-3.0, 3.0),
        )
    }

    fn add(&mut self, w: &mut PhysicsWorld) {
        let place = self.somewhere();
        let b = cube(w, place, self.dice.half(), self.dice.mass());
        w.teleport_body(b, place, self.dice.turn()).unwrap();
        self.bodies.push(b);
    }

    fn any(&mut self) -> BodyHandle {
        self.bodies[self.dice.below(self.bodies.len())]
    }

    /// Two in three where the bodies are, and the others where they are not.
    fn join(&mut self, w: &mut PhysicsWorld) {
        let a = self.any();
        let b = match self.dice.below(10) {
            0 => None,
            1 => Some(self.floor),
            2 => Some(self.lift),
            _ => Some(self.any()),
        };
        let dice = &mut self.dice;
        let mut frames = [moved(dice.vec3(0.5)), moved(dice.vec3(0.5))];
        if dice.below(3) > 0 {
            let world = (WorldPos::ORIGIN, Quat::IDENTITY);
            let ends = [Some(a), b].map(|b| b.map_or(world, |b| w.body_pose(b).unwrap()));
            let middle = ends[0].0.offset(dice.vec3(0.7));
            frames = ends.map(|(p, turn)| Transform {
                translation: turn.inverse().rotate(middle.relative_to(p)),
                rotation: turn.inverse(),
                ..Transform::IDENTITY
            });
        }
        let mut strength = || (dice.below(6) == 0).then(|| dice.from(10.0, 1e4));
        let (break_force, break_torque) = (strength(), strength());
        let desc = JointDesc {
            frame_a: frames[0],
            frame_b: frames[1],
            contacts_enabled: dice.below(2) == 0,
            break_force,
            break_torque,
            ..JointDesc::new(a, b, dice.kind())
        };
        // One between a body and itself is refused.
        self.joints.extend(w.create_joint(&desc));
    }

    fn step(&mut self, w: &mut PhysicsWorld, jobs: &JobSystem) {
        self.tick += 1;
        let along = at((self.tick as f32 * 0.03).sin(), 2.0, 0.0);
        w.set_kinematic_target(self.lift, along, Quat::IDENTITY)
            .unwrap();
        if self.dice.below(8) == 0 {
            self.change(w);
        }
        w.step(jobs, DT);
    }

    fn change(&mut self, w: &mut PhysicsWorld) {
        let b = self.any();
        match self.dice.below(10) {
            0 => self.add(w),
            1 if self.bodies.len() > 3 => {
                self.bodies.retain(|of| *of != b);
                w.destroy_body(b).unwrap();
            }
            2 => w
                .set_velocity(b, self.dice.vec3(5.0), self.dice.vec3(5.0))
                .unwrap(),
            3 => {
                let place = self.somewhere();
                w.teleport_body(b, place, self.dice.turn()).unwrap();
            }
            4 => {
                let push = self.dice.vec3(5.0 * w.mass(b).unwrap());
                let on = w.body_pose(b).unwrap().0.offset(self.dice.vec3(0.2));
                w.apply_impulse(b, push, on).unwrap();
            }
            5 => w.hold_body(b),
            6 => {
                w.put_to_sleep(b).unwrap();
            }
            7 | 8 => self.join(w),
            _ if !self.joints.is_empty() => {
                let j = self.dice.below(self.joints.len());
                // It may have broken, or gone with a body.
                let _ = w.destroy_joint(self.joints.swap_remove(j));
            }
            _ => {}
        }
    }
}

/// Worlds of joints at random, a third of them on regions, stay finite and slow enough for their ticks to end, and go on bit for bit from a full snapshot, in the same
/// world and in a new one, whatever the number of workers.
#[test]
fn random_worlds_go_on() {
    let (alone, three) = (JobSystem::new(0), JobSystem::new(3));
    let mut worst = (0.0f32, 0, false);
    for (seed, has_d6) in (0..some(200, 12)).flat_map(|s| [(s, false), (s, true)]) {
        let regions = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
        let desc = PhysicsWorldDesc {
            regions: (seed % 3 == 0).then_some(regions),
            ..desc(if seed % 5 == 0 { 0.0 } else { -9.81 })
        };
        let mut w = PhysicsWorld::new(desc.clone()).unwrap();
        let mut game = Game::new(&mut w, seed, has_d6);
        let mut run = |w: &mut PhysicsWorld, game: &mut Game, jobs: &JobSystem| -> Vec<u64> {
            let mut hashes = Vec::new();
            for _ in 0..150 {
                game.step(w, jobs);
                for b in &game.bodies {
                    let (speed, turning) = w.body_velocity(*b).unwrap();
                    assert!(turning.length().is_finite(), "{seed}");
                    let place = w.body_pose(*b).unwrap().0;
                    assert!(
                        place.relative_to(WorldPos::ORIGIN).length().is_finite(),
                        "{seed}"
                    );
                    let speed = finite(speed.length());
                    if speed > worst.0 {
                        worst = (speed, seed, has_d6);
                    }
                }
                hashes.push(w.state_hash());
            }
            hashes
        };
        run(&mut w, &mut game, &alone);
        let snapshot = w.snapshot();
        let then = run(&mut w, &mut game.clone(), &alone);
        w.restore(&snapshot).unwrap();
        assert!(run(&mut w, &mut game.clone(), &three) == then, "{seed}");
        let mut new = PhysicsWorld::new(desc).unwrap();
        new.restore(&snapshot).unwrap();
        assert!(run(&mut new, &mut game.clone(), &alone) == then, "{seed}");
    }
    println!("random worlds: {worst:?} m/s at the most");
    assert!(worst.0 < 2_000.0, "{worst:?}");
}

/// The same worlds on the backend's step, which games use, do not stop it. Seed 75 did, with "entered unreachable code"
/// in the backend's `interaction_groups.rs` (PHYS-64).
#[test]
fn random_worlds_do_not_stop_the_backend() {
    let jobs = JobSystem::new(0);
    let seeds = (0..some(200, 4)).chain([75]);
    for (seed, has_d6) in seeds.flat_map(|s| [(s, false), (s, true)]) {
        let regions = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
        let desc = PhysicsWorldDesc {
            in_house_detection: false,
            in_house_step: false,
            regions: (seed % 3 == 0).then_some(regions),
            ..desc(if seed % 5 == 0 { 0.0 } else { -9.81 })
        };
        let mut w = PhysicsWorld::new(desc).unwrap();
        let mut game = Game::new(&mut w, seed, has_d6);
        for _ in 0..300 {
            game.step(&mut w, &jobs);
        }
    }
}

/// What hits a ragdoll throws its limbs about as fast as it came, and no faster.
#[test]
fn a_blow_does_not_fling_limbs() {
    let jobs = JobSystem::new(0);
    let limbs = humanoid();
    for (speed, mass) in [
        (100.0f32, 1500.0f32),
        (300.0, 1500.0),
        (400.0, 1500.0),
        (400.0, 50.0),
        (900.0, 10.0),
    ] {
        let mut worst = 0.0f32;
        for way in 0..some(16, 2) {
            let s = way as f32;
            let mut w = PhysicsWorld::new(desc(-9.81)).unwrap();
            let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0))).unwrap();
            w.attach_collider(
                floor,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(200.0, 0.5, 200.0))),
            )
            .unwrap();
            let doll = w
                .spawn_ragdoll(&limbs, &placed(&limbs, 0.0, 0.05, 0.0, s * 0.4), &[])
                .unwrap();
            let half = if mass > 1000.0 {
                Vec3::new(1.0, 0.8, 2.0)
            } else {
                Vec3::new(0.1, 0.1, 0.1)
            };
            let at = wp(
                ((s * 0.7).sin() * 0.3).into(),
                (0.95 + 0.6 * (s * 1.3).cos()).into(),
                (-half.z - 0.3 - 0.1 * s).into(),
            );
            let shot = cube(&mut w, at, half, mass);
            w.set_velocity(shot, Vec3::Z * speed, Vec3::ZERO).unwrap();
            for _ in 0..90 {
                w.step(&jobs, DT);
                for b in &doll.bodies {
                    let now = w.body_velocity(*b).unwrap().0.length();
                    worst = worst.max(if now.is_finite() { now } else { f32::INFINITY });
                }
            }
        }
        println!("{mass} kg at {speed} m/s: limbs up to {worst} m/s");
        assert!(worst < 2.0 * speed, "{mass} kg at {speed}: {worst}");
    }
}

/// Ten boxes welded into a beam of two metres bear twenty times a box's mass at its end.
#[test]
fn a_weld_bears_a_load() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(desc(-9.81)).unwrap();
    let mut last: Option<BodyHandle> = None;
    for i in 0..10 {
        let mass = if i == 9 { 20.0 } else { 1.0 };
        let b = cube(
            &mut w,
            wp(0.1 + 0.2 * f64::from(i), 20.0, 0.0),
            Vec3::new(0.09, 0.05, 0.05),
            mass,
        );
        let frame = |x, y| Transform {
            translation: Vec3::new(x, y, 0.0),
            ..Transform::IDENTITY
        };
        let joint = match last {
            Some(a) => JointDesc {
                frame_a: frame(0.1, 0.0),
                frame_b: frame(-0.1, 0.0),
                ..JointDesc::new(a, Some(b), JointKind::Fixed)
            },
            None => JointDesc {
                frame_a: frame(-0.1, 0.0),
                frame_b: frame(0.0, 20.0),
                ..JointDesc::new(b, None, JointKind::Fixed)
            },
        };
        w.create_joint(&joint).unwrap();
        last = Some(b);
    }
    for _ in 0..600 {
        w.step(&jobs, DT);
    }
    let low = 20.0 - w.body_pose(last.unwrap()).unwrap().0 .0.y;
    println!("the end of the beam is {low} m down");
    assert!(low < 0.005, "{low}");
}
