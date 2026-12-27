//! Replicated mounts (ANIM-26): a rider's seat on the wire, so every client seats the riders the
//! server seated.
//!
//! - **Server** ([`PUBLISH_SEATS`], after `anim.mounts`): each networked entity with a
//!   `RiderSeat` whose mount is networked gets a [`NetRiderSeat`] naming the mount by its
//!   `NetEntity`, the seat (a socket of the mount's skeleton by index, or a joint), the seat's
//!   offset and the blend onto it. A rider that loses its `RiderSeat` loses the mirror, and
//!   replication removes it on every client.
//! - **Client** ([`FOLLOW_SEATS`], before `anim.evaluate`): each replicated entity the client
//!   does not predict gets the `RiderSeat` its mirror names, once its mount and the mount's
//!   graph are here, so `anim.mounts` seats it on the same mount and seat on the same tick as
//!   the snapshot arrives. A seat that changes is inserted again (easing from where the rider
//!   stands); a mirror that goes takes the `RiderSeat` with it.
//!
//! The rider's lean (`RiderLean`) is not replicated: it is cosmetic, measured by each side from
//! the mount's transform, and a client that wants remote riders to lean gives them one from its
//! own mount data. Predicted riders are refused on these mounts by `euc_gameplay::start_mount`, so
//! nothing here is predicted. A vehicle's seats travel as [`NetSeat`](crate::NetSeat) instead.

use euc_animation::{AnimGraphInstance, RiderSeat, SocketAttach};
use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_math::{Quat, Transform, Vec3};
use euc_netcode::Predicted;
use euc_reflect::Reflect;
use euc_replication::{NetEntity, NetId, NetReplicate, Replicated};
use euc_transport::NetCodec;

/// Publishes [`NetRiderSeat`] on the server, after `anim.mounts`.
pub const PUBLISH_SEATS: &str = "gameplay_net.publish_seats";
/// Seats replicated riders from their [`NetRiderSeat`] on a client, before `anim.evaluate`.
pub const FOLLOW_SEATS: &str = "gameplay_net.follow_seats";

/// A rider's seat on the wire (ANIM-26), for everyone (`All`): the mount, the seat on it, the
/// seat's offset and the seconds the rider eases on over. Sent as snapshot state, so it costs
/// one bit a tick while it does not change and its whole size (about 31 bytes) when a rider
/// sits down or changes seat. Every number travels exactly (raw `f32` bits), so a client puts
/// the rider where the server does given the same mount pose.
///
/// The ease's progress is not sent: a client starts easing when the seat arrives, as the server
/// did when it seated the rider. The lean is not sent either (see the module docs).
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetRiderSeat {
    /// The mount.
    pub mount: NetEntity,
    /// Whether `seat` is a joint of the mount's skeleton, else the index of one of its sockets.
    pub joint: bool,
    pub seat: u16,
    /// The seat's offset (`RiderSeat::offset`), translation then rotation.
    pub tx: f32,
    pub ty: f32,
    pub tz: f32,
    pub rx: f32,
    pub ry: f32,
    pub rz: f32,
    pub rw: f32,
    /// `RiderSeat::blend_s`.
    pub blend_s: f32,
}

impl Component for NetRiderSeat {}

impl NetRiderSeat {
    /// `seat` as sent, for a mount whose `NetEntity` is `mount` and whose graph is `instance`:
    /// `None` when the seat names a socket the mount's skeleton does not have, or is on the entity
    /// itself (a vehicle's; GAME-73).
    pub fn capture(
        seat: &RiderSeat,
        mount: NetEntity,
        instance: &AnimGraphInstance,
    ) -> Option<Self> {
        let (joint, index) = match &seat.seat {
            SocketAttach::Joint(j) => (true, *j),
            SocketAttach::SocketName(name) => {
                let i = instance
                    .graph()
                    .skeleton
                    .sockets
                    .iter()
                    .position(|s| s.name == *name)?;
                (false, u16::try_from(i).ok()?)
            }
            // A vehicle's seat: GAME-73 sends those.
            SocketAttach::Entity => return None,
        };
        let (t, r) = (seat.offset.translation, seat.offset.rotation);
        Some(Self {
            mount,
            joint,
            seat: index,
            tx: t.x,
            ty: t.y,
            tz: t.z,
            rx: r.x,
            ry: r.y,
            rz: r.z,
            rw: r.w,
            blend_s: seat.blend_s,
        })
    }

    /// The seat it names on a mount playing `instance`: `None` for a socket index the mount's
    /// skeleton does not have.
    pub fn attach(&self, instance: &AnimGraphInstance) -> Option<SocketAttach> {
        if self.joint {
            return Some(SocketAttach::Joint(self.seat));
        }
        let socket = instance
            .graph()
            .skeleton
            .sockets
            .get(usize::from(self.seat))?;
        Some(SocketAttach::SocketName(socket.name.clone()))
    }

