//! Shared fixtures for the fuzz targets. The replication targets (REPL-28, REPL-34) decode with
//! the registry `euc_replication`'s own tests use, compiled from the same file, so the seeds
//! its tests write (`seeds/replay_file`, `server_rpc`, `client_rpc`, `client_batch`) open here
//! exactly as they do there. No feature a shipped build lacks is turned on.

#![allow(dead_code, unused_imports)]

#[path = "../../crates/networking/euc_replication/tests/common/mod.rs"]
pub mod repl_common;

use std::sync::{Arc, Mutex, OnceLock};

use euc_ecs::World;
use euc_replication::{ReplicationChannels, ReplicationRegistry};

/// The registry, its channels and a world to decode into, made once per process.
pub struct Replication {
    pub registry: Arc<ReplicationRegistry>,
    pub channels: ReplicationChannels,
    pub world: World,
}

/// The replication fixture, locked for one input.
pub fn replication() -> std::sync::MutexGuard<'static, Replication> {
    static ONE: OnceLock<Mutex<Replication>> = OnceLock::new();
    ONE.get_or_init(|| {
        let (world, registry) = repl_common::world_with(&repl_common::rpcs::rpc_builder());
        let channels = ReplicationChannels::from_layout(&repl_common::layout()).unwrap();
        Mutex::new(Replication {
            registry,
            channels,
            world,
        })
    })
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An RPC target's input: the first byte's bit 0 says the message came on the events channel;
/// the rest is the message (the layout `euc_replication`'s `tests/fuzz_seeds.rs` writes).
pub fn rpc_input(bytes: &[u8]) -> Option<(bool, &[u8])> {
    let (&flags, message) = bytes.split_first()?;
    Some((flags & 1 != 0, message))
}
