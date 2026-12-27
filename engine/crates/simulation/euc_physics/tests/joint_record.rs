//! PHYS-74: what the in-house step's brake of joints and friction of limits do, beside the backend's step and beside the same
//! bodies in small steps. `record` writes tables and drawn frames for a review:
//!
//! `EUC_FRAMES=<folder> cargo test --release -p euc_physics --test joint_record -- --ignored --nocapture record`

// Rods and rows of an equation are told by their numbers.
#![allow(clippy::needless_range_loop)]

#[path = "support/humanoid.rs"]
#[allow(dead_code)]
mod humanoid;

use std::fmt::Write as _;

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use humanoid::humanoid;

const DT: f64 = 1.0 / 60.0;
/// What the in-house step has: `joint_brake` of `solve::Settings`.
const BRAKE: f64 = 0.015;
/// And `BRAKED_TURN` of `solve::joint`: it brakes no harder than at this turning, in radians per second.
const MOST: f64 = 0.25;
/// Into how many a tick is cut for small steps: 240 a second are the most that a world takes.
const SMALL: usize = 4;
/// A swing is looked at for so long.
const SECONDS: usize = 60;
/// How many starts a limp ragdoll has.
const STARTS: usize = 20;

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(v.x.into(), v.y.into(), v.z.into()))
}

fn turned(angle: f32) -> Quat {
    Quat::from_axis_angle(Vec3::Z, angle)
}

fn place(w: &PhysicsWorld, b: BodyHandle) -> (Vec3, Quat) {
    let (p, q) = w.body_pose(b).unwrap();
    (p.relative_to(WorldPos::ORIGIN), q)
}

/// How a scene is stepped.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Backend,
    BackendSmall,
    InHouse,
    /// Without the brake of joints.
    NoBrake,
    /// Without the friction of limits.
    NoRub,
    Small,
    SmallNoBrake,
}

impl Way {
    fn is_in_house(self) -> bool {
        !matches!(self, Way::Backend | Way::BackendSmall)
    }

    /// How many steps make a tick of 1/60 s.
    fn parts(self) -> usize {
        match self {
            Way::BackendSmall | Way::Small | Way::SmallNoBrake => SMALL,
            _ => 1,
        }
    }

    fn world(self, gravity: Vec3) -> PhysicsWorld {
        PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            tick_hz: 60 * self.parts() as u32,
            gravity,
            in_house_detection: self.is_in_house(),
            in_house_step: self.is_in_house(),
            ..PhysicsWorldDesc::default()
        })
        .unwrap()
    }

    fn tick(self, w: &mut PhysicsWorld, jobs: &JobSystem) {
        let is_off = matches!(self, Way::NoBrake | Way::SmallNoBrake);
        let was = faults::set_joint_friction_off(is_off, self == Way::NoRub);
        for _ in 0..self.parts() {
            w.step(jobs, DT / self.parts() as f64);
        }
        faults::set_joint_friction_off(was.0, was.1);
    }
}

/// Rods in a row that swing in a plane about hinges, the first about the origin.
#[derive(Clone)]
struct Swing {
    name: &'static str,
    rods: usize,
    /// From one hinge to the next, half the size of a box about its middle, and its mass.
    length: f32,
    half: Vec3,
    mass: f32,
    /// How far down the first hinge's load is along the plane: a gate on a leaning post swings by a part of its weight.
    lean: f32,
    /// How far from hanging, and how fast it is turned to begin with.
    angle: f32,
    speed: f32,
    damping: f32,
}

impl Swing {
    fn moment(&self) -> f32 {
        self.mass * (self.half.x * self.half.x + self.half.y * self.half.y) / 3.0
    }

