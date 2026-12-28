//! What the in-house step keeps from tick to tick of the bodies of a body-state snapshot (PHYS-10e): how hard they press on what
//! they touch, and what their joints hold. With it a restored world goes on as the first one did, bit for bit.
//!
//! It is the last section of `MPSN` version 3, after [`NUMBER`] (a `u16`) and its length in bytes (a `u32`), field by field and
//! little-endian:
//!
//! | What | Fields |
//! |---|---|
//! | Header | the substep in seconds, and the counts of bodies, pairs, patches and joints |
//! | A body | its handle, flags, velocity and turning as the last step left them, and the last push on it, squared |
//! | A pair | its region, its colliders, flags, the pose it was found at and how far ahead, both centres, its patches' count |
//! | A patch | its normal and points as they were found, then as they were solved, and whether what is round about them follows |
//! | What is round about its points | both radii and axes of each that was solved |
//! | A joint | its handle, whether the step has seen it, and what each of its ways held |
//!
//! A collider goes by its handle. One that has none in a world with regions, a part of a static batch, goes by the
//! backend's handle in its region.

use std::num::NonZeroU32;

use euc_math::{Quat, Vec3};

use super::{corrupt, Reader};
use crate::narrow::{ContactPoint, FeatureId, Patch, PatchPoint};
use crate::region::RegionId;
use crate::solve::{Held as Hold, Manifold, Point, Round};
use crate::types::{BodyHandle, ColliderHandle, JointHandle, PhysicsError};

/// Which layout of this section it is. Whatever changes a field, or what one means, raises it.
pub(super) const NUMBER: u16 = 3;

/// The least that a body, a pair, a patch and a joint take.
const LEAST: [usize; 4] = [61, 53, 51, 105];

