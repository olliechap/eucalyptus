//! The whole step in-house (PHYS-10b), behind an internal switch,
//! [`PhysicsWorldDesc::in_house_step`](crate::PhysicsWorldDesc).
//!
//! The backend still holds the bodies and colliders, and its tree says which colliders are near each other. The rest
//! of a tick is here:
//!
//! 1. **Changes.** What the game made, moved or took away since the last step is found by comparing with what
//!    this left behind, and wakes what touched it.
//! 2. **Pairs.** The tree is told where the moving colliders are, and gives the pairs that came and went. They are
//!    kept in the order of their colliders' handles, so nothing depends on how the tree is laid out.
//! 3. **Contacts.** Each pair with a moving side is asked for its patches ([`Detector::find`]), or keeps those
//!    it has if it has hardly moved since they were found. The ground
//!    beside it and the bodies' way through the tick then thin out. Each patch takes last tick's impulses: a point
//!    those of the same name, and what a lost point held is shared among those near it, so nothing that
//!    carried weight is dropped at once.
//! 4. **Islands.** Moving bodies that touch are one island, found anew each tick and solved in the order of their
//!    lowest body ([`solve`]). A kinematic body joins nothing: it is in every island it touches. What the game pushed
//!    into the ground since the last step works through the tick as a force ([`solve::spread`]).
//! 5. **Sweeps.** A body that went far for its size and into something solid is put back to where it met it ([`sweep`]).
//! 6. **Sleep.** An island sleeps when each of its bodies has been slow enough for long enough, by the backend's
//!    own measure, and no kinematic body moves against it. A sleeping body is not looked at, and its pairs keep
//!    what they had. It wakes with its whole island.
//!
//! A step of some bodies only ([`PhysicsWorld::step_subset`]) takes every other dynamic body for a wall ([`Kind::Held`]): it
//! is not moved, woken or written to. What would have woken it does so in the next step that it is in.
//!
//! Events go out in the backend's form, so what turns them into the game's is the same for both steps.

pub(super) mod kept;
mod sweep;

use rapier3d::prelude::CoefficientCombineRule;

use super::*;
use crate::detect::{self, Around, Form, Judged};
use crate::narrow::{Patch, PatchPoint, Weighed};
use crate::pool::Pool;
use crate::solve::{self, solve, solve_large, Held as Hold, Kick, Manifold, Motor};

type Collider = rp::ColliderHandle;
type Body = rp::RigidBodyHandle;

/// The least cosine between two patches' normals for the impulses of one to go to the other.
const FACES: f32 = 0.9;
/// How many times as long as the last substep one may be for the impulses to grow with it. Part of them pushes overlaps
/// out, which are no smaller after a tick of next to no time.
const LONGER: f32 = 8.0;
/// A push of over twice the last tick's is a blow. As the square.
const BLOW: f32 = 4.0;
/// How long a push has to go on before it works through the tick on a body on joints, in seconds, about.
const LASTS: f32 = 1.0;
/// How far a point may have moved, in metres, and still be the one of the same name. A feature of a mesh may be at one
/// end of a barrel now and have been at its middle.
const SAME: f32 = 0.02;
/// How many pairs a job finds the contacts of. With fewer than this to look at the calling thread does.
const PAIRS: usize = 64;
/// Islands without joints are solved together until they have this many bodies.
const TOGETHER: usize = 128;
/// How far one of a pair may go and turn beside the other, in metres and radians, before their contacts are looked for anew.
const MOVED: f32 = 1e-4;
const TURNED: f32 = 1e-3;
/// The substeps in a second: six in a tick at 60 Hz, three at 128.
const SUBSTEPS_PER_SECOND: f32 = 360.0;

/// The substeps of a tick of `dt` seconds.
pub(super) fn substeps(dt: f32) -> u32 {
    (dt * SUBSTEPS_PER_SECOND).round().max(2.0) as u32
}

fn key(c: Collider) -> (u32, u32) {
    c.into_raw_parts()
}

/// What colliders and their pairs are in order by: the rank, which is the same in every region, and then the region's
/// handle, for those that have none.
type Order = (u64, (u32, u32));

/// The colliders with their orders, the first of the two before the second.
fn in_order(a: (Collider, u64), b: (Collider, u64)) -> [(Collider, u64); 2] {
    let of = |(c, rank): (Collider, u64)| (rank, key(c));
    if of(a) < of(b) {
        [a, b]
    } else {
        [b, a]
    }
}

fn index(b: Body) -> usize {
    b.into_raw_parts().0 as usize
}

fn place(joint: rp::ImpulseJointHandle) -> usize {
    joint.into_raw_parts().0 as usize
}

/// What the step keeps from tick to tick. A full snapshot has it.
#[derive(Clone, Default)]
pub(super) struct Own {
    /// By their colliders' [`Order`]s, the first of each pair the lower.
    pairs: Vec<Pair>,
    /// The same pairs by their second collider, with their places in `pairs`.
    turned: Vec<(Order, u32)>,
    /// The generation and the rank of each collider that a pair was made of, by index.
    ranks: Vec<(u32, u64)>,
    /// The places in `pairs` of those that a step must look at: all but those of two static bodies that nothing was done to, as the
    /// pieces of a frozen heap are.
    mobile: Vec<u32>,
    /// Whether `mobile` is to be made anew.
    is_mobile_stale: bool,
    /// What each body was as the last step ended, by index.
    known: Vec<Known>,
    /// Colliders whose pairs the tree must look for anew.
    fresh: Vec<Collider>,
    /// The joints, by index.
    joints: Vec<Tie>,
    /// The last tick's substep, in seconds, which the impulses are for.
    substep: f32,
    /// Whether `pairs` has some that a restore put there and the tree has yet to find.
    has_guests: bool,
}

/// A body as the last step left it.
#[derive(Clone, Copy)]
struct Known {
    generation: u32,
    pose: Pose,
    /// Its velocity and turning, by which one that the game has pushed since is told.
    speed: [Vec3; 2],
    /// How much the game had added to its velocity before the last step, squared.
    kicked: f32,
    /// What the game has added to its velocity and its turning on average over about the last [`LASTS`] seconds, per second.
    steady: [Vec3; 2],
    colliders: usize,
    is_fixed: bool,
    /// Asleep and at rest, rather than on its way there.
    is_settled: bool,
    /// Moved in the last step, after the tree was told where it is.
    is_moved: bool,
    /// A restore put it where `pose` is, and its colliders have yet to follow.
    is_displaced: bool,
    /// A restore made it anew in this region, as it was in the snapshot: that it is new here is no change.
    is_remade: bool,
    /// Something happened that wakes it while a step held it.
    is_roused: bool,
}

impl Known {
    /// Whether nothing was done to a static body: it is where it was, with the colliders that it had.
    fn is_undisturbed(&self, rb: &rp::RigidBody) -> bool {
        let is_noted = self.is_moved || self.is_displaced || self.is_roused;
        #[cfg(feature = "test-faults")]
        let is_noted = is_noted || crate::faults::all_pairs();
        !is_noted && self.colliders == rb.colliders().len() && self.pose == *rb.position()
    }
}

/// What the step keeps of a joint.
#[derive(Clone, Copy, Default)]
struct Tie {
    /// `None` where there is no joint.
    joint: Option<(rp::ImpulseJointHandle, [Body; 2])>,
    hold: Hold,
    /// All that it pushed and turned the second body in this tick, 0 while its bodies sleep.
    total: [Vec3; 2],
    is_here: bool,
    /// Its place among others, 0 where it has no handle but its region's.
    rank: u64,
}

/// Two colliders near each other.
#[derive(Clone)]
struct Pair {
    colliders: [Collider; 2],
    ranks: [u64; 2],
    bodies: [Body; 2],
    /// Put here by a restore, and not found by the tree yet.
    is_guest: bool,
    /// Whether one is a sensor, which only says that it is met.
    is_sensor: bool,
    is_touching: bool,
    /// The same as this tick's contacts have it, on the way there.
    is_met: bool,
    /// Whether its contacts push.
    is_solid: bool,
    /// The rolling resistance that its materials have, if either has one.
    rolls: Option<f32>,
    /// What its parts are made of, if a side has more than one material.
    covered: Option<Box<Covered>>,
    forms: Option<[Form; 2]>,
    /// Where the second was from the first and how far ahead was looked, when the patches were found.
    asked: Option<(Pose, f32)>,
    /// The middle and the radius of the smaller of the two shapes, in its own frame, and which it is.
    small: (Vec3, f32, usize),
    /// How far each shape goes from where its collider is.
    extents: [f32; 2],
    /// The bodies' centres of mass then.
    centres: [Vec3; 2],
    /// In the first's frame.
    patches: Vec<Patch>,
    /// One for each patch.
    held: Vec<Held>,
}

/// The materials of a pair of which a side has more than one.
#[derive(Clone)]
struct Covered {
    covers: [Option<Arc<Cover>>; 2],
    /// The rolling resistance of a side without a cover, if it has one.
    rolls: [Option<f32>; 2],
    /// One for each patch, from when the patches were found.
    grips: Vec<PatchGrip>,
}

/// What is at each of a patch's points.
#[derive(Clone, Copy)]
struct PatchGrip {
    ids: [[Option<PhysicsMaterialId>; 2]; 4],
    friction: [f32; 4],
    restitution: [f32; 4],
    /// None where no material has one.
    roll: [Option<f32>; 4],
    /// Whether all the points have the same of each.
    is_even: bool,
}

/// Of points that nothing has pushed yet, only those this close to the nearest count: a first hit decides the whole bounce.
const FIRST: f32 = 0.005;

impl Covered {
    fn new(sides: [(Collider, &rp::Collider); 2], covers: &Covers) -> Option<Box<Covered>> {
        let covers = sides.map(|(h, c)| covers.get(h, c).cloned());
        covers.iter().any(Option::is_some).then(|| {
            Box::new(Covered {
                covers,
                rolls: sides.map(|(_, c)| rolling_of(c)),
                grips: Vec::new(),
            })
        })
    }

    /// Looks up what is under new patches.
    fn look(&mut self, patches: &[Patch], sides: [&rp::Collider; 2], materials: &MaterialTable) {
        let Covered {
            covers,
            rolls,
            grips,
        } = self;
        grips.clear();
        grips.extend(patches.iter().map(|patch| {
            let mut all = PatchGrip {
                ids: [[None; 2]; 4],
                friction: [0.0; 4],
                restitution: [0.0; 4],
                roll: [None; 4],
                is_even: true,
            };
            for (i, p) in patch.points().iter().enumerate() {
                let ids = [0, 1].map(|s| covers[s].as_ref().map(|c| c.of_part(p.parts[s])));
                let [a, b] = [0, 1].map(|s| match ids[s].map(|id| materials.get(id)) {
                    Some(m) => (Grip::from(m), m.rolling_resistance),
                    None => (Grip::of(sides[s]), rolls[s]),
                });
                all.ids[i] = ids;
                (all.friction[i], all.restitution[i]) = a.0.with(&b.0);
                all.roll[i] = match (a.1, b.1) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                all.is_even &= all.friction[i] == all.friction[0]
                    && all.restitution[i] == all.restitution[0]
                    && all.roll[i] == all.roll[0];
            }
            all
        }));
    }

    /// The materials that were pushed most in this tick.
    fn pushed(
        &self,
        held: &[Held],
        sums: &mut Vec<(PhysicsMaterialId, f32)>,
    ) -> [Option<PhysicsMaterialId>; 2] {
        [0, 1].map(|s| {
            self.covers[s].as_ref()?;
            sums.clear();
            for (grip, held) in self.grips.iter().zip(held) {
                for (p, of) in held.manifold.points[..held.manifold.count]
                    .iter()
                    .zip(&held.of)
                {
                    if let Some(id) = grip.ids[usize::from(*of)][s] {
                        add_push(sums, id, p.total);
                    }
                }
            }
            most_pushed(sums)
        })
    }
}

impl PatchGrip {
    /// The friction and the restitution of the whole: those of its points by how hard each was pushed.
    fn grip(&self, held: &Held) -> (f32, f32) {
        if self.is_even {
            return (self.friction[0], self.restitution[0]);
        }
        let of = |v: &[f32; 4]| mean(held, |i| v[i]);
        (of(&self.friction), of(&self.restitution))
    }