    /// The angle from hanging of the line from the first hinge to the middle of all, each tick.
    fn stepped(&self, way: Way, seconds: usize, frames: &mut Vec<Vec<Line>>) -> Vec<f32> {
        let jobs = JobSystem::new(0);
        let mut w = way.world(self.gravity());
        let wall = w.create_body(&BodyDesc::fixed(WorldPos::ORIGIN)).unwrap();
        let q = turned(self.angle);
        let middle = Vec3::new(0.0, -self.length / 2.0, 0.0);
        let whole = Vec3::new(0.0, -self.length, 0.0);
        let mut last = (wall, Vec3::ZERO);
        let mut bodies = Vec::new();
        for i in 0..self.rods {
            let from = q.rotate(whole) * i as f32;
            let centre = from + q.rotate(middle);
            let h = self.half;
            let squares = Vec3::new(
                h.y * h.y + h.z * h.z,
                h.z * h.z + h.x * h.x,
                h.x * h.x + h.y * h.y,
            );
            let spin = Vec3::new(0.0, 0.0, self.speed);
            let b = w
                .create_body(&BodyDesc {
                    rotation: q,
                    mass: MassProps::Explicit {
                        mass: self.mass,
                        center_of_mass: Vec3::ZERO,
                        inertia: squares * (self.mass / 3.0),
                    },
                    linear_velocity: spin.cross(centre),
                    angular_velocity: spin,
                    angular_damping: self.damping,
                    can_sleep: false,
                    ..BodyDesc::dynamic(at(centre))
                })
                .unwrap();
            let hinge = JointKind::Revolute {
                axis: Vec3::Z,
                limits: None,
            };
            let frame = |translation| Transform {
                translation,
                ..Transform::IDENTITY
            };
            w.create_joint(&JointDesc {
                frame_a: frame(last.1),
                frame_b: frame(middle * -1.0),
                ..JointDesc::new(last.0, Some(b), hinge)
            })
            .unwrap();
            last = (b, middle);
            bodies.push(b);
        }
        let end = self.half.y;
        let mut angles = Vec::new();
        let mut turns = 0.0;
        for tick in 0..seconds * 60 {
            let seen = bodies.iter().map(|b| place(&w, *b));
            let mut sum = Vec3::ZERO;
            let mut lines = Vec::new();
            for (p, q) in seen {
                sum += p;
                let up = q.rotate(Vec3::new(0.0, end, 0.0));
                lines.push(Line(p - up, p + up, self.half.x.max(0.01)));
                lines.push(Line(p, p + q.rotate(middle) * -1.0, 0.005));
            }
            turns = follow(turns, sum.x.atan2(-sum.y));
            angles.push(turns);
            if tick % 15 == 0 && frames.len() < 12 {
                frames.push(lines);
            }
            way.tick(&mut w, &jobs);
        }
        angles
    }

    fn gravity(&self) -> Vec3 {
        // What is left of the weight points along the axis of the hinge.
        let (along, down) = (self.lean.cos(), self.lean.sin());
        match self.lean == 0.0 {
            true => Vec3::new(0.0, -9.81, 0.0),
            false => Vec3::new(0.0, -9.81 * down, -9.81 * along),
        }
    }

    /// The same by the equations of the rods, in steps of 1/7680 s, with `brake` seconds of what each hinge carries.
    fn solved(&self, brake: f64, seconds: usize) -> Vec<f32> {
        let n = self.rods;
        let mut now: Vec<f64> = vec![f64::from(self.angle); n];
        now.extend(vec![f64::from(self.speed); n]);
        // What each hinge carried as the last step ended, which is as good as now.
        let mut load = vec![[0.0; 3]; n];
        let parts = 128;
        let h = DT / f64::from(parts);
        let mut angles = Vec::new();
        let mut turns = 0.0;
        for _ in 0..seconds * 60 {
            let (mut x, mut y) = (0.0, 0.0);
            for i in 0..n {
                let reach = f64::from(self.length) * ((n - i) as f64 - 0.5);
                x += reach * now[i].sin();
                y += reach * now[i].cos();
            }
            turns = follow(turns, x.atan2(y) as f32);
            angles.push(turns);
            for _ in 0..parts {
                let add = |to: &[f64], by: &[f64], h: f64| -> Vec<f64> {
                    to.iter().zip(by).map(|(a, b)| a + b * h).collect()
                };
                let a = self.rate(&now, &mut load, brake);
                let b = self.rate(&add(&now, &a, h / 2.0), &mut load, brake);
                let c = self.rate(&add(&now, &b, h / 2.0), &mut load, brake);
                let d = self.rate(&add(&now, &c, h), &mut load, brake);
                for i in 0..2 * n {
                    now[i] += h / 6.0 * (a[i] + 2.0 * b[i] + 2.0 * c[i] + d[i]);
                }
            }
        }
        angles
    }

