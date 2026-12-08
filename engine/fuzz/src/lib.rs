//! Shared fixtures for the fuzz targets. The replication targets (REPL-28, REPL-34) decode with
//! the registry `euc_replication`'s own tests use, compiled from the same file, so the seeds
//! its tests write (`seeds/replay_file`, `server_rpc`, `client_rpc`, `client_batch`) open here
//! exactly as they do there. No feature a shipped build lacks is turned on.

#![allow(dead_code, unused_imports)]

#[path = "../../crates/networking/euc_replication/tests/common/mod.rs"]
pub mod repl_common;

/// The voxel target's fixture (VOX-08b): `euc_voxel_data`'s `tests/common`, so the seeds its
/// `tests/fuzz_seeds.rs` writes (`seeds/mvce_decode`) open here exactly as they do there.
#[path = "../../crates/rendering/euc_voxel_data/tests/common/mod.rs"]
pub mod voxel_common;

/// The voxel targets' fixture (VOX-08d, VOX-08e): `euc_voxel_net`'s `tests/common/fixture.rs`,
/// so the seeds its `tests/fuzz_seeds.rs` writes (`seeds/client_rpc/voxel_*`,
/// `seeds/server_rpc/voxel_*` and `seeds/voxel_page_assembly`) open here exactly as they do
/// there.
#[path = "../../crates/rendering/euc_voxel_net/tests/common/fixture.rs"]
pub mod voxel_net_fixture;

use std::sync::Arc;

use euc_ecs::World;
use euc_replication::{ReplicationChannels, ReplicationRegistry};

/// The registry, its channels and a world to decode into.
pub struct Replication {
    pub registry: Arc<ReplicationRegistry>,
    pub channels: ReplicationChannels,
    pub world: World,
}

/// A fresh replication fixture for one input (REPL-28 review N1): a new world and its
/// registry, so no input depends on the ones before it, a crash reproduces from its artifact
/// alone, and nothing an input leaves in the world grows across a run.
pub fn replication() -> Replication {
    let (world, registry) = repl_common::world_with(&repl_common::rpcs::rpc_builder());
    let channels = ReplicationChannels::from_layout(&repl_common::layout()).unwrap();
    Replication {
        registry,
        channels,
        world,
    }
}

/// [`replication`] with the voxel registry (VOX-08d): what a `client_rpc` input whose flags set
/// bit 1 decodes with.
pub fn voxel_replication() -> Replication {
    let (world, registry) = voxel_net_fixture::voxel_replication();
    let channels = ReplicationChannels::from_layout(&repl_common::layout()).unwrap();
    Replication {
        registry,
        channels,
        world,
    }
}

/// [`replication`] with the voxel registry, field and follow (VOX-16): what a
/// `voxel_replay_file` input plays into, with the voxel keyframe sink.
pub fn voxel_replay() -> Replication {
    let (world, registry) = voxel_net_fixture::voxel_replay_replication();
    let channels = ReplicationChannels::from_layout(&repl_common::layout()).unwrap();
    Replication {
        registry,
        channels,
        world,
    }
}

/// Whether an RPC input's flags (its first byte) set bit 1, which picks the voxel registry in
/// `client_rpc` and the voxel server in `server_rpc`.
pub fn voxel_input(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|f| f & 2 != 0)
}

/// An RPC target's input: the first byte's bit 0 says the message came on the events channel;
/// the rest is the message (the layout `euc_replication`'s `tests/fuzz_seeds.rs` writes).
pub fn rpc_input(bytes: &[u8]) -> Option<(bool, &[u8])> {
    let (&flags, message) = bytes.split_first()?;
    Some((flags & 1 != 0, message))
}
