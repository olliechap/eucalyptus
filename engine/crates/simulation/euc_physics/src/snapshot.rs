//! Body-state snapshots: a filter over which bodies a snapshot keeps, and the versioned binary
//! format (`MPSN`) for rollback, replays and repro bundles (PHYS-07).
//!
//! A body-state snapshot holds, per body, its pose, velocities, sleep state and sleep timer, its
//! kinematic target, and how a kinematic body moved in the last step; and the joints between the
//! bodies it keeps. It restores onto a world that still has those bodies and joints.
//!
//! On the backend's step the solver's contact cache (warm-start impulses) is not part of it, and a restore leaves the
//! world's current contacts in place. Kinematic bodies, and bodies with no contact in the
//! resimulated ticks, resimulate bit for bit. Awake bodies in contact do not: they can differ
//! from the first run by about a millimetre over 16 ticks, and by how much depends on the world's
//! state when the snapshot is restored. The full in-memory snapshot
//! ([`PhysicsWorld::snapshot`](crate::PhysicsWorld::snapshot)) keeps everything, contacts
//! included, and is the bit-exact rollback.
//!
//! On the in-house step (PHYS-10e) it has the contacts and what the joints hold too (`kept`), so awake bodies in contact
//! resimulate bit for bit as well, whatever the world's state when it is restored. The bodies it leaves out must do
//! what they did, and with regions no body may have gone to another one since: its handles there are new.
//!
//! Version 2 (PHYS-06a) adds each body's [`RegionId`] after the kinds, and is what a world with
//! a region grid writes; a world without one writes version 1, byte for byte as before, and a
//! version 1 file reads with every body in region `(0, 0)`.
//!
//! Version 3 (PHYS-10e) is what a world on the in-house step writes: a byte after the counts says whether regions follow the
//! kinds, and which bodies slept on which joints and what the step keeps follow the joints. What the step keeps is the solver's
//! own memory, so it has a number of its own and its length before it: a build whose step keeps something else refuses the
//! bytes. All that comes before it stays as it is.

#[cfg(test)]
mod by_hand;
pub(crate) mod kept;

use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::query::BodyMove;
use crate::region::RegionId;
use crate::types::{BodyHandle, BodyKind, JointHandle, PhysicsError};

/// The binary format's first four bytes.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"MPSN";
/// The newest binary format version this build writes and reads, for a world on the in-house step. It also reads versions 1
/// and 2, and writes them for other worlds, without a region grid and with one.
pub const SNAPSHOT_VERSION: u16 = 3;
/// The header's length: magic, version, layout, tick and the two counts.
const HEADER_LEN: usize = 30;
/// The most bodies one binary snapshot may hold.
pub const MAX_SNAPSHOT_BODIES: usize = 1 << 20;

/// Which bodies a filtered snapshot keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BodySelection {
    /// Every body.
    #[default]
    All,
    /// Dynamic and kinematic bodies: what a rollback can change.
    Moving,
    /// These bodies only, in handle order; unknown handles are refused.
    Only(Vec<BodyHandle>),
}

/// What [`PhysicsWorld::snapshot_filtered`](crate::PhysicsWorld::snapshot_filtered) keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhysicsSnapshotFilter {
    pub bodies: BodySelection,
}

impl PhysicsSnapshotFilter {
    pub fn all() -> Self {
        Self::default()
    }

    pub fn moving() -> Self {
        Self {
            bodies: BodySelection::Moving,
        }
    }

    pub fn only(bodies: impl IntoIterator<Item = BodyHandle>) -> Self {
        Self {
            bodies: BodySelection::Only(bodies.into_iter().collect()),
        }
    }
}

/// One body's mutable state, in its region's local `f32` frame (the world's, without a grid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyState {
    pub handle: BodyHandle,
    pub kind: BodyKind,
    pub translation: Vec3,
    pub rotation: Quat,
    pub linvel: Vec3,
    pub angvel: Vec3,
    pub sleeping: bool,
    /// How long the body has been slow enough to sleep, in seconds.
    pub time_since_can_sleep: f32,
    /// A kinematic body's pose for the next step.
    pub next_translation: Vec3,
    pub next_rotation: Quat,
    /// How a kinematic body moved in the last step.
    pub moved: Option<BodyMove>,
    /// The region whose origin `translation` and `next_translation` are measured from.
    pub region: RegionId,
}

