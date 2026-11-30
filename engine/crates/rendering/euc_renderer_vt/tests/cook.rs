//! The cook (REND-04): the same bytes on any worker count, borders from the neighbours, an
//! index that reads back, and hostile headers refused.

mod common;

use common::{cook, pattern, reference_mips, unorm};
use euc_kernel::JobSystem;
use euc_renderer_vt::{
    cook_virtual_texture, VtAddress, VtCookDesc, VtHeader, VtIndex, VtPageFormat,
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
