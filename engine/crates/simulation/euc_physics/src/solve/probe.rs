//! Pyramids of boxes for `tests/solve_alloc.rs`, which counts allocations and takes times from outside the
//! crate. Only with `test-faults`, so never in a shipped build.

use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3};

use super::{solve, solve_large, Body, Joint, Manifold, Scratch, Settings};
use crate::narrow::{contact, Convex, Placement, Scratch as Finder};

/// Boxes in the lowest row of a pyramid.
const ROW: usize = 15;
const HALF: Vec3 = Vec3 {
    x: 0.5,
    y: 0.5,
    z: 0.5,
};

/// Bodies at rest on each other and where they touch, solved again and again from the same places with the
/// impulses of the time before.
pub struct Pile {
    bodies: Vec<Body>,
    work: Vec<Body>,
    manifolds: Vec<Manifold>,
    joints: Vec<Joint>,
    scratch: Scratch,
    /// What it is solved on in parts, if it is.
    cores: Option<JobSystem>,
}

impl Pile {
    pub fn new(pyramids: usize) -> Pile {
        let mut bodies = vec![Body {
            centre: Vec3::new(0.0, -0.5, 0.0),
            ..Body::default()
        }];
        for pyramid in 0..pyramids {
            for row in 0..ROW {
                for i in 0..ROW - row {
                    let x = (i as f32 + row as f32 * 0.5) * 1.05;
                    bodies.push(Body {
                        centre: Vec3::new(x, row as f32 + 0.5, pyramid as f32 * 2.0),
                        inverse_mass: Vec3::ONE * 1e-3,
                        inverse_inertia: Vec3::ONE * 6e-3,
                        ..Body::default()
                    });
                }
            }
        }
        let mut manifolds = Vec::new();
        for (b, body) in bodies.iter().enumerate().skip(1) {
            let below = |a: &(usize, &Body)| (a.1.centre - body.centre).length() < 1.3;
            let low = body.centre.y < 1.0;
            for (a, other) in bodies[..b].iter().enumerate().skip(1).filter(below) {
                if other.centre.y < body.centre.y {
                    manifolds.extend(between(a, other.centre, HALF, b, body.centre));
                }
            }
            if low {
                let ground = Vec3::new(500.0, 0.5, 500.0);
                manifolds.extend(between(0, bodies[0].centre, ground, b, body.centre));
            }
        }
        Pile {
            work: bodies.clone(),
            bodies,
            manifolds,
            joints: Vec::new(),
            scratch: Scratch::default(),
            cores: None,
        }
    }

    /// The same, solved as one big island is: in parts.
    pub fn in_parts(pyramids: usize) -> Pile {
        Pile {
            cores: Some(JobSystem::new(0)),
            ..Pile::new(pyramids)
        }
    }

    /// The same with every two boxes that lie on each other in the first pyramid held together: chains, and more loops than
    /// are solved with the tree.
    pub fn tied(pyramids: usize) -> Pile {
        let mut pile = Pile::new(pyramids);
        let first = 1..=(ROW * (ROW + 1) / 2) as u32;
        let is_first = |m: &&Manifold| m.bodies.iter().all(|b| first.contains(b));
        for m in pile.manifolds.iter().filter(is_first) {
            let [a, b] = m.bodies.map(|b| pile.bodies[b as usize].centre);
            pile.joints.push(Joint {
                bodies: m.bodies,
                arms: [(b - a) * 0.5, (a - b) * 0.5],
                locked: [true, true, true, false, false, false],
                ..Joint::default()
            });
        }
        pile
    }

    /// One tick. How many bodies and patches it solved.
    pub fn step(&mut self) -> [usize; 2] {
        self.work.copy_from_slice(&self.bodies);
        let (work, manifolds) = (&mut self.work, &mut self.manifolds);
        let (settings, scratch) = (Settings::default(), &mut self.scratch);
        let dt = 1.0 / 60.0;
        match &self.cores {
            Some(jobs) => solve_large(&settings, dt, work, manifolds, scratch, jobs),
            None => solve(&settings, dt, work, manifolds, &mut self.joints, scratch),
        }
        [self.bodies.len() - 1, self.manifolds.len()]
    }
}

/// The patch between box `a` with half sizes `half` and box `b`.
fn between(a: usize, at_a: Vec3, half: Vec3, b: usize, at_b: Vec3) -> Option<Manifold> {
    let shape = |half_extents| Convex::Box { half_extents };
    let place = |position| Placement {
        position,
        rotation: Quat::IDENTITY,
    };
    let (p, q) = (shape(half), shape(HALF));
    let found = contact(&p, &place(at_a), &q, &place(at_b), 0.02, &mut Finder::new())?;
    let mut out = Manifold {
        bodies: [a as u32, b as u32],
        normal: found.normal,
        count: found.points().len(),
        friction: 0.5,
        ..Manifold::default()
    };
    for (to, p) in out.points.iter_mut().zip(found.points()) {
        to.place = at_a + p.on_a;
        to.gap = p.gap;
    }
    Some(out)
}
