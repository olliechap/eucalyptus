//! Body-state snapshots: a filter over which bodies a snapshot keeps, and the versioned binary
//! format (`MPSN`) for rollback, replays and repro bundles (PHYS-07).
//!
//! A body-state snapshot holds, per body, its pose, velocities, sleep state and sleep timer, its
//! kinematic target, and how a kinematic body moved in the last step; and the joints between the
//! bodies it keeps. It restores onto a world that still has those bodies and joints. The
//! solver's contact cache (warm-start impulses) is not part of it, and a restore leaves the
//! world's current contacts in place. Kinematic bodies, and bodies with no contact in the
//! resimulated ticks, resimulate bit for bit. Awake bodies in contact do not: they can differ
//! from the first run by about a millimetre over 16 ticks, and by how much depends on the world's
//! state when the snapshot is restored. The full in-memory snapshot
//! ([`PhysicsWorld::snapshot`](crate::PhysicsWorld::snapshot)) keeps everything, contacts
//! included, and is the bit-exact rollback. A later format version may add the contact cache as
//! an optional section; a reader of that version will still read version 1.

use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::query::BodyMove;
use crate::types::{BodyHandle, BodyKind, JointHandle, PhysicsError};

/// The binary format's first four bytes.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"MPSN";
/// The binary format version this build writes and reads.
pub const SNAPSHOT_VERSION: u16 = 1;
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

/// One body's mutable state, in the world's local `f32` frame.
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
}

/// Body states and the joints among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BodyStates {
    pub bodies: Vec<BodyState>,
    pub joints: Vec<JointHandle>,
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