    /// The rolling resistance, `usual` where no material has one.
    fn roll(&self, held: &Held, usual: f32) -> f32 {
        if self.is_even {
            return self.roll[0].unwrap_or(usual);
        }
        mean(held, |i| self.roll[i].unwrap_or(usual))
    }
}

/// The mean of what a patch's points have, by how hard each was pushed. Where all have the same it is that to the bit.
fn mean(held: &Held, of: impl Fn(usize) -> f32) -> f32 {
    let points = &held.manifold.points[..held.manifold.count];
    let of = |i: usize| of(usize::from(held.of[i]));
    if (1..points.len()).all(|i| of(i) == of(0)) {
        return of(0);
    }
    let nearest = points.iter().map(|p| p.gap).fold(f32::MAX, f32::min);
    let is_new = points.iter().all(|p| p.impulse == 0.0);
    let (mut sum, mut all) = (0.0, 0.0);
    for (i, p) in points.iter().enumerate() {
        let weight = match is_new {
            true => f32::from(u8::from(p.gap <= nearest + FIRST)),
            false => p.impulse,
        };
        sum += of(i) * weight;
        all += weight;
    }
    sum / all
}

/// A patch as it is solved.
#[derive(Clone, Copy, Default)]
struct Held {
    manifold: Manifold,
    /// Which of the patch's points each of the manifold's is.
    of: [u8; 4],
    /// What the ground beside it made of the patch where it was found, while that ground is as this says.
    judged: Option<(u64, Option<Judged>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    Absent,
    /// A static body, or one that is where it was told to be.
    Still,
    /// A kinematic body on its way.
    Driven,
    /// A dynamic body that this step leaves alone, and that all others meet as if it could not be moved.
    Held,
    Dynamic,
}

/// A body during a step.
#[derive(Clone, Copy, Default)]
struct Slot {
    kind: Kind,
    /// Whether it is static, so that nothing in the step moves it.
    is_fixed: bool,
    /// Made, moved or given other colliders since the last step.
    is_changed: bool,
    /// The copy of another region's dynamic body that is asleep there. That it is made here or put elsewhere wakes nothing.
    is_sleepers_copy: bool,
    /// Whether its pairs are looked at.
    is_live: bool,
    /// Lost or met something that wakes it.
    is_roused: bool,
    /// A kinematic body moves against it.
    is_driven: bool,
    /// The lowest body of its island, on the way there.
    root: u32,
    /// Whether anything in its island is live, stirring, or not ready to sleep. At the root.
    has: [bool; 3],
    /// Its place in its share.
    place: u32,
    /// Its place among the bodies of its island ([`body_rank`]).
    rank: u64,
}

/// Working memory for the step.
#[derive(Default)]
pub(super) struct Stepper {
    slots: Vec<Slot>,
    /// Whether a body is elsewhere than the tree was told, as the step begins.
    is_any_untold: bool,
    found: Vec<rp::BroadPhasePairEvent>,
    /// Live bodies, and the solved pairs, each with the root of its island.
    bodies: Vec<(u32, Body)>,
    solved: Vec<(u32, u32)>,
    /// To add up what each material of a pair was pushed.
    sums: Vec<(PhysicsMaterialId, f32)>,
    /// Joints with a live body, each with the root of its island.
    joined: Vec<(u32, u32)>,
    shares: Vec<Share>,
    /// One for each of `shares`, and maybe more.
    works: Vec<Work>,
    findings: Pool<Finding>,
    near: Vec<u8>,
    swept: sweep::Swept,
    spare: Spare,
    /// Bodies that are elsewhere than the last step left them.
    moved: Vec<Body>,
    /// The last step's, for its memory.
    pub(super) told: Collector,
    /// Bodies held in this step that something woke.
    pub(super) roused: Vec<Body>,
}

/// Memory of the pairs that came and went.
#[derive(Default)]
struct Spare {
    lost: Vec<[Order; 2]>,
    /// The lists of pairs that are gone, for those that come.
    lists: Vec<(Vec<Patch>, Vec<Held>)>,
    come: Vec<Pair>,
}

/// Working memory to find the contacts of a pair.
#[derive(Default)]
struct Finding {
    /// Last tick's patches and what they held.
    patches: Vec<Patch>,
    held: Vec<Held>,
    sums: Vec<f32>,
}

/// What one job has to find contacts with.
struct Finder<'a> {
    detector: &'a Detector,
    around: &'a Around,
    work: &'a mut detect::Work,
    last: &'a mut Finding,
}

/// Islands that are solved in one go: where theirs start and end in the stepper's `bodies`, `solved` and `joined`.
#[derive(Clone, Copy)]
struct Share {
    starts: [usize; 3],
    ends: [usize; 3],
    /// Whether it is one island that is solved in parts.
    is_large: bool,
}

impl Slot {
    /// Whether its pairs may have changed.
    fn is_looked_at(&self) -> bool {
        self.is_live || self.is_changed
    }
}

impl Stepper {
    /// Whether all lies still: nothing is live, was changed or roused, or has yet to be told to the tree.
    fn is_quiet(&self, own: &Own) -> bool {
        own.fresh.is_empty()
            && !own.has_guests
            && !(self.slots.iter()).any(|s| s.is_looked_at() || s.is_roused)
            && !self.is_any_untold
    }

    /// A step in which nothing happens.
    fn rest(&mut self) {
        self.bodies.clear();
        self.solved.clear();
        self.joined.clear();
        self.roused.clear();
    }
}

impl Share {
    fn of(&self, list: usize) -> std::ops::Range<usize> {
        self.starts[list]..self.ends[list]
    }
}

/// What all shares read of the stepper.
struct Shared<'a> {
    slots: &'a [Slot],
    bodies: &'a [(u32, Body)],
    solved: &'a [(u32, u32)],
    joined: &'a [(u32, u32)],
    jobs: &'a JobSystem,
}

/// A share as it is solved.
#[derive(Default)]
struct Work {
    bodies: Vec<solve::Body>,
    /// One for each of `bodies`, and how much the game added to the speed of each that is no kinematic one, squared.
    kicks: Vec<Kick>,
    kicked: Vec<(f32, [Vec3; 2])>,
    /// The places of the kinematic bodies, by index.
    driven: Vec<(u32, u32)>,
    manifolds: Vec<Manifold>,
    joints: Vec<solve::Joint>,
    rests: solve::Rests,
    solver: solve::Scratch,
    /// Where each of the dynamic ones ends the tick, `None` for one whose numbers are no longer finite.
    ends: Vec<Option<Pose>>,
    swept: sweep::Swept,
}

impl Stepper {
    /// Wakes what is in a body's place.
    fn rouse(&mut self, body: Body) {
        if let Some(slot) = self.slots.get_mut(index(body)) {
            slot.is_roused = true;
        }
    }

    fn root(&mut self, mut i: u32) -> u32 {
        while self.slots[i as usize].root != i {
            let up = self.slots[self.slots[i as usize].root as usize].root;
            self.slots[i as usize].root = up;
            i = up;
        }
        i
    }

    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.root(a), self.root(b));
        self.slots[a.max(b) as usize].root = a.min(b);
    }
}

impl Own {
    /// What is known of a body, or a blank to be filled in if it has not been seen yet.
    fn known_of(&mut self, body: Body) -> &mut Known {
        let (i, generation) = body.into_raw_parts();
        let blank = Known {
            generation: u32::MAX,
            pose: Pose::IDENTITY,
            speed: [Vec3::ZERO; 2],
            colliders: usize::MAX,
            is_fixed: false,
            kicked: 0.0,
            steady: [Vec3::ZERO; 2],
            is_settled: false,
            is_moved: false,
            is_displaced: false,
            is_remade: false,
            is_roused: false,
        };
        if self.known.len() <= i as usize {
            self.known.resize(i as usize + 1, blank);
        }
        let known = &mut self.known[i as usize];
        if known.generation != generation {
            *known = Known {
                generation,
                ..blank
            };
        }
        known
    }

    /// Notes that a body's state was set to what it is now, asleep or not, and not by a push.
    pub(super) fn restored(&mut self, body: Body, rb: &rp::RigidBody) {
        if let Some(known) = self.known.get_mut(index(body)) {
            known.is_settled = rb.is_sleeping();
            known.speed = speed(rb);
            (known.kicked, known.steady) = (0.0, [Vec3::ZERO; 2]);
            known.is_roused = false;
        }
    }

    /// What a joint pushed and turned in the last tick, in newton seconds and newton metre seconds.
    pub(super) fn joint_pushed(&self, joint: rp::ImpulseJointHandle) -> [Vec3; 2] {
        let tie = self.joints.get(place(joint));
        tie.map_or([Vec3::ZERO; 2], |tie| tie.total)
    }

    /// Takes out what is kept of a joint that goes to another region, so that nothing wakes for it.
    pub(super) fn take_joint(&mut self, joint: rp::ImpulseJointHandle) -> Hold {
        let tie = self.joints.get_mut(place(joint));
        tie.map(std::mem::take).unwrap_or_default().hold
    }

    /// Puts in what [`Own::take_joint`] took out of another.
    pub(super) fn put_joint(
        &mut self,
        joint: rp::ImpulseJointHandle,
        bodies: [Body; 2],
        hold: Hold,
    ) {
        *self.tie(joint) = Tie {
            joint: Some((joint, bodies)),
            hold,
            ..Tie::default()
        };
    }

    fn tie(&mut self, joint: rp::ImpulseJointHandle) -> &mut Tie {
        let i = place(joint);
        if self.joints.len() <= i {
            self.joints.resize(i + 1, Tie::default());
        }
        &mut self.joints[i]
    }

    fn at(&self, a: Collider, b: Collider) -> Option<&Pair> {
        let [a, b] = [self.order(a)?, self.order(b)?];
        let i = self
            .pairs
            .binary_search_by_key(&[a.min(b), a.max(b)], Pair::order);
        i.ok().map(|i| &self.pairs[i])
    }

