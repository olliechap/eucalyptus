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

/// The most keyframes [`replay_file_seeking`] seeks to, so one input's cost stays bounded.
pub const MAX_FUZZ_SEEKS: usize = 16;

/// A replay file (VOX-16) opened into a client that `install` has given its keyframe sinks
/// (a game's, such as the voxel sink), seeked to each of its first [`MAX_FUZZ_SEEKS`] keyframes,
/// which hands the sinks their records, then played from the last one to its end, with `run`
/// (the game's schedule, which loads what a sink kept) after each seek and step; the client is
/// then emptied. The ticks it applied after the last seek, or the first refusal.
pub fn replay_file_seeking(
    registry: &std::sync::Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    world: &mut World,
    bytes: &[u8],
    install: impl FnOnce(&mut ReplicationClient) -> Result<(), ReplicationError>,
    run: impl FnMut(&mut World),
) -> Result<u64, ReplicationError> {
    let mut client = ReplicationClient::new(std::sync::Arc::clone(registry), channels);
    let played = seek_and_play(registry, &mut client, world, bytes, install, run);
    client.playback_clear(world);
    clear(registry, world);
    played
}

fn seek_and_play(
    registry: &std::sync::Arc<ReplicationRegistry>,
    client: &mut ReplicationClient,
    world: &mut World,
    bytes: &[u8],
    install: impl FnOnce(&mut ReplicationClient) -> Result<(), ReplicationError>,
    mut run: impl FnMut(&mut World),
) -> Result<u64, ReplicationError> {
    install(client)?;
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), registry)?;
    let keyframes: Vec<u64> = reader.keyframes().take(MAX_FUZZ_SEEKS).collect();
    for tick in keyframes {
        reader.seek(client, world, tick)?;
        run(world);
    }
    let mut ticks = 0;
    loop {
        match reader.step_into(client, world, 1)? {
            0 => return Ok(ticks),
            n => ticks += u64::from(n),
        }
        run(world);
    }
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
