//! Fuzzes the `.mpso` pipeline cache loader (`euc_rhi`'s `pso_disk::decode`), as given and with
//! the checksum resealed so mutations reach the parsing behind it. Seeds: `seeds/pso_decode/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    euc_rhi::fuzzing::decode_pso_cache(bytes);
});