    /// The pairs with `c`, by the other collider's order within each of its two sides.
    fn of(&self, c: Collider) -> impl Iterator<Item = &Pair> + '_ {
        let [first, second] = self.places_of(c);
        let as_second = self.turned[second].iter();
        let as_second = as_second.map(|(_, i)| &self.pairs[*i as usize]);
        self.pairs[first].iter().chain(as_second)
    }

    /// The order of a collider that a pair was made of.
    fn order(&self, c: Collider) -> Option<Order> {
        let (i, generation) = key(c);
        let known = self.ranks.get(i as usize);
        let known = known.filter(|(g, _)| *g == generation);
        known.map(|(_, rank)| (*rank, (i, generation)))
    }

    /// Notes the ranks of a new pair's colliders.
    fn note_ranks(&mut self, pair: &Pair) {
        for (c, rank) in pair.colliders.iter().zip(pair.ranks) {
            let (i, generation) = key(*c);
            let i = i as usize;
            if self.ranks.len() <= i {
                self.ranks.resize(i + 1, (u32::MAX, 0));
            }
            self.ranks[i] = (generation, rank);
        }
    }

    /// Drops the pairs the tree took back, whose touch has ended if they had one, and puts in the new ones.
    fn merge(
        &mut self,
        found: &[rp::BroadPhasePairEvent],
        (colliders, covers): (&rp::ColliderSet, &Covers),
        events: &mut Vec<rp::CollisionEvent>,
        spare: &mut Spare,
    ) {
        let Spare { lost, lists, come } = spare;
        lost.clear();
        lost.extend(found.iter().filter_map(|e| match e {
            rp::BroadPhasePairEvent::DeletePair(p) => {
                let [a, b] = [self.order(p.collider1)?, self.order(p.collider2)?];
                Some([a.min(b), a.max(b)])
            }
            rp::BroadPhasePairEvent::AddPair(_) => None,
        }));
        lost.sort_unstable();
        if !lost.is_empty() {
            self.pairs.retain_mut(|p| {
                let is_lost = lost.binary_search(&p.order()).is_ok();
                if is_lost && p.is_touching {
                    events.push(p.event(false, rp::CollisionEventFlags::empty()));
                }
                if is_lost && !p.is_sensor {
                    lists.push((std::mem::take(&mut p.patches), std::mem::take(&mut p.held)));
                }
                !is_lost
            });
        }
        for event in found {
            let rp::BroadPhasePairEvent::AddPair(p) = event else {
                continue;
            };
            let Some(mut new) = Pair::new([p.collider1, p.collider2], colliders, covers) else {
                continue;
            };
            // One that is here already is one that a restore put there.
            let there = self.pairs.binary_search_by_key(&new.order(), Pair::order);
            if let Ok(at) = there {
                self.pairs[at].is_guest = false;
                continue;
            }
            self.note_ranks(&new);
            if !new.is_sensor {
                (new.patches, new.held) = lists.pop().unwrap_or_default();
                new.patches.clear();
                new.held.clear();
            }
            come.push(new);
        }
        come.sort_unstable_by_key(Pair::order);
        come.dedup_by_key(|p| p.colliders);
        // From the back, so that only what comes after the first of them is moved.
        let mut old = self.pairs.len();
        let blanks = come.iter();
        let blanks = blanks.map(|p| Pair::blank(p.colliders, p.ranks, p.bodies));
        self.pairs.extend(blanks);
        let mut to = self.pairs.len();
        while let Some(last) = come.last_mut() {
            to -= 1;
            if old > 0 && self.pairs[old - 1].order() > last.order() {
                old -= 1;
                self.pairs.swap(old, to);
            } else {
                std::mem::swap(&mut self.pairs[to], last);
                come.pop();
            }
        }
        self.turn();
    }

    /// Finds the pairs that a step must look at, if they may be others than before.
    fn list_mobile(&mut self, slots: &[Slot]) {
        if !std::mem::take(&mut self.is_mobile_stale) {
            return;
        }
        let is_idle = |b: &Body| {
            let slot = &slots[index(*b)];
            slot.is_fixed && !slot.is_changed
        };
        #[cfg(feature = "test-faults")]
        let is_idle = |b: &Body| is_idle(b) && !crate::faults::all_pairs();
        let pairs = self.pairs.iter().enumerate();
        let mobile = pairs.filter(|(_, p)| !p.bodies.iter().all(is_idle));
        self.mobile.clear();
        self.mobile.extend(mobile.map(|(i, _)| i as u32));
    }

    fn mobile(&self) -> impl Iterator<Item = &Pair> {
        self.mobile.iter().map(|i| &self.pairs[*i as usize])
    }

    /// Lists the pairs by their second collider, once they are others than they were.
    fn turn(&mut self) {
        self.is_mobile_stale = true;
        self.turned.clear();
        let pairs = self.pairs.iter().enumerate();
        self.turned
            .extend(pairs.map(|(i, p)| (p.order()[1], i as u32)));
        self.turned.sort_unstable();
    }
}

impl State {
    /// Notes what a body rests on and carries as impacts already told of.
    pub(super) fn remember_resting(&mut self, body: Body) {
        let Some(rb) = self.bodies.get(body) else {
            return;
        };
        let mut resting = Vec::new();
        for c in rb.colliders() {
            let a = collider_handle(*c);
            self.each_contact_pair(*c, |other, is_touching| {
                let b = collider_handle(other);
                resting.extend(is_touching.then_some((a.min(b), a.max(b))));
            });
        }
        self.impact_pairs.extend(resting);
        self.impact_pairs.sort_unstable();
        self.impact_pairs.dedup();
    }

    /// Calls `f` for each pair with `c`, touching or not, with the other collider and whether they touch.
    pub(super) fn each_contact_pair(&self, c: Collider, mut f: impl FnMut(Collider, bool)) {
        if let Some(own) = &self.own {
            for p in own.of(c).filter(|p| !p.is_sensor) {
                let other = p.colliders[usize::from(p.colliders[0] == c)];
                f(other, p.is_touching);
            }
            return;
        }
        for pair in self.narrow_phase.contact_pairs_with(c) {
            let other = if pair.collider1 == c {
                pair.collider2
            } else {
                pair.collider1
            };
            f(other, pair.has_any_active_contact());
        }
    }

    /// Calls `f` with what `c` may touch: what the last step looked for contacts with. What else the tree has near it goes by where
    /// the bodies were before too, so a world that has gone back may have others.
    pub(super) fn each_near(&self, c: Collider, mut f: impl FnMut(Collider)) {
        let Some(own) = &self.own else {
            return self.each_contact_pair(c, |other, _| f(other));
        };
        let near = own.of(c).filter(|p| !p.is_sensor && p.is_near());
        near.for_each(|p| f(p.colliders[usize::from(p.colliders[0] == c)]));
    }

    /// Whether two colliders touch, or one is a sensor that the other is in.
    pub(super) fn is_touching(&self, a: Collider, b: Collider) -> bool {
        if let Some(own) = &self.own {
            return own.at(a, b).is_some_and(|p| p.is_touching);
        }
        let np = &self.narrow_phase;
        np.contact_pair(a, b)
            .is_some_and(|p| p.has_any_active_contact())
            || np.intersection_pair(a, b) == Some(true)
    }

    /// Calls `f` with each point and normal, in the region, where `c` touches another as the pair's first.
    pub(super) fn each_contact_point(&self, c: Collider, mut f: impl FnMut(Vec3, Vec3)) {
        if let Some(own) = &self.own {
            let pairs = own.of(c).filter(|p| p.colliders[0] == c && p.is_touching);
            for m in pairs.flat_map(|p| &p.held).map(|h| &h.manifold) {
                for p in &m.points[..m.count] {
                    f(p.place, m.normal);
                }
            }
            return;
        }
        let Some(at) = self.colliders.get(c).map(|c| *c.position()) else {
            return;
        };
        for pair in self.narrow_phase.contact_pairs_with(c) {
            if pair.collider1 != c || !pair.has_any_active_contact() {
                continue;
            }
            for manifold in pair.manifolds() {
                for point in &manifold.points {
                    let on = at.transform_point(point.local_p1);
                    f(m3(on), m3(manifold.data.normal));
                }
            }
        }
    }
}

/// The velocity that takes a body from one pose to another in `1 / rate` seconds: of its centre of mass, and its turn.
fn velocity(from: &Pose, to: &Pose, com: Vector, rate: f32) -> (Vector, Vector) {
    let linear = (to.transform_point(com) - from.transform_point(com)) * rate;
    let q = mquat(to.rotation) * mquat(from.rotation).inverse();
    let mut q = if q.w < 0.0 {
        Quat {
            x: -q.x,
            y: -q.y,
            z: -q.z,
            w: -q.w,
        }
    } else {
        q
    };
    // A quarter of the turn, whose arc sine a few terms give.
    for _ in 0..2 {
        q.w += 1.0;
        let k = 1.0 / q.dot(q).sqrt();
        q = Quat {
            x: q.x * k,
            y: q.y * k,
            z: q.z * k,
            w: q.w * k,
        };
    }
    let v = Vector::new(q.x, q.y, q.z);
    let s = v.length_squared();
    let arc = 1.0 + s * (1.0 / 6.0 + s * (3.0 / 40.0 + s * (15.0 / 336.0 + s * (105.0 / 3456.0))));
    (linear, v * (8.0 * arc * rate))
}

/// How far a point of a body may have gone between two poses, at the most.
fn drift(from: &Pose, to: &Pose, com: Vector, extent: f32) -> f32 {
    let q = mquat(to.rotation) * mquat(from.rotation).inverse();
    let turn = Vec3::new(q.x, q.y, q.z).length();
    (to.transform_point(com) - from.transform_point(com)).length() + 2.0 * extent * turn
}

/// Whether the second of a pair is nearly where it was from the first, by where the parts of the `small` one are, which are all
/// that can touch.
fn has_hardly_moved(was: &Pose, now: &Pose, &(middle, radius, side): &(Vec3, f32, usize)) -> bool {
    if was == now {
        return true;
    }
    // Where the point of the second is that was at the middle.
    let on_second = if side == 1 {
        v3(middle)
    } else {
        was.inverse_transform_point(v3(middle))
    };
    let went = now.transform_point(on_second) - was.transform_point(on_second);
    let q = mquat(now.rotation) * mquat(was.rotation).inverse();
    let turn = 2.0 * Vec3::new(q.x, q.y, q.z).length();
    turn < TURNED && went.length() + radius * turn < MOVED
}

fn is_finite(b: &solve::Body) -> bool {
    let sum = b.centre + b.linear + b.angular;
    let r = b.rotation;
    // One that is not finite makes the sum so, and none of these comes near the greatest number there is.
    (sum.x + sum.y + sum.z + r.x + r.y + r.z + r.w).is_finite()
}

/// A dynamic body as the solver has it.
fn solver_body(rb: &rp::RigidBody) -> solve::Body {
    let props = rb.mass_properties();
    let local = &props.local_mprops;
    let locked = rb.locked_axes();
    let turns = |axis| f32::from(u8::from(!locked.contains(axis)));
    let free = |v: f32, inverse: f32| if inverse > 0.0 { v } else { 0.0 };
    let (v, w) = (m3(rb.linvel()), m3(rb.angvel()));
    // Shapes may weigh more than a description may say. Nothing pushes such a body.
    let inverse_mass = if local.inv_mass < 1.0 / MAX_MASS {
        Vec3::ZERO
    } else {
        m3(props.effective_inv_mass)
    };
    let turns = Vec3::new(
        turns(rp::LockedAxes::ROTATION_LOCKED_X),
        turns(rp::LockedAxes::ROTATION_LOCKED_Y),
        turns(rp::LockedAxes::ROTATION_LOCKED_Z),
    );
    solve::Body {
        centre: m3(rb.center_of_mass()),
        rotation: mquat(*rb.rotation() * local.principal_inertia_local_frame),
        linear: Vec3::new(
            free(v.x, inverse_mass.x),
            free(v.y, inverse_mass.y),
            free(v.z, inverse_mass.z),
        ),
        angular: Vec3::new(w.x * turns.x, w.y * turns.y, w.z * turns.z),
        inverse_mass,
        inverse_inertia: m3(local.inv_principal_inertia),
        turns,
        force: m3(rb.user_force()),
        torque: m3(rb.user_torque()),
        push: Vec3::ZERO,
        spin: Vec3::ZERO,
        gravity_scale: rb.gravity_scale(),
        linear_damping: rb.linear_damping(),
        angular_damping: rb.angular_damping(),
    }
}

/// The least half-thickness of a shape.
fn thickness(shape: &dyn rp::Shape) -> f32 {
    match shape.as_cylinder() {
        // The backend takes a flat one's radius.
        Some(c) => c.half_height.min(c.radius),
        None => shape.ccd_thickness(),
    }
}

/// How much farther a collider may reach some way as its body turns for `dt`: by no more than what sticks out of the ball in
/// its middle goes about the centre. A hull and a compound have none to go by: the middle of what is round them is not theirs.
pub(crate) fn turns_out(c: &rp::Collider, rb: &rp::RigidBody, dt: f32) -> f32 {
    let turn = rb.angvel().length() * dt;
    if turn == 0.0 {
        return 0.0;
    }
    let ball = c.shape().compute_bounding_sphere(c.position());
    let off = (ball.center() - rb.center_of_mass()).length();
    let far = ball.radius();
    let near = match c.shape().as_typed_shape() {
        rp::TypedShape::ConvexPolyhedron(_) | rp::TypedShape::Compound(_) => 0.0,
        _ => thickness(c.shape()).min(far),
    };
    (turn * (off + (far * far - near * near).sqrt())).min(2.0 * off + far - near)
}

