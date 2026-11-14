//! Entry points for the RPC decoders' robustness tests and fuzzers (REPL-05), the replay
//! reader's (REPL-09) and the `SpawnBatch` decoder's (REPL-10). Not an API: each
//! runs one untrusted message through the same code `receive` does, then empties the inboxes
//! it filled, so a caller can count what one input allocates.

use euc_ecs::World;
use euc_transport::ConnectionId;

use crate::rpc::{clear_rejected, Buckets};
use crate::{
    ReplayReader, ReplaySource, ReplicationChannels, ReplicationClient, ReplicationError,
    ReplicationRegistry, RpcRejectReason,
};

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

/// A replay file (REPL-09), opened and played to its end into a client of its own, which is
/// then emptied: the ticks it applied, or the first refusal.
pub fn replay_file(
    registry: &std::sync::Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    world: &mut World,
    bytes: &[u8],
) -> Result<u64, ReplicationError> {
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), registry)?;
    let mut client = ReplicationClient::new(std::sync::Arc::clone(registry), channels);
    let mut ticks = 0;
    let played = loop {
        match reader.step_into(&mut client, world, 64) {
            Ok(0) => break Ok(ticks),
            Ok(n) => ticks += u64::from(n),
            Err(e) => break Err(e),
        }
    };
    client.playback_clear(world);
    clear(registry, world);
    played
}

/// A server's `SpawnBatch` (REPL-10) on a fresh client that has not joined yet, which is then
/// emptied: the entities it spawned, or the refusal. Checked whole before anything is applied.
pub fn client_batch(
    registry: &std::sync::Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    world: &mut World,
    bytes: &[u8],
) -> Result<usize, ReplicationError> {
    let mut client = ReplicationClient::new(std::sync::Arc::clone(registry), channels);
    let mut report = crate::ApplyReport::default();
    let outcome = client
        .fuzz_batch(world, bytes, &mut report)
        .map(|()| client.map().len());
    client.playback_clear(world);
    clear(registry, world);
    outcome
}
