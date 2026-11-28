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
            made += usize::from(sys.field_glyph(font, id).is_some());
        }
        let per = started.elapsed().as_secs_f64() * 1e6 / ids.len() as f64;
        assert!(
            made + 2 >= ids.len(),
            "{made} of {} glyphs have fields",
            ids.len()
        );
        per
    };
    std::hint::black_box(run());
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| run())
        .collect();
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

/// The hash of the engine font's printable ASCII fields. The generator's bytes are the same on
/// every platform (only `+ - * /` and `sqrt` in `f64`), so this holds everywhere; a change to
/// the generator that moves a byte changes it, on purpose or not. UI-18's speed-ups left it as
/// UI-10 made it.
const LATIN_FIELDS: u64 = 0xbe02_27df_9ce3_c9af;

#[test]
fn latin_field_bytes_are_pinned() {
    let mut sys = TextSystem::new();
    sys.add_font("ui", font()).unwrap();
    let layout = sys.layout_in(None, &latin(), 48.0, None, TextAlign::Start);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut made = 0;
    for g in layout.lines.iter().flat_map(|l| &l.glyphs) {
        let Some(e) = sys.field_glyph(g.font, g.id) else {
            continue;
        };
        made += 1;
        let page = &sys.atlas().pages()[usize::from(e.page)];
        fnv(
            &mut hash,
            &[e.w as u8, e.h as u8, e.left as u8, e.top as u8],
        );
        fnv(&mut hash, &page.region_pixels([e.x, e.y, e.w, e.h]));
    }
    // `K` and `N` have no field: the generator finds them suspect (`Field::suspect`) and they
    // draw from coverage bitmaps, as they have since UI-10.
    assert_eq!(made, 92);
    assert_eq!(hash, LATIN_FIELDS, "the field bytes moved: {hash:#018x}");
}