/// Writes `{magic, version, layout, tick, body_count, joint_count}` and then each field as its
/// own array (structure of arrays), little-endian.
pub(crate) fn write(layout: u64, tick: u64, states: &BodyStates) -> Vec<u8> {
    let n = states.bodies.len();
    let mut out = Vec::with_capacity(34 + n * 140 + states.joints.len() * 8);
    out.extend_from_slice(&SNAPSHOT_MAGIC);
    out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
    out.extend_from_slice(&layout.to_le_bytes());
    out.extend_from_slice(&tick.to_le_bytes());
    out.extend_from_slice(&(n as u32).to_le_bytes());
    out.extend_from_slice(&(states.joints.len() as u32).to_le_bytes());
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
    for s in b {
        v3(&mut out, s.translation);
    }
    for s in b {
        q4(&mut out, s.rotation);
    }
    for s in b {
        v3(&mut out, s.linvel);
    }
    for s in b {
        v3(&mut out, s.angvel);
    }
    for s in b {
        out.push(u8::from(s.sleeping));
    }
    for s in b {
        f(&mut out, s.time_since_can_sleep);
    }
    for s in b {
        v3(&mut out, s.next_translation);
    }
    for s in b {
        q4(&mut out, s.next_rotation);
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
        q4(&mut out, m.turn);
    }
    for j in &states.joints {
        out.extend_from_slice(&j.to_bits().to_le_bytes());
    }
    out
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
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

/// Reads a binary snapshot. Never panics; anything malformed is [`PhysicsError::SnapshotCorrupt`]
/// and a newer version is [`PhysicsError::SnapshotMismatch`].
pub(crate) fn read(data: &[u8]) -> Result<(Header, BodyStates), PhysicsError> {
    let mut r = Reader { data, at: 0 };
    if r.take(4)? != SNAPSHOT_MAGIC {
        return Err(corrupt("not a physics snapshot: the magic is not MPSN"));
    }
    if r.u16()? != SNAPSHOT_VERSION {
        return Err(PhysicsError::SnapshotMismatch);
    }
    let layout = r.u64()?;
    let tick = r.u64()?;
    let n = r.u32()? as usize;
    let joints = r.u32()? as usize;
    // Each body takes at least 95 bytes and each joint 8, so counts the data cannot hold are
    // refused before anything is allocated for them.
    let rest = data.len() - r.at;
    if n > MAX_SNAPSHOT_BODIES
        || n.saturating_mul(95)
            .saturating_add(joints.saturating_mul(8))
            > rest
    {
        return Err(corrupt("the body or joint count does not fit the data"));
    }
    let mut handles = Vec::with_capacity(n);
    for _ in 0..n {
        handles.push(BodyHandle::from_bits(r.u64()?));
    }
    if handles.windows(2).any(|w| w[0] >= w[1]) {
        return Err(corrupt("body handles are not in strictly rising order"));
    }
    let mut kinds = Vec::with_capacity(n);
    for _ in 0..n {
        kinds.push(match r.u8()? {
            0 => BodyKind::Dynamic,
            1 => BodyKind::Kinematic,
            2 => BodyKind::Static,
            _ => return Err(corrupt("unknown body kind")),
        });
    }
    let vecs = |r: &mut Reader<'_>, what: &str| -> Result<Vec<Vec3>, PhysicsError> {
        (0..n).map(|_| r.vec3(what)).collect()
    };
    let quats = |r: &mut Reader<'_>, what: &str| -> Result<Vec<Quat>, PhysicsError> {
        (0..n).map(|_| r.quat(what)).collect()
    };
    let translations = vecs(&mut r, "a translation")?;
    let rotations = quats(&mut r, "a rotation")?;
    let linvels = vecs(&mut r, "a linear velocity")?;
    let angvels = vecs(&mut r, "an angular velocity")?;
    let mut sleeping = Vec::with_capacity(n);
    for _ in 0..n {
        sleeping.push(match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a sleep flag is not 0 or 1")),
        });
    }
    let mut timers = Vec::with_capacity(n);
    for _ in 0..n {
        let t = r.f32("a sleep timer")?;
        if t < 0.0 {
            return Err(corrupt("a sleep timer is negative"));
        }
        timers.push(t);
    }
    let next_translations = vecs(&mut r, "a kinematic target")?;
    let next_rotations = quats(&mut r, "a kinematic target rotation")?;
    let mut has_move = Vec::with_capacity(n);
    for (i, kind) in kinds.iter().enumerate() {
        let moved = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a move flag is not 0 or 1")),
        };
        if moved && *kind != BodyKind::Kinematic {
            return Err(corrupt(format!("body {i} has a move but is not kinematic")));
        }
        has_move.push(moved);
    }
    let mut bodies = Vec::with_capacity(n);
    for i in 0..n {
        let moved = if has_move[i] {
            let mut p = [WorldPos::ORIGIN; 2];
            for slot in &mut p {
                *slot = WorldPos(DVec3::new(
                    r.f64("a move")?,
                    r.f64("a move")?,
                    r.f64("a move")?,
                ));
            }
            Some(BodyMove {
                from: p[0],
                to: p[1],
                turn: r.quat("a move's turn")?,
            })
        } else {
            None
        };
        bodies.push(BodyState {
            handle: handles[i],
            kind: kinds[i],
            translation: translations[i],
            rotation: rotations[i],
            linvel: linvels[i],
            angvel: angvels[i],
            sleeping: sleeping[i],
            time_since_can_sleep: timers[i],
            next_translation: next_translations[i],
            next_rotation: next_rotations[i],
            moved,
        });
    }
    let mut joint_handles = Vec::with_capacity(joints);
    for _ in 0..joints {
        joint_handles.push(JointHandle::from_bits(r.u64()?));
    }
    if joint_handles.windows(2).any(|w| w[0] >= w[1]) {
        return Err(corrupt("joint handles are not in strictly rising order"));
    }
    if r.at != data.len() {
        return Err(corrupt(format!(
            "{} bytes follow the last joint",
            data.len() - r.at
        )));
    }
    Ok((
        Header { layout, tick },
        BodyStates {
            bodies,
            joints: joint_handles,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use euc_math::{DVec3, Vec3, WorldPos};

    use crate::*;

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
