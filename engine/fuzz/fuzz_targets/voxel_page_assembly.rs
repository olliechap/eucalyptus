//! Fuzzes a client's voxel follow (VOX-08e, E11 and G6): pages, batches, proxy despawns and
//! respawns and field resets, read from the input by `euc_voxel_net`'s fixture
//! (`tests/common/fixture.rs`, `page_assembly`). It asserts the follow never panics, holds at most
//! one region's bound of assembly bytes and the buffer's bound, and loads a true catch-up as the
//! reference region. Seeds: `seeds/voxel_page_assembly/`, written by `euc_voxel_net`'s
//! `tests/fuzz_seeds.rs`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let _ = euc_fuzz::voxel_net_fixture::page_assembly(bytes);
});
