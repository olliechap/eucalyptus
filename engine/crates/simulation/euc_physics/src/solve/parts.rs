//! One big island over many cores.
//!
//! **Parts.** The island is cut in halves along its longest side until none has more than [`PART`] bodies. What the bodies of a
//! part do to each other is that part's own affair, and so are their contacts with the ground, so in each pass the parts are solved side
//! by side: first the contacts within each, then on the calling thread those across two parts, and then each one's with
//! what is fixed, so that the ground has the last word here too.
//!
//! How it is cut goes by where the bodies are and by nothing else, so any number of workers gives the same bits. Each part has
//! copies of all that it reads and writes, and the contacts across parts have copies of their bodies' speeds, which are
//! fetched before a pass and given back after.
//!
//! An island with joints is not cut: its joints are solved together (`ties.rs`).

use euc_kernel::JobSystem;
use euc_math::Vec3;

use super::blocks::{Blocks, Brake};
use super::contact::Manifold;
use super::motion::{Body, Motion, Speed};
use super::spin::Spins;
use super::{Settings, Soft};

/// The most bodies of a part.
const PART: usize = 512;

/// Contacts that are solved one after another, and which of the caller's they are.
#[derive(Default)]
struct Set {
    manifolds: Vec<Manifold>,
    of: Vec<u32>,
    blocks: Blocks,
}

impl Set {
    fn clear(&mut self) {
        self.manifolds.clear();
        self.of.clear();
    }

    fn push(&mut self, i: usize, bodies: [u32; 2], m: &Manifold) {
        self.manifolds.push(Manifold { bodies, ..*m });
        self.of.push(i as u32);
    }

    fn store(&mut self, manifolds: &mut [Manifold]) {
        for (m, i) in self.manifolds.iter().zip(&self.of) {
            let to = &mut manifolds[*i as usize];
            let bodies = to.bodies;
            *to = Manifold { bodies, ..*m };
        }
    }
}

/// Bodies that are solved together, those that are fixed after the others.
#[derive(Default)]
struct Part {
    bodies: Vec<Body>,
    /// Which of the caller's each is.
    of: Vec<u32>,
    /// How many of them move.
    moving: usize,
    motions: Vec<Motion>,
    speeds: Vec<Speed>,
    began: Vec<Speed>,
    brought: Vec<Speed>,
    spins: Spins,
    within: Set,
    ground: Set,
}

/// What the parts do side by side.
#[derive(Clone, Copy)]
enum Stage {
    Begin,
    /// To the first contacts of a substep.
    Start,
    PushOut,
    Move,
    /// From one pass after the bodies moved to the next.
    Hold,
    End,
    /// The last of a substep.
    Bounce,
    Store,
}

/// How a tick is solved.
#[derive(Clone, Copy)]
struct Way<'a> {
    settings: &'a Settings,
    /// A substep, in seconds, and how many there are in one.
    h: f32,
    rate: f32,
    soft: Soft,
    brake: Brake,
}

impl Part {
    /// The place here of body `b`, which is fixed. It is copied in if it is not here yet.
    fn fixed(&mut self, b: u32, body: &Body) -> u32 {
        let known = self.of[self.moving..].iter().position(|o| *o == b);
        let at = known.unwrap_or_else(|| {
            self.bodies.push(*body);
            self.of.push(b);
            self.of.len() - 1 - self.moving
        });
        (self.moving + at) as u32
    }

    fn run(&mut self, stage: Stage, way: &Way) {
        let (settings, h) = (way.settings, way.h);
        let (within, ground) = (&mut self.within, &mut self.ground);
        match stage {
            Stage::Begin => {
                self.motions.clear();
                self.motions.extend(self.bodies.iter().map(Motion::new));
                self.motions.push(Motion::new(&Body::default()));
                self.speeds.clear();
                self.speeds.extend(self.bodies.iter().map(Speed::from));
                self.speeds.push(Speed::NONE);
                self.spins.begin(&self.bodies, h);
                for set in [within, ground] {
                    set.blocks
                        .begin(&set.manifolds, &self.bodies, &self.motions);
                }
            }
            Stage::Start => {
                self.began.clone_from(&self.speeds);
                let bodies = self.bodies.iter().zip(&self.motions);
                for ((body, motion), speed) in bodies.zip(&mut self.speeds) {
                    motion.push(speed, body, settings.gravity, h);
                }
                (within.blocks).warm_start(&mut self.speeds, &self.motions, &way.brake);
                (ground.blocks).warm_start(&mut self.speeds, &self.motions, &way.brake);
            }
            Stage::PushOut => {
                self.brought.clone_from(&self.speeds);
                let most = settings.push_speed;
                (within.blocks).push_out(&mut self.speeds, way.soft, most, way.rate);
            }
            Stage::Move => {
                let most = settings.push_speed;
                (ground.blocks).push_out(&mut self.speeds, way.soft, most, way.rate);
                self.spins.go(&mut self.speeds, &mut self.motions, h);
                within.blocks.look(&self.motions);
                ground.blocks.look(&self.motions);
                within.blocks.hold(&mut self.speeds, way.rate);
            }
            Stage::Hold => {
                ground.blocks.hold(&mut self.speeds, way.rate);
                within.blocks.hold(&mut self.speeds, way.rate);
            }
            Stage::End => {
                ground.blocks.hold(&mut self.speeds, way.rate);
                for set in [&mut *within, ground] {
                    set.blocks
                        .tally(settings.knock_speed, &self.began, &self.brought);
                }
                within
                    .blocks
                    .bounce(&mut self.speeds, settings.bounce_speed);
            }
            Stage::Bounce => ground
                .blocks
                .bounce(&mut self.speeds, settings.bounce_speed),
            Stage::Store => {
                for set in [within, ground] {
                    set.blocks.store(&mut set.manifolds);
                }
                self.spins.store(&self.speeds, &mut self.bodies);
            }
        }
    }
}

