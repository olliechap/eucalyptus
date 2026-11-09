//! Ownership commands (REPL-08) and relevancy commands (REPL-06). The trait is sealed, so
//! methods can be added.

use euc_ecs::{Commands, Entity, World};
use euc_transport::ConnectionId;

use crate::relevancy::{Erased, RelevancyRequests};
use crate::RelevancyPolicy;
use crate::{Owner, OwnerChange};

mod sealed {
    pub trait Sealed {}
    impl Sealed for euc_ecs::Commands<'_, '_> {}
    impl Sealed for euc_ecs::World {}
}

/// Replication's commands. Ownership changes only on the server: on a client these change that
/// world alone, and replication restores `Owner` on its proxies.
pub trait ReplicationCommandsExt: sealed::Sealed {
    /// Makes `owner` control `e` (`None`: no owner).
    ///
    /// - `at_tick: None` writes `Owner` now (at the sync point for [`Commands`]) and cancels a
    ///   pending change.
    /// - `at_tick: Some(t)` schedules the change as an [`OwnerChange`], which a later call
    ///   replaces. The server core applies it in `receive` of the first tick at or after `t`,
    ///   before that tick's simulation, so the tick's inputs and its snapshot both use the new
    ///   owner; a `t` it can no longer meet applies the next tick. Clients are told ahead, with
    ///   the tick it takes effect.
    fn set_owner(&mut self, e: Entity, owner: Option<ConnectionId>, at_tick: Option<u64>);

    /// Makes `e` relevant to `client` until `until_tick` (inclusive), whatever its distance and
    /// whatever any [`crate::RelevancyPolicy`] says: for kill cams and spectating a killer, so it
    /// reaches the client even behind a wall. A later call for the same client replaces the
    /// tick. Taken by the server's next send; on a client it does nothing. When it expires, a
    /// placed entity out of range leaves after the spatial grace (`repl.despawn_grace_s`), so a
    /// kill cam's target stays visible that long after the cam ends.
    fn force_relevant(&mut self, e: Entity, client: ConnectionId, until_tick: u64);

    /// Ends `e`'s dormancy at the server's next send, as if it changed.
    fn wake(&mut self, e: Entity);

    /// Adds a [`RelevancyPolicy`] for a plugin that does not hold the server's handle (anti-cheat's
    /// visibility policy, ACHT-03). The server takes it at its next send, after the policies it
    /// already has, in the order queued, and it judges every candidate at that send. On a client
    /// it does nothing and warns once.
    fn add_relevancy_policy<P: RelevancyPolicy>(&mut self, policy: P);
}

fn requests(world: &mut World) -> &mut RelevancyRequests {
    if world.resource::<RelevancyRequests>().is_none() {
        world.insert_resource(RelevancyRequests::default());
    }
    world
        .resource_mut::<RelevancyRequests>()
        .expect("inserted above")
}

fn apply(world: &mut World, e: Entity, owner: Option<ConnectionId>, at_tick: Option<u64>) {
    let result = match at_tick {
        Some(at_tick) => world.insert(e, OwnerChange { owner, at_tick }),
        None => {
            let written = match owner {
                Some(c) => world.insert(e, Owner(c)),
                None => world.remove::<Owner>(e),
            };
            written.and_then(|()| world.remove::<OwnerChange>(e))
        }
    };
    if let Err(error) = result {
        tracing::warn!(entity = %e.agent_id(), %error, "replication could not set an owner");
    }
}

impl ReplicationCommandsExt for World {
    fn set_owner(&mut self, e: Entity, owner: Option<ConnectionId>, at_tick: Option<u64>) {
        apply(self, e, owner, at_tick);
    }

    fn force_relevant(&mut self, e: Entity, client: ConnectionId, until_tick: u64) {
        requests(self).force.push((e, client, until_tick));
    }

    fn wake(&mut self, e: Entity) {
        requests(self).wake.push(e);
    }

    fn add_relevancy_policy<P: RelevancyPolicy>(&mut self, policy: P) {
        requests(self).policies.push(Box::new(Erased(policy)));
    }
}

impl ReplicationCommandsExt for Commands<'_, '_> {
    fn set_owner(&mut self, e: Entity, owner: Option<ConnectionId>, at_tick: Option<u64>) {
        self.push(move |world| apply(world, e, owner, at_tick));
    }

    fn force_relevant(&mut self, e: Entity, client: ConnectionId, until_tick: u64) {
        self.push(move |world| world.force_relevant(e, client, until_tick));
    }

    fn wake(&mut self, e: Entity) {
        self.push(move |world| world.wake(e));
    }

    fn add_relevancy_policy<P: RelevancyPolicy>(&mut self, policy: P) {
        self.push(move |world| world.add_relevancy_policy(policy));
    }
}
