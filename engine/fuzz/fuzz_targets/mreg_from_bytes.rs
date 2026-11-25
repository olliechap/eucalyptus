//! Fuzzes the runtime registry reader (`euc_asset_db::RuntimeRegistry::from_bytes`, ADB-09), as
//! given and with the trailer hash resealed so mutations reach the checks behind it. Seeds:
//! `seeds/mreg_from_bytes/`.

#![no_main]

/// The trailer: blake3 of everything before it.
const TRAILER: usize = 32;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let _ = euc_asset_db::RuntimeRegistry::from_bytes(bytes.to_vec());
    if bytes.len() >= TRAILER {
        let body = bytes.len() - TRAILER;
        let mut sealed = bytes[..body].to_vec();
        sealed.extend_from_slice(blake3::hash(&bytes[..body]).as_bytes());
        if let Ok(registry) = euc_asset_db::RuntimeRegistry::from_bytes(sealed) {
            for entry in registry.entries().take(64) {
                let _ = registry.resolve(entry.id);
                let _ = registry.type_of(entry.id);
            }
            for (from, _) in registry.redirects().take(64) {
                let _ = registry.resolve(from);
            }
        }
    }
});
