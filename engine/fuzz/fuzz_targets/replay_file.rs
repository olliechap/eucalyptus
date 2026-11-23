//! Fuzzes the replay reader (REPL-28): opens a file and plays it to its end into a client of
//! its own, through `euc_replication::fuzz::replay_file`. Seeds: `seeds/replay_file/`, written
//! by `euc_replication`'s `tests/replay.rs`.
//!
//! The registry's names carry their crate's module path, so this crate's copy of the test
//! registry hashes differently from the tests' own. Each input's two registry hashes (bytes 8
//! to 24 of the header) are set to this registry's before it is read, so the seeds and their
//! mutations get past the header to the chunks, blocks and records. The hash comparison itself
//! is an equality check, covered by `a_header_of_another_format_version_or_registry_is_refused`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let mut r = euc_fuzz::replication();
    let r = &mut *r;
    let mut input = bytes.to_vec();
    if input.len() >= 24 {
        input[8..16].copy_from_slice(&r.registry.schema_hash().to_le_bytes());
        input[16..24].copy_from_slice(&r.registry.class_table_hash().to_le_bytes());
    }
    let _ = euc_replication::fuzz::replay_file(&r.registry, r.channels, &mut r.world, &input);
    // The spawn and despawn events the proxies left: a frame's schedule clears them.
    r.world.run_schedule();
});
