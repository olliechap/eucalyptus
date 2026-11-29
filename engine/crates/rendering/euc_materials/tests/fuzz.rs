//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): the PSO
//! payload's shader blobs (`.mpso`) and its manifest entries, which a game reads from its
//! package. One test, so the counting allocator measures one input at a time. `cargo test` runs a
//! short smoke; the nightly `xtask fuzz` runs each target for longer with a new seed.

use euc_materials::{
    decode_blob, encode_blob, standard_material, MaterialDomain, MaterialSettings, PsoCook,
    PsoManifest, PsoRecord, STANDARD_OPAQUE,
};
use euc_memory::CountingAllocator;
use euc_rhi::{BytecodeTarget, ContentHash};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// The blob header's size: magic, format, target, padding, hash, length.
const MPSO_HEADER: usize = 32;

/// Writes the length and hash a blob's payload has, so a mutation reaches the checks after them.
fn fix_blob(bytes: &mut [u8]) {
    if bytes.len() < MPSO_HEADER {
        return;
    }
    let payload = &bytes[MPSO_HEADER..];
    let hash = ContentHash::of(payload).0.to_le_bytes();
    let len = (payload.len() as u64).to_le_bytes();
    bytes[16..24].copy_from_slice(&hash);
    bytes[24..32].copy_from_slice(&len);
}

fn blobs() -> Vec<Vec<u8>> {
    vec![
        encode_blob(BytecodeTarget::Wgsl, b""),
        encode_blob(
            BytecodeTarget::Wgsl,
            b"@compute @workgroup_size(1) fn main() {}",
        ),
        encode_blob(BytecodeTarget::SpirV, &[0x03, 0x02, 0x23, 0x07, 0, 1, 0, 0]),
        encode_blob(BytecodeTarget::MetalLib, &[0xff; 40]),
    ]
}

/// A cook's manifest: the opaque and masked standard materials, one cull state added.
fn manifest() -> PsoManifest {
    let mut cook = PsoCook::new(MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    });
    for domain in [MaterialDomain::Surface, MaterialDomain::Masked] {
        cook.add_material(standard_material(domain)).unwrap();
    }
    cook.add_cull(STANDARD_OPAQUE, true).unwrap();
    cook.manifest().unwrap()
}

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok()
}

#[test]
fn fuzz_decoders() {
    let blobs = blobs();
    for s in &blobs {
        decode_blob(s).unwrap();
    }
    let manifest = manifest();
    // A graphics entry and the last (a shadow pipeline), and a two-entry manifest and an empty
    // one: the whole cook's manifest is tens of kilobytes of text.
    let records: Vec<Vec<u8>> = [&manifest.records[0], manifest.records.last().unwrap()]
        .iter()
        .map(|r| r.to_ron().unwrap().into_bytes())
        .collect();
    let manifests: Vec<Vec<u8>> = [
        PsoManifest::default(),
        PsoManifest {
            records: manifest.records[..2].to_vec(),
        },
    ]
    .iter()
    .map(|m| m.to_ron().unwrap().into_bytes())
    .collect();
    for s in &records {
        PsoRecord::from_ron(text(s).unwrap()).unwrap();
    }
    for s in &manifests {
        PsoManifest::from_ron(text(s).unwrap()).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("materials_pso_blob", blobs, |bytes| {
                round_trip(bytes, decode_blob, |(target, _, payload)| {
                    encode_blob(*target, payload)
                });
            })
            .fixup(|b| fix_blob(b)),
        )
        .target(Target::new("materials_pso_entry", records, |bytes| {
            let Some(text) = text(bytes) else { return };
            round_trip(
                text.as_bytes(),
                |b| PsoRecord::from_ron(std::str::from_utf8(b).expect("text")),
                |r| r.to_ron().expect("a read entry writes").into_bytes(),
            );
            if let Ok(record) = PsoRecord::from_ron(text) {
                let _ = record.id();
                let _ = record.shaders();
            }
        }))
        .target(Target::new("materials_pso_manifest", manifests, |bytes| {
            let Some(text) = text(bytes) else { return };
            round_trip(
                text.as_bytes(),
                |b| PsoManifest::from_ron(std::str::from_utf8(b).expect("text")),
                |m| m.to_ron().expect("a read manifest writes").into_bytes(),
            );
            if let Ok(m) = PsoManifest::from_ron(text) {
                let _ = m.shaders();
            }
        }))
        .run_or_panic();
}
