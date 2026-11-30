//! The cook (REND-04): the same bytes on any worker count, borders from the neighbours, an
//! index that reads back, and hostile headers refused.

mod common;

use common::{cook, hdr, page, pattern, reference_mips, smooth, unorm};
use euc_asset_format::f16_to_f32;
use euc_kernel::JobSystem;
use euc_renderer_vt::{
    cook_virtual_texture, cook_virtual_texture_hdr, decode_page, Bc7Quality, VtAddress, VtCookDesc,
    VtHeader, VtIndex, VtPageFormat,
};

#[test]
fn cooked_bytes_are_the_same_on_any_worker_count() {
    for desc in [VtCookDesc::default(), unorm()] {
        let image = pattern(512, 256);
        let cooks: Vec<Vec<u8>> = [0, 1, 3, 8]
            .into_iter()
            .map(|workers| {
                cook_virtual_texture(512, 256, &image, &desc, &JobSystem::new(workers)).unwrap()
            })
            .collect();
        for other in &cooks[1..] {
            assert!(
                other == &cooks[0],
                "a worker count changed the cooked bytes"
            );
        }
    }
}

#[test]
fn borders_hold_their_neighbours_texels() {
    for address in [VtAddress::Clamp, VtAddress::Wrap] {
        let desc = VtCookDesc { address, ..unorm() };
        let cooked = cook(512, 512, &desc);
        let index = VtIndex::decode(&cooked).unwrap();
        let l = index.header.layout;
        let mips = reference_mips(&cooked);
        // Mip 0 is the source; mip 1 a 2x2 box filter of it.
        let source = pattern(512, 512);
        assert_eq!(mips[0].2, source);
        let at = |img: &[u8], w: u32, x: u32, y: u32, c: usize| img[((y * w + x) * 4) as usize + c];
        for y in 0..256u32 {
            for x in 0..256u32 {
                for c in 0..4 {
                    let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .iter()
                        .map(|(dx, dy)| u32::from(at(&source, 512, 2 * x + dx, 2 * y + dy, c)))
                        .sum();
                    assert_eq!(u32::from(at(&mips[1].2, 256, x, y, c)), (sum + 2) / 4);
                }
            }
        }
        // Every texel of every page, border included, is its mip at the addressed coordinate.
        let side = l.slot_texels();
        for m in 0..l.mips() {
            let (w, h, img) = &mips[m as usize];
            let (px, py) = l.pages(m);
            for y in 0..py {
                for x in 0..px {
                    let bytes = common::page(&cooked, &index, m, x, y);
                    for j in 0..side {
                        for k in 0..side {
                            let sx = address.apply(i64::from(x * 128 + k) - 4, *w);
                            let sy = address.apply(i64::from(y * 128 + j) - 4, *h);
                            let got = &bytes[((j * side + k) * 4) as usize..][..4];
                            let want = &img[((sy * w + sx) * 4) as usize..][..4];
                            assert_eq!(got, want, "{address:?} mip {m} page {x},{y} texel {k},{j}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn index_round_trips() {
    let cooked = cook(1024, 256, &VtCookDesc::default());
    let index = VtIndex::decode(&cooked).unwrap();
    let h = index.header;
    assert_eq!(h.layout.mips(), 4);
    assert_eq!(h.format, VtPageFormat::Rgba8Srgb);
    assert_eq!(h.total_bytes, cooked.len() as u64);
    let prefix = index.encode();
    assert_eq!(prefix.len() as u64, h.prefix_len());
    assert_eq!(&cooked[..prefix.len()], &prefix[..]);
    assert_eq!(VtIndex::prefix_len(&cooked[..44]).unwrap(), h.prefix_len());
    assert_eq!(VtIndex::decode(&prefix).unwrap(), index);
    // Pages follow the index, one after another, mip 0 first.
    let (first, len) = index.page_range(0, 0, 0).unwrap();
    assert_eq!(first, h.prefix_len());
    assert_eq!(len as usize, h.layout.page_bytes());
    let (last, _) = index.page_range(3, 0, 0).unwrap();
    assert_eq!(last + u64::from(len), h.total_bytes);
    assert_eq!(index.page_range(4, 0, 0), None);
    // The fallback is the mean of the image: in the middle of its range.
    assert!(
        h.fallback[..4].iter().all(|&c| c > 20 && c < 250) && h.fallback[4..] == [0; 4],
        "{:?}",
        h.fallback
    );
}

#[test]
fn hostile_headers_are_refused() {
    let cooked = cook(256, 256, &unorm());
    let prefix_len = VtHeader::decode(&cooked).unwrap().prefix_len() as usize;
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
    cases.push(("short", cooked[..43].to_vec()));
    cases.push(("index cut", cooked[..prefix_len - 1].to_vec()));
    let mut edit = |name: &'static str, at: usize, value: u8| {
        let mut bytes = cooked[..prefix_len].to_vec();
        bytes[at] = value;
        cases.push((name, bytes));
    };
    edit("magic", 0, b'X');
    edit("version", 4, 9);
    edit("format", 6, 7);
    edit("address", 7, 7);
    edit("page size", 8, 100);
    edit("border", 10, 0);
    edit("mips", 11, 9);
    edit("width", 12, 3);
    edit("page count", 20, 99);
    edit("fallback past four bytes", 30, 1);
    edit("total", 32, 1);
    edit("reserved", 40, 1);
    // A page offset into the index, and one past the end.
    edit("offset low", 44, 0);
    edit("offset high", 51, 0x40);
    edit("page length", 52, 1);
    for (name, bytes) in cases {
        assert!(VtIndex::decode(&bytes).is_err(), "{name} was accepted");
    }
    assert!(VtIndex::decode(&cooked[..prefix_len]).is_ok());
}

#[test]
fn bad_input_is_refused_by_the_cook() {
    let jobs = JobSystem::new(0);
    let desc = VtCookDesc::default();
    assert!(cook_virtual_texture(300, 256, &vec![0; 300 * 256 * 4], &desc, &jobs).is_err());
    assert!(cook_virtual_texture(256, 256, &[0; 16], &desc, &jobs).is_err());
    let small = VtCookDesc {
        page_texels: 64,
        ..desc
    };
    let cooked = cook_virtual_texture(256, 64, &pattern(256, 64), &small, &jobs).unwrap();
    let index = VtIndex::decode(&cooked).unwrap();
    assert_eq!(index.header.layout.pages(0), (4, 1));
    assert_eq!(index.header.layout.mips(), 3);
}

/// REND-40: block cooks, HDR included, give the same bytes on any worker count.
#[test]
fn block_cooks_are_the_same_on_any_worker_count() {
    let image = smooth(128, 64);
    let halves = hdr(64, 64);
    for format in [
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc7Unorm,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
        VtPageFormat::Rgba16Float,
    ] {
        let desc = VtCookDesc {
            page_texels: 16,
            format,
            address: VtAddress::Wrap,
            ..VtCookDesc::default()
        };
        let cooks: Vec<Vec<u8>> = [0, 1, 3, 8]
            .into_iter()
            .map(|workers| {
                let jobs = JobSystem::new(workers);
                if format.is_hdr() {
                    cook_virtual_texture_hdr(64, 64, &halves, &desc, &jobs).unwrap()
                } else {
                    cook_virtual_texture(128, 64, &image, &desc, &jobs).unwrap()
                }
            })
            .collect();
        for other in &cooks[1..] {
            assert!(
                other == &cooks[0],
                "{format:?}: a worker count changed the bytes"
            );
        }
        let index = VtIndex::decode(&cooks[0]).unwrap();
        assert_eq!(index.header.format, format);
        assert_eq!(index.header.page_bytes(), format.page_bytes(24));
    }
}

/// PSNR in dB of `got` against `want` over the channels `channels` of RGBA8 texels.
fn psnr(want: &[u8], got: &[u8], channels: std::ops::Range<usize>) -> f64 {
    let mut sum = 0.0f64;
    let mut n = 0.0f64;
    for (a, b) in want.as_chunks::<4>().0.iter().zip(got.as_chunks::<4>().0) {
        for c in channels.clone() {
            let d = f64::from(a[c]) - f64::from(b[c]);
            sum += d * d;
            n += 1.0;
        }
    }
    10.0 * (255.0f64 * 255.0 / (sum / n).max(1e-9)).log10()
}

/// REND-40: every block page, border included, decodes close to the same page of the RGBA8
/// cook (block formats filter their mips as the RGBA8 format they decode to).
#[test]
fn block_pages_decode_close_to_their_rgba8_pages() {
    let jobs = JobSystem::new(2);
    let image = smooth(256, 256);
    let cook_as = |format, quality| {
        let desc = VtCookDesc {
            page_texels: 64,
            format,
            bc7_quality: quality,
            ..VtCookDesc::default()
        };
        cook_virtual_texture(256, 256, &image, &desc, &jobs).unwrap()
    };
    for (format, plain, quality, channels, bound) in [
        (
            VtPageFormat::Bc7Unorm,
            VtPageFormat::Rgba8Unorm,
            Bc7Quality::Balanced,
            0..4,
            46.0,
        ),
        (
            VtPageFormat::Bc7Srgb,
            VtPageFormat::Rgba8Srgb,
            Bc7Quality::Balanced,
            0..4,
            46.0,
        ),
        (
            VtPageFormat::Bc7Srgb,
            VtPageFormat::Rgba8Srgb,
            Bc7Quality::Fast,
            0..4,
            46.0,
        ),
        (
            VtPageFormat::Bc5Unorm,
            VtPageFormat::Rgba8Unorm,
            Bc7Quality::Balanced,
            0..2,
            55.0,
        ),
    ] {
        let block = cook_as(format, quality);
        let rgba = cook_as(plain, quality);
        let (bi, ri) = (
            VtIndex::decode(&block).unwrap(),
            VtIndex::decode(&rgba).unwrap(),
        );
        assert_eq!(
            block.len() * 4 - bi.header.prefix_len() as usize * 4,
            rgba.len() - ri.header.prefix_len() as usize,
            "a quarter of the bytes"
        );
        let l = bi.header.layout;
        let (mut want, mut got) = (Vec::new(), Vec::new());
        for m in 0..l.mips() {
            let (px, py) = l.pages(m);
            for y in 0..py {
                for x in 0..px {
                    let texels =
                        decode_page(format, l.slot_texels(), page(&block, &bi, m, x, y)).unwrap();
                    if format == VtPageFormat::Bc5Unorm {
                        assert!(texels
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .all(|t| t[2] == 0 && t[3] == 255));
                    }
                    got.extend_from_slice(&texels);
                    want.extend_from_slice(page(&rgba, &ri, m, x, y));
                }
            }
        }
        let db = psnr(&want, &got, channels);
        println!("{format:?} at {quality:?}: {db:.2} dB against the RGBA8 pages");
        assert!(db > bound, "{format:?} at {quality:?}: {db:.2} dB");
        // The fallback is the RGBA8 cook's (BC5's with blue 0 and alpha 255).
        let mut fallback = ri.header.fallback;
        if format == VtPageFormat::Bc5Unorm {
            fallback[2..4].copy_from_slice(&[0, 255]);
        }
        assert_eq!(bi.header.fallback, fallback);
    }
}

/// REND-40: an HDR cook keeps HDR. RGBA16F mips are box filters of halves; every BC6H page
/// decodes within the encoder's log-space error of the RGBA16F page, with alpha 1.
#[test]
fn hdr_cook_keeps_hdr() {
    let jobs = JobSystem::new(2);
    let halves = hdr(128, 128);
    let cook_as = |format| {
        let desc = VtCookDesc {
            page_texels: 32,
            format,
            ..VtCookDesc::default()
        };
        cook_virtual_texture_hdr(128, 128, &halves, &desc, &jobs).unwrap()
    };
    let plain = cook_as(VtPageFormat::Rgba16Float);
    let block = cook_as(VtPageFormat::Bc6hUfloat);
    assert!(cook_virtual_texture(
        128,
        128,
        &[0; 128 * 128 * 4],
        &VtCookDesc {
            format: VtPageFormat::Bc6hUfloat,
            ..VtCookDesc::default()
        },
        &jobs
    )
    .is_err());
    let (pi, bi) = (
        VtIndex::decode(&plain).unwrap(),
        VtIndex::decode(&block).unwrap(),
    );
    let l = pi.header.layout;
    let side = l.slot_texels() as usize;
    let half_at = |bytes: &[u8], i: usize, c: usize| {
        f16_to_f32(u16::from_le_bytes([
            bytes[i * 8 + c * 2],
            bytes[i * 8 + c * 2 + 1],
        ]))
    };
    // Mip 0's first page holds the source inside its border.
    let p = page(&plain, &pi, 0, 0, 0);
    for y in 0..32 {
        for x in 0..32 {
            for c in 0..4 {
                let src = f16_to_f32(halves[(y * 128 + x) * 4 + c]);
                assert_eq!(half_at(p, (y + 4) * side + x + 4, c), src);
            }
        }
    }
    let (mut sum, mut n, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    for m in 0..l.mips() {
        let (px, py) = l.pages(m);
        for y in 0..py {
            for x in 0..px {
                let want = page(&plain, &pi, m, x, y);
                let got = decode_page(
                    VtPageFormat::Bc6hUfloat,
                    side as u32,
                    page(&block, &bi, m, x, y),
                )
                .unwrap();
                for i in 0..side * side {
                    assert_eq!(half_at(&got, i, 3), 1.0);
                    for c in 0..3 {
                        let (a, b) = (half_at(want, i, c), half_at(&got, i, c));
                        let e = f64::from((a.max(1e-3) / b.max(1e-3)).log2().abs());
                        sum += e;
                        n += 1.0;
                        worst = worst.max(e);
                    }
                }
            }
        }
    }
    println!(
        "BC6H against RGBA16F pages: mean {:.4} stops, worst {:.4}",
        sum / n,
        worst
    );
    assert!(
        sum / n < 0.03 && worst < 0.6,
        "mean {} worst {}",
        sum / n,
        worst
    );
    assert_eq!(&bi.header.fallback[6..8], &0x3c00u16.to_le_bytes());
    let mean = f16_to_f32(u16::from_le_bytes([
        pi.header.fallback[0],
        pi.header.fallback[1],
    ]));
    assert!(mean > 1.0, "the fallback keeps HDR: {mean}");
}
