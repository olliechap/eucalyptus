//! Replication's interest management fed from the networked pawns (GAME-41): the server writes
//! every replicated entity's `NetOrigin` and every client's view and team, so REPL-06's spatial
//! relevancy needs no setup of the game's own.

use euc_ecs::{Component, Entity, With, World};
use euc_gameplay::{eye_of, look_of};
use euc_gameplay_weapons::{ProjectileShot, Weapon};
use euc_math::{Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_replication::{
    NetOrigin, NetRelevancyParent, NetReplicate, NetTeam, NetViews, Owner, ViewPoint,
};
use euc_transport::ConnectionId;

use crate::mirror::NetPawn;
use crate::vehicle_mirror::NetVehicle;

/// The server's world system, after `physics.sync_out`, that writes each replicated entity's
/// `NetOrigin` and each owning client's view point and team in `NetViews`.
pub const PUBLISH_INTEREST: &str = "gameplay_net.publish_interest";

/// Where a server pawn's client sees from, for its relevancy view point (ACHT-03): the eye in
/// first person, or the centre of a third-person camera's boom. Set it on the server pawn; with
/// none, first person (a third-person game that forgets it gets first-person margins). The boom
/// is the camera's full follow distance behind the eye along the look, ignoring the camera's
/// pull-in in front of walls; the shoulder offset widens the policy's sideways margin on both
/// sides, so either shoulder and a swap are covered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum NetViewKind {
    #[default]
    FirstPerson,
    ThirdPerson {
        /// The camera's follow distance, metres.
        follow_distance_m: f32,
    },
}

impl Component for NetViewKind {}

/// The view point of `pawn`'s client: its eye, or in third person the centre of its camera's
/// boom, the follow distance behind the eye along the look. The shoulder's side is not known to
/// the server ahead of the client's swap, so the policy widens its sideways margin by
/// [`view_side`] instead.
fn view_of(world: &World, pawn: Entity) -> Option<ViewPoint> {
    let look = look_of(world, pawn).unwrap_or(Vec3::ZERO);
    // From a seat, as its camera does (GAME-73).
    if let Some((pivot, eye, distance)) = euc_gameplay::seat_view(world, pawn) {
        let position = match world.get::<NetViewKind>(pawn).copied().unwrap_or_default() {
            NetViewKind::FirstPerson => eye,
            NetViewKind::ThirdPerson { follow_distance_m } => {
                pivot.offset(look * -distance.unwrap_or(follow_distance_m).max(0.0))
            }
        };
        return Some(ViewPoint {
            position,
            direction: look,
        });
    }
    let eye = eye_of(world, pawn)?;
    let position = match world.get::<NetViewKind>(pawn).copied().unwrap_or_default() {
        NetViewKind::FirstPerson => eye,
        NetViewKind::ThirdPerson { follow_distance_m } => {
            eye.offset(look * -follow_distance_m.max(0.0))
        }
    };
    Some(ViewPoint {
        position,
        direction: look,
    })
}

/// How far to either side of [`view_of`] the client's camera may sit: the aim rig's shoulder
/// offset in third person, 0 in first.
pub(crate) fn view_side(world: &World, pawn: Entity) -> f32 {
    match world.get::<NetViewKind>(pawn).copied().unwrap_or_default() {
        NetViewKind::FirstPerson => 0.0,
        NetViewKind::ThirdPerson { .. } => world
            .get::<euc_gameplay::AimRig>(pawn)
            .map_or(0.0, |r| r.shoulder_offset.abs()),
    }
}

/// Where a replicated entity is: its `WorldTransform`; a projectile with none, its shot's
/// position; a weapon with none, its carrier's. `None` leaves it unplaced.
fn place_of(world: &World, e: Entity) -> Option<WorldPos> {
    if let Some(t) = world.get::<WorldTransform>(e) {
        return Some(t.position);
    }
    if let Some(shot) = world.get::<ProjectileShot>(e) {
        return Some(shot.position);
    }
    let carrier = world.get::<Weapon>(e)?.owner;
    world.get::<WorldTransform>(carrier).map(|t| t.position)
}

