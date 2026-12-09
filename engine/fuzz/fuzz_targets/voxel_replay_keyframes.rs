//! Fuzzes the voxel replay keyframe sink (VOX-16): opens a replay file into a client with the
//! voxel sink, plays it to its end and seeks to its keyframes, through
//! `euc_replication::fuzz::replay_file_seeking`, so every keyframe's region pages reach the
//! sink. Seeds: `seeds/voxel_replay_keyframes/`, written by `euc_voxel_net`'s
//! `tests/fuzz_seeds.rs`: a recording with the voxel keyframe source, and crafted files of
//! empty and short pages.
//!
//! As in `replay_file`, each input's two registry hashes (bytes 8 to 24 of the header) are set
//! to this registry's before it is read, so the seeds and their mutations reach the records.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let mut r = euc_fuzz::voxel_replication();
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
    );
});