/// The contacts across two parts.
#[derive(Default)]
struct Across {
    set: Set,
    /// Each of their bodies: its part and its place there.
    ends: Vec<[u32; 2]>,
    bodies: Vec<Body>,
    motions: Vec<Motion>,
    speeds: Vec<Speed>,
    began: Vec<Speed>,
    brought: Vec<Speed>,
}

impl Across {
    /// Copies something of each of the bodies from its part.
    fn fetch<T: Copy>(ends: &[[u32; 2]], parts: &[Part], to: &mut [T], of: fn(&Part) -> &[T]) {
        for ([part, at], to) in ends.iter().zip(to) {
            *to = of(&parts[*part as usize])[*at as usize];
        }
    }

    /// Has `solve` change the speeds that its bodies have now.
    fn pass(&mut self, parts: &mut [Part], solve: impl FnOnce(&mut Blocks, &mut [Speed])) {
        Across::fetch(&self.ends, parts, &mut self.speeds, |p| &p.speeds);
        solve(&mut self.set.blocks, &mut self.speeds);
        for ([part, at], speed) in self.ends.iter().zip(&self.speeds) {
            parts[*part as usize].speeds[*at as usize] = *speed;
        }
    }
}

/// Working memory for [`Parts::solve`].
#[derive(Default)]
pub(super) struct Parts {
    /// As many as there have been. The first `count` are in use.
    parts: Vec<Part>,
    across: Across,
    /// The bodies that move, part by part.
    order: Vec<u32>,
    /// For each body its part and its place there, and its place among those of `across`.
    places: Vec<[u32; 3]>,
}

const NONE: u32 = u32::MAX;

/// Halves `run` along its longest side until none has more than [`PART`], and gives each to `each`.
fn cut(run: &mut [u32], bodies: &[Body], each: &mut impl FnMut(&[u32])) {
    if run.len() <= PART {
        each(run);
        return;
    }
    let centre = |i: &u32| bodies[*i as usize].centre;
    let first = centre(&run[0]);
    let both =
        |a: Vec3, b: Vec3, f: fn(f32, f32) -> f32| Vec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z));
    let (low, high) = run
        .iter()
        .map(centre)
        .fold((first, first), |(low, high), c| {
            (both(low, c, f32::min), both(high, c, f32::max))
        });
    let size = high - low;
    let along: fn(Vec3) -> f32 = match (size.x >= size.y && size.x >= size.z, size.y >= size.z) {
        (true, _) => |c| c.x,
        (false, true) => |c| c.y,
        _ => |c| c.z,
    };
    let half = run.len() / 2;
    run.select_nth_unstable_by(half, |a, b| {
        let (p, q) = (along(centre(a)), along(centre(b)));
        p.total_cmp(&q).then(a.cmp(b))
    });
    let (one, other) = run.split_at_mut(half);
    cut(one, bodies, each);
    cut(other, bodies, each);
}