/// What is kept of the bodies of a snapshot. In an order that the state alone decides.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Kept {
    /// The substep that the impulses are for, in seconds; 0 before the first step.
    pub substep: f32,
    pub bodies: Vec<KeptBody>,
    pub pairs: Vec<KeptPair>,
    /// Those of all pairs, one pair after another.
    pub patches: Vec<KeptPatch>,
    /// What is round about the points of those patches that have such, by [`KeptPatch::rounds`].
    pub rounds: Vec<Rounds>,
    pub joints: Vec<KeptJoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeptBody {
    pub body: BodyHandle,
    /// Made, moved or given other colliders by the game since the last step.
    pub is_changed: bool,
    pub is_settled: bool,
    pub is_roused: bool,
    pub speed: [Vec3; 2],
    pub kicked: f32,
    pub steady: [Vec3; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeptPair {
    pub region: RegionId,
    pub colliders: [ColliderHandle; 2],
    /// Whether the collider goes by the backend's handle in the region.
    pub is_inner: [bool; 2],
    pub is_touching: bool,
    pub is_solid: bool,
    /// Where the second was from the first when the patches were found, and how far ahead was looked.
    pub asked: Option<([f32; 3], Quat, f32)>,
    pub centres: [Vec3; 2],
    pub patches: u32,
}

/// What is round about each body at each point of a patch.
pub(crate) type Rounds = [[Round; 2]; 4];

/// A patch and its manifold, without what the next step makes anew. Most have nothing round about them, and that is kept apart,
/// for a third of the memory that is copied would be nothing else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeptPatch {
    pub patch: Patch,
    normal: Vec3,
    friction: f32,
    restitution: f32,
    twist: f32,
    drag: Vec3,
    points: [KeptPoint; 4],
    count: u8,
    /// Which of the patch's points each of the manifold's is.
    pub of: [u8; 4],
    /// Where in [`Kept::rounds`] what is round about its points is.
    rounds: Option<NonZeroU32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeptPoint {
    place: Vec3,
    gap: f32,
    impulse: f32,
}

impl KeptPatch {
    /// Of a patch and what the step made of it, with what is round about its points put in `rounds`.
    #[inline]
    pub fn new(
        patch: &Patch,
        manifold: &Manifold,
        of: [u8; 4],
        rounds: &mut Vec<Rounds>,
    ) -> KeptPatch {
        let count = manifold.count;
        let mut kept = KeptPatch {
            patch: *patch,
            normal: manifold.normal,
            friction: manifold.friction,
            restitution: manifold.restitution,
            twist: manifold.twist,
            drag: manifold.drag,
            points: Default::default(),
            count: count as u8,
            of: [0; 4],
            rounds: None,
        };
        let mut has_round = false;
        for (i, p) in manifold.points[..count].iter().enumerate() {
            kept.points[i] = KeptPoint {
                place: p.place,
                gap: p.gap,
                impulse: p.impulse,
            };
            kept.of[i] = of[i];
            has_round |= p.round != <[Round; 2]>::default();
        }
        if has_round {
            let mut round = Rounds::default();
            let points = &manifold.points[..count];
            round
                .iter_mut()
                .zip(points)
                .for_each(|(to, p)| *to = p.round);
            rounds.push(round);
            kept.rounds = NonZeroU32::new(rounds.len() as u32);
        }
        kept
    }

    /// What the step made of it, with what is round about its points out of `rounds`.
    #[inline]
    pub fn manifold(&self, rounds: &[Rounds]) -> Manifold {
        let mut manifold = Manifold {
            normal: self.normal,
            count: usize::from(self.count),
            friction: self.friction,
            restitution: self.restitution,
            twist: self.twist,
            drag: self.drag,
            ..Manifold::default()
        };
        let points = &self.points[..manifold.count];
        for (to, p) in manifold.points.iter_mut().zip(points) {
            to.place = p.place;
            to.gap = p.gap;
            to.impulse = p.impulse;
        }
        if let Some(round) = self.round(rounds) {
            let points = &mut manifold.points[..manifold.count];
            points
                .iter_mut()
                .zip(round)
                .for_each(|(to, round)| to.round = *round);
        }
        manifold
    }

    fn round<'a>(&self, rounds: &'a [Rounds]) -> Option<&'a Rounds> {
        rounds.get(self.rounds?.get() as usize - 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeptJoint {
    pub joint: JointHandle,
    /// `None` for one that was made since the last step.
    pub hold: Option<Hold>,
}

impl Kept {
    pub fn clear(&mut self) {
        self.substep = 0.0;
        self.bodies.clear();
        self.pairs.clear();
        self.patches.clear();
        self.rounds.clear();
        self.joints.clear();
    }

    /// Each pair with its patches.
    pub fn pairs(&self) -> impl Iterator<Item = (&KeptPair, &[KeptPatch])> {
        let mut rest = &self.patches[..];
        self.pairs.iter().map(move |pair| {
            let (own, after) = rest.split_at((pair.patches as usize).min(rest.len()));
            rest = after;
            (pair, own)
        })
    }
}

struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn all(&mut self, values: &[f32]) {
        for v in values {
            self.0.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn vec3(&mut self, v: Vec3) {
        self.all(&[v.x, v.y, v.z]);
    }

    fn flags(&mut self, flags: &[bool]) {
        let bits = flags.iter().rev().fold(0, |b, f| b << 1 | u8::from(*f));
        self.0.push(bits);
    }
}

pub(super) fn write(kept: &Kept, out: &mut Vec<u8>) {
    let mut w = Writer(out);
    w.all(&[kept.substep]);
    let counts = [
        kept.bodies.len(),
        kept.pairs.len(),
        kept.patches.len(),
        kept.joints.len(),
    ];
    counts.iter().for_each(|n| w.u32(*n as u32));
    for b in &kept.bodies {
        w.u64(b.body.to_bits());
        w.flags(&[b.is_changed, b.is_settled, b.is_roused]);
        b.speed.iter().for_each(|v| w.vec3(*v));
        w.all(&[b.kicked]);
        b.steady.iter().for_each(|v| w.vec3(*v));
    }
    for p in &kept.pairs {
        w.u32(p.region.x as u32);
        w.u32(p.region.z as u32);
        p.colliders.iter().for_each(|c| w.u64(c.to_bits()));
        let [a, b] = p.is_inner;
        w.flags(&[a, b, p.is_touching, p.is_solid, p.asked.is_some()]);
        if let Some((at, q, ahead)) = &p.asked {
            w.all(at);
            w.all(&[q.x, q.y, q.z, q.w, *ahead]);
        }
        p.centres.iter().for_each(|v| w.vec3(*v));
        w.u32(p.patches);
    }
    for p in &kept.patches {
        w.vec3(p.patch.normal);
        w.0.push(p.patch.points().len() as u8);
        for at in p.patch.points() {
            w.vec3(at.point.on_a);
            w.vec3(at.point.on_b);
            w.all(&[at.point.gap]);
            at.point.feature.iter().for_each(|f| w.u32(f.code()));
            at.parts.iter().for_each(|p| w.u32(*p));
        }
        w.vec3(p.normal);
        w.all(&[p.friction, p.restitution, p.twist]);
        w.vec3(p.drag);
        w.0.push(p.count);
        let points = &p.points[..usize::from(p.count)];
        for (at, of) in points.iter().zip(p.of) {
            w.0.push(of);
            w.vec3(at.place);
            w.all(&[at.gap, at.impulse]);
        }
        let rounds = p.round(&kept.rounds);
        w.flags(&[rounds.is_some()]);
        for round in rounds.iter().flat_map(|r| &r[..points.len()]).flatten() {
            w.all(&[round.radius]);
            w.vec3(round.axis);
        }
    }
    for j in &kept.joints {
        w.u64(j.joint.to_bits());
        w.flags(&[j.hold.is_some()]);
        let h = j.hold.unwrap_or_default();
        w.all(&h.locks);
        w.all(&h.stops);
        w.all(&h.motors);
        w.vec3(h.drag);
        w.vec3(h.brake);
    }
}

fn flags<const N: usize>(r: &mut Reader) -> Result<[bool; N], PhysicsError> {
    let bits = r.u8()?;
    if u32::from(bits) >> N != 0 {
        return Err(corrupt("an unknown flag of what the step keeps"));
    }
    Ok(std::array::from_fn(|i| bits >> i & 1 == 1))
}

fn all<const N: usize>(r: &mut Reader, what: &str) -> Result<[f32; N], PhysicsError> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = r.f32(what)?;
    }
    Ok(out)
}

/// A count of points, up to `most`.
fn count(r: &mut Reader, most: usize) -> Result<usize, PhysicsError> {
    let n = usize::from(r.u8()?);
    if n > most {
        return Err(corrupt("a patch has too many points"));
    }
    Ok(n)
}

/// Reads what [`write`] wrote into `out`, whose buffers are cleared and reused. On an error it holds what was read so far.
pub(super) fn read(r: &mut Reader, out: &mut Kept) -> Result<(), PhysicsError> {
    out.clear();
    out.substep = r.f32("a substep")?;
    if out.substep < 0.0 {
        return Err(corrupt("a substep is negative"));
    }
    let counts = [r.u32()?, r.u32()?, r.u32()?, r.u32()?].map(|n| n as usize);
    let least = counts.iter().zip(LEAST).map(|(n, l)| n.saturating_mul(l));
    if least.fold(0usize, usize::saturating_add) > r.rest() {
        return Err(corrupt(
            "the counts of what the step keeps do not fit the data",
        ));
    }
    for _ in 0..counts[0] {
        let body = BodyHandle::from_bits(r.u64()?);
        let [is_changed, is_settled, is_roused] = flags(r)?;
        out.bodies.push(KeptBody {
            body,
            is_changed,
            is_settled,
            is_roused,
            speed: [r.vec3("a kept velocity")?, r.vec3("a kept velocity")?],
            kicked: r.f32("a push")?,
            steady: [r.vec3("a lasting push")?, r.vec3("a lasting push")?],
        });
    }
    let mut patches = 0usize;
    for _ in 0..counts[1] {
        let region = RegionId {
            x: r.i32()?,
            z: r.i32()?,
        };
        let colliders = [r.u64()?, r.u64()?].map(ColliderHandle::from_bits);
        let [a, b, is_touching, is_solid, is_asked] = flags(r)?;
        let asked = if is_asked {
            let at = all(r, "a pair's pose")?;
            Some((at, r.quat("a pair's turn")?, r.f32("a pair's distance")?))
        } else {
            None
        };
        let centres = [r.vec3("a centre")?, r.vec3("a centre")?];
        let count = r.u32()?;
        patches = patches.saturating_add(count as usize);
        out.pairs.push(KeptPair {
            region,
            colliders,
            is_inner: [a, b],
            is_touching,
            is_solid,
            asked,
            centres,
            patches: count,
        });
    }
    if patches != counts[2] {
        return Err(corrupt("the pairs' patches are not as many as there are"));
    }
    for _ in 0..counts[2] {
        let patch = read_patch(r, &mut out.rounds)?;
        out.patches.push(patch);
    }
    for _ in 0..counts[3] {
        let joint = JointHandle::from_bits(r.u64()?);
        let [is_seen] = flags(r)?;
        let hold = Hold {
            locks: all(r, "a joint's impulse")?,
            stops: all(r, "a joint's impulse")?,
            motors: all(r, "a joint's impulse")?,
            drag: r.vec3("a joint's impulse")?,
            brake: r.vec3("a joint's impulse")?,
        };
        out.joints.push(KeptJoint {
            joint,
            hold: is_seen.then_some(hold),
        });
    }
    Ok(())
}

fn read_patch(r: &mut Reader, rounds: &mut Vec<Rounds>) -> Result<KeptPatch, PhysicsError> {
    let normal = r.vec3("a patch's normal")?;
    let found = count(r, 4)?;
    let mut points = [PatchPoint::default(); 4];
    for at in &mut points[..found] {
        *at = PatchPoint {
            point: ContactPoint {
                on_a: r.vec3("a contact")?,
                on_b: r.vec3("a contact")?,
                gap: r.f32("a contact's gap")?,
                feature: [r.u32()?, r.u32()?].map(FeatureId::of_code),
            },
            parts: [r.u32()?, r.u32()?],
        };
    }
    let mut manifold = Manifold {
        normal: r.vec3("a contact's normal")?,
        friction: r.f32("a friction")?,
        restitution: r.f32("a restitution")?,
        twist: r.f32("a friction")?,
        drag: r.vec3("a friction")?,
        ..Manifold::default()
    };
    manifold.count = count(r, found)?;
    let mut of = [0; 4];
    for (at, of) in manifold.points[..manifold.count].iter_mut().zip(&mut of) {
        *of = r.u8()?;
        if usize::from(*of) >= found {
            return Err(corrupt("a contact is of no point of its patch"));
        }
        *at = Point {
            place: r.vec3("a contact")?,
            gap: r.f32("a contact's gap")?,
            impulse: r.f32("an impulse")?,
            ..Point::default()
        };
    }
    let [is_round] = flags(r)?;
    if is_round {
        for at in &mut manifold.points[..manifold.count] {
            at.round = [read_round(r)?, read_round(r)?];
        }
    }
    let patch = Patch::new(normal, &points[..found]);
    Ok(KeptPatch::new(&patch, &manifold, of, rounds))
}

fn read_round(r: &mut Reader) -> Result<Round, PhysicsError> {
    Ok(Round {
        radius: r.f32("a radius")?,
        axis: r.vec3("an axis")?,
    })
}