/// Body states and the joints among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BodyStates {
    pub bodies: Vec<BodyState>,
    pub joints: Vec<JointHandle>,
    /// Each of the bodies that slept on a joint, whatever is at its other end, by the joint: one that is gone when they are
    /// restored holds them no more, and they wake. Only version 3 is written with it.
    pub hung: Vec<(JointHandle, BodyHandle)>,
    /// Taken from a world with a region grid: written as version 2.
    pub regioned: bool,
    /// What the in-house step keeps of them: written as version 3.
    pub kept: Option<kept::Kept>,
}

impl BodyStates {
    /// Adds a joint between `ends`, once the bodies are in. One end may be no body of the world's.
    pub fn push_joint(&mut self, joint: JointHandle, ends: [Option<BodyHandle>; 2]) {
        let place = |h: BodyHandle| self.bodies.binary_search_by(|b| b.handle.cmp(&h)).ok();
        let ends = ends.map(|h| h.and_then(place));
        if ends.iter().all(Option::is_some) {
            self.joints.push(joint);
        }
        let asleep = ends.into_iter().flatten().map(|i| &self.bodies[i]);
        self.hung.extend(
            asleep
                .filter(|b| b.sleeping && b.kind == BodyKind::Dynamic)
                .map(|b| (joint, b.handle)),
        );
    }
}

fn kind_code(kind: BodyKind) -> u8 {
    match kind {
        BodyKind::Dynamic => 0,
        BodyKind::Kinematic => 1,
        BodyKind::Static => 2,
    }
}

fn corrupt(what: impl Into<String>) -> PhysicsError {
    PhysicsError::SnapshotCorrupt(what.into())
}

/// Appends `{magic, version, layout, tick, body_count, joint_count}` and then each field as its
/// own array (structure of arrays), little-endian, to `out`.
pub(crate) fn write_into(layout: u64, tick: u64, states: &BodyStates, out: &mut Vec<u8>) {
    let n = states.bodies.len();
    let moves = states.bodies.iter().filter(|s| s.moved.is_some()).count();
    let (version, per_body) = match (&states.kept, states.regioned) {
        (Some(_), _) => (SNAPSHOT_VERSION, 103),
        (None, true) => (2, 103),
        (None, false) => (1, 95),
    };
    out.reserve(HEADER_LEN + n * per_body + moves * 64 + states.joints.len() * 8);
    out.extend_from_slice(&SNAPSHOT_MAGIC);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&layout.to_le_bytes());
    out.extend_from_slice(&tick.to_le_bytes());
    out.extend_from_slice(&(n as u32).to_le_bytes());
    out.extend_from_slice(&(states.joints.len() as u32).to_le_bytes());
    if states.kept.is_some() {
        out.push(u8::from(states.regioned));
    }
    let b = &states.bodies;
    let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    let v3 = |out: &mut Vec<u8>, v: Vec3| {
        f(out, v.x);
        f(out, v.y);
        f(out, v.z);
    };
    let q4 = |out: &mut Vec<u8>, q: Quat| {
        f(out, q.x);
        f(out, q.y);
        f(out, q.z);
        f(out, q.w);
    };
    for s in b {
        out.extend_from_slice(&s.handle.to_bits().to_le_bytes());
    }
    for s in b {
        out.push(kind_code(s.kind));
    }
    if states.regioned {
        for s in b {
            out.extend_from_slice(&s.region.x.to_le_bytes());
            out.extend_from_slice(&s.region.z.to_le_bytes());
        }
    }
    for s in b {
        v3(out, s.translation);
    }
    for s in b {
        q4(out, s.rotation);
    }
    for s in b {
        v3(out, s.linvel);
    }
    for s in b {
        v3(out, s.angvel);
    }
    for s in b {
        out.push(u8::from(s.sleeping));
    }
    for s in b {
        f(out, s.time_since_can_sleep);
    }
    for s in b {
        v3(out, s.next_translation);
    }
    for s in b {
        q4(out, s.next_rotation);
    }
    for s in b {
        out.push(u8::from(s.moved.is_some()));
    }
    for m in b.iter().filter_map(|s| s.moved.as_ref()) {
        for p in [m.from, m.to] {
            for c in [p.0.x, p.0.y, p.0.z] {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        q4(out, m.turn);
    }
    for j in &states.joints {
        out.extend_from_slice(&j.to_bits().to_le_bytes());
    }
    if let Some(kept) = &states.kept {
        out.extend_from_slice(&(states.hung.len() as u32).to_le_bytes());
        for (j, b) in &states.hung {
            out.extend_from_slice(&j.to_bits().to_le_bytes());
            out.extend_from_slice(&b.to_bits().to_le_bytes());
        }
        out.extend_from_slice(&kept::NUMBER.to_le_bytes());
        let length = out.len();
        out.extend_from_slice(&[0; 4]);
        kept::write(kept, out);
        let written = (out.len() - length - 4) as u32;
        out[length..length + 4].copy_from_slice(&written.to_le_bytes());
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// How many bytes are left.
    fn rest(&self) -> usize {
        self.data.len() - self.at
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], PhysicsError> {
        let s = self
            .data
            .get(self.at..self.at.saturating_add(n))
            .ok_or_else(|| corrupt(format!("ends early at byte {}", self.at)))?;
        self.at += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, PhysicsError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PhysicsError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn i32(&mut self) -> Result<i32, PhysicsError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u32(&mut self) -> Result<u32, PhysicsError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, PhysicsError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }

    fn f32(&mut self, what: &str) -> Result<f32, PhysicsError> {
        let b = self.take(4)?;
        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(corrupt(format!("{what} is not finite")))
        }
    }

    fn f64(&mut self, what: &str) -> Result<f64, PhysicsError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        let v = f64::from_le_bytes(a);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(corrupt(format!("{what} is not finite")))
        }
    }

    fn vec3(&mut self, what: &str) -> Result<Vec3, PhysicsError> {
        Ok(Vec3::new(self.f32(what)?, self.f32(what)?, self.f32(what)?))
    }

    fn quat(&mut self, what: &str) -> Result<Quat, PhysicsError> {
        let q = Quat {
            x: self.f32(what)?,
            y: self.f32(what)?,
            z: self.f32(what)?,
            w: self.f32(what)?,
        };
        let len2 = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
        if (len2 - 1.0).abs() > 1e-3 {
            return Err(corrupt(format!("{what} is not a unit quaternion")));
        }
        Ok(q)
    }
}

