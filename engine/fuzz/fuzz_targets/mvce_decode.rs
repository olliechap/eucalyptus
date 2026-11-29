//! Fuzzes the `MVCE` region chunk-edits decoder (VOX-08b), the catch-up a client reads from the
//! server, through `euc_voxel_data`'s own test fixture (`voxel_common::mvce_target`): an input is
//! a flags byte (bit 0: the chunks hold texels; the rest picks one of the fixture's regions,
//! the narrow edge ones among them) and the bytes. An accepted input must re-encode to the same
//! bytes and load as a catch-up, twice with the same state. Seeds: `seeds/mvce_decode/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let _ = euc_fuzz::voxel_common::mvce_target(bytes);
});
