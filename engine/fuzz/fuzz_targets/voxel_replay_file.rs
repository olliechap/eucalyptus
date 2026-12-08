//! Fuzzes a version 2 replay of a voxel server (VOX-16): opens a file into a client with the
//! voxel registry, field and follow and the voxel keyframe sink, seeks to its keyframes, which
//! hands the sink their region pages, and plays to its end, the follow running after each step,
//! through `euc_replication::fuzz::replay_file_seeking`. Seeds: `seeds/voxel_replay_file/`,
//! written by `euc_voxel_net`'s `tests/fuzz_seeds.rs`.
//!
//! As in `replay_file`, each input's two registry hashes (bytes 8 to 24 of the header) are set
//! to this registry's before it is read, so the seeds and their mutations reach the records.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let mut r = euc_fuzz::voxel_replay();
    let mut input = bytes.to_vec();
    if input.len() >= 24 {
        input[8..16].copy_from_slice(&r.registry.schema_hash().to_le_bytes());
        input[16..24].copy_from_slice(&r.registry.class_table_hash().to_le_bytes());
    }
    let _ = euc_replication::fuzz::replay_file_seeking(
        &r.registry,
        r.channels,
        &mut r.world,
        &input,
        euc_voxel_net::add_voxel_keyframe_sink,
        euc_ecs::World::run_schedule,
    );
});