    /// How fast the angles and their speeds change. `load` is what each hinge carries, taken from the last time and set.
    fn rate(&self, now: &[f64], load: &mut [[f64; 3]], brake: f64) -> Vec<f64> {
        let n = self.rods;
        let (angle, speed) = now.split_at(n);
        let (length, mass) = (f64::from(self.length), f64::from(self.mass));
        let (moment, damping) = (f64::from(self.moment()), f64::from(self.damping));
        let g = self.gravity();
        let (down, across) = (-f64::from(g.y), f64::from(g.z));
        // How far the middle of rod k goes with a turn of rod i.
        let reach = |k: usize, i: usize| match i {
            _ if i < k => length,
            _ if i == k => length / 2.0,
            _ => 0.0,
        };
        let mut grid = vec![vec![0.0; n + 1]; n];
        for i in 0..n {
            for k in 0..n {
                let ri = reach(k, i);
                for j in 0..n {
                    let both = mass * ri * reach(k, j);
                    grid[i][j] += both * (angle[i] - angle[j]).cos();
                    grid[i][n] -= both * (angle[i] - angle[j]).sin() * speed[j] * speed[j];
                }
                grid[i][n] -= mass * down * ri * angle[i].sin();
            }
            grid[i][i] += moment;
            grid[i][n] -= damping * moment * speed[i];
        }
        // As `Row::take` has it: how hard the load pulls each body that moves along its arm, less what its own going round takes.
        for i in 0..n {
            let last = if i == 0 { 0.0 } else { speed[i - 1] };
            let turning = speed[i] - last;
            let own = mass * turning * turning * length / 2.0 * length / 2.0;
            let pull = |rod: usize| {
                let f = load[i];
                (length / 2.0) * (f[1] * angle[rod].cos() - f[0] * angle[rod].sin())
            };
            let mut rate = (pull(i) - own).max(0.0);
            if i > 0 {
                rate += (pull(i - 1) - own).max(0.0);
            }
            // It is about the two lines across the load, and the hinge turns about one that may be along it.
            let f = load[i];
            let size = f.iter().map(|x| x * x).sum::<f64>().max(1e-12);
            let share = 1.0 - f[2] * f[2] / size;
            let most = MOST / (turning.abs() * share.sqrt()).max(1e-12);
            let twist = brake * rate * share * turning * most.min(1.0);
            grid[i][n] -= twist;
            if i > 0 {
                grid[i - 1][n] += twist;
            }
        }
        let faster = solve(grid);
        for i in 0..n {
            load[i] = [0.0; 3];
            for k in i..n {
                let (mut x, mut y) = (0.0, down);
                for j in 0..n {
                    let r = reach(k, j);
                    let (s, c) = angle[j].sin_cos();
                    x += r * (c * faster[j] - s * speed[j] * speed[j]);
                    y += r * (s * faster[j] + c * speed[j] * speed[j]);
                }
                load[i][0] += mass * x;
                load[i][1] += mass * y;
                load[i][2] -= mass * across;
            }
        }
        speed.iter().copied().chain(faster).collect()
    }
}

/// `angle` as it goes on from `turns`, over whole turns.
fn follow(turns: f32, angle: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    angle + ((turns - angle) / whole).round() * whole
}

fn solve(mut m: Vec<Vec<f64>>) -> Vec<f64> {
    let n = m.len();
    for i in 0..n {
        let best = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()));
        m.swap(i, best.unwrap());
        for k in i + 1..n {
            let by = m[k][i] / m[i][i];
            for j in i..=n {
                m[k][j] -= by * m[i][j];
            }
        }
    }
    let mut out = vec![0.0; n];
    for i in (0..n).rev() {
        let known: f64 = (i + 1..n).map(|j| m[i][j] * out[j]).sum();
        out[i] = (m[i][n] - known) / m[i][i];
    }
    out
}

/// When it swings to half of how far it began for the last time, in seconds. None if it still does.
fn half(angles: &[f32]) -> Option<f32> {
    let first = angles[0].abs();
    let last = angles.iter().rposition(|a| a.abs() >= first / 2.0)?;
    (last + 90 < angles.len()).then_some(last as f32 / 60.0)
}