impl Hooks<'_> {
    /// How far ahead the contacts of a pair are looked for, as the backend does, or `None` when the two do not come
    /// near within the tick.
    fn ahead(
        &self,
        colliders: [&rp::Collider; 2],
        bodies: [&rp::RigidBody; 2],
        stands: [bool; 2],
    ) -> Option<f32> {
        let most = bodies.map(rp::RigidBody::soft_ccd_prediction);
        if most == [0.0; 2] {
            return Some(self.prediction);
        }
        let [v1, v2] = [0, 1].map(|i| {
            let way = bodies[i].linvel() * if stands[i] { 0.0 } else { self.dt };
            way.clamp_length_max(most[i])
        });
        let turned: f32 = [0, 1]
            .map(|i| match stands[i] {
                true => 0.0,
                false => turns_out(colliders[i], bodies[i], self.dt).min(most[i]),
            })
            .iter()
            .sum();
        let [a, b] = colliders.map(|c| c.compute_aabb());
        let way = v2 - v1;
        let swept = b.merged(&Aabb::new(b.mins + way, b.maxs + way));
        a.loosened(self.prediction + turned)
            .intersects(&swept)
            .then(|| self.prediction.max(way.length() + turned))
    }

    /// Whether nothing of a pair goes farther in the tick than contacts are looked for at the least, by less than
    /// [`Hooks::ahead`] takes to tell. `extents` is how far each shape goes from where its collider is.
    fn is_slow(
        &self,
        colliders: [&rp::Collider; 2],
        bodies: [&rp::RigidBody; 2],
        extents: [f32; 2],
    ) -> bool {
        let fastest = [0, 1].map(|i| {
            let (c, rb) = (colliders[i], bodies[i]);
            let turn = rb.angvel().length();
            if turn == 0.0 {
                return rb.linvel().length();
            }
            let off = c.position().translation - rb.center_of_mass();
            rb.linvel().length() + turn * (off.length() + extents[i])
        });
        (fastest[0] + fastest[1]) * self.dt < self.prediction
    }

    /// Finds where a pair of solid colliders touches, or may within the tick. A body that `stands` stays where it is,
    /// whatever its velocity.
    fn touch(&self, pair: &mut Pair, stands: [bool; 2], st: &State, by: &mut Finder) {
        let detector = by.detector;
        let [Some(c1), Some(c2)] = pair.colliders.map(|c| st.colliders.get(c)) else {
            return;
        };
        let [Some(rb1), Some(rb2)] = pair.bodies.map(|b| st.bodies.get(b)) else {
            return;
        };
        if pair.forms.is_none() {
            let forms = (detector.form(c1.shape()), detector.form(c2.shape()));
            pair.forms = forms.0.zip(forms.1).map(|(a, b)| [a, b]);
            let [a, b] = [c1, c2].map(|c| c.shape().compute_local_aabb().bounding_sphere());
            let is_second = b.radius() < a.radius();
            let small = if is_second { &b } else { &a };
            pair.small = (m3(small.center()), small.radius(), usize::from(is_second));
            pair.extents = [a, b].map(|ball| ball.center().length() + ball.radius());
        }
        let ahead = match pair.asked.is_some() && self.is_slow([c1, c2], [rb1, rb2], pair.extents) {
            true => Some(self.prediction),
            false => self.ahead([c1, c2], [rb1, rb2], stands),
        };
        let (Some(forms), Some(ahead)) = (&pair.forms, ahead) else {
            pair.asked = None;
            pair.patches.clear();
            pair.held.clear();
            return;
        };
        let at = *c1.position();
        let pos12 = at.inv_mul(c2.position());
        std::mem::swap(&mut by.last.held, &mut pair.held);
        // What has hardly moved touches where it did.
        let asked = pair
            .asked
            .filter(|(then, far)| *far >= ahead && has_hardly_moved(then, &pos12, &pair.small));
        let then = match asked {
            Some((then, _)) => then,
            None => {
                pair.asked = Some((pos12, ahead));
                let last = &mut by.last.patches;
                std::mem::swap(last, &mut pair.patches);
                Detector::find(by.work, forms, &pos12, ahead, last, &mut pair.patches);
                pos12
            }
        };
        let friction = CoefficientCombineRule::combine(
            c1.friction(),
            c2.friction(),
            c1.friction_combine_rule(),
            c2.friction_combine_rule(),
        );
        let restitution = CoefficientCombineRule::combine(
            c1.restitution(),
            c2.restitution(),
            c1.restitution_combine_rule(),
            c2.restitution_combine_rule(),
        );
        pair.held.clear();
        let beside = by.around.stamp(pair.colliders);
        for (k, patch) in pair.patches.iter().enumerate() {
            let mut normal = m3(at.rotation * v3(patch.normal));
            let mut ends = [([Vec3::ZERO; 2], 0.0, 0u8); 4];
            let mut count = 0;
            for (i, p) in patch.points().iter().enumerate() {
                let on = [
                    at.transform_point(v3(p.point.on_a)),
                    c2.position().transform_point(v3(p.point.on_b)),
                ];
                let on_b = v3(p.point.on_b);
                let went = pos12.transform_point(on_b) - then.transform_point(on_b);
                let gap = p.point.gap + went.dot(v3(patch.normal));
                let closes = || {
                    let [v1, v2] = [0, 1].map(|i| {
                        let v = || [rb1, rb2][i].velocity_at_point(on[i]);
                        if stands[i] {
                            Vector::ZERO
                        } else {
                            v()
                        }
                    });
                    gap + (v2 - v1).dot(v3(normal)) * self.dt < self.prediction
                };
                if gap < self.prediction || closes() {
                    ends[count] = (on.map(m3), gap, i as u8);
                    count += 1;
                }
            }
            // It is judged where it was found and not where it is, so that what has hardly moved keeps the answer, and a restored
            // world comes to the same one.
            let mut judged = None;
            if let Some((is_first, stamp)) = beside.filter(|_| count > 0) {
                let last = asked.and_then(|_| by.last.held.get(k)?.judged);
                judged = match last.filter(|(then, _)| *then == stamp) {
                    Some(kept) => Some(kept),
                    None => {
                        let there = match is_first {
                            true => [at, at * then],
                            false => [*c2.position() * then.inverse(), *c2.position()],
                        };
                        let ends = patch.points().iter().map(|p| {
                            let on_a = there[0].transform_point(v3(p.point.on_a));
                            let on_b = there[1].transform_point(v3(p.point.on_b));
                            ([m3(on_a), m3(on_b)], p.point.gap)
                        });
                        let normal = m3(there[0].rotation * v3(patch.normal));
                        let here = &there[usize::from(is_first)];
                        let (pieces, all) = (pair.colliders, &st.colliders);
                        let made =
                            detector.judge(by.around, by.work, pieces, all, here, (normal, ends));
                        Some((stamp, made))
                    }
                };
            }
            let answer = judged;
            let judged = judged.and_then(|j| j.1);
            let is_first = judged.is_some_and(|j| j.is_first);
            match judged.map(|j| j.weighed) {
                None | Some(Weighed::Kept) => {}
                Some(Weighed::Needless) => {
                    let waits = judged.map_or(0, |j| j.waits);
                    let mut left = 0;
                    for i in 0..count {
                        if waits & 1 << ends[i].2 != 0 {
                            ends[left] = ends[i];
                            left += 1;
                        }
                    }
                    count = left;
                }
                Some(Weighed::Leaned(to)) => normal = if is_first { to } else { -to },
                Some(Weighed::Turned(turned)) => {
                    // No more points than there were: each writes its impulse to one of the patch's.
                    count = turned.points().len().min(patch.points().len());
                    // Where the body's side of it has gone since.
                    let ground = usize::from(!is_first);
                    let moved = |p: Vec3| {
                        let there = match is_first {
                            true => then.inverse() * at.inverse(),
                            false => then * c2.position().inverse(),
                        };
                        let on_body = there.transform_point(v3(p));
                        m3([c1, c2][1 - ground].position().transform_point(on_body))
                    };
                    let points = turned.points().iter().enumerate();
                    for (end, (i, (on_ground, gap))) in ends[..count].iter_mut().zip(points) {
                        let was = *on_ground + turned.normal * *gap;
                        let gap = gap + (moved(was) - was).dot(turned.normal);
                        let on_body = *on_ground + turned.normal * gap;
                        let on = if is_first {
                            [*on_ground, on_body]
                        } else {
                            [on_body, *on_ground]
                        };
                        *end = (on, gap, i as u8);
                    }
                    normal = if is_first {
                        turned.normal
                    } else {
                        -turned.normal
                    };
                }
            }
            let mut held = Held {
                manifold: Manifold {
                    normal,
                    friction,
                    restitution,
                    ..Manifold::default()
                },
                judged: answer,
                ..Held::default()
            };
            let along = v3(normal);
            let turns = [c1, c2].map(|c| c.position().rotation);
            let local = turns.map(|turn| m3(turn.inverse() * along));
            for (on, gap, i) in &ends[..count] {
                let moving = |i: usize| (!stands[i]).then_some([rb1, rb2][i]);
                let sides = [(c1, moving(0)), (c2, moving(1))];
                if *gap > self.prediction && !self.is_met(sides, on, along) {
                    continue;
                }
                let parts = patch.points()[usize::from(*i)].parts;
                let m = &mut held.manifold;
                m.points[m.count] = solve::Point {
                    place: (on[0] + on[1]) * 0.5,
                    gap: *gap,
                    round: [0, 1].map(|s| {
                        let round = forms[s].round(parts[s], local[s]);
                        let axis = m3(turns[s] * v3(round.axis));
                        solve::Round { axis, ..round }
                    }),
                    ..solve::Point::default()
                };
                held.of[m.count] = *i;
                m.count += 1;
            }
            pair.held.push(held);
        }
        let centres = [rb1, rb2].map(|rb| m3(rb.center_of_mass()));
        let moved = [0, 1].map(|i| centres[i] - pair.centres[i]);
        pair.centres = centres;
        pair.carry(by.last, asked.is_some(), moved);
        if let Some(covered) = &mut pair.covered {
            if asked.is_none() || covered.grips.len() != pair.patches.len() {
                covered.look(&pair.patches, [c1, c2], self.materials);
            }
            for (grip, held) in covered.grips.iter().zip(&mut pair.held) {
                (held.manifold.friction, held.manifold.restitution) = grip.grip(held);
            }
        }
        // The tree keeps a pair for a while after its two have parted, and a world that has gone back does not have it then.
        let is_close = |h: &Held| {
            let points = &h.manifold.points[..h.manifold.count];
            points.iter().any(|p| p.gap <= self.prediction)
        };
        if pair.ranks != [0; 2] && !pair.held.iter().any(is_close) {
            let [a, b] = [c1, c2].map(|c| c.compute_broad_phase_aabb(&st.params, &st.bodies));
            if !a.intersects(&b) {
                pair.asked = None;
                pair.patches.clear();
                pair.held.clear();
            }
        }
    }

    /// Whether the bodies' motion reaches a contact found ahead of them (PHYS-57).
    fn is_met(
        &self,
        [(c1, rb1), (c2, rb2)]: [(&rp::Collider, Option<&rp::RigidBody>); 2],
        on: &[Vec3; 2],
        normal: Vector,
    ) -> bool {
        #[cfg(feature = "test-faults")]
        if crate::faults::unreached_kept() {
            return true;
        }
        !stays_apart(
            &self.moving(c1, rb1, v3(on[0])),
            &self.moving(c2, rb2, v3(on[1])),
            normal,
            self.apart,
        )
    }
}

impl Held {
    /// Gives the points of a patch what they had last tick, if all that pressed are still held.
    fn takes(&mut self, was: &Held) -> bool {
        let (now, then) = (&mut self.manifold, &was.manifold);
        let mut to = [None; 4];
        for (k, w) in then.points[..then.count].iter().enumerate() {
            if w.impulse != 0.0 {
                to[k] = self.of[..now.count].iter().position(|of| *of == was.of[k]);
                if to[k].is_none() {
                    return false;
                }
            }
        }
        if now.normal.dot(then.normal) <= FACES {
            return false;
        }
        let mut is_pressed = false;
        for (w, to) in then.points.iter().zip(to) {
            if let Some(to) = to {
                now.points[to].impulse += w.impulse;
                is_pressed = true;
            }
        }
        if is_pressed {
            now.drag += then.drag;
            now.twist += then.twist;
        }
        true
    }
}

impl Pair {
    /// One that the tree has just found, of two colliders in either order.
    fn new([a, b]: [Collider; 2], colliders: &rp::ColliderSet, covers: &Covers) -> Option<Pair> {
        let rank = |c: Collider| Some((c, rank_of(colliders.get(c)?)));
        let [(first, rank), (second, other)] = in_order(rank(a)?, rank(b)?);
        let (a, b) = (colliders.get(first)?, colliders.get(second)?);
        Some(Pair {
            is_sensor: a.is_sensor() || b.is_sensor(),
            rolls: match (rolling_of(a), rolling_of(b)) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            covered: Covered::new([(first, a), (second, b)], covers),
            ..Pair::blank([first, second], [rank, other], [a.parent()?, b.parent()?])
        })
    }

