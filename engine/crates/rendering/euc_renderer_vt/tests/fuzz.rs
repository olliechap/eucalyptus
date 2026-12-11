//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_kernel::JobSystem;
use euc_memory::CountingAllocator;
use euc_renderer_vt::{
    cook_virtual_texture, cook_virtual_texture_hdr, decode_page, VtAddress, VtCookDesc, VtHeader,
    VtIndex, VtPageFormat,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// A few small cooks, one of every page format.
fn cooks() -> Vec<Vec<u8>> {
    let jobs = JobSystem::new(0);
    [
        (128, 128, 64, VtPageFormat::Rgba8Srgb, VtAddress::Clamp),
        (256, 64, 64, VtPageFormat::Rgba8Unorm, VtAddress::Wrap),
        (256, 256, 128, VtPageFormat::Rgba8Srgb, VtAddress::Wrap),
        (64, 32, 16, VtPageFormat::Bc7Srgb, VtAddress::Clamp),
        (32, 32, 16, VtPageFormat::Bc7Unorm, VtAddress::Wrap),
        (32, 64, 16, VtPageFormat::Bc5Unorm, VtAddress::Clamp),
        (32, 32, 16, VtPageFormat::Rgba16Float, VtAddress::Clamp),
        (32, 32, 16, VtPageFormat::Bc6hUfloat, VtAddress::Wrap),
        // APIPE-50c's formats, with real cooked headers and indexes.
        (64, 32, 16, VtPageFormat::Etc2Rgba8Srgb, VtAddress::Clamp),
        (32, 64, 16, VtPageFormat::EacRg11Unorm, VtAddress::Wrap),
        (32, 32, 16, VtPageFormat::Rgb9e5Ufloat, VtAddress::Clamp),
    ]
    .into_iter()
    .map(|(w, h, page, format, address)| {
        let desc = VtCookDesc {
            page_texels: page,
            format,
            address,
            ..VtCookDesc::default()
        };
        if format.is_hdr() {
            let halves: Vec<u16> = (0..w * h * 4).map(|i| (i * 977 % 0x7bff) as u16).collect();
            cook_virtual_texture_hdr(w, h, &halves, &desc, &jobs).unwrap()
        } else {
            let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 31 % 251) as u8).collect();
            cook_virtual_texture(w, h, &rgba, &desc, &jobs).unwrap()
        }
    })
    .collect()
}

/// The header and index of each cook: what a reader decodes before any page.
fn prefixes(cooks: &[Vec<u8>]) -> Vec<Vec<u8>> {
    cooks
        .iter()
        .map(|cooked| {
            let len = VtIndex::prefix_len(cooked).unwrap() as usize;
            cooked[..len].to_vec()
        })
        .collect()
}

/// Page sides the page decoder is driven at: legal slots, and one that is not whole blocks.
const SIDES: [u32; 4] = [24, 72, 136, 13];

/// The first page of each cook, behind two bytes that pick the format and the side.
fn pages(cooks: &[Vec<u8>]) -> Vec<Vec<u8>> {
    cooks
        .iter()
        .map(|cooked| {
            let index = VtIndex::decode(cooked).unwrap();
            let format = index.header.format;
            let side = index.header.layout.slot_texels();
            let (offset, len) = index.page_range(0, 0, 0).unwrap();
            let code = VtPageFormat::ALL.iter().position(|f| *f == format).unwrap() as u8;
            let at = SIDES.iter().position(|s| *s == side).unwrap() as u8;
            let mut seed = vec![code, at];
            seed.extend_from_slice(&cooked[offset as usize..offset as usize + len as usize]);
            seed
        })
        .collect()
}

#[test]
fn fuzz_decoders() {
    let cooks = cooks();
    let seeds = prefixes(&cooks);
    let page_seeds = pages(&cooks);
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
        // REND-40: a device without BC transcodes every block page it reads.
        .target(Target::new("vt_page_decode", page_seeds, |bytes| {
            let (Some(&code), Some(&at)) = (bytes.first(), bytes.get(1)) else {
                return;
            };
            let format = VtPageFormat::ALL[usize::from(code) % VtPageFormat::ALL.len()];
            let side = SIDES[usize::from(at) % SIDES.len()];
            let body = &bytes[2..];
            if let Ok(texels) = decode_page(format, side, body) {
                let s = side as usize;
                assert_eq!(texels.len(), s * s * format.texel_bytes());
            }
            // The same bytes cut or padded to a whole page, so the block decoders run.
            let len = format.page_bytes(side);
            let mut page = body.iter().copied().cycle().take(len).collect::<Vec<u8>>();
            page.resize(len, 0);
            let _ = decode_page(format, side, &page);
        }))
        .run_or_panic();
}
