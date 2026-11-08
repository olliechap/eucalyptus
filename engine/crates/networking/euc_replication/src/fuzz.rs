//! Entry points for the RPC decoders' robustness tests and fuzzers (REPL-05). Not an API: each
//! runs one untrusted message through the same code `receive` does, then empties the inboxes
//! it filled, so a caller can count what one input allocates.

use euc_ecs::World;
use euc_transport::ConnectionId;

use crate::rpc::{clear_rejected, Buckets};
use crate::{ReplicationError, ReplicationRegistry, RpcRejectReason};

/// A client's `Rpc` message on the server, at `tick`, with fresh rate limits: `Err` with the
/// rejection and whether it is a protocol error.
pub fn server_rpc(
    registry: &ReplicationRegistry,
    world: &mut World,
    on_events: bool,
    bytes: &[u8],
    tick: u64,
) -> Result<(), (RpcRejectReason, bool)> {
    let mut buckets = Buckets::default();
    let (_, outcome) = crate::server::receive_rpc(
        registry,
        &mut buckets,
        world,
        ConnectionId(1),
        on_events,
        bytes,
        tick,
        60,
    );
    clear(registry, world);
    outcome
}

/// A server's `Rpc` message on a client.
pub fn client_rpc(
    registry: &ReplicationRegistry,
    world: &mut World,
    on_events: bool,
    bytes: &[u8],
) -> Result<(), ReplicationError> {
    let outcome = crate::client::client_rpc(registry, world, ConnectionId(1), on_events, bytes);
    clear(registry, world);
    outcome.map(|_| ())
}

fn clear(registry: &ReplicationRegistry, world: &mut World) {
    for rpc in registry.rpcs() {
        rpc.deliver.clear(world);
    }
    clear_rejected(world);
}
