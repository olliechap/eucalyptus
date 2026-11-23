//! Fuzzes the client's `SpawnBatch` decoder (REPL-34) on a fresh client, through
//! `euc_replication::fuzz::client_batch`. Seeds: `seeds/client_batch/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let mut r = euc_fuzz::replication();
    let r = &mut *r;
    let _ = euc_replication::fuzz::client_batch(&r.registry, r.channels, &mut r.world, bytes);
    r.world.run_schedule();
});
