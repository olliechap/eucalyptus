//! Shooting from a seat (GAME-78). [`MountSeat::shoot`](crate::MountSeat::shoot) says whether
//! whoever sits there may, and how far round: [`may_shoot`]. What they shoot passes themselves, and
//! from a seat on the mount's own frame, such as a vehicle's, the mount too and whoever sits on it:
//! [`ShotPasses`]. Pure functions of the world, the same on a client and a server.

use euc_ecs::{ChildOf, Component, Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, OverlapHit, PhysicsWorld, Projectile, QueryFilter, Ray, SceneQuery, ShapeRef,
    SweepHit, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::riding::{seat_row, velocity_of};
use crate::{eye_of, look_angles, HitZoneCollider, MountSeat, RidePhase, Riding};

/// Whether a pawn may use its weapon from a seat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SeatShot {
    /// As on foot, also while it gets on and off.
    #[default]
    Free,
    Never,
    /// Once it sits, while it looks within the arc.
    Arc(ShootArc),
}

impl SeatShot {
    pub(crate) fn is_free(&self) -> bool {
        *self == Self::Free
    }

    /// Whether whoever sits on a mount turned by `rotation` may shoot along `look`.
    pub fn allows(&self, rotation: Quat, look: Vec3) -> bool {
        match self {
            Self::Free => true,
            Self::Never => false,
            Self::Arc(arc) => arc.holds(rotation.inverse().rotate(look)),
        }
    }
}

/// How far round a seat shoots, in the mount's frame, in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShootArc {
    /// From the first round to the left to the second: 0 is ahead, 90 left, -90 right. An arc over
    /// the back goes from, say, 100 to -100 (or 260). 360 or more is all round.
    pub yaw_deg: (f32, f32),
    /// The lowest and the highest; up is positive.
    pub pitch_deg: (f32, f32),
}

impl ShootArc {
    /// All round, and from straight down to straight up.
    pub const ALL_ROUND: Self = Self {
        yaw_deg: (-180.0, 180.0),
        pitch_deg: (-90.0, 90.0),
    };

    /// Whether a look in the mount's frame is within it.
    pub fn holds(&self, look: Vec3) -> bool {
        let look = look.normalize_or_zero();
        if look == Vec3::ZERO {
            return false;
        }
        let (yaw, pitch) = look_angles(look);
        let (yaw, pitch) = (yaw.to_degrees(), pitch.to_degrees());
        let (from, to) = self.yaw_deg;
        let width = if to < from {
            to + 360.0 - from
        } else {
            to - from
        };
        let round = (yaw - from).rem_euclid(360.0) <= width;
        (width >= 360.0 || round) && pitch >= self.pitch_deg.0 && pitch <= self.pitch_deg.1
    }
}

/// Whether `pawn` may shoot along `look`, as far as its seat goes: on foot always.
pub fn may_shoot(world: &World, pawn: Entity, look: Vec3) -> bool {
    let Some(riding) = world.get::<Riding>(pawn) else {
        return true;
    };
    let Some(seat) = seat_row(world, riding) else {
        // A mount that is gone, and that the pawn is about to leave.
        return true;
    };
    if riding.phase != RidePhase::Seated {
        return seat.shoot.is_free();
    }
    match world.get::<WorldTransform>(riding.mount) {
        Some(frame) => seat.lets_shoot(world, pawn, look, frame),
        None => seat.shoot.is_free(),
    }
}

impl MountSeat {
    /// Whether `pawn`, who sits here on a mount at `frame` and has its place there, may shoot along
    /// `look`: [`may_shoot`] for a caller that knows by other means who sits where (`euc_gameplay_net`).
    pub fn lets_shoot(
        &self,
        world: &World,
        pawn: Entity,
        look: Vec3,
        frame: &WorldTransform,
    ) -> bool {
        if !self.shoot.allows(frame.rotation, look) {
            return false;
        }
        let at = frame.rotation.rotate(self.reached_at());
        !(self.on_entity && eye_is_cut_off(world, pawn, frame.position.offset(at)))
    }
}

/// Whether something stands between the seat's point and the eye, as where the eye is above a low
/// roof, or in the wall that the vehicle scrapes along. Bodies that a server rewinds do not count:
/// a client has them elsewhere.
fn eye_is_cut_off(world: &World, pawn: Entity, seat: WorldPos) -> bool {
    let (Some(physics), Some(eye)) = (world.resource::<PhysicsWorld>(), eye_of(world, pawn)) else {
        return false;
    };
    let way = eye.relative_to(seat);
    let length = way.length();
    if length < 1e-3 {
        return false;
    }
    let ray = Ray::new(seat, way * (1.0 / length), length);
    let filter = QueryFilter::default().skip_rewound();
    let mut hits = Vec::new();
    physics.query().raycast_all(&ray, &filter, &mut hits);
    let passes = ShotPasses::of(world, pawn);
    hits.iter().any(|hit| !passes.passes(world, hit.entity))
}

/// On a pawn while something else than its [`Riding`] says what it shoots from (`euc_gameplay_net`,
/// for the length of its weapon's step): [`ShotPasses::of`] goes by this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShootsFrom {
    pub mount: Entity,
    /// [`ShotPasses::seen`].
    pub seen: Option<u64>,
    /// [`seat_velocity`].
    pub velocity: Vec3,
}

impl Component for ShootsFrom {}

