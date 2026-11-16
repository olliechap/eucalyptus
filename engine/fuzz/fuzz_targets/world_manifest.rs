//! Fuzzes the world manifest reader (`euc_world::WorldManifest::open`) and walks whatever
//! opens. Seeds: `seeds/world_manifest/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if let Ok(manifest) = euc_world::WorldManifest::open(bytes) {
        let _ = manifest.layers().count();
        let _ = manifest.kinds().count();
        for cell in manifest.cells() {
            let _ = manifest.payloads(&cell).count();
            let _ = manifest.dependencies(&cell).count();
            let _ = manifest.find(cell.id);
            if let Some(parent) = cell.id.parent() {
                let _ = manifest.descendants(parent, cell.id.level());
            }
        }
    }
});