    /// Whether the last step looked for its contacts, so that a snapshot has it.
    fn is_near(&self) -> bool {
        self.is_touching || self.asked.is_some()
    }

    fn order(&self) -> [Order; 2] {
        let [a, b] = self.colliders;
        [(self.ranks[0], key(a)), (self.ranks[1], key(b))]
    }

    fn blank(colliders: [Collider; 2], ranks: [u64; 2], bodies: [Body; 2]) -> Pair {
        Pair {
            colliders,
            ranks,
            bodies,
            is_guest: false,
            is_sensor: false,
            is_touching: false,
            is_met: false,
            is_solid: false,
            rolls: None,
            covered: None,
            forms: None,
            asked: None,
            small: (Vec3::ZERO, 0.0, 0),
            extents: [0.0; 2],
            centres: [Vec3::ZERO; 2],
            patches: Vec::new(),
            held: Vec::new(),
        }
    }

    /// Gives the points last tick's impulses, `s.held` at the points of `s.patches`. All of them: what a point that
    /// is gone held goes to those of the patches that face its way, the nearer the more. `moved` is how far each body
    /// has. With `is_kept` the patches are the same as then, and not in `s`.
    fn carry(&mut self, s: &mut Finding, is_kept: bool, moved: [Vec3; 2]) {
        let then = if is_kept { &self.patches } else { &s.patches };
        for (i, (old, was)) in then.iter().zip(&s.held).enumerate() {
            if is_kept && self.held[i].takes(was) {
                continue;
            }
            let was_at = |k: usize| &old.points()[usize::from(was.of[k])];
            s.sums.clear();
            s.sums.resize(self.held.len(), 0.0);
            for (k, w) in was.manifold.points[..was.manifold.count].iter().enumerate() {
                if w.impulse == 0.0 {
                    continue;
                }
                let o = was_at(k);
                let name = (o.parts, o.point.feature);
                let (mut same, mut whole) = (None, 0.0);
                // On either body, or beside its centre for one that rolls.
                let far = |p: &PatchPoint, now: Vec3| {
                    let went = now - w.place;
                    let ways = [
                        p.point.on_a - o.point.on_a,
                        p.point.on_b - o.point.on_b,
                        went - moved[0],
                        went - moved[1],
                    ];
                    ways.map(|d| d.dot(d)).into_iter().fold(f32::MAX, f32::min)
                };
                let share = |far: f32| 1.0 / (far + 1e-6);
                // Not by the patches, whose normals turn with the first body.
                let facing = |held: &Held| held.manifold.normal.dot(was.manifold.normal) > FACES;
                for (i, (patch, held)) in self.patches.iter().zip(&self.held).enumerate() {
                    if !facing(held) {
                        continue;
                    }
                    for (j, of) in held.of[..held.manifold.count].iter().enumerate() {
                        let p = &patch.points()[usize::from(*of)];
                        let far = far(p, held.manifold.points[j].place);
                        let is_same = (p.parts, p.point.feature) == name && far < SAME * SAME;
                        if same.is_none() && is_same {
                            same = Some((i, j));
                        }
                        whole += share(far);
                    }
                }
                if let Some((i, j)) = same {
                    self.held[i].manifold.points[j].impulse += w.impulse;
                    s.sums[i] += w.impulse;
                    continue;
                }
                for (i, (patch, held)) in self.patches.iter().zip(&mut self.held).enumerate() {
                    if !facing(held) {
                        continue;
                    }
                    for j in 0..held.manifold.count {
                        let p = &patch.points()[usize::from(held.of[j])];
                        let far = far(p, held.manifold.points[j].place);
                        let part = w.impulse * share(far) / whole;
                        held.manifold.points[j].impulse += part;
                        s.sums[i] += part;
                    }
                }
            }
            let whole: f32 = s.sums.iter().sum();
            if whole > 0.0 {
                for (held, sum) in self.held.iter_mut().zip(&s.sums) {
                    held.manifold.drag += was.manifold.drag * (sum / whole);
                    held.manifold.twist += was.manifold.twist * (sum / whole);
                }
            }
        }
    }

    fn event(&self, is_start: bool, flags: rp::CollisionEventFlags) -> rp::CollisionEvent {
        let [a, b] = self.colliders;
        let flags = if self.is_sensor {
            flags | rp::CollisionEventFlags::SENSOR
        } else {
            flags
        };
        if is_start {
            rp::CollisionEvent::Started(a, b, flags)
        } else {
            rp::CollisionEvent::Stopped(a, b, flags)
        }
    }

    fn has_points(&self) -> bool {
        self.held.iter().any(|h| h.manifold.count > 0)
    }

    /// What it pushed this tick, as the backend reports it.
    fn force(&self) -> RawForce {
        let (mut impulse, mut most, mut normal) = (0.0, 0.0, Vec3::ZERO);
        let mut middle = Vec3::ZERO;
        for m in self.held.iter().map(|h| &h.manifold) {
            let points = &m.points[..m.count];
            let pushed: f32 = points.iter().map(|p| p.total).sum();
            impulse += pushed;
            if pushed > most {
                (most, normal) = (pushed, m.normal);
            }
            middle = points.iter().fold(middle, |at, p| at + p.place * p.total);
        }
        let point = if impulse > 0.0 {
            middle * (1.0 / impulse)
        } else {
            Vec3::ZERO
        };
        RawForce {
            c1: self.colliders[0],
            c2: self.colliders[1],
            impulse,
            normal: v3(normal),
            point: v3(point),
            materials: [None; 2],
        }
    }
}

/// Gives what it lies on to each pair that is solved and was not looked at in this tick: a sleeper that a restore put back, and that
/// was struck since.
fn look_under(st: &State, own: &mut Own, solved: &[(u32, u32)], materials: &MaterialTable) {
    for (_, i) in solved {
        let pair = &mut own.pairs[*i as usize];
        let Some(covered) = &mut pair.covered else {
            continue;
        };
        if covered.grips.len() == pair.patches.len() {
            continue;
        }
        if let [Some(c1), Some(c2)] = pair.colliders.map(|c| st.colliders.get(c)) {
            covered.look(&pair.patches, [c1, c2], materials);
        }
    }
}

impl PhysicsWorld {
    /// Takes one tick in-house, of the dynamic bodies `only` lists when given, in the order of their handles, and gives its
    /// events. The caller counts it and notes the kinematic moves.
    pub(super) fn advance_in_house(
        &mut self,
        jobs: &JobSystem,
        dt: f32,
        only: Option<&[BodyHandle]>,
    ) -> Collector {
        let mut collector = std::mem::take(&mut self.stepper.told);
        let (Some(mut own), Some(detector)) = (self.state.own.take(), self.detector.clone()) else {
            return collector;
        };
        let mut s = std::mem::take(&mut self.stepper);
        let hooks = Hooks {
            matrix: &self.desc.matrix,
            gravity: v3(self.desc.gravity),
            dt,
            prediction: self.state.params.prediction_distance(),
            apart: self.state.params.allowed_linear_error(),
            detector: Some(&detector),
            materials: &self.desc.materials,
            // Its pairs have their own.
            covers: &Covers::default(),
        };
        let st = &mut self.state;
        let events = collector.collisions.get_mut();
        let events = events.unwrap_or_else(PoisonError::into_inner);
        note_changes(st, &mut own, &mut s, only, events);
        let substeps = substeps(dt);
        let substep = dt / substeps as f32;
        if own.substep > 0.0 && own.substep != substep {
            own.scale((substep / own.substep).min(LONGER));
        }
        own.substep = substep;
        if s.is_quiet(&own) {
            s.rest();
            st.own = Some(own);
            self.stepper = s;
            return collector;
        }
        lead(st, &s.slots, dt);
        find_pairs(st, &mut own, &mut s, events);
        let near = count_ground(&own, &mut s);
        detector.look_around(
            &st.params,
            &st.broad_phase,
            (&st.bodies, &st.colliders),
            &st.impulse_joints,
            |c| near.get(key(c).0 as usize).is_some_and(|n| *n > 1),
            |a, b| hooks.is_ground(a, b),
        );
        let settings = solve::Settings {
            gravity: self.desc.gravity,
            substeps,
            roll_brake: self.desc.rolling_resistance,
            ..solve::Settings::default()
        };
        #[cfg(feature = "test-faults")]
        let settings = crate::faults::joint_friction(settings);
        find_contacts(st, &mut own, &mut s, jobs, &hooks, &detector, events);
        find_islands(st, &own, &mut s);
        let forces = collector.forces.get_mut();
        let forces = forces.unwrap_or_else(PoisonError::into_inner);
        look_under(st, &mut own, &s.solved, hooks.materials);
        solve_islands(st, &mut own, &mut s, jobs, &settings, &hooks);
        sweep_bullets(st, &mut s, &hooks, events);
        for (_, i) in &s.solved {
            let pair = &own.pairs[*i as usize];
            let mut force = pair.force();
            if force.impulse >= self.desc.impact_impulse_threshold {
                if let Some(covered) = &pair.covered {
                    force.materials = covered.pushed(&pair.held, &mut s.sums);
                }
                forces.push(force);
            }
        }
        settle(st, &mut own, &mut s, dt);
        st.own = Some(own);
        self.stepper = s;
        collector
    }
}

impl Own {
    /// Scales the impulses to substeps `by` times as long.
    fn scale(&mut self, by: f32) {
        for held in self.pairs.iter_mut().flat_map(|p| &mut p.held) {
            scale(&mut held.manifold, by);
        }
        self.joints.iter_mut().for_each(|t| t.hold.scale(by));
    }
}

/// Scales what a manifold holds to substeps `by` times as long.
fn scale(m: &mut Manifold, by: f32) {
    m.drag *= by;
    m.twist *= by;
    m.points.iter_mut().for_each(|p| p.impulse *= by);
}

