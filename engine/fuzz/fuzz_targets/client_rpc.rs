//! Fuzzes the client's RPC decoder (REPL-34) through `euc_replication::fuzz::client_rpc`.
//! Seeds: `seeds/client_rpc/` (a flags byte, then the message).

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if let Some((on_events, message)) = euc_fuzz::rpc_input(bytes) {
        let mut r = euc_fuzz::replication();
        let r = &mut *r;
        let _ = euc_replication::fuzz::client_rpc(&r.registry, &mut r.world, on_events, message);
    }
});
