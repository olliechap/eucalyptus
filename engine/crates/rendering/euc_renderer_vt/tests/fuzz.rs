//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_kernel::JobSystem;
use euc_memory::CountingAllocator;
use euc_renderer_vt::{
    cook_virtual_texture, VtAddress, VtCookDesc, VtHeader, VtIndex, VtPageFormat,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// The header and index of a few small cooks: what a reader decodes before any page.
fn prefixes() -> Vec<Vec<u8>> {
    let jobs = JobSystem::new(0);
    [
        (128, 128, 64, VtPageFormat::Rgba8Srgb, VtAddress::Clamp),
        (256, 64, 64, VtPageFormat::Rgba8Unorm, VtAddress::Wrap),
        (256, 256, 128, VtPageFormat::Rgba8Srgb, VtAddress::Wrap),
    ]
    .into_iter()
    .map(|(w, h, page, format, address)| {
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 31 % 251) as u8).collect();
        let desc = VtCookDesc {
            page_texels: page,
            format,
            address,
        };
        let cooked = cook_virtual_texture(w, h, &rgba, &desc, &jobs).unwrap();
        let len = VtIndex::prefix_len(&cooked).unwrap() as usize;
        cooked[..len].to_vec()
    })
    .collect()
}

#[test]
fn fuzz_decoders() {
    let seeds = prefixes();
    for seed in &seeds {
        assert!(VtIndex::decode(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("vt_index_mvtx", seeds, |bytes| {
            round_trip(bytes, VtIndex::decode, VtIndex::encode);
            let _ = VtHeader::decode(bytes);
            let _ = VtIndex::prefix_len(bytes);
            if let Ok(index) = VtIndex::decode(bytes) {
                let layout = index.header.layout;
                for mip in 0..=layout.mips() {
                    let _ = index.page_range(mip, 0, 0);
                    let _ = index.page_range(mip, u32::MAX, 1);
                }
            }
        }))
        .run_or_panic();
}