/// Finds what was made, moved or taken away since the last step, says that what touched the gone has ended, and works
/// out who is awake. What a held body is told of here it is told of again in the next step that it is in.
fn note_changes(
    st: &mut State,
    own: &mut Own,
    s: &mut Stepper,
    only: Option<&[BodyHandle]>,
    events: &mut Vec<rp::CollisionEvent>,
) {
    let is_held = |h: Body, rb: &rp::RigidBody| {
        rb.is_dynamic() && only.is_some_and(|l| l.binary_search(&body_handle(h)).is_err())
    };
    let removed = st.colliders.take_removed();
    for c in st.colliders.take_modified().iter() {
        own.fresh.push(*c);
        // Its body may have lost another, and so have as many as it had.
        let body = st.colliders.get(*c).and_then(|c| c.parent());
        if let Some(known) = body.and_then(|b| own.known.get_mut(index(b))) {
            known.colliders = usize::MAX;
        }
    }
    if !removed.is_empty() {
        let (colliders, bodies) = (&st.colliders, &mut st.bodies);
        let mut roused = Vec::new();
        own.pairs.retain(|p| {
            let is_here = p.colliders.map(|c| colliders.contains(c));
            if is_here == [true; 2] {
                return true;
            }
            if p.is_touching {
                events.push(p.event(false, rp::CollisionEventFlags::REMOVED));
                for body in p.bodies.iter().filter(|_| !p.is_sensor) {
                    let is_out = bodies.get(*body).is_some_and(|rb| is_held(*body, rb));
                    // The copy of what is only farther off now rouses it as that itself would, and it may fall asleep as soon.
                    let is_parted = p.colliders.iter().any(|c| st.seam.parted.contains(c));
                    if is_out || is_parted {
                        roused.push(*body);
                    } else if let Some(rb) = bodies.get_mut(*body) {
                        rb.wake_up(true);
                    }
                }
            }
            false
        });
        roused.into_iter().for_each(|b| own.rouse(b));
        own.turn();
        // The tree forgets them first, so that a new collider may have an old one's place.
        let none: [Collider; 0] = [];
        s.found.clear();
        st.broad_phase.update(
            &st.params,
            &st.colliders,
            &st.bodies,
            &none,
            &removed,
            &mut s.found,
        );
        own.merge(&s.found, (&st.colliders, &st.covers), events, &mut s.spare);
    }
    s.slots.clear();
    let mut moved = std::mem::take(&mut s.moved);
    moved.clear();
    let mut is_any_new = false;
    // Static now and not before, or the other way round, or static and changed.
    let mut is_any_turned = false;
    s.is_any_untold = false;
    for (h, rb) in st.bodies.iter() {
        let i = index(h);
        if s.slots.len() <= i {
            s.slots.resize(i + 1, Slot::default());
        }
        let is_new = own
            .known
            .get(i)
            .is_none_or(|k| k.generation != h.into_raw_parts().1);
        let known = own.known_of(h);
        let is_fixed = rb.is_fixed();
        is_any_turned |= std::mem::replace(&mut known.is_fixed, is_fixed) != is_fixed;
        // Most debris is frozen, and has nothing more to be looked at.
        if is_fixed && !is_new && known.is_undisturbed(rb) {
            // What is let go is awake.
            known.is_settled = false;
            let kind = if rb.is_enabled() {
                Kind::Still
            } else {
                Kind::Absent
            };
            s.slots[i] = Slot {
                kind,
                is_fixed,
                root: i as u32,
                ..Slot::default()
            };
            continue;
        }
        if is_new {
            known.is_settled = rb.is_sleeping();
            known.speed = speed(rb);
            is_any_new = true;
        }
        let is_recounted = known.colliders != rb.colliders().len() && !known.is_remade;
        let is_changed = is_recounted || known.pose != *rb.position();
        if is_changed || known.is_displaced {
            moved.push(h);
        }
        s.is_any_untold |= is_changed || known.is_displaced || known.is_moved;
        let is_still = rb.linvel() == Vector::ZERO && rb.angvel() == Vector::ZERO;
        known.is_settled &= rb.is_sleeping() && is_still;
        let kind = if !rb.is_enabled() {
            Kind::Absent
        } else if is_held(h, rb) {
            Kind::Held
        } else if rb.is_dynamic() {
            Kind::Dynamic
        } else if rb.is_kinematic()
            && (rb.position() != rb.next_position()
                || (rb.body_type() == rp::RigidBodyType::KinematicVelocityBased
                    && (rb.linvel() != Vector::ZERO || rb.angvel() != Vector::ZERO)))
        {
            Kind::Driven
        } else {
            Kind::Still
        };
        is_any_turned |= is_fixed && is_changed;
        // No other body is of this type.
        let is_loose_copy = rb.body_type() == rp::RigidBodyType::KinematicVelocityBased;
        s.slots[i] = Slot {
            kind,
            is_fixed,
            is_changed,
            is_sleepers_copy: is_loose_copy && rb.user_data & seams::SLEEPS != 0,
            is_roused: std::mem::take(&mut known.is_roused),
            root: i as u32,
            ..Slot::default()
        };
    }
    if is_any_new {
        // The backend lists what is made until its own step has seen it. To ask for all of them is what empties the list.
        let _ = st.bodies.iter_mut();
    }
    for h in moved.drain(..) {
        let Some(rb) = st.bodies.get_mut(h) else {
            continue;
        };
        let known = &mut own.known[index(h)];
        if known.colliders != rb.colliders().len() {
            rb.recompute_mass_properties_from_colliders(&st.colliders);
        }
        if s.slots[index(h)].kind != Kind::Held {
            known.pose = *rb.position();
            known.colliders = rb.colliders().len();
        }
        known.is_moved = true;
        known.is_displaced = false;
        known.is_remade = false;
        place_colliders(rb, &mut st.colliders);
    }
    s.moved = moved;
    own.is_mobile_stale |= is_any_turned;
    own.list_mobile(&s.slots);
    // Those of a static body that was changed are looked at in this step only.
    own.is_mobile_stale = is_any_turned;
    // What leant on something that is elsewhere now.
    for p in own.mobile().filter(|p| p.is_touching && !p.is_sensor) {
        for (this, other) in [(0, 1), (1, 0)] {
            let of = index(p.bodies[other]);
            let slot = &s.slots[of];
            if slot.is_changed && !slot.is_sleepers_copy && !is_asleep(slot, &own.known[of]) {
                s.slots[index(p.bodies[this])].is_roused = true;
            }
        }
    }
    note_joints(st, own, s);
    for (slot, known) in s.slots.iter_mut().zip(&own.known) {
        slot.is_live = match slot.kind {
            Kind::Dynamic => !known.is_settled || slot.is_roused,
            Kind::Driven => true,
            Kind::Still | Kind::Absent => false,
            Kind::Held => {
                slot.is_changed = false;
                false
            }
        };
    }
}

fn is_asleep(slot: &Slot, known: &Known) -> bool {
    matches!(slot.kind, Kind::Dynamic | Kind::Held) && known.is_settled
}

/// Finds the joints that came and went, which wake their bodies, and those with a body that is elsewhere now, which wake
/// the other.
fn note_joints(st: &State, own: &mut Own, s: &mut Stepper) {
    own.joints.iter_mut().for_each(|t| t.is_here = false);
    for (h, joint) in st.impulse_joints.iter() {
        let bodies = [joint.body1(), joint.body2()];
        let tie = own.tie(h);
        let is_new = tie.joint.is_none_or(|(old, _)| old != h);
        if is_new {
            // One that had its place is gone.
            for b in tie.joint.iter().flat_map(|(_, bodies)| bodies) {
                s.rouse(*b);
            }
            *tie = Tie {
                joint: Some((h, bodies)),
                ..Tie::default()
            };
        }
        tie.is_here = true;
        tie.rank = joint.data.user_data as u64;
        for (this, other) in [(0, 1), (1, 0)] {
            let of = index(bodies[other]);
            let is_asleep = is_asleep(&s.slots[of], &own.known[of]);
            if is_new || (s.slots[of].is_changed && !is_asleep) {
                s.rouse(bodies[this]);
            }
        }
    }
    for tie in own.joints.iter_mut().filter(|t| !t.is_here) {
        for b in tie.joint.iter().flat_map(|(_, bodies)| bodies) {
            s.rouse(*b);
        }
        *tie = Tie::default();
    }
}

/// How fast a body goes and turns.
fn speed(rb: &rp::RigidBody) -> [Vec3; 2] {
    [m3(rb.linvel()), m3(rb.angvel())]
}

/// Puts a body's colliders where it is.
fn place_colliders(rb: &rp::RigidBody, colliders: &mut rp::ColliderSet) {
    for c in rb.colliders() {
        if let Some(c) = colliders.get_mut(*c) {
            let local = c.position_wrt_parent().copied().unwrap_or_default();
            c.set_position(*rb.position() * local);
        }
    }
}

/// Tells the tree where what moved is, and takes the pairs that came and went.
fn find_pairs(
    st: &mut State,
    own: &mut Own,
    s: &mut Stepper,
    events: &mut Vec<rp::CollisionEvent>,
) {
    for i in 0..s.slots.len() {
        if !(s.slots[i].is_live || std::mem::take(&mut own.known[i].is_moved)) {
            continue;
        }
        let Some((rb, _)) = st.bodies.get_unknown_gen(i as u32) else {
            continue;
        };
        for h in rb.colliders() {
            let Some(c) = st.colliders.get(*h) else {
                continue;
            };
            let aabb = c.compute_broad_phase_aabb(&st.params, &st.bodies);
            if (aabb.mins + aabb.maxs).is_finite() {
                st.broad_phase.set_aabb(&st.params, *h, aabb);
            }
        }
    }
    own.fresh.retain(|c| st.colliders.contains(*c));
    own.fresh.sort_unstable_by_key(|c| key(*c));
    own.fresh.dedup();
    s.found.clear();
    st.broad_phase.update(
        &st.params,
        &st.colliders,
        &st.bodies,
        &own.fresh,
        &[],
        &mut s.found,
    );
    own.fresh.clear();
    if !s.found.is_empty() {
        own.merge(&s.found, (&st.colliders, &st.covers), events, &mut s.spare);
    }
    if std::mem::take(&mut own.has_guests) {
        // What a restore put back and is not there has ended.
        for p in own.pairs.iter().filter(|p| p.is_guest && p.is_touching) {
            events.push(p.event(false, rp::CollisionEventFlags::empty()));
            for body in p.bodies.iter().filter(|_| !p.is_sensor) {
                s.rouse(*body);
            }
        }
        own.pairs.retain(|p| !p.is_guest);
        own.turn();
    }
    own.list_mobile(&s.slots);
}

/// How many colliders that stand still or go where they are told each is near, by index, and 2 for any more.
fn count_ground<'a>(own: &Own, s: &'a mut Stepper) -> &'a [u8] {
    s.near.clear();
    for pair in own.mobile() {
        for (this, other) in [(0, 1), (1, 0)] {
            if matches!(
                s.slots[index(pair.bodies[other])].kind,
                Kind::Still | Kind::Driven
            ) {
                let i = key(pair.colliders[this]).0 as usize;
                if s.near.len() <= i {
                    s.near.resize(i + 1, 0);
                }
                s.near[i] = (s.near[i] + 1).min(2);
            }
        }
    }
    &s.near
}

/// Finds the contacts of every pair with a live side, and what began and ended.
fn find_contacts(
    st: &mut State,
    own: &mut Own,
    s: &mut Stepper,
    jobs: &JobSystem,
    hooks: &Hooks,
    detector: &Detector,
    events: &mut Vec<rp::CollisionEvent>,
) {
    {
        let (st, slots, findings) = (&*st, &s.slots, &s.findings);
        let around = detector.around();
        let is_looked_at = |p: &Pair| p.bodies.iter().any(|b| slots[index(*b)].is_looked_at());
        let meet_all = |pairs: &mut dyn Iterator<Item = &mut Pair>| {
            let mut finder = Finder {
                detector,
                around: &around,
                work: &mut detector.work(),
                last: &mut findings.lend(Finding::default),
            };
            for pair in pairs {
                pair.is_met = pair.is_touching;
                if is_looked_at(pair) {
                    meet(pair, st, slots, hooks, &mut finder);
                }
            }
        };
        // What sleeps is passed over at once, and to wake a worker for a few others costs more than they do.
        let looked_at = own.mobile().filter(|p| is_looked_at(p));
        match looked_at.take(PAIRS).count() < PAIRS {
            true => {
                let mut rest = &mut own.pairs[..];
                let mut passed = 0;
                // In the order that they are in, so each is found in what the last one left.
                meet_all(&mut own.mobile.iter().filter_map(|i| {
                    let at = *i as usize - std::mem::replace(&mut passed, *i as usize + 1);
                    let (pair, left) = std::mem::take(&mut rest)
                        .split_at_mut(at)
                        .1
                        .split_first_mut()?;
                    rest = left;
                    Some(pair)
                }));
            }
            false => jobs.parallel_chunks_mut(&mut own.pairs, PAIRS, |_, pairs| {
                meet_all(&mut pairs.iter_mut());
            }),
        }
    }
    for i in 0..own.mobile.len() {
        let pair = &mut own.pairs[own.mobile[i] as usize];
        if pair.is_met == pair.is_touching {
            continue;
        }
        pair.is_touching = pair.is_met;
        events.push(pair.event(pair.is_touching, rp::CollisionEventFlags::empty()));
        // Two that were put there asleep stay so.
        let wakes = |b: &Body| {
            let slot = &s.slots[index(*b)];
            let is_put = slot.kind != Kind::Dynamic && !slot.is_sleepers_copy;
            slot.is_live || (slot.is_changed && is_put)
        };
        if pair.is_touching && !pair.is_sensor && pair.bodies.iter().any(wakes) {
            for body in pair.bodies {
                s.slots[index(body)].is_roused = true;
            }
        }
    }
}