impl Parts {
    /// Shares out the bodies and the contacts, and returns how many parts there are.
    fn share_out(&mut self, bodies: &[Body], manifolds: &[Manifold]) -> usize {
        let Parts {
            parts,
            across,
            order,
            places,
        } = self;
        places.clear();
        places.resize(bodies.len(), [NONE; 3]);
        order.clear();
        let moving = bodies.iter().enumerate().filter(|(_, b)| !b.is_fixed());
        order.extend(moving.map(|(i, _)| i as u32));
        let mut count = 0;
        cut(order, bodies, &mut |run| {
            if parts.len() == count {
                parts.push(Part::default());
            }
            let part = &mut parts[count];
            part.within.clear();
            part.ground.clear();
            part.of.clear();
            part.of.extend_from_slice(run);
            // In the caller's order, which is the same whichever way they were halved.
            part.of.sort_unstable();
            part.moving = run.len();
            part.bodies.clear();
            for (at, i) in part.of.iter().enumerate() {
                part.bodies.push(bodies[*i as usize]);
                places[*i as usize] = [count as u32, at as u32, NONE];
            }
            count += 1;
        });
        // What is fixed goes on at its velocity too, and the first part has all of it.
        if let Some(first) = parts.first_mut() {
            for (i, body) in bodies.iter().enumerate().filter(|(_, b)| b.is_fixed()) {
                first.bodies.push(*body);
                first.of.push(i as u32);
            }
        }
        across.set.clear();
        across.ends.clear();
        across.bodies.clear();
        for (i, m) in manifolds.iter().enumerate() {
            let [a, b] = m.bodies.map(|b| places[b as usize]);
            let (part, set) = match [a[0], b[0]] {
                [NONE, NONE] => continue,
                [p, NONE] | [NONE, p] => (p, 1),
                [p, q] if p == q => (p, 0),
                _ => {
                    let ends = m.bodies.map(|b| {
                        let place = &mut places[b as usize];
                        if place[2] == NONE {
                            place[2] = across.ends.len() as u32;
                            across.ends.push([place[0], place[1]]);
                            across.bodies.push(bodies[b as usize]);
                        }
                        place[2]
                    });
                    across.set.push(i, ends, m);
                    continue;
                }
            };
            let part = &mut parts[part as usize];
            if set == 0 {
                part.within.push(i, [a[1], b[1]], m);
                continue;
            }
            let ends = [(a, m.bodies[0]), (b, m.bodies[1])].map(|(place, b)| match place[0] {
                NONE => part.fixed(b, &bodies[b as usize]),
                _ => place[1],
            });
            part.ground.push(i, ends, m);
        }
        count
    }

    /// Moves the bodies of an island without joints as [`super::solve`] does.
    pub fn solve(
        &mut self,
        settings: &Settings,
        dt: f32,
        bodies: &mut [Body],
        manifolds: &mut [Manifold],
        jobs: &JobSystem,
    ) {
        let count = self.share_out(bodies, manifolds);
        let h = dt / settings.substeps.max(1) as f32;
        let way = Way {
            settings,
            h,
            rate: 1.0 / h,
            soft: Soft::new(settings.stiffness, settings.damping, settings.sag, h),
            brake: Brake::new(settings),
        };
        let parts = &mut self.parts[..count];
        let across = &mut self.across;
        let all = |parts: &mut [Part], stage: Stage| {
            jobs.parallel_chunks_mut(parts, 1, |_, parts| {
                parts.iter_mut().for_each(|p| p.run(stage, &way));
            });
        };
        all(parts, Stage::Begin);
        // One more, for the lanes that have no body.
        across.motions.clear();
        across.motions.extend(across.bodies.iter().map(Motion::new));
        across.motions.push(Motion::new(&Body::default()));
        for speeds in [&mut across.speeds, &mut across.began, &mut across.brought] {
            speeds.clear();
            speeds.resize(across.bodies.len() + 1, Speed::NONE);
        }
        (across.set.blocks).begin(&across.set.manifolds, &across.bodies, &across.motions);
        for _ in 0..settings.substeps.max(1) {
            all(parts, Stage::Start);
            let motions = std::mem::take(&mut across.motions);
            across.pass(parts, |blocks, speeds| {
                blocks.warm_start(speeds, &motions, &way.brake);
            });
            across.motions = motions;
            all(parts, Stage::PushOut);
            across.pass(parts, |blocks, speeds| {
                blocks.push_out(speeds, way.soft, settings.push_speed, way.rate);
            });
            all(parts, Stage::Move);
            Across::fetch(&across.ends, parts, &mut across.motions, |p| &p.motions);
            across.set.blocks.look(&across.motions);
            for pass in 0..settings.passes {
                if pass > 0 {
                    all(parts, Stage::Hold);
                }
                across.pass(parts, |blocks, speeds| blocks.hold(speeds, way.rate));
            }
            all(parts, Stage::End);
            Across::fetch(&across.ends, parts, &mut across.began, |p| &p.began);
            Across::fetch(&across.ends, parts, &mut across.brought, |p| &p.brought);
            let (began, brought) = (&across.began, &across.brought);
            (across.set.blocks).tally(settings.knock_speed, began, brought);
            across.pass(parts, |blocks, speeds| {
                blocks.bounce(speeds, settings.bounce_speed);
            });
            all(parts, Stage::Bounce);
        }
        all(parts, Stage::Store);
        across.set.blocks.store(&mut across.set.manifolds);
        across.set.store(manifolds);
        for part in parts {
            part.within.store(manifolds);
            part.ground.store(manifolds);
            for (body, i) in part.bodies.iter().zip(&part.of) {
                bodies[*i as usize] = *body;
            }
        }
    }
}