/// The header fields: layout and tick.
pub(crate) struct Header {
    pub layout: u64,
    pub tick: u64,
}

/// A placeholder that [`read_into`] overwrites field by field.
const BLANK: BodyState = BodyState {
    handle: BodyHandle::new(0, 0),
    kind: BodyKind::Dynamic,
    translation: Vec3::ZERO,
    rotation: Quat::IDENTITY,
    linvel: Vec3::ZERO,
    angvel: Vec3::ZERO,
    sleeping: false,
    time_since_can_sleep: 0.0,
    next_translation: Vec3::ZERO,
    next_rotation: Quat::IDENTITY,
    moved: None,
    region: RegionId::ZERO,
};

/// Reads a binary snapshot into `out`, whose buffers are cleared and reused, in one pass over
/// `data`: each field array is read straight into the bodies. Never panics; anything malformed
/// is [`PhysicsError::SnapshotCorrupt`] and an unknown version, or another build's memory of the step, is
/// [`PhysicsError::SnapshotMismatch`]. Version 1 reads with every body in region `(0, 0)`. On an
/// error `out` holds what was read so far.
pub(crate) fn read_into(data: &[u8], out: &mut BodyStates) -> Result<Header, PhysicsError> {
    out.bodies.clear();
    out.joints.clear();
    out.hung.clear();
    out.regioned = false;
    let mut last = out.kept.take();
    let mut r = Reader { data, at: 0 };
    if r.take(4)? != SNAPSHOT_MAGIC {
        return Err(corrupt("not a physics snapshot: the magic is not MPSN"));
    }
    let version = r.u16()?;
    let mut regioned = match version {
        1 | SNAPSHOT_VERSION => false,
        2 => true,
        _ => return Err(PhysicsError::SnapshotMismatch),
    };
    let layout = r.u64()?;
    let tick = r.u64()?;
    let n = r.u32()? as usize;
    let joints = r.u32()? as usize;
    if version == SNAPSHOT_VERSION {
        regioned = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a region flag is not 0 or 1")),
        };
    }
    let per_body: usize = if regioned { 103 } else { 95 };
    // Each body takes at least 95 bytes (103 with regions) and each joint 8, so counts the
    // data cannot hold are refused before anything is allocated for them.
    let rest = r.rest();
    if n > MAX_SNAPSHOT_BODIES
        || n.saturating_mul(per_body)
            .saturating_add(joints.saturating_mul(8))
            > rest
    {
        return Err(corrupt("the body or joint count does not fit the data"));
    }
    out.bodies.resize(n, BLANK);
    let bodies = &mut out.bodies[..];
    for b in bodies.iter_mut() {
        b.handle = BodyHandle::from_bits(r.u64()?);
    }
    if bodies.windows(2).any(|w| w[0].handle >= w[1].handle) {
        return Err(corrupt("body handles are not in strictly rising order"));
    }
    for b in bodies.iter_mut() {
        b.kind = match r.u8()? {
            0 => BodyKind::Dynamic,
            1 => BodyKind::Kinematic,
            2 => BodyKind::Static,
            _ => return Err(corrupt("unknown body kind")),
        };
    }
    if regioned {
        for b in bodies.iter_mut() {
            b.region = RegionId {
                x: r.i32()?,
                z: r.i32()?,
            };
        }
    }
    for b in bodies.iter_mut() {
        b.translation = r.vec3("a translation")?;
    }
    for b in bodies.iter_mut() {
        b.rotation = r.quat("a rotation")?;
    }
    for b in bodies.iter_mut() {
        b.linvel = r.vec3("a linear velocity")?;
    }
    for b in bodies.iter_mut() {
        b.angvel = r.vec3("an angular velocity")?;
    }
    for b in bodies.iter_mut() {
        b.sleeping = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a sleep flag is not 0 or 1")),
        };
    }
    for b in bodies.iter_mut() {
        let t = r.f32("a sleep timer")?;
        if t < 0.0 {
            return Err(corrupt("a sleep timer is negative"));
        }
        b.time_since_can_sleep = t;
    }
    for b in bodies.iter_mut() {
        b.next_translation = r.vec3("a kinematic target")?;
    }
    for b in bodies.iter_mut() {
        b.next_rotation = r.quat("a kinematic target rotation")?;
    }
    // The move flags come before the moves, so a body with a move holds a placeholder until
    // its move is read.
    const PENDING: BodyMove = BodyMove {
        from: WorldPos::ORIGIN,
        to: WorldPos::ORIGIN,
        turn: Quat::IDENTITY,
    };
    for (i, b) in bodies.iter_mut().enumerate() {
        let moved = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a move flag is not 0 or 1")),
        };
        if moved && b.kind != BodyKind::Kinematic {
            return Err(corrupt(format!("body {i} has a move but is not kinematic")));
        }
        b.moved = moved.then_some(PENDING);
    }
    for m in bodies.iter_mut().filter_map(|b| b.moved.as_mut()) {
        for slot in [&mut m.from, &mut m.to] {
            *slot = WorldPos(DVec3::new(
                r.f64("a move")?,
                r.f64("a move")?,
                r.f64("a move")?,
            ));
        }
        m.turn = r.quat("a move's turn")?;
    }
    out.joints.reserve(joints);
    for _ in 0..joints {
        out.joints.push(JointHandle::from_bits(r.u64()?));
    }
    if out.joints.windows(2).any(|w| w[0] >= w[1]) {
        return Err(corrupt("joint handles are not in strictly rising order"));
    }
    if version == SNAPSHOT_VERSION {
        let hung = r.u32()? as usize;
        if hung.saturating_mul(16) > r.rest() {
            return Err(corrupt("the count of what hangs does not fit the data"));
        }
        for _ in 0..hung {
            let joint = JointHandle::from_bits(r.u64()?);
            out.hung.push((joint, BodyHandle::from_bits(r.u64()?)));
        }
        if r.u16()? != kept::NUMBER {
            return Err(PhysicsError::SnapshotMismatch);
        }
        if r.u32()? as usize != r.rest() {
            return Err(corrupt("what the step keeps is not as long as it says"));
        }
        kept::read(&mut r, out.kept.insert(last.take().unwrap_or_default()))?;
    }
    if r.rest() != 0 {
        return Err(corrupt(format!("{} bytes are left over", r.rest())));
    }
    out.regioned = regioned;
    Ok(Header { layout, tick })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use euc_math::{DVec3, Vec3, WorldPos};

    use crate::*;

    fn balls(world: &mut PhysicsWorld, at: &[f64]) {
        for x in at {
            let ball = world
                .create_body(&BodyDesc::dynamic(WorldPos(DVec3::new(*x, 2.0, -*x))))
                .unwrap();
            world
                .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.5)))
                .unwrap();
        }
    }

    /// A world on the backend's step, which writes versions 1 and 2.
    fn backends() -> PhysicsWorldDesc {
        PhysicsWorldDesc {
            in_house_detection: false,
            in_house_step: false,
            ..PhysicsWorldDesc::default()
        }
    }

    #[test]
    fn mpsn_v1_reads_as_region_zero() {
        let mut world = PhysicsWorld::new(backends()).unwrap();
        balls(&mut world, &[0.0, 30.0, 900.0]);
        let bytes = world.snapshot().to_bytes();
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 1);
        let read = PhysicsSnapshot::from_bytes(&bytes).unwrap();
        assert_eq!(read.bodies().len(), 3);
        assert!(read.bodies().iter().all(|b| b.region == RegionId::ZERO));
        assert_eq!(read.bodies(), world.snapshot().bodies());
        // It writes back byte for byte, still version 1.
        assert_eq!(read.to_bytes(), bytes);
        world.restore(&read).unwrap();
    }

    #[test]
    fn mpsn_v2_round_trips_region_ids() {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc {
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 1024.0).unwrap()),
            ..backends()
        })
        .unwrap();
        balls(&mut world, &[0.0, 3_000.0, -70_000.0]);
        let snap = world
            .snapshot_filtered(&PhysicsSnapshotFilter::all())
            .unwrap();
        let bytes = snap.to_bytes();
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 2);
        let read = PhysicsSnapshot::from_bytes(&bytes).unwrap();
        let regions: Vec<RegionId> = read.bodies().iter().map(|b| b.region).collect();
        let expected: Vec<RegionId> = world
            .bodies()
            .iter()
            .map(|b| world.body_region(*b).unwrap())
            .collect();
        assert_eq!(regions, expected);
        assert_eq!(regions.len(), 3);
        assert!(regions.iter().any(|r| *r != RegionId::ZERO));
        assert_eq!(read.to_bytes(), bytes);
        // Every cut is refused, never a panic.
        for cut in 0..bytes.len() {
            assert!(PhysicsSnapshot::from_bytes(&bytes[..cut]).is_err());
        }
        world.restore(&read).unwrap();
    }

    #[test]
    fn a_body_state_restore_keeps_the_static_query_tree() {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
        for i in 0..50 {
            let wall = world
                .create_body(&BodyDesc::fixed(WorldPos(DVec3::new(
                    f64::from(i) * 3.0,
                    0.0,
                    0.0,
                ))))
                .unwrap();
            world
                .attach_collider(
                    wall,
                    &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 1.0))),
                )
                .unwrap();
        }
        let ball = world
            .create_body(&BodyDesc::dynamic(WorldPos(DVec3::new(0.0, 5.0, 0.0))))
            .unwrap();
        world
            .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.5)))
            .unwrap();
        let moving = world
            .snapshot_filtered(&PhysicsSnapshotFilter::moving())
            .unwrap();
        let only = world
            .snapshot_filtered(&PhysicsSnapshotFilter::only([ball]))
            .unwrap();
        let before = world.query();
        for snapshot in [&moving, &only] {
            world.restore(snapshot).unwrap();
            let after = world.query();
            assert!(!Arc::ptr_eq(&before, &after), "the dynamic tree is rebuilt");
            assert!(Arc::ptr_eq(&before.statics, &after.statics));
        }
        // Restoring a static body, or a full snapshot, rebuilds it.
        let all = world
            .snapshot_filtered(&PhysicsSnapshotFilter::all())
            .unwrap();
        world.restore(&all).unwrap();
        assert!(!Arc::ptr_eq(&before.statics, &world.query().statics));
        let before = world.query();
        let full = world.snapshot();
        world.restore(&full).unwrap();
        assert!(!Arc::ptr_eq(&before.statics, &world.query().statics));
    }
}