    /// The seat's offset (unit scale: a seat's scale is not sent).
    pub fn offset(&self) -> Transform {
        Transform {
            translation: Vec3::new(self.tx, self.ty, self.tz),
            rotation: Quat {
                x: self.rx,
                y: self.ry,
                z: self.rz,
                w: self.rw,
            },
            ..Transform::IDENTITY
        }
    }

    /// The `RiderSeat` it names, on client entity `mount` playing `instance`.
    pub fn rider_seat(&self, mount: Entity, instance: &AnimGraphInstance) -> Option<RiderSeat> {
        let mut seat = RiderSeat::new(mount, self.attach(instance)?);
        seat.offset = self.offset();
        seat.blend_s = self.blend_s;
        Some(seat)
    }
}

/// Networked riders with a seat.
type SeatedRiders = QueryState<Entity, (With<RiderSeat>, With<NetReplicate>)>;
/// Replicated entities with a seat.
type SeatedReplicas = QueryState<Entity, (With<RiderSeat>, With<NetId>)>;
/// Replicated entities that play a graph, with their ids.
type PlayingReplicas = QueryState<(Entity, &'static NetId), With<AnimGraphInstance>>;

fn sort_dedup(ids: &mut Vec<Entity>) {
    ids.sort_unstable_by_key(|e| e.to_bits());
    ids.dedup();
}

/// [`PUBLISH_SEATS`]'s queries and list, kept across ticks so a steady tick allocates nothing.
#[derive(Default)]
pub(crate) struct PublishSeats {
    seated: Option<SeatedRiders>,
    mirrored: Option<QueryState<Entity, With<NetRiderSeat>>>,
    riders: Vec<Entity>,
}

impl PublishSeats {
    /// Each networked rider's seat, written only when it changed, and removed from a networked
    /// entity that is no longer seated.
    pub(crate) fn run(&mut self, world: &mut World) {
        let riders = &mut self.riders;
        riders.clear();
        let seated = self.seated.get_or_insert_with(|| QueryState::new(world));
        riders.extend(seated.iter(world));
        let mirrored = self.mirrored.get_or_insert_with(|| QueryState::new(world));
        riders.extend(mirrored.iter(world));
        sort_dedup(riders);
        for &e in riders.iter() {
            let net = world.get::<RiderSeat>(e).and_then(|seat| {
                let mount = world.get::<NetId>(seat.mount)?.0;
                let instance = world.get::<AnimGraphInstance>(seat.mount)?;
                NetRiderSeat::capture(seat, mount, instance)
            });
            match net {
                Some(net) => {
                    if world.get::<NetRiderSeat>(e) != Some(&net) {
                        let _ = world.insert(e, net);
                    }
                }
                None => {
                    if world.get::<NetRiderSeat>(e).is_some() {
                        let _ = world.remove::<NetRiderSeat>(e);
                    }
                }
            }
        }
    }
}

/// Whether `current` seats on what `wanted` names, with its offset and blend.
fn same_seat(current: &RiderSeat, wanted: &RiderSeat) -> bool {
    current.mount == wanted.mount
        && current.seat == wanted.seat
        && current.offset.translation == wanted.offset.translation
        && current.offset.rotation == wanted.offset.rotation
        && current.blend_s.to_bits() == wanted.blend_s.to_bits()
}

/// [`FOLLOW_SEATS`]'s queries and lists, kept across ticks so a steady tick allocates nothing.
#[derive(Default)]
pub(crate) struct FollowSeats {
    mirrored: Option<QueryState<Entity, With<NetRiderSeat>>>,
    playing: Option<PlayingReplicas>,
    seated: Option<SeatedReplicas>,
    riders: Vec<Entity>,
    /// Replicated entities that play a graph by `NetEntity` bits, sorted, for a binary search
    /// per rider.
    mounts: Vec<(u32, Entity)>,
}

impl FollowSeats {
    /// Each replicated rider the client does not predict sits where its mirror says; a
    /// replicated entity whose mirror went stands up.
    pub(crate) fn run(&mut self, world: &mut World) {
        let Self {
            mirrored,
            playing,
            seated,
            riders,
            mounts,
        } = self;
        riders.clear();
        let mirrored = mirrored.get_or_insert_with(|| QueryState::new(world));
        riders.extend(mirrored.iter(world));
        sort_dedup(riders);
        mounts.clear();
        if !riders.is_empty() {
            // A mount plays a graph, so only replicated entities with one are candidates.
            let playing = playing.get_or_insert_with(|| QueryState::new(world));
            mounts.extend(playing.iter(world).map(|(e, id)| (id.0.to_bits(), e)));
            mounts.sort_unstable_by_key(|(id, e)| (*id, e.to_bits()));
        }
        for &e in riders.iter() {
            if world.get::<Predicted>(e).is_some() {
                continue;
            }
            let Some(net) = world.get::<NetRiderSeat>(e).copied() else {
                continue;
            };
            // The mount, once it is here and plays its graph; until then the rider waits.
            let id = net.mount.to_bits();
            let Some(&(_, mount)) = mounts
                .get(mounts.partition_point(|(m, _)| *m < id))
                .filter(|(m, _)| *m == id)
            else {
                continue;
            };
            let Some(wanted) = world
                .get::<AnimGraphInstance>(mount)
                .and_then(|i| net.rider_seat(mount, i))
            else {
                continue;
            };
            if world
                .get::<RiderSeat>(e)
                .is_some_and(|s| same_seat(s, &wanted))
            {
                continue;
            }
            let _ = world.insert(e, wanted);
        }
        // A replicated rider whose mirror went stands up.
        riders.clear();
        let seated = seated.get_or_insert_with(|| QueryState::new(world));
        riders.extend(seated.iter(world).filter(|e| {
            world.get::<NetRiderSeat>(*e).is_none() && world.get::<Predicted>(*e).is_none()
        }));
        sort_dedup(riders);
        for &e in riders.iter() {
            let _ = world.remove::<RiderSeat>(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_animation::{AnimGraphInstance, BoundGraph, Socket};
    use euc_transport::{BitReader, BitWriter};
    use std::sync::Arc;

    fn graph_with_a_saddle() -> Arc<BoundGraph> {
        let g = crate::anim::net_pawn_graph();
        let mut bound = (*g).clone();
        let mut skeleton = (*bound.skeleton).clone();
        skeleton.sockets.push(Socket {
            name: "saddle".into(),
            joint: 8,
            offset: Transform::IDENTITY,
        });
        bound.skeleton = Arc::new(skeleton);
        Arc::new(bound)
    }

    fn round_trip(net: &NetRiderSeat) -> NetRiderSeat {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        net.encode(&mut w).unwrap();
        assert!(w.bits_written() <= NetRiderSeat::MAX_BITS as _);
        w.finish();
        NetRiderSeat::decode(&mut BitReader::new(&buf)).unwrap()
    }

    #[test]
    fn a_seat_round_trips_exactly() {
        let g = graph_with_a_saddle();
        let instance = AnimGraphInstance::new(Arc::clone(&g));
        let mount = euc_ecs::Entity::from_bits((1 << 32) | 5).unwrap();
        let net_mount = NetEntity::from_bits(7);
        for attach in [
            SocketAttach::SocketName("saddle".into()),
            SocketAttach::Joint(8),
        ] {
            let mut seat = RiderSeat::new(mount, attach.clone());
            seat.offset = Transform {
                translation: Vec3::new(0.1 + 0.2, -0.05, 1.0 / 3.0),
                rotation: Quat::from_axis_angle(Vec3::UP, 0.3),
                ..Transform::IDENTITY
            };
            seat.blend_s = 0.25;
            let net = NetRiderSeat::capture(&seat, net_mount, &instance).unwrap();
            assert_eq!(round_trip(&net), net);
            let back = net.rider_seat(mount, &instance).unwrap();
            assert!(same_seat(&back, &seat), "{attach:?}");
        }
        // A socket the mount does not have is not sent.
        let seat = RiderSeat::new(mount, SocketAttach::SocketName("nope".into()));
        assert!(NetRiderSeat::capture(&seat, net_mount, &instance).is_none());
    }

    #[test]
    fn a_seat_costs_what_the_spec_reports() {
        // The mount's 32-bit id, a flag, the 16-bit seat and eight raw floats: 305 bits in
        // full; a delta is a changed bit per field and each changed field in full.
        assert_eq!(NetRiderSeat::MAX_BITS, 32 + 1 + 16 + 8 * 32);
        let a = NetRiderSeat {
            mount: NetEntity::from_bits(7),
            joint: true,
            seat: 8,
            tx: 0.0,
            ty: 0.1,
            tz: 0.0,
            rx: 0.0,
            ry: 0.0,
            rz: 0.0,
            rw: 1.0,
            blend_s: 0.2,
        };
        let bits = |t: &NetRiderSeat, b: &NetRiderSeat| {
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            t.encode_delta(b, &mut w).unwrap();
            w.bits_written()
        };
        assert_eq!(bits(&a, &a), 11);
        // Another mount, same seat: the id moves.
        let b = NetRiderSeat {
            mount: NetEntity::from_bits(9),
            ..a
        };
        assert_eq!(bits(&b, &a), 11 + 32);
    }
}