/// How fast the seat goes that `pawn` shoots from, as whoever sits there sees it; zero on foot, and on
/// a mount whose skeleton carries its riders.
pub fn seat_velocity(world: &World, pawn: Entity) -> Vec3 {
    if let Some(from) = world.get::<ShootsFrom>(pawn) {
        return from.velocity;
    }
    let at = world.get::<WorldTransform>(pawn).map(|at| at.position);
    let mount = ShotPasses::of(world, pawn).mount;
    mount.map_or(Vec3::ZERO, |mount| velocity_of(world, mount, at))
}

/// On a server's pawn that sat on something: what it left last, and the last tick that the rewind
/// record has it there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeftSeat {
    pub mount: Entity,
    /// Of physics ([`PhysicsWorld::tick`]).
    pub tick: u64,
}

impl Component for LeftSeat {}

/// Whom a shot goes through: whoever shot it, and with a mount, that and everybody who sits on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShotPasses {
    pub shooter: Entity,
    /// What the shooter sat on as they shot, when that is passed.
    pub mount: Option<Entity>,
    /// The physics tick that a server rewinds the shot's targets to. Whoever has left the mount
    /// since then sits there in what the shooter saw, and is passed as well ([`LeftSeat`]).
    pub seen: Option<u64>,
}

impl ShotPasses {
    /// What a shot of `shooter` passes now.
    pub fn of(world: &World, shooter: Entity) -> Self {
        if let Some(&ShootsFrom { mount, seen, .. }) = world.get::<ShootsFrom>(shooter) {
            return Self {
                shooter,
                mount: Some(mount),
                seen,
            };
        }
        let riding = world.get::<Riding>(shooter);
        let mount = riding
            .filter(|riding| riding.phase == RidePhase::Seated)
            .filter(|riding| seat_row(world, riding).is_some_and(|seat| seat.on_entity))
            .map(|riding| riding.mount);
        Self {
            shooter,
            mount,
            seen: None,
        }
    }

    /// Whether `who` sits on the mount, or did as the shooter saw it.
    pub fn aboard(&self, world: &World, who: Entity) -> bool {
        let Some(mount) = self.mount else {
            return false;
        };
        let riding = world.get::<Riding>(who);
        if riding.is_some_and(|r| r.mount == mount && r.phase == RidePhase::Seated) {
            return true;
        }
        let left = self.seen.zip(world.get::<LeftSeat>(who));
        left.is_some_and(|(seen, left)| left.mount == mount && seen <= left.tick)
    }

    /// Whether the shot goes through a collider of `hit`: a hit zone is its owner's, and what is
    /// attached to the mount is the mount's.
    pub fn passes(&self, world: &World, hit: Option<Entity>) -> bool {
        let Some(hit) = hit else {
            return false;
        };
        let owner = world
            .get::<HitZoneCollider>(hit)
            .map_or(hit, |zone| zone.owner);
        if owner == self.shooter {
            return true;
        }
        let Some(mount) = self.mount else {
            return false;
        };
        if self.aboard(world, owner) {
            return true;
        }
        let mut at = owner;
        for _ in 0..16 {
            if at == mount {
                return true;
            }
            let Some(ChildOf(parent)) = world.get::<ChildOf>(at).copied() else {
                return false;
            };
            at = parent;
        }
        false
    }

    /// The first thing that `p` meets in `query` under `filter` and does not go through. It goes
    /// through `bodies` too, and through the entities `also` and their hit zones.
    pub fn sweep(
        &self,
        world: &World,
        query: &SceneQuery,
        mut filter: QueryFilter,
        p: &Projectile,
        bodies: &[BodyHandle],
        also: &[Option<Entity>],
    ) -> Option<SweepHit> {
        if let Some(own) = world
            .resource::<PhysicsWorld>()
            .and_then(|physics| physics.body_of(self.shooter))
        {
            filter = filter.exclude_body(own);
        }
        let passed = |body: BodyHandle, entity: Option<Entity>| {
            let owner = entity.map(|e| world.get::<HitZoneCollider>(e).map_or(e, |z| z.owner));
            bodies.contains(&body)
                || self.passes(world, entity)
                || (owner.is_some() && also.contains(&owner))
        };
        while filter.exclude.iter().any(Option::is_none) {
            let hit = query.sweep_projectile(p, &filter)?;
            if !passed(hit.body, hit.entity) {
                return Some(hit);
            }
            filter = filter.exclude_body(hit.body);
        }
        // A filter leaves out no more bodies than that, and somebody's hit zones are more. So each
        // body along the way by itself.
        let step = p.velocity * p.dt;
        let length = step.length();
        if !(length.is_finite() && length > 0.0) {
            return None;
        }
        // Of the two ways that a capsule lies along it, the one that turns less.
        let ahead = step * (step.y.signum() / length);
        let (x, z) = (ahead.z, -ahead.x);
        let turn = Quat {
            x,
            y: 0.0,
            z,
            w: 1.0 + ahead.y,
        }
        .normalize_or_identity();
        let along = ShapeRef::capsule(length * 0.5, p.radius + 0.01);
        let mut near: Vec<OverlapHit> = Vec::new();
        query.overlap(&along, p.from.offset(step * 0.5), turn, &filter, &mut near);
        let mut ahead: Vec<BodyHandle> = near
            .iter()
            .filter(|hit| !passed(hit.body, hit.entity))
            .map(|hit| hit.body)
            .collect();
        ahead.sort_unstable();
        ahead.dedup();
        let hits = ahead
            .into_iter()
            .filter_map(|body| query.sweep_projectile(p, &filter.only_body(body)));
        hits.min_by(|a, b| a.distance.total_cmp(&b.distance))
    }
}
