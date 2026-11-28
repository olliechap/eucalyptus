//! Distance fields on kernel jobs, and atlas eviction (UI-18).

use std::path::Path;
use std::sync::Arc;

use euc_kernel::{JobMode, JobSystem};
use euc_ui_core::text::TextSystem;
use euc_ui_core::{FieldState, FontId, TextAlign};

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn text(jobs: Option<Arc<JobSystem>>, prewarm: bool) -> TextSystem {
    let mut t = TextSystem::new();
    t.set_field_prewarm(prewarm);
    t.set_field_jobs(jobs);
    t.add_font("ui", font()).unwrap();
    t
}

fn ids(t: &mut TextSystem, s: &str) -> Vec<(FontId, u16)> {
    let layout = t.layout_in(None, s, 48.0, None, TextAlign::Start);
    layout.lines[0]
        .glyphs
        .iter()
        .map(|g| (g.font, g.id))
        .collect()
}

/// The RGBA8 field pages.
fn field_pages(t: &TextSystem) -> Vec<Vec<u8>> {
    t.atlas()
        .pages()
        .iter()
        .filter(|p| p.channels() == 4)
        .map(|p| p.pixels.clone())
        .collect()
}

/// Every glyph has ink and a field.
const SAMPLE: &str = "Distance";

#[test]
fn a_pool_makes_fields_on_jobs_and_they_land_in_the_order_asked() {
    let pool = Arc::new(JobSystem::new(2));
    let mut t = text(Some(pool), false);
    let glyphs = ids(&mut t, SAMPLE);
    for &(f, id) in &glyphs {
        let state = t.request_field(f, id);
        assert!(
            matches!(state, FieldState::Pending | FieldState::Ready(_)),
            "{state:?}"
        );
    }
    assert!(t.pending_fields() > 0 || t.field_stats().on_jobs > 0);
    t.wait_fields();
    assert_eq!(t.pending_fields(), 0);
    let stats = t.field_stats();
    assert_eq!(stats.inline, 0, "nothing was made on this thread");
    assert!(stats.on_jobs > 0);
    for &(f, id) in &glyphs {
        assert!(matches!(t.request_field(f, id), FieldState::Ready(_)));
    }
    // The same fields made inline land on the same texels: the order asked decides.
    let mut inline = text(None, false);
    for &(f, id) in &glyphs {
        inline.request_field(f, id);
    }
    assert_eq!(inline.field_stats().inline, stats.on_jobs);
    assert_eq!(field_pages(&t), field_pages(&inline));
    // And a deterministic pool, whose jobs finish in another order, lands them the same way.
    let det = Arc::new(JobSystem::with_mode(
        3,
        JobMode::Deterministic {
            single_thread: false,
        },
    ));
    let mut d = text(Some(det), false);
    for &(f, id) in &glyphs {
        d.request_field(f, id);
    }
    d.wait_fields();
    assert_eq!(field_pages(&d), field_pages(&inline));
}

#[test]
fn field_glyph_waits_for_a_pending_field() {
    // A shuffle pool runs a job only when something waits for it.
    let pool = Arc::new(JobSystem::with_mode(0, JobMode::Shuffle { seed: 7 }));
    let mut t = text(Some(pool), false);
    let (f, id) = ids(&mut t, "A")[0];
    assert_eq!(t.request_field(f, id), FieldState::Pending);
    assert_eq!(t.collect_fields(), 0, "nothing ran it");
    let g = t.field_glyph(f, id).expect("a field");
    assert_eq!(t.request_field(f, id), FieldState::Ready(g));
    assert_eq!(t.pending_fields(), 0);
}

#[test]
fn a_pool_without_workers_makes_fields_where_asked() {
    let pool = Arc::new(JobSystem::new(0));
    let mut t = text(Some(pool), false);
    let (f, id) = ids(&mut t, "A")[0];
    assert!(matches!(t.request_field(f, id), FieldState::Ready(_)));
    assert_eq!(t.field_stats().inline, 1);
    assert_eq!(t.pending_fields(), 0);
}

#[test]
fn a_font_prewarms_its_printable_ascii_on_jobs() {
    let pool = Arc::new(JobSystem::new(2));
    let mut t = text(Some(Arc::clone(&pool)), true);
    // 94 glyphs asked for as the font loaded, none made here.
    let asked = t.pending_fields() as u64 + t.field_stats().on_jobs;
    assert_eq!(asked, 94);
    t.wait_fields();
    assert_eq!(t.field_stats().inline, 0);
    let (f, id) = ids(&mut t, "Q")[0];
    assert!(matches!(t.request_field(f, id), FieldState::Ready(_)));
    // Off, nothing is asked for; without a pool, nothing either.
    let off = text(Some(pool), false);
    assert_eq!(off.pending_fields(), 0);
    assert_eq!(off.field_stats().on_jobs, 0);
    let none = text(None, true);
    assert_eq!(none.pending_fields() as u64 + none.field_stats().inline, 0);
}

#[test]
fn a_full_kind_evicts_its_least_recently_used_page_only() {
    let mut t = text(None, false);
    let (f, id) = ids(&mut t, "A")[0];
    let size_of = |t: &mut TextSystem, px: f32| t.glyph(f, id, px).map(|g| (g.w, g.h));
    // Coverage glyphs big enough that a few fill a page: one size per glyph entry.
    let mut sizes = Vec::new();
    let mut px = 200.0f32;
    while t.atlas().pages().len() < 4 || sizes.len() < 2 {
        size_of(&mut t, px).unwrap();
        sizes.push(px);
        px += 0.25;
        t.begin_frame();
    }
    assert_eq!(t.atlas().pages().len(), 4);
    assert_eq!(t.atlas().epoch(), 0);
    // Use the first page's glyph again: page 1 is now the least recently used.
    t.begin_frame();
    let first = t.glyph(f, id, sizes[0]).unwrap();
    assert_eq!(first.page, 0);
    let on_page = |t: &TextSystem, page: u16| t.atlas().pages()[usize::from(page)].revision();
    let (page1, page2) = (on_page(&t, 1), on_page(&t, 2));
    // Fill until a new page is needed.
    let before = t.atlas().pages().len();
    while t.atlas().evictions() == 0 {
        t.begin_frame();
        t.glyph(f, id, px).unwrap();
        px += 0.25;
        assert!(px < 2000.0, "never evicted");
    }
    assert_eq!(
        t.atlas().pages().len(),
        before,
        "a page was reused, none added"
    );
    assert_eq!(t.atlas().epoch(), 1);
    assert_eq!(t.field_stats().evictions, 1);
    // The used page kept its glyph; page 2 was not touched.
    assert_eq!(t.glyph(f, id, sizes[0]), Some(first));
    assert_eq!(on_page(&t, 2), page2);
    assert_ne!(on_page(&t, 1), page1, "page 1 was the one emptied");
}
