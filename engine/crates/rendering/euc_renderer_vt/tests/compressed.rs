//! Compressed pages (REND-40), on the CPU: a block atlas holds four times the slots of a
//! budget, the twin samples block pages as they decode, pages of the wrong length fail, and
//! the measurement of memory saved, the encode and the transcode.

mod common;

use std::time::Instant;

use common::{ask_mip, hdr, page, smooth, ScriptedSource};
use euc_kernel::JobSystem;
use euc_renderer_vt::twin::{decode, decode_fallback, sample_mip, CpuAtlas};
use euc_renderer_vt::{
    cook_virtual_texture, cook_virtual_texture_hdr, decode_page, Bc7Quality, VirtualTextureSystem,
    VtCookDesc, VtHeader, VtIndex, VtPageFormat, VtSettings,
};

fn cook_as(format: VtPageFormat, side: u32, page_texels: u32, quality: Bc7Quality) -> Vec<u8> {
    let desc = VtCookDesc {
        page_texels,
        format,
        bc7_quality: quality,
        ..VtCookDesc::default()
    };
    let jobs = JobSystem::new(4);
    if format.is_hdr() {
        cook_virtual_texture_hdr(side, side, &hdr(side, side), &desc, &jobs).unwrap()
    } else {
        cook_virtual_texture(side, side, &smooth(side, side), &desc, &jobs).unwrap()
    }
}

/// Under the same budget a block atlas has four times the slots of an RGBA8 one; a system
/// whose device transcodes (its atlas holds RGBA8) is charged as RGBA8.
#[test]
fn a_block_atlas_holds_four_times_the_slots_under_a_budget() {
    let settings = VtSettings {
        atlas_size: 4096,
        page_size: 128,
        ..VtSettings::default()
    };
    let budget = settings.slot_bytes() * 100;
    let slots = |format: VtPageFormat, held: VtPageFormat| {
        let mut system = VirtualTextureSystem::new(settings, format);
        system.set_atlas_format(held);
        system.set_budget_bytes(Some(budget));
        system.update(0, &mut ScriptedSource::new(0));
        (system.slots_per_side(), system.atlas_bytes())
    };
    let (rgba, rgba_bytes) = slots(VtPageFormat::Rgba8Srgb, VtPageFormat::Rgba8Srgb);
    let (bc7, bc7_bytes) = slots(VtPageFormat::Bc7Srgb, VtPageFormat::Bc7Srgb);
    let (bc6, _) = slots(VtPageFormat::Bc6hUfloat, VtPageFormat::Bc6hUfloat);
    let (f16, _) = slots(VtPageFormat::Rgba16Float, VtPageFormat::Rgba16Float);
    let (moved, moved_bytes) = slots(VtPageFormat::Bc7Srgb, VtPageFormat::Rgba8Srgb);
    assert_eq!((rgba, bc7, bc6, f16, moved), (10, 20, 20, 7, 10));
    assert_eq!(
        bc7_bytes, rgba_bytes,
        "four times the slots in the same bytes"
    );
    assert_eq!(moved_bytes, rgba_bytes);
    assert!(rgba_bytes <= budget);
    // Only the format and its uncompressed format are taken.
    let mut system = VirtualTextureSystem::new(settings, VtPageFormat::Bc5Unorm);
    system.set_atlas_format(VtPageFormat::Rgba16Float);
    assert_eq!(system.atlas_format(), VtPageFormat::Bc5Unorm);
    system.set_atlas_format(VtPageFormat::Rgba8Unorm);
    assert_eq!(system.atlas_format(), VtPageFormat::Rgba8Unorm);
    // At full size a block atlas is a quarter of RGBA8's bytes.
    let full = |format| {
        let s = VirtualTextureSystem::new(settings, format);
        s.atlas_bytes()
    };
    assert_eq!(
        full(VtPageFormat::Bc7Unorm) * 4,
        full(VtPageFormat::Rgba8Unorm)
    );
    assert_eq!(
        full(VtPageFormat::Bc6hUfloat) * 8,
        full(VtPageFormat::Rgba16Float)
    );
}

