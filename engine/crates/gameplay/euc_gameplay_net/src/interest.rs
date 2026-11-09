//! Replication's interest management fed from the networked pawns (GAME-41): the server writes
//! every replicated entity's `NetOrigin` and every client's view and team, so REPL-06's spatial
//! relevancy needs no setup of the game's own.

use euc_ecs::{Entity, With, World};
use euc_gameplay::{eye_of, look_of};
use euc_gameplay_weapons::{ProjectileShot, Weapon};
use euc_math::{Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_replication::{
    NetOrigin, NetRelevancyParent, NetReplicate, NetTeam, NetViews, Owner, ViewPoint,
};

use crate::mirror::NetPawn;

/// The server's world system, after `physics.sync_out`, that writes each replicated entity's
/// `NetOrigin` and each owning client's view point and team in `NetViews`.
pub const PUBLISH_INTEREST: &str = "gameplay_net.publish_interest";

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
/// - Each pawn with an `Owner` sets its owner's view point: the pawn's eye (`eye_of`, from
///   replicated pawn state) looking along its input's look (`look_of`), zero when it has none.
///   Nothing comes from the client but the input the pawn already steps with. A client with no
///   pawn keeps its last view.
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
        .collect();
    owned.sort_unstable_by_key(|(e, _)| e.to_bits());
    if owned.is_empty() {
        return;
    }
    let views: Vec<_> = owned
        .iter()
        .map(|&(pawn, Owner(conn))| {
            let view = eye_of(world, pawn).map(|position| ViewPoint {
                position,
                direction: look_of(world, pawn).unwrap_or(Vec3::ZERO),
            });
            (conn, view, world.get::<NetTeam>(pawn).copied())
        })
        .collect();
    if world.resource::<NetViews>().is_none() {
        world.insert_resource(NetViews::default());
    }
    let Some(net_views) = world.resource_mut::<NetViews>() else {
        return;
    };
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