/// How far it swings after so many seconds, as a share of how far it began: the most of two seconds.
fn left(angles: &[f32], second: usize) -> f32 {
    let some = angles[second * 60..(second + 2) * 60].iter();
    some.fold(0.0, |most: f32, a| most.max(a.abs())) / angles[0].abs()
}

/// A line of a drawing and half its width.
#[derive(Clone, Copy)]
struct Line(Vec3, Vec3, f32);

/// A picture: a row of frames for each way, a quarter of a second apart, from the side.
fn draw(rows: &[(&str, Vec<Vec<Line>>)], still: &[Line], low: [f32; 2], high: [f32; 2]) -> String {
    let scale = 150.0 / (high[0] - low[0]);
    let tall = (high[1] - low[1]) * scale;
    let (width, height) = (150.0 * 12.0, (tall + 24.0) * rows.len() as f32);
    let mut svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}' font-family='sans-serif' font-size='13'>\
         <rect width='100%' height='100%' fill='white'/>\n"
    );
    for (r, (name, frames)) in rows.iter().enumerate() {
        let top = r as f32 * (tall + 24.0);
        let _ = writeln!(svg, "<text x='4' y='{}'>{name}</text>", top + 16.0);
        for (i, lines) in frames.iter().enumerate() {
            let left = i as f32 * 150.0;
            let _ = writeln!(
                svg,
                "<svg x='{left}' y='{}' width='150' height='{tall}'><rect width='100%' height='100%' fill='none' stroke='#ccc'/>",
                top + 24.0
            );
            for (Line(a, b, half), colour) in still
                .iter()
                .map(|l| (l, "#999"))
                .chain(lines.iter().map(|l| (l, "#1f5fbf")))
            {
                let [x1, x2] = [a, b].map(|p| (p.x - low[0]) * scale);
                let [y1, y2] = [a, b].map(|p| (high[1] - p.y) * scale);
                let wide = (2.0 * half * scale).max(1.5);
                let _ = writeln!(
                    svg,
                    "<line x1='{x1:.1}' y1='{y1:.1}' x2='{x2:.1}' y2='{y2:.1}' stroke='{colour}' stroke-opacity='0.75' stroke-width='{wide:.1}' stroke-linecap='round'/>"
                );
            }
            svg.push_str("</svg>\n");
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// Where a limp ragdoll is put.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limp {
    /// Held by a hand or a foot, its middle so far from hanging.
    Hand(f32),
    Foot(f32),
    /// Dropped on a ledge a metre up, its hips so far behind the edge.
    Ledge(f32),
    /// Dropped on a slope of so many degrees.
    Slope(f32),
}

struct Doll {
    world: PhysicsWorld,
    doll: Ragdoll,
    desc: RagdollDesc,
    pin: Vec3,
}

impl Doll {
    /// `aside` moves it, to see how much a small change does.
    fn new(limp: Limp, way: Way, aside: f32) -> Doll {
        let desc = humanoid();
        let mut world = way.world(Vec3::new(0.0, -9.81, 0.0));
        let mass: f32 = desc.bones.iter().map(|b| b.mass).sum();
        let middle = desc.bones.iter().fold(Vec3::ZERO, |sum, b| {
            sum + (b.rest.translation + (b.from + b.to) * 0.5) * (b.mass / mass)
        });
        let hung = |bone: usize, angle: f32| {
            let b = &desc.bones[bone];
            let pin = b.rest.translation + b.to;
            let to = middle - pin;
            (pin, turned(angle - to.x.atan2(-to.y)), Vec3::ZERO)
        };
        let lying = std::f32::consts::FRAC_PI_2;
        // On its side it would stand on an arm.
        let roll = Quat::from_axis_angle(Vec3::Y, 0.6);
        let (pin, turn, to) = match limp {
            Limp::Hand(angle) => hung(3, angle),
            Limp::Foot(angle) => hung(6, angle),
            // Lying across the ledge, its head out over the edge.
            Limp::Ledge(back) => (
                desc.bones[0].rest.translation,
                turned(-lying) * roll,
                Vec3::new(-back, 1.2, 0.0),
            ),
            Limp::Slope(angle) => (
                desc.bones[0].rest.translation,
                turned(-lying - angle.to_radians()) * roll,
                turned(-angle.to_radians()).rotate(Vec3::new(0.0, 0.25, 0.0)),
            ),
        };
        let poses: Vec<_> = desc
            .bones
            .iter()
            .map(|b| {
                let p = turn.rotate(b.rest.translation - pin) + to + Vec3::new(aside, 0.0, aside);
                (at(p), turn)
            })
            .collect();
        let doll = world.spawn_ragdoll(&desc, &poses, &[]).unwrap();
        let mut slab = |centre: Vec3, q: Quat, half: Vec3| {
            let b = world
                .create_body(&BodyDesc {
                    rotation: q,
                    ..BodyDesc::fixed(at(centre))
                })
                .unwrap();
            let shape = ShapeRef::cuboid(half);
            world.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
        };
        match limp {
            Limp::Hand(_) | Limp::Foot(_) => {
                let bone = if matches!(limp, Limp::Hand(_)) { 3 } else { 6 };
                let wall = BodyDesc::fixed(at(Vec3::new(aside, 0.0, aside)));
                let wall = world.create_body(&wall).unwrap();
                let hold = JointDesc {
                    frame_b: Transform {
                        translation: desc.bones[bone].to,
                        ..Transform::IDENTITY
                    },
                    ..JointDesc::new(wall, Some(doll.bodies[bone]), JointKind::Spherical)
                };
                world.create_joint(&hold).unwrap();
            }
            Limp::Ledge(_) => {
                slab(
                    Vec3::new(-2.0, 0.5, 0.0),
                    Quat::IDENTITY,
                    Vec3::new(2.0, 0.5, 2.0),
                );
                slab(
                    Vec3::new(0.0, -0.5, 0.0),
                    Quat::IDENTITY,
                    Vec3::new(9.0, 0.5, 9.0),
                );
            }
            Limp::Slope(angle) => {
                let q = turned(-angle.to_radians());
                slab(
                    q.rotate(Vec3::new(0.0, -0.5, 0.0)),
                    q,
                    Vec3::new(40.0, 0.5, 40.0),
                );
            }
        }
        Doll {
            world,
            doll,
            desc,
            pin: Vec3::new(aside, 0.0, aside),
        }
    }

    /// Each bone's ends.
    fn lines(&self) -> Vec<Line> {
        let bones = self.doll.bodies.iter().zip(&self.desc.bones);
        bones
            .map(|(b, bone)| {
                let (p, q) = place(&self.world, *b);
                Line(p + q.rotate(bone.from), p + q.rotate(bone.to), bone.radius)
            })
            .collect()
    }

    fn angle(&self) -> f32 {
        let mut sum = Vec3::ZERO;
        for (Line(a, b, _), bone) in self.lines().iter().zip(&self.desc.bones) {
            sum += ((*a + *b) * 0.5 - self.pin) * bone.mass;
        }
        // Out of the plane too, as it goes round.
        (sum.x * sum.x + sum.z * sum.z).sqrt().atan2(-sum.y)
    }

    fn run(
        limp: Limp,
        way: Way,
        aside: f32,
        seconds: usize,
    ) -> (Vec<f32>, Vec<Vec<Line>>, Vec<Line>) {
        let jobs = JobSystem::new(0);
        let mut d = Doll::new(limp, way, aside);
        let (mut angles, mut frames) = (Vec::new(), Vec::new());
        for tick in 0..seconds * 60 {
            angles.push(d.angle());
            if tick % 15 == 0 && frames.len() < 12 {
                frames.push(d.lines());
            }
            way.tick(&mut d.world, &jobs);
        }
        let end = d.lines();
        (angles, frames, end)
    }
}

fn swings() -> Vec<Swing> {
    let rod = Swing {
        name: "",
        rods: 1,
        length: 1.0,
        half: Vec3::new(0.05, 0.5, 0.05),
        mass: 10.0,
        lean: 0.0,
        angle: 1.0,
        speed: 0.0,
        damping: 0.05,
    };
    let gate = Swing {
        half: Vec3::new(0.02, 0.45, 1.0),
        length: 0.9,
        mass: 25.0,
        lean: 5f32.to_radians(),
        ..rod.clone()
    };
    // A body on an arm that weighs nothing: the box is at its end.
    let weight = Swing {
        length: 2.0,
        half: Vec3::new(0.1, 0.1, 0.1),
        ..rod.clone()
    };
    let chain = Swing {
        rods: 5,
        length: 0.3,
        half: Vec3::new(0.03, 0.15, 0.03),
        mass: 2.0,
        ..rod.clone()
    };
    let bare = |s: &Swing, name| Swing {
        name,
        damping: 0.0,
        ..s.clone()
    };
    let named = |s: &Swing, name| Swing { name, ..s.clone() };
    vec![
        named(&gate, "gate, post leans 5 degrees"),
        bare(&gate, "gate, no damping of bodies"),
        named(&weight, "weight on 1 m"),
        bare(&weight, "weight on 1 m, no damping of bodies"),
        named(&chain, "chain of five"),
        bare(&chain, "chain of five, no damping of bodies"),
    ]
}

fn told(angles: &[f32]) -> String {
    let half = half(angles).map_or("over 58".into(), |s| format!("{s:.1}"));
    format!("{half} | {:.2} | {:.2}", left(angles, 10), left(angles, 30))
}

/// How far the bone that does so most points from where the other's does.
fn askew(a: &[Line], b: &[Line]) -> f32 {
    let to = |l: &Line| (l.1 - l.0).normalize_or_zero();
    let all = a.iter().zip(b).map(|(a, b)| (to(a), to(b)));
    all.map(|(a, b)| a.cross(b).length().atan2(a.dot(b)))
        .fold(0.0, f32::max)
}

/// A weight on an arm and a chain swing on the in-house step as their equations have it, the brake of a load with them.
#[test]
fn what_swings_goes_by_its_equation() {
    for swing in [&swings()[2], &swings()[4]] {
        let is = swing.stepped(Way::InHouse, 6, &mut Vec::new());
        let should = swing.solved(BRAKE, 12);
        let off = (is.iter().zip(&should)).fold(0.0, |most: f32, (a, b)| most.max((a - b).abs()));
        println!("{}: {off} rad off at the most", swing.name);
        assert!(off < 0.01, "{}: {off}", swing.name);
        assert!(left(&should, 10) < 0.95);
    }
}

/// What a load brakes does not stop a lamp or a wrecking ball.
#[test]
fn a_swing_goes_on() {
    for swing in [&swings()[2], &swings()[4]] {
        let angles = swing.stepped(Way::InHouse, 32, &mut Vec::new());
        let [ten, thirty] = [10, 30].map(|s| left(&angles, s));
        println!("{}: {ten} left at 10 s, {thirty} at 30", swing.name);
        assert!(
            ten >= 0.9 && thirty >= 0.75,
            "{}: {ten}, {thirty}",
            swing.name
        );
    }
}

/// And a small swing comes to rest.
#[test]
fn a_small_swing_dies_away() {
    let small = Swing {
        angle: 0.05,
        ..swings()[2].clone()
    };
    let after = half(&small.stepped(Way::InHouse, 16, &mut Vec::new()));
    println!("half after {after:?} s");
    assert!(
        after.is_some_and(|s| (8.5..=10.5).contains(&s)),
        "{after:?}"
    );
}

#[test]
#[ignore = "writes files for a review; run in release"]
fn record() {
    let folder = std::env::var("EUC_FRAMES").expect("EUC_FRAMES names a folder");
    let folder = std::path::Path::new(&folder);
    std::fs::create_dir_all(folder).unwrap();
    println!("| Swing | By | Half after, s | Left at 10 s | at 30 s |\n|---|---|---|---|---|");
    for (i, swing) in swings().iter().enumerate() {
        println!(
            "| {} | equation, no brake | {} |",
            swing.name,
            told(&swing.solved(0.0, SECONDS))
        );
        println!(
            "| | equation, brake | {} |",
            told(&swing.solved(BRAKE, SECONDS))
        );
        let mut rows = Vec::new();
        for (name, way) in [
            ("in-house", Way::InHouse),
            ("in-house, no brake", Way::NoBrake),
            ("in-house, small steps", Way::Small),
            ("backend", Way::Backend),
            ("backend, small steps", Way::BackendSmall),
        ] {
            let mut frames = Vec::new();
            let angles = swing.stepped(way, SECONDS, &mut frames);
            println!("| | {name} | {} |", told(&angles));
            if matches!(way, Way::InHouse | Way::Backend) {
                rows.push((name, frames));
            }
        }
        let far = swing.length * swing.rods as f32 + 0.2;
        let svg = draw(&rows, &[], [-far, -far], [far, 0.3]);
        std::fs::write(folder.join(format!("swing{i}.svg")), svg).unwrap();
    }
    let ways = [
        ("in-house", Way::InHouse),
        ("in-house, no brake", Way::NoBrake),
        ("in-house, no friction of limits", Way::NoRub),
        ("in-house, small steps", Way::Small),
        ("in-house, small steps, no brake", Way::SmallNoBrake),
        ("backend", Way::Backend),
        ("backend, small steps", Way::BackendSmall),
    ];
    println!("| Ragdoll by a hand, from 1 rad | {} |", "|".repeat(3));
    for (name, way) in ways {
        println!(
            "| | {name} | {} |",
            told(&Doll::run(Limp::Hand(1.0), way, 0.0, SECONDS).0)
        );
    }
    println!("\n{STARTS} starts, 1 cm apart. The limb that points farthest from where it does without friction of limits, after 5 s:");
    println!("| Limp | | Median, rad | The most | Over 0.25 rad |\n|---|---|---|---|---|");
    let scenes = [
        ("hand", Limp::Hand(0.0)),
        ("hand_swung", Limp::Hand(1.0)),
        ("foot", Limp::Foot(0.0)),
        ("ledge", Limp::Ledge(0.05)),
        ("ledge_far", Limp::Ledge(0.25)),
        ("slope10", Limp::Slope(10.0)),
        ("slope20", Limp::Slope(20.0)),
        ("slope30", Limp::Slope(30.0)),
    ];
    for (name, limp) in scenes {
        let starts = (0..STARTS).map(|i| i as f32 * 0.01);
        let bare: Vec<_> = starts
            .clone()
            .map(|x| Doll::run(limp, Way::NoRub, x, 5).2)
            .collect();
        let mut rows = Vec::new();
        for (by, way, aside) in [
            ("in-house", Way::InHouse, 0.0),
            ("backend", Way::Backend, 0.0),
            ("none, begun 1 mm aside", Way::NoRub, 1e-3),
        ] {
            let mut worst: Vec<f32> = (starts.clone().zip(&bare))
                .map(|(x, end)| askew(&Doll::run(limp, way, x + aside, 5).2, end))
                .collect();
            worst.sort_by(f32::total_cmp);
            let over = worst.iter().filter(|w| **w > 0.25).count();
            let (middle, most) = (worst[STARTS / 2], worst[STARTS - 1]);
            println!("| {name} | {by} | {middle:.2} | {most:.2} | {over} |");
            if aside == 0.0 {
                rows.push((by, Doll::run(limp, way, 0.0, 5).1));
            }
        }
        rows.push((
            "in-house, no friction of limits",
            Doll::run(limp, Way::NoRub, 0.0, 5).1,
        ));
        let (still, low, high) = match limp {
            Limp::Hand(_) | Limp::Foot(_) => (vec![], [-1.7, -2.1], [1.7, 1.0]),
            Limp::Ledge(_) => (
                vec![Line(
                    Vec3::new(-1.6, 0.8, 0.0),
                    Vec3::new(-0.2, 0.8, 0.0),
                    0.2,
                )],
                [-1.4, -0.1],
                [2.4, 1.6],
            ),
            Limp::Slope(angle) => {
                let to = turned(-angle.to_radians()).rotate(Vec3::X) * 9.0;
                (vec![Line(to * -1.0, to, 0.01)], [-1.4, -2.4], [3.6, 0.9])
            }
        };
        let svg = draw(&rows, &still, low, high);
        std::fs::write(folder.join(format!("limp_{name}.svg")), svg).unwrap();
    }
}
