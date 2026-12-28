//! The solver in a small world of its own: the contact kernel finds where bodies touch, and nothing else of the
//! crate takes part.

use std::collections::BTreeMap;

use euc_kernel::JobSystem;
use euc_math::{Quat, Rng, StreamId, Vec3};

use super::*;
use crate::narrow::{
    contacts, Compound, Convex, Patch, Piece, Placement, Scratch as Finder, Shape,
};

mod blocks;
mod free;
mod joints;
mod odd;
mod parts;
mod rest;
mod slopes;

const DT: f32 = 1.0 / 60.0;
/// How far ahead contacts are looked for, in metres.
const AHEAD: f32 = 0.02;

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.f32()
}

fn direction(rng: &mut Rng) -> Vec3 {
    loop {
        let d = [0; 3].map(|_| between(rng, -1.0, 1.0));
        let d = vec3(d[0], d[1], d[2]);
        if d.length() > 0.1 && d.length() < 1.0 {
            return d.normalize_or_zero();
        }
    }
}

/// A solid box as part of a body: where its middle is in the body's frame, and its half sizes.
type Brick = (Vec3, Vec3);

/// One pair's contacts and what they pushed.
type Known = (Vec<Patch>, Vec<Manifold>);

enum Form {
    Box(Vec3),
    Ball(f32),
    /// Half its height along its own Y, and its radius.
    Cylinder(f32, f32),
    Capsule(f32, f32),
    Bricks(Compound),
}

impl Form {
    fn shape(&self) -> Shape<'_> {
        match self {
            Form::Box(half) => Shape::Convex(Convex::Box {
                half_extents: *half,
            }),
            Form::Ball(radius) => Shape::Convex(Convex::Sphere { radius: *radius }),
            Form::Cylinder(half_height, radius) => Shape::Convex(Convex::Cylinder {
                half_height: *half_height,
                radius: *radius,
            }),
            Form::Capsule(half_height, radius) => Shape::Convex(Convex::Capsule {
                half_height: *half_height,
                radius: *radius,
            }),
            Form::Bricks(bricks) => Shape::Compound(bricks),
        }
    }

    /// What is round of it, turned by `turn`, where it touches along `normal`.
    fn round(&self, turn: Quat, normal: Vec3) -> Round {
        let (radius, axis) = match self {
            Form::Ball(radius) | Form::Capsule(_, radius) => (*radius, Vec3::ZERO),
            Form::Cylinder(_, radius) => (*radius, turn.rotate(Vec3::Y)),
            _ => return Round::default(),
        };
        if axis.dot(normal).abs() > 0.95 {
            return Round::default();
        }
        Round { radius, axis }
    }
}

struct World {
    settings: Settings,
    bodies: Vec<Body>,
    /// Each body's shape, and how far that reaches.
    shapes: Vec<(Form, f32)>,
    friction: f32,
    restitution: f32,
    ahead: f32,
    /// By the two bodies.
    known: BTreeMap<[usize; 2], Known>,
    manifolds: Vec<Manifold>,
    joints: Vec<Joint>,
    scratch: Scratch,
    finder: Finder,
    /// What it is solved on in parts, if it is.
    cores: Option<JobSystem>,
}

impl World {
    fn new() -> World {
        World {
            settings: Settings::default(),
            bodies: Vec::new(),
            shapes: Vec::new(),
            friction: 0.5,
            restitution: 0.0,
            ahead: AHEAD,
            known: BTreeMap::new(),
            manifolds: Vec::new(),
            joints: Vec::new(),
            scratch: Scratch::default(),
            finder: Finder::new(),
            cores: None,
        }
    }

    /// A fixed box.
    fn ground(&mut self, centre: Vec3, half: Vec3, rotation: Quat) -> usize {
        self.bodies.push(Body {
            centre,
            rotation,
            ..Body::default()
        });
        self.shapes.push((Form::Box(half), half.length()));
        self.bodies.len() - 1
    }