/// With every page resident, the twin samples each block page's decoded texels at their
/// centres, for every block format; the fallback decodes as its uncompressed format.
#[test]
fn the_twin_samples_block_pages_as_decoded() {
    let settings = VtSettings {
        atlas_size: 2048,
        page_size: 64,
        ..VtSettings::default()
    };
    for format in [
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
        VtPageFormat::Etc2Rgba8Srgb,
        VtPageFormat::EacRg11Unorm,
        VtPageFormat::Rgb9e5Ufloat,
    ] {
        let cooked = cook_as(format, 128, 64, Bc7Quality::Fast);
        let index = VtIndex::decode(&cooked).unwrap();
        let header = index.header;
        let l = header.layout;
        let mut system = VirtualTextureSystem::new(settings, format);
        let id = system.add(&header).unwrap();
        let mut atlas = CpuAtlas::new(&settings, format);
        // Nothing resident: the fallback.
        let empty = sample_mip(&system, &atlas, id, [0.3, 0.3], 0);
        assert_eq!(empty, decode_fallback(&header));
        let mut source = ScriptedSource::new(0).with(0, cooked.clone());
        for frame in 0..6 {
            source.frame = frame;
            for m in 0..l.mips() {
                system.submit_feedback(frame, &ask_mip(&l, id.0, m));
            }
            let update = system.update(frame, &mut source);
            atlas.apply(update);
        }
        assert_eq!(system.stats().resident as u32, l.page_count());
        let side = l.slot_texels();
        let tb = format.texel_bytes();
        for (px, py) in [(0, 0), (1, 0), (1, 1)] {
            let texels = decode_page(format, side, page(&cooked, &index, 0, px, py)).unwrap();
            for (x, y) in [(0u32, 0u32), (5, 9), (63, 63), (31, 2)] {
                let (tx, ty) = (px * 64 + x, py * 64 + y);
                let uv = [(tx as f32 + 0.5) / 128.0, (ty as f32 + 0.5) / 128.0];
                let got = sample_mip(&system, &atlas, id, uv, 0);
                let at = (((y + 4) * side + x + 4) as usize) * tb;
                let want = decode(format.uncompressed(), &texels[at..at + tb]);
                for c in 0..4 {
                    assert!(
                        (got[c] - want[c]).abs() <= want[c].abs() * 1e-6 + 1e-6,
                        "{format:?} {uv:?}: {got:?} {want:?}"
                    );
                }
            }
        }
    }
}

/// A block texture's page of RGBA8 length (a page cooked in another format) fails and is
/// asked for again; nothing is placed.
#[test]
fn arrivals_of_the_wrong_length_fail() {
    let settings = VtSettings {
        atlas_size: 2048,
        page_size: 64,
        ..VtSettings::default()
    };
    let block = cook_as(VtPageFormat::Bc7Unorm, 128, 64, Bc7Quality::Fast);
    let plain = cook_as(VtPageFormat::Rgba8Unorm, 128, 64, Bc7Quality::Fast);
    let header = VtHeader::decode(&block).unwrap();
    let mut system = VirtualTextureSystem::new(settings, VtPageFormat::Bc7Unorm);
    let id = system.add(&header).unwrap();
    // The RGBA8 cook has the same layout: its pages arrive for the block texture's keys.
    let mut source = ScriptedSource::new(0).with(id.0, plain);
    for frame in 0..3 {
        source.frame = frame;
        system.update(frame, &mut source);
    }
    assert!(system.stats().failed_total >= 1);
    assert_eq!(system.stats().resident, 0);
    assert_eq!(system.stats().uploaded_total, 0);
}

/// REND-40's numbers: per format, a page's bytes, the atlas's bytes at the default size and
/// its slots under a fixed budget against the uncompressed format, the cook's encode time a
/// page, the transcode time a page on a device without BC, and what the package's zstd (at
/// `io.zstd_level`'s default, 9) makes of the cooked pages.
#[test]
fn measure_vt_compressed_pages() {
    let _alone = euc_verify_harness::bench::exclusive();
    let settings = VtSettings::default();
    let budget = 64u64 << 20;
    println!(
        "{:<12} {:>9} {:>11} {:>14} {:>11} {:>13} {:>10}",
        "format", "page B", "atlas MiB", "slots@64MiB", "encode ms", "transcode µs", "zstd 9"
    );
    for format in VtPageFormat::ALL {
        let page_bytes = format.page_bytes(settings.slot_texels());
        let s = VirtualTextureSystem::new(settings, format);
        let mut budgeted = VirtualTextureSystem::new(settings, format);
        budgeted.set_budget_bytes(Some(budget));
        budgeted.update(0, &mut ScriptedSource::new(0));
        let slots = budgeted.slots_per_side().pow(2);
        // 512² cooked at 128-texel pages: 21 pages.
        let start = Instant::now();
        let cooked = cook_as(format, 512, 128, Bc7Quality::Balanced);
        let encode = start.elapsed().as_secs_f64() * 1000.0;
        let index = VtIndex::decode(&cooked).unwrap();
        let pages = index.header.layout.page_count();
        let start = Instant::now();
        let mut transcoded = 0usize;
        for m in 0..index.header.layout.mips() {
            let (px, py) = index.header.layout.pages(m);
            for y in 0..py {
                for x in 0..px {
                    let texels = decode_page(
                        format,
                        settings.slot_texels(),
                        page(&cooked, &index, m, x, y),
                    )
                    .unwrap();
                    transcoded += texels.len();
                }
            }
        }
        let transcode = start.elapsed().as_secs_f64() * 1e6 / f64::from(pages);
        assert!(transcoded > 0);
        let body = &cooked[index.header.prefix_len() as usize..];
        let mut packed = Vec::new();
        euc_compress::compress_zstd(body, 9, None, &mut packed).unwrap();
        println!(
            "{:<12} {:>9} {:>11.1} {:>14} {:>11.2} {:>13.1} {:>9.1}%",
            format!("{format:?}"),
            page_bytes,
            s.atlas_bytes() as f64 / f64::from(1u32 << 20),
            slots,
            encode / f64::from(pages),
            if format.is_block() { transcode } else { 0.0 },
            packed.len() as f64 * 100.0 / body.len() as f64,
        );
    }
}
