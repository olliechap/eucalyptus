//! Fuzzes the server's RPC decoder (REPL-34) through `euc_replication::fuzz::server_rpc`.
//! Seeds: `seeds/server_rpc/` (a flags byte, then the message). Flag bit 1 decodes with the
//! voxel registry against a voxel server, and runs an accepted voxel RPC through the server's
//! drain and resync handler (VOX-08e, G6; the `voxel_*` seeds).

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if let Some((on_events, message)) = euc_fuzz::rpc_input(bytes) {
        if euc_fuzz::voxel_input(bytes) {
            let (mut world, registry) = euc_fuzz::voxel_net_fixture::voxel_server_replication();
            let _ = euc_fuzz::voxel_net_fixture::voxel_server_rpc(
                &registry, &mut world, on_events, message,
            );
        } else {
            let mut r = euc_fuzz::replication();
            let _ =
                euc_replication::fuzz::server_rpc(&r.registry, &mut r.world, on_events, message, 1);
        }
    }
});