    /// Boxes of one density as one body, whose frame is at `place` and lies along the axes.
    fn body(&mut self, place: Vec3, bricks: &[Brick], density: f32) -> usize {
        let mass = |half: Vec3| 8.0 * half.x * half.y * half.z * density;
        let whole: f32 = bricks.iter().map(|b| mass(b.1)).sum();
        let middle = bricks.iter().map(|b| b.0 * mass(b.1));
        let middle = middle.fold(Vec3::ZERO, |a, b| a + b) * (1.0 / whole);
        // The tests' bodies are the same on both sides of their middle, so their axes are the principal ones.
        let mut inertia = Vec3::ZERO;
        let squares = |v: Vec3| {
            vec3(
                v.y * v.y + v.z * v.z,
                v.z * v.z + v.x * v.x,
                v.x * v.x + v.y * v.y,
            )
        };
        for (at, half) in bricks {
            inertia += (squares(*half) * (1.0 / 3.0) + squares(*at - middle)) * mass(*half);
        }
        self.bodies.push(Body {
            centre: place + middle,
            inverse_mass: Vec3::ONE * (1.0 / whole),
            inverse_inertia: vec3(1.0 / inertia.x, 1.0 / inertia.y, 1.0 / inertia.z),
            ..Body::default()
        });
        let far = bricks
            .iter()
            .map(|b| (b.0 - middle).length() + b.1.length());
        let form = match bricks {
            [(_, half)] => Form::Box(*half),
            _ => {
                let piece = |b: &Brick| {
                    let at = Placement {
                        position: b.0 - middle,
                        rotation: Quat::IDENTITY,
                    };
                    (at, Piece::Box { half_extents: b.1 })
                };
                Form::Bricks(Compound::new(bricks.iter().map(piece).collect()).unwrap())
            }
        };
        self.shapes.push((form, far.fold(0.0, f32::max)));
        self.bodies.len() - 1
    }

    /// A body of a round `form`, whose axis is its own Y.
    fn round(&mut self, place: Vec3, form: Form) -> usize {
        let (inertia, far) = match form {
            Form::Ball(r) => (Vec3::ONE * (0.4 * r * r), r),
            Form::Cylinder(h, r) | Form::Capsule(h, r) => {
                let across = r * r * 0.25 + h * h / 3.0;
                (vec3(across, r * r * 0.5, across), h + r)
            }
            _ => unreachable!("not round"),
        };
        self.bodies.push(Body {
            centre: place,
            inverse_mass: Vec3::ONE,
            inverse_inertia: vec3(1.0 / inertia.x, 1.0 / inertia.y, 1.0 / inertia.z),
            ..Body::default()
        });
        self.shapes.push((form, far));
        self.bodies.len() - 1
    }

    fn cube(&mut self, place: Vec3, half: Vec3) -> usize {
        self.body(place, &[(Vec3::ZERO, half)], 1000.0)
    }

    fn at(&self, body: usize) -> Placement {
        let b = &self.bodies[body];
        Placement {
            position: b.centre,
            rotation: b.rotation,
        }
    }

    /// Where everything touches, with last tick's impulses at the points it was held by.
    fn find(&mut self) {
        let mut last = std::mem::take(&mut self.known);
        for a in 0..self.bodies.len() {
            for b in a + 1..self.bodies.len() {
                let [p, q] = [&self.bodies[a], &self.bodies[b]];
                let apart = (p.centre - q.centre).length();
                let reach = self.shapes[a].1 + self.shapes[b].1 + self.ahead;
                if (p.is_fixed() && q.is_fixed()) || apart > reach {
                    continue;
                }
                let known = self.touch([a, b], last.remove(&[a, b]).unwrap_or_default());
                if !known.0.is_empty() {
                    self.known.insert([a, b], known);
                }
            }
        }
    }

