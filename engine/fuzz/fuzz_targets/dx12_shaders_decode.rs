//! Fuzzes the `.dxbc` file of compiled Direct3D 12 shaders (`euc_rhi`'s `dx12_shaders`, RHI-54),
//! as given and with the checksum put right so mutations reach the parsing behind it. Seeds:
//! `seeds/dx12_shaders_decode/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    euc_rhi::fuzzing::decode_dx12_shaders(bytes);
});
