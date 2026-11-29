//! `bench_msdf` (UI-18): the cost of one new glyph's distance field, against the module's
//! "MSDF glyph generation (new glyph)" row (60 µs target, 150 µs hard limit, on a job).

use std::path::Path;
use std::time::Instant;

use euc_ui_core::text::TextSystem;
use euc_ui_core::TextAlign;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

/// The printable ASCII set, the Latin glyphs a UI draws most.
fn latin() -> String {
    (0x21u8..0x7f).map(char::from).collect()
}

#[test]
#[ignore = "a benchmark"]
fn bench_msdf() {
    let _alone = euc_verify_harness::bench::exclusive();
    let data = font();
    let text = latin();
    let ids: Vec<_> = {
        let mut sys = TextSystem::new();
        sys.add_font("ui", data.clone()).unwrap();
        let layout = sys.layout_in(None, &text, 48.0, None, TextAlign::Start);
        layout
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter().map(|g| (g.font, g.id)))
            .collect()
    };
    let run = || {
        let mut sys = TextSystem::new();
        sys.add_font("ui", data.clone()).unwrap();
        let started = Instant::now();
        let mut made = 0;
        for &(font, id) in &ids {
            let field = euc_verify_harness::bench::counted(|| sys.field_glyph(font, id));
            made += usize::from(field.is_some());
        }
        let per = started.elapsed().as_secs_f64() * 1e6 / ids.len() as f64;
        assert!(
            made == ids.len(),
            "{made} of {} glyphs have fields",
            ids.len()
        );
        per
    };
    std::hint::black_box(run());
    // Instructions per glyph under `xtask instr` (callgrind), which do not move with the
    // container's load as the times do.
    euc_verify_harness::bench::count_from_here();
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| run())
        .collect();
    euc_verify_harness::bench::record_counted(
        concat!(env!("CARGO_PKG_NAME"), "::bench_msdf"),
        "glyph",
    );
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_msdf"),
        "µs",
        &samples,
    );
}

/// FNV-1a over bytes, to pin the fields without committing them.
fn fnv(hash: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *hash ^= u64::from(*b);
        *hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
}

/// The hash of the engine font's printable ASCII fields but `K`, `N` and `*`, in that order.
/// The generator's bytes are the same on every platform (only `+ - * /` and `sqrt` in `f64`), so
/// this holds everywhere; a change to the generator that moves a byte changes it, on purpose or
/// not. UI-18's and UI-19's speed-ups and UI-20's inversion pass left these as UI-10 made them.
const LATIN_FIELDS: u64 = 0xbf74_dc22_f04d_ba3b;

/// The hash of the fields of `K` and `N`, which have had fields since UI-19 (before, a texel
/// at a notch or spike thinner than a texel looked like an edge inside the fill to the
/// generator, so they drew from coverage bitmaps).
const K_N_FIELDS: u64 = 0x471a_792f_9b54_efcc;

/// The hash of the field of `*`, whose arms meet in junctions under two texels apart: since
/// UI-20 the median no longer dips to the wrong side between them (holes at 96 px and up).
const STAR_FIELD: u64 = 0x3e61_74e9_8df2_5dc9;

#[test]
fn latin_field_bytes_are_pinned() {
    let mut sys = TextSystem::new();
    sys.add_font("ui", font()).unwrap();
    let text = latin();
    let layout = sys.layout_in(None, &text, 48.0, None, TextAlign::Start);
    let glyphs: Vec<_> = layout.lines.iter().flat_map(|l| &l.glyphs).collect();
    assert_eq!(glyphs.len(), text.len(), "one glyph a character");
    let start = 0xcbf2_9ce4_8422_2325u64;
    let (mut rest, mut k_n, mut star) = (start, start, start);
    let mut made = 0;
    for (g, c) in glyphs.iter().zip(text.chars()) {
        let Some(e) = sys.field_glyph(g.font, g.id) else {
            continue;
        };
        made += 1;
        let page = &sys.atlas().pages()[usize::from(e.page)];
        let into = match c {
            'K' | 'N' => &mut k_n,
            '*' => &mut star,
            _ => &mut rest,
        };
        fnv(into, &[e.w as u8, e.h as u8, e.left as u8, e.top as u8]);
        fnv(into, &page.region_pixels([e.x, e.y, e.w, e.h]));
    }
    assert_eq!(made, text.len(), "every printable ASCII glyph has a field");
    assert_eq!(rest, LATIN_FIELDS, "the field bytes moved: {rest:#018x}");
    assert_eq!(k_n, K_N_FIELDS, "the bytes of K and N moved: {k_n:#018x}");
    assert_eq!(star, STAR_FIELD, "the bytes of * moved: {star:#018x}");
}