    fn touch(&mut self, [a, b]: [usize; 2], last: Known) -> Known {
        let [at_a, at_b] = [self.at(a), self.at(b)];
        let [p, q] = [a, b].map(|b| (&self.shapes[b].0, self.shapes[b].0.shape()));
        let found = contacts(
            &p.1,
            &at_a,
            &q.1,
            &at_b,
            self.ahead,
            &last.0,
            &mut self.finder,
        );
        let patches = found.to_vec();
        let mut out = Vec::new();
        for patch in &patches {
            let mut m = Manifold {
                bodies: [a as u32, b as u32],
                normal: patch.normal,
                count: patch.points().len(),
                friction: self.friction,
                restitution: self.restitution,
                roll: self.settings.roll_brake,
                ..Manifold::default()
            };
            let round = [(p.0, &at_a), (q.0, &at_b)]
                .map(|(form, at)| form.round(at.rotation, patch.normal));
            for (to, p) in m.points.iter_mut().zip(patch.points()) {
                to.round = round;
                let on_a = at_a.position + at_a.rotation.rotate(p.point.on_a);
                to.place = on_a + patch.normal * (p.point.gap * 0.5);
                to.gap = p.point.gap;
            }
            out.push(m);
        }
        // Every impulse goes on: to the point of the same name, or shared by those near where it was.
        for (l, was) in last.0.iter().zip(&last.1) {
            let faces = |p: &Patch| p.normal.dot(l.normal) > 0.9;
            let mut sums = vec![0.0f32; out.len()];
            for (o, w) in l.points().iter().zip(&was.points) {
                if w.impulse == 0.0 {
                    continue;
                }
                let mut shares = Vec::new();
                for (i, p) in patches.iter().enumerate().filter(|(_, p)| faces(p)) {
                    for (k, q) in p.points().iter().enumerate() {
                        if (q.parts, q.point.feature) == (o.parts, o.point.feature) {
                            shares = vec![(i, k, 1.0)];
                            break;
                        }
                        let d = (q.point.on_a - o.point.on_a).length();
                        let d = d.min((q.point.on_b - o.point.on_b).length());
                        shares.push((i, k, 1.0 / (d * d + 1e-6)));
                    }
                    if shares.last().is_some_and(|s| s.2 == 1.0) {
                        break;
                    }
                }
                let whole: f32 = shares.iter().map(|s| s.2).sum();
                for (i, k, share) in shares {
                    out[i].points[k].impulse += w.impulse * share / whole;
                    sums[i] += w.impulse * share / whole;
                }
            }
            let whole: f32 = sums.iter().sum();
            for (m, sum) in out.iter_mut().zip(&sums).filter(|(_, s)| **s > 0.0) {
                m.drag += was.drag * (sum / whole);
                m.twist += was.twist * (sum / whole);
            }
        }
        (patches, out)
    }

    fn step(&mut self) {
        self.find();
        self.manifolds.clear();
        self.manifolds
            .extend(self.known.values().flat_map(|k| &k.1));
        let (bodies, manifolds) = (&mut self.bodies, &mut self.manifolds);
        let (settings, scratch) = (&self.settings, &mut self.scratch);
        match &self.cores {
            Some(jobs) => solve_large(settings, DT, bodies, manifolds, scratch, jobs),
            None => solve(settings, DT, bodies, manifolds, &mut self.joints, scratch),
        }
        let mut solved = self.manifolds.iter();
        for (_, known) in self.known.values_mut() {
            for (m, s) in known.iter_mut().zip(&mut solved) {
                *m = *s;
            }
        }
    }

    /// How long each body has been slow enough to sleep after `ticks` more, in ticks.
    fn settle(&mut self, ticks: u32) -> Vec<u32> {
        let mut still = vec![0; self.bodies.len()];
        for _ in 0..ticks {
            self.step();
            for (b, still) in self.bodies.iter().zip(&mut still) {
                let is_slow = b.linear.length() < 0.05 && b.angular.length() < 0.05;
                *still = if is_slow { *still + 1 } else { 0 };
            }
        }
        still
    }

    /// The energy of the moving bodies, by height and by speed.
    fn energy(&self) -> f64 {
        let each = self.bodies.iter().filter(|b| !b.is_fixed()).map(|b| {
            let mass = 1.0 / f64::from(b.inverse_mass.x);
            let turn = b.rotation.inverse().rotate(b.angular);
            let turn = each(turn, turn);
            let i = b.inverse_inertia;
            let spin = f64::from(turn.x) / f64::from(i.x)
                + f64::from(turn.y) / f64::from(i.y)
                + f64::from(turn.z) / f64::from(i.z);
            let fall = -f64::from(self.settings.gravity.dot(b.centre));
            0.5 * (mass * f64::from(b.linear.dot(b.linear)) + spin) + mass * fall
        });
        each.sum()
    }

    /// The momentum of the moving bodies, and its moment about the origin.
    fn momentum(&self) -> [Vec3; 2] {
        let mut out = [Vec3::ZERO; 2];
        for b in self.bodies.iter().filter(|b| !b.is_fixed()) {
            let p = b.linear * (1.0 / b.inverse_mass.x);
            let turn = b.rotation.inverse().rotate(b.angular);
            let i = b.inverse_inertia;
            let spin = vec3(turn.x / i.x, turn.y / i.y, turn.z / i.z);
            out[0] += p;
            out[1] += b.centre.cross(p) + b.rotation.rotate(spin);
        }
        out
    }
}