/// Finds the contacts of one pair and whether it touches.
fn meet(pair: &mut Pair, st: &State, slots: &[Slot], hooks: &Hooks, finder: &mut Finder) {
    let [Some(c1), Some(c2)] = pair.colliders.map(|c| st.colliders.get(c)) else {
        return;
    };
    let kinds = pair.bodies.map(|b| {
        let of = st.bodies.get(b).map(rp::RigidBody::body_type);
        of.unwrap_or(rp::RigidBodyType::Fixed)
    });
    let meets = |c: &rp::Collider| c.active_collision_types().test(kinds[0], kinds[1]);
    let context = rp::PairFilterContext {
        bodies: &st.bodies,
        colliders: &st.colliders,
        rigid_body1: Some(pair.bodies[0]),
        rigid_body2: Some(pair.bodies[1]),
        collider1: pair.colliders[0],
        collider2: pair.colliders[1],
    };
    let is_absent = |b: &Body| slots[index(*b)].kind == Kind::Absent;
    let may_meet = !pair.bodies.iter().any(is_absent) && (meets(c1) || meets(c2));
    if pair.is_sensor {
        pair.is_met = may_meet
            && rp::PhysicsHooks::filter_intersection_pair(hooks, &context)
            && rapier3d::parry::query::intersection_test(
                c1.position(),
                c1.shape(),
                c2.position(),
                c2.shape(),
            )
            .is_ok_and(|met| met.intersecting);
        return;
    }
    let flags = (may_meet && !is_joined(st, pair.bodies))
        .then_some(&context)
        .and_then(|c| rp::PhysicsHooks::filter_contact_pair(hooks, c));
    pair.is_solid = flags.is_some_and(|f| !f.is_empty());
    if flags.is_some() {
        let stands = pair.bodies.map(|b| slots[index(b)].kind == Kind::Held);
        hooks.touch(pair, stands, st, finder);
    } else {
        pair.asked = None;
        pair.patches.clear();
        pair.held.clear();
    }
    pair.is_met = pair.has_points();
}

/// Whether a joint holds two bodies that do not touch each other.
fn is_joined(st: &State, [a, b]: [Body; 2]) -> bool {
    let mut between = st.impulse_joints.joints_between(a, b);
    between.any(|(_, j)| !j.data.contacts_enabled)
}

/// Joins the bodies that touch or are held together, and wakes whole islands.
fn find_islands(st: &mut State, own: &Own, s: &mut Stepper) {
    let touching = || own.mobile().filter(|p| p.is_touching && !p.is_sensor);
    let held = || {
        own.joints
            .iter()
            .filter_map(|t| t.joint)
            .map(|(_, bodies)| bodies)
    };
    for bodies in touching().map(|p| p.bodies).chain(held()) {
        let [a, b] = bodies.map(index);
        match (s.slots[a].kind, s.slots[b].kind) {
            (Kind::Dynamic, Kind::Dynamic) => s.join(a as u32, b as u32),
            (Kind::Driven, _) => s.slots[b].is_driven = true,
            (_, Kind::Driven) => s.slots[a].is_driven = true,
            _ => {}
        }
    }
    for i in 0..s.slots.len() {
        let slot = s.slots[i];
        if slot.kind != Kind::Dynamic {
            continue;
        }
        let is_asleep = st
            .bodies
            .get_unknown_gen(i as u32)
            .is_none_or(|(rb, _)| rb.is_sleeping());
        let root = s.root(i as u32) as usize;
        let is_stirring = !is_asleep || slot.is_roused || slot.is_driven;
        s.slots[root].has[0] |= slot.is_live || is_stirring;
        s.slots[root].has[1] |= is_stirring;
    }
    s.bodies.clear();
    for i in 0..s.slots.len() {
        if s.slots[i].kind != Kind::Dynamic {
            continue;
        }
        let root = s.root(i as u32);
        let [is_live, is_stirring, _] = s.slots[root as usize].has;
        s.slots[i].is_live = is_live;
        if !is_live {
            continue;
        }
        let Some((rb, h)) = st.bodies.get_unknown_gen_mut(i as u32) else {
            continue;
        };
        if own.known[i].is_settled && is_stirring {
            rb.wake_up(true);
        }
        s.slots[i].rank = body_rank(rb);
        s.bodies.push((root, h));
    }
    let slots = &s.slots;
    s.bodies
        .sort_unstable_by_key(|(root, h)| (*root, slots[index(*h)].rank, index(*h)));
    s.solved.clear();
    for i in &own.mobile {
        let p = &own.pairs[*i as usize];
        if !p.is_touching || p.is_sensor || !p.is_solid {
            continue;
        }
        let of = p.bodies.map(index);
        if let Some(b) = of
            .iter()
            .find(|b| s.slots[**b].kind == Kind::Dynamic && s.slots[**b].is_live)
        {
            let root = s.root(*b as u32);
            s.solved.push((root, *i));
        }
    }
    s.solved.sort_unstable();
    s.joined.clear();
    for (i, tie) in own.joints.iter().enumerate() {
        let Some((_, bodies)) = tie.joint else {
            continue;
        };
        let of = bodies.map(index);
        let is_absent = of.iter().any(|b| s.slots[*b].kind == Kind::Absent);
        let is_live = |b: &&usize| s.slots[**b].kind == Kind::Dynamic && s.slots[**b].is_live;
        if let Some(b) = of.iter().find(is_live).filter(|_| !is_absent) {
            let root = s.root(*b as u32);
            s.joined.push((root, i as u32));
        }
    }
    s.joined
        .sort_unstable_by_key(|(root, i)| (*root, own.joints[*i as usize].rank, *i));
}

/// Shares the islands out. Small ones go together, for the solver takes contacts four at a time and finds more that have
/// nothing to do with each other among many. What each does is its own affair, whichever others are with it. One with joints is
/// alone.
fn share_out(s: &mut Stepper) {
    s.shares.clear();
    let mut ends = [0; 3];
    let mut is_open = false;
    for island in s.bodies.chunk_by(|a, b| a.0 == b.0) {
        let root = island[0].0;
        let end = |list: &[(u32, u32)], from: usize| {
            from + list[from..].iter().take_while(|p| p.0 == root).count()
        };
        let starts = ends;
        ends = [
            starts[0] + island.len(),
            end(&s.solved, starts[1]),
            end(&s.joined, starts[2]),
        ];
        let has_joints = ends[2] > starts[2];
        let is_large = !has_joints && island.len() >= solve::LARGE;
        match s.shares.last_mut() {
            Some(last) if is_open && !has_joints && !is_large => last.ends = ends,
            _ => s.shares.push(Share {
                starts,
                ends,
                is_large,
            }),
        }
        let last = &s.shares[s.shares.len() - 1];
        is_open = !has_joints && last.ends[0] - last.starts[0] < TOGETHER;
        for (i, (_, h)) in island.iter().enumerate() {
            let place = starts[0] + i - last.starts[0];
            // The first of each share is every static body.
            s.slots[index(*h)].place = place as u32 + 1;
        }
    }
    // The dearest first, so that none is left for last while the other cores wait, and so that the working memory at each
    // place never grows past what the share of that rank has needed.
    s.shares
        .sort_unstable_by_key(|share| (std::cmp::Reverse(share.of(0).len()), share.starts[0]));
}

impl Work {
    /// Moves the islands of a share, and leaves it all here.
    fn solve(
        &mut self,
        st: &State,
        own: &Own,
        s: &Shared,
        share: &Share,
        settings: &solve::Settings,
        hooks: &Hooks,
    ) {
        let dt = hooks.dt;
        self.bodies.clear();
        self.kicks.clear();
        self.kicked.clear();
        self.driven.clear();
        self.manifolds.clear();
        self.joints.clear();
        self.bodies.push(solve::Body::default());
        self.kicks.push(Kick::default());
        for (_, h) in &s.bodies[share.of(0)] {
            let mut body = st.bodies.get(*h).map(solver_body).unwrap_or_default();
            if !is_finite(&body) {
                (body.linear, body.angular) = (Vec3::ZERO, Vec3::ZERO);
            }
            let known = &own.known[index(*h)];
            let [linear, angular] = known.speed;
            let linear = body.linear - linear;
            let size = linear.dot(linear);
            let angular = body.angular - angular;
            let mut steady = known.steady;
            if dt > 0.0 {
                for (steady, now) in steady.iter_mut().zip([linear, angular]) {
                    *steady += (now * (1.0 / dt) - *steady) * (dt / (LASTS + dt));
                }
            }
            self.kicks.push(Kick {
                linear,
                angular,
                is_blow: size > BLOW * known.kicked,
                lasting: known.steady.map(|v| v * dt),
            });
            self.kicked.push((size, steady));
            self.bodies.push(body);
        }
        for (_, i) in &s.solved[share.of(1)] {
            let pair = &own.pairs[*i as usize];
            let bodies = pair.bodies.map(|h| self.place(st, s.slots, h));
            let usual = settings.roll_brake;
            for (i, held) in pair.held.iter().enumerate() {
                if held.manifold.count == 0 {
                    continue;
                }
                let roll = match &pair.covered {
                    Some(c) => c.grips[i].roll(held, usual),
                    None => pair.rolls.unwrap_or(usual),
                };
                self.manifolds.push(Manifold {
                    bodies,
                    roll,
                    ..held.manifold
                });
            }
        }
        for (_, i) in &s.joined[share.of(2)] {
            let tie = &own.joints[*i as usize];
            // `note_joints` left only those that the backend has.
            let joint = tie.joint.map(|(h, _)| (h, st.impulse_joints.get(h)));
            let Some((h, Some(joint))) = joint else {
                continue;
            };
            let bodies = [joint.body1(), joint.body2()].map(|h| self.place(st, s.slots, h));
            let joint = solver_joint(st, h, joint, bodies, &self.bodies, tie.hold);
            self.joints.push(joint);
        }
        solve::spread(
            &mut self.bodies,
            &self.kicks,
            &self.manifolds,
            &self.joints,
            settings,
            dt,
            &mut self.rests,
        );
        let (bodies, manifolds) = (&mut self.bodies, &mut self.manifolds);
        if share.is_large {
            solve_large(settings, dt, bodies, manifolds, &mut self.solver, s.jobs);
        } else {
            let joints = &mut self.joints;
            solve(settings, dt, bodies, manifolds, joints, &mut self.solver);
        }
        let sweeper = sweep::Sweeper {
            st,
            slots: s.slots,
            hooks,
        };
        self.swept.clear();
        self.ends.clear();
        for ((_, h), body) in s.bodies[share.of(0)].iter().zip(&mut self.bodies[1..]) {
            let Some(rb) = st.bodies.get(*h).filter(|_| is_finite(body)) else {
                self.ends.push(None);
                continue;
            };
            let to = pose_of(rb, body);
            let end = sweeper.end(*h, to, &mut self.swept);
            if end != to {
                let v = [body.linear, body.angular].map(v3);
                [body.linear, body.angular] = sweeper.held_back(rb, &to, &end, v).map(m3);
            }
            self.ends.push(Some(end));
        }
    }

    /// The place of body `h` in the share, where a moving kinematic body is given one when it has none yet.
    fn place(&mut self, st: &State, slots: &[Slot], h: Body) -> u32 {
        let slot = &slots[index(h)];
        match slot.kind {
            Kind::Dynamic => slot.place,
            Kind::Driven => {
                let i = index(h) as u32;
                match self.driven.binary_search_by_key(&i, |d| d.0) {
                    Ok(at) => self.driven[at].1,
                    Err(at) => {
                        let place = self.bodies.len() as u32;
                        self.driven.insert(at, (i, place));
                        self.bodies.push(driven(&st.bodies, h));
                        self.kicks.push(Kick::default());
                        place
                    }
                }
            }
            Kind::Still | Kind::Held | Kind::Absent => 0,
        }
    }

    /// Gives what it moved to those whose it is.
    fn store(&self, st: &mut State, own: &mut Own, s: &Shared, share: &Share) {
        for ((_, i), joint) in s.joined[share.of(2)].iter().zip(&self.joints) {
            let tie = &mut own.joints[*i as usize];
            (tie.hold, tie.total) = (joint.held, joint.total);
        }
        let mut solved = self.manifolds.iter();
        for (_, i) in &s.solved[share.of(1)] {
            let held = own.pairs[*i as usize].held.iter_mut();
            for (held, m) in held.filter(|h| h.manifold.count > 0).zip(&mut solved) {
                held.manifold = *m;
            }
        }
        let bodies = self.bodies[1..].iter().zip(&self.kicked).zip(&self.ends);
        for ((_, h), ((body, kicked), end)) in s.bodies[share.of(0)].iter().zip(bodies) {
            let known = &mut own.known[index(*h)];
            (known.kicked, known.steady) = *kicked;
            let Some(rb) = st.bodies.get_mut(*h) else {
                continue;
            };
            let Some(end) = end else {
                rb.set_linvel(Vector::ZERO, false);
                rb.set_angvel(Vector::ZERO, false);
                continue;
            };
            rb.set_position(*end, false);
            rb.set_linvel(v3(body.linear), false);
            rb.set_angvel(v3(body.angular), false);
        }
    }
}