/// The server's `gameplay_net.publish_interest`.
///
/// - Each replicated entity's `NetOrigin` follows [`place_of`], written only when it moved, so
///   an entity that stands still costs the relevancy pass nothing new.
/// - Each pawn with an `Owner` that is a client, not a server seat (BEH-10), sets its owner's
///   view point: the pawn's eye (`eye_of`, from
///   replicated pawn state) looking along its input's look (`look_of`), zero when it has none;
///   in third person ([`NetViewKind`]) the centre of its camera's boom (ACHT-03).
///   Nothing comes from the client but the input the pawn already steps with. A client with no
///   pawn that drives a networked vehicle (VEH-17) sees from its driver's camera; any other keeps
///   its last view.
/// - Its owner's team is the pawn's `NetTeam`, or none.
/// - Each replicated weapon is hidden with its carrier (REPL-26): its `NetRelevancyParent` is
///   its carrier (its `NetWeaponOf` pawn, else `Weapon::owner`) while that is replicated, and
///   goes in the tick that changes to anything else (a weapon dropped in the world, with its
///   `NetWeaponOf` taken off, is judged by its own place).
pub(crate) fn publish_interest(world: &mut World) {
    carry_relevancy(world);
    let placed: Vec<(Entity, Option<WorldPos>)> = world
        .query_filtered::<Entity, With<NetReplicate>>()
        .iter(world)
        .map(|e| (e, place_of(world, e)))
        .collect();
    for (e, at) in placed {
        let Some(at) = at else {
            continue;
        };
        if world.get::<NetOrigin>(e).map(|o| o.0) != Some(at) {
            let _ = world.insert(e, NetOrigin(at));
        }
    }
    let mut owned: Vec<(Entity, Owner)> = world
        .query_filtered::<(Entity, &Owner), With<NetPawn>>()
        .iter(world)
        .map(|(e, o)| (e, *o))
        // A server seat's bot (BEH-10) is no client: nothing is sent to it, so it has no view.
        .filter(|(_, o)| !o.0.is_local_seat())
        .collect();
    owned.sort_unstable_by_key(|(e, _)| e.to_bits());
    let mut driven: Vec<(Entity, ConnectionId)> = world
        .query_filtered::<(Entity, &Owner), With<NetVehicle>>()
        .iter(world)
        .map(|(e, o)| (e, o.0))
        .filter(|(_, o)| !o.is_local_seat() && !owned.iter().any(|(_, pawn)| pawn.0 == *o))
        .collect();
    driven.sort_unstable_by_key(|(e, conn)| (*conn, e.to_bits()));
    driven.dedup_by_key(|(_, conn)| *conn);
    if owned.is_empty() && driven.is_empty() {
        return;
    }
    let seats: Vec<_> = driven
        .iter()
        .map(|&(vehicle, conn)| (conn, crate::vehicle::view_of(world, vehicle)))
        .collect();
    let views: Vec<_> = owned
        .iter()
        .map(|&(pawn, Owner(conn))| {
            let view = view_of(world, pawn);
            (conn, view, world.get::<NetTeam>(pawn).copied())
        })
        .collect();
    if world.resource::<NetViews>().is_none() {
        world.insert_resource(NetViews::default());
    }
    let Some(net_views) = world.resource_mut::<NetViews>() else {
        return;
    };
    for (conn, view) in seats {
        if view.is_some() && net_views.view(conn) != view {
            net_views.set_view(conn, view);
        }
    }
    for (conn, view, team) in views {
        if let Some(view) = view
            && net_views.view(conn) != Some(view)
        {
            net_views.set_view(conn, Some(view));
        }
        if net_views.team(conn) != team {
            net_views.set_team(conn, team);
        }
    }
}

/// Keeps each replicated weapon's `NetRelevancyParent` on its carrier (REPL-26).
fn carry_relevancy(world: &mut World) {
    let mut weapons: Vec<(Entity, Entity)> = world
        .query_filtered::<(Entity, &Weapon), With<NetReplicate>>()
        .iter(world)
        .map(|(e, w)| {
            // A networked weapon's carrier is its `NetWeaponOf` pawn, which its step loads into
            // `Weapon::owner` each tick; without one, `Weapon::owner` as the game set it.
            let of = world.get::<crate::weapon::NetWeaponOf>(e).map(|o| o.pawn);
            (e, of.unwrap_or(w.owner))
        })
        .collect();
    weapons.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (weapon, owner) in weapons {
        let carried =
            owner != weapon && world.is_alive(owner) && world.get::<NetReplicate>(owner).is_some();
        let now = world.get::<NetRelevancyParent>(weapon).map(|p| p.0);
        match (carried, now) {
            (true, Some(p)) if p == owner => {}
            (true, _) => {
                let _ = world.insert(weapon, NetRelevancyParent(owner));
            }
            (false, Some(_)) => {
                let _ = world.remove::<NetRelevancyParent>(weapon);
            }
            (false, None) => {}
        }
    }
}