/// Where the solver has a dynamic body.
fn pose_of(rb: &rp::RigidBody, body: &solve::Body) -> Pose {
    let local = &rb.mass_properties().local_mprops;
    let frame = local.principal_inertia_local_frame;
    let rotation = crate::convert::rot(body.rotation) * frame.inverse();
    let rotation = rotation.normalize();
    let translation = v3(body.centre) - rotation * local.local_com;
    Pose::from_parts(translation, rotation)
}

/// Sweeps the bodies that all others are to have ended the tick for, in the order of their handles, and tells of
/// the sensors that any body passed through.
fn sweep_bullets(
    st: &mut State,
    s: &mut Stepper,
    hooks: &Hooks,
    events: &mut Vec<rp::CollisionEvent>,
) {
    let mut by = std::mem::take(&mut s.swept);
    by.clear();
    for work in &s.works[..s.shares.len()] {
        by.bullets.extend(&work.swept.bullets);
        by.crossed.extend(&work.swept.crossed);
    }
    let mut bullets = std::mem::take(&mut by.bullets);
    bullets.sort_unstable_by_key(|b| index(b.body));
    // None is in another's way, so none waits for another.
    for bullet in &bullets {
        let sweeper = sweep::Sweeper {
            st,
            slots: &s.slots,
            hooks,
        };
        let end = sweeper.bullet(*bullet, &mut by);
        let rb = st.bodies.get(bullet.body).filter(|_| end != bullet.to);
        let held = rb.map(|rb| sweeper.held_back(rb, &bullet.to, &end, [rb.linvel(), rb.angvel()]));
        if let Some(([linear, angular], rb)) = held.zip(st.bodies.get_mut(bullet.body)) {
            rb.set_position(end, false);
            rb.set_linvel(linear, false);
            rb.set_angvel(angular, false);
        }
    }
    by.bullets = bullets;
    by.crossed.sort_unstable_by_key(|pair| pair.map(key));
    for [a, b] in &by.crossed {
        let flags = rp::CollisionEventFlags::SENSOR;
        events.push(rp::CollisionEvent::Started(*a, *b, flags));
        events.push(rp::CollisionEvent::Stopped(*a, *b, flags));
    }
    s.swept = by;
}

/// Moves each island.
fn solve_islands(
    st: &mut State,
    own: &mut Own,
    s: &mut Stepper,
    jobs: &JobSystem,
    settings: &solve::Settings,
    hooks: &Hooks,
) {
    share_out(s);
    // What sleeps is not judged by what its last tick pushed, which may have been of another length.
    own.joints
        .iter_mut()
        .for_each(|t| t.total = [Vec3::ZERO; 2]);
    let shared = Shared {
        slots: &s.slots,
        bodies: &s.bodies,
        solved: &s.solved,
        joined: &s.joined,
        jobs,
    };
    if s.works.len() < s.shares.len() {
        s.works.resize_with(s.shares.len(), Work::default);
    }
    let works = &mut s.works[..s.shares.len()];
    {
        let (st, own, shares) = (&*st, &*own, &s.shares);
        jobs.parallel_chunks_mut(works, 1, |first, works| {
            for (work, share) in works.iter_mut().zip(&shares[first..]) {
                work.solve(st, own, &shared, share, settings, hooks);
            }
        });
    }
    for (work, share) in works.iter().zip(&s.shares) {
        work.store(st, own, &shared, share);
    }
}

/// A joint between two of the `island`, as the solver has it.
fn solver_joint(
    st: &State,
    h: rp::ImpulseJointHandle,
    joint: &rp::ImpulseJoint,
    bodies: [u32; 2],
    island: &[solve::Body],
    held: Hold,
) -> solve::Joint {
    let data = &joint.data;
    let ends = [
        (joint.body1(), data.local_frame1, bodies[0]),
        (joint.body2(), data.local_frame2, bodies[1]),
    ];
    let ends = ends.map(|(h, local, of)| {
        let at = st.bodies.get(h).map(|rb| *rb.position());
        let frame = at.unwrap_or_default() * local;
        let arm = m3(frame.translation) - island[of as usize].centre;
        (arm, mquat(frame.rotation))
    });
    let bit = |mask: rp::JointAxesMask, way: usize| mask.bits() & (1 << way) != 0;
    let is_rope = bit(data.coupled_axes, 0);
    let meta = st.joint_meta.get(&joint_handle(h));
    solve::Joint {
        bodies,
        arms: ends.map(|e| e.0),
        frames: ends.map(|e| e.1),
        locked: std::array::from_fn(|way| bit(data.locked_axes, way)),
        stops: std::array::from_fn(|way| {
            let limits = &data.limits[way];
            (bit(data.limit_axes, way) && !(is_rope && way < 3)).then_some([limits.min, limits.max])
        }),
        rope: is_rope.then_some(data.limits[0].max),
        springs: meta.map_or([None; 6], |m| m.springs),
        motors: std::array::from_fn(|way| {
            let motor = &data.motors[way];
            // One that asked for more than a body may do would push for ever.
            let most = if way < 3 {
                solve::FASTEST
            } else {
                solve::WHIRL
            };
            bit(data.motor_axes, way).then_some(Motor {
                target: motor.target_pos,
                speed: motor.target_vel.clamp(-most, most),
                stiffness: motor.stiffness,
                damping: motor.damping,
                most: motor.max_force,
            })
        }),
        held,
        total: [Vec3::ZERO; 2],
    }
}

/// A kinematic body on its way, as the solver has it.
fn driven(bodies: &rp::RigidBodySet, h: Body) -> solve::Body {
    let Some(rb) = bodies.get(h) else {
        return solve::Body::default();
    };
    let com = rb.mass_properties().local_mprops.local_com;
    solve::Body {
        centre: m3(rb.position().transform_point(com)),
        rotation: mquat(*rb.rotation()),
        linear: m3(rb.linvel()),
        angular: m3(rb.angvel()),
        ..solve::Body::default()
    }
}

/// Moves the kinematic bodies, puts the colliders where their bodies went, and lets the islands that are ready sleep.
fn settle(st: &mut State, own: &mut Own, s: &mut Stepper, dt: f32) {
    for i in 0..s.slots.len() {
        let slot = s.slots[i];
        if slot.is_fixed {
            continue;
        }
        let is_kinematic = slot.kind == Kind::Driven || slot.kind == Kind::Still;
        let Some((rb, _)) = st.bodies.get_unknown_gen_mut(i as u32) else {
            continue;
        };
        if is_kinematic && rb.is_kinematic() {
            drive(rb, dt);
        } else if slot.kind == Kind::Dynamic && slot.is_live {
            let is_ready = is_ready(rb, &own.known[i].pose, dt) && !slot.is_driven;
            let root = s.root(i as u32) as usize;
            s.slots[root].has[2] |= !is_ready;
        }
    }
    s.roused.clear();
    for i in 0..s.slots.len() {
        if s.slots[i].kind == Kind::Held && s.slots[i].is_roused {
            own.known[i].is_roused = true;
            let h = st.bodies.get_unknown_gen(i as u32).map(|(_, h)| h);
            s.roused.extend(h);
            st.seam.unsettled = true;
        }
        if !s.slots[i].is_live {
            continue;
        }
        let root = s.root(i as u32) as usize;
        let Some((rb, _)) = st.bodies.get_unknown_gen_mut(i as u32) else {
            continue;
        };
        let known = &mut own.known[i];
        known.pose = *rb.position();
        known.is_moved = true;
        if s.slots[i].kind == Kind::Dynamic {
            known.is_settled = !s.slots[root].has[2];
            if known.is_settled {
                (known.kicked, known.steady) = (0.0, [Vec3::ZERO; 2]);
                rb.sleep();
            }
        }
        known.speed = speed(rb);
        place_colliders(rb, &mut st.colliders);
    }
}

/// Gives the bodies driven by their pose the velocity that takes them where they were told to be in this tick, before
/// contacts are looked for with it. The last tick's would find others, and a restore does not bring it back.
fn lead(st: &mut State, slots: &[Slot], dt: f32) {
    let kind = rp::RigidBodyType::KinematicPositionBased;
    for (i, slot) in slots.iter().enumerate() {
        if slot.is_fixed || !matches!(slot.kind, Kind::Driven | Kind::Still) {
            continue;
        }
        let body = st.bodies.get_unknown_gen_mut(i as u32);
        let Some((rb, _)) = body.filter(|(rb, _)| rb.body_type() == kind) else {
            continue;
        };
        let com = rb.mass_properties().local_mprops.local_com;
        let (linear, angular) = velocity(rb.position(), rb.next_position(), com, 1.0 / dt);
        if rb.linvel() != linear || rb.angvel() != angular {
            // The backend lets no one set the velocity of a body that is driven by its pose.
            rb.set_body_type(rp::RigidBodyType::KinematicVelocityBased, false);
            rb.set_linvel(linear, false);
            rb.set_angvel(angular, false);
            rb.set_body_type(kind, false);
        }
    }
}

/// Puts a kinematic body where it was told to be, or where its velocity takes it.
fn drive(rb: &mut rp::RigidBody, dt: f32) {
    let to = if rb.body_type() == rp::RigidBodyType::KinematicPositionBased {
        *rb.next_position()
    } else {
        rb.predict_position_using_velocity(dt)
    };
    if *rb.position() != to {
        rb.set_position(to, false);
    }
}

/// Whether a body has been slow enough for long enough to sleep, now that it has gone from `from` to where it is in `dt`
/// seconds. The backend's measure: how far its farthest point went.
fn is_ready(rb: &mut rp::RigidBody, from: &Pose, dt: f32) -> bool {
    let props = rb.mass_properties();
    let extent = props.max_extent();
    let went = drift(from, rb.position(), props.local_mprops.local_com, extent);
    let spin = rb.angvel().length_squared();
    let was = *rb.activation();
    if was.sleeping {
        // Told to sleep.
        return true;
    }
    let least = was.angular_threshold;
    let is_slow_to_turn = if extent > 0.0 {
        const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
        least >= 0.0 && spin < QUARTER * QUARTER
    } else {
        spin < least * least.abs()
    };
    let is_slow = is_slow_to_turn && went * 0.5 < was.normalized_linear_threshold * dt;
    let still_for = if is_slow {
        was.time_since_can_sleep + dt
    } else {
        0.0
    };
    rb.activation_mut().time_since_can_sleep = still_for;
    still_for >= was.time_until_sleep
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scene in which all sleep ends its steps early, also after a body was taken away while it moved.
    #[test]
    fn what_sleeps_is_quiet_after_a_moving_body_is_gone() {
        let jobs = JobSystem::new(0);
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            in_house_detection: true,
            in_house_step: true,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let add = |w: &mut PhysicsWorld, y: f64, desc: fn(WorldPos) -> BodyDesc| {
            let at = WorldPos(euc_math::DVec3::new(0.0, y, 0.0));
            let body = w.create_body(&desc(at)).unwrap();
            let shape = ColliderDesc::new(ShapeRef::cuboid(Vec3::ONE * 0.5));
            w.attach_collider(body, &shape).unwrap();
            body
        };
        add(&mut w, 0.0, BodyDesc::fixed);
        add(&mut w, 1.0, BodyDesc::dynamic);
        (0..120).for_each(|_| w.step(&jobs, 1.0 / 60.0));
        let falls = add(&mut w, 50.0, BodyDesc::dynamic);
        w.step(&jobs, 1.0 / 60.0);
        let is_quiet = |w: &PhysicsWorld| {
            let own = w.state.own.as_ref().unwrap();
            w.stepper.is_quiet(own)
        };
        assert!(!is_quiet(&w));
        w.destroy_body(falls).unwrap();
        (0..2).for_each(|_| w.step(&jobs, 1.0 / 60.0));
        assert!(is_quiet(&w));
    }
}
